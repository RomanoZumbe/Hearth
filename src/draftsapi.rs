//! The review inbox over HTTP (ripping and recording plan, phase 1). Every route needs the
//! "import" ability (see `crate::permissions::route_need`).
//!
//! - `GET /api/drafts`, `GET|PUT|DELETE /api/drafts/{id}`
//! - `GET|PUT|DELETE /api/drafts/{id}/cover`, `GET …/cover/search`, `POST …/cover/pick`
//! - `GET /api/drafts/{id}/tracks/{track}/audio` (preview in the browser)
//! - `POST /api/drafts/{id}/musicbrainz` `{release}`
//! - `POST /api/drafts/{id}/import` `{conflict?: "add" | "new"}`: 409 `{folder}` when the album
//!   folder exists and no choice was given
//! - `GET|PUT /api/settings/import` (music folder, naming pattern, folder cover)
//! - `POST /api/drafts/test` (only with `HEARTH_TEST_DRAFTS=1`): a draft of generated tones

use axum::extract::{Path, Query, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::api::{ApiError, ApiResult, AppState, blocking, not_found};
use crate::auth::Who;
use crate::drafts::{self, Conflict, ImportError};
use crate::events::Event;
use crate::library::drafts::DraftEdit;

pub fn routes(r: Router<AppState>) -> Router<AppState> {
    let r = r
        .route("/api/drafts", get(list))
        .route("/api/drafts/{id}", get(one).put(edit).delete(discard))
        .route("/api/drafts/{id}/cover", get(cover).put(cover_put).delete(cover_delete).layer(axum::extract::DefaultBodyLimit::max(11 << 20)))
        .route("/api/drafts/{id}/cover/search", get(cover_search))
        .route("/api/drafts/{id}/cover/pick", post(cover_pick))
        .route("/api/drafts/{id}/tracks/{track}/audio", get(audio))
        .route("/api/drafts/{id}/musicbrainz", post(musicbrainz))
        .route("/api/drafts/{id}/import", post(import))
        .route("/api/drafts/{id}/waveform", get(waveform))
        .route("/api/drafts/{id}/parts", axum::routing::put(parts_put))
        .route("/api/drafts/{id}/recut", post(recut))
        .route("/api/drafts/{id}/trim", get(trim))
        .route("/api/drafts/{id}/session/audio", get(session_audio))
        .route("/api/drafts/{id}/play", post(play))
        .route("/api/settings/import", get(settings_get).put(settings_put))
        .route("/api/inputs/{id}/record", post(record_start).delete(record_stop))
        .route("/api/recordings", get(recordings))
        .route("/api/settings/recording", get(rec_settings_get).put(rec_settings_put))
        .route("/api/rips", get(rips))
        .route("/api/rips/{id}/rip", post(rip_start))
        .route("/api/rips/{id}/cancel", post(rip_cancel))
        .route("/api/rips/{id}/eject", post(rip_eject))
        .route("/api/settings/ripping", get(rip_settings_get).put(rip_settings_put));
    if std::env::var("HEARTH_TEST_DRAFTS").as_deref() == Ok("1") { r.route("/api/drafts/test", post(test_draft)) } else { r }
}

pub fn changed(s: &AppState) {
    let _ = s.events.send(Event::DraftsChanged { count: s.lib.draft_count() });
}

/// A draft with where it would be imported to.
fn shown(s: &AppState, id: i64) -> anyhow::Result<Value> {
    let d = s.lib.draft(id)?.ok_or_else(|| anyhow::anyhow!("no such draft"))?;
    let set = drafts::import_settings(s.zones.settings());
    let plan = drafts::plan(&s.lib, &set, &d).ok();
    let mut v = json!(d);
    v["duration_ms"] = json!(d.tracks.iter().filter(|t| t.keep).map(|t| t.duration_ms).sum::<i64>());
    v["recording"] = json!(crate::recorder::by_draft(d.id));
    v["target"] = json!(plan.map(|p| json!({ "music_dir": p.music_dir, "folder": p.folder, "files": p.files.iter().map(|f| &f.1).collect::<Vec<_>>(), "album_artist": p.album_artist, "compilation": p.compilation, "exists": p.exists })));
    Ok(v)
}

async fn list(State(s): State<AppState>) -> ApiResult<Value> {
    let s2 = s.clone();
    Ok(Json(
        blocking(move || {
            let list: Vec<Value> = s2
                .lib
                .drafts()?
                .into_iter()
                .map(|d| {
                    let mut v = json!(d);
                    v["duration_ms"] = json!(d.tracks.iter().filter(|t| t.keep).map(|t| t.duration_ms).sum::<i64>());
                    v["track_count"] = json!(d.tracks.len());
                    v["recording"] = json!(crate::recorder::by_draft(d.id));
                    v.as_object_mut().unwrap().remove("tracks");
                    v
                })
                .collect();
            Ok(json!({ "drafts": list, "staging": drafts::staging(), "free": drafts::free_bytes(&drafts::staging()) }))
        })
        .await?,
    ))
}

async fn one(State(s): State<AppState>, Path(id): Path<i64>) -> ApiResult<Value> {
    let s2 = s.clone();
    Ok(Json(blocking(move || shown(&s2, id)).await?))
}

async fn edit(State(s): State<AppState>, Path(id): Path<i64>, Json(e): Json<DraftEdit>) -> ApiResult<Value> {
    let s2 = s.clone();
    let v = blocking(move || {
        s2.lib.edit_draft(id, &e)?;
        shown(&s2, id)
    })
    .await?;
    changed(&s);
    Ok(Json(v))
}

async fn discard(State(s): State<AppState>, Path(id): Path<i64>) -> Result<StatusCode, ApiError> {
    let lib = s.lib.clone();
    if !blocking(move || drafts::discard(&lib, id)).await? {
        return Err(not_found("draft"));
    }
    changed(&s);
    Ok(StatusCode::NO_CONTENT)
}

async fn cover(State(s): State<AppState>, Path(id): Path<i64>) -> Result<Response, ApiError> {
    let lib = s.lib.clone();
    let (data, mime) = blocking(move || drafts::cover(&lib, id)).await?.ok_or_else(|| not_found("cover for this draft"))?;
    Ok(([(header::CONTENT_TYPE, mime), (header::CACHE_CONTROL, "no-cache".into())], data).into_response())
}

async fn cover_put(State(s): State<AppState>, Path(id): Path<i64>, body: axum::body::Bytes) -> ApiResult<Value> {
    let lib = s.lib.clone();
    let v = blocking(move || drafts::set_cover(&lib, id, &body)).await?;
    changed(&s);
    Ok(Json(json!({ "v": v })))
}

async fn cover_delete(State(s): State<AppState>, Path(id): Path<i64>) -> ApiResult<Value> {
    let lib = s.lib.clone();
    let v = blocking(move || drafts::remove_cover(&lib, id)).await?;
    changed(&s);
    Ok(Json(json!({ "v": v })))
}

#[derive(Deserialize)]
struct CoverSearch {
    artist: Option<String>,
    album: Option<String>,
    sources: Option<String>,
}

async fn cover_search(State(s): State<AppState>, Path(id): Path<i64>, Query(q): Query<CoverSearch>) -> ApiResult<Value> {
    let lib = s.lib.clone();
    let res = blocking(move || {
        let d = lib.draft(id)?.ok_or_else(|| anyhow::anyhow!("no such draft"))?;
        let artist = q.artist.unwrap_or_else(|| drafts::album_artist_of(&d).0);
        let album = q.album.unwrap_or(d.album);
        anyhow::ensure!(!(album.trim().is_empty() && artist.trim().is_empty()), "search for an artist or an album");
        let sources: Vec<String> = q.sources.as_deref().unwrap_or("").split(',').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect();
        let token = lib.discogs_token();
        Ok(crate::covers::search(artist.trim(), album.trim(), &sources, token.as_deref()))
    })
    .await?;
    let results: Vec<Value> = res
        .results
        .iter()
        .enumerate()
        .map(|(n, c)| {
            let mut v = json!(c);
            v["n"] = json!(n);
            v["thumb"] = json!(format!("/api/covers/search/{}/{n}/thumb", res.token));
            v
        })
        .collect();
    Ok(Json(json!({ "token": res.token, "results": results, "errors": res.errors })))
}

#[derive(Deserialize)]
struct CoverPick {
    token: String,
    n: usize,
}

async fn cover_pick(State(s): State<AppState>, Path(id): Path<i64>, Json(b): Json<CoverPick>) -> ApiResult<Value> {
    let lib = s.lib.clone();
    let v = blocking(move || {
        let c = crate::covers::candidate(&b.token, b.n).ok_or_else(|| anyhow::anyhow!("that search result has expired; search again"))?;
        let (data, _) = crate::covers::fetch_image(&c.full, crate::library::covers::MAX_COVER).map_err(|e| anyhow::anyhow!("couldn't download the cover from {}: {e:#}", c.source))?;
        drafts::set_cover(&lib, id, &data)
    })
    .await?;
    changed(&s);
    Ok(Json(json!({ "v": v })))
}

async fn audio(State(s): State<AppState>, Path((id, track)): Path<(i64, i64)>, req: axum::extract::Request) -> Result<Response, ApiError> {
    let lib = s.lib.clone();
    let path = blocking(move || {
        let d = lib.draft(id)?.ok_or_else(|| anyhow::anyhow!("no such draft"))?;
        let t = d.tracks.iter().find(|t| t.id == track).ok_or_else(|| anyhow::anyhow!("no such track"))?;
        Ok(drafts::draft_dir(id).join(&t.file))
    })
    .await?;
    let res = tower_http::services::ServeFile::new_with_mime(path, &"audio/flac".parse().unwrap()).try_call(req).await.map_err(|e| ApiError(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    Ok(res.map(axum::body::Body::new).into_response())
}

#[derive(Deserialize)]
struct Release {
    release: String,
    #[serde(default)]
    disc: Option<i64>,
}

async fn musicbrainz(State(s): State<AppState>, Path(id): Path<i64>, Json(b): Json<Release>) -> ApiResult<Value> {
    let s2 = s.clone();
    let v = blocking(move || {
        let n = drafts::apply_release(&s2.lib, id, &b.release, b.disc)?;
        let mut v = shown(&s2, id)?;
        v["matched"] = json!(n);
        Ok(v)
    })
    .await?;
    changed(&s);
    Ok(Json(v))
}

#[derive(Deserialize, Default)]
struct ImportBody {
    conflict: Option<Conflict>,
}

async fn import(State(s): State<AppState>, axum::Extension(who): axum::Extension<Who>, Path(id): Path<i64>, body: Option<Json<ImportBody>>) -> Result<Response, ApiError> {
    let conflict = body.map(|b| b.0).unwrap_or_default().conflict;
    let by = match &who {
        Who::User { user, .. } => Some((user.id, user.name.clone())),
        _ => None,
    };
    let (lib, settings) = (s.lib.clone(), s.zones.settings().clone());
    // plugins (phase 5): each may change the draft's metadata, or stop the import
    if crate::hooks::has("import") {
        let lib = lib.clone();
        let vetoed = tokio::task::spawn_blocking(move || -> anyhow::Result<Option<String>> {
            for p in crate::hooks::plugins_with("import") {
                let Some(draft) = lib.draft(id)? else { return Ok(None) };
                let Some(answer) = crate::hooks::call(&p, "import", &json!({ "draft": draft })) else { continue };
                if let Some(why) = crate::hooks::veto(&p, &answer) {
                    return Ok(Some(why));
                }
                if answer.is_object() {
                    match serde_json::from_value::<crate::library::drafts::DraftEdit>(answer) {
                        Ok(edit) => lib.edit_draft(id, &edit)?,
                        Err(e) => tracing::info!("plugin {p}: its import answer isn't a draft edit: {e}"),
                    }
                }
            }
            Ok(None)
        })
        .await
        .map_err(|e| ApiError(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))??;
        if let Some(why) = vetoed {
            return Err(ApiError(StatusCode::CONFLICT, why));
        }
    }
    let r = tokio::task::spawn_blocking(move || drafts::import(&lib, &settings, id, conflict, by)).await.map_err(|e| ApiError(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    match r {
        Ok(done) => {
            changed(&s);
            crate::api::start_scan(&s);
            Ok(Json(json!(done)).into_response())
        }
        Err(ImportError::FolderExists(folder)) => Ok((StatusCode::CONFLICT, Json(json!({ "error": format!("the folder {folder} already exists"), "folder": folder }))).into_response()),
        Err(ImportError::Other(e)) => Err(e.into()),
    }
}

async fn settings_get(State(s): State<AppState>) -> ApiResult<Value> {
    let set = drafts::import_settings(s.zones.settings());
    Ok(Json(json!({
        "music_dir": drafts::music_dir(&s.lib, &set).ok(),
        "settings": set,
        "default_pattern": drafts::DEFAULT_PATTERN,
        "music_dirs": s.lib.music_dirs(),
        "staging": drafts::staging(),
        "free": drafts::free_bytes(&drafts::staging()),
    })))
}

async fn settings_put(State(s): State<AppState>, Json(b): Json<drafts::ImportSettings>) -> ApiResult<Value> {
    let (settings, lib) = (s.zones.settings().clone(), s.lib.clone());
    let set = blocking(move || drafts::set_import_settings(&settings, &lib, b)).await?;
    Ok(Json(json!(set)))
}

async fn record_start(axum::Extension(who): axum::Extension<Who>, Path(id): Path<String>) -> ApiResult<Value> {
    let owner = match &who {
        Who::User { user, .. } => Some(user.id),
        _ => None,
    };
    let draft = blocking(move || crate::recorder::start(&id, owner)).await?;
    Ok(Json(json!({ "draft_id": draft })))
}

async fn record_stop(Path(id): Path<String>) -> ApiResult<Value> {
    let draft = blocking(move || crate::recorder::stop(&id)).await?;
    Ok(Json(json!({ "draft_id": draft })))
}

async fn recordings() -> ApiResult<Value> {
    Ok(Json(json!(crate::recorder::all())))
}

async fn rec_settings_get(State(s): State<AppState>) -> ApiResult<Value> {
    Ok(Json(json!(crate::recorder::settings(s.zones.settings()))))
}

async fn rec_settings_put(State(s): State<AppState>, Json(b): Json<crate::recorder::RecSettings>) -> ApiResult<Value> {
    let settings = s.zones.settings().clone();
    Ok(Json(json!(blocking(move || crate::recorder::set_settings(&settings, b)).await?)))
}

#[derive(Deserialize)]
struct WaveQuery {
    from: Option<u64>,
    to: Option<u64>,
    n: Option<usize>,
}

async fn waveform(State(s): State<AppState>, Path(id): Path<i64>, Query(q): Query<WaveQuery>) -> ApiResult<Value> {
    let lib = s.lib.clone();
    Ok(Json(json!(
        blocking(move || {
            let d = lib.draft(id)?.ok_or_else(|| anyhow::anyhow!("no such draft"))?;
            drafts::waveform(&d, q.from, q.to, q.n.unwrap_or(1200))
        })
        .await?
    )))
}

#[derive(Deserialize)]
struct PartsBody {
    parts: Vec<drafts::PartEdit>,
}

async fn parts_put(State(s): State<AppState>, Path(id): Path<i64>, Json(b): Json<PartsBody>) -> ApiResult<Value> {
    let s2 = s.clone();
    let v = blocking(move || {
        drafts::set_parts(&s2.lib, id, &b.parts)?;
        shown(&s2, id)
    })
    .await?;
    changed(&s);
    Ok(Json(v))
}

/// Cut a recording again whose cut failed (in the background; the draft shows "cutting").
async fn recut(State(s): State<AppState>, Path(id): Path<i64>) -> ApiResult<Value> {
    let s2 = s.clone();
    let v = blocking(move || {
        crate::recorder::recut(id)?;
        shown(&s2, id)
    })
    .await?;
    changed(&s);
    Ok(Json(v))
}

#[derive(Deserialize)]
struct TrimQuery {
    pad_ms: Option<u64>,
}

async fn trim(State(s): State<AppState>, Path(id): Path<i64>, Query(q): Query<TrimQuery>) -> ApiResult<Value> {
    let lib = s.lib.clone();
    Ok(Json(json!({ "parts": blocking(move || {
        let d = lib.draft(id)?.ok_or_else(|| anyhow::anyhow!("no such draft"))?;
        drafts::trimmed(&lib, &d, q.pad_ms.unwrap_or(200).min(5000))
    }).await? })))
}

async fn session_audio(State(s): State<AppState>, Path(id): Path<i64>, req: axum::extract::Request) -> Result<Response, ApiError> {
    let lib = s.lib.clone();
    let path = blocking(move || {
        let d = lib.draft(id)?.ok_or_else(|| anyhow::anyhow!("no such draft"))?;
        drafts::session_path(&d).ok_or_else(|| anyhow::anyhow!("no such recording for this draft"))
    })
    .await?;
    let res = tower_http::services::ServeFile::new_with_mime(path, &"audio/flac".parse().unwrap()).try_call(req).await.map_err(|e| ApiError(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    Ok(res.map(axum::body::Body::new).into_response())
}

#[derive(Deserialize)]
struct PlayBody {
    zone: String,
    /// The track to start with (the first kept one when absent).
    track: Option<i64>,
    #[serde(default)]
    position_ms: u64,
}

/// Preview a draft in a zone: its kept tracks, from a track and position. Not listening history.
async fn play(State(s): State<AppState>, axum::Extension(who): axum::Extension<Who>, Path(id): Path<i64>, Json(b): Json<PlayBody>) -> Result<StatusCode, ApiError> {
    crate::api::may_play(&s, &who, &b.zone, true)?;
    let lib = s.lib.clone();
    let d = blocking(move || lib.draft(id)?.ok_or_else(|| anyhow::anyhow!("no such draft"))).await?;
    let dir = drafts::draft_dir(id);
    let (album_artist, _) = drafts::album_artist_of(&d);
    let kept: Vec<_> = d.tracks.iter().filter(|t| t.keep || Some(t.id) == b.track).collect();
    let start = b.track.and_then(|t| kept.iter().position(|x| x.id == t)).unwrap_or(0);
    let items: Vec<crate::zone::QueueItem> = kept
        .iter()
        .map(|t| crate::zone::QueueItem {
            track_id: 0,
            title: if t.title.trim().is_empty() { format!("Track {}", t.number.unwrap_or(t.pos + 1)) } else { t.title.clone() },
            artist: if t.artist.trim().is_empty() { album_artist.clone() } else { t.artist.clone() },
            album: if d.album.trim().is_empty() { "Review".into() } else { d.album.clone() },
            album_id: 0,
            duration_ms: t.duration_ms,
            path: dir.join(&t.file),
            art_url: d.cover.then(|| format!("/api/drafts/{id}/cover?v={}", d.cover_v)),
            source: Some("draft".into()),
            stream_url: None,
            replaygain: None,
            rg_measured: false,
            uid: 0,
            added_by: None,
            added_by_name: None,
            added_at: None,
            uri: None,
            no_history: false,
        })
        .collect();
    if items.is_empty() {
        return Err(ApiError(StatusCode::BAD_REQUEST, "no tracks to play".into()));
    }
    let mut items = items;
    crate::api::added_by(&mut items, &who);
    s.zones.send(&b.zone, crate::zone::Cmd::SetQueue { items, start, position_ms: b.position_ms, play: true })?;
    Ok(StatusCode::ACCEPTED)
}

async fn rips() -> ApiResult<Value> {
    let tools = blocking(|| Ok(crate::ripper::tools_available())).await?;
    Ok(Json(json!({ "drives": crate::ripper::list(), "tools": tools })))
}

async fn rip_start(Path(id): Path<String>) -> Result<StatusCode, ApiError> {
    blocking(move || crate::ripper::rip(&id)).await?;
    Ok(StatusCode::ACCEPTED)
}

async fn rip_cancel(Path(id): Path<String>) -> Result<StatusCode, ApiError> {
    blocking(move || crate::ripper::cancel(&id)).await?;
    Ok(StatusCode::ACCEPTED)
}

async fn rip_eject(Path(id): Path<String>) -> Result<StatusCode, ApiError> {
    blocking(move || crate::ripper::eject_drive(&id)).await?;
    Ok(StatusCode::ACCEPTED)
}

async fn rip_settings_get(State(s): State<AppState>) -> ApiResult<Value> {
    Ok(Json(json!(crate::ripper::settings(s.zones.settings()))))
}

async fn rip_settings_put(State(s): State<AppState>, Json(b): Json<crate::ripper::RipSettings>) -> ApiResult<Value> {
    let settings = s.zones.settings().clone();
    let r = blocking(move || crate::ripper::set_settings(&settings, b)).await?;
    let _ = s.events.send(Event::RipsChanged);
    Ok(Json(json!(r)))
}

async fn test_draft(State(s): State<AppState>, axum::Extension(who): axum::Extension<Who>, Json(b): Json<drafts::TestDraft>) -> ApiResult<Value> {
    let s2 = s.clone();
    let owner = match &who {
        Who::User { user, .. } => Some(user.id),
        _ => None,
    };
    let v = blocking(move || {
        let id = drafts::make_test_draft(&s2.lib, b)?;
        if owner.is_some() {
            s2.lib.set_draft_owner(id, owner)?;
        }
        shown(&s2, id)
    })
    .await?;
    changed(&s);
    Ok(Json(v))
}
