//! The activity feed (multi-user plan, phase 8): who added, skipped, approved or changed what.
//!
//! - **What's in it:** queue changes (playing, adding, requests, removing, moving, clearing,
//!   skipping, stopping), party approvals and skips, and playlist changes.
//! - **Who sees what:** admins everything; others what happens in the zones (queues are shared),
//!   what they did themselves, and changes to playlists they can see.
//! - Kept in the settings database (`activity`), for 90 days. A new entry sends
//!   `activity_changed` (no content: each client asks for what it may see).

use axum::extract::{Query, State};
use axum::{Extension, Json};
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::api::{ApiResult, AppState};
use crate::auth::Who;
use crate::events::Event;
use crate::zone::QueueItem;

const KEEP_DAYS: i64 = 90;

pub(crate) fn create_table(c: &Connection) -> rusqlite::Result<()> {
    c.execute_batch(
        "CREATE TABLE IF NOT EXISTS activity (
             id          INTEGER PRIMARY KEY,
             at          INTEGER NOT NULL,       -- milliseconds since the epoch
             user_id     INTEGER,                -- NULL: a guest, a device, before accounts
             who         TEXT NOT NULL,          -- the name then (\"a guest\", a device's label)
             kind        TEXT NOT NULL,
             zone_id     TEXT,
             zone        TEXT,
             playlist_id INTEGER,
             text        TEXT NOT NULL           -- what they did, after their name
         );
         CREATE INDEX IF NOT EXISTS activity_at ON activity(at);",
    )
}

#[derive(Debug, Clone, Serialize)]
pub struct Entry {
    pub id: i64,
    pub at: i64,
    pub user_id: Option<i64>,
    pub who: String,
    pub kind: String,
    pub zone_id: Option<String>,
    pub zone: Option<String>,
    pub playlist_id: Option<i64>,
    pub text: String,
}

/// The name an entry gives `who`.
pub fn name_of(who: &Who) -> String {
    match who {
        Who::User { user, .. } => user.name.clone(),
        Who::Guest => "A guest".into(),
        Who::Device { label, .. } => label.clone(),
        Who::Key => "Someone with the access key".into(),
        _ => "Someone".into(),
    }
}

/// "\"Sunrise\" by Test Band", "3 tracks of First Light", "12 tracks".
pub fn what(items: &[QueueItem]) -> String {
    match items {
        [] => "nothing".into(),
        [one] if one.artist.is_empty() => format!("\"{}\"", one.title),
        [one] => format!("\"{}\" by {}", one.title, one.artist),
        [first, rest @ ..] if !first.album.is_empty() && rest.iter().all(|q| q.album_id == first.album_id) => format!("{} tracks of {}", items.len(), first.album),
        _ => format!("{} tracks", items.len()),
    }
}

/// The zone's name, for an entry.
pub fn zone_name(s: &AppState, zone: &str) -> String {
    s.zones.snapshot(zone).map(|z| z.name).unwrap_or_else(|| zone.to_string())
}

/// Adds an entry. `zone`: in that zone's queue (everyone sees it); `playlist`: about that
/// playlist (those who can see it); neither: only the person and admins.
pub fn log(s: &AppState, who: &Who, kind: &str, zone: Option<&str>, playlist: Option<i64>, text: impl Into<String>) {
    if matches!(who, Who::Nobody) {
        return;
    }
    let text = text.into();
    let zname = zone.map(|z| zone_name(s, z));
    let at = chrono::Utc::now().timestamp_millis();
    let settings = s.zones.settings();
    let res = (|| -> rusqlite::Result<i64> {
        let c = settings.conn();
        c.execute(
            "INSERT INTO activity (at, user_id, who, kind, zone_id, zone, playlist_id, text) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![at, who.user().map(|u| u.id), name_of(who), kind, zone, zname, playlist, text],
        )?;
        let id = c.last_insert_rowid();
        if id % 100 == 0 {
            c.execute("DELETE FROM activity WHERE at < ?1", [at - KEEP_DAYS * 86_400_000])?;
        }
        Ok(id)
    })();
    match res {
        Ok(_) => {
            let _ = s.events.send(Event::ActivityChanged);
        }
        Err(e) => tracing::warn!("activity: {e}"),
    }
}

#[derive(Deserialize)]
pub struct ListQuery {
    /// Only this zone.
    zone: Option<String>,
    /// Only this person (a user id).
    user: Option<i64>,
    /// Older than this entry id (paging).
    before: Option<i64>,
    limit: Option<usize>,
}

/// The entries matching the filters, newest first (at most 5000; visibility comes after).
fn query(settings: &crate::settings::Settings, q: &ListQuery) -> anyhow::Result<Vec<Entry>> {
    let c = settings.conn();
    let mut st = c.prepare(
        "SELECT id, at, user_id, who, kind, zone_id, zone, playlist_id, text FROM activity
         WHERE (?1 IS NULL OR id < ?1) AND (?2 IS NULL OR zone_id = ?2) AND (?3 IS NULL OR user_id = ?3)
         ORDER BY id DESC LIMIT 5000",
    )?;
    let rows = st.query_map(params![q.before, q.zone, q.user], |r| {
        Ok(Entry { id: r.get(0)?, at: r.get(1)?, user_id: r.get(2)?, who: r.get(3)?, kind: r.get(4)?, zone_id: r.get(5)?, zone: r.get(6)?, playlist_id: r.get(7)?, text: r.get(8)? })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// `GET /api/activity`: newest first, what the person asking may see.
pub async fn list(State(s): State<AppState>, Extension(who): Extension<Who>, Query(q): Query<ListQuery>) -> ApiResult<Value> {
    let limit = q.limit.unwrap_or(100).clamp(1, 500);
    let settings = s.zones.settings();
    // playlists this person may see (private ones only their own; admins don't see others' private ones either)
    let visible: Vec<i64> = s.lib.playlists()?.into_iter().filter(|p| crate::api::pl_rights(&s, &who, p).see).map(|p| p.id).collect();
    let me = who.user().map(|u| u.id);
    let all = who.is_admin();
    let mut out = Vec::new();
    for e in query(settings, &q).map_err(crate::api::ApiError::from)? {
        let ok = all || e.zone_id.is_some() || (me.is_some() && e.user_id == me) || e.playlist_id.is_some_and(|p| visible.contains(&p));
        if ok {
            out.push(e);
            if out.len() >= limit {
                break;
            }
        }
    }
    Ok(Json(json!({ "entries": out })))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(title: &str, album: &str, album_id: i64) -> QueueItem {
        serde_json::from_value(serde_json::json!({ "track_id": 1, "title": title, "artist": "Band", "album": album, "album_id": album_id, "duration_ms": 1000 })).unwrap()
    }

    #[test]
    fn what_was_queued() {
        assert_eq!(what(&[item("Sunrise", "First Light", 1)]), "\"Sunrise\" by Band");
        assert_eq!(what(&[item("a", "First Light", 1), item("b", "First Light", 1)]), "2 tracks of First Light");
        assert_eq!(what(&[item("a", "First Light", 1), item("b", "Other", 2)]), "2 tracks");
    }
}
