//! Spotify's Web API with the account's token (Spotify Connect plan, phase 5): start playback
//! on one of Hearth's devices, move what plays elsewhere to one, shuffle and repeat, and the
//! account's own playlists and saved albums.
//!
//! Development-mode apps (2026) may use these endpoints; if Spotify ever refuses one, the
//! Connect device itself keeps working and only that action reports the error.

use std::sync::Arc;

use anyhow::{Result, bail};
use serde::Serialize;
use serde_json::{Value, json};

use crate::services::{http, user_agent};
use crate::spotify::account::{Account, api_url};

/// One request; a 401 refreshes the token once. `None` for answers without a body.
fn request(account: &Account, method: &str, path_query: &str, body: Option<&Value>) -> Result<Option<Value>> {
    let url = if path_query.starts_with("http") { path_query.to_string() } else { format!("{}{path_query}", api_url()) };
    for attempt in 0..2 {
        let token = account.access_token(attempt > 0)?;
        let auth = format!("Bearer {token}");
        let ua = user_agent();
        let mut res = match method {
            "GET" => http().get(&url).header("Authorization", &auth).header("User-Agent", &ua).call()?,
            "PUT" => http().put(&url).header("Authorization", &auth).header("User-Agent", &ua).header("Content-Type", "application/json").send(body.map(|b| b.to_string()).unwrap_or_default())?,
            "POST" => http().post(&url).header("Authorization", &auth).header("User-Agent", &ua).header("Content-Type", "application/json").send(body.map(|b| b.to_string()).unwrap_or_default())?,
            m => bail!("unsupported method {m}"),
        };
        let status = res.status().as_u16();
        let text = res.body_mut().read_to_string().unwrap_or_default();
        match status {
            200..=299 => return Ok(if text.trim().is_empty() { None } else { serde_json::from_str(&text).ok() }),
            401 if attempt == 0 => continue,
            404 => {
                let v: Value = serde_json::from_str(&text).unwrap_or_default();
                let msg = v["error"]["message"].as_str().unwrap_or("not found");
                bail!("Spotify: {msg}")
            }
            403 => bail!("Spotify refused it (Premium is needed, or the app may not use this)"),
            429 => bail!("Spotify rate limit reached; try again in a moment"),
            s => {
                let v: Value = serde_json::from_str(&text).unwrap_or_default();
                let msg = v["error"]["message"].as_str().unwrap_or("").to_string();
                bail!("Spotify HTTP {s}{}", if msg.is_empty() { String::new() } else { format!(": {msg}") });
            }
        }
    }
    bail!("Spotify authorization failed")
}

/// The error is Spotify saying it doesn't know the device (404 "Device not found").
pub fn device_missing(e: &anyhow::Error) -> bool {
    e.chain().any(|c| c.to_string().to_ascii_lowercase().contains("device not found"))
}

fn enc(s: &str) -> String {
    crate::services::enc(s)
}

/// What to play: an album, playlist or artist (a context), or one track.
pub fn play_body(kind: &str, id: &str, start: usize) -> Result<Value> {
    if id.is_empty() || id.len() > 64 || !id.chars().all(|c| c.is_ascii_alphanumeric()) {
        bail!("not a Spotify id");
    }
    Ok(match kind {
        "album" | "playlist" => json!({ "context_uri": format!("spotify:{kind}:{id}"), "offset": { "position": start }, "position_ms": 0 }),
        "artist" => json!({ "context_uri": format!("spotify:artist:{id}") }),
        "track" => json!({ "uris": [format!("spotify:track:{id}")] }),
        _ => bail!("Spotify can't play a {kind}"),
    })
}

/// Start playing on one of Hearth's devices (its Spotify id).
pub fn play(account: &Arc<Account>, device: &str, body: &Value) -> Result<()> {
    request(account, "PUT", &format!("/me/player/play?device_id={}", enc(device)), Some(body)).map(|_| ())
}

/// Move what plays (on the phone, elsewhere) to this device, and keep playing.
/// Adds a track to Spotify's queue on a device (gapless changes in Hearth's queue).
pub fn add_to_queue(account: &Arc<Account>, device: &str, uri: &str) -> Result<()> {
    request(account, "POST", &format!("/me/player/queue?uri={}&device_id={}", enc(uri), enc(device)), None).map(|_| ())
}

pub fn transfer(account: &Arc<Account>, device: &str) -> Result<()> {
    request(account, "PUT", "/me/player", Some(&json!({ "device_ids": [device], "play": true }))).map(|_| ())
}

pub fn shuffle(account: &Arc<Account>, device: &str, on: bool) -> Result<()> {
    request(account, "PUT", &format!("/me/player/shuffle?state={on}&device_id={}", enc(device)), None).map(|_| ())
}

/// `mode`: "off", "context" or "track".
pub fn repeat(account: &Arc<Account>, device: &str, mode: &str) -> Result<()> {
    if !matches!(mode, "off" | "context" | "track") {
        bail!("repeat is off, context or track");
    }
    request(account, "PUT", &format!("/me/player/repeat?state={mode}&device_id={}", enc(device)), None).map(|_| ())
}

fn image(images: &Value) -> Option<String> {
    images.as_array()?.iter().filter_map(|i| i["url"].as_str()).next().map(str::to_string)
}

fn artists(v: &Value) -> String {
    v["artists"].as_array().into_iter().flatten().filter_map(|a| a["name"].as_str()).collect::<Vec<_>>().join(", ")
}

#[derive(Debug, Clone, Serialize, serde::Deserialize)]
pub struct Playlist {
    pub id: String,
    pub name: String,
    pub owner: String,
    pub tracks: u64,
    pub cover: Option<String>,
}

/// The account's playlists (up to 200).
pub fn playlists(account: &Arc<Account>) -> Result<Vec<Playlist>> {
    let mut out = Vec::new();
    let mut next = Some("/me/playlists?limit=50".to_string());
    while let Some(url) = next.take() {
        let v = request(account, "GET", &url, None)?.unwrap_or_default();
        for p in v["items"].as_array().into_iter().flatten().filter(|p| !p.is_null()) {
            out.push(Playlist {
                id: p["id"].as_str().unwrap_or_default().to_string(),
                name: p["name"].as_str().unwrap_or_default().to_string(),
                owner: p["owner"]["display_name"].as_str().unwrap_or_default().to_string(),
                tracks: p["tracks"]["total"].as_u64().or(p["items"]["total"].as_u64()).unwrap_or(0),
                cover: image(&p["images"]),
            });
        }
        next = v["next"].as_str().map(str::to_string).filter(|_| out.len() < 200);
    }
    Ok(out)
}

/// A playlist and its first tracks (up to 300).
pub fn playlist(account: &Arc<Account>, id: &str) -> Result<(Playlist, Vec<QueueTrack>)> {
    if !id.chars().all(|c| c.is_ascii_alphanumeric()) || id.is_empty() {
        bail!("not a Spotify id");
    }
    // (Spotify renamed a playlist's "tracks" to "items" in 2026: read either)
    let p = request(account, "GET", &format!("/playlists/{id}?market=from_token"), None)?.unwrap_or_default();
    let info = Playlist {
        id: id.to_string(),
        name: p["name"].as_str().unwrap_or_default().to_string(),
        owner: p["owner"]["display_name"].as_str().unwrap_or_default().to_string(),
        tracks: p["items"]["total"].as_u64().or(p["tracks"]["total"].as_u64()).unwrap_or(0),
        cover: image(&p["images"]),
    };
    let mut tracks = Vec::new();
    // `/playlists/{id}/tracks` is refused to developer apps since 2026: `/items` replaces it
    let mut next = Some(format!("/playlists/{id}/items?market=from_token&limit=100"));
    while let Some(url) = next.take() {
        let v = request(account, "GET", &url, None)?.unwrap_or_default();
        for it in v["items"].as_array().into_iter().flatten() {
            let t = if it["item"].is_object() { &it["item"] } else { &it["track"] };
            if t.is_null() || t["id"].as_str().is_none() || t["type"].as_str().is_some_and(|k| k != "track") || t["is_local"].as_bool() == Some(true) {
                continue;
            }
            tracks.extend(QueueTrack::from(t, None));
        }
        next = v["next"].as_str().map(str::to_string).filter(|_| tracks.len() < 300);
    }
    Ok((info, tracks))
}

/// A Spotify track for Hearth's queue (Spotify library plan, phase 2).
#[derive(Debug, Clone, Serialize, serde::Deserialize, PartialEq)]
pub struct QueueTrack {
    pub uri: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub cover: Option<String>,
    pub duration_ms: u64,
    /// The album and first artist on Spotify (for links from the track's details).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub album_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artist_id: Option<String>,
}

impl QueueTrack {
    /// A track as a client sent it (it read it from Hearth before): only Spotify track uris,
    /// texts cut to a sane length.
    pub fn checked(mut self) -> Option<Self> {
        let id = self.uri.strip_prefix("spotify:track:")?;
        if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric()) {
            return None;
        }
        let cut = |s: &mut String| *s = s.chars().take(300).collect();
        cut(&mut self.title);
        cut(&mut self.artist);
        cut(&mut self.album);
        self.cover = self.cover.filter(|c| c.starts_with("https://") && c.len() < 500);
        let ok_id = |x: &Option<String>| x.as_ref().is_none_or(|i| i.chars().all(|c| c.is_ascii_alphanumeric()));
        if !ok_id(&self.album_id) || !ok_id(&self.artist_id) {
            self.album_id = None;
            self.artist_id = None;
        }
        Some(self)
    }
}

impl QueueTrack {
    /// From a track object; `album` when the track has none of its own (an album's tracks).
    fn from(t: &Value, album: Option<&Value>) -> Option<Self> {
        let uri = t["uri"].as_str().filter(|u| u.starts_with("spotify:track:"))?.to_string();
        if t["is_local"].as_bool() == Some(true) {
            return None; // a file on someone's computer: Spotify can't play it here
        }
        let al = if t["album"].is_object() { &t["album"] } else { album.unwrap_or(&Value::Null) };
        Some(Self {
            uri,
            title: t["name"].as_str().unwrap_or_default().to_string(),
            artist: artists(t),
            album: al["name"].as_str().unwrap_or_default().to_string(),
            cover: image(&al["images"]),
            duration_ms: t["duration_ms"].as_u64().unwrap_or(0),
            album_id: al["id"].as_str().map(str::to_string),
            artist_id: t["artists"][0]["id"].as_str().map(str::to_string),
        })
    }
}

/// How many tracks one Play takes from a playlist or Liked Songs.
pub const QUEUE_MAX: usize = 2000;

/// The tracks to queue for a Spotify album, playlist, single track or Liked Songs (`kind`:
/// album, playlist, track, liked; `id` unused for liked).
pub fn queue_tracks(account: &Arc<Account>, kind: &str, id: &str) -> Result<Vec<QueueTrack>> {
    if kind != "liked" && (id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric())) {
        bail!("not a Spotify id");
    }
    let mut out = Vec::new();
    let mut page = |first: String, item_key: &'static str, album: Option<Value>| -> Result<()> {
        let mut next = Some(first);
        while let Some(url) = next.take() {
            let v = request(account, "GET", &url, None)?.unwrap_or_default();
            for it in v["items"].as_array().into_iter().flatten() {
                let t = if item_key.is_empty() {
                    it
                } else if it[item_key].is_object() {
                    &it[item_key]
                } else {
                    &it["track"]
                };
                if t["type"].as_str().is_some_and(|k| k != "track") {
                    continue;
                }
                if let Some(q) = QueueTrack::from(t, album.as_ref()) {
                    out.push(q);
                }
            }
            next = v["next"].as_str().map(str::to_string).filter(|_| out.len() < QUEUE_MAX);
        }
        Ok(())
    };
    match kind {
        "album" => {
            let a = request(account, "GET", &format!("/albums/{id}?market=from_token"), None)?.unwrap_or_default();
            page(format!("/albums/{id}/tracks?market=from_token&limit=50"), "", Some(a))?;
        }
        "playlist" => page(format!("/playlists/{id}/items?market=from_token&limit=100"), "item", None)?,
        "liked" => page("/me/tracks?market=from_token&limit=50".into(), "track", None)?,
        "track" => {
            let t = request(account, "GET", &format!("/tracks/{id}?market=from_token"), None)?.unwrap_or_default();
            out.extend(QueueTrack::from(&t, None));
        }
        k => bail!("can't queue a Spotify {k}"),
    }
    out.truncate(QUEUE_MAX);
    Ok(out)
}

/// How many items of one kind a sync takes at most (Spotify's pages are 50).
const MIRROR_MAX: usize = 5000;

fn playlist_from(p: &Value) -> Playlist {
    Playlist {
        id: p["id"].as_str().unwrap_or_default().to_string(),
        name: p["name"].as_str().unwrap_or_default().to_string(),
        owner: p["owner"]["display_name"].as_str().unwrap_or_default().to_string(),
        tracks: p["tracks"]["total"].as_u64().or(p["items"]["total"].as_u64()).unwrap_or(0),
        cover: image(&p["images"]),
    }
}

/// All the account's saved albums, newest first, each with Spotify's `added_at`.
pub fn saved_albums_all(account: &Arc<Account>) -> Result<Vec<(crate::services::SAlbum, Value)>> {
    let mut out = Vec::new();
    let mut next = Some("/me/albums?limit=50&market=from_token".to_string());
    while let Some(url) = next.take() {
        let v = request(account, "GET", &url, None)?.unwrap_or_default();
        for it in v["items"].as_array().into_iter().flatten() {
            if it["album"]["id"].is_string() {
                out.push((crate::services::spotify::album_from(&it["album"]), it["added_at"].clone()));
            }
        }
        next = v["next"].as_str().map(str::to_string).filter(|_| out.len() < MIRROR_MAX);
    }
    Ok(out)
}

/// All artists the account follows (cursor paging), by name.
pub fn followed_artists(account: &Arc<Account>) -> Result<Vec<crate::services::SArtist>> {
    let mut out = Vec::new();
    let mut next = Some("/me/following?type=artist&limit=50".to_string());
    while let Some(url) = next.take() {
        let v = request(account, "GET", &url, None)?.unwrap_or_default();
        let page = &v["artists"];
        for a in page["items"].as_array().into_iter().flatten() {
            if let Some(id) = a["id"].as_str() {
                out.push(crate::services::SArtist { service: "spotify".into(), id: id.to_string(), name: a["name"].as_str().unwrap_or_default().to_string(), image: image(&a["images"]) });
            }
        }
        next = page["next"].as_str().map(str::to_string).filter(|_| out.len() < MIRROR_MAX);
    }
    Ok(out)
}

/// All the account's Liked Songs, newest first, each with Spotify's `added_at`.
pub fn liked_tracks_all(account: &Arc<Account>) -> Result<Vec<(QueueTrack, Value)>> {
    let mut out = Vec::new();
    let mut next = Some("/me/tracks?limit=50&market=from_token".to_string());
    while let Some(url) = next.take() {
        let v = request(account, "GET", &url, None)?.unwrap_or_default();
        for it in v["items"].as_array().into_iter().flatten() {
            if let Some(t) = QueueTrack::from(&it["track"], None) {
                out.push((t, it["added_at"].clone()));
            }
        }
        next = v["next"].as_str().map(str::to_string).filter(|_| out.len() < MIRROR_MAX);
    }
    Ok(out)
}

/// All the account's playlists (its own and those it follows), in Spotify's order.
pub fn playlists_all(account: &Arc<Account>) -> Result<Vec<Playlist>> {
    let mut out = Vec::new();
    let mut next = Some("/me/playlists?limit=50".to_string());
    while let Some(url) = next.take() {
        let v = request(account, "GET", &url, None)?.unwrap_or_default();
        out.extend(v["items"].as_array().into_iter().flatten().filter(|p| p["id"].is_string()).map(playlist_from));
        next = v["next"].as_str().map(str::to_string).filter(|_| out.len() < MIRROR_MAX);
    }
    Ok(out)
}

/// The account's saved albums (up to 200), like catalog albums.
pub fn saved_albums(account: &Arc<Account>) -> Result<Vec<crate::services::SAlbum>> {
    let mut out = Vec::new();
    let mut next = Some("/me/albums?limit=50&market=from_token".to_string());
    while let Some(url) = next.take() {
        let v = request(account, "GET", &url, None)?.unwrap_or_default();
        for it in v["items"].as_array().into_iter().flatten() {
            if !it["album"].is_null() {
                out.push(crate::services::spotify::album_from(&it["album"]));
            }
        }
        next = v["next"].as_str().map(str::to_string).filter(|_| out.len() < 200);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn play_bodies() {
        assert_eq!(play_body("album", "abc", 1).unwrap()["context_uri"], "spotify:album:abc");
        assert_eq!(play_body("album", "abc", 1).unwrap()["offset"]["position"], 1);
        assert_eq!(play_body("track", "t1", 0).unwrap()["uris"][0], "spotify:track:t1");
        assert_eq!(play_body("playlist", "p9", 0).unwrap()["context_uri"], "spotify:playlist:p9");
        assert!(play_body("album", "a/b", 0).is_err());
        assert!(play_body("show", "x", 0).is_err());
    }
}

/// One read-only call tried by [`check`].
#[derive(Debug, Serialize)]
pub struct Probe {
    pub name: &'static str,
    pub path: String,
    pub ok: bool,
    /// "200", "204", or the status and Spotify's message.
    pub result: String,
}

fn probe(account: &Account, name: &'static str, path: String) -> (Probe, Option<Value>) {
    let url = format!("{}{path}", api_url());
    let token = match account.access_token(false) {
        Ok(t) => t,
        Err(e) => return (Probe { name, path, ok: false, result: format!("no token: {e:#}") }, None),
    };
    let res = http().get(&url).header("Authorization", &format!("Bearer {token}")).header("User-Agent", &user_agent()).call();
    match res {
        Ok(mut r) => {
            let status = r.status().as_u16();
            let text = r.body_mut().read_to_string().unwrap_or_default();
            let v: Value = serde_json::from_str(&text).unwrap_or_default();
            let ok = (200..300).contains(&status);
            let result = if ok { status.to_string() } else { format!("{status} {}", v["error"]["message"].as_str().unwrap_or("").trim()) };
            (Probe { name, path, ok, result }, ok.then_some(v))
        }
        Err(e) => (Probe { name, path, ok: false, result: format!("{e:#}") }, None),
    }
}

/// Tries every Web API call the Spotify library plan needs, read-only (Settings → Streaming and radio → Spotify →
/// Check access): profile, saved albums and their tracks, followed artists, playlists and their
/// items, Liked Songs, the player and its queue.
pub fn check(account: &Account) -> Vec<Probe> {
    let mut out = Vec::new();
    let mut run = |name, path: String| {
        let (p, v) = probe(account, name, path);
        out.push(p);
        v
    };
    run("profile", "/me".into());
    let albums = run("saved albums", "/me/albums?limit=1".into());
    let artists = run("followed artists", "/me/following?type=artist&limit=1".into());
    let playlists = run("playlists", "/me/playlists?limit=1".into());
    run("Liked Songs", "/me/tracks?limit=1".into());
    run("player", "/me/player".into());
    run("player queue", "/me/player/queue".into());
    let album = albums.as_ref().and_then(|v| v["items"][0]["album"]["id"].as_str()).map(str::to_string);
    if let Some(id) = &album {
        run("album tracks", format!("/albums/{id}/tracks?limit=1"));
        run("saved? (contains)", format!("/me/albums/contains?ids={id}"));
        run("saved? (library contains)", format!("/me/library/contains?uris=spotify:album:{id}"));
    }
    if let Some(id) = playlists.as_ref().and_then(|v| v["items"][0]["id"].as_str()) {
        run("playlist items", format!("/playlists/{id}/items?limit=1"));
        run("playlist tracks (older path)", format!("/playlists/{id}/tracks?limit=1"));
    }
    run("search", "/search?q=beatles&type=album&limit=1".into());
    // Saving and following, tried on what is saved and followed already, so nothing changes:
    // the old paths and the library path of 2026.
    let artist = artists.as_ref().and_then(|v| v["artists"]["items"][0]["id"].as_str()).map(str::to_string);
    if let Some(id) = &album {
        out.push(probe_write(account, "save album (already saved)", format!("/me/albums?ids={id}")));
        out.push(probe_write(account, "save to library (already saved)", format!("/me/library?uris=spotify:album:{id}")));
    }
    if let Some(id) = &artist {
        out.push(probe_write(account, "follow artist (already followed)", format!("/me/following?type=artist&ids={id}")));
        out.push(probe_write(account, "follow via library (already followed)", format!("/me/library?uris=spotify:artist:{id}")));
    }
    out
}

/// A PUT without a body (saving or following something that already is: no change).
fn probe_write(account: &Account, name: &'static str, path: String) -> Probe {
    let url = format!("{}{path}", api_url());
    let token = match account.access_token(false) {
        Ok(t) => t,
        Err(e) => return Probe { name, path, ok: false, result: format!("no token: {e:#}") },
    };
    match http().put(&url).header("Authorization", &format!("Bearer {token}")).header("User-Agent", &user_agent()).header("Content-Length", "0").send_empty() {
        Ok(mut r) => {
            let status = r.status().as_u16();
            let v: Value = serde_json::from_str(&r.body_mut().read_to_string().unwrap_or_default()).unwrap_or_default();
            let ok = (200..300).contains(&status);
            let result = if ok { status.to_string() } else { format!("{status} {}", v["error"]["message"].as_str().unwrap_or("").trim()) };
            Probe { name, path, ok, result }
        }
        Err(e) => Probe { name, path, ok: false, result: format!("{e:#}") },
    }
}
