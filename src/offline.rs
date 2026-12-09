//! Playing on the phone itself (offline plan, phase 1): the Android app fetches tracks' original
//! files and plays them on its own, loads the next ones ahead and keeps albums and playlists
//! offline.
//!
//! - `GET /api/tracks/{id}/file`: the original file, with range requests;
//! - `POST /api/offline/resolve` `{albums, playlists, tracks}`: what the phone needs to play and
//!   keep them (library tracks only);
//! - `POST /api/me/plays` `{device, plays: [{track_id, started, played_ms}]}`: what the phone
//!   played, also hours later (offline), into the person's history.
//!
//! Only people (and everyone on a server without accounts): guests and devices get no files.

use axum::extract::{Path, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Extension, Json, Router};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::api::{ApiError, ApiResult, AppState, blocking, not_found};
use crate::auth::Who;
use crate::events::Event;
use crate::library::Track;
use crate::library::plays::PlayStart;

pub fn routes(r: Router<AppState>) -> Router<AppState> {
    r.route("/api/tracks/{id}/file", get(file)).route("/api/offline/resolve", post(resolve)).route("/api/me/plays", post(phone_plays))
}

/// People, and everyone while there are no accounts; not guests or devices.
fn person(who: &Who) -> Result<(), ApiError> {
    match who {
        Who::Open | Who::Key | Who::User { .. } => Ok(()),
        _ => Err(ApiError(StatusCode::FORBIDDEN, "log in to play on this phone".into())),
    }
}

/// The content type of an audio file by its extension.
pub fn mime_of(path: &std::path::Path) -> &'static str {
    match path.extension().and_then(|e| e.to_str()).map(|e| e.to_ascii_lowercase()).as_deref() {
        Some("flac") => "audio/flac",
        Some("mp3") => "audio/mpeg",
        Some("m4a" | "mp4" | "aac" | "alac") => "audio/mp4",
        Some("ogg" | "oga") => "audio/ogg",
        Some("opus") => "audio/ogg",
        Some("wav") => "audio/wav",
        Some("aif" | "aiff" | "aifc") => "audio/aiff",
        Some("wv") => "audio/x-wavpack",
        Some("dsf") => "audio/x-dsf",
        _ => "application/octet-stream",
    }
}

/// A file's version: changes when the file is replaced or edited (size and modification time).
fn version(meta: &std::fs::Metadata) -> String {
    let mtime = meta.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs()).unwrap_or(0);
    format!("{:x}-{:x}", meta.len(), mtime)
}

async fn file(State(s): State<AppState>, Extension(who): Extension<Who>, Path(id): Path<i64>, req: axum::extract::Request) -> Result<Response, ApiError> {
    person(&who)?;
    let lib = s.lib.clone();
    let path = blocking(move || Ok(lib.track(id)?.map(|t| t.path))).await?.ok_or_else(|| not_found("track"))?;
    let meta = std::fs::metadata(&path).map_err(|_| not_found("file"))?;
    let etag = format!("\"{}\"", version(&meta));
    let mime = mime_of(&path).parse().unwrap();
    let res = tower_http::services::ServeFile::new_with_mime(&path, &mime).try_call(req).await.map_err(|e| ApiError(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    let mut res = res.map(axum::body::Body::new).into_response();
    if let Ok(v) = HeaderValue::from_str(&etag) {
        res.headers_mut().insert(header::ETAG, v);
    }
    res.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("private, max-age=86400"));
    Ok(res)
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct ResolveBody {
    albums: Vec<i64>,
    playlists: Vec<i64>,
    tracks: Vec<i64>,
}

/// A track as the phone keeps it.
fn track_json(t: &Track) -> Value {
    let meta = std::fs::metadata(&t.path).ok();
    json!({
        "id": t.id, "title": t.title, "artist": t.artist, "album": t.album, "album_id": t.album_id,
        "album_artist": t.album_artist, "track_no": t.track_no, "disc_no": t.disc_no, "duration_ms": t.duration_ms,
        "codec": t.codec, "sample_rate": t.sample_rate, "bit_depth": t.bit_depth,
        "mime": mime_of(&t.path), "size": meta.as_ref().map(|m| m.len()), "version": meta.as_ref().map(version),
        "file": format!("/api/tracks/{}/file", t.id), "art": format!("/api/albums/{}/art", t.album_id),
    })
}

async fn resolve(State(s): State<AppState>, Extension(who): Extension<Who>, Json(b): Json<ResolveBody>) -> ApiResult<Value> {
    person(&who)?;
    // playlists the caller can't see are left out, like on their pages
    let playlists: Vec<i64> = b.playlists.iter().copied().filter(|id| crate::api::visible_playlist(&s, &who, *id).is_ok()).collect();
    let lib = s.lib.clone();
    let out = blocking(move || {
        let mut albums = Vec::new();
        for id in b.albums {
            let Some(a) = lib.album(id)? else { continue };
            let tracks: Vec<Value> = lib.album_tracks(id)?.iter().filter(|t| t.path.is_file()).map(track_json).collect();
            albums.push(json!({ "id": a.id, "title": a.title, "artist": a.artist, "year": a.year, "art": format!("/api/albums/{}/art", a.id), "tracks": tracks }));
        }
        let mut lists = Vec::new();
        for id in playlists {
            let Some((p, entries)) = lib.playlist_entries(id)? else { continue };
            let tracks: Vec<Value> = entries.iter().filter(|e| e.track.path.is_file()).map(|e| track_json(&e.track)).collect();
            lists.push(json!({ "id": p.id, "name": p.name, "tracks": tracks }));
        }
        let tracks: Vec<Value> = lib.tracks_by_ids(&b.tracks)?.iter().filter(|t| t.path.is_file()).map(track_json).collect();
        Ok(json!({ "albums": albums, "playlists": lists, "tracks": tracks }))
    })
    .await?;
    Ok(Json(out))
}

#[derive(Deserialize)]
struct PhonePlay {
    track_id: i64,
    /// When it started (ms since 1970), on the phone's clock.
    started: i64,
    played_ms: i64,
}

#[derive(Deserialize)]
struct PhonePlays {
    #[serde(default)]
    device: String,
    plays: Vec<PhonePlay>,
}

async fn phone_plays(State(s): State<AppState>, Extension(who): Extension<Who>, Json(b): Json<PhonePlays>) -> ApiResult<Value> {
    person(&who)?;
    if b.plays.len() > 5000 {
        return Err(ApiError(StatusCode::BAD_REQUEST, "at most 5000 plays at once".into()));
    }
    let user = who.user().map(|u| (u.id, u.name.clone()));
    let device = match b.device.trim() {
        "" => "Phone".to_string(),
        d => d.chars().take(80).collect(),
    };
    let lib = s.lib.clone();
    let n = blocking(move || {
        if lib.plays_paused() {
            return Ok(0);
        }
        let mut n = 0;
        for p in b.plays {
            let Some(t) = lib.track(p.track_id)? else { continue };
            let played = p.played_ms.clamp(0, t.duration_ms.max(0) + 60_000);
            let start = PlayStart {
                kind: "library".into(),
                started: p.started,
                track_id: Some(t.id),
                path: Some(t.path.to_string_lossy().into_owned()),
                title: t.title.clone(),
                artist: t.artist.clone(),
                album: t.album.clone(),
                album_artist: t.album_artist.clone(),
                album_id: Some(t.album_id),
                duration_ms: Some(t.duration_ms),
                zone_name: device.clone(),
                outputs: json!([]),
                source: Some("phone".into()),
                codec: t.codec.clone(),
                rate: t.sample_rate,
                bits: t.bit_depth,
                lossless: t.codec.as_deref().map(hearth_core::signal::is_lossless_codec),
                user_id: user.as_ref().map(|u| u.0),
                user_name: user.as_ref().map(|u| u.1.clone()),
                ..Default::default()
            };
            let id = lib.play_open(&start)?;
            lib.play_close(id, p.started + played, played)?;
            n += 1;
        }
        Ok(n)
    })
    .await?;
    if n > 0 {
        let _ = s.events.send(Event::PlaysChanged);
    }
    Ok(Json(json!({ "recorded": n })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn content_types() {
        assert_eq!(mime_of(std::path::Path::new("/m/a.FLAC")), "audio/flac");
        assert_eq!(mime_of(std::path::Path::new("/m/a.m4a")), "audio/mp4");
        assert_eq!(mime_of(std::path::Path::new("/m/a.mp3")), "audio/mpeg");
        assert_eq!(mime_of(std::path::Path::new("/m/a")), "application/octet-stream");
    }
}
