//! Windows: WASAPI through cpal, the computer's names and folders, drive letters and ACLs.
//! The Pi-only parts (buttons, the backlight) aren't offered.

mod audio;
#[allow(dead_code)]
mod com;
mod system;

use super::Platform;
use super::cpal_audio::{CpalDevices, CpalOutputs};
use super::none::{NoCd, NoDisplay, NoInputEvents, NoNowPlaying, NoSystemSound, NoVolume};
use super::serial::UsbSerial;

fn never() -> bool {
    false
}

/// Stop requests come from Ctrl+C (the caller's) for now.
struct Console;

impl super::Service for Console {
    fn on_stop(&self, _f: Box<dyn Fn() + Send + Sync>) {}
}

pub fn platform() -> Platform {
    Platform {
        audio: Box::new(CpalDevices(audio::WasapiNaming)),
        outputs: Box::new(CpalOutputs),
        volume: Box::new(NoVolume),
        system_sound: Box::new(NoSystemSound("Windows audio capture")),
        now_playing: Box::new(NoNowPlaying),
        cd: Box::new(NoCd),
        serial: Box::new(UsbSerial { prefixes: &[], can_list: never }),
        input_events: Box::new(NoInputEvents),
        display: Box::new(NoDisplay),
        system: Box::new(system::WindowsSystem),
        service: Box::new(Console),
        faked_devices: false,
    }
}
