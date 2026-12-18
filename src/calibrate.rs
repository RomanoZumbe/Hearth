//! Speaker calibration with a phone microphone: the server plays five short chirps on one
//! output at known play-at times; the Hearth app records them, finds them in the recording and
//! reports when each was heard (server clock). The median difference is that output's latency,
//! used by `output::delay_plan` to line up mixed groups.
//!
//! Self-buffering devices (MPD, Sonos) are measured while they play the signal (see
//! [`crate::devsync`]); their stored latency is only what comes after their reported position
//! (sound card, amplifier), since the rest changes with every start and is measured live.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow, bail};
use serde::{Deserialize, Serialize};

use crate::zone::{Cmd, PlayState, QueueItem, ZoneManager};

pub const RATE: u32 = 48_000;
pub const OFFSETS_MS: [i64; 5] = [1000, 2000, 3000, 4000, 5000];
pub const CHIRP_MS: u32 = 60;
pub const F0: f64 = 1000.0;
pub const F1: f64 = 6000.0;
const TOTAL_MS: u32 = 6500;
/// For measured devices the signal goes on with silence, so the measurement settles (a Sonos
/// needs a few seconds) and is still running when the app reports.
const DEVICE_TOTAL_MS: u32 = 14_000;

#[derive(Debug, Serialize)]
pub struct Signal {
    /// Play-at time (server ns) of the signal's first frame.
    pub starts_at: i64,
    pub offsets_ms: Vec<i64>,
    pub chirp_ms: u32,
    pub f0: f64,
    pub f1: f64,
    pub rate: u32,
}

#[derive(Debug, Deserialize)]
pub struct Report {
    pub starts_at: i64,
    /// When each chirp was heard (server ns), in any order; missing ones may be left out.
    pub onsets: Vec<i64>,
}

#[derive(Debug, Serialize)]
pub struct Outcome {
    pub latency_ms: i64,
    /// Spread of the individual measurements (ms); large values mean an unreliable result.
    pub spread_ms: f64,
    pub matched: usize,
    /// "position": the delay after the device's reported position (MPD, Sonos); "stream":
    /// from the stream start (everything else).
    pub basis: &'static str,
    /// The device's own measured delay at the time (measured devices only).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub device_delay_ms: Option<f64>,
}

/// One chirp sample: logarithmic sweep F0→F1 with a Hann envelope (also used by the app).
pub fn chirp(i: usize) -> f32 {
    let n = (RATE as u64 * CHIRP_MS as u64 / 1000) as usize;
    if i >= n {
        return 0.0;
    }
    let t = i as f64 / RATE as f64;
    let dur = CHIRP_MS as f64 / 1000.0;
    let k = (F1 / F0).ln();
    let phase = 2.0 * std::f64::consts::PI * F0 * dur / k * ((t / dur * k).exp() - 1.0);
    let env = 0.5 - 0.5 * (2.0 * std::f64::consts::PI * i as f64 / (n - 1) as f64).cos();
    (0.5 * env * phase.sin()) as f32
}

/// The calibration signal as a WAV file (mono 16-bit), written once to the temp directory.
fn signal_file(total_ms: u32) -> Result<PathBuf> {
    let path = std::env::temp_dir().join(format!("hearth-calibration-{}-{total_ms}.wav", std::process::id()));
    if path.exists() {
        return Ok(path);
    }
    let frames = (RATE as u64 * total_ms as u64 / 1000) as usize;
    let mut pcm = vec![0i16; frames];
    for off in OFFSETS_MS {
        let start = (off as usize) * RATE as usize / 1000;
        for i in 0..(RATE as usize * CHIRP_MS as usize / 1000) {
            pcm[start + i] = (chirp(i) * 32767.0) as i16;
        }
    }
    let data_len = (frames * 2) as u32;
    let mut wav = Vec::with_capacity(44 + frames * 2);
    wav.extend(b"RIFF");
    wav.extend((36 + data_len).to_le_bytes());
    wav.extend(b"WAVEfmt ");
    wav.extend(16u32.to_le_bytes());
    wav.extend(1u16.to_le_bytes());
    wav.extend(1u16.to_le_bytes());
    wav.extend(RATE.to_le_bytes());
    wav.extend((RATE * 2).to_le_bytes());
    wav.extend(2u16.to_le_bytes());
    wav.extend(16u16.to_le_bytes());
    wav.extend(b"data");
    wav.extend(data_len.to_le_bytes());
    for s in pcm {
        wav.extend(s.to_le_bytes());
    }
    std::fs::write(&path, wav)?;
    Ok(path)
}

/// Play the signal on `output_id` (alone in an idle zone) and return its timing.
pub fn start(zones: &ZoneManager, output_id: &str) -> Result<Signal> {
    let zone = zones.zone_of_output(output_id).ok_or_else(|| anyhow!("this speaker has no zone (hidden?)"))?;
    let snap = zones.snapshot(&zone).ok_or_else(|| anyhow!("no zone"))?;
    if snap.outputs.len() > 1 {
        bail!("ungroup this speaker first: calibration measures one speaker at a time");
    }
    let calibrating = snap.now_playing.as_ref().is_some_and(|q| q.source.as_deref() == Some("calibration"));
    if snap.state == PlayState::Playing && !calibrating {
        bail!("{} is playing; stop it before calibrating", snap.name);
    }
    let before = zones.item_started_at(&zone);
    let measured = zones.output(output_id).is_some_and(|o| !o.synced && crate::devsync::get(&o.id).is_some());
    let total = if measured { DEVICE_TOTAL_MS } else { TOTAL_MS };
    let item = QueueItem {
        track_id: 0,
        title: "Calibration".into(),
        artist: "Hearth".into(),
        album: "Speaker calibration".into(),
        album_id: 0,
        duration_ms: total as i64,
        path: signal_file(total)?,
        art_url: None,
        source: Some("calibration".into()),
        replaygain: None,
        rg_measured: false,
        uid: 0,
        added_by: None,
        added_by_name: None,
        added_at: None,
        stream_url: None,
        uri: None,
        no_history: false,
    };
    zones.send(&zone, Cmd::SetQueue { items: vec![item], start: 0, position_ms: 0, play: true })?;
    let deadline = Instant::now() + Duration::from_secs(4);
    while Instant::now() < deadline {
        if let Some(t) = zones.item_started_at(&zone).filter(|t| Some(*t) != before) {
            return Ok(Signal { starts_at: t, offsets_ms: OFFSETS_MS.to_vec(), chirp_ms: CHIRP_MS, f0: F0, f1: F1, rate: RATE });
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    bail!("the speaker didn't start playing")
}

/// Turn the heard times into a latency, store it, and clear the zone.
pub fn finish(zones: &ZoneManager, output_id: &str, report: &Report) -> Result<Outcome> {
    let output = zones.output(output_id).ok_or_else(|| anyhow!("no such output"))?;
    // Chirps are a second apart, so an onset alone doesn't say which chirp it was. Try every
    // onset/chirp pairing as the latency and keep the one most onsets agree with.
    let rel: Vec<f64> = report.onsets.iter().map(|on| (on - report.starts_at) as f64 / 1e6).collect();
    let expected: Vec<f64> = OFFSETS_MS.iter().map(|o| *o as f64).collect();
    let fits = |lat: f64| -> Vec<f64> { rel.iter().filter_map(|r| expected.iter().map(|e| r - e).find(|d| (d - lat).abs() <= 30.0)).collect() };
    let best = rel
        .iter()
        .flat_map(|r| expected.iter().map(move |e| r - e))
        .filter(|lat| (-500.0..5000.0).contains(lat))
        .map(|lat| (fits(lat).len(), lat))
        .max_by(|a, b| a.0.cmp(&b.0).then(b.1.total_cmp(&a.1))); // most matches, then the smaller latency
    let mut diffs = best.map(|(_, lat)| fits(lat)).unwrap_or_default();
    if diffs.len() < 3 {
        bail!("only {} of 5 chirps were heard; move the phone closer or turn the speaker up", diffs.len());
    }
    diffs.sort_by(f64::total_cmp);
    let median = diffs[diffs.len() / 2];
    let spread = diffs.iter().map(|d| (d - median).abs()).fold(0.0, f64::max);
    if spread > 30.0 {
        bail!("the measurements disagree by {spread:.0} ms (echo or noise?); try again closer to the speaker");
    }
    // The signal was already shifted by the current compensation; measure the raw latency.
    let applied = crate::output::delay_plan(std::slice::from_ref(&output), i64::MAX)[0] as f64 / 1e6;
    // A measured device: what its position reports explain is measured live; keep the rest.
    let device = (!output.synced).then(|| crate::devsync::get(output_id)).flatten().and_then(|d| d.recent(Duration::from_secs(60)));
    let (latency, after_position, device_ms) = match &device {
        Some(e) => ((median - e.delay_ms).round() as i64, true, Some(e.delay_ms)),
        None => ((median - applied).round() as i64, false, None),
    };
    zones.set_latency_measured(output_id, Some(latency), after_position)?;
    if let Some(z) = zones.zone_of_output(output_id) {
        let _ = zones.send(&z, Cmd::Clear);
    }
    match device_ms {
        Some(d) => {
            tracing::info!("calibration of {output_id}: heard {median:.0} ms late, the device reported {d:.0} ms: {latency} ms after its position (spread {spread:.1} ms, {} chirps)", diffs.len())
        }
        None => tracing::info!("calibration of {output_id}: {latency} ms (spread {spread:.1} ms, {} chirps)", diffs.len()),
    }
    Ok(Outcome { latency_ms: latency, spread_ms: spread, matched: diffs.len(), basis: if after_position { "position" } else { "stream" }, device_delay_ms: device_ms })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chirp_shape() {
        let n = (RATE * CHIRP_MS / 1000) as usize;
        assert_eq!(chirp(0), 0.0);
        assert_eq!(chirp(n), 0.0);
        let peak = (0..n).map(|i| chirp(i).abs()).fold(0.0, f32::max);
        assert!(peak > 0.45 && peak <= 0.5, "{peak}");
    }
}
