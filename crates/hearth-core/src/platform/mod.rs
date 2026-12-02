//! The platform layer: everything that depends on the operating system, behind one interface
//! per concern. The rest of Hearth (server and bridge) uses only these traits through
//! [`current()`] and doesn't know which system it runs on.
//!
//! - `linux/`: ALSA names and mixers, PipeWire/PulseAudio capture, MPRIS, sysfs, systemd.
//! - `windows/`: WASAPI, endpoint volume, media sessions, `DeviceIoControl`, the service
//!   manager.
//! - `fake/`: the test doubles (`HEARTH_FAKE_DEVICES` and friends). They replace single
//!   interfaces at run time when their variable is set, the same way on every system.
//! - Shared by Linux and Windows: [`cpal_audio`] (sound cards through cpal), [`serial`] (the
//!   `serialport` crate), [`cdtools`] (libcdio's programs), [`evdev`] (input event records).
//!
//! Rule: no `cfg(target_os)` and no OS paths outside this folder
//! (`tools/check_platform_code.sh` checks it). A feature a system doesn't have answers
//! "not available"; callers hide it.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};

use anyhow::Result;

use crate::clock::RefClock;
use crate::devices::InputDevice;
use crate::mixer::Level;
use crate::playback::DeviceEntry;
use crate::signal::Step;
use crate::sink::Sink;

pub mod cdread;
pub mod cdtools;
pub mod cpal_audio;
pub mod evdev;
pub mod fake;
pub mod serial;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
use linux as os;

#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows as os;

#[cfg(not(any(target_os = "linux", windows)))]
compile_error!("Hearth builds for Linux and Windows");

// ---------- audio ----------

/// Sound cards and audio inputs on this machine.
pub trait AudioDevices: Send + Sync {
    /// Sound cards. `all`: also aliases a system normally hides (ALSA plugin devices).
    fn outputs(&self, all: bool) -> Vec<DeviceEntry>;
    /// Audio inputs, with the format each will be captured in.
    fn inputs(&self, all: bool) -> Vec<InputDevice>;
    /// The highest sample rate a card supports (0 if unknown).
    fn max_rate(&self, id: &str) -> u32;
    /// How a real card is reached, for the signal path ("Direct hardware access", "System
    /// mixer", …).
    fn route_step(&self, id: &str) -> Step;
    /// Whether the card or input is reached directly, without a system mixer in between
    /// (inputs are then captured at their best native rate).
    fn direct(&self, id: &str) -> bool;
}

/// How a card is opened.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum OutputMode {
    /// Like any app (through the system's mixer where there is one).
    #[default]
    Shared,
    /// The card for Hearth alone, the stream's format unchanged where the card supports it.
    Exclusive,
}

/// Opens a [`Sink`] for a card.
pub trait OutputOpener: Send + Sync {
    fn open(&self, id: &str, clock: RefClock, mode: OutputMode) -> Box<dyn Sink>;
    /// Whether the card has [`OutputMode::Exclusive`] as a mode of its own (on Linux, `hw:`
    /// devices are always exclusive and the rest always shared).
    fn exclusive_available(&self, _id: &str) -> bool {
        false
    }
}

/// A card's own volume, or the system volume.
pub trait Mixer: Send + Sync + std::fmt::Debug {
    /// Shown in Hearth, e.g. "card mixer “PCM”" or "system volume (PipeWire)".
    fn describe(&self) -> String;
    /// The machine's system volume (affects everything playing there).
    fn is_system(&self) -> bool;
    fn get(&self) -> Result<Level>;
    fn set(&self, l: Level) -> Result<()>;
}

/// Finds a card's volume control.
pub trait VolumeControl: Send + Sync {
    fn find(&self, dev_id: &str) -> Option<Arc<dyn Mixer>>;
}

/// A running system-sound capture: raw s16le, 48 kHz stereo. Stops when dropped.
pub struct Capture {
    reader: Option<Box<dyn Read + Send>>,
    stop: Option<Box<dyn FnOnce() + Send>>,
}

impl Capture {
    pub fn new(reader: Box<dyn Read + Send>, stop: impl FnOnce() + Send + 'static) -> Self {
        Self { reader: Some(reader), stop: Some(Box::new(stop)) }
    }

    /// The audio (once).
    pub fn take_reader(&mut self) -> Option<Box<dyn Read + Send>> {
        self.reader.take()
    }

    /// A capture from a program writing the audio to its stdout; ended by killing it.
    pub fn from_child(mut child: std::process::Child) -> Result<Self> {
        let out = child.stdout.take().ok_or_else(|| anyhow::anyhow!("capture has no stdout"))?;
        Ok(Self::new(Box::new(out), move || {
            let _ = child.kill();
            let _ = child.wait();
        }))
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        if let Some(s) = self.stop.take() {
            s();
        }
    }
}

/// What the machine plays on its default output.
pub trait SystemSound: Send + Sync {
    fn available(&self) -> bool;
    /// What is used, or would be needed, for messages ("pw-record or parec").
    fn needs(&self) -> &str;
    fn open(&self) -> Result<Capture>;
}

/// What the desktop's media player plays.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Track {
    pub player: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub duration_ms: Option<u64>,
    pub position_ms: Option<u64>,
    pub playing: bool,
    pub art_url: Option<String>,
}

pub trait NowPlaying: Send + Sync {
    /// The first player that plays, else the first paused one with a track.
    fn now_playing(&self) -> Option<Track>;
    /// Where it comes from, for the server ("mpris").
    fn source(&self) -> &'static str;
}

// ---------- CD drives ----------

/// A CD drive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CdDrive {
    /// Stable short id ("sr0", "D").
    pub id: String,
    /// The device to open ("/dev/sr0", `\\.\D:`).
    pub path: PathBuf,
}

/// A track being read: raw 16-bit stereo PCM (44.1 kHz, little endian) from [`Read`].
pub trait TrackRead: Read + Send {
    /// Read problems so far (re-reads that didn't agree, skips).
    fn problems(&self) -> u32;
    /// Called after the last byte: whether the read as a whole worked, and its problems.
    fn finish(self: Box<Self>) -> Result<u32>;
}

pub trait CdDrives: Send + Sync {
    /// Whether this machine can rip.
    fn available(&self) -> bool;
    /// Whether it can rip, checked again now (the programs it needs may have been installed).
    fn recheck(&self) -> bool {
        self.available()
    }
    fn drives(&self) -> Vec<CdDrive>;
    /// The drive's vendor and model, for showing.
    fn name(&self, d: &CdDrive) -> String;
    fn disc_present(&self, d: &CdDrive) -> bool;
    fn eject(&self, d: &CdDrive) -> bool;
    /// The disc's table of contents and CD-Text, as libcdio's `cd-info` prints them (the
    /// server parses that; bridges send it as it is).
    fn toc(&self, d: &CdDrive) -> Result<String>;
    /// Read one track. `secure`: re-read until reads agree; `offset`: the drive's read offset
    /// in samples.
    fn read_track(&self, d: &CdDrive, track: u32, secure: bool, offset: Option<i32>) -> Result<Box<dyn TrackRead>>;
}

// ---------- serial ports ----------

/// A USB serial port.
#[derive(Debug, Clone, PartialEq)]
pub struct SerialPortInfo {
    /// Lowercase 4-digit hex.
    pub vid: String,
    pub pid: String,
    pub serial: String,
    pub manufacturer: String,
    pub product: String,
    /// The port's short name ("ttyACM0", "COM3").
    pub port: String,
    /// What to open.
    pub path: PathBuf,
    /// Tests: DTR/RTS changes are written here (a pty has no modem lines).
    pub lines_log: Option<PathBuf>,
    /// Tests: a flash image is written here instead of to a chip.
    pub flash_out: Option<PathBuf>,
}

/// An open serial port.
pub trait SerialLink: Send + Sync {
    /// A reader (reads wait at most 0.1 s, so the reader notices a close).
    fn reader(&self) -> Result<Box<dyn Read + Send>>;
    fn writer(&self) -> Result<Box<dyn Write + Send>>;
    fn set_baud(&self, baud: u32) -> Result<()>;
    fn set_lines(&self, dtr: Option<bool>, rts: Option<bool>) -> Result<()>;
}

pub trait SerialPorts: Send + Sync {
    fn available(&self) -> bool;
    fn list(&self) -> Vec<SerialPortInfo>;
    /// Open raw 8N1 at `baud`.
    fn open(&self, p: &SerialPortInfo, baud: u32) -> Result<Box<dyn SerialLink>>;
}

// ---------- buttons and screens ----------

/// One input event (Linux `struct input_event` without its time; the codes are Linux's).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InputEvent {
    pub kind: u16,
    pub code: u16,
    pub value: i32,
}

/// Buttons, a knob, an IR remote, media keys.
pub trait InputEvents: Send + Sync {
    fn available(&self) -> bool;
    /// Read every input device, now and as they appear, and call `f` for every event.
    fn start(&self, f: Arc<dyn Fn(&InputEvent) + Send + Sync>);
}

pub trait Display: Send + Sync {
    /// Whether the machine has a screen backlight it can dim.
    fn has_backlight(&self) -> bool;
}

// ---------- the system ----------

pub trait System: Send + Sync {
    /// This machine's name.
    fn hostname(&self) -> Option<String>;
    /// A stable id of this machine (to notice a bridge next to the server).
    fn machine_id(&self) -> Option<String>;
    /// Where per-user state goes (the bridge's state file), if known.
    fn state_dir(&self) -> Option<PathBuf>;
    /// Where Hearth keeps its data when nothing else says so (`None`: `./data`).
    fn default_data_dir(&self) -> Option<PathBuf>;
    /// The folders the setup's folder browser starts from.
    fn browse_roots(&self) -> Vec<PathBuf>;
    /// Folders it never shows (system folders).
    fn hidden_folders(&self) -> Vec<PathBuf>;
    /// Write a file only Hearth (and administrators) may read.
    fn write_private(&self, path: &Path, data: &[u8]) -> Result<()>;
    /// Whether only Hearth may read the file.
    fn is_private(&self, path: &Path) -> bool;
    /// Free bytes on the disk holding `path` (an existing folder).
    fn free_bytes(&self, path: &Path) -> Option<u64>;
    /// Whether this process may write into the folder.
    fn writable(&self, dir: &Path) -> bool;
    /// Make a file executable.
    fn make_executable(&self, path: &Path) -> Result<()>;
    /// A command line run by the system's shell.
    fn shell(&self, cmd: &str) -> std::process::Command;
    /// A command line run by the shell, the shell replaced by the program where it can be (so
    /// stopping the child stops the program).
    fn shell_exec(&self, cmd: &str) -> std::process::Command {
        self.shell(cmd)
    }
    /// Make a child process end when Hearth ends.
    fn end_with_parent(&self, cmd: &mut std::process::Command);
    /// Programs that can show the Spotify page (a Chromium-like browser with Widevine).
    fn browsers(&self) -> Vec<String>;
    /// The name of this machine type for bridge updates ("x86_64", "aarch64"; Windows:
    /// "x86_64_windows"): the server offers the build of that name.
    fn build_arch(&self) -> String {
        std::env::consts::ARCH.to_string()
    }
    /// Where a service keeps its data when nothing else says so.
    fn service_data_dir(&self, _name: &str) -> Option<PathBuf> {
        None
    }
    /// Whether file names on this system ignore case (the scanner and watcher then compare so).
    fn case_insensitive_paths(&self) -> bool {
        false
    }
    /// Whether a folder is on a network share whose change notices can't be trusted (it then
    /// gets the periodic rescan).
    fn unreliable_watch(&self, _dir: &Path) -> bool {
        false
    }
}

/// A system service to set up (`hearth service install`).
#[derive(Debug, Clone, PartialEq)]
pub struct ServiceSpec {
    /// "Hearth", "HearthBridge".
    pub name: String,
    pub display_name: String,
    pub description: String,
    /// The program's arguments when the service manager starts it.
    pub args: Vec<String>,
    /// A folder only the service (and administrators) may use: its data.
    pub data_dir: Option<PathBuf>,
}

/// Starting and stopping.
pub trait Service: Send + Sync {
    /// Call `f` when the system asks Hearth to stop (SIGTERM, the service manager). Ctrl+C is
    /// the caller's.
    fn on_stop(&self, f: Box<dyn Fn() + Send + Sync>);
    /// Run `main` as a service when the service manager started this process, else directly.
    /// `name`: the service's name.
    fn run(&self, _name: &str, main: Box<dyn FnOnce() + Send>) {
        main()
    }
    /// Set the service up (it starts with the machine). Not every system: Linux uses the
    /// systemd units of `install.sh`.
    fn install(&self, _spec: &ServiceSpec) -> Result<()> {
        anyhow::bail!("on this system Hearth's service is set up by install.sh (systemd)")
    }
    fn uninstall(&self, _name: &str) -> Result<()> {
        anyhow::bail!("on this system Hearth's service is removed by uninstall.sh")
    }
    fn start(&self, _name: &str) -> Result<()> {
        anyhow::bail!("on this system: systemctl start")
    }
    fn stop(&self, _name: &str) -> Result<()> {
        anyhow::bail!("on this system: systemctl stop")
    }
    /// A line for the system's own log (Windows: the Event Log). Elsewhere the journal already
    /// has Hearth's output.
    fn log_event(&self, _source: &str, _error: bool, _text: &str) {}
}

// ---------- the set ----------

/// One implementation of every interface.
pub struct Platform {
    pub audio: Box<dyn AudioDevices>,
    pub outputs: Box<dyn OutputOpener>,
    pub volume: Box<dyn VolumeControl>,
    pub system_sound: Box<dyn SystemSound>,
    pub now_playing: Box<dyn NowPlaying>,
    pub cd: Box<dyn CdDrives>,
    pub serial: Box<dyn SerialPorts>,
    pub input_events: Box<dyn InputEvents>,
    pub display: Box<dyn Display>,
    pub system: Box<dyn System>,
    pub service: Box<dyn Service>,
    /// Fake devices replace the real ones (`HEARTH_FAKE_DEVICES`).
    pub faked_devices: bool,
}

/// This system's implementations, with the fakes the environment asks for in their place.
pub fn current() -> &'static Platform {
    static P: OnceLock<Platform> = OnceLock::new();
    P.get_or_init(|| {
        let mut p = os::platform();
        fake::apply(&mut p);
        p
    })
}

/// A program on the PATH (`name` as given, plus the system's executable suffix).
pub fn on_path(name: &str) -> bool {
    let exe = format!("{name}{}", std::env::consts::EXE_SUFFIX);
    std::env::var_os("PATH").is_some_and(|p| std::env::split_paths(&p).any(|d| d.join(name).is_file() || d.join(&exe).is_file()))
}

/// The usual "not here" implementations, for features a system doesn't offer.
pub mod none {
    use super::*;

    pub struct NoSystemSound(pub &'static str);
    impl SystemSound for NoSystemSound {
        fn available(&self) -> bool {
            false
        }
        fn needs(&self) -> &str {
            self.0
        }
        fn open(&self) -> Result<Capture> {
            anyhow::bail!("system sound can't be captured here ({})", self.0)
        }
    }

    pub struct NoNowPlaying;
    impl NowPlaying for NoNowPlaying {
        fn now_playing(&self) -> Option<Track> {
            None
        }
        fn source(&self) -> &'static str {
            "none"
        }
    }

    pub struct NoVolume;
    impl VolumeControl for NoVolume {
        fn find(&self, _dev_id: &str) -> Option<Arc<dyn Mixer>> {
            None
        }
    }

    pub struct NoCd;
    impl CdDrives for NoCd {
        fn available(&self) -> bool {
            false
        }
        fn drives(&self) -> Vec<CdDrive> {
            Vec::new()
        }
        fn name(&self, d: &CdDrive) -> String {
            d.id.clone()
        }
        fn disc_present(&self, _d: &CdDrive) -> bool {
            false
        }
        fn eject(&self, _d: &CdDrive) -> bool {
            false
        }
        fn toc(&self, _d: &CdDrive) -> Result<String> {
            anyhow::bail!("no CD drives here")
        }
        fn read_track(&self, _d: &CdDrive, _track: u32, _secure: bool, _offset: Option<i32>) -> Result<Box<dyn TrackRead>> {
            anyhow::bail!("no CD drives here")
        }
    }

    pub struct NoInputEvents;
    impl InputEvents for NoInputEvents {
        fn available(&self) -> bool {
            false
        }
        fn start(&self, _f: Arc<dyn Fn(&InputEvent) + Send + Sync>) {}
    }

    pub struct NoDisplay;
    impl Display for NoDisplay {
        fn has_backlight(&self) -> bool {
            false
        }
    }
}
