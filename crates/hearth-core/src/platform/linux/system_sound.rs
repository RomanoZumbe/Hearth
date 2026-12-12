//! System sound on Linux: what the default output plays, from PipeWire (`pw-record`) or
//! PulseAudio (`parec`), as raw s16le 48 kHz stereo.

use std::process::{Command, Stdio};

use anyhow::{Result, anyhow};

use crate::platform::{Capture, SystemSound, on_path};
use crate::system_sound::{CHANNELS, RATE};

pub struct PipeWireCapture;

impl SystemSound for PipeWireCapture {
    fn available(&self) -> bool {
        on_path("pw-record") || on_path("parec")
    }

    fn needs(&self) -> &str {
        "pw-record or parec"
    }

    fn open(&self) -> Result<Capture> {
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
            return Capture::from_child(child);
        }
        let child = Command::new("parec")
            // without a latency, parec delivers about 2 s at once every 2 s: more than a live
            // input's backlog holds, so most of each burst would be dropped
            .args(["--device=@DEFAULT_MONITOR@", "--format=s16le", &format!("--rate={RATE}"), &format!("--channels={CHANNELS}"), "--raw", "--latency-msec=20"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| anyhow!("neither pw-record (PipeWire) nor parec (PulseAudio) could be started: {e}"))?;
        Capture::from_child(child)
    }
}
