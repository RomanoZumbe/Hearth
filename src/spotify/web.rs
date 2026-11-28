//! Routes for Settings → Streaming → Spotify and the account login.
//!
//! - `GET /api/spotify`: the account (no tokens) and where logins are sent back to.
//! - `PUT /api/spotify`: the client ID of your Spotify developer app (admins).
//! - `GET /api/spotify/login?origin=…`: starts a login (admins); sends the browser to Spotify.
//! - `GET /api/spotify/callback`: Spotify sends the browser back here. Open to everyone, because
//!   the session cookie isn't sent on a navigation coming from another site: the one-time
//!   `state` of the login is what is checked.
//! - `DELETE /api/spotify/account`: log out of Spotify.

use axum::extract::{Query, State};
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
    })))
}

#[derive(Deserialize)]
pub struct ClientBody {
    client_id: String,
}

pub async fn set_client(State(s): State<AppState>, Json(b): Json<ClientBody>) -> ApiResult<Value> {
    s.spotify.account.set_client_id(&b.client_id)?;
    Ok(Json(json!({ "account": s.spotify.account.status() })))
}

pub async fn disconnect(State(s): State<AppState>) -> Result<StatusCode, ApiError> {
    s.spotify.account.disconnect()?;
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
    redirect(BACK)
}
