//! Code shared by the Hearth server and `hearth-bridge`: the endpoint protocol, the reference
//! clock, sound-card playback, system-sound capture, DSP and FLAC.
//!
//! Rule of thumb: anything that touches a device, a capture, the protocol or the clock lives
//! here, so the server and the bridge behave the same. Server-only concepts (outputs, zones,
//! the live-input registry, settings, the API) stay in the server.

pub mod b64;
pub mod client;
pub mod clock;
pub mod devices;
pub mod dsp;
pub mod flac;
pub mod flacfile;
pub mod format;
pub mod input;
pub mod logfile;
pub mod md5;
pub mod mixer;
pub mod now_playing;
pub mod platform;
pub mod playback;
pub mod proto;
pub mod sha256;
pub mod signal;
pub mod sink;
pub mod system_sound;
pub mod timesync;
pub mod version;

/// This machine's host name (`fallback` if it can't be read).
pub fn hostname(fallback: &str) -> String {
    platform::current().system.hostname().unwrap_or_else(|| fallback.into())
}
