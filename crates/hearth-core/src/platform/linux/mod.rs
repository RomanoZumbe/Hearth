//! Linux: the platform as Hearth ran before the platform layer, moved here.

mod alsa;
mod cdrom;
mod mpris;
mod system;
mod system_sound;

use std::path::{Path, PathBuf};

use super::Platform;
use super::cdtools::ToolCd;
use super::cpal_audio::{CpalDevices, CpalOutputs};
use super::evdev::EventDir;
use super::serial::UsbSerial;

fn sys_tty() -> bool {
    Path::new("/sys/class/tty").is_dir()
}

pub fn platform() -> Platform {
    Platform {
        audio: Box::new(CpalDevices(alsa::AlsaNaming)),
        outputs: Box::new(CpalOutputs),
        volume: Box::new(alsa::AlsaVolume),
        system_sound: Box::new(system_sound::PipeWireCapture),
        now_playing: Box::new(mpris::Mpris),
        cd: Box::new(ToolCd(cdrom::SrDrives)),
        serial: Box::new(UsbSerial { prefixes: &["ttyACM", "ttyUSB"], can_list: sys_tty }),
        input_events: Box::new(EventDir(PathBuf::from("/dev/input"))),
        display: Box::new(system::Backlight),
        system: Box::new(system::LinuxSystem),
        service: Box::new(system::Signals),
        faked_devices: false,
    }
}
