//! The admin change log (multi-user plan, phase 11): every change made by an admin (or someone
//! with the right) to metadata, covers, tags, EQ, settings, devices, people, permissions and the
//! history, with who, when, what, and the values before and after where they can be read back.
//!
//! - **How:** a middleware ([`layer`], inside the access guard) looks at each write route. For
//!   the routes it knows it reads the state before, lets the change happen, reads it after, and
//!   writes an entry. Other admin writes (devices, people, bridges, …) are logged with what was
//!   sent (secrets left out).
//! - **Undo** ([`undo`]): metadata and album edits (a bulk edit is one step), covers (the
//!   previous one is kept with the entry), tags on items and tag edits, EQ (assignments,
//!   presets, a speaker's EQ), settings, and playlist deletions (for 30 days). It refuses when
//!   the thing changed since ("undo the later change first"). Undoing makes the changes as the
//!   admin who asks, through the same routes ([`call`]), so the usual checks and events apply.
//! - Kept for a year by default (`changelog_days`).

use std::collections::{BTreeSet, HashMap};
use std::sync::OnceLock;

use axum::body::Body;
use axum::extract::{Path, Query, Request, State};
use axum::http::{Method, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::api::{ApiError, ApiResult, AppState};
use crate::auth::Who;

/// A request made by the server itself on someone's behalf (undo): the guard takes `who` from
/// here, and the change log doesn't log it again.
#[derive(Clone)]
pub struct Internal(pub Who);

static ROUTER: OnceLock<axum::Router> = OnceLock::new();

/// Keep the finished router (for requests made on someone's behalf).
pub fn set_router(r: axum::Router) {
    let _ = ROUTER.set(r);
}

/// An internal request that the change log does log, as `who` (an accepted suggestion, a
/// plugin acting for the person asking): unlike undo, it's a change of its own.
#[derive(Clone)]
struct Logged;

/// Make a request through the API as `who`. Returns the status and the JSON answer. Not logged
/// in the change log (undo uses it).
pub async fn call(who: &Who, method: Method, uri: &str, body: Option<&Value>) -> (StatusCode, Value) {
    call_inner(who, method, uri, body, false).await
}

/// Like `call`, but the change is logged in the change log under `who`, with undo.
pub async fn call_logged(who: &Who, method: Method, uri: &str, body: Option<&Value>) -> (StatusCode, Value) {
    call_inner(who, method, uri, body, true).await
}

async fn call_inner(who: &Who, method: Method, uri: &str, body: Option<&Value>, logged: bool) -> (StatusCode, Value) {
    let Some(r) = ROUTER.get().cloned() else { return (StatusCode::SERVICE_UNAVAILABLE, Value::Null) };
    let mut req = Request::builder().method(method).uri(uri).header("content-type", "application/json").body(Body::from(body.map(|b| b.to_string()).unwrap_or_default())).expect("a request");
    req.extensions_mut().insert(Internal(who.clone()));
    if logged {
        req.extensions_mut().insert(Logged);
    }
    let res = match tower::ServiceExt::oneshot(r, req).await {
        Ok(r) => r,
        Err(e) => match e {},
    };
    let status = res.status();
    let bytes = axum::body::to_bytes(res.into_body(), 32 << 20).await.unwrap_or_default();
    (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

pub(crate) fn create_table(c: &Connection) -> rusqlite::Result<()> {
    c.execute_batch(
        "CREATE TABLE IF NOT EXISTS changelog (
             id         INTEGER PRIMARY KEY,
             at         INTEGER NOT NULL,       -- ms since the epoch
             user_id    INTEGER,
             who        TEXT NOT NULL,
             area       TEXT NOT NULL,          -- metadata, covers, tags, eq, settings, devices, people, permissions, history, playlists
             kind       TEXT NOT NULL,          -- the recipe (what undo does)
             summary    TEXT NOT NULL,
             link       TEXT,                   -- where in the web app
             method     TEXT NOT NULL,
             path       TEXT NOT NULL,
             sent       TEXT,                   -- what was sent (JSON, secrets left out)
             before     TEXT,                   -- JSON
             after      TEXT,                   -- JSON
             blob       BLOB,                   -- the previous cover
             undoable   INTEGER NOT NULL DEFAULT 0,
             undone_at  INTEGER,
             undone_by  TEXT
         );
         CREATE INDEX IF NOT EXISTS changelog_at ON changelog(at);",
    )
}

/// How a route's state is read before and after, and undone.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Snap {
    /// Logged with what was sent; not undoable.
    Sent,
    /// A settings document: GET the same path (its `pick` part), PUT it back (DELETE for null).
    PutBack {
        pick: Option<&'static str>,
        delete_when_null: bool,
    },
    Meta,
    Cover,
    ItemTags,
    Tag,
    TagCreate,
    EqAssign,
    PresetCreate,
    PresetEdit,
    PresetDelete,
    PlaylistDelete,
}

struct Recipe {
    area: &'static str,
    snap: Snap,
}

fn recipe(method: &Method, p: &str) -> Option<Recipe> {
    use Snap::*;
    let m = method.as_str();
    let r = |area, snap| Some(Recipe { area, snap });
    let whole = PutBack { pick: None, delete_when_null: false };
    match (m, p) {
        ("PUT", "/api/settings/playback" | "/api/plays/settings" | "/api/history/settings" | "/api/settings/recording" | "/api/settings/ripping") => r("settings", whole),
        ("PUT", "/api/settings/import") => r("settings", PutBack { pick: Some("settings"), delete_when_null: false }),
        ("PUT", "/api/permissions") => r("permissions", PutBack { pick: Some("matrix"), delete_when_null: false }),
        ("PUT", "/api/zone-limits") => r("permissions", whole),
        ("PUT" | "DELETE", "/api/outputs/{id}/eq") => r("eq", PutBack { pick: Some("eq"), delete_when_null: true }),
        ("PATCH", "/api/tracks/{id}/meta" | "/api/tracks/meta" | "/api/albums/{id}/meta") => r("metadata", Meta),
        ("PUT" | "DELETE", "/api/albums/{id}/cover") | ("POST", "/api/albums/{id}/cover/pick") => r("covers", Cover),
        ("POST", "/api/tags/of/{kind}/{id}") | ("DELETE", "/api/tags/of/{kind}/{id}/{tag}") => r("tags", ItemTags),
        ("PATCH", "/api/tags/{id}") => r("tags", Tag),
        ("POST", "/api/tags") => r("tags", TagCreate),
        ("PUT" | "DELETE", "/api/eq/assignments") => r("eq", EqAssign),
        ("POST", "/api/eq/presets") => r("eq", PresetCreate),
        ("PATCH", "/api/eq/presets/{id}") => r("eq", PresetEdit),
        ("DELETE", "/api/eq/presets/{id}") => r("eq", PresetDelete),
        ("DELETE", "/api/playlists/{id}") => r("playlists", PlaylistDelete),
        // logged with what was sent
        (_, "/api/plays" | "/api/plays/{id}" | "/api/history" | "/api/history/{id}") => r("history", Sent),
        (_, _) if p.starts_with("/api/users") || p.starts_with("/api/devices") || p == "/api/settings/access" => r("people", Sent),
        (_, _) if p.starts_with("/api/tags") => r("tags", Sent),
        (_, "/api/artists/{id}/image" | "/api/albums/{id}/art" | "/api/tracks/write") => r("metadata", Sent),
        (_, _)
            if p.starts_with("/api/bridges")
                || p.starts_with("/api/outputs/")
                || p.starts_with("/api/inputs/{id}/enabled")
                || p.starts_with("/api/inputs/{id}/name")
                || p.starts_with("/api/sonos") =>
        {
            r("devices", Sent)
        }
        (_, _) if p.starts_with("/api/settings/") || p.starts_with("/api/services/") || p == "/api/recognition" || p == "/api/inputs/{id}/recognition" || p == "/api/library/scan" => {
            r("settings", Sent)
        }
        _ => None,
    }
}

/// The values of a route's `{name}` parts in a request path.
fn path_params(matched: &str, path: &str) -> HashMap<String, String> {
    matched.split('/').zip(path.split('/')).filter_map(|(m, v)| m.strip_prefix('{').and_then(|m| m.strip_suffix('}')).map(|k| (k.to_string(), decode(v)))).collect()
}

fn decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn query_params(q: Option<&str>) -> HashMap<String, String> {
    q.unwrap_or("").split('&').filter_map(|kv| kv.split_once('=')).map(|(k, v)| (decode(k), decode(&v.replace('+', " ")))).collect()
}

/// What was sent, without secrets (passwords, PINs, keys, tokens).
fn redact(v: &Value) -> Value {
    match v {
        Value::Object(o) => Value::Object(
            o.iter()
                .map(|(k, v)| {
                    let secret = ["password", "pin", "key", "token", "secret"].iter().any(|s| k.to_lowercase().contains(s));
                    (k.clone(), if secret && !v.is_null() { json!("(hidden)") } else { redact(v) })
                })
                .collect(),
        ),
        Value::Array(a) => Value::Array(a.iter().map(redact).collect()),
        _ => v.clone(),
    }
}

/// The request as the snapshots see it.
struct Ctx<'a> {
    s: &'a AppState,
    who: &'a Who,
    path: String,
    query: Option<String>,
    params: HashMap<String, String>,
    qs: HashMap<String, String>,
    body: Value,
    /// The speaker's name before the request (a rename changes it).
    out_name: Option<String>,
}

impl Ctx<'_> {
    fn id(&self, k: &str) -> Option<i64> {
        self.params.get(k).and_then(|v| v.parse().ok())
    }
    fn uri(&self) -> String {
        match &self.query {
            Some(q) => format!("{}?{q}", self.path),
            None => self.path.clone(),
        }
    }
    /// An EQ assignment's album or track and speaker (from the body or the query).
    fn eq_target(&self) -> Option<(&'static str, i64, String)> {
        let get = |k: &str| self.body.get(k).and_then(|v| v.as_i64()).or_else(|| self.qs.get(k).and_then(|v| v.parse().ok()));
        let out = self.body.get("output_id").and_then(|v| v.as_str()).map(str::to_string).or_else(|| self.qs.get("output_id").cloned())?;
        match (get("album_id"), get("track_id")) {
            (Some(a), _) => Some(("album", a, out)),
            (None, Some(t)) => Some(("track", t, out)),
            _ => None,
        }
    }
    /// The household's assignment (not someone's own; see `api::eq_owner`).
    fn eq_household(&self) -> bool {
        let choice = self.body.get("for").and_then(|v| v.as_str()).map(str::to_string).or_else(|| self.qs.get("for").cloned());
        match choice.as_deref() {
            Some("everyone") => true,
            Some(_) => false,
            None => crate::permissions::allowed(self.s.zones.settings(), self.who, crate::permissions::Cap::Settings) || self.who.user().is_none(),
        }
    }
}

fn pick(v: &Value, p: Option<&str>) -> Value {
    match p {
        Some(k) => v.get(k).cloned().unwrap_or(Value::Null),
        None => v.clone(),
    }
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> anyhow::Result<T> + Send + 'static) -> anyhow::Result<T> {
    tokio::task::spawn_blocking(f).await.map_err(|e| anyhow::anyhow!("{e}"))?
}

/// The tracks a metadata change touches.
async fn meta_ids(c: &Ctx<'_>, matched: &str) -> Vec<i64> {
    match matched {
        "/api/tracks/{id}/meta" => c.id("id").into_iter().collect(),
        "/api/tracks/meta" => c.body.get("changes").and_then(|v| v.as_array()).map(|a| a.iter().filter_map(|x| x.get("id").and_then(|v| v.as_i64())).collect()).unwrap_or_default(),
        _ => match c.id("id") {
            Some(album) => {
                let lib = c.s.lib.clone();
                blocking(move || lib.album_track_ids(album)).await.unwrap_or_default()
            }
            None => vec![],
        },
    }
}

async fn meta_snapshot(s: &AppState, ids: &[i64]) -> Value {
    let lib = s.lib.clone();
    let ids = ids.to_vec();
    let tracks = blocking(move || {
        Ok(ids.iter().filter_map(|&id| lib.track_meta(id).ok().flatten()).map(|m| json!({ "id": m.id, "album_id": m.album_id, "current": m.current, "edited": m.edited })).collect::<Vec<_>>())
    })
    .await
    .unwrap_or_default();
    json!({ "tracks": tracks })
}

fn cover_snapshot(s: &AppState, album: i64) -> (Value, Option<Vec<u8>>) {
    let info = s.lib.cover_info(album).ok();
    let own = s.lib.custom_cover(album).ok().flatten();
    let title = s.lib.album_artist_title(album).ok().flatten().map(|(_, t)| t).unwrap_or_default();
    let hash = own.as_ref().map(|(d, _)| ring::digest::digest(&ring::digest::SHA256, d).as_ref().iter().map(|b| format!("{b:02x}")).collect::<String>());
    (
        json!({ "album_id": album, "album": title, "custom": info.as_ref().is_some_and(|i| i.custom), "source": info.as_ref().and_then(|i| i.source.clone()), "v": info.and_then(|i| i.v), "hash": hash }),
        own.map(|(d, _)| d),
    )
}

fn item_tag_ids(s: &AppState, kind: &str, id: i64) -> Value {
    let tags = s.lib.item_tags(kind, id).map(|t| t.tags).unwrap_or_default();
    json!({ "kind": kind, "id": id, "tags": tags.iter().map(|t| json!({ "id": t.id, "name": t.name })).collect::<Vec<_>>() })
}

fn tag_fields(s: &AppState, id: i64) -> Value {
    match s.lib.tag(id).ok().flatten() {
        Some(t) => json!({ "id": t.id, "name": t.name, "category_id": t.category_id, "color": t.color, "icon": t.icon, "description": t.description, "links": t.links }),
        None => Value::Null,
    }
}

fn eq_assignment(kind: &str, id: i64, output: &str) -> Value {
    crate::eqassign::list(kind, id, None)
        .ok()
        .and_then(|l| l.into_iter().find(|a| a.output_id == output && a.owner.is_none()))
        .map(|a| json!({ "kind": kind, "id": id, "output_id": output, "preset_id": a.preset_id, "label": a.label, "eq": a.eq, "mode": a.mode }))
        .unwrap_or_else(|| json!({ "kind": kind, "id": id, "output_id": output, "none": true }))
}

fn preset(s: &AppState, id: i64) -> Value {
    s.zones.settings().eq_preset(id).map(|p| json!({ "id": p.id, "name": p.name, "eq": p.eq })).unwrap_or(Value::Null)
}

fn playlist_snapshot(s: &AppState, id: i64) -> Value {
    match s.lib.playlist_entries(id).ok().flatten() {
        Some((p, entries)) => {
            json!({ "id": p.id, "name": p.name, "owner": p.owner, "visibility": p.visibility, "track_ids": entries.iter().map(|e| e.track.id).filter(|id| *id > 0).collect::<Vec<_>>() })
        }
        None => Value::Null,
    }
}

/// Reads the state a change is about (before, or after).
async fn snapshot(c: &Ctx<'_>, snap: Snap, matched: &str, ids: &[i64]) -> (Value, Option<Vec<u8>>) {
    let s = c.s;
    match snap {
        // a tag about to be deleted: its name for the entry
        Snap::Sent if matched == "/api/tags/{id}" => (c.id("id").map(|id| tag_fields(s, id)).unwrap_or(Value::Null), None),
        Snap::Sent | Snap::TagCreate | Snap::PresetCreate => (Value::Null, None),
        Snap::PutBack { .. } => (call(c.who, Method::GET, &c.path, None).await.1, None),
        Snap::Meta => (meta_snapshot(s, ids).await, None),
        Snap::Cover => c.id("id").map(|a| cover_snapshot(s, a)).unwrap_or((Value::Null, None)),
        Snap::ItemTags => match (c.params.get("kind"), c.id("id")) {
            (Some(k), Some(id)) => (item_tag_ids(s, k, id), None),
            _ => (Value::Null, None),
        },
        Snap::Tag => (c.id("id").map(|id| tag_fields(s, id)).unwrap_or(Value::Null), None),
        Snap::EqAssign => (c.eq_target().map(|(k, id, o)| eq_assignment(k, id, &o)).unwrap_or(Value::Null), None),
        Snap::PresetEdit | Snap::PresetDelete => (c.id("id").map(|id| preset(s, id)).unwrap_or(Value::Null), None),
        Snap::PlaylistDelete => (c.id("id").map(|id| playlist_snapshot(s, id)).unwrap_or(Value::Null), None),
    }
}

fn output_name(s: &AppState, id: &str) -> String {
    s.zones.output(id).map(|o| o.info().name).unwrap_or_else(|| id.to_string())
}

fn album_title(s: &AppState, id: i64) -> String {
    s.lib.album_artist_title(id).ok().flatten().map(|(_, t)| t).unwrap_or_else(|| format!("album {id}"))
}

/// What the entry says, and where it links to.
fn describe(c: &Ctx<'_>, method: &Method, matched: &str, snap: Snap, before: &Value, after: &Value, answer: &Value) -> (String, Option<String>) {
    let s = c.s;
    let m = method.as_str();
    match snap {
        Snap::PutBack { .. } => {
            let what = match matched {
                "/api/settings/playback" => "the playback settings".to_string(),
                "/api/plays/settings" => "the listening history settings".into(),
                "/api/history/settings" => "the input history settings".into(),
                "/api/settings/recording" => "the recording settings".into(),
                "/api/settings/ripping" => "the ripping settings".into(),
                "/api/settings/import" => "the import settings".into(),
                "/api/permissions" => "the permissions".into(),
                "/api/zone-limits" => "the zone limits".into(),
                "/api/outputs/{id}/eq" => format!("the EQ of {}", c.params.get("id").map(|o| output_name(s, o)).unwrap_or_default()),
                _ => matched.to_string(),
            };
            let link = match matched {
                "/api/permissions" | "/api/zone-limits" => "#/settings/users".to_string(),
                "/api/outputs/{id}/eq" => format!("#/eq/{}", c.params.get("id").cloned().unwrap_or_default()),
                "/api/settings/import" | "/api/settings/recording" | "/api/settings/ripping" => "#/settings/import".into(),
                "/api/plays/settings" | "/api/history/settings" => "#/history".into(),
                _ => "#/settings/playback".into(),
            };
            (if m == "DELETE" { format!("removed {what}") } else { format!("changed {what}") }, Some(link))
        }
        Snap::Meta => {
            let tracks = after["tracks"].as_array().cloned().unwrap_or_default();
            let mut fields: BTreeSet<String> = BTreeSet::new();
            for (b, a) in before["tracks"].as_array().cloned().unwrap_or_default().iter().zip(tracks.iter()) {
                if let (Some(bc), Some(ac)) = (b["current"].as_object(), a["current"].as_object()) {
                    for (k, v) in ac {
                        if bc.get(k) != Some(v) {
                            fields.insert(k.replace('_', " "));
                        }
                    }
                }
            }
            let n = tracks.len();
            let first = tracks.first().map(|t| t["current"]["title"].as_str().unwrap_or("").to_string()).unwrap_or_default();
            let what = if matched == "/api/albums/{id}/meta" {
                format!("the album {}", before["tracks"][0]["current"]["album"].as_str().unwrap_or(""))
            } else if n == 1 {
                format!("\"{first}\"")
            } else {
                format!("{n} tracks")
            };
            let f = if fields.is_empty() { String::new() } else { format!(" ({})", fields.into_iter().collect::<Vec<_>>().join(", ")) };
            let link = tracks.first().and_then(|t| t["album_id"].as_i64()).map(|a| format!("#/album/{a}"));
            (format!("edited {what}{f}"), link)
        }
        Snap::Cover => {
            let album = before["album"].as_str().unwrap_or("").to_string();
            let link = before["album_id"].as_i64().map(|a| format!("#/album/{a}"));
            (if m == "DELETE" { format!("put back the original cover of {album}") } else { format!("changed the cover of {album}") }, link)
        }
        Snap::ItemTags => {
            let names =
                |v: &Value| v["tags"].as_array().map(|a| a.iter().map(|t| (t["id"].as_i64().unwrap_or(0), t["name"].as_str().unwrap_or("").to_string())).collect::<Vec<_>>()).unwrap_or_default();
            let (b, a) = (names(before), names(after));
            let added: Vec<String> = a.iter().filter(|x| !b.contains(x)).map(|x| x.1.clone()).collect();
            let removed: Vec<String> = b.iter().filter(|x| !a.contains(x)).map(|x| x.1.clone()).collect();
            let kind = c.params.get("kind").cloned().unwrap_or_default();
            let id = c.id("id").unwrap_or(0);
            let item = match kind.as_str() {
                "album" => album_title(s, id),
                "track" => s.lib.track(id).ok().flatten().map(|t| format!("\"{}\"", t.title)).unwrap_or_else(|| format!("track {id}")),
                _ => format!("{kind} {id}"),
            };
            let link = match kind.as_str() {
                "album" => Some(format!("#/album/{id}")),
                "playlist" => Some(format!("#/playlist/{id}")),
                _ => None,
            };
            let text = if !added.is_empty() {
                format!("tagged {item} with {}", added.join(", "))
            } else if !removed.is_empty() {
                format!("removed the tag {} from {item}", removed.join(", "))
            } else {
                format!("changed the tags of {item}")
            };
            (text, link)
        }
        Snap::Tag => {
            let (bn, an) = (before["name"].as_str().unwrap_or(""), after["name"].as_str().unwrap_or(""));
            let text = if bn != an { format!("renamed the tag \"{bn}\" to \"{an}\"") } else { format!("changed the tag \"{an}\"") };
            (text, c.id("id").map(|id| format!("#/tag/{id}")))
        }
        Snap::TagCreate => (format!("made the tag \"{}\"", answer["name"].as_str().unwrap_or("")), answer["id"].as_i64().map(|id| format!("#/tag/{id}"))),
        Snap::EqAssign => {
            let kind = before["kind"].as_str().unwrap_or("album");
            let id = before["id"].as_i64().unwrap_or(0);
            let out = output_name(s, before["output_id"].as_str().unwrap_or(""));
            let what = if kind == "album" { album_title(s, id) } else { s.lib.track(id).ok().flatten().map(|t| format!("\"{}\"", t.title)).unwrap_or_default() };
            let link = if kind == "album" { Some(format!("#/album/{id}")) } else { s.lib.track(id).ok().flatten().map(|t| format!("#/album/{}", t.album_id)) };
            if after.get("none").is_some() {
                (format!("removed the EQ of {what} on {out}"), link)
            } else {
                (format!("set the EQ of {what} on {out} to {}", after["label"].as_str().unwrap_or("")), link)
            }
        }
        Snap::PresetCreate => (format!("made the EQ preset \"{}\"", answer["name"].as_str().unwrap_or("")), Some("#/settings/eqpresets".into())),
        Snap::PresetEdit => (format!("changed the EQ preset \"{}\"", before["name"].as_str().unwrap_or("")), Some("#/settings/eqpresets".into())),
        Snap::PresetDelete => (format!("deleted the EQ preset \"{}\"", before["name"].as_str().unwrap_or("")), Some("#/settings/eqpresets".into())),
        Snap::PlaylistDelete => (format!("deleted the playlist \"{}\"", before["name"].as_str().unwrap_or("")), None),
        Snap::Sent => {
            let verb = match m {
                "POST" => "",
                "PUT" | "PATCH" => "changed ",
                "DELETE" => "deleted ",
                _ => "",
            };
            let what = match matched {
                "/api/users" => format!("added {}", c.body["name"].as_str().unwrap_or("someone")),
                "/api/users/{id}" => {
                    let name = c.id("id").and_then(|id| crate::users::get(s.zones.settings(), id).ok().flatten()).map(|u| u.name).unwrap_or_else(|| "someone".into());
                    if m == "DELETE" {
                        format!("deleted {name}")
                    } else {
                        format!("changed {name}: {}", c.body.as_object().map(|o| o.keys().cloned().collect::<Vec<_>>().join(", ")).unwrap_or_default())
                    }
                }
                "/api/users/{id}/sessions" => "ended someone's logins".into(),
                "/api/devices" => format!("added a device token ({})", c.body["label"].as_str().unwrap_or("")),
                "/api/devices/{id}" => "revoked a device token".into(),
                "/api/settings/access" => "changed who may listen without logging in".into(),
                "/api/plays" | "/api/plays/{id}" => "deleted plays from the listening history".into(),
                "/api/history" | "/api/history/{id}" => "deleted from an input's history".into(),
                "/api/library/scan" => "started a library scan".into(),
                "/api/tracks/write" => "wrote metadata to files".into(),
                "/api/tags/{id}" => format!("deleted the tag \"{}\"", before["name"].as_str().unwrap_or("")),
                "/api/tags/{id}/merge" => "merged tags".into(),
                _ => sent_summary(c, m, matched).unwrap_or_else(|| format!("{verb}{}", plain_path(c, matched)).trim().to_string()),
            };
            let link = if matched.starts_with("/api/users") || matched.starts_with("/api/devices") || matched == "/api/settings/access" {
                Some("#/settings/users".to_string())
            } else if matched.starts_with("/api/bridges") || matched.starts_with("/api/outputs") {
                Some("#/settings/devices".to_string())
            } else {
                None
            };
            (what, link)
        }
    }
}

/// What a logged request did, in words, naming the speaker, bridge, input or setting it was
/// about ("changed the room correction of Living room"). None: not one of these.
fn sent_summary(c: &Ctx<'_>, m: &str, matched: &str) -> Option<String> {
    let s = c.s;
    let del = m == "DELETE";
    let out = || c.out_name.clone().or_else(|| c.params.get("id").map(|o| output_name(s, o))).unwrap_or_else(|| "a speaker".into());
    let bridge = || c.params.get("id").map(|b| crate::bridge::name_of(b)).unwrap_or_else(|| "a bridge".into());
    let input = || c.params.get("id").map(|i| crate::capture::get(i).map(|x| x.name.clone()).unwrap_or_else(|| i.clone())).unwrap_or_else(|| "an input".into());
    let on = |k: &str| c.body[k].as_bool();
    Some(match matched {
        "/api/outputs/{id}/correction" => {
            if del {
                format!("removed the room correction of {}", out())
            } else {
                format!("changed the room correction of {}", out())
            }
        }
        "/api/outputs/{id}/correction/fir" => {
            if del {
                format!("removed the correction filter of {}", out())
            } else {
                format!("installed a correction filter on {}", out())
            }
        }
        "/api/outputs/{id}/test-tone" => {
            if del {
                format!("stopped the test tone on {}", out())
            } else {
                format!("played a test tone on {}", out())
            }
        }
        "/api/outputs/{id}/calibration" | "/api/outputs/{id}/calibration/result" => format!("calibrated the delay of {}", out()),
        "/api/outputs/{id}/sync-offset" => format!("changed the sync offset of {}", out()),
        "/api/outputs/{id}/range" => format!("changed the volume range of {}", out()),
        "/api/outputs/{id}/volume" => match c.body["volume"].as_u64() {
            Some(v) => format!("set the volume of {} to {v}", out()),
            None => format!("changed the volume of {}", out()),
        },
        "/api/outputs/{id}/name" => match c.body["name"].as_str().filter(|n| !n.is_empty()) {
            Some(n) => format!("renamed {} to \"{n}\"", out()),
            None => format!("gave {} its own name back", out()),
        },
        "/api/outputs/{id}/enabled" => match on("enabled") {
            Some(true) => format!("showed {}", out()),
            Some(false) => format!("hid {}", out()),
            None => format!("changed {}", out()),
        },
        "/api/bridges/{id}" => {
            if del {
                format!("forgot the bridge {}", bridge())
            } else {
                format!("changed the bridge {}", bridge())
            }
        }
        "/api/bridges/{id}/devices/{dev}" => format!("changed a sound card of the bridge {}", bridge()),
        "/api/bridges/{id}/display" => format!("changed the screen of the bridge {}", bridge()),
        "/api/bridges/{id}/controls" => format!("changed the buttons and knob of the bridge {}", bridge()),
        "/api/bridges/{id}/power" => match c.body["action"].as_str() {
            Some("reboot" | "restart") => format!("restarted the bridge {}", bridge()),
            Some("shutdown" | "poweroff") => format!("shut down the bridge {}", bridge()),
            _ => format!("restarted or shut down the bridge {}", bridge()),
        },
        "/api/bridges/{id}/update" => format!("updated the bridge {}", bridge()),
        "/api/inputs/{id}/enabled" => match on("enabled") {
            Some(true) => format!("switched on the input {}", input()),
            Some(false) => format!("switched off the input {}", input()),
            None => format!("changed the input {}", input()),
        },
        "/api/inputs/{id}/name" => format!("renamed the input {}", input()),
        "/api/inputs/{id}/recognition" => format!("changed what recognises the input {}", input()),
        "/api/recognition" => "changed the recognition settings".into(),
        _ if matched.starts_with("/api/sonos") => "changed the Sonos setup".into(),
        _ if matched.starts_with("/api/services/") => {
            let svc = matched.trim_start_matches("/api/services/").split('/').next().unwrap_or("");
            let svc = c.params.get(svc.trim_matches(['{', '}'])).cloned().unwrap_or_else(|| svc.to_string());
            let name = match svc.as_str() {
                "tidal" => "TIDAL".to_string(),
                "spotify" => "Spotify".into(),
                "radio" => "radio".into(),
                other => other.to_string(),
            };
            if del { format!("removed the {name} account") } else { format!("changed the {name} settings") }
        }
        _ if matched.starts_with("/api/settings/") => {
            let what = matched.trim_start_matches("/api/settings/").replace(['-', '_', '/'], " ");
            let what = match what.as_str() {
                "discogs" => "Discogs".to_string(),
                "snapcast" => "Snapcast server".into(),
                other => other.to_string(),
            };
            format!("changed the {what} settings")
        }
        _ => return None,
    })
}

/// A route as words, its `{id}` parts replaced by what they name where that is known (a
/// speaker's name), the rest dropped: the fallback for requests without their own summary.
fn plain_path(c: &Ctx<'_>, matched: &str) -> String {
    matched
        .trim_start_matches("/api/")
        .split('/')
        .filter_map(|part| match part.strip_prefix('{').and_then(|p| p.strip_suffix('}')) {
            Some(k) => c.params.get(k).map(|v| if matched.starts_with("/api/outputs") && k == "id" { output_name(c.s, v) } else { v.clone() }),
            None => Some(part.replace(['-', '_'], " ")),
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn is_undoable(snap: Snap, before: &Value) -> bool {
    !matches!(snap, Snap::Sent) && !(matches!(snap, Snap::PlaylistDelete | Snap::PresetDelete | Snap::Tag) && before.is_null())
}

/// The middleware: logs what it knows about (writes by people let in, that succeeded).
pub async fn layer(State(s): State<AppState>, req: Request, next: Next) -> Response {
    let method = req.method().clone();
    if method == Method::GET || method == Method::HEAD || (req.extensions().get::<Internal>().is_some() && req.extensions().get::<Logged>().is_none()) {
        return next.run(req).await;
    }
    let Some(matched) = req.extensions().get::<axum::extract::MatchedPath>().map(|m| m.as_str().to_string()) else { return next.run(req).await };
    let Some(rc) = recipe(&method, &matched) else { return next.run(req).await };
    let Some(who) = req.extensions().get::<Who>().cloned() else { return next.run(req).await };
    if matches!(who, Who::Nobody) {
        return next.run(req).await;
    }
    let path = req.uri().path().to_string();
    let query = req.uri().query().map(str::to_string);
    // the body: read it (it goes on to the route as it was)
    let (parts, body) = req.into_parts();
    let bytes = match axum::body::to_bytes(body, 16 << 20).await {
        Ok(b) => b,
        Err(_) => return (StatusCode::PAYLOAD_TOO_LARGE, Json(json!({ "error": "too large" }))).into_response(),
    };
    let json_body: Value =
        if parts.headers.get("content-type").is_some_and(|v| v.to_str().unwrap_or("").starts_with("application/json")) { serde_json::from_slice(&bytes).unwrap_or(Value::Null) } else { Value::Null };
    let params = path_params(&matched, &path);
    let out_name = if matched.starts_with("/api/outputs/{id}") { params.get("id").map(|o| output_name(&s, o)) } else { None };
    let ctx = Ctx { s: &s, who: &who, params, qs: query_params(query.as_deref()), path, query, body: json_body, out_name };
    // the EQ: only the household's (someone's own EQ is theirs)
    if rc.snap == Snap::EqAssign && !ctx.eq_household() {
        return next.run(Request::from_parts(parts, Body::from(bytes))).await;
    }
    let ids = if rc.snap == Snap::Meta { meta_ids(&ctx, &matched).await } else { vec![] };
    let (before, blob) = snapshot(&ctx, rc.snap, &matched, &ids).await;
    let res = next.run(Request::from_parts(parts, Body::from(bytes.clone()))).await;
    if !res.status().is_success() {
        return res;
    }
    // the answer (some recipes need the id it gives)
    let (rparts, rbody) = res.into_parts();
    let rbytes = axum::body::to_bytes(rbody, 32 << 20).await.unwrap_or_default();
    let answer: Value = serde_json::from_slice(&rbytes).unwrap_or(Value::Null);
    let (after, _) = match rc.snap {
        Snap::TagCreate | Snap::PresetCreate => (answer.clone(), None),
        Snap::PresetDelete | Snap::PlaylistDelete => (Value::Null, None),
        snap => snapshot(&ctx, snap, &matched, &ids).await,
    };
    let (summary, link) = describe(&ctx, &method, &matched, rc.snap, &before, &after, &answer);
    let sent = if bytes.len() <= 64 * 1024 && !ctx.body.is_null() { Some(redact(&ctx.body).to_string()) } else { None };
    let kind = format!("{:?}", rc.snap).split([' ', '{']).next().unwrap_or("Sent").to_string();
    let undoable = is_undoable(rc.snap, &before);
    let entry = (who.user().map(|u| u.id), crate::activity::name_of(&who), rc.area, kind, summary, link, method.to_string(), ctx.uri(), sent, before, after, blob, undoable);
    let settings = s.zones.settings();
    if let Err(e) = insert(settings, entry) {
        tracing::warn!("change log: {e}");
    }
    Response::from_parts(rparts, Body::from(rbytes))
}

type NewEntry = (Option<i64>, String, &'static str, String, String, Option<String>, String, String, Option<String>, Value, Value, Option<Vec<u8>>, bool);

fn insert(settings: &crate::settings::Settings, e: NewEntry) -> anyhow::Result<()> {
    let (user_id, who, area, kind, summary, link, method, path, sent, before, after, blob, undoable) = e;
    let at = chrono::Utc::now().timestamp_millis();
    let c = settings.conn();
    c.execute(
        "INSERT INTO changelog (at, user_id, who, area, kind, summary, link, method, path, sent, before, after, blob, undoable) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
        params![at, user_id, who, area, kind, summary, link, method, path, sent, (!before.is_null()).then(|| before.to_string()), (!after.is_null()).then(|| after.to_string()), blob, undoable],
    )?;
    let id = c.last_insert_rowid();
    if id % 100 == 0 {
        let days: i64 = settings.kv("changelog_days").and_then(|d| d.parse().ok()).unwrap_or(365);
        drop(c);
        settings.conn().execute("DELETE FROM changelog WHERE at < ?1", [at - days * 86_400_000])?;
    }
    Ok(())
}

#[derive(Debug, Clone, Serialize)]
pub struct Entry {
    pub id: i64,
    pub at: i64,
    pub user_id: Option<i64>,
    pub who: String,
    pub area: String,
    pub kind: String,
    pub summary: String,
    pub link: Option<String>,
    pub method: String,
    pub path: String,
    pub sent: Option<Value>,
    pub before: Option<Value>,
    pub after: Option<Value>,
    pub undoable: bool,
    pub undone_at: Option<i64>,
    pub undone_by: Option<String>,
}

const COLS: &str = "id, at, user_id, who, area, kind, summary, link, method, path, sent, before, after, undoable, undone_at, undone_by";

fn row(r: &rusqlite::Row) -> rusqlite::Result<Entry> {
    let j = |s: Option<String>| s.and_then(|s| serde_json::from_str(&s).ok());
    Ok(Entry {
        id: r.get(0)?,
        at: r.get(1)?,
        user_id: r.get(2)?,
        who: r.get(3)?,
        area: r.get(4)?,
        kind: r.get(5)?,
        summary: r.get(6)?,
        link: r.get(7)?,
        method: r.get(8)?,
        path: r.get(9)?,
        sent: j(r.get(10)?),
        before: j(r.get(11)?),
        after: j(r.get(12)?),
        undoable: r.get::<_, i64>(13)? != 0,
        undone_at: r.get(14)?,
        undone_by: r.get(15)?,
    })
}

#[derive(Deserialize)]
pub struct ListQuery {
    user: Option<i64>,
    area: Option<String>,
    from: Option<i64>,
    to: Option<i64>,
    before: Option<i64>,
    limit: Option<i64>,
}

/// `GET /api/changelog` (admins): newest first, filtered by person, area and time.
pub async fn list(State(s): State<AppState>, Extension(who): Extension<Who>, Query(q): Query<ListQuery>) -> ApiResult<Value> {
    crate::permissions::require(s.zones.settings(), &who, crate::permissions::Cap::Users)?;
    let entries = (|| -> anyhow::Result<Vec<Entry>> {
        let c = s.zones.settings().conn();
        let mut st = c.prepare(&format!(
            "SELECT {COLS} FROM changelog WHERE (?1 IS NULL OR user_id = ?1) AND (?2 IS NULL OR area = ?2) AND (?3 IS NULL OR at >= ?3)
               AND (?4 IS NULL OR at < ?4) AND (?5 IS NULL OR id < ?5) ORDER BY id DESC LIMIT ?6"
        ))?;
        let r = st.query_map(params![q.user, q.area, q.from, q.to, q.before, q.limit.unwrap_or(100).clamp(1, 500)], row)?;
        Ok(r.collect::<rusqlite::Result<_>>()?)
    })()?;
    let days: i64 = s.zones.settings().kv("changelog_days").and_then(|d| d.parse().ok()).unwrap_or(365);
    Ok(Json(json!({ "entries": entries, "days": days })))
}

#[derive(Deserialize)]
pub struct DaysBody {
    days: i64,
}

/// `PUT /api/changelog/settings` (admins): how long entries are kept (30 days to 10 years).
pub async fn set_days(State(s): State<AppState>, Extension(who): Extension<Who>, Json(b): Json<DaysBody>) -> ApiResult<Value> {
    crate::permissions::require(s.zones.settings(), &who, crate::permissions::Cap::Users)?;
    if !(30..=3650).contains(&b.days) {
        return Err(ApiError(StatusCode::BAD_REQUEST, "keep it between 30 days and 10 years".into()));
    }
    s.zones.settings().set_kv("changelog_days", &b.days.to_string())?;
    Ok(Json(json!({ "days": b.days })))
}

fn conflict() -> ApiError {
    ApiError(StatusCode::CONFLICT, "it changed since; undo the later change first".into())
}

fn bad(msg: &str) -> ApiError {
    ApiError(StatusCode::CONFLICT, msg.into())
}

async fn ok_or(r: (StatusCode, Value)) -> Result<Value, ApiError> {
    if r.0.is_success() { Ok(r.1) } else { Err(ApiError(r.0, r.1.get("error").and_then(|e| e.as_str()).unwrap_or("undo failed").to_string())) }
}

/// `POST /api/changelog/{id}/undo` (admins).
pub async fn undo(State(s): State<AppState>, Extension(who): Extension<Who>, Path(id): Path<i64>) -> ApiResult<Value> {
    crate::permissions::require(s.zones.settings(), &who, crate::permissions::Cap::Users)?;
    let (e, blob): (Entry, Option<Vec<u8>>) = {
        let c = s.zones.settings().conn();
        c.query_row(&format!("SELECT {COLS}, blob FROM changelog WHERE id = ?1"), [id], |r| Ok((row(r)?, r.get(16)?)))
            .optional()
            .map_err(anyhow::Error::from)?
            .ok_or_else(|| crate::api::not_found("change"))?
    };
    if e.undone_at.is_some() {
        return Err(bad("that was undone already"));
    }
    if !e.undoable {
        return Err(bad("this kind of change can't be undone"));
    }
    let before = e.before.clone().unwrap_or(Value::Null);
    let after = e.after.clone().unwrap_or(Value::Null);
    let path = e.path.split('?').next().unwrap_or("").to_string();
    match e.kind.as_str() {
        "PutBack" => {
            let (pk, delete_when_null) = match path.as_str() {
                "/api/settings/import" => (Some("settings"), false),
                "/api/permissions" => (Some("matrix"), false),
                p if p.starts_with("/api/outputs/") => (Some("eq"), true),
                _ => (None, false),
            };
            let now = call(&who, Method::GET, &path, None).await.1;
            if pick(&now, pk) != pick(&after, pk) {
                return Err(conflict());
            }
            let old = pick(&before, pk);
            if old.is_null() && delete_when_null {
                ok_or(call(&who, Method::DELETE, &path, None).await).await?;
            } else {
                ok_or(call(&who, Method::PUT, &path, Some(&old)).await).await?;
            }
        }
        "Meta" => {
            let ids: Vec<i64> = before["tracks"].as_array().map(|a| a.iter().filter_map(|t| t["id"].as_i64()).collect()).unwrap_or_default();
            if meta_snapshot(&s, &ids).await != after {
                return Err(conflict());
            }
            let afters: HashMap<i64, &Value> = after["tracks"].as_array().map(|a| a.iter().filter_map(|t| t["id"].as_i64().map(|i| (i, t))).collect()).unwrap_or_default();
            let changes: Vec<Value> = before["tracks"]
                .as_array()
                .cloned()
                .unwrap_or_default()
                .iter()
                .map(|t| {
                    let edited: Vec<String> = t["edited"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default();
                    let set: Map<String, Value> = edited.iter().map(|f| (f.clone(), t["current"][f].clone())).collect();
                    let now_edited: Vec<String> =
                        afters.get(&t["id"].as_i64().unwrap_or(0)).and_then(|a| a["edited"].as_array()).map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect()).unwrap_or_default();
                    let reset: Vec<String> = now_edited.into_iter().filter(|f| !edited.contains(f)).collect();
                    json!({ "id": t["id"], "set": set, "reset": reset })
                })
                .collect();
            ok_or(call(&who, Method::PATCH, "/api/tracks/meta", Some(&json!({ "changes": changes }))).await).await?;
        }
        "Cover" => {
            let album = before["album_id"].as_i64().unwrap_or(0);
            let (now, _) = cover_snapshot(&s, album);
            // the same picture as after the change (a later change undone gives a new version)
            if now["custom"] != after["custom"] || now["hash"] != after["hash"] {
                return Err(conflict());
            }
            let lib = s.lib.clone();
            let custom = before["custom"].as_bool().unwrap_or(false);
            let source = before["source"].as_str().unwrap_or("upload").to_string();
            let v = blocking(move || match (custom, blob) {
                (true, Some(data)) => lib.set_album_cover(album, &data, &source),
                _ => Ok(lib.restore_album_cover(album)?.unwrap_or(0)),
            })
            .await?;
            let _ = s.events.send(crate::events::Event::CoverChanged { album_id: album, v });
        }
        "ItemTags" => {
            let kind = before["kind"].as_str().unwrap_or("").to_string();
            let item = before["id"].as_i64().unwrap_or(0);
            if item_tag_ids(&s, &kind, item) != after {
                return Err(conflict());
            }
            let ids = |v: &Value| v["tags"].as_array().map(|a| a.iter().filter_map(|t| t["id"].as_i64()).collect::<BTreeSet<_>>()).unwrap_or_default();
            let (b, a) = (ids(&before), ids(&after));
            for t in a.difference(&b) {
                ok_or(call(&who, Method::DELETE, &format!("/api/tags/of/{kind}/{item}/{t}"), None).await).await?;
            }
            for t in b.difference(&a) {
                ok_or(call(&who, Method::POST, &format!("/api/tags/of/{kind}/{item}"), Some(&json!({ "id": t }))).await).await?;
            }
        }
        "Tag" => {
            let tid = before["id"].as_i64().unwrap_or(0);
            if tag_fields(&s, tid) != after {
                return Err(conflict());
            }
            let body = json!({ "name": before["name"], "category_id": before["category_id"], "color": before["color"], "icon": before["icon"], "description": before["description"], "links": before["links"] });
            ok_or(call(&who, Method::PATCH, &format!("/api/tags/{tid}"), Some(&body)).await).await?;
        }
        "TagCreate" => {
            let tid = after["id"].as_i64().unwrap_or(0);
            if tag_fields(&s, tid).is_null() {
                return Err(bad("that tag is gone already"));
            }
            ok_or(call(&who, Method::DELETE, &format!("/api/tags/{tid}"), None).await).await?;
        }
        "EqAssign" => {
            let kind = before["kind"].as_str().unwrap_or("album").to_string();
            let item = before["id"].as_i64().unwrap_or(0);
            let out = before["output_id"].as_str().unwrap_or("").to_string();
            if eq_assignment(&kind, item, &out) != after {
                return Err(conflict());
            }
            if before.get("none").is_some() {
                let uri = format!("/api/eq/assignments?{kind}_id={item}&output_id={}&for=everyone", urlencode(&out));
                ok_or(call(&who, Method::DELETE, &uri, None).await).await?;
            } else {
                let mut body = json!({ format!("{kind}_id"): item, "output_id": out, "mode": before["mode"], "for": "everyone", "eq": before["eq"], "label": before["label"] });
                if let Some(p) = before["preset_id"].as_i64().filter(|p| s.zones.settings().eq_preset(*p).is_some()) {
                    body["preset_id"] = json!(p);
                }
                ok_or(call(&who, Method::PUT, "/api/eq/assignments", Some(&body)).await).await?;
            }
        }
        "PresetCreate" => {
            let pid = after["id"].as_i64().unwrap_or(0);
            if preset(&s, pid).is_null() {
                return Err(bad("that preset is gone already"));
            }
            ok_or(call(&who, Method::DELETE, &format!("/api/eq/presets/{pid}"), None).await).await?;
        }
        "PresetEdit" => {
            let pid = before["id"].as_i64().unwrap_or(0);
            if preset(&s, pid) != after {
                return Err(conflict());
            }
            ok_or(call(&who, Method::PATCH, &format!("/api/eq/presets/{pid}"), Some(&json!({ "name": before["name"], "eq": before["eq"] }))).await).await?;
        }
        "PresetDelete" => {
            ok_or(call(&who, Method::POST, "/api/eq/presets", Some(&json!({ "name": before["name"], "eq": before["eq"] }))).await).await?;
        }
        "PlaylistDelete" => {
            if chrono::Utc::now().timestamp_millis() - e.at > 30 * 86_400_000 {
                return Err(bad("deleted playlists can be brought back for 30 days"));
            }
            let ids: Vec<i64> = before["track_ids"].as_array().map(|a| a.iter().filter_map(|x| x.as_i64()).collect()).unwrap_or_default();
            let (name, owner, vis) = (before["name"].as_str().unwrap_or("Playlist").to_string(), before["owner"].as_i64(), before["visibility"].as_str().unwrap_or("shared").to_string());
            let lib = s.lib.clone();
            let pid = blocking(move || lib.create_playlist_by(&name, &ids, owner, &vis)).await?;
            let _ = s.events.send(crate::events::Event::PlaylistChanged { id: pid });
        }
        _ => return Err(bad("this kind of change can't be undone")),
    }
    let by = crate::activity::name_of(&who);
    {
        let c = s.zones.settings().conn();
        c.execute("UPDATE changelog SET undone_at = ?2, undone_by = ?3 WHERE id = ?1", params![id, chrono::Utc::now().timestamp_millis(), by]).map_err(anyhow::Error::from)?;
    }
    insert(
        s.zones.settings(),
        (
            who.user().map(|u| u.id),
            by,
            area_static(&e.area),
            "Undo".into(),
            format!("undid: {} ({})", e.summary, e.who),
            e.link.clone(),
            "POST".into(),
            format!("/api/changelog/{id}/undo"),
            None,
            Value::Null,
            Value::Null,
            None,
            false,
        ),
    )?;
    Ok(Json(json!({ "undone": id })))
}

fn area_static(a: &str) -> &'static str {
    ["metadata", "covers", "tags", "eq", "settings", "devices", "people", "permissions", "history", "playlists"].into_iter().find(|x| *x == a).unwrap_or("settings")
}

fn urlencode(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recipes_params_and_secrets() {
        assert_eq!(recipe(&Method::PATCH, "/api/tracks/meta").map(|r| r.snap), Some(Snap::Meta));
        assert_eq!(recipe(&Method::PUT, "/api/permissions").map(|r| r.area), Some("permissions"));
        assert_eq!(recipe(&Method::POST, "/api/users").map(|r| r.snap), Some(Snap::Sent));
        assert!(recipe(&Method::POST, "/api/zones/{id}/control").is_none(), "playing isn't logged");
        assert!(recipe(&Method::POST, "/api/playlists/{id}/tracks").is_none());
        let p = path_params("/api/tags/of/{kind}/{id}/{tag}", "/api/tags/of/album/3/9");
        assert_eq!((p["kind"].as_str(), p["id"].as_str(), p["tag"].as_str()), ("album", "3", "9"));
        assert_eq!(path_params("/api/outputs/{id}/eq", "/api/outputs/null%3A0/eq")["id"], "null:0");
        let r = redact(&json!({ "name": "Uma", "password": "x", "pin": null, "nested": { "api_key": "k" } }));
        assert_eq!(r, json!({ "name": "Uma", "password": "(hidden)", "pin": null, "nested": { "api_key": "(hidden)" } }));
    }
}
