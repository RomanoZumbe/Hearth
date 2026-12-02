//! Hearth endpoint protocol (HEP), version 1.
//!
//! TCP, little-endian, one frame per message: `u32 len | u8 type | payload[len-1]`.
//! Endpoints connect to the server (default port 9331) and can find it by broadcasting
//! `HEARTH-DISCOVER 1` to UDP 9332; the server answers `HEARTH 1 <tcp-port> <name>`.
//!
//! | type | dir | payload |
//! |---|---|---|
//! | 1 Hello     | ep→srv  | JSON [`Hello`] |
//! | 2 Welcome   | srv→ep  | JSON `{"server": name}` |
//! | 3 TimeReq   | ep→srv  | `i64 t1` (endpoint clock) |
//! | 4 TimeResp  | srv→ep  | `i64 t1, i64 t2 (srv recv), i64 t3 (srv send)` |
//! | 5 Configure | srv→ep  | `u32 rate, u16 channels` |
//! | 6 Audio     | srv→ep  | `i64 play_at (server ns), f32 samples[] interleaved` |
//! | 7 Flush     | srv→ep  | — drop everything buffered |
//! | 8 Ping      | both    | — keepalive |
//! | 9 CaptureStart | srv→ep | `u32 rate, u16 channels`: start sending the system audio |
//! | 10 CaptureStop | srv→ep | — |
//! | 11 CaptureData | ep→srv | `i16 samples[]` interleaved, at the rate from CaptureStart |
//!
//! | 12 AudioS16 | srv→ep | `i64 play_at, i16 samples[]` (Hello `format: "s16"`) |
//! | 13 AudioS24 | srv→ep | `i64 play_at, packed 24-bit samples[]` (Hello `format: "s24"`) |
//! | 14 AudioFlac | srv→ep | `i64 play_at, FLAC frames` (Hello `format: "flac"`, see `flac.rs`) |
//! | 15 Status    | ep→srv | JSON [`crate::sink::SinkStats`]: latency, buffer, sync error, dropout totals (every ~2 s; optional) |
//!
//! Bridges (Hello `kind: "bridge"`, see `hearth-bridge`) offer several sound cards and inputs.
//! Their control connection also carries:
//!
//! | type | dir | payload |
//! |---|---|---|
//! | 16 Devices      | br→srv | JSON [`Devices`]: sound cards and inputs; sent after Welcome and on every change |
//! | 17 BridgeConfig | srv→br | JSON [`BridgeConfig`]: which cards and inputs are on, output formats |
//! | 18 InputStart   | srv→br | JSON [`InputStart`]: start sending an input |
//! | 19 InputStop    | srv→br | JSON `{"dev": id}` |
//! | 20 InputData    | br→srv | `u16 index, u8 format, i64 captured_at (server clock ns), samples` |
//! | 21 Volume       | both   | JSON [`Volume`]: srv→br set a card's mixer; br→srv its level (also when changed on the machine) |
//! | 22 Kiosk        | srv→br | JSON [`Kiosk`]: what a screen on the bridge shows (only to bridges whose Hello has `kiosk: true`) |
//! | 23 Power        | srv→br | JSON [`Power`]: restart or shut down the machine (only with Hello feature `power`) |
//! | 24 Activity     | srv→br | JSON [`Activity`]: whether the zone its screen shows is playing (feature `display`; wakes the screen) |
//! | 25 Update       | srv→br | JSON [`Update`]: download this bridge build, check it and restart into it (feature `update`) |
//! | 26 UpdateStatus | br→srv | JSON [`UpdateStatus`]: how an update went (downloading, failed, restarting) |
//! | 27 Control      | br→srv | JSON [`Control`]: a button, knob or remote on the bridge machine (feature `controls`) |
//! | 28 InputMeta    | br→srv | JSON [`InputMeta`]: what plays on one of its inputs, as the source says (older servers ignore it) |
//! | 29 CdDrives     | br→srv | JSON [`CdDrives`]: its CD drives and whether a disc is in (feature `cd`; on every change) |
//! | 30 CdCommand    | srv→br | JSON [`CdCommand`]: read the TOC, read a track, cancel, eject |
//! | 31 CdEvent      | br→srv | JSON [`CdEvent`]: the TOC (cd-info's output), a track's progress, done, an error |
//! | 32 CdAudio      | br→srv | `u8 drive index, u8 track, u64 byte offset, u32 CRC-32, 16-bit stereo PCM` |
//! | 33 SerialOffer  | srv→br | JSON [`SerialOffer`]: which USB serial devices (vendor:product ids) to offer (feature `serial`) |
//! | 34 SerialDevices | br→srv | JSON [`SerialDevices`]: the matching devices plugged in now (on every change) |
//! | 35 SerialCtl    | srv→br | JSON [`SerialCtl`]: open, close, set the speed or the DTR/RTS lines of a device |
//! | 36 SerialData   | both   | `u32 handle, bytes`: the device's bytes, passed through unchanged |
//! | 37 SerialEvent  | br→srv | JSON [`SerialEvent`]: opened, closed, an error, a flash's progress |
//! | 38 SerialFlash  | srv→br | JSON [`SerialFlash`]: download this image from the server and flash it (ESP32 boot ROM) |
//!
//! Bridge Hello `features` say what else the machine can do: `display` (its screen follows
//! [`BridgeConfig::display`]), `brightness` (the screen has a backlight), `power` (message 23),
//! `update` (message 25; Hello `arch` says which build it needs), `controls` (message 27),
//! `cd` (messages 29–32), `serial` (messages 33–38: USB serial devices passed through to the
//! server's plugins; the bridge doesn't interpret their bytes). Servers send messages only to
//! bridges with the matching feature, so older bridges never see them.
//!
//! Each enabled card plays over its own endpoint connection: a normal Hello with `parent` (the
//! bridge id) and `device`; those connections don't do time sync (the control connection's
//! clock offset is shared). In InputData, `index` is the input's position in the last Devices
//! message and `format` is 0 f32, 1 s16, 2 packed s24, 3 FLAC frames (see [`SampleFormat`]).
//!
//! Browsers use the same messages over a WebSocket (`/api/endpoint`): one binary message per
//! frame, without the `u32 len` prefix.
//!
//! Capture messages are only sent to endpoints whose Hello has `capture: true`. The audio
//! format is what the endpoint asks for in its Hello (`f32` by default).

use std::io::{self, Read, Write};

use serde::{Deserialize, Serialize};

pub const VERSION: u32 = 1;
pub const DEFAULT_PORT: u16 = 9331;
pub const DISCOVERY_PORT: u16 = 9332;
pub const DISCOVER_MSG: &[u8] = b"HEARTH-DISCOVER 1";
/// Discovery that answers with JSON including the HTTP port: `{"hearth":1,"endpoint_port":..,"http_port":..,"name":..}`.
pub const DISCOVER_MSG_V2: &[u8] = b"HEARTH-DISCOVER 2";
const MAX_FRAME: usize = 16 << 20;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Hello {
    pub protocol: u32,
    /// Stable identifier (survives reconnects).
    pub id: String,
    pub name: String,
    pub version: String,
    /// Highest sample rate the endpoint's device accepts natively (0 = unknown).
    #[serde(default)]
    pub max_rate: u32,
    /// The endpoint offers its system audio as a live input (started with `--capture`).
    #[serde(default)]
    pub capture: bool,
    /// The endpoint plays audio (appears as an output). `false` for capture-only clients,
    /// e.g. a phone that only shares its audio.
    #[serde(default = "yes")]
    pub playback: bool,
    /// Sample format for audio sent to this endpoint: "f32" (default), "s24" or "s16".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format: Option<String>,
    /// What kind of endpoint this is: `"browser"` for the web app (shown as such), absent for
    /// the Linux daemon and the Android app.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    /// Access key, when the server requires one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    /// A bridge's sound-card connection: the bridge's id …
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    /// … and the card's device id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device: Option<String>,
    /// Bridges: an id of the machine (e.g. /etc/machine-id), to notice a bridge running on the
    /// server's own machine.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
    /// A bridge with a screen: wants [`Msg::Kiosk`] (servers that don't know it ignore it).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub kiosk: bool,
    /// Bridges: what else the machine can do ("display", "brightness", "power").
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub features: Vec<String>,
    /// Bridges: the CPU architecture (`std::env::consts::ARCH`: "aarch64", "x86_64"), for updates.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arch: Option<String>,
}

/// Message 25: a bridge build to switch to, downloaded from the server's web port.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Update {
    pub version: String,
    pub http_port: u16,
    /// e.g. `/bridge/aarch64/hearth-bridge`.
    pub path: String,
    /// Hex SHA-256 of the file.
    pub sha256: String,
    pub size: u64,
}

/// Message 27: someone pressed a button, turned a knob or used a remote on the bridge machine;
/// the server applies it to the bridge's zone.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Control {
    /// "play_pause", "play", "pause", "stop", "next", "previous", "volume" (by `steps`) or "mute".
    pub action: String,
    /// Volume steps, + louder, − quieter.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub steps: i32,
}

/// Message 29: a bridge's CD drives.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CdDrives {
    pub drives: Vec<CdDrive>,
    /// The bridge can't rip: libcdio's programs (`cd-info`, `cd-paranoia`) aren't installed.
    /// Older bridges don't send their drives at all then.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub tools_missing: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CdDrive {
    /// The device's name on the bridge, e.g. "sr0".
    pub id: String,
    pub name: String,
    pub disc: bool,
}

/// Message 30: what the server wants from a drive.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CdCommand {
    pub drive: String,
    /// "toc", "read", "cancel", "eject"
    pub action: String,
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub track: u32,
    #[serde(default)]
    pub secure: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset: Option<i32>,
}

/// Message 31: how a drive's work goes.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CdEvent {
    pub drive: String,
    /// "toc", "progress", "done", "error"
    pub kind: String,
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub track: u32,
    /// `toc`: cd-info's output.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cdinfo: Option<String>,
    /// Bytes of the track sent so far.
    #[serde(default)]
    pub bytes: u64,
    /// Read problems cd-paranoia reported so far.
    #[serde(default)]
    pub problems: u32,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub message: String,
}

/// Message 33: the USB serial devices the server's plugins declared, as `vvvv:pppp` (hex
/// vendor and product id; `vvvv:*` for any product of a vendor). Replaces the previous offer.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SerialOffer {
    pub ids: Vec<String>,
}

/// Whether `p` is a USB id pattern: `vvvv:pppp` or `vvvv:*`, lowercase hex.
pub fn valid_usb_pattern(p: &str) -> bool {
    let hex4 = |s: &str| s.len() == 4 && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
    matches!(p.split_once(':'), Some((v, d)) if hex4(v) && (d == "*" || hex4(d)))
}

/// Whether a device with these ids (lowercase hex) matches a pattern.
pub fn usb_id_matches(pattern: &str, vid: &str, pid: &str) -> bool {
    match pattern.split_once(':') {
        Some((v, "*")) => v == vid,
        Some((v, d)) => v == vid && d == pid,
        None => false,
    }
}

/// Message 34: the offered USB serial devices plugged into the bridge now.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SerialDevices {
    pub devices: Vec<SerialDevice>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SerialDevice {
    /// Stable on this bridge: `vvvv:pppp:<serial number, else the port>`.
    pub id: String,
    /// Lowercase hex, 4 digits each.
    pub vid: String,
    pub pid: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub serial: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub manufacturer: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub product: String,
    /// The port on the bridge, e.g. `ttyACM0`.
    pub port: String,
}

/// Message 35: what the server wants done with a device. `handle` is chosen by the server at
/// `open` and names the open port in later messages and in [`Msg::SerialData`].
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SerialCtl {
    pub handle: u32,
    /// "open" (needs `dev`; `baud`, default 115200), "close", "baud", "lines" (`dtr`, `rts`).
    pub action: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub dev: String,
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub baud: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dtr: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rts: Option<bool>,
}

/// Message 37: what happened to an open port or a flash.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SerialEvent {
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub handle: u32,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub dev: String,
    /// "opened", "closed", "error", "flash"
    pub kind: String,
    /// flash: "downloading", "connecting", "writing", "verifying", "done", "failed"
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub state: String,
    /// flash: bytes written so far, of `total`.
    #[serde(default)]
    pub done: u64,
    #[serde(default)]
    pub total: u64,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub message: String,
}

/// Message 38: flash an image onto a device through the ESP32 boot ROM (any ESP32-based
/// device). The bridge downloads it from the server's web port and checks size and SHA-256,
/// like [`Update`]. An open port on that device is closed first.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SerialFlash {
    pub dev: String,
    pub http_port: u16,
    pub path: String,
    pub sha256: String,
    pub size: u64,
    /// Flash address the image starts at (0 for a merged image).
    #[serde(default)]
    pub offset: u32,
}

fn is_zero_u32(v: &u32) -> bool {
    *v == 0
}

/// CRC-32 (IEEE), for the CD audio chunks.
pub fn crc32(data: &[u8]) -> u32 {
    let mut c = !0u32;
    for &b in data {
        c ^= b as u32;
        for _ in 0..8 {
            c = if c & 1 != 0 { (c >> 1) ^ 0xEDB8_8320 } else { c >> 1 };
        }
    }
    !c
}

/// Message 28: what plays on an input, as the source itself says (the desktop's media player
/// through MPRIS, a phone's media session). An empty `title` clears it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct InputMeta {
    pub dev: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub artist: String,
    #[serde(default)]
    pub album: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position_ms: Option<u64>,
    #[serde(default)]
    pub playing: bool,
    /// A cover the server can fetch (http/https).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub art_url: Option<String>,
    /// A cover the server can't fetch (a local file), as base64 (at most 512 KB of picture).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub art: Option<String>,
    /// Where it comes from: "mpris", "android".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// The playing app ("Spotify", "Firefox").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub player: Option<String>,
    /// MusicBrainz recording id, when known (AcoustID).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mbid: Option<String>,
}

fn is_zero(v: &i32) -> bool {
    *v == 0
}

/// Message 26: what became of an update.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UpdateStatus {
    pub version: String,
    /// "downloading", "restarting" or "failed".
    pub state: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub message: String,
}

/// Message 23: restart or shut down a bridge's machine.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Power {
    /// "reboot" or "poweroff".
    pub action: String,
}

/// Message 24: the zone a bridge's screen shows started or stopped playing.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Activity {
    pub playing: bool,
}

/// How a bridge's screen behaves (part of [`BridgeConfig`], for bridges with `display`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DisplayConfig {
    /// The screen shows Hearth; off: it stays dark.
    pub on: bool,
    /// Turn the picture: 0, 90, 180 or 270 degrees; `None`: as set on the machine.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rotate: Option<u16>,
    /// Backlight, 0–100 (feature `brightness`); `None`: leave it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub brightness: Option<u8>,
    /// Screen off after this many idle minutes (nothing touched, its zone not playing); 0 = never.
    #[serde(default)]
    pub sleep_minutes: u32,
}

impl Default for DisplayConfig {
    fn default() -> Self {
        Self { on: true, rotate: None, brightness: None, sleep_minutes: 0 }
    }
}

/// Message 22: the page a bridge's screen shows, on the server's web port.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Kiosk {
    pub http_port: u16,
    /// Path and query, e.g. `/?kiosk=1&output=br%3Aloft%3Ahw0#/now` (with `token=` when the
    /// server needs an access key: a token only good for this, not the key).
    pub path: String,
}

/// A bridge's sound cards and inputs (message 16).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Devices {
    #[serde(default)]
    pub outputs: Vec<OutputDevice>,
    #[serde(default)]
    pub inputs: Vec<InputDevice>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OutputDevice {
    pub dev: String,
    pub name: String,
    /// Highest sample rate the card accepts (0 = unknown).
    #[serde(default)]
    pub max_rate: u32,
    /// The card's own volume control, if any ("card mixer “PCM”", "system volume (PipeWire)").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub volume_control: Option<String>,
    /// The card can be opened in an exclusive mode of its own (Windows: WASAPI exclusive).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub exclusive: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InputDevice {
    pub dev: String,
    pub name: String,
    /// "system" (what the machine plays) or "input" (line in, microphone, ADC).
    pub kind: String,
    pub rate: u32,
    pub channels: u16,
    #[serde(default)]
    pub bits: Option<u16>,
}

/// What the server wants from a bridge (message 17). Devices not listed are off.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct BridgeConfig {
    #[serde(default)]
    pub outputs: std::collections::BTreeMap<String, OutputConfig>,
    #[serde(default)]
    pub inputs: std::collections::BTreeMap<String, InputConfig>,
    /// The screen (bridges with the `display` feature); older bridges ignore it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display: Option<DisplayConfig>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct OutputConfig {
    pub enabled: bool,
    /// Sample format for the card's audio ("f32", "s24", "s16", "flac"); `None` = f32.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format: Option<String>,
    /// Hearth's volume moves the card's own volume control (the bridge reports its level and
    /// applies [`Msg::Volume`]); otherwise the bridge leaves the mixer alone.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub device_volume: bool,
    /// Open the card in exclusive mode (bit-perfect; other apps can't use it meanwhile).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub exclusive: bool,
}

/// A card's mixer level (message 21), 0–100.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Volume {
    pub dev: String,
    pub volume: u32,
    #[serde(default)]
    pub muted: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct InputConfig {
    pub enabled: bool,
}

/// Start sending an input (message 18). `rate`/`channels` repeat the listed format.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InputStart {
    pub dev: String,
    pub rate: u32,
    pub channels: u16,
    /// "s16", "s24" or "flac" (lossless 24-bit); system sound uses s16.
    pub format: String,
}

fn yes() -> bool {
    true
}

#[derive(Debug, Clone)]
pub enum Msg {
    Hello(Hello),
    Welcome {
        server: String,
    },
    TimeReq {
        t1: i64,
    },
    TimeResp {
        t1: i64,
        t2: i64,
        t3: i64,
    },
    Configure {
        rate: u32,
        channels: u16,
    },
    Audio {
        play_at: i64,
        samples: Vec<f32>,
    },
    Flush,
    Ping,
    CaptureStart {
        rate: u32,
        channels: u16,
    },
    CaptureStop,
    CaptureData {
        samples: Vec<i16>,
    },
    AudioS16 {
        play_at: i64,
        samples: Vec<i16>,
    },
    /// 24-bit samples, little-endian, 3 bytes each.
    AudioS24 {
        play_at: i64,
        data: Vec<u8>,
    },
    /// One or more FLAC frames (24-bit, lossless).
    AudioFlac {
        play_at: i64,
        data: Vec<u8>,
    },
    /// Playback health reported by the endpoint.
    Status(crate::sink::SinkStats),
    Devices(Devices),
    BridgeConfig(BridgeConfig),
    InputStart(InputStart),
    InputStop {
        dev: String,
    },
    /// Captured audio from a bridge input.
    InputData {
        index: u16,
        format: SampleFormat,
        captured_at: i64,
        data: Vec<u8>,
    },
    Volume(Volume),
    Kiosk(Kiosk),
    Power(Power),
    Activity(Activity),
    Update(Update),
    UpdateStatus(UpdateStatus),
    Control(Control),
    InputMeta(InputMeta),
    CdDrives(CdDrives),
    CdCommand(CdCommand),
    CdEvent(CdEvent),
    CdAudio {
        drive: u8,
        track: u8,
        offset: u64,
        crc: u32,
        data: Vec<u8>,
    },
    SerialOffer(SerialOffer),
    SerialDevices(SerialDevices),
    SerialCtl(SerialCtl),
    /// Bytes of an open serial port, either way.
    SerialData {
        handle: u32,
        data: Vec<u8>,
    },
    SerialEvent(SerialEvent),
    SerialFlash(SerialFlash),
}

/// Audio encoding requested by an endpoint.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SampleFormat {
    F32,
    S24,
    S16,
    /// Lossless FLAC frames: about half the bandwidth of PCM (encoded per sink, see `NetSink`).
    Flac,
}

impl SampleFormat {
    pub fn parse(s: Option<&str>) -> Self {
        match s {
            Some("s16") => Self::S16,
            Some("s24") => Self::S24,
            Some("flac") => Self::Flac,
            _ => Self::F32,
        }
    }

    /// Encode interleaved float samples as the matching audio message. FLAC needs the
    /// channel count, rate and running sample number.
    pub fn message(self, play_at: i64, samples: &[f32]) -> Msg {
        self.message_with(play_at, samples, 2, 48_000, 0)
    }

    pub fn message_with(self, play_at: i64, samples: &[f32], channels: u16, rate: u32, sample_number: u64) -> Msg {
        match self {
            Self::Flac => Msg::AudioFlac { play_at, data: self.encode(samples, channels, rate, sample_number) },
            Self::F32 => Msg::Audio { play_at, samples: samples.to_vec() },
            Self::S16 => Msg::AudioS16 { play_at, samples: samples.iter().map(|s| to_s16(*s)).collect() },
            Self::S24 => Msg::AudioS24 { play_at, data: self.encode(samples, channels, rate, sample_number) },
        }
    }

    /// Code of the format in InputData frames.
    pub fn code(self) -> u8 {
        match self {
            Self::F32 => 0,
            Self::S16 => 1,
            Self::S24 => 2,
            Self::Flac => 3,
        }
    }

    pub fn from_code(c: u8) -> Option<Self> {
        Some(match c {
            0 => Self::F32,
            1 => Self::S16,
            2 => Self::S24,
            3 => Self::Flac,
            _ => return None,
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::F32 => "f32",
            Self::S16 => "s16",
            Self::S24 => "s24",
            Self::Flac => "flac",
        }
    }

    /// Interleaved samples as bytes in this format (FLAC needs channels, rate and the running
    /// sample number).
    pub fn encode(self, samples: &[f32], channels: u16, rate: u32, sample_number: u64) -> Vec<u8> {
        match self {
            Self::F32 => samples.iter().flat_map(|s| s.to_le_bytes()).collect(),
            Self::S16 => samples.iter().flat_map(|s| to_s16(*s).to_le_bytes()).collect(),
            Self::S24 => {
                let mut data = Vec::with_capacity(samples.len() * 3);
                for s in samples {
                    let v = (s.clamp(-1.0, 1.0) * 8_388_607.0).round() as i32;
                    data.extend_from_slice(&v.to_le_bytes()[..3]);
                }
                data
            }
            Self::Flac => crate::flac::encode(samples, channels.max(1) as usize, rate, sample_number),
        }
    }

    /// Bytes in this format back to interleaved f32 (`None` if they don't decode).
    pub fn decode(self, data: &[u8]) -> Option<Vec<f32>> {
        Some(match self {
            Self::F32 => data.chunks_exact(4).map(|b| f32::from_le_bytes(b.try_into().unwrap())).collect(),
            Self::S16 => data.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.0).collect(),
            Self::S24 => data.chunks_exact(3).map(|b| (i32::from_le_bytes([0, b[0], b[1], b[2]]) >> 8) as f32 / 8_388_608.0).collect(),
            Self::Flac => crate::flac::decode(data).ok()?.1,
        })
    }
}

fn to_s16(s: f32) -> i16 {
    (s.clamp(-1.0, 1.0) * 32767.0).round() as i16
}

/// Captured input audio as an InputData message.
pub fn input_data(index: u16, format: SampleFormat, captured_at: i64, samples: &[f32], channels: u16, rate: u32, sample_number: u64) -> Msg {
    Msg::InputData { index, format, captured_at, data: format.encode(samples, channels, rate, sample_number) }
}

/// Decode an audio message to (play_at, interleaved f32), whatever its encoding.
pub fn audio_f32(m: Msg) -> Option<(i64, Vec<f32>)> {
    match m {
        Msg::Audio { play_at, samples } => Some((play_at, samples)),
        Msg::AudioS16 { play_at, samples } => Some((play_at, samples.iter().map(|s| *s as f32 / 32768.0).collect())),
        Msg::AudioS24 { play_at, data } => Some((play_at, SampleFormat::S24.decode(&data)?)),
        Msg::AudioFlac { play_at, data } => Some((play_at, SampleFormat::Flac.decode(&data)?)),
        _ => None,
    }
}

impl Msg {
    pub fn encode(&self) -> Vec<u8> {
        let mut p = Vec::new();
        let ty: u8 = match self {
            Msg::Hello(h) => {
                p.extend(serde_json::to_vec(h).unwrap());
                1
            }
            Msg::Welcome { server } => {
                p.extend(serde_json::to_vec(&serde_json::json!({ "server": server })).unwrap());
                2
            }
            Msg::TimeReq { t1 } => {
                p.extend(t1.to_le_bytes());
                3
            }
            Msg::TimeResp { t1, t2, t3 } => {
                for v in [t1, t2, t3] {
                    p.extend(v.to_le_bytes());
                }
                4
            }
            Msg::Configure { rate, channels } => {
                p.extend(rate.to_le_bytes());
                p.extend(channels.to_le_bytes());
                5
            }
            Msg::Audio { play_at, samples } => {
                p.reserve(8 + samples.len() * 4);
                p.extend(play_at.to_le_bytes());
                for s in samples {
                    p.extend(s.to_le_bytes());
                }
                6
            }
            Msg::Flush => 7,
            Msg::Ping => 8,
            Msg::CaptureStart { rate, channels } => {
                p.extend(rate.to_le_bytes());
                p.extend(channels.to_le_bytes());
                9
            }
            Msg::CaptureStop => 10,
            Msg::CaptureData { samples } => {
                p.reserve(samples.len() * 2);
                for s in samples {
                    p.extend(s.to_le_bytes());
                }
                11
            }
            Msg::AudioS16 { play_at, samples } => {
                p.reserve(8 + samples.len() * 2);
                p.extend(play_at.to_le_bytes());
                for s in samples {
                    p.extend(s.to_le_bytes());
                }
                12
            }
            Msg::AudioS24 { play_at, data } => {
                p.reserve(8 + data.len());
                p.extend(play_at.to_le_bytes());
                p.extend(data);
                13
            }
            Msg::AudioFlac { play_at, data } => {
                p.reserve(8 + data.len());
                p.extend(play_at.to_le_bytes());
                p.extend(data);
                14
            }
            Msg::Status(s) => {
                p.extend(serde_json::to_vec(s).unwrap());
                15
            }
            Msg::Devices(d) => {
                p.extend(serde_json::to_vec(d).unwrap());
                16
            }
            Msg::BridgeConfig(c) => {
                p.extend(serde_json::to_vec(c).unwrap());
                17
            }
            Msg::InputStart(i) => {
                p.extend(serde_json::to_vec(i).unwrap());
                18
            }
            Msg::InputStop { dev } => {
                p.extend(serde_json::to_vec(&serde_json::json!({ "dev": dev })).unwrap());
                19
            }
            Msg::Volume(v) => {
                p.extend(serde_json::to_vec(v).unwrap());
                21
            }
            Msg::Kiosk(k) => {
                p.extend(serde_json::to_vec(k).unwrap());
                22
            }
            Msg::Power(x) => {
                p.extend(serde_json::to_vec(x).unwrap());
                23
            }
            Msg::Activity(x) => {
                p.extend(serde_json::to_vec(x).unwrap());
                24
            }
            Msg::Update(x) => {
                p.extend(serde_json::to_vec(x).unwrap());
                25
            }
            Msg::UpdateStatus(x) => {
                p.extend(serde_json::to_vec(x).unwrap());
                26
            }
            Msg::Control(x) => {
                p.extend(serde_json::to_vec(x).unwrap());
                27
            }
            Msg::InputMeta(x) => {
                p.extend(serde_json::to_vec(x).unwrap());
                28
            }
            Msg::CdDrives(x) => {
                p.extend(serde_json::to_vec(x).unwrap());
                29
            }
            Msg::CdCommand(x) => {
                p.extend(serde_json::to_vec(x).unwrap());
                30
            }
            Msg::CdEvent(x) => {
                p.extend(serde_json::to_vec(x).unwrap());
                31
            }
            Msg::CdAudio { drive, track, offset, crc, data } => {
                p.reserve(14 + data.len());
                p.push(*drive);
                p.push(*track);
                p.extend(offset.to_le_bytes());
                p.extend(crc.to_le_bytes());
                p.extend(data);
                32
            }
            Msg::SerialOffer(x) => {
                p.extend(serde_json::to_vec(x).unwrap());
                33
            }
            Msg::SerialDevices(x) => {
                p.extend(serde_json::to_vec(x).unwrap());
                34
            }
            Msg::SerialCtl(x) => {
                p.extend(serde_json::to_vec(x).unwrap());
                35
            }
            Msg::SerialData { handle, data } => {
                p.reserve(4 + data.len());
                p.extend(handle.to_le_bytes());
                p.extend(data);
                36
            }
            Msg::SerialEvent(x) => {
                p.extend(serde_json::to_vec(x).unwrap());
                37
            }
            Msg::SerialFlash(x) => {
                p.extend(serde_json::to_vec(x).unwrap());
                38
            }
            Msg::InputData { index, format, captured_at, data } => {
                p.reserve(11 + data.len());
                p.extend(index.to_le_bytes());
                p.push(format.code());
                p.extend(captured_at.to_le_bytes());
                p.extend(data);
                20
            }
        };
        let mut out = Vec::with_capacity(5 + p.len());
        out.extend(((p.len() + 1) as u32).to_le_bytes());
        out.push(ty);
        out.extend(p);
        out
    }

    /// The frame without its length prefix (`u8 type | payload`): one WebSocket message.
    pub fn encode_body(&self) -> Vec<u8> {
        let mut v = self.encode();
        v.drain(..4);
        v
    }
}

fn bad(msg: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg.to_string())
}

fn i64_at(p: &[u8], at: usize) -> io::Result<i64> {
    p.get(at..at + 8).map(|b| i64::from_le_bytes(b.try_into().unwrap())).ok_or_else(|| bad("short frame"))
}

pub fn read_msg(r: &mut impl Read) -> io::Result<Msg> {
    let mut len = [0u8; 4];
    r.read_exact(&mut len)?;
    let len = u32::from_le_bytes(len) as usize;
    if len == 0 || len > MAX_FRAME {
        return Err(bad("bad frame length"));
    }
    let mut buf = vec![0u8; len];
    r.read_exact(&mut buf)?;
    decode_body(&buf)
}

/// Decode a frame without its length prefix (`u8 type | payload`), e.g. a WebSocket message.
pub fn decode_body(buf: &[u8]) -> io::Result<Msg> {
    if buf.is_empty() || buf.len() > MAX_FRAME {
        return Err(bad("bad frame length"));
    }
    let (ty, p) = (buf[0], &buf[1..]);
    Ok(match ty {
        1 => Msg::Hello(serde_json::from_slice(p).map_err(|e| bad(&e.to_string()))?),
        2 => {
            let v: serde_json::Value = serde_json::from_slice(p).map_err(|e| bad(&e.to_string()))?;
            Msg::Welcome { server: v["server"].as_str().unwrap_or_default().to_string() }
        }
        3 => Msg::TimeReq { t1: i64_at(p, 0)? },
        4 => Msg::TimeResp { t1: i64_at(p, 0)?, t2: i64_at(p, 8)?, t3: i64_at(p, 16)? },
        5 => {
            if p.len() < 6 {
                return Err(bad("short configure"));
            }
            Msg::Configure { rate: u32::from_le_bytes(p[0..4].try_into().unwrap()), channels: u16::from_le_bytes(p[4..6].try_into().unwrap()) }
        }
        6 => {
            let play_at = i64_at(p, 0)?;
            let samples = p[8..].chunks_exact(4).map(|b| f32::from_le_bytes(b.try_into().unwrap())).collect();
            Msg::Audio { play_at, samples }
        }
        7 => Msg::Flush,
        8 => Msg::Ping,
        9 => {
            if p.len() < 6 {
                return Err(bad("short capture start"));
            }
            Msg::CaptureStart { rate: u32::from_le_bytes(p[0..4].try_into().unwrap()), channels: u16::from_le_bytes(p[4..6].try_into().unwrap()) }
        }
        10 => Msg::CaptureStop,
        11 => Msg::CaptureData { samples: p.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect() },
        12 => Msg::AudioS16 { play_at: i64_at(p, 0)?, samples: p[8..].chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect() },
        13 => Msg::AudioS24 { play_at: i64_at(p, 0)?, data: p[8..].to_vec() },
        14 => Msg::AudioFlac { play_at: i64_at(p, 0)?, data: p[8..].to_vec() },
        15 => Msg::Status(serde_json::from_slice(p).map_err(|_| bad("bad status"))?),
        16 => Msg::Devices(serde_json::from_slice(p).map_err(|e| bad(&e.to_string()))?),
        17 => Msg::BridgeConfig(serde_json::from_slice(p).map_err(|e| bad(&e.to_string()))?),
        18 => Msg::InputStart(serde_json::from_slice(p).map_err(|e| bad(&e.to_string()))?),
        19 => {
            let v: serde_json::Value = serde_json::from_slice(p).map_err(|e| bad(&e.to_string()))?;
            Msg::InputStop { dev: v["dev"].as_str().ok_or_else(|| bad("input stop without dev"))?.to_string() }
        }
        20 => {
            if p.len() < 11 {
                return Err(bad("short input data"));
            }
            Msg::InputData {
                index: u16::from_le_bytes([p[0], p[1]]),
                format: SampleFormat::from_code(p[2]).ok_or_else(|| bad("unknown input format"))?,
                captured_at: i64_at(p, 3)?,
                data: p[11..].to_vec(),
            }
        }
        21 => Msg::Volume(serde_json::from_slice(p).map_err(|e| bad(&e.to_string()))?),
        22 => Msg::Kiosk(serde_json::from_slice(p).map_err(|e| bad(&e.to_string()))?),
        23 => Msg::Power(serde_json::from_slice(p).map_err(|e| bad(&e.to_string()))?),
        24 => Msg::Activity(serde_json::from_slice(p).map_err(|e| bad(&e.to_string()))?),
        25 => Msg::Update(serde_json::from_slice(p).map_err(|e| bad(&e.to_string()))?),
        26 => Msg::UpdateStatus(serde_json::from_slice(p).map_err(|e| bad(&e.to_string()))?),
        27 => Msg::Control(serde_json::from_slice(p).map_err(|e| bad(&e.to_string()))?),
        28 => Msg::InputMeta(serde_json::from_slice(p).map_err(|e| bad(&e.to_string()))?),
        29 => Msg::CdDrives(serde_json::from_slice(p).map_err(|e| bad(&e.to_string()))?),
        30 => Msg::CdCommand(serde_json::from_slice(p).map_err(|e| bad(&e.to_string()))?),
        31 => Msg::CdEvent(serde_json::from_slice(p).map_err(|e| bad(&e.to_string()))?),
        32 => {
            if p.len() < 14 {
                return Err(bad("short CD audio"));
            }
            Msg::CdAudio { drive: p[0], track: p[1], offset: u64::from_le_bytes(p[2..10].try_into().unwrap()), crc: u32::from_le_bytes(p[10..14].try_into().unwrap()), data: p[14..].to_vec() }
        }
        33 => Msg::SerialOffer(serde_json::from_slice(p).map_err(|e| bad(&e.to_string()))?),
        34 => Msg::SerialDevices(serde_json::from_slice(p).map_err(|e| bad(&e.to_string()))?),
        35 => Msg::SerialCtl(serde_json::from_slice(p).map_err(|e| bad(&e.to_string()))?),
        36 => {
            if p.len() < 4 {
                return Err(bad("short serial data"));
            }
            Msg::SerialData { handle: u32::from_le_bytes(p[0..4].try_into().unwrap()), data: p[4..].to_vec() }
        }
        37 => Msg::SerialEvent(serde_json::from_slice(p).map_err(|e| bad(&e.to_string()))?),
        38 => Msg::SerialFlash(serde_json::from_slice(p).map_err(|e| bad(&e.to_string()))?),
        _ => return Err(bad("unknown message type")),
    })
}

pub fn write_msg(w: &mut impl Write, m: &Msg) -> io::Result<()> {
    w.write_all(&m.encode())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip() {
        let msgs = [
            Msg::TimeResp { t1: 1, t2: -2, t3: 3 },
            Msg::Configure { rate: 96000, channels: 2 },
            Msg::Audio { play_at: 123456789, samples: vec![0.5, -0.25, 1.0] },
            Msg::Flush,
            Msg::CaptureStart { rate: 48000, channels: 2 },
            Msg::CaptureStop,
            Msg::CaptureData { samples: vec![i16::MIN, 0, 12345] },
            Msg::AudioS16 { play_at: 7, samples: vec![-32768, 1, 32767] },
            Msg::AudioS24 { play_at: 8, data: vec![1, 2, 3, 4, 5, 6] },
        ];
        for m in msgs {
            let enc = m.encode();
            let dec = read_msg(&mut &enc[..]).unwrap();
            assert_eq!(format!("{m:?}"), format!("{dec:?}"));
            let body = decode_body(&m.encode_body()).unwrap();
            assert_eq!(format!("{m:?}"), format!("{body:?}"));
        }
        assert!(decode_body(&[]).is_err());
        assert!(decode_body(&[6, 1, 2]).is_err(), "short audio frame");
        assert!(decode_body(&[36, 1, 2]).is_err(), "short serial data");
    }

    #[test]
    fn usb_patterns() {
        assert!(valid_usb_pattern("303a:1001") && valid_usb_pattern("1a86:*"));
        for bad in ["303A:1001", "303a", "303a:10011", "zz3a:1001", "303a:*1", ":1001", "*:*"] {
            assert!(!valid_usb_pattern(bad), "{bad}");
        }
        assert!(usb_id_matches("303a:1001", "303a", "1001"));
        assert!(usb_id_matches("303a:*", "303a", "4001"));
        assert!(!usb_id_matches("303a:1001", "303a", "1002"));
        assert!(!usb_id_matches("1a86:*", "303a", "1001"));
    }

    #[test]
    fn status_roundtrip() {
        let s = crate::sink::SinkStats { dropouts: 2, dropout_ms: 31.5, latency_ms: Some(23.2), buffered_ms: Some(410.0), ..Default::default() };
        match read_msg(&mut &Msg::Status(s).encode()[..]).unwrap() {
            Msg::Status(back) => assert_eq!(back, s),
            _ => panic!("wrong message"),
        }
        // Older/newer endpoints may send fewer or more fields.
        let mut f = br#"xxxx"#.to_vec();
        f.clear();
        let json = br#"{"dropouts":1,"future_field":true}"#;
        f.extend(((json.len() + 1) as u32).to_le_bytes());
        f.push(15);
        f.extend(json);
        assert!(matches!(read_msg(&mut &f[..]).unwrap(), Msg::Status(crate::sink::SinkStats { dropouts: 1, .. })));
    }

    #[test]
    fn sample_formats() {
        let src = [0.0f32, 0.5, -0.5, 1.0, -1.0, 0.123456];
        for (fmt, tol) in [(SampleFormat::S16, 1.0 / 32000.0), (SampleFormat::S24, 1.0 / 8_000_000.0), (SampleFormat::Flac, 1.0 / 8_000_000.0), (SampleFormat::F32, 0.0)] {
            let m = fmt.message(42, &src);
            let back = read_msg(&mut &m.encode()[..]).unwrap();
            let (at, got) = audio_f32(back).unwrap();
            assert_eq!(at, 42);
            for (a, b) in src.iter().zip(&got) {
                assert!((a - b).abs() <= tol, "{fmt:?}: {a} vs {b}");
            }
        }
        assert_eq!(SampleFormat::parse(Some("s16")), SampleFormat::S16);
        assert_eq!(SampleFormat::parse(None), SampleFormat::F32);
    }

    /// The wire format is shared with the Android app, browsers and older endpoints: these
    /// frames must never change.
    #[test]
    fn golden_frames() {
        let cases: [(Msg, &[u8]); 9] = [
            (Msg::TimeReq { t1: 1 }, &[9, 0, 0, 0, 3, 1, 0, 0, 0, 0, 0, 0, 0]),
            (Msg::TimeResp { t1: 1, t2: 2, t3: -1 }, &[25, 0, 0, 0, 4, 1, 0, 0, 0, 0, 0, 0, 0, 2, 0, 0, 0, 0, 0, 0, 0, 255, 255, 255, 255, 255, 255, 255, 255]),
            (Msg::Configure { rate: 48000, channels: 2 }, &[7, 0, 0, 0, 5, 0x80, 0xbb, 0, 0, 2, 0]),
            (Msg::Audio { play_at: 0, samples: vec![1.0] }, &[13, 0, 0, 0, 6, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x80, 0x3f]),
            (Msg::Flush, &[1, 0, 0, 0, 7]),
            (Msg::Ping, &[1, 0, 0, 0, 8]),
            (Msg::CaptureStop, &[1, 0, 0, 0, 10]),
            (Msg::CaptureData { samples: vec![1, -1] }, &[5, 0, 0, 0, 11, 1, 0, 0xff, 0xff]),
            (Msg::AudioS16 { play_at: 2, samples: vec![3] }, &[11, 0, 0, 0, 12, 2, 0, 0, 0, 0, 0, 0, 0, 3, 0]),
        ];
        for (m, want) in cases {
            assert_eq!(m.encode(), want, "{m:?}");
            assert_eq!(format!("{:?}", read_msg(&mut &want[..]).unwrap()), format!("{m:?}"));
        }
        // A Hello as the Android app and old endpoints send it (no optional fields).
        let json = br#"{"protocol":1,"id":"p","name":"Phone","version":"0.7.0"}"#;
        let mut f = ((json.len() + 1) as u32).to_le_bytes().to_vec();
        f.push(1);
        f.extend(json);
        match read_msg(&mut &f[..]).unwrap() {
            Msg::Hello(h) => assert!(h.playback && !h.capture && h.max_rate == 0 && h.format.is_none() && h.kind.is_none()),
            other => panic!("{other:?}"),
        }
        let h = Hello {
            protocol: 1,
            id: "a".into(),
            name: "A".into(),
            version: "1".into(),
            max_rate: 0,
            capture: false,
            playback: true,
            format: None,
            kind: None,
            key: None,
            parent: None,
            device: None,
            host: None,
            kiosk: false,
            features: vec![],
            arch: None,
        };
        assert_eq!(serde_json::to_string(&h).unwrap(), r#"{"protocol":1,"id":"a","name":"A","version":"1","max_rate":0,"capture":false,"playback":true}"#);
    }

    #[test]
    fn bridge_messages() {
        let devices = Devices {
            outputs: vec![OutputDevice { dev: "alsa:hw:CARD=0,DEV=0".into(), name: "USB DAC".into(), max_rate: 192000, volume_control: Some("card mixer “PCM”".into()), exclusive: true }],
            inputs: vec![InputDevice { dev: "system".into(), name: "System sound".into(), kind: "system".into(), rate: 48000, channels: 2, bits: Some(16) }],
        };
        let mut cfg = BridgeConfig::default();
        cfg.outputs.insert("alsa:hw:CARD=0,DEV=0".into(), OutputConfig { enabled: true, format: Some("flac".into()), device_volume: true, exclusive: true });
        cfg.inputs.insert("system".into(), InputConfig { enabled: false });
        cfg.display = Some(DisplayConfig { on: true, rotate: Some(90), brightness: Some(40), sleep_minutes: 5 });
        // Older bridges' configs (no display part) and older servers' (no display) still parse.
        let old: BridgeConfig = serde_json::from_str(r#"{"outputs":{},"inputs":{}}"#).unwrap();
        assert!(old.display.is_none());
        let msgs = [
            Msg::Devices(devices),
            Msg::BridgeConfig(cfg),
            Msg::InputStart(InputStart { dev: "x".into(), rate: 96000, channels: 2, format: "flac".into() }),
            Msg::InputStop { dev: "x".into() },
            Msg::Volume(Volume { dev: "x".into(), volume: 37, muted: true }),
            Msg::Kiosk(Kiosk { http_port: 9330, path: "/?kiosk=1&output=br%3Ax%3Ay#/now".into() }),
            Msg::Power(Power { action: "reboot".into() }),
            Msg::Activity(Activity { playing: true }),
            Msg::Update(Update { version: "0.2.0+abc".into(), http_port: 9330, path: "/bridge/aarch64/hearth-bridge".into(), sha256: "00".repeat(32), size: 7 }),
            Msg::UpdateStatus(UpdateStatus { version: "0.2.0+abc".into(), state: "failed".into(), message: "checksum".into() }),
            Msg::Control(Control { action: "volume".into(), steps: -3 }),
            Msg::Control(Control { action: "next".into(), steps: 0 }),
            Msg::InputMeta(InputMeta { dev: "system".into(), title: "Song".into(), artist: "Band".into(), duration_ms: Some(180_000), playing: true, art: Some("AAEC".into()), ..Default::default() }),
            Msg::CdDrives(CdDrives { drives: vec![CdDrive { id: "sr0".into(), name: "A drive".into(), disc: true }], tools_missing: true }),
            Msg::CdCommand(CdCommand { drive: "sr0".into(), action: "read".into(), track: 3, secure: true, offset: Some(6) }),
            Msg::CdEvent(CdEvent { drive: "sr0".into(), kind: "toc".into(), cdinfo: Some("x".into()), ..Default::default() }),
            Msg::CdAudio { drive: 0, track: 3, offset: 1 << 33, crc: crc32(b"abc"), data: vec![1, 2, 3, 4] },
            Msg::SerialOffer(SerialOffer { ids: vec!["303a:1001".into(), "1a86:*".into()] }),
            Msg::SerialDevices(SerialDevices {
                devices: vec![SerialDevice { id: "303a:1001:44BD".into(), vid: "303a".into(), pid: "1001".into(), serial: "44BD".into(), port: "ttyACM0".into(), ..Default::default() }],
            }),
            Msg::SerialCtl(SerialCtl { handle: 7, action: "lines".into(), dtr: Some(false), rts: Some(true), ..Default::default() }),
            Msg::SerialData { handle: 7, data: vec![0, 255, 10, 13, 0] },
            Msg::SerialData { handle: u32::MAX, data: vec![] },
            Msg::SerialEvent(SerialEvent { dev: "303a:1001:44BD".into(), kind: "flash".into(), state: "writing".into(), done: 4096, total: 774_992, ..Default::default() }),
            Msg::SerialFlash(SerialFlash { dev: "303a:1001:44BD".into(), http_port: 9330, path: "/serial/flash/abc.bin".into(), sha256: "00".repeat(32), size: 3, offset: 0 }),
            Msg::InputData { index: 3, format: SampleFormat::S24, captured_at: -5, data: vec![1, 2, 3] },
        ];
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
        for m in msgs {
            let back = read_msg(&mut &m.encode()[..]).unwrap();
            assert_eq!(format!("{m:?}"), format!("{back:?}"));
        }
        // The fixed part of InputData.
        let m = Msg::InputData { index: 1, format: SampleFormat::Flac, captured_at: 2, data: vec![9] };
        assert_eq!(m.encode(), [13, 0, 0, 0, 20, 1, 0, 3, 2, 0, 0, 0, 0, 0, 0, 0, 9]);
        assert!(decode_body(&[20, 1, 0, 9, 0, 0, 0, 0, 0, 0, 0, 0]).is_err(), "unknown format");
        // Old peers' Hellos still parse; a sound-card Hello carries parent and device.
        let h: Hello = serde_json::from_str(r#"{"protocol":1,"id":"k/c","name":"C","version":"1","parent":"k","device":"c"}"#).unwrap();
        assert_eq!((h.parent.as_deref(), h.device.as_deref()), (Some("k"), Some("c")));
    }

    #[test]
    fn input_samples_roundtrip() {
        // Small 24-bit integers (the virtual input's pattern) survive every lossless format.
        let src: Vec<f32> = (0..960).map(|n| ((n % 251) as i32 - 125) as f32 / 8_388_608.0).collect();
        for fmt in [SampleFormat::F32, SampleFormat::S24, SampleFormat::Flac] {
            let m = input_data(0, fmt, 0, &src, 2, 96000, 0);
            let Msg::InputData { format, data, .. } = read_msg(&mut &m.encode()[..]).unwrap() else { panic!() };
            assert_eq!(format.decode(&data).unwrap(), src, "{fmt:?}");
        }
        let s16 = SampleFormat::S16.decode(&SampleFormat::S16.encode(&[0.5, -0.5], 2, 48000, 0)).unwrap();
        assert!((s16[0] - 0.5).abs() < 1e-4 && (s16[1] + 0.5).abs() < 1e-4);
    }
}
