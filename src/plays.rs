//! The play tracker: follows the zones' events (it never touches the player) and records what
//! is heard in `plays` (see `library::plays`): library tracks, internet radio (one play per song
//! title, or per session as the station) and Hearth's own streaming services. A play opens
//! when an item starts playing, adds up only the time actually heard while the zone plays
//! (pauses and seeks don't count), and closes when the item changes or playback stops. Live
//! inputs are recorded by the recognition store's history (one entry per input).

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::events::{Event, EventTx};
use crate::library::Library;
use crate::library::plays::PlayStart;
use crate::zone::{PlayState, ZoneSnapshot};

/// What is being played in a zone right now.
struct Current {
    id: i64,
    key: String,
    /// title, artist, album as recorded (updated when better details arrive for the same item)
    meta: (String, String, String),
    heard_ms: i64,
    last: Instant,
    playing: bool,
    last_pos: u64,
    saved: Instant,
    /// Who listened along so far (people joining during the play count too; phase 10).
    along: Vec<i64>,
    /// What plugins are told about this play (`play_info`).
    info: serde_json::Value,
}

/// A play as plugins see it (events `play_started` / `play_ended`).
pub fn play_info(id: i64, p: &PlayStart, along: &[i64]) -> serde_json::Value {
    serde_json::json!({
        "id": id, "kind": p.kind, "title": p.title, "artist": p.artist, "album": p.album,
        "album_artist": p.album_artist, "track_id": p.track_id, "album_id": p.album_id,
        "duration_ms": p.duration_ms, "zone_id": p.zone_id, "zone_name": p.zone_name,
        "source": p.source, "started": p.started, "user_id": p.user_id, "user_name": p.user_name,
        "along": along,
    })
}

fn along_ids(t: &Option<String>) -> Vec<i64> {
    t.as_deref().map(|s| s.split(',').filter_map(|x| x.parse().ok()).collect()).unwrap_or_default()
}

/// Identity and details of what a zone plays (None: nothing to record).
fn describe(lib: &Library, z: &ZoneSnapshot) -> Option<(String, PlayStart)> {
    let np = z.now_playing.as_ref()?;
    // sound an app plays here for something else (a film's soundtrack from Haven): never history
    if np.no_history {
        return None;
    }
    // streaming on the speaker itself: Hearth shows "playing" as soon as it asked the speaker;
    // a play opens once the speaker reports progress (its own report, not Hearth's hope)
    if z.external.is_some() && z.position_ms == 0 {
        return None;
    }
    let outputs = serde_json::Value::Array(z.outputs.iter().map(|o| serde_json::json!({ "id": o.id, "name": o.name, "kind": serde_json::to_value(o.kind).unwrap_or_default() })).collect());
    // whose play it is: who queued or started the item (multi-user)
    let base = PlayStart {
        zone_id: Some(z.id.clone()),
        zone_name: z.name.clone(),
        outputs,
        started: chrono::Utc::now().timestamp_millis(),
        user_id: np.added_by,
        user_name: np.added_by_name.clone(),
        // a shared listening session: the others listened along (multi-user phase 10)
        along: crate::library::plays::along_text(&z.session.as_ref().map(|s| s.members.iter().map(|m| m.id).filter(|id| Some(*id) != np.added_by).collect::<Vec<_>>()).unwrap_or_default()),
        ..Default::default()
    };
    if let Some(input) = np.stream_url.as_deref().and_then(|u| u.strip_prefix("capture:")) {
        // a live input: its tracks are recorded per input when something recognises them (the
        // source's own reports, AcoustID); otherwise one play for the session, per medium
        if z.recognized.is_some() || crate::acoustid::active_for(lib, input) {
            return None;
        }
        let medium = z.medium.clone();
        let key = format!("input:{input}:{}", medium.as_ref().map_or("", |m| m.id.as_str()));
        return Some((
            key,
            PlayStart {
                kind: "input".into(),
                title: medium.as_ref().map_or_else(|| np.title.clone(), |m| m.name.clone()),
                album: np.title.clone(),
                source: Some("session".into()),
                input_id: Some(input.to_string()),
                input_name: Some(np.title.clone()),
                medium: medium.map(|m| m.id),
                ..base
            },
        ));
    }
    match np.source.as_deref() {
        // previewing a draft in Review isn't listening history
        Some("draft") => None,
        Some("radio") => {
            // a song title from the stream ("Artist - Title"), else the station itself
            let station = np.title.clone();
            let (artist, title) = match z.live_title.as_deref().map(str::trim).filter(|t| !t.is_empty()) {
                Some(t) => match t.split_once(" - ") {
                    Some((a, b)) if !a.trim().is_empty() && !b.trim().is_empty() => (a.trim().to_string(), b.trim().to_string()),
                    _ => (String::new(), t.to_string()),
                },
                None => (String::new(), station.clone()),
            };
            let key = format!("radio:{}:{}:{}", z.index.unwrap_or(0), station, z.live_title.as_deref().unwrap_or(""));
            Some((key, PlayStart { kind: "radio".into(), title, artist, album: station.clone(), source: Some(station), art_url: np.art_url.clone(), ..base }))
        }
        Some(svc) => {
            // streaming on the speaker itself (TIDAL/Spotify on Sonos): one play per queue position;
            // the speaker's own report of the track arrives with the next poll and updates it
            let key = if z.external.is_some() { format!("stream:{}:{}", z.index.unwrap_or(0), svc) } else { format!("stream:{}:{}:{}", z.index.unwrap_or(0), svc, np.title) };
            Some((
                key,
                PlayStart {
                    kind: "stream".into(),
                    title: np.title.clone(),
                    artist: np.artist.clone(),
                    album: np.album.clone(),
                    duration_ms: (np.duration_ms > 0).then_some(np.duration_ms),
                    source: Some(svc.to_string()),
                    art_url: np.art_url.clone(),
                    ..base
                },
            ))
        }
        None if np.track_id > 0 => {
            let key = format!("lib:{}:{}", z.index.unwrap_or(0), np.track_id);
            Some((
                key,
                PlayStart {
                    kind: "library".into(),
                    track_id: Some(np.track_id),
                    path: Some(np.path.to_string_lossy().into_owned()),
                    title: np.title.clone(),
                    artist: np.artist.clone(),
                    album: np.album.clone(),
                    album_id: (np.album_id > 0).then_some(np.album_id),
                    duration_ms: (np.duration_ms > 0).then_some(np.duration_ms),
                    ..base
                },
            ))
        }
        None => None,
    }
}

/// "lib:<index>:<track>" keys of the same track at another queue position.
fn same_track_moved(old: &str, new: &str) -> bool {
    let track = |k: &str| k.strip_prefix("lib:").and_then(|r| r.split_once(':')).map(|(_, t)| t.to_string());
    matches!((track(old), track(new)), (Some(a), Some(b)) if a == b)
}

struct Tracker {
    lib: Arc<Library>,
    events: EventTx,
    zones: HashMap<String, Current>,
}

impl Tracker {
    fn tick(c: &mut Current) {
        let now = Instant::now();
        if c.playing {
            // events come at least every few seconds while playing; a long silence isn't heard time
            c.heard_ms += now.duration_since(c.last).min(Duration::from_secs(5)).as_millis() as i64;
        }
        c.last = now;
    }

    fn close(&mut self, zone: &str) {
        if let Some(mut c) = self.zones.remove(zone) {
            Self::tick(&mut c);
            let ended = chrono::Utc::now().timestamp_millis();
            let counted = self.lib.play_close(c.id, ended, c.heard_ms).unwrap_or(false);
            let _ = self.events.send(Event::PlaysChanged);
            let mut play = c.info;
            if let Some(o) = play.as_object_mut() {
                o.insert("ended".into(), ended.into());
                o.insert("heard_ms".into(), c.heard_ms.into());
                o.insert("counted".into(), counted.into());
                o.insert("along".into(), serde_json::json!(c.along));
                o.insert("title".into(), c.meta.0.clone().into());
                o.insert("artist".into(), c.meta.1.clone().into());
                o.insert("album".into(), c.meta.2.clone().into());
            }
            crate::hooks::notify("track_end", &play);
            let _ = self.events.send(Event::PlayEnded { play });
        }
    }

    fn on_zone(&mut self, z: &ZoneSnapshot) {
        let playing = z.state == PlayState::Playing;
        let desc = if z.state == PlayState::Stopped { None } else { describe(&self.lib, z) };
        let Some((key, mut start)) = desc else {
            self.close(&z.id);
            return;
        };
        if let Some(c) = self.zones.get_mut(&z.id) {
            // the same library track moved in the queue (drag and drop) and still going: the
            // same play, at its new position
            if c.key != key && same_track_moved(&c.key, &key) && z.position_ms + 3_000 >= c.last_pos {
                c.key = key.clone();
            }
            if c.key == key {
                Self::tick(c);
                c.playing = playing;
                let meta = (start.title.clone(), start.artist.clone(), start.album.clone());
                if c.meta != meta {
                    let _ = self.lib.play_set_meta(c.id, &meta.0, &meta.1, &meta.2, start.duration_ms, start.art_url.as_deref());
                    c.meta = meta;
                    let _ = self.events.send(Event::PlaysChanged);
                }
                // someone joined the listening during the play: they listened along too
                let mut along = c.along.clone();
                for id in along_ids(&start.along) {
                    if !along.contains(&id) {
                        along.push(id);
                    }
                }
                if along != c.along {
                    let _ = self.lib.play_set_along(c.id, crate::library::plays::along_text(&along).as_deref());
                    c.along = along;
                    let _ = self.events.send(Event::PlaysChanged);
                }
                return;
            }
        }
        self.close(&z.id);
        // a new item opens a play once it actually plays
        if !playing || self.lib.plays_paused() {
            return;
        }
        if let Some(tid) = start.track_id {
            if let Ok(Some(t)) = self.lib.track(tid) {
                start.album_artist = t.album_artist.clone();
                start.lossless = t.codec.as_deref().map(hearth_core::signal::is_lossless_codec);
                start.codec = t.codec.clone();
                start.rate = t.sample_rate;
                start.bits = t.bit_depth;
            }
        } else if let Some(s) = z.stream.as_ref() {
            start.rate = Some(s.sample_rate as i64);
        }
        if let Ok(id) = self.lib.play_open(&start) {
            let meta = (start.title.clone(), start.artist.clone(), start.album.clone());
            let along = along_ids(&start.along);
            let info = play_info(id, &start, &along);
            self.zones.insert(z.id.clone(), Current { id, key, meta, heard_ms: 0, last: Instant::now(), playing: true, last_pos: z.position_ms, saved: Instant::now(), along, info: info.clone() });
            let _ = self.events.send(Event::PlaysChanged);
            crate::hooks::notify("track_start", &info);
            let _ = self.events.send(Event::PlayStarted { play: info });
        }
    }

    fn on_position(&mut self, zone: &str, pos: u64) {
        let restart = match self.zones.get_mut(zone) {
            Some(c) => {
                Self::tick(c);
                // the same track again from the start (repeat one, or "previous" at its start)
                let again = c.last_pos > 15_000 && pos < 3_000;
                c.last_pos = pos;
                again
            }
            None => false,
        };
        if restart {
            self.close(zone); // the caller opens it again as a new play
        }
    }

    /// Every second: open plays note what was heard (kept if the server stops).
    fn heartbeat(&mut self) {
        for c in self.zones.values_mut() {
            Self::tick(c);
            if c.saved.elapsed() >= Duration::from_secs(10) {
                c.saved = Instant::now();
                let _ = self.lib.play_progress(c.id, c.heard_ms);
            }
        }
    }
}

/// Start the tracker (plays left open by a previous run are closed first).
pub fn start(lib: Arc<Library>, zones: Arc<crate::zone::ZoneManager>, events: EventTx) {
    let _ = lib.close_open_plays();
    let mut rx = events.subscribe();
    let mut t = Tracker { lib, events: events.clone(), zones: HashMap::new() };
    tokio::spawn(async move {
        // zones already playing when the server (re)starts
        for z in zones.snapshots() {
            t.on_zone(&z);
        }
        let mut beat = tokio::time::interval(Duration::from_secs(1));
        loop {
            tokio::select! {
                ev = rx.recv() => match ev {
                    Ok(Event::ZoneChanged { zone }) => t.on_zone(&zone),
                    Ok(Event::Position { zone_id, position_ms }) => {
                        t.on_position(&zone_id, position_ms);
                        if !t.zones.contains_key(&zone_id) {
                            if let Some(z) = zones.snapshot(&zone_id) {
                                t.on_zone(&z);
                            }
                        }
                    }
                    Ok(Event::ZoneRemoved { zone_id }) => t.close(&zone_id),
                    Ok(_) => {}
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                },
                _ = beat.tick() => t.heartbeat(),
            }
        }
    });
}
