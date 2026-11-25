//! Sound cards and audio inputs on this machine: listing, and watching for devices that are
//! plugged in or removed. Used the same way by the server (its own devices) and the bridge.
//!
//! `HEARTH_FAKE_DEVICES=<file.json>` replaces the real devices with virtual ones (tests): the
//! file is read again on every listing, so rewriting it simulates hotplug.
//!
//! ```json
//! {"outputs": [{"id": "virtual-1", "name": "Fake DAC"}],
//!  "inputs":  [{"id": "virtual-in-1", "name": "Fake line in", "rate": 96000, "bits": 24}]}
//! ```
//!
//! Virtual cards are paced like a sound card and discard the audio; virtual inputs produce an
//! inaudible test pattern (see [`crate::input::pattern`]). Real devices are never opened when
//! the fake list is active.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use cpal::traits::{DeviceTrait, HostTrait};
use serde::{Deserialize, Serialize};

use crate::playback::{self, DeviceEntry};

/// Highest capture rate picked automatically for a direct hardware input.
pub const MAX_INPUT_RATE: u32 = 192_000;

/// An audio input (line in, microphone, USB ADC) as it will be captured.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InputDevice {
    pub id: String,
    pub name: String,
    /// Capture rate: the device's best native rate (direct hardware) or its default (shared).
    #[serde(default = "default_rate")]
    pub rate: u32,
    #[serde(default = "default_channels")]
    pub channels: u16,
    /// Sample size the device delivers; `None` for float.
    #[serde(default)]
    pub bits: Option<u16>,
    /// Fake devices only: how much faster (ppm, may be negative) the virtual clock runs than
    /// this machine's, to test drift correction.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub drift_ppm: i32,
    /// A virtual input from `HEARTH_FAKE_DEVICES`.
    #[serde(skip)]
    pub fake: bool,
}

fn default_rate() -> u32 {
    48_000
}
fn default_channels() -> u16 {
    2
}
fn is_zero(v: &i32) -> bool {
    *v == 0
}

#[derive(Deserialize, Default)]
struct FakeFile {
    #[serde(default)]
    outputs: Vec<FakeOutput>,
    #[serde(default)]
    inputs: Vec<InputDevice>,
}

#[derive(Deserialize)]
struct FakeOutput {
    id: String,
    name: String,
    /// A file holding a fake mixer level (see [`crate::mixer`]).
    #[serde(default)]
    mixer: Option<String>,
}

/// The fake device list, if `HEARTH_FAKE_DEVICES` is set. An unreadable file counts as empty
/// (it may be half-written while a test rewrites it; the next poll sees the full file).
fn fake() -> Option<FakeFile> {
    let path = std::env::var_os("HEARTH_FAKE_DEVICES")?;
    let text = std::fs::read_to_string(path).unwrap_or_default();
    Some(serde_json::from_str(&text).unwrap_or_default())
}

/// Whether fake devices replace the real ones.
pub fn faked() -> bool {
    std::env::var_os("HEARTH_FAKE_DEVICES").is_some()
}

/// The fake mixer file of a fake card, if it has one.
pub fn fake_mixer(dev_id: &str) -> Option<std::path::PathBuf> {
    fake()?.outputs.into_iter().find(|o| o.id == dev_id)?.mixer.map(Into::into)
}

/// A card id that is played by the virtual (paced, silent) device.
pub fn is_virtual(id: &str) -> bool {
    id == "virtual" || id.starts_with("virtual-")
}

/// Sound cards. `all`: also ALSA plugin aliases (see `playback::list_devices`).
pub fn outputs(all: bool) -> Vec<DeviceEntry> {
    match fake() {
        Some(f) => f.outputs.into_iter().filter(|o| is_virtual(&o.id)).map(|o| DeviceEntry { id: o.id, name: o.name }).collect(),
        None => playback::list_devices(all),
    }
}

/// Audio inputs. Listing doesn't record anything; a device's capabilities are read once when
/// it first appears and remembered.
pub fn inputs(all: bool) -> Vec<InputDevice> {
    if let Some(f) = fake() {
        return f
            .inputs
            .into_iter()
            .filter(|i| is_virtual(&i.id) && i.rate >= 8000 && i.rate <= 384_000 && (1..=8).contains(&i.channels))
            .map(|i| InputDevice { fake: true, ..i })
            .collect();
    }
    let host = cpal::default_host();
    let devices = match host.input_devices() {
        Ok(d) => d,
        Err(e) => {
            tracing::warn!("cannot enumerate audio inputs: {e}");
            return Vec::new();
        }
    };
    static KNOWN: OnceLock<Mutex<HashMap<String, Option<InputDevice>>>> = OnceLock::new();
    let known = KNOWN.get_or_init(Default::default);
    let mut out = Vec::new();
    for dev in devices {
        let Ok(id) = dev.id() else { continue };
        let id = id.to_string();
        if !playback::wanted(&id, all) {
            continue;
        }
        let cached = known.lock().unwrap().get(&id).cloned();
        let info = match cached {
            Some(i) => i,
            None => {
                let i = describe(&dev, &id);
                known.lock().unwrap().insert(id.clone(), i.clone());
                i
            }
        };
        out.extend(info);
    }
    let dup = playback::duplicates(out.iter().map(|d| d.id.as_str()));
    out.retain(|d| !dup.contains(&d.id));
    out
}

/// Name and capture format of a real input (`None` if it has no usable configuration).
fn describe(dev: &cpal::Device, id: &str) -> Option<InputDevice> {
    let mut name = playback::tidy_name(&dev.description().map(|d| d.name().to_string()).unwrap_or_else(|_| id.to_string()));
    if id == "alsa:default" {
        // ALSA describes the default PCM as an output ("Default ALSA Output (currently
        // PipeWire Media Server)"); as an input it's the system mixer's default source.
        name = if name.contains("PipeWire") { "System Input (PipeWire)".into() } else { "System Input".into() };
    }
    let (rate, channels, format) = pick_input_config(dev, id)?;
    Some(InputDevice { id: id.to_string(), name, rate, channels, bits: sample_bits(format), drift_ppm: 0, fake: false })
}

/// The configuration an input is captured with: on direct hardware the highest rate up to
/// [`MAX_INPUT_RATE`] (the converter's native best), stereo when possible, the widest integer
/// format; on shared devices (system mixer) the default, since the mixer would resample.
pub(crate) fn pick_input_config(dev: &cpal::Device, id: &str) -> Option<(u32, u16, cpal::SampleFormat)> {
    use cpal::SampleFormat as F;
    let direct = id.contains(":hw:") || id.starts_with("hw:");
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

pub(crate) fn sample_bits(f: cpal::SampleFormat) -> Option<u16> {
    use cpal::SampleFormat as F;
    match f {
        F::I32 | F::U32 => Some(32),
        F::I24 | F::U24 => Some(24),
        F::I16 | F::U16 => Some(16),
        F::I8 | F::U8 => Some(8),
        _ => None,
    }
}

/// What changed between two listings.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Changes {
    pub added_outputs: Vec<DeviceEntry>,
    pub removed_outputs: Vec<String>,
    pub added_inputs: Vec<InputDevice>,
    pub removed_inputs: Vec<String>,
}

impl Changes {
    pub fn is_empty(&self) -> bool {
        self.added_outputs.is_empty() && self.removed_outputs.is_empty() && self.added_inputs.is_empty() && self.removed_inputs.is_empty()
    }
}

/// A listing of both kinds of devices.
#[derive(Debug, Default, Clone)]
pub struct Snapshot {
    pub outputs: Vec<DeviceEntry>,
    pub inputs: Vec<InputDevice>,
}

impl Snapshot {
    pub fn take(outputs: bool, inputs: bool, all: bool) -> Self {
        Self {
            outputs: if outputs { self::outputs(all) } else { Vec::new() },
            inputs: if inputs { self::inputs(all) } else { Vec::new() },
        }
    }

    /// Devices in `next` that aren't in `self` and the other way round. An input whose
    /// capture format changed counts as removed and added again.
    pub fn diff(&self, next: &Snapshot) -> Changes {
        let has_out = |list: &[DeviceEntry], id: &str| list.iter().any(|d| d.id == id);
        Changes {
            added_outputs: next.outputs.iter().filter(|d| !has_out(&self.outputs, &d.id)).cloned().collect(),
            removed_outputs: self.outputs.iter().filter(|d| !has_out(&next.outputs, &d.id)).map(|d| d.id.clone()).collect(),
            added_inputs: next.inputs.iter().filter(|d| !self.inputs.contains(d)).cloned().collect(),
            removed_inputs: self.inputs.iter().filter(|d| !next.inputs.contains(d)).map(|d| d.id.clone()).collect(),
        }
    }
}

/// Polls the device lists every `every` (ALSA has no hotplug events in cpal) and calls
/// `on_change` with what changed since `initial`. Runs for the life of the process.
pub fn watch(initial: Snapshot, outputs: bool, inputs: bool, all: bool, every: Duration, mut on_change: impl FnMut(&Changes) + Send + 'static) {
    let _ = std::thread::Builder::new().name("devices".into()).spawn(move || {
        let mut last = initial;
        loop {
            std::thread::sleep(every);
            let next = Snapshot::take(outputs, inputs, all);
            let changes = last.diff(&next);
            if !changes.is_empty() {
                for d in &changes.added_outputs {
                    tracing::info!("sound card added: {} ({})", d.name, d.id);
                }
                for id in &changes.removed_outputs {
                    tracing::info!("sound card removed: {id}");
                }
                for d in &changes.added_inputs {
                    tracing::info!("audio input added: {} ({})", d.name, d.id);
                }
                for id in &changes.removed_inputs {
                    tracing::info!("audio input removed: {id}");
                }
                on_change(&changes);
            }
            last = next;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(id: &str, rate: u32) -> InputDevice {
        InputDevice { id: id.into(), name: id.into(), rate, channels: 2, bits: Some(24), drift_ppm: 0, fake: true }
    }

    #[test]
    fn diff_finds_added_removed_and_changed() {
        let out = |id: &str| DeviceEntry { id: id.into(), name: id.into() };
        let a = Snapshot { outputs: vec![out("virtual-1"), out("virtual-2")], inputs: vec![input("virtual-in-1", 48000), input("virtual-in-2", 96000)] };
        let b = Snapshot { outputs: vec![out("virtual-2"), out("virtual-3")], inputs: vec![input("virtual-in-1", 48000), input("virtual-in-2", 192000)] };
        let c = a.diff(&b);
        assert_eq!(c.added_outputs.iter().map(|d| d.id.as_str()).collect::<Vec<_>>(), ["virtual-3"]);
        assert_eq!(c.removed_outputs, ["virtual-1"]);
        assert_eq!(c.added_inputs, [input("virtual-in-2", 192000)]);
        assert_eq!(c.removed_inputs, ["virtual-in-2"]);
        assert!(a.diff(&a).is_empty());
    }

    #[test]
    fn fake_file_parses_with_defaults() {
        let f: FakeFile = serde_json::from_str(r#"{"inputs":[{"id":"virtual-in-1","name":"X","drift_ppm":500}]}"#).unwrap();
        assert_eq!((f.inputs[0].rate, f.inputs[0].channels, f.inputs[0].bits, f.inputs[0].drift_ppm), (48000, 2, None, 500));
        assert!(f.outputs.is_empty());
        assert!(is_virtual("virtual") && is_virtual("virtual-in-1") && !is_virtual("alsa:hw:CARD=0,DEV=0"));
    }
}
