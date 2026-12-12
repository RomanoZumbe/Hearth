//! System sound: what a machine plays on its default output, captured as raw s16le 48 kHz
//! stereo from PipeWire (`pw-record`) or PulseAudio (`parec`). `HEARTH_CAPTURE_CMD` replaces
//! the command (tests, or recording a specific sink).

use std::io::Read;
use std::process::{Child, Command, Stdio};

use anyhow::{Result, anyhow};

pub const RATE: u32 = 48_000;
pub const CHANNELS: u16 = 2;
/// Samples per chunk (20 ms of stereo at 48 kHz).
pub const CHUNK_SAMPLES: usize = (RATE as usize / 50) * CHANNELS as usize;

/// Whether system sound can be captured here (a capture tool is installed or overridden).
pub fn available() -> bool {
    std::env::var_os("HEARTH_CAPTURE_CMD").is_some() || ["pw-record", "parec"].iter().any(|t| std::env::var_os("PATH").is_some_and(|p| std::env::split_paths(&p).any(|d| d.join(t).is_file())))
}

pub fn spawn_system_capture() -> Result<Child> {
    if let Ok(cmd) = std::env::var("HEARTH_CAPTURE_CMD") {
        return Command::new("sh")
            .args(["-c", &format!("exec {cmd}")])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| anyhow!("HEARTH_CAPTURE_CMD failed to start: {e}"));
    }
    let pw = Command::new("pw-record")
        .args([
            "-P",
            "{ stream.capture.sink=true node.name=hearth-capture media.name=\"Hearth capture\" }",
            "--format",
            "s16",
            "--rate",
            &RATE.to_string(),
            "--channels",
            &CHANNELS.to_string(),
            "--raw",
            "-",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn();
    if let Ok(child) = pw {
        return Ok(child);
    }
    Command::new("parec")
        // without a latency, parec delivers about 2 s at once every 2 s: more than a live
        // input's backlog holds, so most of each burst would be dropped
        .args(["--device=@DEFAULT_MONITOR@", "--format=s16le", &format!("--rate={RATE}"), &format!("--channels={CHANNELS}"), "--raw", "--latency-msec=20"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| anyhow!("neither pw-record (PipeWire) nor parec (PulseAudio) could be started: {e}"))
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
