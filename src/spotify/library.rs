//! The Spotify account's own library in Hearth (Spotify library plan, phases 1 and 5): saved
//! albums, followed artists, playlists and Liked Songs, mirrored into the `spotify_library` table so the Albums,
//! Artists and Playlists pages show them at once (with sorting, the source filter and search)
//! without asking Spotify each time.
//!
//! Read-only: Hearth doesn't save or follow anything in Spotify. A sync replaces each kind as a
//! whole (hundreds of items, a handful of requests): when the account connects, every 30
//! minutes, and on Sync now. Disconnecting the account empties the mirror.

use std::sync::{Arc, OnceLock};
use std::time::Duration;

use anyhow::Result;
use crossbeam_channel::{Receiver, Sender, unbounded};
use parking_lot::Mutex;
use serde::Serialize;
use serde_json::{Value, json};

use crate::events::{Event, EventTx};
use crate::library::Library;
use crate::spotify::account::Account;

const EVERY: Duration = Duration::from_secs(30 * 60);
/// After start, before the first sync (the account refreshes its token first).
const FIRST: Duration = Duration::from_secs(15);

#[derive(Debug, Clone, Default, Serialize)]
pub struct State {
    /// The last sync that went through (ms since the epoch).
    pub synced_at: Option<i64>,
    pub syncing: bool,
    /// Why the last sync failed.
    pub error: Option<String>,
    pub albums: usize,
    pub artists: usize,
    pub playlists: usize,
    /// Liked Songs.
    pub tracks: usize,
}

static STATE: OnceLock<Mutex<State>> = OnceLock::new();
static WAKE: OnceLock<Sender<()>> = OnceLock::new();

fn state() -> &'static Mutex<State> {
    STATE.get_or_init(Default::default)
}

pub fn status() -> State {
    state().lock().clone()
}

/// Sync soon (Sync now, a login, a logout).
pub fn wake() {
    if let Some(tx) = WAKE.get() {
        let _ = tx.send(());
    }
}

/// Starts the background sync (once).
pub fn start(lib: Arc<Library>, account: Arc<Account>, events: EventTx) {
    let (tx, rx) = unbounded();
    if WAKE.set(tx).is_err() {
        return;
    }
    {
        let mut st = state().lock();
        st.albums = lib.spotify_library("album").map(|v| v.len()).unwrap_or(0);
        st.artists = lib.spotify_library("artist").map(|v| v.len()).unwrap_or(0);
        st.playlists = lib.spotify_library("playlist").map(|v| v.len()).unwrap_or(0);
        st.tracks = lib.spotify_library("track").map(|v| v.len()).unwrap_or(0);
    }
    let _ = std::thread::Builder::new().name("spotify-library".into()).spawn(move || run(&lib, &account, &events, &rx));
}

fn run(lib: &Library, account: &Arc<Account>, events: &EventTx, rx: &Receiver<()>) {
    let mut wait = FIRST;
    loop {
        match rx.recv_timeout(wait) {
            Ok(()) => while rx.try_recv().is_ok() {},
            Err(crossbeam_channel::RecvTimeoutError::Timeout) => {}
            Err(crossbeam_channel::RecvTimeoutError::Disconnected) => return,
        }
        wait = EVERY;
        if !account.connected() {
            let had = {
                let st = state().lock();
                st.albums + st.artists + st.playlists + st.tracks
            };
            if had > 0 && lib.spotify_library_clear().is_ok() {
                *state().lock() = State::default();
                tracing::info!("Spotify library: cleared (the account is disconnected)");
                let _ = events.send(Event::SpotifyLibraryChanged);
            }
            continue;
        }
        state().lock().syncing = true;
        let _ = events.send(Event::SpotifyLibraryChanged);
        let result = sync(lib, account);
        {
            let mut st = state().lock();
            st.syncing = false;
            match &result {
                Ok((a, r, p, t)) => {
                    st.synced_at = Some(now_ms());
                    st.error = None;
                    (st.albums, st.artists, st.playlists, st.tracks) = (*a, *r, *p, *t);
                }
                Err(e) => st.error = Some(format!("{e:#}")),
            }
        }
        match result {
            Ok((a, r, p, t)) => tracing::info!("Spotify library: {a} saved albums, {r} followed artists, {p} playlists, {t} Liked Songs"),
            Err(e) => tracing::warn!("Spotify library: sync failed: {e:#}"),
        }
        let _ = events.send(Event::SpotifyLibraryChanged);
    }
}

fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

/// Spotify's "added_at" (RFC 3339) in seconds; 0 when there is none.
fn added_secs(v: &Value) -> i64 {
    v.as_str().and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok()).map(|d| d.timestamp()).unwrap_or(0)
}

/// One sync: every kind fetched whole first, then stored (a failed sync changes nothing).
pub fn sync(lib: &Library, account: &Arc<Account>) -> Result<(usize, usize, usize, usize)> {
    use crate::spotify::webapi;
    let albums: Vec<(String, String, i64)> =
        webapi::saved_albums_all(account)?.into_iter().map(|(a, added)| (a.id.clone(), serde_json::to_string(&a).unwrap_or_default(), added_secs(&added))).collect();
    let artists: Vec<(String, String, i64)> = webapi::followed_artists(account)?.into_iter().map(|a| (a.id.clone(), serde_json::to_string(&a).unwrap_or_default(), 0)).collect();
    let playlists: Vec<(String, String, i64)> = webapi::playlists_all(account)?.into_iter().map(|p| (p.id.clone(), serde_json::to_string(&p).unwrap_or_default(), 0)).collect();
    let tracks: Vec<(String, String, i64)> =
        webapi::liked_tracks_all(account)?.into_iter().map(|(t, added)| (t.uri.clone(), serde_json::to_string(&t).unwrap_or_default(), added_secs(&added))).collect();
    lib.spotify_library_replace("album", &albums)?;
    lib.spotify_library_replace("artist", &artists)?;
    lib.spotify_library_replace("playlist", &playlists)?;
    lib.spotify_library_replace("track", &tracks)?;
    Ok((albums.len(), artists.len(), playlists.len(), tracks.len()))
}

/// What the library pages show: the mirror and the sync state.
pub fn get(lib: &Library) -> Result<Value> {
    Ok(json!({
        "albums": lib.spotify_library("album")?,
        "artists": lib.spotify_library("artist")?,
        "playlists": lib.spotify_library("playlist")?,
        "tracks": lib.spotify_library("track")?,
        "state": status(),
    }))
}
