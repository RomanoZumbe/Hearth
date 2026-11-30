//! First-run setup and the music folders (release plan, phase 2).
//!
//! - **The setup wizard** in the web app shows on a fresh server: no setup finished yet and an
//!   empty library. `GET /api/setup/state` says what is done; `POST /api/setup/done` (or a
//!   library with tracks) ends it. The admin account itself is `POST /api/setup` (`crate::auth`).
//! - **Music folders** come from the config file or `HEARTH_MUSIC` (fixed) plus the ones added in
//!   the web app, kept in the settings table (`music_dirs_added`). `GET/PUT/DELETE
//!   /api/library/folders`; adding or removing one starts a scan.
//! - **The folder browser** (`GET /api/library/browse?path=`) lists only directory names below
//!   the allowed roots (`HEARTH_BROWSE_ROOTS`, `:`-separated, default `/`; the Docker image says
//!   `/music`), never file contents, and only for admins. Pseudo file systems (`/proc`, `/sys`,
//!   `/dev`, `/run`) and hidden folders are left out.
//! - **The server's name** can be set in the wizard (`PUT /api/setup/name`, the settings table
//!   `server_name`); it applies from the next start (network announcements use it).

use std::path::{Component, Path, PathBuf};

use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::routing::{get, post, put};
use axum::{Extension, Json, Router};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::api::{ApiError, ApiResult, AppState};
use crate::auth::Who;
use crate::settings::Settings;

const ADDED_KEY: &str = "music_dirs_added";
const DONE_KEY: &str = "setup_done";
const NAME_KEY: &str = "server_name";

/// The music folders added in the web app.
pub fn added_dirs(settings: &Settings) -> Vec<PathBuf> {
    settings.kv(ADDED_KEY).and_then(|j| serde_json::from_str::<Vec<PathBuf>>(&j).ok()).unwrap_or_default()
}

fn save_added(s: &AppState, dirs: &[PathBuf]) -> Result<(), ApiError> {
    s.zones.settings().set_kv(ADDED_KEY, &serde_json::to_string(dirs).unwrap_or_else(|_| "[]".into()))?;
    s.lib.set_added_dirs(dirs.to_vec());
    Ok(())
}

static CONFIGURED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();

/// A config file that names music folders: such a server was set up by hand and needs no
/// wizard (existing installs, test servers).
pub fn set_configured(yes: bool) {
    let _ = CONFIGURED.set(yes);
}

/// Whether first-run setup is over: finished or skipped in the wizard, a config file with music
/// folders, or a library with music.
pub fn done(s: &AppState) -> bool {
    CONFIGURED.get().copied().unwrap_or(false) || s.zones.settings().kv(DONE_KEY).as_deref() == Some("1") || s.lib.stats().map(|st| st.tracks > 0).unwrap_or(false)
}

/// Scan now, or right after the scan that's running (it may have started before the change).
fn scan_soon(s: &AppState) -> bool {
    if crate::api::start_scan(s) {
        return true;
    }
    let s = s.clone();
    tokio::spawn(async move {
        while s.scanning.load(std::sync::atomic::Ordering::Relaxed) {
            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        }
        crate::api::start_scan(&s);
    });
    true
}

fn admin(who: &Who) -> Result<(), ApiError> {
    if who.is_admin() { Ok(()) } else { Err(ApiError(StatusCode::FORBIDDEN, "only admins can do that".into())) }
}
fn bad(msg: impl Into<String>) -> ApiError {
    ApiError(StatusCode::BAD_REQUEST, msg.into())
}

pub fn routes(r: Router<AppState>) -> Router<AppState> {
    r.route("/api/setup/state", get(state))
        .route("/api/setup/done", post(finish))
        .route("/api/setup/name", put(set_name))
        .route("/api/library/folders", get(folders).put(add_folder).delete(remove_folder))
        .route("/api/library/browse", get(browse))
}

async fn state(State(s): State<AppState>, Extension(who): Extension<Who>) -> ApiResult<Value> {
    let st = s.lib.stats()?;
    Ok(Json(json!({
        "done": done(&s),
        "admin": who.is_admin(),
        "users": crate::users::any(s.zones.settings()),
        "music_dirs": s.lib.music_dirs().len(),
        "tracks": st.tracks,
        "name": s.zones.settings().kv(NAME_KEY).unwrap_or_else(|| s.server_name.clone()),
        "https_port": s.https_port,
    })))
}

async fn finish(State(s): State<AppState>, Extension(who): Extension<Who>) -> ApiResult<Value> {
    admin(&who)?;
    s.zones.settings().set_kv(DONE_KEY, "1")?;
    Ok(Json(json!({ "done": true })))
}

#[derive(Deserialize)]
struct NameBody {
    name: String,
}

async fn set_name(State(s): State<AppState>, Extension(who): Extension<Who>, Json(b): Json<NameBody>) -> ApiResult<Value> {
    admin(&who)?;
    let name = b.name.trim();
    if name.is_empty() || name.chars().count() > 60 || name.chars().any(char::is_control) {
        return Err(bad("a name of 1 to 60 characters"));
    }
    s.zones.settings().set_kv(NAME_KEY, name)?;
    Ok(Json(json!({ "name": name, "applies": "from the next start" })))
}

fn folder_json(p: &Path, source: &str) -> Value {
    let readable = std::fs::read_dir(p).is_ok();
    json!({ "path": p.to_string_lossy(), "source": source, "readable": readable })
}

async fn folders(State(s): State<AppState>, Extension(who): Extension<Who>) -> ApiResult<Value> {
    admin(&who)?;
    let config = s.lib.config_dirs().to_vec();
    let mut list: Vec<Value> = config.iter().map(|p| folder_json(p, "config")).collect();
    list.extend(s.lib.added_dirs().iter().filter(|p| !config.contains(p)).map(|p| folder_json(p, "added")));
    Ok(Json(json!({ "folders": list, "roots": browse_roots().iter().map(|r| r.to_string_lossy()).collect::<Vec<_>>() })))
}

#[derive(Deserialize)]
struct FolderBody {
    path: String,
}

/// An absolute, existing directory below the allowed roots, without `..` tricks.
fn checked_dir(raw: &str) -> Result<PathBuf, ApiError> {
    let p = Path::new(raw.trim());
    if !p.is_absolute() {
        return Err(bad("an absolute folder path, e.g. /music or D:\\Music"));
    }
    let real = crate::config::canonical(p).map_err(|_| bad("that folder doesn't exist"))?;
    if !real.is_dir() {
        return Err(bad("that isn't a folder"));
    }
    if !allowed(&real) {
        return Err(ApiError(StatusCode::FORBIDDEN, "that folder is outside what Hearth may browse".into()));
    }
    Ok(real)
}

async fn add_folder(State(s): State<AppState>, Extension(who): Extension<Who>, Json(b): Json<FolderBody>) -> ApiResult<Value> {
    admin(&who)?;
    let dir = checked_dir(&b.path)?;
    let mut added = s.lib.added_dirs();
    if s.lib.music_dirs().iter().any(|d| crate::config::same_path(d, &dir)) {
        return Ok(Json(json!({ "added": false, "path": dir.to_string_lossy(), "scan": false })));
    }
    added.push(dir.clone());
    save_added(&s, &added)?;
    tracing::info!("music folder added: {}", dir.display());
    let scan = scan_soon(&s);
    Ok(Json(json!({ "added": true, "path": dir.to_string_lossy(), "scan": scan })))
}

async fn remove_folder(State(s): State<AppState>, Extension(who): Extension<Who>, Json(b): Json<FolderBody>) -> ApiResult<Value> {
    admin(&who)?;
    let p = PathBuf::from(b.path.trim());
    if s.lib.config_dirs().contains(&p) {
        return Err(ApiError(StatusCode::CONFLICT, "that folder comes from the config file or HEARTH_MUSIC; change it there".into()));
    }
    let mut added = s.lib.added_dirs();
    let before = added.len();
    added.retain(|d| d != &p);
    if added.len() == before {
        return Err(ApiError(StatusCode::NOT_FOUND, "no such music folder".into()));
    }
    save_added(&s, &added)?;
    tracing::info!("music folder removed: {}", p.display());
    let scan = scan_soon(&s);
    Ok(Json(json!({ "removed": true, "scan": scan })))
}

/// The folders the browser may show (`HEARTH_BROWSE_ROOTS`, separated like PATH; default:
/// the system's, `/` on Linux, the drives on Windows).
fn browse_roots() -> Vec<PathBuf> {
    let roots = match std::env::var("HEARTH_BROWSE_ROOTS").ok().filter(|v| !v.trim().is_empty()) {
        Some(raw) => crate::config::path_list(&raw),
        None => hearth_core::platform::current().system.browse_roots(),
    };
    roots.iter().filter_map(|r| crate::config::canonical(r).ok()).collect()
}

fn allowed(real: &Path) -> bool {
    browse_roots().iter().any(|r| real.starts_with(r)) && !hearth_core::platform::current().system.hidden_folders().iter().any(|h| real.starts_with(h))
}

#[derive(Deserialize)]
struct BrowseQuery {
    path: Option<String>,
}

async fn browse(Extension(who): Extension<Who>, Query(q): Query<BrowseQuery>) -> ApiResult<Value> {
    admin(&who)?;
    let roots = browse_roots();
    let Some(raw) = q.path.filter(|p| !p.trim().is_empty()) else {
        // the starting points: the roots themselves
        return Ok(Json(json!({ "path": null, "parent": null, "dirs": roots.iter().map(|r| json!({ "name": r.to_string_lossy(), "path": r.to_string_lossy() })).collect::<Vec<_>>() })));
    };
    if Path::new(&raw).components().any(|c| matches!(c, Component::ParentDir)) {
        return Err(bad("no .. in the path"));
    }
    let dir = checked_dir(&raw)?;
    let mut dirs: Vec<(String, PathBuf)> = std::fs::read_dir(&dir)
        .map_err(|e| bad(format!("can't read that folder: {e}")))?
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().map(|t| t.is_dir() || t.is_symlink()).unwrap_or(false))
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let path = e.path();
            (!name.starts_with('.') && path.is_dir() && crate::config::canonical(&path).map(|r| allowed(&r)).unwrap_or(false)).then_some((name, path))
        })
        .collect();
    dirs.sort_by(|a, b| a.0.to_lowercase().cmp(&b.0.to_lowercase()));
    dirs.truncate(500);
    let parent = dir.parent().filter(|p| allowed(p)).map(|p| p.to_string_lossy().into_owned());
    Ok(Json(json!({
        "path": dir.to_string_lossy(),
        "parent": parent,
        "dirs": dirs.iter().map(|(n, p)| json!({ "name": n, "path": p.to_string_lossy() })).collect::<Vec<_>>(),
    })))
}
