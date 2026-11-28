//! Announcements (Home Assistant plan, phase 4): a short sound or spoken message played on a
//! zone, on top of the music or instead of it.
//!
//! - **Duck** (the default): the music gets quieter (−20 dB, set per zone) while the
//!   announcement plays on top, then comes back. Ramps of 150 ms keep it from clicking.
//! - **Pause**: the music pauses, the announcement plays alone, the music continues where it
//!   was. A zone that plays nothing always plays the announcement alone.
//! - An optional chime comes first.
//!
//! The audio is fetched in full (http/https only, at most 10 MB and 5 minutes), decoded and
//! kept as mono at 48 kHz. Only addresses on the local network are allowed unless
//! `announce_allow_public` is set: Home Assistant serves its TTS on the LAN.
//!
//! Where it goes: after the content EQ (album, track, speaker EQ don't colour it), before the
//! room correction and speaker setup (it is corrected like everything the speaker plays). Each
//! output mixes it in at the play time it was given, so Hearth's own outputs in several zones
//! start it together (requests for the same address within a moment share the start time).
//! Outputs that buffer on their own (Sonos/UPnP, MPD, Cast) start it as soon as they can. A zone
//! that's playing starts it after the music it has already handed to its outputs (up to about
//! a second): the zone reports the real start in `announcing`.
//!
//! The announcement's volume (0–100, the slider's scale) is the zone's setting, the request's,
//! or the speaker's current volume, and never more than `announce_max_volume` (default 60).
//! Speakers whose volume Hearth sets in software play it at exactly that volume. Speakers that
//! set their own volume (Sonos, MPD, Cast, a bridge's hardware volume) only get quieter: Hearth
//! never turns a device up for an announcement. A muted speaker stays silent.
//!
//! Announcements are never recorded and never count as plays.

use std::net::{IpAddr, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};

use crate::clock;

/// Clips are kept as mono at this rate.
pub const RATE: u32 = 48_000;
/// Fade of the music's ducking (down before, back up after).
pub const RAMP_NS: i64 = 150_000_000;
/// The most that is fetched.
pub const MAX_BYTES: usize = 10 << 20;
/// The longest announcement.
pub const MAX_SECS: u64 = 300;
/// How far ahead of now an announcement starts (time to reach the outputs).
const LEAD_NS: i64 = 400_000_000;
/// Requests for the same address within this long start together.
const SHARE_NS: i64 = 1_500_000_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    #[default]
    Duck,
    Pause,
}

/// A zone's announcement settings (kept by its home speaker, so grouping doesn't lose them).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct ZoneSettings {
    pub mode: Mode,
    /// How much quieter the music gets (dB, −60…0).
    pub duck_db: f32,
    pub chime: bool,
    /// Announcement volume (0–100); `None`: the speaker's current volume.
    pub volume: Option<u32>,
}

impl Default for ZoneSettings {
    fn default() -> Self {
        Self { mode: Mode::Duck, duck_db: -20.0, chime: false, volume: None }
    }
}

impl ZoneSettings {
    pub fn clamped(mut self) -> Self {
        self.duck_db = if self.duck_db.is_finite() { self.duck_db.clamp(-60.0, 0.0) } else { -20.0 };
        self.volume = self.volume.map(|v| v.min(100));
        self
    }
}

const SETTINGS_KEY: &str = "announce_zones";

/// The announcement settings of the zone whose home speaker is `home`.
pub fn zone_settings(settings: &crate::settings::Settings, home: &str) -> ZoneSettings {
    settings
        .kv(SETTINGS_KEY)
        .and_then(|j| serde_json::from_str::<std::collections::HashMap<String, ZoneSettings>>(&j).ok())
        .and_then(|m| m.get(home).cloned())
        .unwrap_or_default()
}

pub fn set_zone_settings(settings: &crate::settings::Settings, home: &str, z: ZoneSettings) -> anyhow::Result<ZoneSettings> {
    let mut m: std::collections::HashMap<String, ZoneSettings> = settings.kv(SETTINGS_KEY).and_then(|j| serde_json::from_str(&j).ok()).unwrap_or_default();
    let z = z.clamped();
    m.insert(home.to_string(), z.clone());
    settings.set_kv(SETTINGS_KEY, &serde_json::to_string(&m)?)?;
    Ok(z)
}

// ---------- server-wide limits (hearth.toml) ----------

static MAX_VOLUME: AtomicU32 = AtomicU32::new(60);
static ALLOW_PUBLIC: AtomicBool = AtomicBool::new(false);

/// `announce_max_volume` and `announce_allow_public` from the config.
pub fn configure(max_volume: u32, allow_public: bool) {
    MAX_VOLUME.store(max_volume.min(100), Ordering::Relaxed);
    ALLOW_PUBLIC.store(allow_public, Ordering::Relaxed);
}

pub fn max_volume() -> u32 {
    MAX_VOLUME.load(Ordering::Relaxed)
}

// ---------- a clip ----------

/// An announcement ready to play: mono samples at [`RATE`], when it starts and how.
#[derive(Debug)]
pub struct Clip {
    pub id: u64,
    /// Reference-clock time (ns) of its first sample on Hearth's own outputs.
    pub start_ns: i64,
    pub samples: Arc<Vec<f32>>,
    pub mode: Mode,
    /// The music's gain while it plays (duck mode).
    pub duck: f32,
    /// Announcement volume (0–100) asked for; capped per output by [`output_gain`].
    pub volume: Option<u32>,
}

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

impl Clip {
    pub fn new(samples: Arc<Vec<f32>>, start_ns: i64, mode: Mode, duck_db: f32, volume: Option<u32>) -> Self {
        Self { id: NEXT_ID.fetch_add(1, Ordering::Relaxed), start_ns, samples, mode, duck: 10f32.powf(duck_db.clamp(-60.0, 0.0) / 20.0), volume }
    }

    pub fn len_ns(&self) -> i64 {
        clock::frames_to_ns(self.samples.len() as u64, RATE)
    }

    /// The same clip starting at another time (the next in line, once the one before ended).
    pub fn starting_at(&self, start_ns: i64) -> Self {
        Self { id: NEXT_ID.fetch_add(1, Ordering::Relaxed), start_ns, samples: self.samples.clone(), mode: self.mode, duck: self.duck, volume: self.volume }
    }
}

/// What a zone reports while announcing.
#[derive(Debug, Clone, Serialize)]
pub struct Info {
    pub mode: Mode,
    /// When it starts (ms since the epoch, server clock): later than asked in a playing zone
    /// whose outputs already have the next moments of music.
    pub start_ms: i64,
    /// Clock time (ms since the epoch, server clock) when the announcement started / ends.
    pub until_ms: i64,
    /// More announcements waiting after this one.
    pub pending: usize,
}

/// The music's gain at reference time `t` for a clip that starts at `start` on this output.
pub fn duck_at(clip: &Clip, start: i64, t: i64) -> f32 {
    if clip.mode != Mode::Duck {
        return 1.0;
    }
    let end = start + clip.len_ns();
    let down = if t <= start - RAMP_NS || t >= end + RAMP_NS {
        0.0
    } else if t < start {
        (t - (start - RAMP_NS)) as f32 / RAMP_NS as f32
    } else if t > end {
        ((end + RAMP_NS) - t) as f32 / RAMP_NS as f32
    } else {
        1.0
    };
    1.0 + (clip.duck - 1.0) * down
}

/// Whether a chunk at `play_at` (reference time) lasting `frames` touches the announcement or
/// its ramps.
pub fn overlaps(clip: &Clip, start: i64, play_at: i64, frames: usize, rate: u32) -> bool {
    let dur = clock::frames_to_ns(frames as u64, rate);
    play_at < start + clip.len_ns() + RAMP_NS && play_at + dur > start - RAMP_NS
}

/// The clip's sample at reference time `t` (linear interpolation; 0 outside).
fn sample_at(clip: &Clip, start: i64, t: i64) -> f32 {
    let rel = t - start;
    if rel < 0 {
        return 0.0;
    }
    let pos = rel as f64 * RATE as f64 / 1e9;
    let i = pos as usize;
    let s = &clip.samples;
    if i + 1 >= s.len() {
        return if i < s.len() { s[i] } else { 0.0 };
    }
    let f = (pos - i as f64) as f32;
    s[i] * (1.0 - f) + s[i + 1] * f
}

/// Mix the announcement into an interleaved chunk (`ch` channels at `rate`) that plays at
/// reference time `play_at`: the music ducks (duck mode) and the clip is added at `gain`.
pub fn mix(clip: &Clip, start: i64, play_at: i64, rate: u32, ch: usize, buf: &mut [f32], gain: f32) {
    let ch = ch.max(1);
    for (i, frame) in buf.chunks_mut(ch).enumerate() {
        let t = play_at + clock::frames_to_ns(i as u64, rate);
        let music = duck_at(clip, start, t);
        let a = sample_at(clip, start, t) * gain;
        for x in frame.iter_mut() {
            *x = *x * music + a;
        }
    }
}

/// The announcement's gain on this output (see the module docs).
pub fn output_gain(o: &crate::output::Output, volume: Option<u32>) -> f32 {
    if o.muted() {
        return 0.0;
    }
    let target = volume.unwrap_or_else(|| o.volume()).min(max_volume());
    if o.has_device_volume() {
        // the device applies its own volume to everything: only quieter, never louder
        let cur = crate::output::volume_curve(o.volume());
        if cur <= 0.0 {
            return 0.0;
        }
        (crate::output::volume_curve(target) / cur).min(1.0)
    } else {
        o.gain_at(target)
    }
}

// ---------- start times shared between zones ----------

static SHARED: Mutex<Option<(String, i64, i64)>> = Mutex::new(None);

/// When an announcement of `url` starts: soon, or with the one asked for a moment ago, so
/// several zones (Home Assistant asks each speaker in turn) start together.
pub fn start_for(url: &str) -> i64 {
    let now = clock::now_ns();
    let mut s = SHARED.lock();
    if let Some((u, asked, start)) = s.as_ref() {
        if u == url && now - asked < SHARE_NS && *start > now + 50_000_000 {
            return *start;
        }
    }
    let start = now + LEAD_NS;
    *s = Some((url.to_string(), now, start));
    start
}

// ---------- fetching ----------

#[derive(Debug)]
pub enum FetchError {
    /// Not an http(s) address.
    BadUrl(String),
    /// The address isn't on the local network (and public ones aren't allowed).
    NotAllowed(String),
    TooLarge,
    TooLong,
    /// Fetched, but not audio Hearth can read.
    Unreadable(String),
    /// Couldn't be fetched.
    Network(String),
}

impl std::fmt::Display for FetchError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            FetchError::BadUrl(m) | FetchError::NotAllowed(m) | FetchError::Unreadable(m) | FetchError::Network(m) => f.write_str(m),
            FetchError::TooLarge => write!(f, "the announcement is larger than {} MB", MAX_BYTES >> 20),
            FetchError::TooLong => write!(f, "the announcement is longer than {} minutes", MAX_SECS / 60),
        }
    }
}

/// An address on this machine or the local network (private, link-local, CGNAT, ULA).
pub fn local_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v) => {
            let o = v.octets();
            v.is_loopback() || v.is_private() || v.is_link_local() || (o[0] == 100 && (o[1] & 0xc0) == 64)
        }
        IpAddr::V6(v) => {
            if let Some(m) = v.to_ipv4_mapped() {
                return local_ip(IpAddr::V4(m));
            }
            let s = v.segments();
            v.is_loopback() || (s[0] & 0xfe00) == 0xfc00 || (s[0] & 0xffc0) == 0xfe80
        }
    }
}

/// Host and port of an http(s) address.
fn host_port(url: &str) -> Result<(String, u16), FetchError> {
    let bad = || FetchError::BadUrl("only http(s) addresses can be announced".into());
    let (rest, port) = if let Some(r) = url.strip_prefix("http://") {
        (r, 80)
    } else if let Some(r) = url.strip_prefix("https://") {
        (r, 443)
    } else {
        return Err(bad());
    };
    if url.len() > 4096 {
        return Err(bad());
    }
    let auth = rest.split(['/', '?', '#']).next().unwrap_or("");
    let auth = auth.rsplit('@').next().unwrap_or(auth);
    if auth.is_empty() {
        return Err(bad());
    }
    if let Some(v6) = auth.strip_prefix('[') {
        let (h, tail) = v6.split_once(']').ok_or_else(bad)?;
        let p = tail.strip_prefix(':').map(|p| p.parse().map_err(|_| bad())).transpose()?.unwrap_or(port);
        return Ok((h.to_string(), p));
    }
    match auth.rsplit_once(':') {
        Some((h, p)) => Ok((h.to_string(), p.parse().map_err(|_| bad())?)),
        None => Ok((auth.to_string(), port)),
    }
}

/// May this address be fetched? http(s), and on the local network unless public addresses
/// are allowed.
pub fn check_url(url: &str) -> Result<(), FetchError> {
    let (host, port) = host_port(url.trim())?;
    if ALLOW_PUBLIC.load(Ordering::Relaxed) {
        return Ok(());
    }
    let addrs: Vec<IpAddr> = (host.as_str(), port)
        .to_socket_addrs()
        .map_err(|e| FetchError::Network(format!("can't find {host}: {e}")))?
        .map(|a| a.ip())
        .collect();
    if addrs.is_empty() || !addrs.iter().all(|ip| local_ip(*ip)) {
        return Err(FetchError::NotAllowed(format!("{host} isn't on the local network (announcements come from Home Assistant on the LAN; set announce_allow_public to allow others)")));
    }
    Ok(())
}

static CACHE: Mutex<Option<(String, Instant, Arc<Vec<f32>>)>> = Mutex::new(None);

/// Fetch and decode an announcement into mono samples at [`RATE`]. The last one is kept for
/// a few seconds, so several zones asking for it don't fetch it again.
pub fn fetch(url: &str) -> Result<Arc<Vec<f32>>, FetchError> {
    let url = url.trim();
    check_url(url)?;
    if let Some((u, at, s)) = CACHE.lock().as_ref() {
        if u == url && at.elapsed() < Duration::from_secs(10) {
            return Ok(s.clone());
        }
    }
    let mut res = crate::audio::Decoder::http_agent()
        .get(url)
        .header("User-Agent", crate::services::user_agent())
        .call()
        .map_err(|e| FetchError::Network(format!("couldn't fetch the announcement: {e}")))?;
    if !res.status().is_success() {
        return Err(FetchError::Network(format!("the announcement's address answered HTTP {}", res.status())));
    }
    if res.headers().get("content-length").and_then(|v| v.to_str().ok()).and_then(|v| v.parse::<usize>().ok()).is_some_and(|n| n > MAX_BYTES) {
        return Err(FetchError::TooLarge);
    }
    let ctype = res.headers().get("content-type").and_then(|v| v.to_str().ok()).unwrap_or("").split(';').next().unwrap_or("").trim().to_lowercase();
    let bytes = res
        .body_mut()
        .with_config()
        .limit(MAX_BYTES as u64 + 1)
        .read_to_vec()
        .map_err(|e| if e.to_string().to_lowercase().contains("limit") { FetchError::TooLarge } else { FetchError::Network(format!("couldn't fetch the announcement: {e}")) })?;
    if bytes.len() > MAX_BYTES {
        return Err(FetchError::TooLarge);
    }
    let path = url.split(['?', '#']).next().unwrap_or(url).to_lowercase();
    let ext = match ctype.as_str() {
        "audio/mpeg" | "audio/mp3" => Some("mp3"),
        "audio/wav" | "audio/x-wav" | "audio/wave" | "audio/vnd.wave" => Some("wav"),
        "audio/flac" | "audio/x-flac" => Some("flac"),
        "audio/ogg" | "application/ogg" | "audio/opus" => Some("ogg"),
        "audio/aac" | "audio/mp4" | "audio/x-m4a" => Some("m4a"),
        _ => ["mp3", "wav", "flac", "ogg", "opus", "m4a", "aac"].into_iter().find(|e| path.ends_with(&format!(".{e}"))),
    };
    let samples = Arc::new(decode(bytes, ext)?);
    *CACHE.lock() = Some((url.to_string(), Instant::now(), samples.clone()));
    Ok(samples)
}

/// Decode a whole file into mono at [`RATE`].
pub fn decode(bytes: Vec<u8>, ext: Option<&str>) -> Result<Vec<f32>, FetchError> {
    let mut d = crate::audio::Decoder::open_bytes(bytes, ext).map_err(|e| FetchError::Unreadable(format!("{e:#}")))?;
    let mut mono: Vec<f32> = Vec::new();
    let mut src_rate = 0u32;
    loop {
        match d.next_chunk() {
            Ok(Some(c)) => {
                src_rate = c.format.rate.max(1);
                let ch = c.format.channels.max(1) as usize;
                for f in c.samples.chunks(ch) {
                    mono.push(f.iter().sum::<f32>() / ch as f32);
                }
                if mono.len() as u64 > MAX_SECS * src_rate as u64 {
                    return Err(FetchError::TooLong);
                }
            }
            Ok(None) => break,
            Err(e) => {
                if mono.is_empty() {
                    return Err(FetchError::Unreadable(format!("{e:#}")));
                }
                break; // a damaged end: play what was read
            }
        }
    }
    if mono.is_empty() {
        return Err(FetchError::Unreadable("the file holds no audio".into()));
    }
    Ok(resample(&mono, src_rate, RATE))
}

/// Linear resampling (speech and chimes; this isn't the music path).
pub fn resample(x: &[f32], from: u32, to: u32) -> Vec<f32> {
    if from == to || x.is_empty() {
        return x.to_vec();
    }
    let n = (x.len() as u64 * to as u64 / from as u64).max(1) as usize;
    (0..n)
        .map(|i| {
            let pos = i as f64 * from as f64 / to as f64;
            let j = pos as usize;
            let f = (pos - j as f64) as f32;
            let a = x[j.min(x.len() - 1)];
            let b = x[(j + 1).min(x.len() - 1)];
            a * (1.0 - f) + b * f
        })
        .collect()
}

/// A short two-note chime (and a moment of quiet) before the announcement.
pub fn chime() -> Vec<f32> {
    let note = |hz: f32, secs: f32| -> Vec<f32> {
        let n = (secs * RATE as f32) as usize;
        (0..n)
            .map(|i| {
                let t = i as f32 / RATE as f32;
                let attack = (t / 0.01).min(1.0);
                let decay = (-t * 5.0).exp();
                0.35 * attack * decay * (2.0 * std::f32::consts::PI * hz * t).sin()
            })
            .collect()
    };
    let mut v = note(880.0, 0.35);
    v.extend(note(660.0, 0.6));
    v.extend(std::iter::repeat_n(0.0, (RATE as f32 * 0.2) as usize));
    v
}

/// The samples to play: the chime first if asked.
pub fn with_chime(samples: &Arc<Vec<f32>>, chime_first: bool) -> Arc<Vec<f32>> {
    if !chime_first {
        return samples.clone();
    }
    let mut v = chime();
    v.extend_from_slice(samples);
    Arc::new(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clip(mode: Mode, secs: f32, level: f32) -> Clip {
        Clip::new(Arc::new(vec![level; (secs * RATE as f32) as usize]), 1_000_000_000, mode, -20.0, None)
    }

    #[test]
    fn ducking_levels_and_ramps() {
        let c = clip(Mode::Duck, 1.0, 0.0);
        let s = c.start_ns;
        assert!((duck_at(&c, s, s - RAMP_NS - 1) - 1.0).abs() < 1e-6, "untouched before the ramp");
        assert!((duck_at(&c, s, s + 500_000_000) - 0.1).abs() < 1e-4, "−20 dB while it plays");
        let mid = duck_at(&c, s, s - RAMP_NS / 2);
        assert!((mid - 0.55).abs() < 1e-3, "half way down the ramp: {mid}");
        assert!((duck_at(&c, s, s + c.len_ns() + RAMP_NS + 1) - 1.0).abs() < 1e-6, "back after");
        let p = clip(Mode::Pause, 1.0, 0.0);
        assert_eq!(duck_at(&p, s, s + 500_000_000), 1.0, "pause mode doesn't duck (the music is paused)");
    }

    #[test]
    fn mixing_adds_the_clip_at_its_gain_over_ducked_music() {
        let c = clip(Mode::Duck, 1.0, 0.5);
        let rate = 48_000;
        // 0.25 s of stereo music at 1.0, from 0.25 s after the clip started
        let at = c.start_ns + 250_000_000;
        let mut buf = vec![1.0f32; rate as usize / 4 * 2];
        mix(&c, c.start_ns, at, rate, 2, &mut buf, 0.5);
        for x in &buf {
            assert!((x - (0.1 + 0.25)).abs() < 1e-3, "music at −20 dB plus the clip at half gain: {x}");
        }
        // a chunk well before is left alone
        let mut before = vec![1.0f32; 480];
        mix(&c, c.start_ns, c.start_ns - 1_000_000_000, rate, 2, &mut before, 1.0);
        assert!(before.iter().all(|x| *x == 1.0));
        assert!(!overlaps(&c, c.start_ns, c.start_ns - 1_000_000_000, 240, rate));
        assert!(overlaps(&c, c.start_ns, c.start_ns - RAMP_NS, 480, rate));
    }

    #[test]
    fn a_later_start_on_a_buffering_output_shifts_everything() {
        let c = clip(Mode::Duck, 1.0, 0.5);
        let late = c.start_ns + 3_000_000_000;
        let mut buf = vec![1.0f32; 96];
        mix(&c, late, late + 100_000_000, 48_000, 2, &mut buf, 1.0);
        assert!((buf[0] - 0.6).abs() < 1e-3);
        let mut early = vec![1.0f32; 96];
        mix(&c, late, c.start_ns + 100_000_000, 48_000, 2, &mut early, 1.0);
        assert!(early.iter().all(|x| *x == 1.0), "nothing at the time it played elsewhere");
    }

    #[test]
    fn local_addresses_only() {
        for ok in ["127.0.0.1", "10.1.2.3", "192.168.43.10", "172.20.0.1", "169.254.1.1", "100.100.1.1", "::1", "fd00::1", "fe80::1", "::ffff:192.168.1.2"] {
            assert!(local_ip(ok.parse().unwrap()), "{ok}");
        }
        for no in ["8.8.8.8", "93.184.216.34", "172.32.0.1", "2001:db8::1", "::ffff:8.8.8.8"] {
            assert!(!local_ip(no.parse().unwrap()), "{no}");
        }
        assert!(matches!(check_url("ftp://192.168.1.2/x.mp3"), Err(FetchError::BadUrl(_))));
        assert!(matches!(check_url("http://8.8.8.8/x.mp3"), Err(FetchError::NotAllowed(_))));
        assert!(check_url("http://127.0.0.1:8123/api/tts_proxy/a.mp3").is_ok());
        assert!(check_url("http://[::1]:8123/a.mp3").is_ok());
        assert!(matches!(check_url("http://user@8.8.8.8/x"), Err(FetchError::NotAllowed(_))));
    }

    #[test]
    fn decoding_a_wav_into_mono_48k() {
        // 0.5 s stereo 16-bit at 16 kHz: left 0.5, right 0
        let rate = 16_000u32;
        let n = rate / 2;
        let mut data = Vec::new();
        for _ in 0..n {
            data.extend_from_slice(&16384i16.to_le_bytes());
            data.extend_from_slice(&0i16.to_le_bytes());
        }
        let mut w = Vec::new();
        w.extend(b"RIFF");
        w.extend((36 + data.len() as u32).to_le_bytes());
        w.extend(b"WAVEfmt ");
        w.extend(16u32.to_le_bytes());
        w.extend(1u16.to_le_bytes());
        w.extend(2u16.to_le_bytes());
        w.extend(rate.to_le_bytes());
        w.extend((rate * 4).to_le_bytes());
        w.extend(4u16.to_le_bytes());
        w.extend(16u16.to_le_bytes());
        w.extend(b"data");
        w.extend((data.len() as u32).to_le_bytes());
        w.extend(data);
        let m = decode(w, Some("wav")).unwrap();
        assert!((m.len() as i64 - 24_000).abs() <= 2, "{} samples", m.len());
        assert!((m[1000] - 0.25).abs() < 1e-3, "left and right averaged: {}", m[1000]);
        assert!(matches!(decode(b"not audio at all".to_vec(), None), Err(FetchError::Unreadable(_))));
    }

    #[test]
    fn chime_and_shared_starts() {
        let c = chime();
        assert!(c.len() > RATE as usize && c.iter().all(|x| x.abs() <= 0.36));
        let a = start_for("http://127.0.0.1/a.mp3");
        let b = start_for("http://127.0.0.1/a.mp3");
        assert_eq!(a, b, "the same address a moment later starts together");
        let other = start_for("http://127.0.0.1/b.mp3");
        assert_ne!(other, a);
        let s = ZoneSettings { duck_db: -90.0, volume: Some(150), ..Default::default() }.clamped();
        assert_eq!((s.duck_db, s.volume), (-60.0, Some(100)));
    }
}
