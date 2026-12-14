//! Recording live inputs (ripping and recording plan, phase 2).
//!
//! - **Start and stop** with the record button (`POST`/`DELETE /api/inputs/{id}/record`). A
//!   recording subscribes to the input like a zone does, so it keeps the input open even when no
//!   zone plays it. The audio goes into one FLAC file per recording (`session.flac`, the
//!   source's rate, 16 or 24 bit) in the draft's staging folder; the draft shows in Review as
//!   "recording" from the start.
//! - **While recording** the level is followed for silences (the AcoustID silence settings),
//!   and the source's own reports (a PC's player, a phone's media session) are noted with the
//!   sample where each track began (the report's position, lined up on the reference clock).
//! - **Safety stops:** silence for too long (default 10 minutes), the maximum length (default
//!   4 hours), low disk space, or the input going away. The draft says why it stopped.
//! - **Cutting**, when it stops: at the source's reported track changes (moved onto a silence
//!   within two seconds, where there is one), else at silences. Parts are named from the reports,
//!   else by AcoustID (when a key and fpcalc are there), else "Track N". Parts of one album make
//!   one draft; several albums make one draft each; nothing known makes one "Recording 26 Nov".
//!   A part cut off at the start or the end is marked incomplete and not kept by default. The
//!   session file stays with the draft (phase 3 re-cuts from it).

use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow, bail};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::acoustid::Boundary;
use crate::drafts;
use crate::events::{Event, EventTx};
use crate::library::Library;
use crate::library::drafts::{NewDraft, NewTrack};
use crate::settings::Settings;

const WINDOW_MS: i64 = 100;
/// A loud part shorter than this isn't a track (a click, a needle drop).
const MIN_TRACK_MS: i64 = 1500;
/// A reported track change is moved onto a silence this close.
const SNAP_MS: i64 = 2000;
/// Chunks buffered for the recorder (~10 s): a slow disk doesn't lose audio.
const BACKLOG: usize = 500;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RecSettings {
    /// Stop after this much silence (seconds).
    #[serde(default = "default_silence")]
    pub silence_stop_s: u64,
    /// Stop at this length (seconds).
    #[serde(default = "default_max")]
    pub max_s: u64,
}

fn default_silence() -> u64 {
    600
}
fn default_max() -> u64 {
    4 * 3600
}

impl Default for RecSettings {
    fn default() -> Self {
        Self { silence_stop_s: default_silence(), max_s: default_max() }
    }
}

pub fn settings(s: &Settings) -> RecSettings {
    s.kv("recording").and_then(|j| serde_json::from_str(&j).ok()).unwrap_or_default()
}

pub fn set_settings(s: &Settings, r: RecSettings) -> Result<RecSettings> {
    if r.silence_stop_s < 1 || r.silence_stop_s > 24 * 3600 || r.max_s < 1 || r.max_s > 24 * 3600 {
        bail!("times go from a second to 24 hours");
    }
    s.set_kv("recording", &serde_json::to_string(&r)?)?;
    Ok(r)
}

struct Ctx {
    lib: Arc<Library>,
    settings: Arc<Settings>,
    events: EventTx,
}

static CTX: OnceLock<Ctx> = OnceLock::new();

struct Rec {
    input_id: String,
    draft_id: i64,
    started_ms: i64,
    rate: u32,
    stop: AtomicBool,
    samples: AtomicU64,
    tracks: AtomicUsize,
    cutting: AtomicBool,
}

fn recs() -> &'static Mutex<HashMap<String, Arc<Rec>>> {
    static R: OnceLock<Mutex<HashMap<String, Arc<Rec>>>> = OnceLock::new();
    R.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Recordings left "recording" by a server that stopped can't be finished: say so.
pub fn init(lib: Arc<Library>, settings: Arc<Settings>, events: EventTx) {
    if let Ok(list) = lib.drafts() {
        for d in list.iter().filter(|d| d.state == "recording") {
            if d.tracks.is_empty() && !drafts::draft_dir(d.id).join("session.flac").exists() {
                // nothing in it: a draft made for another album by a cut that didn't finish
                let _ = drafts::discard(&lib, d.id);
                continue;
            }
            let _ = lib.set_draft_state(d.id, "problem", Some("Hearth stopped during this recording; its audio can't be used"));
        }
        for d in list.iter().filter(|d| d.state == "cutting") {
            let _ = lib.set_draft_state(d.id, "problem", Some("Hearth stopped while cutting this recording; cut it again"));
        }
    }
    // drafts cut before year and genre were looked up: fill them in the background
    let todo: Vec<i64> = lib
        .drafts()
        .unwrap_or_default()
        .into_iter()
        .filter(|d| {
            matches!(d.kind.as_str(), "recording" | "rip")
                && d.state == "ready"
                && (d.year.is_none() || d.genre.trim().is_empty())
                && !d.album.trim().is_empty()
                && !d.album.starts_with("Recording ")
                && !d.album.starts_with("Audio CD (")
        })
        .map(|d| d.id)
        .collect();
    if !todo.is_empty() {
        let (lib2, ev) = (lib.clone(), events.clone());
        let _ = std::thread::Builder::new().name("draft-facts".into()).spawn(move || {
            for id in todo {
                crate::genres::fill_draft(&lib2, id);
            }
            let _ = ev.send(Event::DraftsChanged { count: lib2.draft_count() });
        });
    }
    let _ = CTX.set(Ctx { lib, settings, events });
}

fn ctx() -> Result<&'static Ctx> {
    CTX.get().ok_or_else(|| anyhow!("recording isn't available"))
}

fn changed(c: &Ctx, inputs: bool) {
    let _ = c.events.send(Event::DraftsChanged { count: c.lib.draft_count() });
    if inputs {
        let _ = c.events.send(Event::InputsChanged);
    }
}

fn status_of(r: &Rec) -> Value {
    let samples = r.samples.load(Ordering::Relaxed);
    json!({
        "draft_id": r.draft_id,
        "started_ms": r.started_ms,
        "elapsed_ms": samples * 1000 / r.rate.max(1) as u64,
        "tracks": r.tracks.load(Ordering::Relaxed),
        "stopping": r.stop.load(Ordering::Relaxed),
        "cutting": r.cutting.load(Ordering::Relaxed),
    })
}

/// The recording of an input, if one runs.
pub fn status(input_id: &str) -> Option<Value> {
    recs().lock().get(input_id).map(|r| status_of(r))
}

/// The recording filling a draft, if one runs.
pub fn by_draft(draft_id: i64) -> Option<Value> {
    recs().lock().values().find(|r| r.draft_id == draft_id).map(|r| {
        let mut v = status_of(r);
        v["input_id"] = json!(r.input_id);
        v
    })
}

pub fn all() -> Vec<Value> {
    recs()
        .lock()
        .values()
        .map(|r| {
            let mut v = status_of(r);
            v["input_id"] = json!(r.input_id);
            v
        })
        .collect()
}

/// Start recording an input. Returns the draft it goes into.
pub fn start(input_id: &str, owner: Option<i64>) -> Result<i64> {
    let c = ctx()?;
    let src = crate::capture::get(input_id).ok_or_else(|| anyhow!("no such input"))?;
    if src.protected && !crate::spotify::playback::recording_allowed(&c.settings) {
        bail!("{} can't be recorded: its service doesn't allow recording (only listening)", src.name);
    }
    if recs().lock().contains_key(input_id) {
        bail!("{} is already being recorded", src.name);
    }
    drafts::check_space(&drafts::staging(), 512 << 20)?;
    let rate = src.format.rate;
    let channels = src.format.channels as usize;
    let bits = if src.bits == Some(16) { 16 } else { 24 };
    let now = chrono::Local::now();
    let draft = c.lib.create_draft(&NewDraft { kind: "recording".into(), source: format!("{}, {}", src.name, now.format("%-d %b %H:%M")), state: "recording".into(), owner, ..Default::default() })?;
    let dir = drafts::draft_dir(draft);
    let made = (|| -> Result<_> {
        std::fs::create_dir_all(&dir)?;
        let w = hearth_core::flacfile::Writer::create(&dir.join("session.flac"), rate, channels, bits, &Default::default(), None)?;
        let rx = src.subscribe_with(BACKLOG)?;
        Ok((w, rx))
    })();
    let (writer, rx) = match made {
        Ok(x) => x,
        Err(e) => {
            let _ = drafts::discard(&c.lib, draft);
            return Err(e);
        }
    };
    let rec = Arc::new(Rec {
        input_id: input_id.to_string(),
        draft_id: draft,
        started_ms: chrono::Utc::now().timestamp_millis(),
        rate,
        stop: AtomicBool::new(false),
        samples: AtomicU64::new(0),
        tracks: AtomicUsize::new(0),
        cutting: AtomicBool::new(false),
    });
    recs().lock().insert(input_id.to_string(), rec.clone());
    tracing::info!("recording {} into draft {draft}", src.name);
    let name = src.name.clone();
    let device = src.device.clone();
    let kind = match src.kind {
        crate::capture::SourceKind::System => "system",
        crate::capture::SourceKind::Input => "input",
        crate::capture::SourceKind::Browser => "browser",
    };
    std::thread::Builder::new().name(format!("record-{draft}")).spawn(move || {
        let reason = run(c, &rec, rx, writer, rate, channels, bits, &name, &device, kind);
        recs().lock().remove(&rec.input_id);
        changed(c, true);
        tracing::info!("recording of {name} ended ({})", reason.as_deref().unwrap_or("stopped"));
    })?;
    changed(c, true);
    Ok(draft)
}

/// Stop recording an input (it is cut and named in the background). Returns the draft.
pub fn stop(input_id: &str) -> Result<i64> {
    let r = recs().lock().get(input_id).cloned().ok_or_else(|| anyhow!("this input isn't being recorded"))?;
    r.stop.store(true, Ordering::SeqCst);
    Ok(r.draft_id)
}

/// A track the source reported, and where it began in the session.
#[derive(Debug, Clone)]
struct Mark {
    /// Sample (per channel) where the track began; negative: before the recording.
    start: i64,
    title: String,
    artist: String,
    album: String,
    duration_ms: Option<u64>,
    art: Option<(Vec<u8>, &'static str)>,
}

/// One part of the recording, before it becomes a track.
#[derive(Debug, Clone, Default)]
struct Part {
    s: u64,
    e: u64,
    title: String,
    artist: String,
    album: String,
    art: Option<(Vec<u8>, &'static str)>,
    mb_recording: Option<String>,
    release: Option<String>,
    incomplete: bool,
}

#[allow(clippy::too_many_arguments)]
fn run(
    c: &Ctx,
    rec: &Rec,
    rx: crossbeam_channel::Receiver<crate::capture::Captured>,
    mut writer: hearth_core::flacfile::Writer,
    rate: u32,
    channels: usize,
    bits: u32,
    name: &str,
    device: &str,
    kind: &str,
) -> Option<String> {
    let set = settings(&c.settings);
    let ac = crate::acoustid::settings(&c.lib);
    let mut seg = crate::acoustid::Segmenter::new(ac.silence_db, ac.silence_ms, MIN_TRACK_MS);
    let per_window = rate as usize * channels * WINDOW_MS as usize / 1000;
    let mut window: Vec<f32> = Vec::with_capacity(per_window);
    let mut t_ms: i64 = 0;
    let mut first_loud: Option<bool> = None;
    let mut last_loud_ms: i64 = 0;
    let mut loud_now = false;
    let mut boundaries: Vec<Boundary> = Vec::new();
    let mut marks: Vec<Mark> = Vec::new();
    // (samples per channel written, reference time the chunk arrived)
    let mut checkpoint: Option<(u64, i64)> = None;
    let mut total: u64 = 0;
    let full = (1i64 << (bits - 1)) as f32;
    let mut ints: Vec<i32> = Vec::new();
    let mut last_poll = Instant::now() - Duration::from_secs(1);
    let mut last_space = Instant::now();
    let reason: Option<String> = loop {
        match rx.recv_timeout(Duration::from_millis(200)) {
            Ok(chunk) => {
                ints.clear();
                ints.extend(chunk.samples.iter().map(|s| (s.clamp(-1.0, 1.0) * full).round().clamp(-full, full - 1.0) as i32));
                if let Err(e) = writer.push(&ints) {
                    break Some(format!("writing failed: {e:#}"));
                }
                total += (chunk.samples.len() / channels) as u64;
                checkpoint = Some((total, chunk.at));
                rec.samples.store(total, Ordering::Relaxed);
                for s in &chunk.samples {
                    window.push(*s);
                    if window.len() == per_window {
                        let db = crate::acoustid::level_db(&window);
                        window.clear();
                        loud_now = db >= ac.silence_db;
                        first_loud.get_or_insert(loud_now);
                        if loud_now {
                            last_loud_ms = t_ms + WINDOW_MS;
                        }
                        if let Some(b) = seg.feed(t_ms, db) {
                            if matches!(b, Boundary::Start { .. }) && marks.is_empty() {
                                rec.tracks.fetch_add(1, Ordering::Relaxed);
                                changed(c, false);
                            }
                            boundaries.push(b);
                        }
                        t_ms += WINDOW_MS;
                    }
                }
            }
            Err(crossbeam_channel::RecvTimeoutError::Timeout) => {}
            Err(crossbeam_channel::RecvTimeoutError::Disconnected) => break Some(format!("{name} went away")),
        }
        if rec.stop.load(Ordering::SeqCst) {
            break None;
        }
        // what the source says is playing
        if last_poll.elapsed() >= Duration::from_millis(250) {
            last_poll = Instant::now();
            if let (Some(sh), Some((cs, cat))) = (crate::recognize::get(&rec.input_id), checkpoint) {
                if sh.playing && !sh.listening && sh.source != "acoustid" && !sh.title.is_empty() {
                    let same = marks.last().is_some_and(|m| m.title == sh.title && m.artist == sh.artist && m.album == sh.album);
                    if !same {
                        let began = crate::clock::now_ns() - sh.position_ms.unwrap_or(0) as i64 * 1_000_000;
                        let start = cs as i64 + ((began - cat) as i128 * rate as i128 / 1_000_000_000) as i64;
                        tracing::debug!("recording {}: {:?} began at sample {start} (position {:?} ms, {} samples in)", rec.input_id, sh.title, sh.position_ms, cs);
                        marks.push(Mark { start, title: sh.title.clone(), artist: sh.artist.clone(), album: sh.album.clone(), duration_ms: sh.duration_ms, art: crate::recognize::art(&rec.input_id) });
                        rec.tracks.store(marks.len(), Ordering::Relaxed);
                        changed(c, false);
                    }
                }
            }
        }
        if total >= set.max_s * rate as u64 {
            break Some(format!("it reached the maximum length ({})", human(set.max_s)));
        }
        if t_ms - last_loud_ms >= set.silence_stop_s as i64 * 1000 && t_ms > 0 {
            break Some(format!("{} of silence", human(set.silence_stop_s)));
        }
        if last_space.elapsed() >= Duration::from_secs(5) {
            last_space = Instant::now();
            if drafts::check_space(&drafts::draft_dir(rec.draft_id), 64 << 20).is_err() {
                break Some("the disk is nearly full".into());
            }
        }
    };
    drop(rx);
    rec.cutting.store(true, Ordering::SeqCst);
    changed(c, false);
    let session = drafts::draft_dir(rec.draft_id).join("session.flac");
    let result = writer.finish().map_err(anyhow::Error::from).and_then(|info| {
        // the silence that stopped it isn't part of the recording's last track
        let plan = SavedPlan {
            boundaries: boundaries.iter().map(SavedBoundary::from).collect(),
            marks: marks.iter().map(SavedMark::from).collect(),
            first_loud: first_loud.unwrap_or(false),
            ended_loud: loud_now,
            reason: reason.clone(),
            from: json!({ "input": rec.input_id, "input_name": name, "device": device, "input_kind": kind }),
        };
        // kept next to the session, so a cut that fails can be done again (Cut again in Review)
        if let Err(e) = std::fs::write(drafts::draft_dir(rec.draft_id).join(PLAN_FILE), serde_json::to_vec(&plan).unwrap_or_default()) {
            tracing::warn!("recording into draft {}: couldn't keep its cut plan: {e}", rec.draft_id);
        }
        let parts = plan_parts(info.samples, rate, &boundaries, &marks, plan.first_loud, plan.ended_loud);
        finish(c, rec.draft_id, &session, parts, rate, channels, reason.as_deref(), &plan.from)
    });
    if let Err(e) = result {
        cut_failed(c, rec.draft_id, &e);
    }
    reason
}

/// The cut failed: the draft keeps its session and says why (Cut again in Review).
fn cut_failed(c: &Ctx, draft: i64, e: &anyhow::Error) {
    tracing::warn!("recording into draft {draft} couldn't be cut: {e:#}");
    // the session is there to edit or cut again
    if let Ok(Some(d)) = c.lib.draft(draft) {
        if d.extra.get("session").is_none() {
            let mut extra = if d.extra.is_object() { d.extra.clone() } else { json!({}) };
            extra["session"] = json!("session.flac");
            let _ = c.lib.set_draft_extra(draft, &extra);
        }
    }
    let _ = c.lib.set_draft_state(draft, "problem", Some(&format!("couldn't be cut into tracks: {e:#}")));
    changed(c, false);
}

/// What the cut is made from, kept as `plan.json` next to the session.
const PLAN_FILE: &str = "plan.json";

#[derive(Debug, Serialize, Deserialize)]
struct SavedPlan {
    boundaries: Vec<SavedBoundary>,
    marks: Vec<SavedMark>,
    first_loud: bool,
    ended_loud: bool,
    reason: Option<String>,
    from: Value,
}

/// A [`Boundary`]: `start` with the silence before it, or an end with the loud part's length.
#[derive(Debug, Serialize, Deserialize)]
struct SavedBoundary {
    start: bool,
    at_ms: i64,
    #[serde(default)]
    gap_ms: Option<i64>,
    #[serde(default)]
    length_ms: i64,
}

impl From<&Boundary> for SavedBoundary {
    fn from(b: &Boundary) -> Self {
        match *b {
            Boundary::Start { at_ms, gap_ms } => Self { start: true, at_ms, gap_ms, length_ms: 0 },
            Boundary::End { at_ms, length_ms } => Self { start: false, at_ms, gap_ms: None, length_ms },
        }
    }
}

impl SavedBoundary {
    fn boundary(&self) -> Boundary {
        if self.start { Boundary::Start { at_ms: self.at_ms, gap_ms: self.gap_ms } } else { Boundary::End { at_ms: self.at_ms, length_ms: self.length_ms } }
    }
}

/// A [`Mark`] without its cover.
#[derive(Debug, Serialize, Deserialize)]
struct SavedMark {
    start: i64,
    title: String,
    artist: String,
    album: String,
    #[serde(default)]
    duration_ms: Option<u64>,
}

impl From<&Mark> for SavedMark {
    fn from(m: &Mark) -> Self {
        Self { start: m.start, title: m.title.clone(), artist: m.artist.clone(), album: m.album.clone(), duration_ms: m.duration_ms }
    }
}

/// The silences of a session, worked out from the file (a recording without a kept plan).
fn scan_session(lib: &Library, session: &Path) -> Result<(Vec<Boundary>, bool, bool)> {
    let ac = crate::acoustid::settings(lib);
    let (rate, channels, bits, _, _) = hearth_core::flacfile::read_streaminfo(session)?;
    let full = (1i64 << (bits - 1)) as f32;
    let mut seg = crate::acoustid::Segmenter::new(ac.silence_db, ac.silence_ms, MIN_TRACK_MS);
    let per_window = rate as usize * channels * WINDOW_MS as usize / 1000;
    let mut window: Vec<f32> = Vec::with_capacity(per_window);
    let (mut t_ms, mut first, mut loud) = (0i64, None, false);
    let mut out = Vec::new();
    drafts::decode_each(session, |buf| {
        for x in buf {
            window.push(*x as f32 / full);
            if window.len() == per_window {
                let db = crate::acoustid::level_db(&window);
                window.clear();
                loud = db >= ac.silence_db;
                first.get_or_insert(loud);
                if let Some(b) = seg.feed(t_ms, db) {
                    out.push(b);
                }
                t_ms += WINDOW_MS;
            }
        }
        Ok(())
    })?;
    Ok((out, first.unwrap_or(false), loud))
}

/// Cut a recording again whose cut failed (state "problem", the session still there): from its
/// kept plan (the source's reports and the silences), else from the session's silences. Runs in
/// the background; the draft shows "Cutting…" meanwhile.
pub fn recut(draft: i64) -> Result<()> {
    let c = ctx()?;
    let d = c.lib.draft(draft)?.ok_or_else(|| anyhow!("no such draft"))?;
    if d.kind != "recording" || d.state != "problem" {
        bail!("only a recording whose cut failed can be cut again");
    }
    if !d.tracks.is_empty() {
        bail!("this recording has tracks: change them in the editor");
    }
    let dir = drafts::draft_dir(draft);
    let session = dir.join("session.flac");
    if !session.exists() {
        bail!("this draft has no recording to cut");
    }
    c.lib.set_draft_state(draft, "cutting", None)?;
    changed(c, false);
    std::thread::Builder::new().name(format!("recut-{draft}")).spawn(move || {
        let r = (|| -> Result<()> {
            let (rate, channels, _, total, _) = hearth_core::flacfile::read_streaminfo(&session)?;
            let saved: Option<SavedPlan> = std::fs::read(dir.join(PLAN_FILE)).ok().and_then(|b| serde_json::from_slice(&b).ok());
            let (boundaries, marks, first_loud, ended_loud, reason, from) = match saved {
                Some(p) => (
                    p.boundaries.iter().map(SavedBoundary::boundary).collect(),
                    p.marks.into_iter().map(|m| Mark { start: m.start, title: m.title, artist: m.artist, album: m.album, duration_ms: m.duration_ms, art: None }).collect(),
                    p.first_loud,
                    p.ended_loud,
                    p.reason,
                    p.from,
                ),
                None => {
                    let (b, first, loud) = scan_session(&c.lib, &session)?;
                    (b, Vec::new(), first, loud, None, d.extra.clone())
                }
            };
            let parts = plan_parts(total, rate, &boundaries, &marks, first_loud, ended_loud);
            finish(c, draft, &session, parts, rate, channels, reason.as_deref(), &from)
        })();
        if let Err(e) = r {
            cut_failed(c, draft, &e);
        }
    })?;
    Ok(())
}

fn human(secs: u64) -> String {
    match secs {
        s if s % 3600 == 0 => format!("{} h", s / 3600),
        s if s % 60 == 0 => format!("{} min", s / 60),
        s => format!("{s} s"),
    }
}

/// Where the tracks are: by the source's reports when there are any, else by silences.
fn plan_parts(total: u64, rate: u32, boundaries: &[Boundary], marks: &[Mark], first_loud: bool, ended_loud: bool) -> Vec<Part> {
    let ms = |m: i64| (m.max(0) as u64 * rate as u64 / 1000).min(total);
    let starts: Vec<u64> = boundaries.iter().filter_map(|b| if let Boundary::Start { at_ms, .. } = b { Some(ms(*at_ms)) } else { None }).collect();
    let last_end: Option<u64> = boundaries.iter().rev().find_map(|b| if let Boundary::End { at_ms, .. } = b { Some(ms(*at_ms)) } else { None });
    let last_start = starts.last().copied();
    // the end of the music: the last end after the last start, unless still loud at the stop
    let music_end = match (last_end, last_start) {
        (Some(e), Some(s)) if e > s && !ended_loud => e,
        _ => total,
    };
    let snap = rate as i64 * SNAP_MS / 1000;
    let mut parts: Vec<Part> = Vec::new();
    if !marks.is_empty() {
        let mut ms_sorted: Vec<&Mark> = marks.iter().collect();
        ms_sorted.sort_by_key(|m| m.start);
        // reports less than a second apart: the later one counts
        let mut kept: Vec<&Mark> = Vec::new();
        for m in ms_sorted {
            if kept.last().is_some_and(|k| m.start - k.start < rate as i64) {
                kept.pop();
            }
            kept.push(m);
        }
        let cut_at = |m: &Mark| -> u64 {
            let near = starts.iter().map(|s| *s as i64).filter(|s| (s - m.start).abs() <= snap).min_by_key(|s| (s - m.start).abs());
            near.unwrap_or(m.start).clamp(0, total as i64) as u64
        };
        let cuts: Vec<u64> = kept.iter().map(|m| cut_at(m)).collect();
        // music before the first reported track (it began before the report did)
        if let Some(first) = starts.first() {
            if cuts[0] > *first + rate as u64 {
                parts.push(Part { s: *first, e: cuts[0], incomplete: first_loud && *first == 0, ..Default::default() });
            }
        }
        for (i, m) in kept.iter().enumerate() {
            let s = cuts[i];
            let e = if i + 1 < cuts.len() { cuts[i + 1] } else { music_end.max(s) };
            let short = m.duration_ms.is_some_and(|d| ((e - s) * 1000 / rate as u64) + 2000 < d);
            let incomplete = (i == 0 && m.start < -(rate as i64)) || (i + 1 == kept.len() && (short || (m.duration_ms.is_none() && ended_loud)));
            parts.push(Part { s, e, title: m.title.clone(), artist: m.artist.clone(), album: m.album.clone(), art: m.art.clone(), incomplete, ..Default::default() });
        }
    } else {
        for (i, s) in starts.iter().enumerate() {
            let e = starts.get(i + 1).copied().unwrap_or(music_end);
            let incomplete = (i == 0 && first_loud && *s == 0) || (i + 1 == starts.len() && ended_loud);
            parts.push(Part { s: *s, e, incomplete, ..Default::default() });
        }
    }
    parts.retain(|p| p.e > p.s && p.e - p.s >= rate as u64);
    parts
}

fn norm(s: &str) -> String {
    crate::metadata::norm(s)
}

/// Name the parts nobody reported (AcoustID), group them by album, write the tracks and drafts.
#[allow(clippy::too_many_arguments)]
fn finish(c: &Ctx, draft: i64, session: &Path, mut parts: Vec<Part>, rate: u32, channels: usize, reason: Option<&str>, from: &Value) -> Result<()> {
    let lib = &c.lib;
    if parts.is_empty() {
        lib.set_draft_state(
            draft,
            "problem",
            Some(&match reason {
                Some(r) => format!("stopped because of {r}; only silence was recorded"),
                None => "only silence was recorded".into(),
            }),
        )?;
        return Ok(());
    }
    // AcoustID for parts without a name: the first two minutes of each, as s16
    let unnamed: Vec<usize> = (0..parts.len()).filter(|i| parts[*i].title.is_empty()).collect();
    if !unnamed.is_empty() && crate::acoustid::key(lib).is_some() && crate::acoustid::fpcalc_available() {
        let limit = 120 * rate as u64;
        let mut pcm: Vec<Vec<i16>> = vec![Vec::new(); unnamed.len()];
        let mut at = 0u64;
        let (_, _, bits, _, _) = hearth_core::flacfile::read_streaminfo(session)?;
        drafts::decode_each(session, |buf| {
            let frames = (buf.len() / channels) as u64;
            for (k, i) in unnamed.iter().enumerate() {
                let p = &parts[*i];
                let (s, e) = (p.s, p.e.min(p.s + limit));
                let a = s.max(at);
                let b = e.min(at + frames);
                if a < b {
                    for x in &buf[((a - at) as usize * channels)..((b - at) as usize * channels)] {
                        pcm[k].push((*x >> (bits - 16).min(31)) as i16);
                    }
                }
            }
            at += frames;
            Ok(())
        })?;
        for (k, i) in unnamed.iter().enumerate() {
            let p = &mut parts[*i];
            let len_ms = ((p.e - p.s) * 1000 / rate as u64) as i64;
            match crate::acoustid::identify(lib, &pcm[k], rate, channels as u16, len_ms) {
                Ok(Some(m)) => {
                    p.title = m.title;
                    p.artist = m.artist;
                    p.mb_recording = Some(m.recording_id).filter(|r| !r.is_empty());
                    if let Some((id, title, _, _)) = m.release {
                        p.album = title;
                        p.release = Some(id);
                    }
                }
                Ok(None) => {}
                Err(e) => tracing::warn!("AcoustID for a recorded part: {e:#}"),
            }
        }
    }
    // group by album, in order; parts with no album join their neighbour
    let mut groups: Vec<(String, Vec<Part>)> = Vec::new();
    for p in parts {
        let key = norm(&p.album);
        match groups.last_mut() {
            Some((k, g)) if *k == key || key.is_empty() => g.push(p),
            Some((k, g)) if k.is_empty() => {
                *k = key;
                g.push(p);
            }
            _ => groups.push((key, vec![p])),
        }
    }
    let draft0 = lib.draft(draft)?.ok_or_else(|| anyhow!("the draft is gone"))?;
    let today = chrono::Local::now().format("%-d %b").to_string();
    // the other albums first (they read the session), the first album last
    let n = groups.len();
    // drafts made for the other albums: gone again if the cut fails (the session stays whole
    // in the first draft, to be cut again)
    let mut made: Vec<i64> = Vec::new();
    let r = (|| -> Result<()> {
        for (gi, (_, g)) in groups.iter().enumerate().rev() {
            let id = if gi == 0 {
                draft
            } else {
                let id = lib.create_draft(&NewDraft { kind: "recording".into(), source: draft0.source.clone(), state: "recording".into(), owner: draft0.owner, ..Default::default() })?;
                made.push(id);
                id
            };
            let dir = drafts::draft_dir(id);
            std::fs::create_dir_all(&dir)?;
            // this album's own session: the span of its parts (the whole recording for one album)
            let (base, own) = if n == 1 {
                (0, session.to_path_buf())
            } else {
                let (s, e) = (g.first().unwrap().s, g.last().unwrap().e);
                let tmp = if gi == 0 { "session-album.flac" } else { "session.flac" };
                drafts::cut(session, &[(s, e)], &dir, &[tmp.to_string()])?;
                if gi == 0 {
                    std::fs::rename(dir.join(tmp), dir.join("session.flac"))?;
                }
                (s, dir.join("session.flac"))
            };
            let ranges: Vec<(u64, u64)> = g.iter().map(|p| (p.s - base, p.e - base)).collect();
            let names: Vec<String> = (1..=g.len()).map(|i| format!("{i:03}.flac")).collect();
            let samples = drafts::cut(&own, &ranges, &dir, &names)?;
            let (_, ch, bits, _, _) = hearth_core::flacfile::read_streaminfo(&own)?;
            for (i, p) in g.iter().enumerate() {
                lib.add_draft_track(
                    id,
                    &NewTrack {
                        start_sample: Some(ranges[i].0 as i64),
                        end_sample: Some(ranges[i].1 as i64),
                        keep: Some(!p.incomplete),
                        number: Some(i as i64 + 1),
                        title: p.title.clone(),
                        artist: p.artist.clone(),
                        file: names[i].clone(),
                        rate: rate as i64,
                        channels: ch as i64,
                        bits: bits as i64,
                        samples: samples[i] as i64,
                        incomplete: p.incomplete,
                        mb_recording: p.mb_recording.clone(),
                        ..Default::default()
                    },
                )?;
            }
            // album, artist, cover
            let album = g.iter().map(|p| p.album.trim()).find(|a| !a.is_empty()).map(str::to_string).unwrap_or_else(|| format!("Recording {today}"));
            let artists: Vec<&str> = g.iter().map(|p| p.artist.trim()).filter(|a| !a.is_empty()).collect();
            let album_artist = match artists.first() {
                Some(a) if artists.iter().all(|x| x == a) => a.to_string(),
                _ => String::new(),
            };
            let release = g.iter().find_map(|p| p.release.clone());
            lib.set_draft_album(id, &album, &album_artist, release.as_deref())?;
            if let Some((data, _)) = g.iter().find_map(|p| p.art.clone()) {
                let _ = drafts::set_cover(lib, id, &data);
            } else if let Some(rel) = &release {
                let caa = std::env::var("HEARTH_COVER_CAA").ok().filter(|v| !v.is_empty()).unwrap_or_else(|| "https://coverartarchive.org".into());
                if let Ok((data, _)) = crate::covers::fetch_image(&format!("{}/release/{rel}/front-500", caa.trim_end_matches('/')), crate::library::covers::MAX_COVER) {
                    let _ = drafts::set_cover(lib, id, &data);
                }
            }
            // year and genre from MusicBrainz (the release AcoustID found, else artist and album)
            if !album.starts_with("Recording ") {
                crate::genres::fill_draft(lib, id);
            }
            let mut extra = json!({ "session": "session.flac", "stopped": reason, "cut_by": if g.iter().any(|p| !p.title.is_empty()) { "names" } else { "silence" } });
            for (k, v) in from.as_object().into_iter().flatten() {
                extra[k] = v.clone();
            }
            lib.set_draft_extra(id, &extra)?;
            lib.set_draft_state(id, "ready", None)?;
        }
        Ok(())
    })();
    if let Err(e) = r {
        for id in made {
            let _ = drafts::discard(lib, id);
        }
        // the first draft's own track files (the session stays)
        if let Ok(Some(d)) = lib.draft(draft) {
            if !d.tracks.is_empty() {
                let dir = drafts::draft_dir(draft);
                for t in &d.tracks {
                    let _ = std::fs::remove_file(dir.join(&t.file));
                }
                let _ = lib.set_draft_parts(draft, &[]);
            }
        }
        return Err(e);
    }
    let _ = std::fs::remove_file(drafts::draft_dir(draft).join(PLAN_FILE));
    changed(c, false);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const R: u32 = 1000; // one sample per ms keeps the numbers readable

    fn mark(start: i64, title: &str, dur: Option<u64>) -> Mark {
        Mark { start, title: title.into(), artist: "A".into(), album: "Al".into(), duration_ms: dur, art: None }
    }

    #[test]
    fn silences_cut_and_edges() {
        // loud from the start, a gap, a second track still playing at the stop
        let b = [Boundary::Start { at_ms: 0, gap_ms: None }, Boundary::End { at_ms: 3000, length_ms: 3000 }, Boundary::Start { at_ms: 4500, gap_ms: Some(1500) }];
        let p = plan_parts(9000, R, &b, &[], true, true);
        assert_eq!(p.iter().map(|p| (p.s, p.e, p.incomplete)).collect::<Vec<_>>(), vec![(0, 4500, true), (4500, 9000, true)]);
        // silence first, two whole tracks, silence at the end: trimmed, complete
        let b = [
            Boundary::Start { at_ms: 1000, gap_ms: None },
            Boundary::End { at_ms: 4000, length_ms: 3000 },
            Boundary::Start { at_ms: 5000, gap_ms: Some(1000) },
            Boundary::End { at_ms: 8000, length_ms: 3000 },
        ];
        let p = plan_parts(12000, R, &b, &[], false, false);
        assert_eq!(p.iter().map(|p| (p.s, p.e, p.incomplete)).collect::<Vec<_>>(), vec![(1000, 5000, false), (5000, 8000, false)]);
    }

    #[test]
    fn reports_cut_and_snap_to_silence() {
        let b = [Boundary::Start { at_ms: 0, gap_ms: None }, Boundary::End { at_ms: 2900, length_ms: 2900 }, Boundary::Start { at_ms: 3400, gap_ms: Some(500) }];
        // the second report is 300 ms late: snapped to the silence's end at 3400
        let p = plan_parts(8000, R, &b, &[mark(-5000, "One", Some(8000)), mark(3700, "Two", Some(10_000))], true, true);
        assert_eq!(p.iter().map(|p| (p.s, p.e, p.title.as_str(), p.incomplete)).collect::<Vec<_>>(), vec![(0, 3400, "One", true), (3400, 8000, "Two", true)]);
        // gapless: the report's own sample
        let p = plan_parts(8000, R, &[Boundary::Start { at_ms: 0, gap_ms: None }], &[mark(0, "One", Some(4000)), mark(4000, "Two", Some(4000))], true, false);
        assert_eq!(p.iter().map(|p| (p.s, p.e, p.incomplete)).collect::<Vec<_>>(), vec![(0, 4000, false), (4000, 8000, false)]);
    }
}
