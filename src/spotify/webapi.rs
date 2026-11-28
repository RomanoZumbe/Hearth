//! Spotify's Web API with the account's token (Spotify Connect plan, phase 5): start playback
//! on one of Hearth's devices, move what plays elsewhere to one, shuffle and repeat, and the
//! account's own playlists and saved albums.
//!
//! Development-mode apps (2026) may use these endpoints; if Spotify ever refuses one, the
//! Connect device itself keeps working and only that action reports the error.

use std::sync::Arc;

use anyhow::{bail, Result};
use serde::Serialize;
use serde_json::{json, Value};

use crate::services::{http, user_agent};
use crate::spotify::account::{api_url, Account};

/// One request; a 401 refreshes the token once. `None` for answers without a body.
fn request(account: &Account, method: &str, path_query: &str, body: Option<&Value>) -> Result<Option<Value>> {
    let url = if path_query.starts_with("http") { path_query.to_string() } else { format!("{}{path_query}", api_url()) };
    for attempt in 0..2 {
        let token = account.access_token(attempt > 0)?;
        let auth = format!("Bearer {token}");
        let ua = user_agent();
        let mut res = match method {
            "GET" => http().get(&url).header("Authorization", &auth).header("User-Agent", &ua).call()?,
            "PUT" => http()
                .put(&url)
                .header("Authorization", &auth)
                .header("User-Agent", &ua)
                .header("Content-Type", "application/json")
                .send(body.map(|b| b.to_string()).unwrap_or_default())?,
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

#[derive(Debug, Serialize)]
pub struct Playlist {
    pub id: String,
    pub name: String,
    pub owner: String,
    pub tracks: u64,
    pub cover: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct Track {
    pub id: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub duration_ms: u64,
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
pub fn playlist(account: &Arc<Account>, id: &str) -> Result<(Playlist, Vec<Track>)> {
    if !id.chars().all(|c| c.is_ascii_alphanumeric()) || id.is_empty() {
        bail!("not a Spotify id");
    }
    let p = request(account, "GET", &format!("/playlists/{id}?market=from_token&fields=id,name,owner(display_name),images,tracks(total)"), None)?.unwrap_or_default();
    let info = Playlist {
        id: id.to_string(),
        name: p["name"].as_str().unwrap_or_default().to_string(),
        owner: p["owner"]["display_name"].as_str().unwrap_or_default().to_string(),
        tracks: p["tracks"]["total"].as_u64().unwrap_or(0),
        cover: image(&p["images"]),
    };
    let mut tracks = Vec::new();
    let mut next = Some(format!("/playlists/{id}/tracks?market=from_token&limit=100"));
    while let Some(url) = next.take() {
        let v = request(account, "GET", &url, None)?.unwrap_or_default();
        for it in v["items"].as_array().into_iter().flatten() {
            let t = &it["track"];
            if t.is_null() || t["id"].as_str().is_none() {
                continue;
            }
            tracks.push(Track {
                id: t["id"].as_str().unwrap_or_default().to_string(),
                title: t["name"].as_str().unwrap_or_default().to_string(),
                artist: artists(t),
                album: t["album"]["name"].as_str().unwrap_or_default().to_string(),
                duration_ms: t["duration_ms"].as_u64().unwrap_or(0),
            });
        }
        next = v["next"].as_str().map(str::to_string).filter(|_| tracks.len() < 300);
    }
    Ok((info, tracks))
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
