//! Built-in plugins (plugins plan, phase 7): Hearth's own optional features, compiled in, listed
//! in Settings → Plugins next to installed plugins so each can be switched off. They are not
//! plugin packages (no folder, no WASM): they are existing features made switchable. New
//! features asked for as plugins are built as real plugin packages instead.
//!
//! Switching one off:
//! - its API routes answer 409 ("switched off") — see [`blocked_by`], used by the auth guard;
//! - the web app hides its pages, tabs and buttons (`builtins_off` in `/api/plugins/active`);
//! - its background work stops: right away where the feature checks [`on`] while it runs
//!   (alarms, online lookups), or from the next start for parts started once at startup
//!   (discovery of speakers, the CD ripper, Spotify devices) — `restart` says which.
//!
//! Defaults are as before: everything on. The state is kept in the `plugins` table (a row with
//! `enabled = 0` for a built-in that is off) and read once at startup.

use std::collections::HashSet;
use std::path::Path;

use parking_lot::RwLock;
use serde_json::{json, Value};

pub struct Builtin {
    pub id: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    /// Switching it on or off takes full effect only after Hearth restarts (parts of it start
    /// once at startup).
    pub restart: bool,
}

pub const BUILTINS: &[Builtin] = &[
    Builtin { id: "core.party", name: "Party mode", description: "Requests and votes instead of adding straight to the queue, per zone.", restart: false },
    Builtin { id: "core.alarms", name: "Alarms", description: "Zones that start playing at a set time (Settings → Alarms).", restart: false },
    Builtin { id: "core.reports", name: "Listening reports", description: "Top lists, time patterns and totals over the listening history.", restart: false },
    Builtin { id: "core.foryou", name: "For you", description: "Suggestions from what you play.", restart: false },
    Builtin { id: "core.recognition", name: "Recognition", description: "What plays on live inputs: AcoustID fingerprints and the sources' own reports.", restart: true },
    Builtin { id: "core.metadata", name: "Online metadata", description: "MusicBrainz lookups, genres and artist information from the internet.", restart: true },
    Builtin { id: "core.radio", name: "Internet radio", description: "Radio stations: search, favourites, playing on zones.", restart: false },
    Builtin { id: "core.tidal", name: "TIDAL", description: "TIDAL catalogue in search and links (plays on Sonos).", restart: false },
    Builtin { id: "core.spotify", name: "Spotify", description: "Spotify catalogue and Spotify Connect devices.", restart: true },
    Builtin { id: "core.recording", name: "Recording, CD ripping and Review", description: "Record live inputs, rip CDs, and review drafts before they are imported.", restart: true },
    Builtin { id: "core.upnp", name: "Sonos and UPnP speakers", description: "Finds and plays to Sonos and other UPnP/DLNA renderers.", restart: true },
    Builtin { id: "core.cast", name: "Google Cast speakers", description: "Finds and plays to Chromecast and Cast speakers.", restart: true },
    Builtin { id: "core.mpd", name: "MPD players", description: "Finds and plays to MPD players (Volumio, moOde, …).", restart: true },
    Builtin { id: "core.snapcast", name: "Snapcast clients", description: "A Snapcast-compatible server for snapclient speakers.", restart: true },
    Builtin { id: "core.homeassistant", name: "Home Assistant players", description: "Home Assistant's media players as Hearth speakers (Settings → Home Assistant).", restart: true },
    Builtin { id: "core.vu", name: "VU meter", description: "The VU meter view in Now Playing.", restart: false },
];

static OFF: RwLock<Option<HashSet<String>>> = RwLock::new(None);

pub fn is_builtin(id: &str) -> bool {
    BUILTINS.iter().any(|b| b.id == id)
}

/// Whether a built-in is on (unknown ids count as on).
pub fn on(id: &str) -> bool {
    !OFF.read().as_ref().is_some_and(|s| s.contains(id))
}

/// The built-ins that are off.
pub fn off() -> Vec<String> {
    let mut v: Vec<String> = OFF.read().as_ref().map(|s| s.iter().cloned().collect()).unwrap_or_default();
    v.sort();
    v
}

pub(crate) fn set(id: &str, on: bool) {
    let mut g = OFF.write();
    let s = g.get_or_insert_with(HashSet::new);
    if on {
        s.remove(id);
    } else {
        s.insert(id.to_string());
    }
}

/// Read which built-ins are off from the database (before anything starts). A database
/// without the table yet: everything on.
pub fn load(db: &Path) {
    let mut set = HashSet::new();
    if let Ok(c) = rusqlite::Connection::open_with_flags(db, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY) {
        if let Ok(mut st) = c.prepare("SELECT id FROM plugins WHERE enabled = 0 AND id LIKE 'core.%'") {
            if let Ok(rows) = st.query_map([], |r| r.get::<_, String>(0)) {
                set.extend(rows.flatten().filter(|id| is_builtin(id)));
            }
        }
    }
    *OFF.write() = Some(set);
}

/// For Settings → Plugins.
pub fn list() -> Vec<Value> {
    BUILTINS
        .iter()
        .map(|b| json!({ "id": b.id, "name": b.name, "description": b.description, "builtin": true, "enabled": on(b.id), "restart": b.restart }))
        .collect()
}

/// Which built-in a request path belongs to, when that built-in is off (the guard answers 409).
pub fn blocked_by(path: &str) -> Option<&'static Builtin> {
    let seg: Vec<&str> = path.trim_start_matches('/').split('/').collect();
    let id = route_owner(&seg)?;
    if on(id) {
        return None;
    }
    BUILTINS.iter().find(|b| b.id == id)
}

fn route_owner(s: &[&str]) -> Option<&'static str> {
    if s.first() != Some(&"api") {
        return None;
    }
    let at = |i: usize| s.get(i).copied().unwrap_or("");
    Some(match (at(1), at(2), at(3)) {
        ("zones", _, "party") => "core.party",
        ("alarms", _, _) => "core.alarms",
        ("reports", _, _) => "core.reports",
        ("foryou", _, _) => "core.foryou",
        ("recognition", _, _) => "core.recognition",
        ("inputs", _, "recognition") => "core.recognition",
        ("musicbrainz", _, _) => "core.metadata",
        ("drafts", _, "musicbrainz") => "core.metadata",
        ("albums", _, "info") | ("artists", _, "info") => "core.metadata",
        ("radio", _, _) => "core.radio",
        ("zones", _, "radio") => "core.radio",
        ("services", "tidal", _) => "core.tidal",
        ("services", "spotify", _) | ("spotify", _, _) => "core.spotify",
        ("zones", _, "spotify") => "core.spotify",
        ("drafts", _, _) | ("recordings", _, _) | ("rips", _, _) => "core.recording",
        ("inputs", _, "record") => "core.recording",
        ("settings", "recording", _) | ("settings", "ripping", _) => "core.recording",
        ("sonos", _, _) => "core.upnp",
        ("homeassistant", _, _) => "core.homeassistant",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn routes_belong_to_their_builtin() {
        let o = |p: &str| route_owner(&p.trim_start_matches('/').split('/').collect::<Vec<_>>());
        assert_eq!(o("/api/zones/zone-1/party"), Some("core.party"));
        assert_eq!(o("/api/zones/zone-1/party/requests/3/vote"), Some("core.party"));
        assert_eq!(o("/api/zones/zone-1/control"), None);
        assert_eq!(o("/api/alarms/4/test"), Some("core.alarms"));
        assert_eq!(o("/api/drafts/7/musicbrainz"), Some("core.metadata"));
        assert_eq!(o("/api/drafts/7"), Some("core.recording"));
        assert_eq!(o("/api/inputs/x/record"), Some("core.recording"));
        assert_eq!(o("/api/inputs/x/name"), None);
        assert_eq!(o("/api/services/tidal/search"), Some("core.tidal"));
        assert_eq!(o("/api/services"), None);
        assert_eq!(o("/api/albums/3"), None);
        assert_eq!(o("/api/albums/3/info"), Some("core.metadata"));
        assert_eq!(o("/stream/1.wav"), None);
    }

    // One test for everything that changes the shared state, with built-ins no other unit test
    // touches (tests run in parallel), restored at the end.
    #[test]
    fn on_off_loading_and_listing() {
        set("core.homeassistant", false);
        assert!(!on("core.homeassistant") && on("core.party") && on("not.a.builtin"));
        assert!(blocked_by("/api/homeassistant").is_some_and(|b| b.id == "core.homeassistant"));
        assert!(off().contains(&"core.homeassistant".to_string()));
        set("core.homeassistant", true);
        assert!(on("core.homeassistant") && blocked_by("/api/homeassistant").is_none());
        assert_eq!(list().len(), BUILTINS.len());

        // read from the database: a row with enabled = 0 is off; others and plugins don't count
        let db = std::env::temp_dir().join(format!("hearth-builtins-{}.db", std::process::id()));
        let c = rusqlite::Connection::open(&db).unwrap();
        c.execute_batch(
            "CREATE TABLE plugins (id TEXT PRIMARY KEY, enabled INTEGER NOT NULL DEFAULT 0);
             INSERT INTO plugins VALUES ('core.snapcast', 0), ('core.mpd', 1), ('links', 0);",
        )
        .unwrap();
        drop(c);
        load(&db);
        assert!(!on("core.snapcast") && on("core.mpd") && on("links"));
        assert_eq!(off(), vec!["core.snapcast".to_string()]);
        // a database without the table: everything on
        load(&std::env::temp_dir().join(format!("hearth-builtins-none-{}.db", std::process::id())));
        assert!(off().is_empty());
        let _ = std::fs::remove_file(&db);
    }
}
