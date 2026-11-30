//! The test doubles, for every system. Each replaces one interface when its variable is set;
//! with it set, the real devices behind that interface are never touched.
//!
//! - `HEARTH_FAKE_DEVICES=<file.json>`: sound cards and inputs ([`devices`]), and their mixers.
//! - `HEARTH_CAPTURE_CMD`: system sound from a command (raw s16le 48 kHz stereo on stdout).
//! - `HEARTH_SERIAL_DEVICES=<file.json>`: USB serial ports ([`serial`]).
//! - `HEARTH_INPUT_DIR`: a folder of input event files instead of `/dev/input`.
//! - `HEARTH_CD_DEVICES`: CD drives (paths, comma separated), read with libcdio's programs
//!   (their own variables, `HEARTH_CDINFO` and friends, point at fakes);
//!   `HEARTH_CD_STATUS_DIR/<id>.inserted` says a disc is in.
//! - `HEARTH_FAKE_NOW_PLAYING=<file.json>`: what the media player plays ([`now_playing`]).

pub mod devices;
pub mod now_playing;
pub mod serial;

use std::path::PathBuf;
use std::process::Stdio;

use anyhow::{Result, anyhow};

use super::cdtools::{ListedDrives, ToolCd};
use super::evdev::EventDir;
use super::{Capture, Platform, SystemSound};

/// Put the fakes the environment asks for in place.
pub fn apply(p: &mut Platform) {
    if let Some(f) = std::env::var_os("HEARTH_FAKE_DEVICES") {
        let file = PathBuf::from(f);
        p.audio = Box::new(devices::FakeDevices(file.clone()));
        p.volume = Box::new(devices::FakeVolume(file.clone()));
        p.outputs = Box::new(devices::FakeOutputs(file));
        p.faked_devices = true;
    }
    if let Ok(cmd) = std::env::var("HEARTH_CAPTURE_CMD") {
        p.system_sound = Box::new(CommandCapture(cmd));
    }
    if let Some(f) = std::env::var_os("HEARTH_SERIAL_DEVICES") {
        p.serial = Box::new(serial::FakeSerial(PathBuf::from(f)));
    }
    if let Some(d) = std::env::var_os("HEARTH_INPUT_DIR") {
        p.input_events = Box::new(EventDir(PathBuf::from(d)));
    }
    if let Ok(list) = std::env::var("HEARTH_CD_DEVICES") {
        let paths = list.split(',').map(str::trim).filter(|s| !s.is_empty()).map(PathBuf::from).collect();
        p.cd = Box::new(ToolCd(ListedDrives { paths, status_dir: std::env::var_os("HEARTH_CD_STATUS_DIR").map(PathBuf::from) }));
    }
    if let Some(f) = std::env::var_os("HEARTH_FAKE_NOW_PLAYING") {
        p.now_playing = Box::new(now_playing::FakeNowPlaying(PathBuf::from(f)));
    }
}

/// System sound from a command line (run by the system's shell).
pub struct CommandCapture(pub String);

impl SystemSound for CommandCapture {
    fn available(&self) -> bool {
        true
    }

    fn needs(&self) -> &str {
        "HEARTH_CAPTURE_CMD"
    }

    fn open(&self) -> Result<Capture> {
        let child =
            super::current().system.shell_exec(&self.0).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().map_err(|e| anyhow!("HEARTH_CAPTURE_CMD failed to start: {e}"))?;
        Capture::from_child(child)
    }
}
