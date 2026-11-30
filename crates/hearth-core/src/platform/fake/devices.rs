//! Virtual sound cards and inputs from `HEARTH_FAKE_DEVICES=<file.json>`. The file is read
//! again on every listing, so rewriting it simulates hotplug.
//!
//! ```json
//! {"outputs": [{"id": "virtual-1", "name": "Fake DAC", "mixer": "/tmp/mixer.json"}],
//!  "inputs":  [{"id": "virtual-in-1", "name": "Fake line in", "rate": 96000, "bits": 24}]}
//! ```
//!
//! Virtual cards are paced like a sound card and discard the audio; virtual inputs produce an
//! inaudible test pattern (see [`crate::input::pattern`]). An output with `"mixer"` gets a
//! fake mixer whose level lives in that file (`{"volume": 40, "muted": false}`); writing the
//! file simulates someone turning the knob on the machine.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Context, Result};
use serde::Deserialize;

use crate::clock::RefClock;
use crate::devices::{InputDevice, is_virtual};
use crate::mixer::Level;
use crate::platform::{AudioDevices, Mixer, OutputMode, OutputOpener, VolumeControl};
use crate::playback::{DeviceEntry, LocalSink, Negotiated, PullDevice};
use crate::signal::Step;
use crate::sink::Sink;

#[derive(Deserialize, Default)]
pub(crate) struct FakeFile {
    #[serde(default)]
    pub outputs: Vec<FakeOutput>,
    #[serde(default)]
    pub inputs: Vec<InputDevice>,
}

#[derive(Deserialize)]
pub(crate) struct FakeOutput {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub mixer: Option<String>,
    /// The card has an exclusive mode (as on Windows): a paced, silent pulling device.
    #[serde(default)]
    pub exclusive: bool,
}

/// An unreadable file counts as empty (it may be half-written while a test rewrites it; the
/// next poll sees the full file).
fn read(path: &Path) -> FakeFile {
    let text = std::fs::read_to_string(path).unwrap_or_default();
    serde_json::from_str(&text).unwrap_or_default()
}

pub struct FakeDevices(pub PathBuf);

impl AudioDevices for FakeDevices {
    fn outputs(&self, _all: bool) -> Vec<DeviceEntry> {
        read(&self.0).outputs.into_iter().filter(|o| is_virtual(&o.id)).map(|o| DeviceEntry { id: o.id, name: o.name }).collect()
    }

    fn inputs(&self, _all: bool) -> Vec<InputDevice> {
        read(&self.0).inputs.into_iter().filter(|i| is_virtual(&i.id) && i.rate >= 8000 && i.rate <= 384_000 && (1..=8).contains(&i.channels)).map(|i| InputDevice { fake: true, ..i }).collect()
    }

    fn max_rate(&self, _id: &str) -> u32 {
        0
    }

    fn route_step(&self, _id: &str) -> Step {
        Step::new("mixer", None, "Virtual device").detail("silent test device, paced like a sound card")
    }

    fn direct(&self, _id: &str) -> bool {
        false
    }
}

/// Opens fake cards; those marked `"exclusive"` can be opened in exclusive mode.
pub struct FakeOutputs(pub PathBuf);

impl OutputOpener for FakeOutputs {
    fn open(&self, id: &str, clock: RefClock, mode: OutputMode) -> Box<dyn Sink> {
        if mode == OutputMode::Exclusive && self.exclusive_available(id) {
            return Box::new(LocalSink::with_device(id.to_string(), clock, Arc::new(FakeExclusive)));
        }
        Box::new(LocalSink::new(id.to_string(), clock))
    }

    fn exclusive_available(&self, id: &str) -> bool {
        read(&self.0).outputs.iter().any(|o| o.id == id && o.exclusive)
    }
}

/// A fake exclusive-mode card: takes every format unchanged, pulls in real time, discards.
struct FakeExclusive;

impl PullDevice for FakeExclusive {
    fn negotiate(&self, _id: &str, want: crate::format::Format) -> Result<Negotiated> {
        Ok(Negotiated {
            format: want,
            bits: Some(24),
            run: Box::new(move |mut pull, stop, ready| {
                let _ = ready.send(Ok(()));
                let start = std::time::Instant::now();
                let mut done = 0u64;
                let mut buf = vec![0f32; want.rate as usize / 100 * want.channels as usize];
                while stop.try_recv().is_err() {
                    let due = (start.elapsed().as_secs_f64() * want.rate as f64) as u64;
                    while done + (buf.len() / want.channels as usize) as u64 <= due {
                        pull.fill(&mut buf, 10_000_000);
                        done += (buf.len() / want.channels as usize) as u64;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
            }),
        })
    }

    fn route_step(&self, bit_perfect: bool) -> Step {
        Step::new("mixer", None, if bit_perfect { "bit-perfect (exclusive)" } else { "Exclusive" }).detail("test device in exclusive mode, silent")
    }
}

/// The fake mixers of fake cards.
pub struct FakeVolume(pub PathBuf);

impl VolumeControl for FakeVolume {
    fn find(&self, dev_id: &str) -> Option<Arc<dyn Mixer>> {
        let file = read(&self.0).outputs.into_iter().find(|o| o.id == dev_id)?.mixer?;
        Some(Arc::new(FileMixer(file.into())))
    }
}

/// A test mixer kept in a file.
#[derive(Debug)]
pub struct FileMixer(pub PathBuf);

impl Mixer for FileMixer {
    fn describe(&self) -> String {
        "test mixer".into()
    }

    fn is_system(&self) -> bool {
        false
    }

    fn get(&self) -> Result<Level> {
        let t = std::fs::read_to_string(&self.0).with_context(|| format!("reading {}", self.0.display()))?;
        let l: Level = serde_json::from_str(&t)?;
        Ok(Level { volume: l.volume.min(100), ..l })
    }

    fn set(&self, l: Level) -> Result<()> {
        let tmp = self.0.with_extension("tmp");
        std::fs::write(&tmp, serde_json::to_string(&Level { volume: l.volume.min(100), muted: l.muted })?)?;
        std::fs::rename(&tmp, &self.0)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fake_file_parses_with_defaults() {
        let f: FakeFile = serde_json::from_str(r#"{"inputs":[{"id":"virtual-in-1","name":"X","drift_ppm":500}]}"#).unwrap();
        assert_eq!((f.inputs[0].rate, f.inputs[0].channels, f.inputs[0].bits, f.inputs[0].drift_ppm), (48000, 2, None, 500));
        assert!(f.outputs.is_empty());
    }

    #[test]
    fn devices_and_mixers_from_the_file() {
        let dir = std::env::temp_dir().join(format!("hearth-fakedev-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (list, mixer) = (dir.join("devices.json"), dir.join("mixer.json"));
        std::fs::write(&mixer, r#"{"volume": 40}"#).unwrap();
        std::fs::write(
            &list,
            format!(r#"{{"outputs":[{{"id":"virtual-1","name":"A","mixer":{:?}}},{{"id":"alsa:hw:0","name":"real"}}],"inputs":[{{"id":"virtual-in-1","name":"I"}},{{"id":"virtual-in-2","name":"bad","rate":1}}]}}"#, mixer.to_string_lossy()),
        )
        .unwrap();
        let d = FakeDevices(list.clone());
        assert_eq!(d.outputs(false).iter().map(|o| o.id.as_str()).collect::<Vec<_>>(), ["virtual-1"], "only virtual cards");
        let ins = d.inputs(false);
        assert_eq!(ins.len(), 1);
        assert!(ins[0].fake);
        let v = FakeVolume(list);
        assert!(v.find("virtual-2").is_none());
        let m = v.find("virtual-1").unwrap();
        assert_eq!(m.get().unwrap(), Level { volume: 40, muted: false });
        m.set(Level { volume: 120, muted: true }).unwrap();
        assert_eq!(m.get().unwrap(), Level { volume: 100, muted: true });
        let _ = std::fs::remove_dir_all(&dir);
    }
}
