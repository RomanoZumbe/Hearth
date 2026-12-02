//! Ripping audio CDs on the server (ripping plan, phase 4).
//!
//! - **Drives:** `/dev/sr*` (or `HEARTH_CD_DEVICES`), watched every two seconds for a disc
//!   (the CD-ROM drive status ioctl). A disc put in a drive that has ripping on starts a rip; a
//!   disc that was already there when Hearth started waits for the Rip button.
//! - **Reading:** `cd-info` (libcdio) for the table of contents and CD-Text, `cd-paranoia` for
//!   each audio track (secure mode, or fast; the drive's read offset when set). Both are
//!   separate programs (`HEARTH_CDINFO`, `HEARTH_CDPARANOIA`); a data track is left out.
//! - **Names:** the MusicBrainz disc ID: one release names everything (and brings its cover);
//!   several are offered in Review; none: CD-Text, else "Unknown artist / Audio CD (date)".
//! - **Checking:** each track's AccurateRip CRCs (v1, v2) against the database's pressings.
//! - **Afterwards:** straight into the library when one release named it and every track was
//!   verified (or AccurateRip doesn't know the disc and it read without errors), and "review
//!   rips" is *when unsure*; with *never* always; with *always* never. Otherwise the draft
//!   waits in Review. The disc is ejected when done (a setting).

use std::collections::HashMap;
use std::io::Read;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow, bail, ensure};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::cdtoc::{self, Toc};
use crate::drafts;
use crate::events::{Event, EventTx};
use crate::library::Library;
use crate::library::drafts::{NewDraft, NewTrack};
use crate::settings::Settings;

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Review {
    Always,
    #[default]
    Unsure,
    Never,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct RipSettings {
    /// Drives with ripping switched off (by id, e.g. "sr0"); every drive rips by default.
    #[serde(default)]
    pub off: Vec<String>,
    #[serde(default)]
    pub review: Review,
    #[serde(default = "yes")]
    pub eject: bool,
    /// Secure reading (cd-paranoia's checks) or fast.
    #[serde(default = "yes")]
    pub secure: bool,
    /// The drive's read offset in samples (AccurateRip's list); `None`: 0.
    #[serde(default)]
    pub offset: Option<i32>,
}

fn yes() -> bool {
    true
}

impl Default for RipSettings {
    fn default() -> Self {
        Self { off: Vec::new(), review: Review::Unsure, eject: true, secure: true, offset: None }
    }
}

pub fn settings(s: &Settings) -> RipSettings {
    s.kv("ripping").and_then(|j| serde_json::from_str(&j).ok()).unwrap_or_default()
}

pub fn set_settings(s: &Settings, r: RipSettings) -> Result<RipSettings> {
    if let Some(o) = r.offset {
        ensure!((-3000..=3000).contains(&o), "a read offset is between −3000 and 3000 samples");
    }
    s.set_kv("ripping", &serde_json::to_string(&r)?)?;
    Ok(r)
}

// ---------- drives ----------

use hearth_core::platform::{self, CdDrive};

/// libcdio's programs are there. Missing ones are looked for again every 30 s, so installing
/// them needs no restart (like on a bridge).
pub fn tools_available() -> bool {
    static LAST: Mutex<Option<(bool, Instant)>> = Mutex::new(None);
    let mut last = LAST.lock();
    match *last {
        Some((true, _)) => true,
        Some((false, at)) if at.elapsed() < Duration::from_secs(30) => false,
        _ => {
            let cd = &platform::current().cd;
            let ok = if last.is_none() { cd.available() } else { cd.recheck() };
            *last = Some((ok, Instant::now()));
            ok
        }
    }
}

/// A URL from the environment (tests point lookups at fakes), else the default.
fn service_url(var: &str, default: &str) -> String {
    std::env::var(var).ok().filter(|v| !v.is_empty()).unwrap_or_else(|| default.to_string())
}

/// Where a drive is: on this server, or on a bridge (its key and the drive's id there).
#[derive(Debug, Clone)]
enum Io {
    Local(CdDrive),
    Bridge { key: String, dev: String },
}

/// How long a rip waits for a bridge that went away to come back (then the track is read again).
fn bridge_wait() -> Duration {
    Duration::from_secs(std::env::var("HEARTH_BRIDGE_CD_WAIT_S").ok().and_then(|v| v.parse().ok()).unwrap_or(60))
}

// ---------- state ----------

#[derive(Debug, Clone, Serialize, Default)]
pub struct Job {
    pub draft_id: i64,
    pub album: String,
    pub track: usize,
    pub tracks: usize,
    /// Of the current track, 0..1.
    pub fraction: f64,
    /// × real time.
    pub speed: f64,
    pub errors: u32,
}

#[derive(Debug, Clone, Serialize)]
pub struct DriveState {
    pub id: String,
    pub device: String,
    pub name: String,
    pub enabled: bool,
    pub disc: bool,
    /// idle, reading, ripping, done, error, cancelled
    pub state: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub job: Option<Job>,
    /// On a bridge without libcdio's programs: shown, but it can't rip.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub tools_missing: bool,
}

struct Drive {
    io: Io,
    name: String,
    disc: bool,
    state: String,
    message: Option<String>,
    job: Option<Job>,
    cancel: Arc<AtomicBool>,
    /// A disc that was there at startup or was ripped: not ripped (again) by itself.
    seen: bool,
    /// On a bridge without libcdio's programs (it can't rip until they're installed).
    tools_missing: bool,
}

struct Ctx {
    lib: Arc<Library>,
    settings: Arc<Settings>,
    events: EventTx,
    imported: Box<dyn Fn() + Send + Sync>,
}

static CTX: OnceLock<Ctx> = OnceLock::new();

fn drives() -> &'static Mutex<HashMap<String, Drive>> {
    static D: OnceLock<Mutex<HashMap<String, Drive>>> = OnceLock::new();
    D.get_or_init(|| Mutex::new(HashMap::new()))
}

fn notify() {
    if let Some(c) = CTX.get() {
        let _ = c.events.send(Event::RipsChanged);
    }
}

pub fn list() -> Vec<DriveState> {
    let off = CTX.get().map(|c| settings(&c.settings).off).unwrap_or_default();
    let mut v: Vec<DriveState> = drives()
        .lock()
        .iter()
        .map(|(id, d)| DriveState {
            id: id.clone(),
            device: match &d.io {
                Io::Local(p) => p.path.to_string_lossy().to_string(),
                Io::Bridge { key, dev } => format!("{key}:{dev}"),
            },
            name: d.name.clone(),
            enabled: !off.contains(id),
            disc: d.disc,
            state: d.state.clone(),
            message: d.message.clone(),
            job: d.job.clone(),
            tools_missing: d.tools_missing,
        })
        .collect();
    v.sort_by(|a, b| a.id.cmp(&b.id));
    v
}

/// Watch the drives. `imported`: a rip went straight into the music folder (start a scan).
pub fn start(lib: Arc<Library>, settings: Arc<Settings>, events: EventTx, imported: Box<dyn Fn() + Send + Sync>) {
    if let Ok(list) = lib.drafts() {
        for d in list.iter().filter(|d| d.state == "ripping") {
            let _ = lib.set_draft_state(d.id, "problem", Some("Hearth stopped during this rip; rip the disc again"));
        }
    }
    let _ = CTX.set(Ctx { lib, settings, events, imported });
    let _ = std::thread::Builder::new().name("cd-watch".into()).spawn(|| {
        let mut first = true;
        loop {
            poll(first);
            first = false;
            std::thread::sleep(Duration::from_secs(2));
        }
    });
}

fn poll(first: bool) {
    let mut changed = false;
    let mut start: Vec<String> = Vec::new();
    let off = CTX.get().map(|c| settings(&c.settings).off).unwrap_or_default();
    {
        let mut ds = drives().lock();
        let cd = &platform::current().cd;
        let now: Vec<CdDrive> = cd.drives();
        ds.retain(|id, d| {
            let Io::Local(dev) = &d.io else { return true };
            let keep = now.contains(dev);
            if !keep {
                d.cancel.store(true, Ordering::SeqCst);
                changed = true;
                tracing::info!("CD drive {id} is gone");
            }
            keep
        });
        for dev in now {
            let id = dev.id.clone();
            let present = cd.disc_present(&dev);
            let d = ds.entry(id.clone()).or_insert_with(|| {
                changed = true;
                Drive {
                    name: cd.name(&dev),
                    io: Io::Local(dev.clone()),
                    disc: false,
                    state: "idle".into(),
                    message: None,
                    job: None,
                    cancel: Arc::new(AtomicBool::new(false)),
                    seen: false,
                    tools_missing: false,
                }
            });
            if disc_changed(d, present, first) {
                changed = true;
            }
            if present && !d.seen && d.state == "idle" && !off.contains(&id) {
                d.seen = true;
                start.push(id);
            }
        }
    }
    for id in start {
        let _ = rip(&id);
    }
    if changed {
        notify();
    }
}

/// A disc went in or out: the drive's state follows. Returns whether anything changed.
fn disc_changed(d: &mut Drive, present: bool, first: bool) -> bool {
    if present == d.disc {
        return false;
    }
    d.disc = present;
    if !present {
        d.seen = false;
        if !matches!(d.state.as_str(), "reading" | "ripping") {
            d.state = "idle".into();
            d.message = None;
            d.job = None;
        }
    } else if first {
        d.seen = true;
    }
    true
}

// ---------- drives on bridges ----------

enum Remote {
    Event(hearth_core::proto::CdEvent),
    Audio { track: u8, offset: u64, crc: u32, data: Vec<u8> },
    Gone,
    Back,
}

/// Each bridge's drives in the order of its last list (CD audio names them by position).
fn bridge_order() -> &'static Mutex<HashMap<String, Vec<String>>> {
    static B: OnceLock<Mutex<HashMap<String, Vec<String>>>> = OnceLock::new();
    B.get_or_init(|| Mutex::new(HashMap::new()))
}

/// The rips waiting for a bridge's answers, by drive id.
fn channels() -> &'static Mutex<HashMap<String, crossbeam_channel::Sender<Remote>>> {
    static C: OnceLock<Mutex<HashMap<String, crossbeam_channel::Sender<Remote>>>> = OnceLock::new();
    C.get_or_init(|| Mutex::new(HashMap::new()))
}

fn remote_id(key: &str, dev: &str) -> String {
    format!("{key}-{dev}")
}

/// A bridge's drives (on connecting and on every change).
pub fn bridge_drives(key: &str, bridge_name: &str, list: Vec<hearth_core::proto::CdDrive>, tools_missing: bool) {
    let off = CTX.get().map(|c| settings(&c.settings).off).unwrap_or_default();
    let mut start = Vec::new();
    {
        let mut ds = drives().lock();
        let ids: Vec<String> = list.iter().map(|d| remote_id(key, &d.id)).collect();
        ds.retain(|id, d| !matches!(&d.io, Io::Bridge { key: k, .. } if k == key) || ids.contains(id) || matches!(d.state.as_str(), "reading" | "ripping"));
        for cd in list.iter().take(8) {
            let id = remote_id(key, &cd.id);
            let new = !ds.contains_key(&id);
            let d = ds.entry(id.clone()).or_insert_with(|| Drive {
                io: Io::Bridge { key: key.to_string(), dev: cd.id.clone() },
                name: format!("{} on {bridge_name}", cd.name.chars().take(80).collect::<String>()),
                disc: false,
                state: "idle".into(),
                message: None,
                job: None,
                cancel: Arc::new(AtomicBool::new(false)),
                // a disc already in when the bridge connects waits for Rip (unless a rip waits for it)
                seen: cd.disc,
                tools_missing,
            });
            // the programs got installed: a disc that's in now waits for Rip, like one at startup
            if d.tools_missing && !tools_missing {
                d.seen = true;
            }
            d.tools_missing = tools_missing;
            if !new {
                disc_changed(d, cd.disc, false);
            } else {
                d.disc = cd.disc;
            }
            if cd.disc && !d.seen && d.state == "idle" && !off.contains(&id) && !tools_missing {
                d.seen = true;
                start.push(id.clone());
            }
            if let Some(tx) = channels().lock().get(&id) {
                let _ = tx.send(Remote::Back);
            }
        }
        bridge_order().lock().insert(key.to_string(), list.iter().map(|d| d.id.clone()).collect());
    }
    for id in start {
        let _ = rip(&id);
    }
    notify();
}

/// A bridge disconnected: its drives go (a rip waits a while for it to come back).
pub fn bridge_gone(key: &str) {
    {
        let mut ds = drives().lock();
        let ch = channels().lock();
        ds.retain(|id, d| {
            let Io::Bridge { key: k, .. } = &d.io else { return true };
            if k != key {
                return true;
            }
            if let Some(tx) = ch.get(id) {
                let _ = tx.send(Remote::Gone);
            }
            matches!(d.state.as_str(), "reading" | "ripping")
        });
    }
    bridge_order().lock().remove(key);
    notify();
}

/// A bridge's answer about one of its drives.
pub fn from_bridge(key: &str, msg: hearth_core::proto::Msg) {
    use hearth_core::proto::Msg;
    let (id, m) = match msg {
        Msg::CdEvent(ev) => (remote_id(key, &ev.drive), Remote::Event(ev)),
        Msg::CdAudio { drive, track, offset, crc, data } => {
            let Some(dev) = bridge_order().lock().get(key).and_then(|v| v.get(drive as usize).cloned()) else { return };
            (remote_id(key, &dev), Remote::Audio { track, offset, crc, data })
        }
        _ => return,
    };
    if let Some(tx) = channels().lock().get(&id) {
        let _ = tx.send(m);
    }
}

fn command_bridge(key: &str, cmd: hearth_core::proto::CdCommand) -> Result<()> {
    crate::bridge::cd_command(key, cmd)
}

fn remote_toc(id: &str, key: &str, dev: &str, rx: &crossbeam_channel::Receiver<Remote>) -> Result<Toc> {
    command_bridge(key, hearth_core::proto::CdCommand { drive: dev.into(), action: "toc".into(), ..Default::default() })?;
    let until = Instant::now() + Duration::from_secs(60);
    while Instant::now() < until {
        match rx.recv_timeout(Duration::from_millis(500)) {
            Ok(Remote::Event(ev)) if ev.kind == "toc" => return cdtoc::parse_cd_info(ev.cdinfo.as_deref().unwrap_or("")),
            Ok(Remote::Event(ev)) if ev.kind == "error" => bail!("{}", ev.message),
            Ok(Remote::Gone) => bail!("the bridge went away"),
            _ => {}
        }
    }
    let _ = id;
    bail!("the bridge didn't send the disc's table of contents")
}

fn wav_header(data_len: u64) -> Vec<u8> {
    let mut h = b"RIFF".to_vec();
    h.extend(((36 + data_len) as u32).to_le_bytes());
    h.extend(b"WAVEfmt ");
    h.extend(16u32.to_le_bytes());
    h.extend(1u16.to_le_bytes());
    h.extend(2u16.to_le_bytes());
    h.extend(44_100u32.to_le_bytes());
    h.extend((44_100u32 * 4).to_le_bytes());
    h.extend(4u16.to_le_bytes());
    h.extend(16u16.to_le_bytes());
    h.extend(b"data");
    h.extend((data_len as u32).to_le_bytes());
    h
}

/// Read a track on a bridge into a WAV file. When the bridge goes away it is waited for and
/// the track read again (once); else the rip fails saying so.
#[allow(clippy::too_many_arguments)]
fn remote_track(id: &str, key: &str, dev: &str, n: u32, sectors: u32, out: &Path, secure: bool, offset: Option<i32>, cancel: &AtomicBool, rx: &crossbeam_channel::Receiver<Remote>) -> Result<u32> {
    use std::io::{Seek, SeekFrom, Write};
    let want = sectors as u64 * cdtoc::BYTES_PER_SECTOR as u64;
    let mut retried = false;
    'track: loop {
        let mut f = std::fs::File::create(out)?;
        f.write_all(&wav_header(0))?;
        command_bridge(key, hearth_core::proto::CdCommand { drive: dev.into(), action: "read".into(), track: n, secure, offset })?;
        let (mut written, mut problems) = (0u64, 0u32);
        let t0 = Instant::now();
        let mut last = Instant::now();
        loop {
            if cancel.load(Ordering::SeqCst) {
                let _ = command_bridge(key, hearth_core::proto::CdCommand { drive: dev.into(), action: "cancel".into(), ..Default::default() });
                bail!("cancelled");
            }
            match rx.recv_timeout(Duration::from_millis(250)) {
                Ok(Remote::Audio { track, offset: at, crc, data }) if track as u32 == n => {
                    ensure!(hearth_core::proto::crc32(&data) == crc, "a piece of track {n} arrived damaged from the bridge");
                    ensure!(at == written, "a piece of track {n} went missing on the way");
                    f.write_all(&data)?;
                    written += data.len() as u64;
                    last = Instant::now();
                    let secs = t0.elapsed().as_secs_f64().max(0.01);
                    update(id, |d| {
                        if let Some(j) = &mut d.job {
                            j.fraction = (written as f64 / want as f64).min(1.0);
                            j.speed = (written as f64 / (44_100.0 * 4.0)) / secs;
                            j.errors = j.errors.max(problems);
                        }
                    });
                    notify_throttled();
                }
                Ok(Remote::Event(ev)) if ev.track == n || ev.track == 0 => match ev.kind.as_str() {
                    "progress" => {
                        problems = problems.max(ev.problems);
                        last = Instant::now();
                    }
                    "done" => {
                        ensure!(ev.bytes == written, "track {n}: the bridge sent {} bytes, {} arrived", ev.bytes, written);
                        f.seek(SeekFrom::Start(0))?;
                        f.write_all(&wav_header(written))?;
                        return Ok(problems.max(ev.problems));
                    }
                    "error" => bail!("{}", if ev.message.is_empty() { format!("the bridge couldn't read track {n}") } else { ev.message }),
                    _ => {}
                },
                Ok(Remote::Gone) => {
                    ensure!(!retried, "the bridge went away twice during track {n}");
                    retried = true;
                    tracing::warn!("rip in {id}: the bridge went away during track {n}; waiting for it");
                    update(id, |d| d.message = Some("the bridge went away: waiting for it".into()));
                    notify();
                    let until = Instant::now() + bridge_wait();
                    loop {
                        if cancel.load(Ordering::SeqCst) {
                            bail!("cancelled");
                        }
                        match rx.recv_timeout(Duration::from_millis(250)) {
                            Ok(Remote::Back) => break,
                            _ if Instant::now() >= until => bail!("the bridge went away during track {n} and didn't come back"),
                            _ => {}
                        }
                    }
                    update(id, |d| d.message = None);
                    tracing::info!("rip in {id}: the bridge is back; reading track {n} again");
                    continue 'track;
                }
                Ok(_) => {}
                Err(_) if last.elapsed() > Duration::from_secs(90) => bail!("track {n}: nothing from the bridge for 90 s"),
                Err(_) => {}
            }
        }
    }
}

/// Rip the disc in a drive (by its id, e.g. "sr0").
pub fn rip(id: &str) -> Result<()> {
    let c = CTX.get().ok_or_else(|| anyhow!("ripping isn't available"))?;
    let (io, cancel) = {
        let mut ds = drives().lock();
        let d = ds.get_mut(id).ok_or_else(|| anyhow!("no such drive"))?;
        ensure!(!d.tools_missing, "{} can't rip: install cd-info and cd-paranoia there (Debian and Raspberry Pi OS: libcdio-utils and cd-paranoia)", d.name);
        ensure!(d.disc, "there is no disc in {}", d.name);
        ensure!(!matches!(d.state.as_str(), "reading" | "ripping"), "{} is already ripping", d.name);
        d.state = "reading".into();
        d.message = None;
        d.job = None;
        d.seen = true;
        d.cancel = Arc::new(AtomicBool::new(false));
        (d.io.clone(), d.cancel.clone())
    };
    notify();
    let id = id.to_string();
    std::thread::Builder::new().name(format!("rip-{id}")).spawn(move || {
        let r = run(c, &id, &io, &cancel);
        let set = settings(&c.settings);
        {
            let mut ds = drives().lock();
            if let Some(d) = ds.get_mut(&id) {
                match &r {
                    Ok(msg) => {
                        d.state = "done".into();
                        d.message = Some(msg.clone());
                    }
                    Err(_) if cancel.load(Ordering::SeqCst) => {
                        d.state = "cancelled".into();
                        d.message = Some("cancelled".into());
                    }
                    Err(e) => {
                        d.state = "error".into();
                        d.message = Some(format!("{e:#}"));
                    }
                }
                if let Some(j) = &mut d.job {
                    j.fraction = 1.0;
                }
            }
            // a drive whose bridge has gone leaves the list once its rip has ended
            if let Io::Bridge { key, .. } = &io {
                if !bridge_order().lock().contains_key(key) {
                    ds.remove(&id);
                }
            }
        }
        if let Err(e) = &r {
            tracing::warn!("rip in {id}: {e:#}");
        }
        if r.is_ok() && set.eject {
            eject_io(&io);
        }
        let _ = c.events.send(Event::DraftsChanged { count: c.lib.draft_count() });
        notify();
    })?;
    Ok(())
}

pub fn cancel(id: &str) -> Result<()> {
    let ds = drives().lock();
    let d = ds.get(id).ok_or_else(|| anyhow!("no such drive"))?;
    ensure!(matches!(d.state.as_str(), "reading" | "ripping"), "{} isn't ripping", d.name);
    d.cancel.store(true, Ordering::SeqCst);
    Ok(())
}

pub fn eject_drive(id: &str) -> Result<()> {
    let io = {
        let ds = drives().lock();
        let d = ds.get(id).ok_or_else(|| anyhow!("no such drive"))?;
        d.cancel.store(true, Ordering::SeqCst);
        d.io.clone()
    };
    eject_io(&io);
    Ok(())
}

fn eject_io(io: &Io) {
    match io {
        Io::Local(dev) => {
            if !platform::current().cd.eject(dev) {
                tracing::warn!("couldn't eject {}", dev.path.display());
            }
        }
        Io::Bridge { key, dev } => {
            let _ = command_bridge(key, hearth_core::proto::CdCommand { drive: dev.clone(), action: "eject".into(), ..Default::default() });
        }
    }
}

fn update(id: &str, f: impl FnOnce(&mut Drive)) {
    if let Some(d) = drives().lock().get_mut(id) {
        f(d);
    }
}

// ---------- the rip ----------

/// A MusicBrainz release with this disc: its id, names and this disc's tracks.
#[derive(Debug, Clone, Serialize)]
pub struct DiscRelease {
    pub id: String,
    pub title: String,
    pub artist: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub date: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub country: Option<String>,
    /// Which disc of the release this is, and how many there are.
    pub disc: i64,
    pub discs: i64,
    pub tracks: Vec<(String, String, Option<String>)>,
}

fn credit(v: &Value) -> String {
    v["artist-credit"].as_array().map(|a| a.iter().map(|c| format!("{}{}", c["name"].as_str().unwrap_or(""), c["joinphrase"].as_str().unwrap_or(""))).collect()).unwrap_or_default()
}

/// Releases with this disc ID (empty when MusicBrainz doesn't know it).
fn lookup(discid: &str) -> Result<Vec<DiscRelease>> {
    let v = match crate::metadata::client().mb(&format!("discid/{discid}?inc=recordings+artist-credits&fmt=json")) {
        Ok(v) => v,
        Err(e) if e.to_string().contains("not found") => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    let mut out = Vec::new();
    for r in v["releases"].as_array().into_iter().flatten() {
        let media = r["media"].as_array().cloned().unwrap_or_default();
        let Some(medium) = media.iter().find(|m| m["discs"].as_array().is_some_and(|d| d.iter().any(|x| x["id"].as_str() == Some(discid)))).or(media.first()) else { continue };
        let artist = credit(r);
        out.push(DiscRelease {
            id: r["id"].as_str().unwrap_or("").to_string(),
            title: r["title"].as_str().unwrap_or("").to_string(),
            artist: artist.clone(),
            date: r["date"].as_str().filter(|d| !d.is_empty()).map(str::to_string),
            country: r["country"].as_str().map(str::to_string),
            disc: medium["position"].as_i64().unwrap_or(1),
            discs: media.len() as i64,
            tracks: medium["tracks"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|t| {
                    let a = credit(t);
                    (t["title"].as_str().unwrap_or("").to_string(), if a.is_empty() { artist.clone() } else { a }, t["recording"]["id"].as_str().map(str::to_string))
                })
                .collect(),
        });
    }
    out.retain(|r| !r.id.is_empty());
    Ok(out)
}

/// The AccurateRip database's pressings of this disc (`None`: it doesn't know the disc).
fn accuraterip(ids: &cdtoc::ArIds) -> Result<Option<Vec<cdtoc::ArEntry>>> {
    let base = service_url("HEARTH_ACCURATERIP", "http://www.accuraterip.com");
    let agent: ureq::Agent = ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(15))).http_status_as_error(false).build().into();
    let mut res = agent.get(&cdtoc::accuraterip_url(&base, ids)).header("User-Agent", &crate::metadata::user_agent()).call()?;
    match res.status().as_u16() {
        200 => {
            let data = res.body_mut().with_config().limit(1 << 20).read_to_vec()?;
            let e = cdtoc::parse_accuraterip(&data, ids);
            Ok(if e.is_empty() { None } else { Some(e) })
        }
        404 => Ok(None),
        s => bail!("AccurateRip: HTTP {s}"),
    }
}

/// Read one track of a drive here into a WAV file; returns the read problems.
#[allow(clippy::too_many_arguments)]
fn read_track(id: &str, dev: &CdDrive, n: u32, sectors: u32, out: &Path, secure: bool, offset: Option<i32>, cancel: &AtomicBool) -> Result<u32> {
    use std::io::{Seek, SeekFrom, Write};
    let mut r = platform::current().cd.read_track(dev, n, secure, offset)?;
    let mut f = std::io::BufWriter::new(std::fs::File::create(out)?);
    f.write_all(&wav_header(0))?;
    let want = sectors as u64 * cdtoc::BYTES_PER_SECTOR as u64;
    let t0 = Instant::now();
    let mut shown = Instant::now();
    let mut buf = vec![0u8; 64 * 1024];
    let mut written = 0u64;
    loop {
        if cancel.load(Ordering::SeqCst) {
            bail!("cancelled");
        }
        let got = r.read(&mut buf)?;
        if got == 0 {
            break;
        }
        f.write_all(&buf[..got])?;
        written += got as u64;
        if shown.elapsed() >= Duration::from_millis(250) {
            shown = Instant::now();
            let secs = t0.elapsed().as_secs_f64().max(0.01);
            let errors = r.problems();
            update(id, |d| {
                if let Some(j) = &mut d.job {
                    j.fraction = (written as f64 / want.max(1) as f64).min(1.0);
                    j.speed = (written as f64 / (44_100.0 * 4.0)) / secs;
                    j.errors = j.errors.max(errors);
                }
            });
            notify_throttled();
        }
    }
    let problems = r.finish()?;
    let mut f = f.into_inner().map_err(|e| e.into_error())?;
    f.seek(SeekFrom::Start(0))?;
    f.write_all(&wav_header(written))?;
    Ok(problems)
}

fn notify_throttled() {
    static LAST: Mutex<Option<Instant>> = Mutex::new(None);
    let mut l = LAST.lock();
    if l.is_none_or(|t| t.elapsed() >= Duration::from_secs(1)) {
        *l = Some(Instant::now());
        drop(l);
        notify();
    }
}

/// A WAV file's 16-bit stereo samples, read in pieces.
fn read_wav(path: &Path, mut f: impl FnMut(&[i32]) -> Result<()>) -> Result<()> {
    let mut r = std::io::BufReader::new(std::fs::File::open(path)?);
    let mut head = [0u8; 12];
    r.read_exact(&mut head)?;
    ensure!(&head[..4] == b"RIFF" && &head[8..12] == b"WAVE", "not a WAV file");
    // find the data chunk
    loop {
        let mut ch = [0u8; 8];
        r.read_exact(&mut ch)?;
        let len = u32::from_le_bytes([ch[4], ch[5], ch[6], ch[7]]) as u64;
        if &ch[..4] == b"data" {
            break;
        }
        std::io::copy(&mut (&mut r).take(len + (len & 1)), &mut std::io::sink())?;
    }
    let mut buf = vec![0u8; 588 * 4 * 64];
    let mut ints: Vec<i32> = Vec::with_capacity(buf.len() / 2);
    let mut carry: Vec<u8> = Vec::new();
    loop {
        let n = r.read(&mut buf)?;
        if n == 0 {
            break;
        }
        carry.extend_from_slice(&buf[..n]);
        let whole = carry.len() / 4 * 4;
        ints.clear();
        ints.extend(carry[..whole].chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]]) as i32));
        carry.drain(..whole);
        f(&ints)?;
    }
    Ok(())
}

fn run(c: &Ctx, id: &str, io: &Io, cancel: &AtomicBool) -> Result<String> {
    let lib = &c.lib;
    let set = settings(&c.settings);
    // a bridge's answers come on a channel of this rip's own
    let rx = match io {
        Io::Bridge { .. } => {
            let (tx, rx) = crossbeam_channel::unbounded();
            channels().lock().insert(id.to_string(), tx);
            Some(rx)
        }
        Io::Local(_) => None,
    };
    struct Unregister(String);
    impl Drop for Unregister {
        fn drop(&mut self) {
            channels().lock().remove(&self.0);
        }
    }
    let _unregister = Unregister(id.to_string());
    let toc = match io {
        Io::Local(dev) => cdtoc::parse_cd_info(&platform::current().cd.toc(dev)?)?,
        Io::Bridge { key, dev } => remote_toc(id, key, dev, rx.as_ref().unwrap())?,
    };
    let discid = cdtoc::musicbrainz_id(&toc);
    let ar_ids = cdtoc::accuraterip_ids(&toc);
    let name = drives().lock().get(id).map(|d| d.name.clone()).unwrap_or_else(|| id.to_string());
    let audio: Vec<cdtoc::TocTrack> = toc.audio().cloned().collect();
    tracing::info!("ripping a CD in {name}: {} tracks, disc id {discid}", audio.len());
    let draft = lib.create_draft(&NewDraft { kind: "rip".into(), source: format!("CD in {name}"), state: "ripping".into(), ..Default::default() })?;
    update(id, |d| {
        d.state = "ripping".into();
        d.job = Some(Job { draft_id: draft, tracks: audio.len(), ..Default::default() });
    });
    let _ = c.events.send(Event::DraftsChanged { count: lib.draft_count() });
    notify();
    let result = (|| -> Result<String> {
        // names
        let releases = lookup(&discid).unwrap_or_else(|e| {
            tracing::warn!("MusicBrainz lookup of disc {discid}: {e:#}");
            Vec::new()
        });
        let one = (releases.len() == 1).then(|| releases[0].clone());
        let today = chrono::Local::now().format("%-d %b %Y").to_string();
        let (album, artist) = match (&one, &toc.disc_text) {
            (Some(r), _) => (r.title.clone(), r.artist.clone()),
            (None, Some(t)) if !t.title.is_empty() => (t.title.clone(), t.performer.clone()),
            _ if !releases.is_empty() => (releases[0].title.clone(), releases[0].artist.clone()),
            _ => (format!("Audio CD ({today})"), "Unknown artist".into()),
        };
        lib.set_draft_album(draft, &album, &artist, one.as_ref().map(|r| r.id.as_str()))?;
        if let Some(r) = &one {
            if let Some(y) = r.date.as_deref().and_then(|d| d.get(..4)).and_then(|y| y.parse::<i64>().ok()) {
                lib.edit_draft(draft, &crate::library::drafts::DraftEdit { year: Some(Some(y)), ..Default::default() })?;
            }
            let caa = service_url("HEARTH_COVER_CAA", "https://coverartarchive.org");
            if let Ok((data, _)) = crate::covers::fetch_image(&format!("{}/release/{}/front-500", caa.trim_end_matches('/'), r.id), crate::library::covers::MAX_COVER) {
                let _ = drafts::set_cover(lib, draft, &data);
            }
        }
        update(id, |d| {
            if let Some(j) = &mut d.job {
                j.album = album.clone();
            }
        });
        let ar = accuraterip(&ar_ids).unwrap_or_else(|e| {
            tracing::warn!("AccurateRip: {e:#}");
            None
        });
        let releases_v: Vec<Value> = releases
            .iter()
            .map(|r| json!({ "id": r.id, "title": r.title, "artist": r.artist, "date": r.date, "country": r.country, "disc": r.disc, "discs": r.discs, "tracks": r.tracks.len() }))
            .collect();
        lib.set_draft_extra(draft, &json!({ "discid": discid, "toc": cdtoc::musicbrainz_toc(&toc), "accuraterip": ar.is_some(), "releases": releases_v, "drive": name }))?;
        // the tracks
        let dir = drafts::draft_dir(draft);
        std::fs::create_dir_all(&dir)?;
        let mut verified = true;
        let mut total_errors = 0;
        for (i, t) in audio.iter().enumerate() {
            if cancel.load(Ordering::SeqCst) {
                bail!("cancelled");
            }
            update(id, |d| {
                if let Some(j) = &mut d.job {
                    j.track = i + 1;
                    j.fraction = 0.0;
                }
            });
            notify();
            let sectors = toc.sectors(t.number).unwrap_or(0);
            drafts::check_space(&dir, sectors as u64 * cdtoc::BYTES_PER_SECTOR as u64 * 2)?;
            let wav = dir.join(format!("track{:02}.wav", t.number));
            let problems = match io {
                Io::Local(dev) => read_track(id, dev, t.number, sectors, &wav, set.secure, set.offset, cancel)?,
                Io::Bridge { key, dev } => remote_track(id, key, dev, t.number, sectors, &wav, set.secure, set.offset, cancel, rx.as_ref().unwrap())?,
            };
            total_errors += problems;
            // encode, with AccurateRip's CRCs on the way
            let frames = std::fs::metadata(&wav)?.len().saturating_sub(44) / 4;
            let file = format!("{:03}.flac", i + 1);
            let mut crc = cdtoc::ArCrc::new(i == 0, i + 1 == audio.len(), frames);
            let mut w = hearth_core::flacfile::Writer::create(&dir.join(&file), 44_100, 2, 16, &Default::default(), Some(frames))?;
            read_wav(&wav, |s| {
                crc.feed(s);
                w.push(s)?;
                Ok(())
            })?;
            let info = w.finish()?;
            drafts::verify(&dir.join(&file))?;
            let _ = std::fs::remove_file(&wav);
            let (v1, v2) = crc.result();
            let ar_result = ar.as_ref().map(|e| cdtoc::ar_confidence(e, i, (v1, v2)));
            let note = match ar_result {
                Some(Some(n)) => format!("accurate (confidence {n})"),
                Some(None) => {
                    verified = false;
                    "not accurate: AccurateRip has other results".to_string()
                }
                None => {
                    if problems > 0 {
                        verified = false;
                    }
                    "not in AccurateRip".to_string()
                }
            };
            let note = if problems > 0 { format!("{note}; {problems} read problem{}", if problems == 1 { "" } else { "s" }) } else { note };
            let (title, tartist, rec) = match &one {
                Some(r) => r.tracks.get(i).cloned().unwrap_or_default(),
                None => toc.text_for(t.number).map(|x| (x.title.clone(), x.performer.clone(), None)).unwrap_or_default(),
            };
            lib.add_draft_track(draft, &NewTrack {
                number: Some(i as i64 + 1),
                disc_no: one.as_ref().filter(|r| r.discs > 1).map(|r| r.disc),
                title,
                artist: tartist,
                file,
                rate: 44_100,
                channels: 2,
                bits: 16,
                samples: info.samples as i64,
                note: Some(json!({ "accuraterip": ar_result.map(|x| x.is_some()), "confidence": ar_result.flatten(), "crc_v1": format!("{v1:08x}"), "crc_v2": format!("{v2:08x}"), "problems": problems, "text": note }).to_string()),
                mb_recording: rec,
                ..Default::default()
            })?;
            let _ = c.events.send(Event::DraftsChanged { count: lib.draft_count() });
        }
        if one.is_some() || toc.disc_text.as_ref().is_some_and(|t| !t.title.is_empty()) {
            crate::genres::fill_draft(lib, draft);
        }
        lib.set_draft_state(draft, "ready", None)?;
        // straight in, or to Review
        let sure = one.is_some() && verified;
        let straight = match set.review {
            Review::Always => false,
            Review::Never => true,
            Review::Unsure => sure,
        };
        let summary = format!("{} track{}{}", audio.len(), if audio.len() == 1 { "" } else { "s" }, if total_errors > 0 { format!(", {total_errors} read problems") } else { String::new() });
        if straight {
            match drafts::import(lib, &c.settings, draft, None, None) {
                Ok(done) => {
                    (c.imported)();
                    return Ok(format!("ripped {summary} into {}", done.folder));
                }
                Err(drafts::ImportError::FolderExists(f)) => {
                    lib.set_draft_state(draft, "ready", Some(&format!("the folder {f} already exists: choose in Review")))?;
                }
                Err(drafts::ImportError::Other(e)) => {
                    lib.set_draft_state(draft, "ready", Some(&format!("couldn't import by itself: {e:#}")))?;
                }
            }
        } else {
            let why = if releases.len() > 1 {
                "several releases have this disc: choose one"
            } else if releases.is_empty() {
                "MusicBrainz doesn't know this disc"
            } else if !verified {
                "not every track was verified"
            } else {
                "review is on for every rip"
            };
            lib.set_draft_state(draft, "ready", Some(why))?;
        }
        Ok(format!("ripped {summary}: waiting in Review"))
    })();
    if result.is_err() {
        if cancel.load(Ordering::SeqCst) {
            let _ = drafts::discard(lib, draft);
        } else if let Err(e) = &result {
            let _ = lib.set_draft_state(draft, "problem", Some(&format!("{e:#}")));
        }
    }
    result
}
