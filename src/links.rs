//! Linked apps (Home Assistant plan, phase 1): an app such as Home Assistant's integration asks
//! for access without anybody typing a password into it. An admin sees the request in Hearth
//! (a toast and Settings → Users and roles → Linked apps), compares the code shown in both places, and
//! approves it for a person. The app then gets an API token that acts as that person, with
//! their role and limits; it's listed as a linked app and can be revoked there.
//!
//! Requests live in memory for ten minutes. Only servers with users have link requests: before
//! that the API is open, or the shared access key is what an app is given.

use std::net::IpAddr;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::{Extension, Json};
use parking_lot::Mutex;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::api::{ApiError, ApiResult, AppState, not_found};
use crate::auth::{ConnectInfoOpt, Who};
use crate::events::Event;

const TTL: Duration = Duration::from_secs(10 * 60);
const MAX_PENDING: usize = 10;
const MAX_PER_ADDRESS: usize = 3;
/// Session kind of a linked app's token (works like an API token).
pub const KIND: &str = "link";

#[derive(Clone)]
enum State_ {
    Pending,
    Approved { token: String, user: String },
    Denied,
}

struct Request {
    id: String,
    /// Hash of the secret the app polls with (only the app knows it).
    poll: String,
    app: String,
    name: String,
    code: String,
    from: Option<IpAddr>,
    created: Instant,
    state: State_,
}

fn requests() -> &'static Mutex<Vec<Request>> {
    static R: OnceLock<Mutex<Vec<Request>>> = OnceLock::new();
    R.get_or_init(Default::default)
}

fn tidy(list: &mut Vec<Request>) {
    list.retain(|r| r.created.elapsed() < TTL);
}

fn clean(s: &str, max: usize) -> String {
    s.chars().filter(|c| !c.is_control()).take(max).collect::<String>().trim().to_string()
}

/// A six-digit code to compare on both screens.
fn code_from(token: &str) -> String {
    let n = u64::from_str_radix(&token[..12], 16).unwrap_or(0) % 1_000_000;
    format!("{n:06}")
}

#[derive(Deserialize)]
pub struct Ask {
    /// The app ("Home Assistant").
    app: String,
    /// Which one (its location or host name), shown to the admin.
    #[serde(default)]
    name: String,
}

/// An app asks to be linked. Open to everyone (the app has no login yet); limited in number.
pub async fn ask(State(s): State<AppState>, ConnectInfoOpt(peer): ConnectInfoOpt, Json(b): Json<Ask>) -> ApiResult<Value> {
    if !crate::users::any(s.zones.settings()) {
        return Err(ApiError(StatusCode::CONFLICT, "this server has no users yet: no login is needed (or use its access key)".into()));
    }
    let app = clean(&b.app, 40);
    if app.is_empty() {
        return Err(ApiError(StatusCode::BAD_REQUEST, "which app is asking?".into()));
    }
    let name = clean(&b.name, 60);
    let (id, secret, code) = (crate::auth::random_token(), crate::auth::random_token(), code_from(&crate::auth::random_token()));
    {
        let mut list = requests().lock();
        tidy(&mut list);
        let pending = list.iter().filter(|r| matches!(r.state, State_::Pending)).count();
        let from_here = list.iter().filter(|r| matches!(r.state, State_::Pending) && r.from == peer).count();
        if pending >= MAX_PENDING || from_here >= MAX_PER_ADDRESS {
            return Err(ApiError(StatusCode::TOO_MANY_REQUESTS, "too many link requests waiting; try again later".into()));
        }
        list.push(Request {
            id: id.clone(),
            poll: crate::users::token_hash(&secret),
            app: app.clone(),
            name: name.clone(),
            code: code.clone(),
            from: peer,
            created: Instant::now(),
            state: State_::Pending,
        });
    }
    let _ = s.events.send(Event::LinksChanged);
    tracing::info!("link request from {app} ({name})");
    Ok(Json(json!({ "id": id, "poll": secret, "code": code, "expires_in": TTL.as_secs() })))
}

#[derive(Deserialize)]
pub struct Poll {
    poll: String,
}

/// The app asks how its request went. The token is handed out once; then the request is gone.
pub async fn poll(Path(id): Path<String>, Query(q): Query<Poll>) -> ApiResult<Value> {
    let mut list = requests().lock();
    tidy(&mut list);
    let Some(i) = list.iter().position(|r| r.id == id && crate::auth::same(&r.poll, &crate::users::token_hash(&q.poll))) else {
        return Ok(Json(json!({ "state": "expired" })));
    };
    match list[i].state.clone() {
        State_::Pending => Ok(Json(json!({ "state": "pending", "code": list[i].code }))),
        State_::Denied => {
            list.remove(i);
            Ok(Json(json!({ "state": "denied" })))
        }
        State_::Approved { token, user } => {
            list.remove(i);
            Ok(Json(json!({ "state": "approved", "token": token, "user": user })))
        }
    }
}

fn admin(who: &Who) -> Result<(), ApiError> {
    if who.is_admin() { Ok(()) } else { Err(ApiError(StatusCode::FORBIDDEN, "only admins can do that".into())) }
}

/// Waiting requests and the apps linked so far (admins).
pub async fn list(State(s): State<AppState>, Extension(who): Extension<Who>) -> ApiResult<Value> {
    admin(&who)?;
    let pending: Vec<Value> = {
        let mut list = requests().lock();
        tidy(&mut list);
        list.iter()
            .filter(|r| matches!(r.state, State_::Pending))
            .map(|r| json!({ "id": r.id, "app": r.app, "name": r.name, "code": r.code, "from": r.from.map(|p| p.to_canonical().to_string()), "age_s": r.created.elapsed().as_secs() }))
            .collect()
    };
    let linked = crate::users::sessions_of_kind(s.zones.settings(), KIND)?;
    Ok(Json(json!({ "pending": pending, "linked": linked })))
}

#[derive(Deserialize)]
pub struct Approve {
    /// The person the app acts as (default: the admin approving).
    user_id: Option<i64>,
}

pub async fn approve(State(s): State<AppState>, Extension(who): Extension<Who>, Path(id): Path<String>, Json(b): Json<Approve>) -> ApiResult<Value> {
    admin(&who)?;
    let settings = s.zones.settings();
    let uid = b.user_id.or_else(|| who.user().map(|u| u.id)).ok_or_else(|| ApiError(StatusCode::BAD_REQUEST, "choose who the app acts as".into()))?;
    let user = crate::users::get(settings, uid)?.ok_or_else(|| not_found("user"))?;
    let label = {
        let list = requests().lock();
        let r = list.iter().find(|r| r.id == id && matches!(r.state, State_::Pending) && r.created.elapsed() < TTL).ok_or_else(|| not_found("link request"))?;
        if r.name.is_empty() { r.app.clone() } else { format!("{} ({})", r.app, r.name) }
    };
    let token = crate::users::new_session(settings, user.id, KIND, &label, None)?;
    {
        let mut list = requests().lock();
        if let Some(r) = list.iter_mut().find(|r| r.id == id) {
            r.state = State_::Approved { token, user: user.name.clone() };
        }
    }
    let _ = s.events.send(Event::LinksChanged);
    crate::activity::log(&s, &who, "link", None, None, format!("linked {label} as {}", user.name));
    Ok(Json(json!({ "linked": label, "user": user.name })))
}

/// Deny a waiting request.
pub async fn deny(State(s): State<AppState>, Extension(who): Extension<Who>, Path(id): Path<String>) -> Result<StatusCode, ApiError> {
    admin(&who)?;
    {
        let mut list = requests().lock();
        let r = list.iter_mut().find(|r| r.id == id && matches!(r.state, State_::Pending)).ok_or_else(|| not_found("link request"))?;
        r.state = State_::Denied;
    }
    let _ = s.events.send(Event::LinksChanged);
    Ok(StatusCode::NO_CONTENT)
}

/// Unlink an app (its token stops working at once).
pub async fn unlink(State(s): State<AppState>, Extension(who): Extension<Who>, Path(id): Path<String>) -> Result<StatusCode, ApiError> {
    admin(&who)?;
    if crate::users::revoke_of_kind(s.zones.settings(), KIND, &id)? == 0 {
        return Err(not_found("linked app"));
    }
    let _ = s.events.send(Event::LinksChanged);
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_have_six_digits() {
        for _ in 0..50 {
            let c = code_from(&crate::auth::random_token());
            assert_eq!(c.len(), 6);
            assert!(c.chars().all(|c| c.is_ascii_digit()));
        }
        assert_eq!(clean("  Home\u{7}Assistant  ", 40), "HomeAssistant");
    }
}
