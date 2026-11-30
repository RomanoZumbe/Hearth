//! Windows: WASAPI through cpal (shared mode) and Hearth's own exclusive-mode sink, the
//! endpoint volume, loopback capture, media sessions, the native CD reader, USB serial ports,
//! the computer's names and folders, drive letters and ACLs.
//! The Pi-only parts (buttons, the backlight) aren't offered.

mod audio;
mod cdrom;
mod com;
mod exclusive;
mod loopback;
mod media;
mod system;
mod volume;

use super::Platform;
use super::cpal_audio::CpalDevices;
use super::none::{NoDisplay, NoInputEvents};
use super::serial::UsbSerial;

fn always() -> bool {
    true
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
        now_playing: Box::new(media::MediaSessions),
        cd: Box::new(cdrom::NativeCd),
        serial: Box::new(UsbSerial { prefixes: &[], can_list: always }),
        input_events: Box::new(NoInputEvents),
        display: Box::new(NoDisplay),
        system: Box::new(system::WindowsSystem),
        service: Box::new(Console),
        faked_devices: false,
    }
}
