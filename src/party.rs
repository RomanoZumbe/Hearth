//! Party mode (multi-user plan, phase 5): in a zone with party mode on, what listeners (and
//! users, if chosen) add becomes a **request** instead of going straight into the queue.
//!
//! - **Requests** wait for an approver (admins, or users if chosen), unless **auto-approve** is
//!   on: then every request is approved at once, until it's switched off.
//! - **Approved requests take turns:** each person's requests are numbered after how many of
//!   theirs already played this party; the lowest number goes first, so nobody fills the queue
//!   alone. Within a turn, more votes go first, then the earlier request. Everyone may vote a
//!   request up (once each; again takes the vote back).
//! - **Feeding the queue:** the first approved request waits as the next track after what plays
//!   (an idle zone starts playing it). When it starts, the next one follows. Votes and new
//!   requests keep reordering the rest until then.
//! - Party mode lives in memory: a restart ends it (approved requests are kept in the queue
//!   when it is switched off).

use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::{Extension, Json};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::api::{ApiError, ApiResult, AppState, not_found};
use crate::auth::{ConnectInfoOpt, Who};
use crate::permissions::{Cap, require};
use crate::users::Role;
use crate::zone::{Cmd, QueueItem, ZoneManager, ZoneSnapshot};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum From {
    /// Listeners and guests request; users and admins add straight away.
    Listeners,
    /// Everyone but admins requests.
    Everyone,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Approvers {
    Admins,
    /// Admins and users.
    Users,
}

#[derive(Debug, Clone)]
struct Request {
    id: u64,
    items: Vec<QueueItem>,
    by: Option<i64>,
    by_name: Option<String>,
    /// Who asked (see `crate::auth::voter_key`): turns are counted per person.
    by_key: String,
    at: i64,
    votes: BTreeSet<String>,
    approved: bool,
}

#[derive(Debug, Clone)]
struct Party {
    from: From,
    auto_approve: bool,
    approvers: Approvers,
    requests: Vec<Request>,
    /// How many requests of each person played (were queued) this party.
    served: HashMap<String, u32>,
    /// The request waiting as the next track: its first item's id, since when, and whose.
    promoted: Option<(u64, Instant)>,
    next_id: u64,
}

fn parties() -> &'static Mutex<HashMap<String, Party>> {
    static P: OnceLock<Mutex<HashMap<String, Party>>> = OnceLock::new();
    P.get_or_init(Default::default)
}

/// A request as clients see it.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct RequestInfo {
    pub id: u64,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub album_id: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub art_url: Option<String>,
    /// How many tracks (an album requested at once is one request).
    pub tracks: usize,
    pub by: Option<i64>,
    pub by_name: Option<String>,
    pub by_key: String,
    pub votes: usize,
    pub voters: Vec<String>,
    pub at: i64,
}

/// A zone's party, as its snapshot shows it.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Info {
    pub from: From,
    pub auto_approve: bool,
    pub approvers: Approvers,
    /// Waiting for an approver.
    pub pending: Vec<RequestInfo>,
    /// Approved, in the order they will play.
    pub upcoming: Vec<RequestInfo>,
}

fn info_of(r: &Request) -> RequestInfo {
    let first = r.items.first();
    RequestInfo {
        id: r.id,
        title: if r.items.len() > 1 {
            first.map(|q| q.album.clone()).filter(|a| !a.is_empty()).unwrap_or_else(|| first.map(|q| q.title.clone()).unwrap_or_default())
        } else {
            first.map(|q| q.title.clone()).unwrap_or_default()
        },
        artist: first.map(|q| q.artist.clone()).unwrap_or_default(),
        album: first.map(|q| q.album.clone()).unwrap_or_default(),
        album_id: first.map(|q| q.album_id).unwrap_or(0),
        art_url: first.and_then(|q| q.art_url.clone()),
        tracks: r.items.len(),
        by: r.by,
        by_name: r.by_name.clone(),
        by_key: r.by_key.clone(),
        votes: r.votes.len(),
        voters: r.votes.iter().cloned().collect(),
        at: r.at,
    }
}

/// Approved requests in the order they will play: each person's requests numbered from how many
/// of theirs played already; lower number first, then more votes, then the earlier request.
fn fair(p: &Party) -> Vec<u64> {
    fair_among(p, None)
}

/// As [`fair`]; with a shared listening session (`present`: its people), requests of people who
/// are there come first and take turns among themselves (multi-user phase 10).
fn fair_among(p: &Party, present: Option<&std::collections::HashSet<String>>) -> Vec<u64> {
    let mut approved: Vec<&Request> = p.requests.iter().filter(|r| r.approved).collect();
    approved.sort_by_key(|r| (r.at, r.id));
    let mut nth: HashMap<&str, u32> = HashMap::new();
    let mut keyed: Vec<(bool, u32, i64, i64, u64)> = approved
        .iter()
        .map(|r| {
            let n = nth.entry(r.by_key.as_str()).or_insert(0);
            let turn = p.served.get(&r.by_key).copied().unwrap_or(0) + *n;
            *n += 1;
            let away = present.is_some_and(|ps| !ps.contains(&r.by_key));
            (away, turn, -(r.votes.len() as i64), r.at, r.id)
        })
        .collect();
    keyed.sort();
    keyed.into_iter().map(|k| k.4).collect()
}

/// The zone's party for its snapshot (None: party mode is off).
pub fn info(zone: &str) -> Option<Info> {
    if !crate::builtins::on("core.party") {
        return None;
    }
    let g = parties().lock();
    let p = g.get(zone)?;
    let by_id: HashMap<u64, &Request> = p.requests.iter().map(|r| (r.id, r)).collect();
    Some(Info {
        from: p.from,
        auto_approve: p.auto_approve,
        approvers: p.approvers,
        pending: p.requests.iter().filter(|r| !r.approved).map(info_of).collect(),
        upcoming: fair_among(p, crate::sessions::present_keys(zone).as_ref()).into_iter().filter_map(|id| by_id.get(&id).map(|r| info_of(r))).collect(),
    })
}

fn role(who: &Who) -> Option<Role> {
    match who {
        Who::Open | Who::Key => Some(Role::Admin),
        Who::User { user, .. } => Some(user.role),
        Who::Guest => Some(Role::Listener),
        Who::Device { .. } => Some(Role::User),
        Who::Nobody => None,
    }
}

/// Whether what `who` adds to this zone becomes a request.
pub fn requests_from(zone: &str, who: &Who) -> bool {
    // party mode switched off in Settings → Plugins: everything goes straight to the queue
    if !crate::builtins::on("core.party") {
        return false;
    }
    let g = parties().lock();
    let Some(p) = g.get(zone) else { return false };
    match role(who) {
        Some(Role::Admin) | None => false,
        Some(Role::User) => p.from == From::Everyone,
        Some(Role::Listener) => true,
    }
}

fn may_approve(zone: &str, who: &Who) -> bool {
    let g = parties().lock();
    let Some(p) = g.get(zone) else { return false };
    match role(who) {
        Some(Role::Admin) => true,
        Some(Role::User) => p.approvers == Approvers::Users && who.user().is_some(),
        _ => false,
    }
}

/// Make `items` a request in this zone's party. Returns its id and whether it waits for an
/// approver.
pub fn request(zone: &str, who: &Who, key: String, items: Vec<QueueItem>) -> Option<(u64, bool)> {
    let mut g = parties().lock();
    let p = g.get_mut(zone)?;
    p.next_id += 1;
    let id = p.next_id;
    let approved = p.auto_approve;
    p.requests.push(Request {
        id,
        items,
        by: who.user().map(|u| u.id),
        by_name: who.user().map(|u| u.name.clone()),
        by_key: key,
        at: chrono::Utc::now().timestamp_millis(),
        votes: BTreeSet::new(),
        approved,
    });
    Some((id, !approved))
}

/// After a zone changed: if no request waits as its next track, queue the first approved one.
pub fn on_zone(zones: &ZoneManager, z: &ZoneSnapshot) {
    let items = {
        let mut g = parties().lock();
        let Some(p) = g.get_mut(&z.id) else { return };
        if let Some((uid, since)) = p.promoted {
            match z.queue.iter().position(|q| q.uid == uid) {
                // still waiting its turn as the next track
                Some(i) if z.index.is_none_or(|c| i > c) && z.state != crate::zone::PlayState::Stopped => return,
                // its turn came (or the zone stopped there): the next one
                Some(_) => p.promoted = None,
                // not in the queue yet (the player is still adding it)
                None if since.elapsed() < Duration::from_secs(3) => return,
                // someone removed it
                None => p.promoted = None,
            }
            if z.state == crate::zone::PlayState::Stopped && z.queue.iter().any(|q| q.uid == uid) {
                return; // it is queued; the zone was stopped by hand
            }
        }
        let Some(first) = fair_among(p, crate::sessions::present_keys(&z.id).as_ref()).first().copied() else { return };
        let i = p.requests.iter().position(|r| r.id == first).expect("fair order lists requests");
        let mut r = p.requests.remove(i);
        *p.served.entry(r.by_key.clone()).or_insert(0) += 1;
        for q in r.items.iter_mut() {
            q.uid = crate::zone::new_uid();
        }
        p.promoted = Some((r.items[0].uid, Instant::now()));
        r.items
    };
    // an idle zone starts playing it; otherwise it waits as the next track
    if z.queue.is_empty() {
        let _ = zones.send(&z.id, Cmd::SetQueue { items, start: 0, position_ms: 0, play: true });
    } else if z.state == crate::zone::PlayState::Stopped {
        let at = z.index.map_or(0, |i| i + 1).min(z.queue.len());
        let _ = zones.send(&z.id, Cmd::InsertNext(items));
        let _ = zones.send(&z.id, Cmd::Jump(at));
        let _ = zones.send(&z.id, Cmd::Play);
    } else {
        let _ = zones.send(&z.id, Cmd::InsertNext(items));
    }
}

/// Follow every zone change (queue the next request when it's time).
pub fn start(zones: Arc<ZoneManager>, events: crate::events::EventTx) {
    let mut rx = events.subscribe();
    tokio::spawn(async move {
        loop {
            match rx.recv().await {
                Ok(crate::events::Event::ZoneChanged { zone }) => on_zone(&zones, &zone),
                Ok(crate::events::Event::ZoneRemoved { zone_id }) => {
                    parties().lock().remove(&zone_id);
                }
                Ok(_) => {}
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
            }
        }
    });
}

fn refresh(s: &AppState, zone: &str) {
    let _ = s.zones.send(zone, Cmd::Refresh);
}

// ---- API

#[derive(Deserialize)]
pub struct PartyBody {
    on: bool,
    from: Option<From>,
    auto_approve: Option<bool>,
    approvers: Option<Approvers>,
}

/// Switch party mode on (with its settings) or off. For those who may replace what plays.
pub async fn set(State(s): State<AppState>, Extension(who): Extension<Who>, Path(zone): Path<String>, Json(b): Json<PartyBody>) -> ApiResult<Value> {
    require(s.zones.settings(), &who, Cap::Replace)?;
    let snap = s.zones.snapshot(&zone).ok_or_else(|| not_found("zone"))?;
    if snap.external.is_some() {
        return Err(ApiError(StatusCode::CONFLICT, "the speakers play this queue themselves; party mode needs Hearth's own queue".into()));
    }
    let leftover = {
        let mut g = parties().lock();
        if b.on {
            let p = g.entry(zone.clone()).or_insert_with(|| Party {
                from: From::Listeners,
                auto_approve: false,
                approvers: Approvers::Admins,
                requests: Vec::new(),
                served: HashMap::new(),
                promoted: None,
                next_id: 0,
            });
            if let Some(f) = b.from {
                p.from = f;
            }
            if let Some(a) = b.approvers {
                p.approvers = a;
            }
            if let Some(a) = b.auto_approve {
                p.auto_approve = a;
                if a {
                    // switched on: what waits goes in now
                    for r in p.requests.iter_mut() {
                        r.approved = true;
                    }
                }
            }
            Vec::new()
        } else {
            // off: approved requests stay, at the end of the queue; waiting ones are dropped
            match g.remove(&zone) {
                Some(p) => {
                    let by_id: HashMap<u64, &Request> = p.requests.iter().map(|r| (r.id, r)).collect();
                    fair(&p).into_iter().filter_map(|id| by_id.get(&id)).flat_map(|r| r.items.clone()).collect()
                }
                None => Vec::new(),
            }
        }
    };
    if !leftover.is_empty() {
        let _ = s.zones.send(&zone, Cmd::Append(leftover));
    }
    refresh(&s, &zone);
    Ok(Json(json!(info(&zone))))
}

fn find(zone: &str, id: u64) -> Result<(), ApiError> {
    let g = parties().lock();
    let p = g.get(zone).ok_or_else(|| ApiError(StatusCode::CONFLICT, "party mode is off in this zone".into()))?;
    if p.requests.iter().any(|r| r.id == id) { Ok(()) } else { Err(ApiError(StatusCode::CONFLICT, "that request isn't waiting any more".into())) }
}

/// Vote a request up, or take the vote back (anyone let in, once each).
pub async fn vote(State(s): State<AppState>, Extension(who): Extension<Who>, ConnectInfoOpt(peer): ConnectInfoOpt, Path((zone, id)): Path<(String, u64)>) -> ApiResult<Value> {
    find(&zone, id)?;
    let key = crate::auth::voter_key(&who, peer);
    let voted = {
        let mut g = parties().lock();
        let r = g.get_mut(&zone).and_then(|p| p.requests.iter_mut().find(|r| r.id == id)).ok_or_else(|| not_found("request"))?;
        if !r.votes.remove(&key) {
            r.votes.insert(key);
            true
        } else {
            false
        }
    };
    refresh(&s, &zone);
    Ok(Json(json!({ "voted": voted })))
}

/// Approve a waiting request (admins, or users if chosen).
pub async fn approve(State(s): State<AppState>, Extension(who): Extension<Who>, Path((zone, id)): Path<(String, u64)>) -> Result<StatusCode, ApiError> {
    find(&zone, id)?;
    if !may_approve(&zone, &who) {
        return Err(ApiError(StatusCode::FORBIDDEN, "you may not approve requests here".into()));
    }
    let mut whose = None;
    if let Some(r) = parties().lock().get_mut(&zone).and_then(|p| p.requests.iter_mut().find(|r| r.id == id)) {
        r.approved = true;
        whose = Some((r.by_name.clone().unwrap_or_else(|| "a guest".into()), crate::activity::what(&r.items)));
    }
    refresh(&s, &zone);
    if let Some((by, what)) = whose {
        crate::activity::log(&s, &who, "approve", Some(&zone), None, format!("approved {by}'s request for {what}"));
    }
    Ok(StatusCode::NO_CONTENT)
}

/// Drop a request: an approver skips it, or whoever asked takes it back.
pub async fn drop_request(State(s): State<AppState>, Extension(who): Extension<Who>, ConnectInfoOpt(peer): ConnectInfoOpt, Path((zone, id)): Path<(String, u64)>) -> Result<StatusCode, ApiError> {
    find(&zone, id)?;
    let key = crate::auth::voter_key(&who, peer);
    let approver = may_approve(&zone, &who);
    let mut g = parties().lock();
    let p = g.get_mut(&zone).ok_or_else(|| not_found("party"))?;
    let i = p.requests.iter().position(|r| r.id == id).ok_or_else(|| not_found("request"))?;
    if !approver && p.requests[i].by_key != key {
        return Err(ApiError(StatusCode::FORBIDDEN, "you may only take back your own requests".into()));
    }
    let r = p.requests.remove(i);
    drop(g);
    refresh(&s, &zone);
    let what = crate::activity::what(&r.items);
    if r.by_key == key {
        crate::activity::log(&s, &who, "request_back", Some(&zone), None, format!("took back their request for {what}"));
    } else {
        crate::activity::log(&s, &who, "request_skip", Some(&zone), None, format!("skipped {}'s request for {what}", r.by_name.clone().unwrap_or_else(|| "a guest".into())));
    }
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn req(id: u64, key: &str, at: i64, votes: usize) -> Request {
        Request { id, items: vec![], by: None, by_name: None, by_key: key.into(), at, votes: (0..votes).map(|v| format!("v{v}")).collect(), approved: true }
    }

    #[test]
    fn turns_then_votes_then_time() {
        let mut p = Party { from: From::Listeners, auto_approve: true, approvers: Approvers::Admins, requests: vec![], served: HashMap::new(), promoted: None, next_id: 0 };
        // Leo asked three times first, then Lu twice, then a guest once
        p.requests = vec![req(1, "leo", 1, 0), req(2, "leo", 2, 0), req(3, "leo", 3, 0), req(4, "lu", 4, 0), req(5, "lu", 5, 0), req(6, "g", 6, 0)];
        assert_eq!(fair(&p), vec![1, 4, 6, 2, 5, 3], "everyone's first, then everyone's second …");
        p.served.insert("leo".into(), 1); // one of Leo's played already
        assert_eq!(fair(&p), vec![4, 6, 1, 5, 2, 3]);
        p.requests[4].votes.insert("x".into()); // Lu's second gets a vote: ahead of Leo's in that turn
        assert_eq!(fair(&p), vec![4, 6, 5, 1, 2, 3]);
        p.requests[2].approved = false; // waiting ones don't play
        assert_eq!(fair(&p), vec![4, 6, 5, 1, 2]);
        // a shared listening session with Leo and the guest: their requests first, then Lu's
        let present: std::collections::HashSet<String> = ["leo".to_string(), "g".to_string()].into_iter().collect();
        assert_eq!(fair_among(&p, Some(&present)), vec![6, 1, 2, 4, 5]);
    }
}
