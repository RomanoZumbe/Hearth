//! Windows: WASAPI through cpal (shared mode) and Hearth's own exclusive-mode sink, the
//! endpoint volume, loopback capture, the computer's names and folders, drive letters and ACLs.
//! The Pi-only parts (buttons, the backlight) aren't offered.

mod audio;
mod com;
mod exclusive;
mod loopback;
mod system;
mod volume;

use super::Platform;
use super::cpal_audio::CpalDevices;
use super::none::{NoCd, NoDisplay, NoInputEvents, NoNowPlaying};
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
        outputs: Box::new(audio::WasapiOutputs),
        volume: Box::new(volume::EndpointVolume),
        system_sound: Box::new(loopback::Loopback),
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
