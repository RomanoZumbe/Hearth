//! Routes for Settings → Streaming and radio → Spotify and the account login.
//!
//! - `GET /api/spotify`: the account (no tokens) and where logins are sent back to.
//! - `PUT /api/spotify`: the client ID of your Spotify developer app (admins).
//! - `GET /api/spotify/login?origin=…`: starts a login (admins); sends the browser to Spotify.
//! - `GET /api/spotify/callback`: Spotify sends the browser back here. Open to everyone, because
//!   the session cookie isn't sent on a navigation coming from another site: the one-time
//!   `state` of the login is what is checked.
//! - `DELETE /api/spotify/account`: log out of Spotify.
//! - `PUT /api/spotify/devices`: which speakers appear in the Spotify app, and their names.
//! - `GET /api/spotify/devices/{id}/socket?key=…`: the WebSocket of a device's player page
//!   (`web/spotify/player.html`) in its hidden browser. Open to everyone, checked by the
//!   device's secret key: the page gets the account's access tokens through it, reports what
//!   plays and the SDK's volume, and gets Hearth's commands.
//! - `PUT /api/spotify/options`: playback options (`volume_follows`, `allow_recording`, `listener`); the
//!   fields given change, the others stay.
//! - `POST /api/zones/{id}/spotify/play`: play a Spotify album, playlist, artist or track on
//!   the zone's Spotify device (`{kind, id, start}`).
//! - `POST /api/zones/{id}/spotify/transfer`: move what Spotify plays elsewhere to the zone.
//! - `GET /api/spotify/library`: the account's playlists and saved albums.
//! - `GET /api/spotify/playlists/{id}`: a playlist and its tracks.

use axum::Json;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::api::{ApiError, ApiResult, AppState, blocking};
use crate::auth::Who;

/// Where the browser goes after a login (successful or not): the settings page reads the
/// result from `GET /api/spotify`.
const BACK: &str = "/#/settings/streaming";

fn may_configure(s: &AppState, who: &Who) -> Result<(), ApiError> {
    if crate::permissions::allowed(s.zones.settings(), who, crate::permissions::Cap::Settings) {
        Ok(())
    } else {
        Err(ApiError(StatusCode::FORBIDDEN, crate::permissions::refusal(crate::permissions::Cap::Settings)))
    }
}

fn redirect(to: &str) -> Response {
    (StatusCode::FOUND, [(header::LOCATION, to.to_string()), (header::CACHE_CONTROL, "no-store".to_string())]).into_response()
}

pub async fn status(State(s): State<AppState>) -> ApiResult<Value> {
    let st = s.spotify.account.status();
    let missing = if st.connected { crate::spotify::account::missing_scopes(&st.scopes) } else { Vec::new() };
    Ok(Json(json!({
        "account": st,
        // permissions added since the login (log in again for them)
        "missing_scopes": missing,
        // the page builds the address to register in the Spotify app from its own origin;
        // this tells it whether an https address exists to switch to
        "https_port": s.https_port,
        "devices": s.spotify.devices.statuses(),
        "max_devices": crate::spotify::devices::MAX_DEVICES,
        "options": crate::spotify::playback::options(s.zones.settings()),
    })))
}

pub async fn set_options(State(s): State<AppState>, axum::Extension(who): axum::Extension<Who>, Json(patch): Json<Value>) -> ApiResult<Value> {
    may_configure(&s, &who)?;
    let Value::Object(patch) = patch else { return Err(ApiError(StatusCode::BAD_REQUEST, "expected an object of options".into())) };
    let mut merged = serde_json::to_value(crate::spotify::playback::options(s.zones.settings())).unwrap_or_default();
    if let Value::Object(m) = &mut merged {
        m.extend(patch);
    }
    let o: crate::spotify::playback::Options = serde_json::from_value(merged).map_err(|e| ApiError(StatusCode::BAD_REQUEST, format!("options: {e}")))?;
    let owner = match o.listener {
        Some(id) => Some(crate::users::get(s.zones.settings(), id)?.ok_or_else(|| ApiError(StatusCode::BAD_REQUEST, format!("listener: no user {id}")))?),
        None => None,
    };
    crate::spotify::playback::set_options(s.zones.settings(), &o)?;
    if let Some(u) = owner {
        // Spotify's earlier plays (no one's so far) become theirs too
        let lib = s.lib.clone();
        let n = blocking(move || lib.heard_assign("spotify", u.id, &u.name)).await?;
        if n > 0 {
            let _ = s.events.send(crate::events::Event::PlaysChanged);
        }
    }
    crate::capture::notify();
    Ok(Json(json!({ "options": o })))
}

/// The zone's Spotify device, ready in the Spotify app (its Spotify id), or why not.
fn device_for(s: &AppState, zone: &str) -> Result<(std::sync::Arc<crate::spotify::devices::Device>, String), ApiError> {
    if !s.spotify.account.connected() {
        return Err(ApiError(StatusCode::CONFLICT, "Spotify isn't connected (Settings → Streaming and radio → Spotify)".into()));
    }
    let dev = s
        .spotify
        .devices
        .for_zone(zone)
        .ok_or_else(|| ApiError(StatusCode::CONFLICT, "this zone has no Spotify device: add one for its speaker in Settings → Streaming and radio → Spotify".into()))?;
    let sid = dev.status().spotify_id.ok_or_else(|| ApiError(StatusCode::CONFLICT, format!("{} isn't ready in Spotify yet", dev.conf.name)))?;
    Ok((dev, sid))
}

#[derive(Deserialize)]
pub struct PlayBody {
    kind: String,
    id: String,
    #[serde(default)]
    start: usize,
}

pub async fn zone_play(State(s): State<AppState>, Path(zone): Path<String>, axum::Extension(who): axum::Extension<Who>, Json(b): Json<PlayBody>) -> Result<StatusCode, ApiError> {
    crate::api::may_play(&s, &who, &zone, true)?;
    crate::zonelimits::require_play(&s, &who, &zone)?;
    let body = crate::spotify::webapi::play_body(&b.kind, &b.id, b.start).map_err(|e| ApiError(StatusCode::BAD_REQUEST, format!("{e:#}")))?;
    let (dev, sid) = device_for(&s, &zone)?;
    let account = s.spotify.account.clone();
    let d = dev.clone();
    blocking(move || d.call(&sid, |sid| crate::spotify::webapi::play(&account, sid, &body))).await?;
    s.spotify.devices.started_from_hearth(&dev);
    Ok(StatusCode::ACCEPTED)
}

pub async fn zone_transfer(State(s): State<AppState>, Path(zone): Path<String>, axum::Extension(who): axum::Extension<Who>) -> Result<StatusCode, ApiError> {
    crate::api::may_play(&s, &who, &zone, true)?;
    crate::zonelimits::require_play(&s, &who, &zone)?;
    let (dev, sid) = device_for(&s, &zone)?;
    let account = s.spotify.account.clone();
    let d = dev.clone();
    blocking(move || d.call(&sid, |sid| crate::spotify::webapi::transfer(&account, sid))).await?;
    s.spotify.devices.started_from_hearth(&dev);
    Ok(StatusCode::ACCEPTED)
}

pub async fn library(State(s): State<AppState>) -> ApiResult<Value> {
    if !s.spotify.account.connected() {
        return Err(ApiError(StatusCode::CONFLICT, "Spotify isn't connected".into()));
    }
    let account = s.spotify.account.clone();
    let (playlists, albums) = blocking(move || Ok((crate::spotify::webapi::playlists(&account)?, crate::spotify::webapi::saved_albums(&account)?))).await?;
    Ok(Json(json!({ "playlists": playlists, "albums": albums })))
}

pub async fn playlist(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult<Value> {
    let account = s.spotify.account.clone();
    let (playlist, tracks) = blocking(move || crate::spotify::webapi::playlist(&account, &id)).await?;
    Ok(Json(json!({ "playlist": playlist, "tracks": tracks })))
}

pub async fn set_devices(State(s): State<AppState>, Json(list): Json<Vec<crate::spotify::devices::DeviceConf>>) -> ApiResult<Value> {
    s.spotify.devices.set_confs(list)?;
    Ok(Json(json!({ "devices": s.spotify.devices.statuses() })))
}

#[derive(Deserialize)]
pub struct SocketQuery {
    #[serde(default)]
    key: String,
}

/// Compare secrets without stopping at the first difference.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

pub async fn socket(State(s): State<AppState>, Path(id): Path<String>, Query(q): Query<SocketQuery>, upgrade: WebSocketUpgrade) -> Response {
    let Some(dev) = s.spotify.devices.get(&id).filter(|d| same(&d.key, &q.key)) else {
        return ApiError(StatusCode::FORBIDDEN, "not this device's page".into()).into_response();
    };
    let account = s.spotify.account.clone();
    let devices = s.spotify.devices.clone();
    upgrade.on_upgrade(move |ws| page_session(ws, dev, account, devices))
}

/// The SDK's script (`HEARTH_SPOTIFY_SDK` for tests).
fn sdk_url() -> String {
    std::env::var("HEARTH_SPOTIFY_SDK").unwrap_or_else(|_| "https://sdk.scdn.co/spotify-player.js".into())
}

async fn token_message(account: &std::sync::Arc<crate::spotify::account::Account>) -> Value {
    let a = account.clone();
    match blocking(move || a.access_token(false)).await {
        Ok(token) => json!({ "type": "token", "token": token, "expires_in": account.access_expires_in() }),
        Err(e) => json!({ "type": "token_error", "error": e.1 }),
    }
}

/// One player page: it says when the SDK made the device (or lost it) and asks for tokens;
/// Hearth answers and sends its commands.
async fn page_session(
    mut ws: WebSocket,
    dev: std::sync::Arc<crate::spotify::devices::Device>,
    account: std::sync::Arc<crate::spotify::account::Account>,
    devices: std::sync::Arc<crate::spotify::devices::Devices>,
) {
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<String>();
    let ticket = dev.page_connected(tx.clone());
    let mut init = token_message(&account).await;
    init["type"] = json!("init");
    init["name"] = json!(dev.conf.name);
    init["sdk"] = json!(sdk_url());
    if ws.send(Message::Text(init.to_string().into())).await.is_err() {
        dev.page_gone(ticket);
        return;
    }
    loop {
        tokio::select! {
            out = rx.recv() => match out {
                Some(text) => if ws.send(Message::Text(text.into())).await.is_err() { break },
                None => break,
            },
            msg = ws.recv() => {
                let Some(Ok(msg)) = msg else { break };
                let Message::Text(text) = msg else { continue };
                let Ok(v) = serde_json::from_str::<Value>(&text) else { continue };
                match v["type"].as_str().unwrap_or("") {
                    "token" => {
                        let (acc, tx) = (account.clone(), tx.clone());
                        tokio::spawn(async move { let _ = tx.send(token_message(&acc).await.to_string()); });
                    }
                    "ready" => dev.sdk_ready(v["device_id"].as_str().map(str::to_string)),
                    "not_ready" => dev.sdk_ready(None),
                    "error" => dev.sdk_error(v["kind"].as_str().unwrap_or(""), v["message"].as_str().unwrap_or("")),
                    "state" => {
                        let st = serde_json::from_value::<crate::spotify::playback::PageState>(v["state"].clone()).ok();
                        let (d, dv) = (devices.clone(), dev.clone());
                        // zone commands may wait on a zone's thread: not on this socket's task
                        tokio::task::spawn_blocking(move || d.on_state(&dv, st));
                    }
                    "volume" => {
                        if let Some(x) = v["value"].as_f64() {
                            let (d, dv) = (devices.clone(), dev.clone());
                            tokio::task::spawn_blocking(move || d.on_volume(&dv, x as f32));
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    dev.page_gone(ticket);
}

#[derive(Deserialize)]
pub struct ClientBody {
    client_id: String,
}

pub async fn set_client(State(s): State<AppState>, Json(b): Json<ClientBody>) -> ApiResult<Value> {
    s.spotify.account.set_client_id(&b.client_id)?;
    // another app means no login: devices stop
    s.spotify.devices.reconcile();
    Ok(Json(json!({ "account": s.spotify.account.status() })))
}

pub async fn disconnect(State(s): State<AppState>) -> Result<StatusCode, ApiError> {
    s.spotify.account.disconnect()?;
    s.spotify.devices.reconcile();
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
pub struct LoginQuery {
    origin: String,
}

pub async fn login(State(s): State<AppState>, axum::Extension(who): axum::Extension<Who>, headers: HeaderMap, Query(q): Query<LoginQuery>) -> Response {
    if let Err(e) = may_configure(&s, &who) {
        return e.into_response();
    }
    // whoever connects the account is whose listening its plays are, unless someone was chosen
    if let Who::User { user, .. } = &who {
        let mut o = crate::spotify::playback::options(s.zones.settings());
        if o.listener.is_none() {
            o.listener = Some(user.id);
            let _ = crate::spotify::playback::set_options(s.zones.settings(), &o);
        }
    }
    let host = headers.get(header::HOST).and_then(|v| v.to_str().ok()).unwrap_or("");
    let r = crate::spotify::account::redirect_for(&q.origin, host).and_then(|uri| s.spotify.account.begin_login(&uri));
    match r {
        Ok(url) => redirect(&url),
        Err(e) => ApiError(StatusCode::BAD_REQUEST, format!("{e:#}")).into_response(),
    }
}

#[derive(Deserialize)]
pub struct CallbackQuery {
    #[serde(default)]
    state: String,
    code: Option<String>,
    error: Option<String>,
}

pub async fn callback(State(s): State<AppState>, Query(q): Query<CallbackQuery>) -> Response {
    let account = s.spotify.account.clone();
    let r = blocking(move || account.finish_login(&q.state, q.code.as_deref(), q.error.as_deref())).await;
    if let Err(e) = r {
        tracing::warn!("Spotify login failed: {}", e.1);
    }
    s.spotify.devices.reconcile();
    redirect(BACK)
}

/// What the account may do: each Web API call the library and queue need, tried read-only with
/// the account's token, and the permissions it was granted (admins; nothing is changed).
pub async fn check(State(s): State<AppState>, axum::Extension(who): axum::Extension<Who>) -> ApiResult<Value> {
    if !who.is_admin() {
        return Err(ApiError(StatusCode::FORBIDDEN, "only admins can do that".into()));
    }
    if !s.spotify.account.connected() {
        return Err(ApiError(StatusCode::CONFLICT, "Spotify isn't connected".into()));
    }
    let account = s.spotify.account.clone();
    let granted = account.status().scopes;
    let probes = blocking(move || Ok(crate::spotify::webapi::check(&account))).await?;
    for p in &probes {
        tracing::info!("spotify check: {} {} → {}", p.name, p.path, p.result);
    }
    Ok(Json(json!({ "granted": granted, "missing_scopes": crate::spotify::account::missing_scopes(&granted), "checks": probes })))
}

/// The account's library as mirrored for the library pages (saved albums, followed artists,
/// playlists) and how the sync is doing. Empty when Spotify isn't connected.
pub async fn saved(State(s): State<AppState>) -> ApiResult<Value> {
    let lib = s.lib.clone();
    blocking(move || crate::spotify::library::get(&lib)).await.map(Json)
}

/// Sync now (Settings → Streaming and radio → Spotify).
pub async fn sync(State(s): State<AppState>) -> Result<StatusCode, ApiError> {
    if !s.spotify.account.connected() {
        return Err(ApiError(StatusCode::CONFLICT, "Spotify isn't connected".into()));
    }
    crate::spotify::library::wake();
    Ok(StatusCode::ACCEPTED)
}
