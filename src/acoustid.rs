//! Track recognition on live inputs with AcoustID (an open, MusicBrainz-based service), for
//! sources that can't say what they play themselves (a turntable, a CD player on line in).
//!
//! - A fingerprint is made with Chromaprint's `fpcalc` from the input's raw audio (at most
//!   120 s); only the fingerprint and the length go out, with the user's own API key.
//! - Track starts are found in the level: silence (below −50 dBFS for at least 1 s, adjustable)
//!   between loud parts.
//! - AcoustID needs a track's full length, which a live input knows only once the track has
//!   ended: the first track is looked up when it ends (Now Playing shows "Listening…"
//!   meanwhile) and goes into the history. Once a track is known, its release is followed: after
//!   the next silence the next track is shown at once and checked with a lookup (using its
//!   expected length) 30 s in; if that fails, it falls back to waiting for the end.
//! - What a source says itself (a PC's player, a phone) always wins.

use std::collections::HashMap;
use std::io::Write;
use std::process::{Command, Stdio};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow, bail};
use serde_json::Value;

use crate::library::Library;

const WINDOW_MS: i64 = 100;
const MAX_AUDIO_S: usize = 120;

fn scale() -> i64 {
    std::env::var("HEARTH_RECOGNIZE_SCALE").ok().and_then(|v| v.parse::<i64>().ok()).filter(|v| *v > 0).unwrap_or(1)
}
/// A track must be this long before its end counts (shorter loud parts are noise).
fn min_track_ms() -> i64 {
    20_000 / scale()
}
/// The expected next track is checked this long after it started.
fn verify_ms() -> i64 {
    30_000 / scale()
}
/// On vinyl and tape, a pause at least this long is a side being turned.
fn side_gap_ms() -> i64 {
    8_000 / scale()
}

/// After a pause of `gap_ms`: expect the release's next track? Not after a side was turned.
pub fn expect_next_after(gap_ms: Option<i64>, medium: Option<&crate::media::Medium>) -> bool {
    !(medium.is_some_and(crate::media::has_sides) && gap_ms.is_none_or(|g| g >= side_gap_ms()))
}

// ---------- settings ----------

/// The settings, as kept in the library's meta table.
#[derive(Debug, Clone, serde::Serialize)]
pub struct Settings {
    /// A key is set (it is never sent back).
    pub key: bool,
    /// `fpcalc` was found.
    pub fpcalc: bool,
    pub silence_db: f64,
    pub silence_ms: i64,
    /// Inputs with recognition switched off.
    pub off: Vec<String>,
}

fn meta_get(lib: &Library, k: &str) -> Option<String> {
    lib.meta_value(k)
}

pub fn key(lib: &Library) -> Option<String> {
    meta_get(lib, "acoustid_key").filter(|k| !k.is_empty())
}

pub fn settings(lib: &Library) -> Settings {
    Settings {
        key: key(lib).is_some(),
        fpcalc: fpcalc_available(),
        silence_db: meta_get(lib, "silence_db").and_then(|v| v.parse().ok()).unwrap_or(-50.0),
        silence_ms: meta_get(lib, "silence_ms").and_then(|v| v.parse().ok()).unwrap_or(1000),
        off: meta_get(lib, "recognize_off").and_then(|v| serde_json::from_str(&v).ok()).unwrap_or_default(),
    }
}

pub fn set_key(lib: &Library, key: Option<&str>) -> Result<()> {
    match key.map(str::trim).filter(|k| !k.is_empty()) {
        Some(k) => {
            if k.len() > 100 || !k.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') {
                bail!("that doesn't look like an AcoustID API key");
            }
            lib.set_meta_value("acoustid_key", Some(k))
        }
        None => lib.set_meta_value("acoustid_key", None),
    }
}

pub fn set_silence(lib: &Library, db: Option<f64>, ms: Option<i64>) -> Result<()> {
    if let Some(db) = db {
        if !(-80.0..=-20.0).contains(&db) {
            bail!("silence threshold: −80 to −20 dBFS");
        }
        lib.set_meta_value("silence_db", Some(&db.to_string()))?;
    }
    if let Some(ms) = ms {
        if !(300..=10_000).contains(&ms) {
            bail!("silence length: 300 to 10 000 ms");
        }
        lib.set_meta_value("silence_ms", Some(&ms.to_string()))?;
    }
    Ok(())
}

pub fn set_input_on(lib: &Library, input_id: &str, on: bool) -> Result<()> {
    let mut off = settings(lib).off;
    off.retain(|x| x != input_id);
    if !on {
        off.push(input_id.to_string());
    }
    lib.set_meta_value("recognize_off", Some(&serde_json::to_string(&off)?))
}

/// Does AcoustID listen on this input (a key, fpcalc, and not switched off for it)?
pub fn active_for(lib: &Library, input_id: &str) -> bool {
    key(lib).is_some() && fpcalc_available() && !settings(lib).off.iter().any(|x| x == input_id)
}

/// `HEARTH_FPCALC`, else `fpcalc` next to Hearth's own program (e.g. `fpcalc.exe` put into
/// Hearth's folder on Windows), else `fpcalc` on the PATH.
fn fpcalc_path() -> String {
    if let Ok(p) = std::env::var("HEARTH_FPCALC") {
        return p;
    }
    let beside = std::env::current_exe().ok().and_then(|e| e.parent().map(|d| d.join(format!("fpcalc{}", std::env::consts::EXE_SUFFIX)))).filter(|p| p.is_file());
    beside.map(|p| p.to_string_lossy().into_owned()).unwrap_or_else(|| "fpcalc".into())
}

/// Is Chromaprint's `fpcalc` there? (Checked at most once a minute.)
pub fn fpcalc_available() -> bool {
    static LAST: parking_lot::Mutex<Option<(Instant, bool)>> = parking_lot::Mutex::new(None);
    let mut l = LAST.lock();
    if let Some((at, ok)) = *l {
        if at.elapsed() < Duration::from_secs(60) {
            return ok;
        }
    }
    let ok = Command::new(fpcalc_path()).arg("-version").stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success());
    *l = Some((Instant::now(), ok));
    ok
}

// ---------- finding tracks in the level ----------

/// What the level says.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Boundary {
    /// Loud audio began (after silence, or at the start); `gap_ms`: the silence before it.
    Start { at_ms: i64, gap_ms: Option<i64> },
    /// Silence long enough after a long enough loud part: the track ended at `at_ms`.
    End { at_ms: i64, length_ms: i64 },
}

/// Splits a stream into tracks by silence, one level reading (dBFS) per 100 ms window.
#[derive(Debug, Clone)]
pub struct Segmenter {
    pub silence_db: f64,
    pub silence_ms: i64,
    pub min_track_ms: i64,
    loud_since: Option<i64>,
    last_loud: i64,
    quiet_since: Option<i64>,
    ended: bool,
    heard_any: bool,
    /// End of the loud part before the current silence (for the gap).
    last_before: i64,
}

impl Segmenter {
    pub fn new(silence_db: f64, silence_ms: i64, min_track_ms: i64) -> Self {
        Self { silence_db, silence_ms, min_track_ms, loud_since: None, last_loud: 0, quiet_since: None, ended: true, heard_any: false, last_before: 0 }
    }

    /// One window's level at time `t_ms` (its start).
    pub fn feed(&mut self, t_ms: i64, db: f64) -> Option<Boundary> {
        if db >= self.silence_db {
            self.quiet_since = None;
            if !self.ended {
                self.last_before = t_ms + WINDOW_MS;
            }
            self.last_loud = t_ms + WINDOW_MS;
            if self.ended {
                self.ended = false;
                self.loud_since = Some(t_ms);
                let gap = self.heard_any.then(|| t_ms - self.last_before);
                self.heard_any = true;
                return Some(Boundary::Start { at_ms: t_ms, gap_ms: gap });
            }
            return None;
        }
        let since = *self.quiet_since.get_or_insert(t_ms);
        if !self.ended && t_ms + WINDOW_MS - since >= self.silence_ms {
            self.ended = true;
            let start = self.loud_since.take().unwrap_or(since);
            let length = self.last_loud - start;
            // a short loud part (a click, a needle drop) isn't a track: no end for it
            if length >= self.min_track_ms {
                return Some(Boundary::End { at_ms: self.last_loud, length_ms: length });
            }
        }
        None
    }
}

/// A chunk's level in dBFS (RMS over all channels).
pub fn level_db(samples: &[f32]) -> f64 {
    if samples.is_empty() {
        return -120.0;
    }
    let ms = samples.iter().map(|s| (*s as f64) * (*s as f64)).sum::<f64>() / samples.len() as f64;
    if ms <= 0.0 { -120.0 } else { 10.0 * ms.log10() }
}

// ---------- following a release ----------

/// A track of the release being followed.
#[derive(Debug, Clone, PartialEq)]
pub struct ReleaseTrack {
    pub disc: i64,
    pub number: i64,
    pub title: String,
    pub artist: String,
    pub length_ms: Option<i64>,
}

#[derive(Debug, Clone)]
pub struct Following {
    pub release_id: String,
    pub album: String,
    pub art_url: Option<String>,
    pub tracks: Vec<ReleaseTrack>,
    /// Index of the track heard last.
    pub at: usize,
}

impl Following {
    /// The track expected after the one heard last.
    pub fn next(&self) -> Option<&ReleaseTrack> {
        self.tracks.get(self.at + 1)
    }
}

fn norm(s: &str) -> String {
    crate::metadata::norm(s)
}

/// Does a lookup result confirm the expected track?
pub fn confirms(expected: &ReleaseTrack, found: &Match) -> bool {
    norm(&expected.title) == norm(&found.title)
}

// ---------- AcoustID ----------

/// The best recording a lookup found.
#[derive(Debug, Clone, PartialEq)]
pub struct Match {
    pub recording_id: String,
    pub title: String,
    pub artist: String,
    pub score: f64,
    /// A release containing it: (id, title, disc, track number).
    pub release: Option<(String, String, i64, i64)>,
}

fn credit(v: &Value) -> String {
    v["artists"]
        .as_array()
        .map(|a| a.iter().map(|x| format!("{}{}", x["name"].as_str().unwrap_or(""), x["joinphrase"].as_str().unwrap_or(""))).collect::<String>())
        .filter(|s| !s.trim().is_empty())
        .or_else(|| v["artists"].as_array().map(|a| a.iter().filter_map(|x| x["name"].as_str()).collect::<Vec<_>>().join(", ")))
        .unwrap_or_default()
}

/// The best match in an AcoustID lookup answer (score at least 0.5, with a recording); among a
/// recording's releases, one on the format `prefer` ("vinyl", "cassette", …) is taken first.
pub fn best_match_for(v: &Value, prefer: Option<&str>) -> Result<Option<Match>> {
    let Some(mut m) = best_match(v)? else { return Ok(None) };
    if let Some(fmt) = prefer {
        let rec = v["results"].as_array().into_iter().flatten().flat_map(|r| r["recordings"].as_array().into_iter().flatten()).find(|r| r["id"].as_str() == Some(m.recording_id.as_str()));
        if let Some(rel) = rec
            .and_then(|r| r["releases"].as_array())
            .and_then(|rels| rels.iter().find(|rel| rel["mediums"].as_array().into_iter().flatten().any(|md| md["format"].as_str().is_some_and(|f| f.to_lowercase().contains(fmt)))))
        {
            if let (Some(id), Some(medium)) = (rel["id"].as_str(), rel["mediums"].as_array().and_then(|a| a.first())) {
                let track = medium["tracks"].as_array().and_then(|t| t.first());
                m.release = Some((id.to_string(), rel["title"].as_str().unwrap_or("").to_string(), medium["position"].as_i64().unwrap_or(1), track.and_then(|t| t["position"].as_i64()).unwrap_or(0)));
            }
        }
    }
    Ok(Some(m))
}

/// The best match in an AcoustID lookup answer (score at least 0.5, with a recording).
pub fn best_match(v: &Value) -> Result<Option<Match>> {
    if v["status"].as_str() == Some("error") {
        bail!("AcoustID: {}", v["error"]["message"].as_str().unwrap_or("error"));
    }
    let mut best: Option<Match> = None;
    for r in v["results"].as_array().into_iter().flatten() {
        let score = r["score"].as_f64().unwrap_or(0.0);
        if score < 0.5 {
            continue;
        }
        for rec in r["recordings"].as_array().into_iter().flatten() {
            let Some(title) = rec["title"].as_str() else { continue };
            let release = rec["releases"].as_array().into_iter().flatten().find_map(|rel| {
                let id = rel["id"].as_str()?;
                let medium = rel["mediums"].as_array()?.first()?;
                let track = medium["tracks"].as_array()?.first()?;
                Some((id.to_string(), rel["title"].as_str().unwrap_or("").to_string(), medium["position"].as_i64().unwrap_or(1), track["position"].as_i64().unwrap_or(0)))
            });
            let m = Match { recording_id: rec["id"].as_str().unwrap_or("").to_string(), title: title.to_string(), artist: credit(rec), score, release };
            if best.as_ref().is_none_or(|b| m.score > b.score || (m.score == b.score && b.release.is_none() && m.release.is_some())) {
                best = Some(m);
            }
        }
    }
    Ok(best)
}

/// Recognise a piece of audio (interleaved s16, at most the first two minutes are used) when a
/// key and fpcalc are there; `Ok(None)` when not recognised or not set up. For recordings.
pub fn identify(lib: &Library, pcm: &[i16], rate: u32, channels: u16, length_ms: i64) -> Result<Option<Match>> {
    let Some(key) = key(lib) else { return Ok(None) };
    if !fpcalc_available() {
        return Ok(None);
    }
    let max = MAX_AUDIO_S * rate as usize * channels as usize;
    let fp = fingerprint(&pcm[..pcm.len().min(max)], rate, channels)?;
    lookup(&key, &fp, (length_ms + 500) / 1000, None)
}

/// Fingerprint raw audio (interleaved s16le) with `fpcalc`.
fn fingerprint(pcm: &[i16], rate: u32, channels: u16) -> Result<String> {
    let mut child = Command::new(fpcalc_path())
        .args(["-format", "s16le", "-rate", &rate.to_string(), "-channels", &channels.to_string(), "-length", &MAX_AUDIO_S.to_string(), "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| anyhow!("fpcalc: {e}"))?;
    {
        let mut stdin = child.stdin.take().ok_or_else(|| anyhow!("fpcalc: no stdin"))?;
        let bytes: Vec<u8> = pcm.iter().flat_map(|s| s.to_le_bytes()).collect();
        let _ = stdin.write_all(&bytes);
    }
    let out = child.wait_with_output()?;
    let text = String::from_utf8_lossy(&out.stdout);
    text.lines().find_map(|l| l.strip_prefix("FINGERPRINT=")).map(str::to_string).filter(|f| !f.is_empty()).ok_or_else(|| anyhow!("fpcalc gave no fingerprint"))
}

/// Look a fingerprint up (at most 3 requests a second, as AcoustID asks).
fn lookup(key: &str, fp: &str, duration_s: i64, prefer: Option<&str>) -> Result<Option<Match>> {
    static LAST: parking_lot::Mutex<Option<Instant>> = parking_lot::Mutex::new(None);
    {
        let mut l = LAST.lock();
        if let Some(t) = *l {
            std::thread::sleep(Duration::from_millis(340).saturating_sub(t.elapsed()));
        }
        *l = Some(Instant::now());
    }
    let base = std::env::var("HEARTH_ACOUSTID_API").unwrap_or_else(|_| "https://api.acoustid.org".into());
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    let agent = AGENT.get_or_init(|| ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(15))).http_status_as_error(false).build().into());
    let mut res = agent.post(format!("{}/v2/lookup", base.trim_end_matches('/'))).header("User-Agent", &crate::metadata::user_agent()).send_form([
        ("client", key),
        ("format", "json"),
        ("meta", "recordings releases tracks"),
        ("duration", &duration_s.max(1).to_string()),
        ("fingerprint", fp),
    ])?;
    let v: Value = serde_json::from_str(&res.body_mut().with_config().limit(4 << 20).read_to_string()?)?;
    best_match_for(&v, prefer)
}

// ---------- the recognizer per input ----------

struct Recognizer {
    lib: Arc<Library>,
    id: String,
    rate: u32,
    channels: u16,
    seg: Segmenter,
    /// Audio of the current track (from its start, at most 120 s), s16 interleaved.
    pcm: Vec<i16>,
    t_ms: i64,
    window: Vec<f32>,
    track_start_wall: i64,
    following: Option<Following>,
    /// The expected track shown now, and whether it was confirmed.
    expected: Option<(ReleaseTrack, bool)>,
    listening: bool,
}

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

impl Recognizer {
    fn key(&self) -> Option<String> {
        key(&self.lib)
    }

    fn set_listening(&mut self, on: bool) {
        if self.listening != on {
            self.listening = on;
            crate::recognize::set_listening(&self.id, on);
        }
    }

    fn feed(&mut self, samples: &[f32]) {
        let max = MAX_AUDIO_S * self.rate as usize * self.channels as usize;
        if self.pcm.len() < max {
            self.pcm.extend(samples.iter().take(max - self.pcm.len()).map(|s| (s.clamp(-1.0, 1.0) * 32767.0) as i16));
        }
        self.window.extend_from_slice(samples);
        let per = (self.rate as usize * self.channels as usize * WINDOW_MS as usize) / 1000;
        while self.window.len() >= per {
            let w: Vec<f32> = self.window.drain(..per).collect();
            let db = level_db(&w);
            let t = self.t_ms;
            self.t_ms += WINDOW_MS;
            if let Some(b) = self.seg.feed(t, db) {
                self.on_boundary(b);
            }
            self.check_expected();
        }
    }

    fn on_boundary(&mut self, b: Boundary) {
        // a source reporting itself (a PC's player, a phone) wins: stay out of it
        if crate::recognize::reported_by_source(&self.id) {
            self.set_listening(false);
            return;
        }
        match b {
            Boundary::Start { gap_ms, .. } => {
                self.pcm.clear();
                self.track_start_wall = now_ms();
                let medium = crate::media::current(&self.id);
                if !expect_next_after(gap_ms, medium.as_ref()) && self.following.is_some() {
                    tracing::info!("a side was turned on {}: listening afresh", self.id);
                    self.following = None;
                }
                match self.following.as_ref().and_then(|f| f.next().cloned().map(|n| (n, f.album.clone(), f.art_url.clone()))) {
                    Some((next, album, art_url)) => {
                        self.set_listening(false);
                        crate::recognize::set(
                            &self.id,
                            hearth_core::proto::InputMeta {
                                dev: String::new(),
                                title: next.title.clone(),
                                artist: next.artist.clone(),
                                album,
                                duration_ms: next.length_ms.map(|l| l as u64),
                                position_ms: Some(0),
                                playing: true,
                                art_url,
                                source: Some("acoustid".into()),
                                ..Default::default()
                            },
                        );
                        if let Some(f) = self.following.as_mut() {
                            f.at += 1;
                        }
                        self.expected = Some((next, false));
                    }
                    None => self.set_listening(true),
                }
            }
            Boundary::End { length_ms, .. } => {
                let ended = now_ms();
                match self.expected.take() {
                    // the expected track was shown: it's over (confirmed or too short to check)
                    Some(_) => crate::recognize::set(&self.id, hearth_core::proto::InputMeta::default()),
                    None => self.identify_ended(length_ms, ended),
                }
                self.set_listening(false);
                self.pcm.clear();
            }
        }
    }

    /// The first track (or one after a failed check) ended: look it up with its real length.
    fn identify_ended(&mut self, length_ms: i64, ended: i64) {
        let Some(key) = self.key() else { return };
        let started = self.track_start_wall;
        let prefer = crate::media::current(&self.id).and_then(|m| crate::media::format_hint(&m));
        let m = fingerprint(&self.pcm, self.rate, self.channels).and_then(|fp| lookup(&key, &fp, (length_ms + 500) / 1000, prefer));
        match m {
            Ok(Some(m)) => {
                let (album, art) = match &m.release {
                    Some((rid, title, ..)) => (title.clone(), crate::covers::fetch_image(&caa_front(rid), 512 * 1024 * 4).ok()),
                    None => (String::new(), None),
                };
                tracing::info!("recognised on {}: {} – {}", self.id, m.artist, m.title);
                crate::recognize::record_past(&self.id, &m.title, &m.artist, &album, Some(&m.recording_id), art, started, ended);
                self.following = m.release.as_ref().and_then(|(rid, title, disc, number)| follow(rid, title, *disc, *number));
            }
            Ok(None) => {
                tracing::info!("nothing found on AcoustID for a {:.0} s track on {}", length_ms as f64 / 1000.0, self.id);
                self.following = None;
            }
            Err(e) => {
                tracing::warn!("AcoustID lookup for {} failed: {e:#}", self.id);
                self.following = None;
            }
        }
    }

    /// 30 s into an expected track: check it; a mismatch goes back to waiting for the end.
    fn check_expected(&mut self) {
        let Some((exp, false)) = self.expected.clone() else { return };
        if now_ms() - self.track_start_wall < verify_ms() {
            return;
        }
        let Some(key) = self.key() else { return };
        let length = exp.length_ms.unwrap_or(verify_ms());
        let prefer = crate::media::current(&self.id).and_then(|m| crate::media::format_hint(&m));
        let found = fingerprint(&self.pcm, self.rate, self.channels).and_then(|fp| lookup(&key, &fp, (length + 500) / 1000, prefer));
        match found {
            Ok(Some(m)) if confirms(&exp, &m) => {
                self.expected = Some((exp, true));
            }
            other => {
                if let Err(e) = &other {
                    tracing::warn!("AcoustID check for {} failed: {e:#}", self.id);
                }
                tracing::info!("{} isn't the expected “{}”: waiting for the end", self.id, exp.title);
                crate::recognize::discard(&self.id);
                self.expected = None;
                self.following = None;
                self.set_listening(true);
            }
        }
    }
}

fn caa_front(release_id: &str) -> String {
    let base = std::env::var("HEARTH_COVER_CAA").unwrap_or_else(|_| "https://coverartarchive.org".into());
    format!("{}/release/{}/front-250", base.trim_end_matches('/'), release_id)
}

/// The release's track list from MusicBrainz, positioned at the track just heard.
fn follow(release_id: &str, title: &str, disc: i64, number: i64) -> Option<Following> {
    let rel = crate::mbfill::release(release_id).map_err(|e| tracing::debug!("MusicBrainz release {release_id}: {e:#}")).ok()?;
    let tracks: Vec<ReleaseTrack> = rel.tracks.iter().map(|t| ReleaseTrack { disc: t.disc, number: t.number, title: t.title.clone(), artist: t.artist.clone(), length_ms: t.length_ms }).collect();
    let at = tracks.iter().position(|t| t.disc == disc && t.number == number)?;
    Some(Following { release_id: release_id.to_string(), album: if rel.title.is_empty() { title.to_string() } else { rel.title }, art_url: Some(caa_front(release_id)), tracks, at })
}

/// Watch the inputs: while one plays (and recognition is on, with a key and fpcalc), listen.
pub fn start(lib: Arc<Library>) {
    let _ = std::thread::Builder::new().name("acoustid".into()).spawn(move || {
        let mut running: HashMap<String, std::thread::JoinHandle<()>> = HashMap::new();
        loop {
            std::thread::sleep(Duration::from_millis(500));
            running.retain(|_, h| !h.is_finished());
            if key(&lib).is_none() || !fpcalc_available() {
                continue;
            }
            let st = settings(&lib);
            let todo: Vec<_> = crate::capture::list().into_iter().filter(|i| i.active && !running.contains_key(&i.id) && !st.off.contains(&i.id)).collect();
            for info in todo {
                let Some(src) = crate::capture::get(&info.id) else { continue };
                if src.tapped() {
                    continue;
                }
                let Some(rx) = src.tap() else { continue };
                let rec = Recognizer {
                    lib: lib.clone(),
                    id: info.id.clone(),
                    rate: info.rate,
                    channels: info.channels,
                    seg: Segmenter::new(st.silence_db, st.silence_ms, min_track_ms()),
                    pcm: Vec::new(),
                    t_ms: 0,
                    window: Vec::new(),
                    track_start_wall: now_ms(),
                    following: None,
                    expected: None,
                    listening: false,
                };
                let lib2 = lib.clone();
                let h = std::thread::Builder::new().name(format!("recognize-{}", info.id)).spawn(move || run(rec, rx, lib2));
                if let Ok(h) = h {
                    running.insert(info.id.clone(), h);
                }
            }
        }
    });
}

fn run(mut rec: Recognizer, rx: crossbeam_channel::Receiver<crate::capture::Captured>, lib: Arc<Library>) {
    tracing::info!("listening for tracks on {}", rec.id);
    loop {
        match rx.recv_timeout(Duration::from_secs(2)) {
            Ok(c) => rec.feed(&c.samples),
            Err(crossbeam_channel::RecvTimeoutError::Timeout) => {}
            Err(crossbeam_channel::RecvTimeoutError::Disconnected) => break,
        }
        if settings(&lib).off.contains(&rec.id) || key(&lib).is_none() {
            break;
        }
    }
    // the input stopped (or recognition was switched off): nothing is shown any more
    rec.set_listening(false);
    if rec.expected.is_some() {
        crate::recognize::set(&rec.id, hearth_core::proto::InputMeta::default());
    }
    tracing::info!("stopped listening for tracks on {}", rec.id);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run_seg(seg: &mut Segmenter, pattern: &[(f64, i64)]) -> Vec<Boundary> {
        let mut t = 0;
        let mut out = Vec::new();
        for &(db, ms) in pattern {
            for _ in 0..ms / WINDOW_MS {
                if let Some(b) = seg.feed(t, db) {
                    out.push(b);
                }
                t += WINDOW_MS;
            }
        }
        out
    }

    #[test]
    fn tracks_are_split_by_silence() {
        let mut s = Segmenter::new(-50.0, 1000, 5000);
        let b = run_seg(&mut s, &[(-20.0, 6000), (-70.0, 1500), (-18.0, 7000), (-90.0, 1200)]);
        assert_eq!(
            b,
            vec![
                Boundary::Start { at_ms: 0, gap_ms: None },
                Boundary::End { at_ms: 6000, length_ms: 6000 },
                Boundary::Start { at_ms: 7500, gap_ms: Some(1500) },
                Boundary::End { at_ms: 14500, length_ms: 7000 },
            ]
        );
    }

    #[test]
    fn short_dips_and_quiet_passages_dont_split() {
        let mut s = Segmenter::new(-50.0, 1000, 5000);
        // a 0.6 s dip and a quiet (−45 dBFS) passage stay one track
        let b = run_seg(&mut s, &[(-20.0, 3000), (-70.0, 600), (-45.0, 3000), (-20.0, 2000), (-70.0, 1000)]);
        assert_eq!(b, vec![Boundary::Start { at_ms: 0, gap_ms: None }, Boundary::End { at_ms: 8600, length_ms: 8600 }]);
    }

    #[test]
    fn a_click_is_not_a_track() {
        let mut s = Segmenter::new(-50.0, 1000, 5000);
        let b = run_seg(&mut s, &[(-70.0, 2000), (-10.0, 300), (-70.0, 2000)]);
        assert_eq!(b, vec![Boundary::Start { at_ms: 2000, gap_ms: None }], "a start, but no end for a 0.3 s noise");
    }

    #[test]
    fn a_turned_side_isnt_the_next_track() {
        let m = |id: &str| crate::media::Medium { id: id.into(), name: id.into(), icon: "album".into(), own: false };
        assert!(expect_next_after(Some(1500), Some(&m("vinyl"))), "a short pause between tracks of a side");
        assert!(!expect_next_after(Some(20_000), Some(&m("vinyl"))), "the record turned over");
        assert!(!expect_next_after(Some(9_000), Some(&m("cassette"))), "the tape flipped");
        assert!(expect_next_after(Some(20_000), Some(&m("cd"))), "a CD has no sides");
        assert!(expect_next_after(Some(20_000), None), "nothing known about the medium");
        let mut s = Segmenter::new(-50.0, 1000, 1000);
        let b = run_seg(&mut s, &[(-20.0, 3000), (-80.0, 12_000), (-20.0, 2000)]);
        assert!(matches!(b[2], Boundary::Start { gap_ms: Some(12_000), .. }), "{b:?}");
    }

    #[test]
    fn the_medium_s_format_is_preferred() {
        let v: Value = serde_json::from_str(
            r#"{"status":"ok","results":[{"score":0.9,"recordings":[{"id":"r","title":"T","artists":[{"name":"A"}],
            "releases":[{"id":"cd-rel","title":"LP (CD)","mediums":[{"format":"CD","position":1,"tracks":[{"position":3}]}]},
                        {"id":"vinyl-rel","title":"LP","mediums":[{"format":"12\" Vinyl","position":2,"tracks":[{"position":1}]}]}]}]}]}"#,
        )
        .unwrap();
        assert_eq!(best_match_for(&v, None).unwrap().unwrap().release.unwrap().0, "cd-rel");
        assert_eq!(best_match_for(&v, Some("vinyl")).unwrap().unwrap().release, Some(("vinyl-rel".into(), "LP".into(), 2, 1)));
    }

    #[test]
    fn levels() {
        assert!((level_db(&[0.5, -0.5, 0.5, -0.5]) - (-6.02)).abs() < 0.01);
        assert_eq!(level_db(&[0.0; 10]), -120.0);
    }

    fn track(n: i64, title: &str) -> ReleaseTrack {
        ReleaseTrack { disc: 1, number: n, title: title.into(), artist: "A".into(), length_ms: Some(200_000) }
    }

    #[test]
    fn following_expects_the_next_track_and_checks_it() {
        let f = Following { release_id: "r".into(), album: "LP".into(), art_url: None, tracks: vec![track(1, "One"), track(2, "Two"), track(3, "Three")], at: 0 };
        assert_eq!(f.next().map(|t| t.title.as_str()), Some("Two"));
        let found = |title: &str| Match { recording_id: "x".into(), title: title.into(), artist: "A".into(), score: 0.9, release: None };
        assert!(confirms(f.next().unwrap(), &found("two")), "case and punctuation don't matter");
        assert!(!confirms(f.next().unwrap(), &found("Something else")));
        let last = Following { at: 2, ..f };
        assert!(last.next().is_none(), "after the last track nothing is expected");
    }

    #[test]
    fn lookup_answers() {
        let v: Value = serde_json::from_str(
            r#"{"status":"ok","results":[
            {"score":0.3,"recordings":[{"id":"low","title":"Low"}]},
            {"score":0.93,"recordings":[{"id":"rec-1","title":"Song One","artists":[{"name":"Band","joinphrase":" feat. "},{"name":"Guest"}],
              "releases":[{"id":"rel-1","title":"The LP","mediums":[{"position":1,"track_count":3,"tracks":[{"position":2,"title":"Song One"}]}]}]}]}]}"#,
        )
        .unwrap();
        let m = best_match(&v).unwrap().unwrap();
        assert_eq!((m.recording_id.as_str(), m.title.as_str(), m.artist.as_str()), ("rec-1", "Song One", "Band feat. Guest"));
        assert_eq!(m.release, Some(("rel-1".into(), "The LP".into(), 1, 2)));
        assert!(best_match(&serde_json::json!({"status":"ok","results":[]})).unwrap().is_none());
        assert!(best_match(&serde_json::json!({"status":"error","error":{"message":"invalid API key"}})).is_err());
    }
}
