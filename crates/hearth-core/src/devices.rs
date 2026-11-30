//! Sound cards and audio inputs on this machine: listing, and watching for devices that are
//! plugged in or removed. Used the same way by the server (its own devices) and the bridge.
//!
//! The devices come from the platform ([`crate::platform::AudioDevices`]);
//! `HEARTH_FAKE_DEVICES=<file.json>` replaces them with virtual ones (tests, see
//! [`crate::platform::fake::devices`]). Real devices are never opened when the fake list is
//! active.

use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::playback::DeviceEntry;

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

/// A card id that is played by the virtual (paced, silent) device.
pub fn is_virtual(id: &str) -> bool {
    id == "virtual" || id.starts_with("virtual-")
}

/// Sound cards. `all`: also aliases a system normally hides (ALSA plugin devices).
pub fn outputs(all: bool) -> Vec<DeviceEntry> {
    crate::platform::current().audio.outputs(all)
}

/// Audio inputs. Listing doesn't record anything; a device's capabilities are read once when
/// it first appears and remembered.
pub fn inputs(all: bool) -> Vec<InputDevice> {
    crate::platform::current().audio.inputs(all)
}

/// Whether fake devices replace the real ones (`HEARTH_FAKE_DEVICES`).
pub fn faked() -> bool {
    crate::platform::current().faked_devices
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
        Self { outputs: if outputs { self::outputs(all) } else { Vec::new() }, inputs: if inputs { self::inputs(all) } else { Vec::new() } }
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
    fn virtual_ids() {
        assert!(is_virtual("virtual") && is_virtual("virtual-in-1") && !is_virtual("alsa:hw:CARD=0,DEV=0"));
    }
}
