//! System sound: what a machine plays on its default output, captured as raw s16le 48 kHz
//! stereo by the platform's [`crate::platform::SystemSound`] (Linux: PipeWire's `pw-record` or
//! PulseAudio's `parec`). `HEARTH_CAPTURE_CMD` replaces it (tests, or recording a specific
//! sink).

use std::io::Read;

use anyhow::Result;

pub use crate::platform::Capture;

pub const RATE: u32 = 48_000;
pub const CHANNELS: u16 = 2;
/// Samples per chunk (20 ms of stereo at 48 kHz).
pub const CHUNK_SAMPLES: usize = (RATE as usize / 50) * CHANNELS as usize;

/// Whether system sound can be captured here.
pub fn available() -> bool {
    crate::platform::current().system_sound.available()
}

/// What capturing needs here, for messages ("pw-record or parec").
pub fn needs() -> &'static str {
    crate::platform::current().system_sound.needs()
}

/// Start capturing (stops when the [`Capture`] is dropped).
pub fn open() -> Result<Capture> {
    crate::platform::current().system_sound.open()
}

/// Read 20 ms chunks of s16le from `r` and call `f` with them as f32, until EOF or `f` says stop.
pub fn read_chunks(mut r: impl Read, mut f: impl FnMut(&[f32]) -> bool) {
    let mut bytes = vec![0u8; CHUNK_SAMPLES * 2];
    let mut samples = vec![0f32; CHUNK_SAMPLES];
    loop {
        if r.read_exact(&mut bytes).is_err() {
            return;
        }
        for (s, b) in samples.iter_mut().zip(bytes.chunks_exact(2)) {
            *s = i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.0;
        }
        if !f(&samples) {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn s16_conversion() {
        let mut raw = Vec::new();
        for i in 0..CHUNK_SAMPLES {
            raw.extend(
                (if i == 0 {
                    i16::MIN
                } else if i == 1 {
                    16384
                } else {
                    0
                })
                .to_le_bytes(),
            );
        }
        let mut got = Vec::new();
        read_chunks(&raw[..], |c| {
            got.extend_from_slice(&c[..2]);
            true
        });
        assert_eq!(got, vec![-1.0, 0.5]);
    }
}
