//! The test signal for setting speaker levels: pink noise on one channel (or both) of one
//! output, through the whole chain, so an SPL meter (or a measuring mic) shows each speaker's
//! level as you trim it.
//!
//! It is the core's test-signal function, and its limits are enforced here, never by a caller
//! (a page, a plugin): the person must confirm the level, it's at most −20 dBFS RMS, it fades in
//! over a second, lasts at most 30 s, and plays only on a speaker that is alone in its zone and
//! not playing anything else. It's never played by Hearth on its own, nor in tests.

use std::path::PathBuf;

use anyhow::{Result, anyhow, bail};
use serde::Deserialize;

use crate::zone::{Cmd, PlayState, QueueItem, ZoneManager};

pub const RATE: u32 = 48_000;
/// The loudest test signal (RMS, dBFS).
pub const MAX_LEVEL_DB: f64 = -20.0;
pub const DEFAULT_LEVEL_DB: f64 = -30.0;
pub const MAX_SECONDS: u32 = 30;
const FADE_IN_S: f64 = 1.0;

#[derive(Debug, Deserialize)]
pub struct Request {
    /// "left", "right" or "both".
    #[serde(default = "both")]
    pub channel: String,
    /// RMS level in dBFS (≤ −20).
    #[serde(default = "default_level")]
    pub level_db: f64,
    #[serde(default = "default_seconds")]
    pub seconds: u32,
    /// The person confirmed the level (the page asks before every start).
    #[serde(default)]
    pub confirm: bool,
}

fn both() -> String {
    "both".into()
}
fn default_level() -> f64 {
    DEFAULT_LEVEL_DB
}
fn default_seconds() -> u32 {
    10
}

/// Check a request against the limits; returns the channel mask (left, right).
pub fn check(r: &Request) -> Result<(bool, bool)> {
    if !r.confirm {
        bail!("confirm the level first: the test signal plays pink noise on the speaker");
    }
    if !r.level_db.is_finite() || r.level_db > MAX_LEVEL_DB {
        bail!("the test signal is at most {MAX_LEVEL_DB} dBFS");
    }
    if r.level_db < -60.0 {
        bail!("the test signal is at least −60 dBFS");
    }
    if r.seconds == 0 || r.seconds > MAX_SECONDS {
        bail!("the test signal lasts 1 to {MAX_SECONDS} seconds");
    }
    match r.channel.as_str() {
        "left" => Ok((true, false)),
        "right" => Ok((false, true)),
        "both" => Ok((true, true)),
        _ => bail!("channel must be left, right or both"),
    }
}

/// Pink noise (Paul Kellet's filter on white noise), scaled to `level_db` RMS, with a fade in.
pub fn pink(frames: usize, level_db: f64, seed: u32) -> Vec<f32> {
    let mut x = seed.max(1);
    let mut b = [0.0f64; 7];
    let mut out: Vec<f64> = Vec::with_capacity(frames);
    for _ in 0..frames {
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        let w = x as f64 / u32::MAX as f64 * 2.0 - 1.0;
        b[0] = 0.99886 * b[0] + w * 0.0555179;
        b[1] = 0.99332 * b[1] + w * 0.0750759;
        b[2] = 0.96900 * b[2] + w * 0.1538520;
        b[3] = 0.86650 * b[3] + w * 0.3104856;
        b[4] = 0.55000 * b[4] + w * 0.5329522;
        b[5] = -0.7616 * b[5] - w * 0.0168980;
        out.push(b[0] + b[1] + b[2] + b[3] + b[4] + b[5] + b[6] + w * 0.5362);
        b[6] = w * 0.115926;
    }
    let rms = (out.iter().map(|v| v * v).sum::<f64>() / frames.max(1) as f64).sqrt().max(1e-12);
    let gain = 10f64.powf(level_db.min(MAX_LEVEL_DB) / 20.0) / rms;
    let fade = (FADE_IN_S * RATE as f64) as usize;
    out.iter().enumerate().map(|(i, v)| ((v * gain * (i as f64 / fade as f64).min(1.0)) as f32).clamp(-1.0, 1.0)).collect()
}

fn wav_file(r: &Request, mask: (bool, bool)) -> Result<PathBuf> {
    let frames = (RATE * r.seconds) as usize;
    let noise = pink(frames, r.level_db, 0x9e37_79b9);
    write_wav(&format!("{}-{}-{}", r.channel, (r.level_db * 10.0) as i64, r.seconds), &noise, mask)
}

/// A plugin's own test signal (a measuring sweep, `outputs.test_signal`) made safe: scaled so
/// its RMS is `level_db` (never above [`MAX_LEVEL_DB`]), with 10 ms fades at both ends, at
/// most [`MAX_SECONDS`] long. Mono samples at 48 kHz.
pub fn shape_signal(samples: &[f32], level_db: f64) -> Result<Vec<f32>> {
    if samples.is_empty() {
        bail!("the test signal is empty");
    }
    if samples.len() > (RATE * MAX_SECONDS) as usize {
        bail!("the test signal lasts at most {MAX_SECONDS} seconds");
    }
    let rms = (samples.iter().map(|v| (*v as f64).powi(2)).sum::<f64>() / samples.len() as f64).sqrt();
    if !rms.is_finite() || rms < 1e-6 {
        bail!("the test signal is silent");
    }
    let gain = 10f64.powf(level_db.min(MAX_LEVEL_DB) / 20.0) / rms;
    let fade = (0.01 * RATE as f64) as usize;
    let n = samples.len();
    Ok(samples
        .iter()
        .enumerate()
        .map(|(i, v)| {
            let mut g = gain;
            if i < fade {
                g *= i as f64 / fade as f64;
            }
            if n - i <= fade {
                g *= (n - i - 1) as f64 / fade as f64;
            }
            ((*v as f64 * g) as f32).clamp(-1.0, 1.0)
        })
        .collect())
}

/// Play a plugin's test signal on `output_id`, under every limit of [`start`]: confirmed,
/// at most −20 dBFS RMS, at most 30 s, a speaker alone in an idle zone. Returns its length (s).
pub fn start_signal(zones: &ZoneManager, output_id: &str, r: &Request, samples: &[f32]) -> Result<f64> {
    let check_req = Request { seconds: ((samples.len() as f64 / RATE as f64).ceil() as u32).max(1), channel: r.channel.clone(), level_db: r.level_db, confirm: r.confirm };
    let mask = check(&check_req)?;
    let shaped = shape_signal(samples, r.level_db)?;
    let path = write_wav(&format!("signal-{}-{}", r.channel, shaped.len()), &shaped, mask)?;
    play(zones, output_id, path, shaped.len() as i64 * 1000 / RATE as i64, "Measuring sweep")?;
    Ok(shaped.len() as f64 / RATE as f64)
}

fn write_wav(tag: &str, noise: &[f32], mask: (bool, bool)) -> Result<PathBuf> {
    let path = std::env::temp_dir().join(format!("hearth-testtone-{}-{tag}.wav", std::process::id()));
    let frames = noise.len();
    let data_len = (frames * 4) as u32;
    let mut wav = Vec::with_capacity(44 + frames * 4);
    wav.extend(b"RIFF");
    wav.extend((36 + data_len).to_le_bytes());
    wav.extend(b"WAVEfmt ");
    wav.extend(16u32.to_le_bytes());
    wav.extend(1u16.to_le_bytes());
    wav.extend(2u16.to_le_bytes());
    wav.extend(RATE.to_le_bytes());
    wav.extend((RATE * 4).to_le_bytes());
    wav.extend(4u16.to_le_bytes());
    wav.extend(16u16.to_le_bytes());
    wav.extend(b"data");
    wav.extend(data_len.to_le_bytes());
    for v in noise {
        let s = (v * 32767.0) as i16;
        wav.extend((if mask.0 { s } else { 0 }).to_le_bytes());
        wav.extend((if mask.1 { s } else { 0 }).to_le_bytes());
    }
    std::fs::write(&path, wav)?;
    Ok(path)
}

/// Start the test signal on `output_id`, after checking every limit.
pub fn start(zones: &ZoneManager, output_id: &str, r: &Request) -> Result<()> {
    let mask = check(r)?;
    play(zones, output_id, wav_file(r, mask)?, r.seconds as i64 * 1000, &format!("Test signal ({})", r.channel))
}

/// Play a prepared test signal file, if the speaker is alone and idle.
fn play(zones: &ZoneManager, output_id: &str, path: PathBuf, duration_ms: i64, title: &str) -> Result<()> {
    let zone = zones.zone_of_output(output_id).ok_or_else(|| anyhow!("this speaker has no zone (hidden?)"))?;
    let snap = zones.snapshot(&zone).ok_or_else(|| anyhow!("no zone"))?;
    if snap.outputs.len() > 1 {
        bail!("ungroup this speaker first: the test signal plays on one speaker at a time");
    }
    let ours = snap.now_playing.as_ref().is_some_and(|q| q.source.as_deref() == Some("testtone"));
    if snap.state == PlayState::Playing && !ours {
        bail!("{} is playing; stop it first", snap.name);
    }
    let item = QueueItem {
        track_id: 0,
        title: title.to_string(),
        artist: "Hearth".into(),
        album: "Speaker setup".into(),
        album_id: 0,
        duration_ms,
        path,
        art_url: None,
        source: Some("testtone".into()),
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
    Ok(())
}

/// Stop the test signal (only if it's what plays).
pub fn stop(zones: &ZoneManager, output_id: &str) -> Result<bool> {
    let zone = zones.zone_of_output(output_id).ok_or_else(|| anyhow!("this speaker has no zone"))?;
    let snap = zones.snapshot(&zone).ok_or_else(|| anyhow!("no zone"))?;
    if snap.now_playing.as_ref().is_some_and(|q| q.source.as_deref() == Some("testtone")) {
        zones.send(&zone, Cmd::SetQueue { items: vec![], start: 0, position_ms: 0, play: false })?;
        return Ok(true);
    }
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn req(level_db: f64, confirm: bool) -> Request {
        Request { channel: "left".into(), level_db, seconds: 5, confirm }
    }

    #[test]
    fn limits_are_enforced() {
        assert!(check(&req(-30.0, false)).is_err(), "needs confirming");
        assert!(check(&req(-10.0, true)).is_err(), "above the cap");
        assert!(check(&req(f64::NAN, true)).is_err());
        assert!(check(&Request { seconds: 31, ..req(-30.0, true) }).is_err());
        assert!(check(&Request { channel: "sub".into(), ..req(-30.0, true) }).is_err());
        assert_eq!(check(&req(-20.0, true)).unwrap(), (true, false));
    }

    #[test]
    fn a_plugins_signal_is_capped_faded_and_limited_in_length() {
        let sweep: Vec<f32> = (0..RATE as usize).map(|i| (i as f32 * 0.05).sin()).collect();
        let s = shape_signal(&sweep, 0.0).unwrap();
        let rms = (s.iter().map(|v| (*v as f64).powi(2)).sum::<f64>() / s.len() as f64).sqrt();
        assert!(20.0 * rms.log10() < MAX_LEVEL_DB + 0.1, "asked for 0 dBFS, got {}", 20.0 * rms.log10());
        assert_eq!(s[0], 0.0);
        assert!(s[s.len() - 1].abs() < 1e-6);
        assert!(shape_signal(&vec![0.5; (RATE * 31) as usize], -30.0).is_err(), "too long");
        assert!(shape_signal(&vec![0.0; 100], -30.0).is_err(), "silent");
    }

    #[test]
    fn pink_noise_has_the_level_asked_and_never_more_than_the_cap() {
        let n = pink(RATE as usize * 4, -30.0, 7);
        let after_fade = &n[RATE as usize * 2..];
        let power = after_fade.iter().map(|v| (*v as f64).powi(2)).sum::<f64>() / after_fade.len() as f64;
        assert!((10.0 * power.log10() + 30.0).abs() < 1.0, "{}", 10.0 * power.log10());
        assert!(n[0].abs() < 1e-3, "fades in");
        let loud = pink(RATE as usize * 4, 0.0, 7);
        let loud_power = loud[RATE as usize * 2..].iter().map(|v| (*v as f64).powi(2)).sum::<f64>() / (RATE as f64 * 2.0);
        assert!(10.0 * loud_power.log10() < MAX_LEVEL_DB + 1.0, "the cap holds even if asked for more");
        // pink, not white: the sample-to-sample differences (the treble) carry far less than
        // white noise's twice the power
        let diff = after_fade.windows(2).map(|w| ((w[1] - w[0]) as f64).powi(2)).sum::<f64>() / after_fade.len() as f64;
        assert!(diff < power * 0.5, "falls off towards the treble: {}", diff / power);
    }
}
