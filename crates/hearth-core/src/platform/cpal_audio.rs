//! Sound cards and inputs through cpal, shared by Linux (ALSA) and Windows (WASAPI). What
//! differs is how devices are named and which are shown: a [`Naming`] per system.

use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, OnceLock};

use anyhow::{Result, anyhow};
use cpal::traits::{DeviceTrait, HostTrait};

use super::AudioDevices;
use crate::devices::{InputDevice, MAX_INPUT_RATE};
use crate::playback::DeviceEntry;
use crate::signal::Step;

/// The system-specific part of the cpal listing.
pub trait Naming: Send + Sync {
    /// Whether a device id is listed (`all`: also normally hidden aliases).
    fn wanted(&self, id: &str, all: bool) -> bool;
    /// A readable name from the driver's description.
    fn output_name(&self, id: &str, described: &str) -> String;
    fn input_name(&self, id: &str, described: &str) -> String;
    /// Ids to leave out because the same device is listed under another id too.
    fn duplicates(&self, ids: &[&str]) -> HashSet<String>;
    /// Reached directly, without a system mixer.
    fn direct(&self, id: &str) -> bool;
    /// The signal-path step for how a card is reached.
    fn route_step(&self, id: &str) -> Step;
}

/// cpal's default host with a system's naming.
pub struct CpalDevices<N: Naming>(pub N);

impl<N: Naming> AudioDevices for CpalDevices<N> {
    fn outputs(&self, all: bool) -> Vec<DeviceEntry> {
        let host = cpal::default_host();
        let devices = match host.output_devices() {
            Ok(d) => d,
            Err(e) => {
                tracing::warn!("cannot enumerate sound cards: {e}");
                return Vec::new();
            }
        };
        let mut out = Vec::new();
        for dev in devices {
            let Ok(id) = dev.id() else { continue };
            let id = id.to_string();
            if !self.0.wanted(&id, all) {
                continue;
            }
            let described = dev.description().map(|d| d.name().to_string()).unwrap_or_else(|_| id.clone());
            let name = self.0.output_name(&id, &described);
            out.push(DeviceEntry { id, name });
        }
        let dup = self.0.duplicates(&out.iter().map(|d| d.id.as_str()).collect::<Vec<_>>());
        out.retain(|d| !dup.contains(&d.id));
        out
    }

    fn inputs(&self, all: bool) -> Vec<InputDevice> {
        let host = cpal::default_host();
        let devices = match host.input_devices() {
            Ok(d) => d,
            Err(e) => {
                tracing::warn!("cannot enumerate audio inputs: {e}");
                return Vec::new();
            }
        };
        // a device's capabilities are read once when it first appears and remembered
        static KNOWN: OnceLock<Mutex<HashMap<String, Option<InputDevice>>>> = OnceLock::new();
        let known = KNOWN.get_or_init(Default::default);
        let mut out = Vec::new();
        for dev in devices {
            let Ok(id) = dev.id() else { continue };
            let id = id.to_string();
            if !self.0.wanted(&id, all) {
                continue;
            }
            let cached = known.lock().unwrap().get(&id).cloned();
            let info = match cached {
                Some(i) => i,
                None => {
                    let i = self.describe_input(&dev, &id);
                    known.lock().unwrap().insert(id.clone(), i.clone());
                    i
                }
            };
            out.extend(info);
        }
        let dup = self.0.duplicates(&out.iter().map(|d| d.id.as_str()).collect::<Vec<_>>());
        out.retain(|d| !dup.contains(&d.id));
        out
    }

    fn max_rate(&self, id: &str) -> u32 {
        find_output(id).ok().and_then(|d| d.supported_output_configs().ok()).and_then(|cs| cs.map(|c| c.max_sample_rate()).max()).unwrap_or(0)
    }

    fn route_step(&self, id: &str) -> Step {
        self.0.route_step(id)
    }

    fn direct(&self, id: &str) -> bool {
        self.0.direct(id)
    }
}

impl<N: Naming> CpalDevices<N> {
    /// Name and capture format of a real input (`None` if it has no usable configuration).
    fn describe_input(&self, dev: &cpal::Device, id: &str) -> Option<InputDevice> {
        let described = dev.description().map(|d| d.name().to_string()).unwrap_or_else(|_| id.to_string());
        let name = self.0.input_name(id, &described);
        let (rate, channels, format) = pick_input_config(dev, self.0.direct(id))?;
        Some(InputDevice { id: id.to_string(), name, rate, channels, bits: sample_bits(format), drift_ppm: 0, fake: false })
    }
}

/// A sound card by id (empty or "default": the default output).
pub fn find_output(id: &str) -> Result<cpal::Device> {
    let host = cpal::default_host();
    if id.is_empty() || id == "default" {
        return host.default_output_device().ok_or_else(|| anyhow!("no default output device"));
    }
    host.output_devices()?.find(|d| d.id().map(|i| i.to_string() == id).unwrap_or(false)).ok_or_else(|| anyhow!("sound card {id} not found"))
}

/// An audio input by id.
pub fn find_input(id: &str) -> Result<cpal::Device> {
    let host = cpal::default_host();
    host.input_devices()?.find(|d| d.id().map(|i| i.to_string() == id).unwrap_or(false)).ok_or_else(|| anyhow!("audio input {id} not found"))
}

/// The configuration an input is captured with: on direct hardware the highest rate up to
/// [`MAX_INPUT_RATE`] (the converter's native best), stereo when possible, the widest integer
/// format; on shared devices (system mixer) the default, since the mixer would resample.
pub fn pick_input_config(dev: &cpal::Device, direct: bool) -> Option<(u32, u16, cpal::SampleFormat)> {
    use cpal::SampleFormat as F;
    if !direct {
        let c = dev.default_input_config().ok()?;
        return Some((c.sample_rate(), c.channels(), c.sample_format()));
    }
    let rank = |f: F| match f {
        F::I32 => 0,
        F::I24 => 1,
        F::F32 => 2,
        F::I16 => 3,
        _ => 9,
    };
    let configs: Vec<_> = dev.supported_input_configs().ok()?.filter(|c| rank(c.sample_format()) < 9).collect();
    let chans = configs.iter().map(|c| c.channels()).filter(|&c| c <= 2).max().or_else(|| configs.iter().map(|c| c.channels()).min())?;
    let best = configs
        .iter()
        .filter(|c| c.channels() == chans)
        .map(|c| (c.max_sample_rate().min(MAX_INPUT_RATE).max(c.min_sample_rate()), c))
        .filter(|(r, c)| *r >= c.min_sample_rate() && *r <= c.max_sample_rate())
        .max_by_key(|(r, c)| (*r, 9 - rank(c.sample_format())))?;
    Some((best.0, chans, best.1.sample_format()))
}

pub fn sample_bits(f: cpal::SampleFormat) -> Option<u16> {
    use cpal::SampleFormat as F;
    match f {
        F::I32 | F::U32 => Some(32),
        F::I24 | F::U24 => Some(24),
        F::I16 | F::U16 => Some(16),
        F::I8 | F::U8 => Some(8),
        _ => None,
    }
}

/// The shared [`super::OutputOpener`] for cpal cards: Hearth's [`crate::playback::LocalSink`].
pub struct CpalOutputs;

impl super::OutputOpener for CpalOutputs {
    fn open(&self, id: &str, clock: crate::clock::RefClock, _mode: super::OutputMode) -> Box<dyn crate::sink::Sink> {
        Box::new(crate::playback::LocalSink::new(id.to_string(), clock))
    }
}
