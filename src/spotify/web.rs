//! Routes for Settings → Streaming → Spotify and the account login.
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
//!   device's secret key: the page gets the account's access tokens through it.

use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::api::{blocking, ApiError, ApiResult, AppState};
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
    Ok(Json(json!({
        "account": st,
        // the page builds the address to register in the Spotify app from its own origin;
        // this tells it whether an https address exists to switch to
        "https_port": s.https_port,
        "devices": s.spotify.devices.statuses(),
        "max_devices": crate::spotify::devices::MAX_DEVICES,
    })))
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
    upgrade.on_upgrade(move |ws| page_session(ws, dev, account))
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
async fn page_session(mut ws: WebSocket, dev: std::sync::Arc<crate::spotify::devices::Device>, account: std::sync::Arc<crate::spotify::account::Account>) {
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
