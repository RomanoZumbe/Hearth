//! What plays on live inputs, as their sources say (a bridge PC's media player, later a phone's
//! media session and AcoustID). The latest report per input is kept; it runs out when the track
//! should have ended (or after 10 minutes without news). Zones playing an input show it like a
//! library track (`recognized` in their snapshot).

use std::collections::{HashMap, VecDeque};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use hearth_core::proto::InputMeta;
use parking_lot::Mutex;
use serde::Serialize;

/// What a zone playing the input shows.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Shown {
    pub title: String,
    pub artist: String,
    pub album: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
    /// Where it is now (worked out from the last report while it plays).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub position_ms: Option<u64>,
    pub playing: bool,
    /// "mpris", "android", "acoustid".
    pub source: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub player: Option<String>,
    /// The cover's address on this server (with its version), if there is one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub art_url: Option<String>,
    /// Since when this track is shown (ms).
    pub since_ms: i64,
    /// Nothing known yet: the track is being listened to (AcoustID).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub listening: bool,
}

struct Entry {
    meta: InputMeta,
    art: Option<(Vec<u8>, &'static str)>,
    art_v: u64,
    updated: Instant,
    since_ms: i64,
}

type Notify = Box<dyn Fn(&str) + Send + Sync>;

/// What the listening history learns (see `crate::library::history`).
pub enum HistoryEvent {
    Started {
        input_id: String,
        title: String,
        artist: String,
        album: String,
        source: String,
        player: Option<String>,
        mbid: Option<String>,
        at: i64,
    },
    /// The open entry was a wrong guess: remove it.
    Discard {
        input_id: String,
    },
    Art {
        input_id: String,
        hash: u64,
        mime: &'static str,
        data: Vec<u8>,
    },
    Ended {
        input_id: String,
        at: i64,
    },
}
type History = Box<dyn Fn(HistoryEvent) + Send + Sync>;
static HISTORY: OnceLock<History> = OnceLock::new();

/// Where the listening history goes (call once at startup).
pub fn on_history(h: History) {
    let _ = HISTORY.set(h);
}

fn history(e: HistoryEvent) {
    if let Some(h) = HISTORY.get() {
        h(e);
    }
}

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}
static STORE: Mutex<Option<HashMap<String, Entry>>> = Mutex::new(None);
static LISTENING: Mutex<Option<std::collections::HashSet<String>>> = Mutex::new(None);
static ART_CACHE: Mutex<VecDeque<(String, Vec<u8>, &'static str)>> = Mutex::new(VecDeque::new());
static NOTIFY: OnceLock<Notify> = OnceLock::new();
const MAX_ART: usize = 512 * 1024;
const IDLE: Duration = Duration::from_secs(600);

/// Called with the input id whenever what it shows changes (zones playing it are redrawn).
pub fn init(on_change: Notify) {
    let _ = NOTIFY.set(on_change);
    // reports run out on their own: tell the zones when one does
    let _ = std::thread::Builder::new().name("recognize-expiry".into()).spawn(|| {
        loop {
            std::thread::sleep(Duration::from_secs(5) / scale().min(10));
            let gone: Vec<String> = {
                let mut st = STORE.lock();
                let Some(map) = st.as_mut() else { continue };
                let gone: Vec<String> = map.iter().filter(|(_, e)| expired(e)).map(|(k, _)| k.clone()).collect();
                for k in &gone {
                    map.remove(k);
                }
                gone
            };
            for k in gone {
                history(HistoryEvent::Ended { input_id: k.clone(), at: now_ms() });
                notify(&k);
            }
        }
    });
}

fn notify(id: &str) {
    if let Some(n) = NOTIFY.get() {
        n(id);
    }
}

/// Tests shorten every time limit by this factor (HEARTH_RECOGNIZE_SCALE).
fn scale() -> u32 {
    static S: OnceLock<u32> = OnceLock::new();
    *S.get_or_init(|| std::env::var("HEARTH_RECOGNIZE_SCALE").ok().and_then(|v| v.parse().ok()).filter(|v| *v > 0).unwrap_or(1))
}

fn expired(e: &Entry) -> bool {
    let age = e.updated.elapsed();
    let ttl = match (e.meta.playing, e.meta.duration_ms) {
        // until the track should have ended (with some slack; sources refresh every 30 s)
        (true, Some(d)) => (Duration::from_millis(d.saturating_sub(e.meta.position_ms.unwrap_or(0))).max(Duration::from_secs(60)) + Duration::from_secs(30)) / scale(),
        _ => IDLE / scale(),
    };
    age > ttl
}

fn clip(s: &str) -> String {
    s.trim().chars().take(500).collect()
}

fn hash(data: &[u8]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    data.hash(&mut h);
    h.finish() | 1
}

/// A source reported what plays on an input (an empty title clears it).
pub fn set(input_id: &str, m: InputMeta) {
    if m.title.trim().is_empty() {
        let removed = STORE.lock().as_mut().and_then(|map| map.remove(input_id)).is_some();
        if removed {
            history(HistoryEvent::Ended { input_id: input_id.to_string(), at: now_ms() });
            notify(input_id);
        }
        return;
    }
    let meta = InputMeta {
        dev: m.dev.clone(),
        title: clip(&m.title),
        artist: clip(&m.artist),
        album: clip(&m.album),
        duration_ms: m.duration_ms.filter(|d| *d > 0 && *d < 24 * 3600 * 1000),
        position_ms: m.position_ms,
        playing: m.playing,
        art_url: m.art_url.filter(|u| (u.starts_with("https://") || u.starts_with("http://")) && u.len() <= 2000),
        art: None,
        source: m.source.map(|s| clip(&s)).filter(|s| !s.is_empty()),
        player: m.player.map(|s| clip(&s)).filter(|s| !s.is_empty()),
        mbid: m.mbid.filter(|s| s.len() <= 64),
    };
    // the cover: sent along, or fetched from its address (cached)
    let sent_art = m.art.as_deref().and_then(hearth_core::b64::decode).filter(|d| d.len() <= MAX_ART).and_then(|d| crate::library::covers::cover_type(&d).map(|t| (d, t)));
    let mut fetch = None;
    let mut events = Vec::new();
    {
        let mut st = STORE.lock();
        let map = st.get_or_insert_with(HashMap::new);
        let prev = map.remove(input_id);
        let same_track = prev.as_ref().is_some_and(|p| p.meta.title == meta.title && p.meta.artist == meta.artist && p.meta.album == meta.album);
        let since_ms = if same_track { prev.as_ref().map(|p| p.since_ms).unwrap() } else { chrono::Utc::now().timestamp_millis() };
        let art = match (&sent_art, &meta.art_url) {
            (Some(a), _) => Some(a.clone()),
            (None, Some(url)) => {
                let same_url = prev.as_ref().is_some_and(|p| p.meta.art_url.as_deref() == Some(url.as_str()) && p.art.is_some());
                if same_url {
                    prev.as_ref().and_then(|p| p.art.clone())
                } else if let Some((_, d, t)) = ART_CACHE.lock().iter().find(|(u, _, _)| u == url) {
                    Some((d.clone(), *t))
                } else {
                    fetch = Some(url.clone());
                    None
                }
            }
            // the same track keeps its cover when a refresh comes without it
            (None, None) if same_track && m.art.is_some() => prev.as_ref().and_then(|p| p.art.clone()),
            _ => None,
        };
        let art_v = art.as_ref().map_or(0, |(d, _)| hash(d));
        if !same_track {
            events.push(HistoryEvent::Started {
                input_id: input_id.to_string(),
                title: meta.title.clone(),
                artist: meta.artist.clone(),
                album: meta.album.clone(),
                source: meta.source.clone().unwrap_or_else(|| "source".into()),
                player: meta.player.clone(),
                mbid: meta.mbid.clone(),
                at: since_ms,
            });
        }
        if let Some((d, t)) = &art {
            if !same_track || prev.as_ref().is_none_or(|p| p.art_v != art_v) {
                events.push(HistoryEvent::Art { input_id: input_id.to_string(), hash: art_v, mime: t, data: d.clone() });
            }
        }
        let changed = prev.as_ref().is_none_or(|p| {
            p.meta.title != meta.title
                || p.meta.artist != meta.artist
                || p.meta.album != meta.album
                || p.meta.playing != meta.playing
                || p.art_v != art_v
                || p.meta.duration_ms != meta.duration_ms
                || p.meta.position_ms.unwrap_or(0).abs_diff(meta.position_ms.unwrap_or(0)) > 0
        });
        map.insert(input_id.to_string(), Entry { meta, art, art_v, updated: Instant::now(), since_ms });
        drop(st);
        for e in events {
            history(e);
        }
        if changed {
            notify(input_id);
        }
    }
    if let Some(url) = fetch {
        let id = input_id.to_string();
        let _ = std::thread::Builder::new().name("input-art".into()).spawn(move || {
            let Ok((data, mime)) = crate::covers::fetch_image(&url, MAX_ART * 4) else { return };
            {
                let mut c = ART_CACHE.lock();
                c.push_back((url.clone(), data.clone(), mime));
                while c.len() > 20 {
                    c.pop_front();
                }
            }
            let mut st = STORE.lock();
            if let Some(e) = st.as_mut().and_then(|m| m.get_mut(&id)).filter(|e| e.meta.art_url.as_deref() == Some(url.as_str())) {
                e.art_v = hash(&data);
                let v = e.art_v;
                e.art = Some((data.clone(), mime));
                drop(st);
                history(HistoryEvent::Art { input_id: id.clone(), hash: v, mime, data });
                notify(&id);
            }
        });
    }
}

/// What an input plays now, if a source said so and it hasn't run out.
pub fn get(input_id: &str) -> Option<Shown> {
    let st = STORE.lock();
    let Some(e) = st.as_ref().and_then(|m| m.get(input_id)).filter(|e| !expired(e)) else {
        drop(st);
        let listening = LISTENING.lock().as_ref().is_some_and(|l| l.contains(input_id));
        return listening.then(|| Shown {
            title: String::new(),
            artist: String::new(),
            album: String::new(),
            duration_ms: None,
            position_ms: None,
            playing: true,
            source: "acoustid".into(),
            player: None,
            art_url: None,
            since_ms: now_ms(),
            listening: true,
        });
    };
    let m = &e.meta;
    let position = m.position_ms.map(|p| {
        let p = p + if m.playing { e.updated.elapsed().as_millis() as u64 } else { 0 };
        m.duration_ms.map_or(p, |d| p.min(d))
    });
    Some(Shown {
        title: m.title.clone(),
        artist: m.artist.clone(),
        album: m.album.clone(),
        duration_ms: m.duration_ms,
        position_ms: position,
        playing: m.playing,
        source: m.source.clone().unwrap_or_else(|| "source".into()),
        player: m.player.clone(),
        art_url: e.art.as_ref().map(|_| format!("/api/inputs/{}/art?v={:x}", crate::metadata::enc(input_id), e.art_v)),
        since_ms: e.since_ms,
        listening: false,
    })
}

/// "Listening…": a track plays on the input but isn't known yet (AcoustID is waiting for it).
pub fn set_listening(input_id: &str, on: bool) {
    let changed = {
        let mut l = LISTENING.lock();
        let set = l.get_or_insert_with(Default::default);
        if on { set.insert(input_id.to_string()) } else { set.remove(input_id) }
    };
    if changed {
        notify(input_id);
    }
}

/// A source itself reports what plays (a PC's player, a phone): it wins over AcoustID.
pub fn reported_by_source(input_id: &str) -> bool {
    STORE.lock().as_ref().and_then(|m| m.get(input_id)).is_some_and(|e| !expired(e) && e.meta.source.as_deref() != Some("acoustid"))
}

/// What AcoustID shows now was a wrong guess: take it back (and out of the history).
pub fn discard(input_id: &str) {
    let removed = STORE.lock().as_mut().and_then(|m| m.remove(input_id)).is_some();
    if removed {
        history(HistoryEvent::Discard { input_id: input_id.to_string() });
        notify(input_id);
    }
}

/// A track that was recognised after it ended goes into the history with its real times.
#[allow(clippy::too_many_arguments)]
pub fn record_past(input_id: &str, title: &str, artist: &str, album: &str, mbid: Option<&str>, art: Option<(Vec<u8>, &'static str)>, started: i64, ended: i64) {
    history(HistoryEvent::Started {
        input_id: input_id.to_string(),
        title: title.to_string(),
        artist: artist.to_string(),
        album: album.to_string(),
        source: "acoustid".into(),
        player: None,
        mbid: mbid.map(str::to_string),
        at: started,
    });
    if let Some((d, t)) = art {
        history(HistoryEvent::Art { input_id: input_id.to_string(), hash: hash(&d), mime: t, data: d });
    }
    history(HistoryEvent::Ended { input_id: input_id.to_string(), at: ended });
}

/// The cover of what an input plays.
pub fn art(input_id: &str) -> Option<(Vec<u8>, &'static str)> {
    STORE.lock().as_ref()?.get(input_id).filter(|e| !expired(e))?.art.clone()
}

/// A bridge went away: what its inputs played is no longer known.
pub fn clear_prefix(prefix: &str) {
    let gone: Vec<String> = {
        let mut st = STORE.lock();
        let Some(map) = st.as_mut() else { return };
        let gone: Vec<String> = map.keys().filter(|k| k.starts_with(prefix)).cloned().collect();
        for k in &gone {
            map.remove(k);
        }
        gone
    };
    for k in gone {
        history(HistoryEvent::Ended { input_id: k.clone(), at: now_ms() });
        notify(&k);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(playing: bool, duration_ms: Option<u64>, position_ms: u64, age: Duration) -> Entry {
        Entry { meta: InputMeta { title: "x".into(), playing, duration_ms, position_ms: Some(position_ms), ..Default::default() }, art: None, art_v: 0, updated: Instant::now() - age, since_ms: 0 }
    }

    #[test]
    fn reports_run_out_when_the_source_goes_quiet() {
        // playing: until the track should have ended (at least a minute), plus 30 s
        assert!(!expired(&entry(true, Some(200_000), 10_000, Duration::from_secs(200))));
        assert!(expired(&entry(true, Some(200_000), 10_000, Duration::from_secs(225))));
        assert!(!expired(&entry(true, Some(5_000), 0, Duration::from_secs(80))));
        assert!(expired(&entry(true, Some(5_000), 0, Duration::from_secs(95))));
        // paused or without a length: 10 minutes
        assert!(!expired(&entry(false, Some(5_000), 0, Duration::from_secs(500))));
        assert!(expired(&entry(false, None, 0, Duration::from_secs(601))));
    }

    #[test]
    fn set_get_clear() {
        set(
            "bi:test:system",
            InputMeta {
                dev: "system".into(),
                title: " Song ".into(),
                artist: "Band".into(),
                playing: false,
                position_ms: Some(1000),
                duration_ms: Some(0),
                art_url: Some("ftp://x".into()),
                ..Default::default()
            },
        );
        let s = get("bi:test:system").unwrap();
        assert_eq!((s.title.as_str(), s.duration_ms, s.position_ms, s.art_url.is_none()), ("Song", None, Some(1000), true));
        set("bi:test:system", InputMeta { dev: "system".into(), art: Some(hearth_core::b64::encode(b"not a picture")), title: "Song".into(), ..Default::default() });
        assert!(get("bi:test:system").unwrap().art_url.is_none(), "only JPEG, PNG, WebP covers");
        clear_prefix("bi:test:");
        assert!(get("bi:test:system").is_none());
    }
}
