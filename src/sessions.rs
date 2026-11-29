//! Shared listening sessions (multi-user plan, phase 10): people say "I'm listening here" in a
//! zone.
//!
//! - **Joining:** from the player bar, the zone panel or Now Playing (on a kiosk after switching
//!   in with a PIN), and by itself when a person starts playback in a zone or adds to its queue
//!   ([`auto_join`]; not for API tokens and linked apps, which are scripts, not presence, nor
//!   for party requests, which may come from anywhere).
//!   Joining one zone leaves any other. The first to join is the **host** (whose album/track EQ
//!   applies, see `crate::eqassign`); when the host leaves, the next one is.
//! - **Ending:** a session ends when its zone has been stopped for a while (10 minutes); people
//!   drop out after being idle (3 hours without the web app saying they're still there) or when
//!   they leave.
//! - **Statistics:** a play counts for everyone in the session: whoever started it, and the
//!   others as "listened along" (`plays.along`).
//! - **Party mode:** turns go only between people who are there (requests of people in the
//!   session come first).
//! - In memory: a restart ends the sessions. Tests shorten the times with
//!   `HEARTH_SESSION_END_SECS` and `HEARTH_SESSION_IDLE_SECS`.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::{Extension, Json};
use parking_lot::Mutex;
use serde::Serialize;
use serde_json::{Value, json};

use crate::api::{ApiError, ApiResult, AppState};
use crate::auth::Who;
use crate::zone::{Cmd, PlayState, ZoneManager};

#[derive(Debug, Clone)]
struct Member {
    id: i64,
    name: String,
    joined: i64,
    seen: Instant,
}

#[derive(Debug, Clone, Default)]
struct Session {
    members: Vec<Member>,
    stopped_since: Option<Instant>,
}

fn sessions() -> &'static Mutex<HashMap<String, Session>> {
    static S: OnceLock<Mutex<HashMap<String, Session>>> = OnceLock::new();
    S.get_or_init(Default::default)
}

fn secs(var: &str, default: u64) -> Duration {
    Duration::from_secs(std::env::var(var).ok().and_then(|v| v.parse().ok()).unwrap_or(default))
}

/// A member as clients see it.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct MemberInfo {
    pub id: i64,
    pub name: String,
    pub host: bool,
    pub joined: i64,
}

/// A zone's session for its snapshot.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Info {
    pub host: i64,
    pub members: Vec<MemberInfo>,
}

pub fn info(zone: &str) -> Option<Info> {
    let g = sessions().lock();
    let s = g.get(zone).filter(|s| !s.members.is_empty())?;
    Some(Info { host: s.members[0].id, members: s.members.iter().enumerate().map(|(i, m)| MemberInfo { id: m.id, name: m.name.clone(), host: i == 0, joined: m.joined }).collect() })
}

/// The host of a zone's session (whose EQ applies).
pub fn host(zone: &str) -> Option<i64> {
    sessions().lock().get(zone).and_then(|s| s.members.first()).map(|m| m.id)
}

/// The people in a zone's session as party keys ("u:<id>"); None without a session.
pub fn present_keys(zone: &str) -> Option<HashSet<String>> {
    let g = sessions().lock();
    let s = g.get(zone).filter(|s| !s.members.is_empty())?;
    Some(s.members.iter().map(|m| format!("u:{}", m.id)).collect())
}

/// Something about the sessions changed: zones redraw, EQ is worked out again (the host's).
fn changed(zones: &ZoneManager, which: &[String]) {
    crate::eqassign::bump();
    for z in which {
        let _ = zones.send(z, Cmd::Refresh);
    }
}

/// Put a person into a zone's session (or note they're still there), leaving any other one.
/// Whether something changed: they joined now, or left another zone.
fn enter(zones: &ZoneManager, zone: &str, id: i64, name: &str) -> bool {
    let mut touched = vec![zone.to_string()];
    let joined_now;
    {
        let mut g = sessions().lock();
        for (z, sess) in g.iter_mut() {
            if z != zone && sess.members.iter().any(|m| m.id == id) {
                sess.members.retain(|m| m.id != id);
                touched.push(z.clone());
            }
        }
        g.retain(|_, sess| !sess.members.is_empty());
        let sess = g.entry(zone.to_string()).or_default();
        // just started playing here: the zone isn't "stopped for a while" any more
        sess.stopped_since = None;
        match sess.members.iter_mut().find(|m| m.id == id) {
            Some(m) => {
                m.seen = Instant::now();
                joined_now = false;
            }
            None => {
                sess.members.push(Member { id, name: name.to_string(), joined: chrono::Utc::now().timestamp_millis(), seen: Instant::now() });
                joined_now = true;
            }
        }
    }
    let any = joined_now || touched.len() > 1;
    if any {
        changed(zones, &touched);
    }
    any
}

/// Join (or say you're still there): `POST /api/zones/{id}/listen`. Leaves any other session.
pub async fn join(State(s): State<AppState>, Extension(who): Extension<Who>, Path(zone): Path<String>) -> ApiResult<Value> {
    let u = who.user().ok_or_else(|| ApiError(StatusCode::FORBIDDEN, "log in to join the listening here".into()))?.clone();
    if s.zones.snapshot(&zone).is_none() {
        return Err(crate::api::not_found("zone"));
    }
    if enter(&s.zones, &zone, u.id, &u.name) {
        crate::activity::log(&s, &who, "join", Some(&zone), None, "is listening");
    }
    Ok(Json(json!(info(&zone))))
}

/// Someone started playback in a zone or added to its queue: they're listening there. Only
/// people logged in to the web app or a kiosk (not guests, devices, API tokens or linked apps).
pub fn auto_join(s: &AppState, who: &Who, zone: &str) {
    let Who::User { user, session } = who else { return };
    if session == "api" || s.zones.snapshot(zone).is_none() {
        return;
    }
    // not in the activity feed: "played …" / "added …" already says it
    enter(&s.zones, zone, user.id, &user.name);
}

/// Leave: `DELETE /api/zones/{id}/listen`.
pub async fn leave(State(s): State<AppState>, Extension(who): Extension<Who>, Path(zone): Path<String>) -> Result<StatusCode, ApiError> {
    let u = who.user().ok_or_else(|| ApiError(StatusCode::FORBIDDEN, "log in first".into()))?;
    let was = {
        let mut g = sessions().lock();
        let was = g.get_mut(&zone).map(|sess| {
            let n = sess.members.len();
            sess.members.retain(|m| m.id != u.id);
            n != sess.members.len()
        });
        g.retain(|_, sess| !sess.members.is_empty());
        was.unwrap_or(false)
    };
    if !was {
        return Err(ApiError(StatusCode::CONFLICT, "you aren't listening here".into()));
    }
    changed(&s.zones, &[zone.clone()]);
    crate::activity::log(&s, &who, "leave", Some(&zone), None, "stopped listening");
    Ok(StatusCode::NO_CONTENT)
}

/// One look: zones stopped too long end their session; idle people drop out.
pub fn sweep(zones: &ZoneManager) {
    let end = secs("HEARTH_SESSION_END_SECS", 600);
    let idle = secs("HEARTH_SESSION_IDLE_SECS", 3 * 3600);
    let mut touched = Vec::new();
    // the zones' states first: a snapshot asks the zone, which asks this module (no lock held)
    let ids: Vec<String> = sessions().lock().keys().cloned().collect();
    let stopped_now: HashMap<String, bool> = ids
        .into_iter()
        .map(|z| {
            let stopped = zones.snapshot(&z).is_none_or(|snap| snap.state == PlayState::Stopped);
            (z, stopped)
        })
        .collect();
    {
        let mut g = sessions().lock();
        for (z, sess) in g.iter_mut() {
            let stopped = stopped_now.get(z).copied().unwrap_or(false);
            if stopped {
                let since = *sess.stopped_since.get_or_insert_with(Instant::now);
                if since.elapsed() >= end {
                    sess.members.clear();
                }
            } else {
                sess.stopped_since = None;
            }
            let n = sess.members.len();
            sess.members.retain(|m| m.seen.elapsed() < idle);
            if n != sess.members.len() {
                touched.push(z.clone());
            }
        }
        g.retain(|_, sess| !sess.members.is_empty());
    }
    if !touched.is_empty() {
        changed(zones, &touched);
    }
}

/// Keep the sessions tidy (every few seconds).
pub fn start(zones: Arc<ZoneManager>) {
    tokio::spawn(async move {
        let mut t = tokio::time::interval(Duration::from_secs(if std::env::var("HEARTH_SESSION_END_SECS").is_ok() { 1 } else { 15 }));
        loop {
            t.tick().await;
            sweep(&zones);
        }
    });
}
