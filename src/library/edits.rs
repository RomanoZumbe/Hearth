//! Metadata edits: the user's own values for a track's tags, kept in the database (keyed by
//! file path, so they survive rescans) and applied by the scan right after the file is read.
//! The music files are never touched here. When an edit regroups an album (new title or album
//! artist), what hangs on the album's key (tags, favourites, its own cover, looked-up genres)
//! moves along.

use std::collections::HashMap;
use std::path::Path;

use anyhow::{anyhow, bail, Result};
use rusqlite::{params, Connection, OptionalExtension, Transaction};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::scan::Meta;
use super::{art_key, Library};

/// The fields that can be edited.
pub const FIELDS: [&str; 8] = ["title", "artist", "album", "album_artist", "track_no", "disc_no", "year", "genre"];
/// Fields that belong to the album (the album editor sets them for all its tracks).
pub const ALBUM_FIELDS: [&str; 4] = ["album", "album_artist", "year", "genre"];

/// path → the edited fields (JSON values as stored).
pub type Edits = HashMap<String, Map<String, Value>>;

pub(super) fn migrate(c: &Connection) -> rusqlite::Result<()> {
    c.execute_batch(
        "CREATE TABLE IF NOT EXISTS track_edits (
             path       TEXT PRIMARY KEY,
             fields     TEXT NOT NULL,          -- JSON object: field -> value (null clears)
             updated_at INTEGER NOT NULL
         );",
    )
}

pub(super) fn load(c: &Connection) -> Result<Edits> {
    let mut st = c.prepare("SELECT path, fields FROM track_edits")?;
    let rows = st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
    let mut out = Edits::new();
    for r in rows {
        let (p, f) = r?;
        if let Ok(Value::Object(m)) = serde_json::from_str(&f) {
            out.insert(p, m);
        }
    }
    Ok(out)
}

fn text(v: &Value) -> Option<String> {
    v.as_str().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string)
}

/// Apply a track's edits to what was read from its file.
pub(super) fn apply(m: &mut Meta, e: &Map<String, Value>) {
    if let Some(t) = e.get("title").and_then(text) {
        m.title = t;
    }
    // The album artist stays the file's (its tag, or the file's own artist) unless it is edited
    // itself: changing one guest track's artist doesn't move the album.
    if let Some(a) = e.get("artist").and_then(text) {
        m.artist = a;
    }
    if let Some(a) = e.get("album").and_then(text) {
        m.album = a;
    }
    if let Some(a) = e.get("album_artist").and_then(text) {
        m.album_artist = a;
    }
    if let Some(v) = e.get("track_no") {
        m.track_no = v.as_u64().map(|n| n as u32);
    }
    if let Some(v) = e.get("disc_no") {
        m.disc_no = v.as_u64().map(|n| n as u32);
    }
    if let Some(v) = e.get("year") {
        m.year = v.as_u64().map(|n| n as u16);
        m.year_edited = true;
    }
    if let Some(v) = e.get("genre") {
        m.genre = text(v);
    }
}

/// Check and normalise a value for a field (`null` clears where a field may be empty).
fn check(field: &str, v: &Value) -> Result<Value> {
    match field {
        "title" | "artist" | "album" | "album_artist" => {
            let t = text(v).ok_or_else(|| anyhow!("{} can't be empty", label(field)))?;
            if t.chars().count() > 500 {
                bail!("{} is at most 500 characters", label(field));
            }
            Ok(Value::String(t))
        }
        "genre" => match v {
            Value::Null => Ok(Value::Null),
            _ => {
                let t = v.as_str().ok_or_else(|| anyhow!("genre: text"))?.trim().to_string();
                if t.chars().count() > 500 {
                    bail!("the genre is at most 500 characters");
                }
                Ok(if t.is_empty() { Value::Null } else { Value::String(t) })
            }
        },
        "track_no" | "disc_no" | "year" => {
            let n = match v {
                Value::Null => return Ok(Value::Null),
                Value::String(s) if s.trim().is_empty() => return Ok(Value::Null),
                Value::String(s) => s.trim().parse::<u64>().map_err(|_| anyhow!("{}: a number", label(field)))?,
                _ => v.as_u64().ok_or_else(|| anyhow!("{}: a whole number", label(field)))?,
            };
            let ok = if field == "year" { (1000..=9999).contains(&n) } else { (1..=9999).contains(&n) };
            if !ok {
                bail!("{}: {}", label(field), if field == "year" { "a year like 1977" } else { "a number from 1 to 9999" });
            }
            Ok(Value::from(n))
        }
        _ => bail!("{field} can't be edited"),
    }
}

fn label(field: &str) -> &'static str {
    match field {
        "title" => "the title",
        "artist" => "the artist",
        "album" => "the album",
        "album_artist" => "the album artist",
        "track_no" => "the track number",
        "disc_no" => "the disc number",
        "year" => "the year",
        _ => "the genre",
    }
}

/// One track's change: values to set, fields to reset to the file's.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct TrackChange {
    pub id: i64,
    #[serde(default)]
    pub set: Map<String, Value>,
    #[serde(default)]
    pub reset: Vec<String>,
}

/// A track's metadata: as shown, as in the file, and which fields are edited.
#[derive(Debug, Serialize)]
pub struct TrackMeta {
    pub id: i64,
    pub album_id: i64,
    pub current: Map<String, Value>,
    pub original: Map<String, Value>,
    pub edited: Vec<String>,
}

fn meta_map(m: &Meta) -> Map<String, Value> {
    let mut o = Map::new();
    o.insert("title".into(), m.title.clone().into());
    o.insert("artist".into(), m.artist.clone().into());
    o.insert("album".into(), m.album.clone().into());
    o.insert("album_artist".into(), m.album_artist.clone().into());
    o.insert("track_no".into(), m.track_no.map(Value::from).unwrap_or(Value::Null));
    o.insert("disc_no".into(), m.disc_no.map(Value::from).unwrap_or(Value::Null));
    o.insert("year".into(), m.year.map(Value::from).unwrap_or(Value::Null));
    o.insert("genre".into(), m.genre.clone().map(Value::from).unwrap_or(Value::Null));
    o
}

type RekeyHook = Box<dyn Fn(&str, &str) + Send + Sync>;
static REKEY_HOOK: std::sync::OnceLock<RekeyHook> = std::sync::OnceLock::new();

/// Called when an album's key changes (things kept outside the library, like EQ assignments).
pub fn set_rekey_hook(f: RekeyHook) {
    let _ = REKEY_HOOK.set(f);
}

/// Move what hangs on an album's key to its new key (where the new one has none).
fn rekey_album(tx: &Transaction<'_>, old: &str, new: &str) -> Result<()> {
    if old == new {
        return Ok(());
    }
    for table in ["tag_links", "tag_exclusions", "favorites"] {
        tx.execute(&format!("UPDATE OR IGNORE {table} SET key = ?2 WHERE kind = 'album' AND key = ?1"), params![old, new])?;
        tx.execute(&format!("DELETE FROM {table} WHERE kind = 'album' AND key = ?1"), [old])?;
    }
    tx.execute("UPDATE OR IGNORE album_covers SET key = ?2 WHERE key = ?1", params![old, new])?;
    if tx.query_row("SELECT 1 FROM album_genres WHERE album_key = ?1", [new], |_| Ok(())).optional()?.is_none() {
        tx.execute("UPDATE album_genres SET album_key = ?2 WHERE album_key = ?1", params![old, new])?;
    }
    Ok(())
}

fn album_key(tx: &Connection, album_id: i64) -> Result<Option<String>> {
    Ok(tx
        .query_row(
            "SELECT ar.name, al.title FROM albums al JOIN artists ar ON ar.id = al.artist_id WHERE al.id = ?1",
            [album_id],
            |r| Ok(art_key(&[&r.get::<_, String>(0)?, &r.get::<_, String>(1)?])),
        )
        .optional()?)
}

impl Library {
    /// A track's metadata with its edits (the file is read for the original values).
    pub fn track_meta(&self, id: i64) -> Result<Option<TrackMeta>> {
        let (path, album_id, fields): (String, i64, Option<String>) = {
            let c = self.conn.lock();
            let Some(row) = c
                .query_row("SELECT t.path, t.album_id, e.fields FROM tracks t LEFT JOIN track_edits e ON e.path = t.path WHERE t.id = ?1", [id], |r| {
                    Ok((r.get(0)?, r.get(1)?, r.get(2)?))
                })
                .optional()?
            else {
                return Ok(None);
            };
            row
        };
        let edits: Map<String, Value> = fields.and_then(|f| serde_json::from_str(&f).ok()).unwrap_or_default();
        let mut m = super::scan::read_meta(Path::new(&path))?;
        let original = meta_map(&m);
        apply(&mut m, &edits);
        let mut edited: Vec<String> = edits.keys().cloned().collect();
        edited.sort_by_key(|f| FIELDS.iter().position(|x| x == f));
        Ok(Some(TrackMeta { id, album_id, current: meta_map(&m), original, edited }))
    }

    /// Change several tracks' metadata at once (one transaction), then re-read them so the
    /// library shows it at once. Returns each track's album afterwards (`id → album id`).
    pub fn edit_tracks(&self, changes: &[TrackChange]) -> Result<HashMap<i64, i64>> {
        if changes.is_empty() {
            bail!("nothing to change");
        }
        if changes.len() > 5000 {
            bail!("at most 5000 tracks at once");
        }
        // check everything first
        let mut checked: Vec<(i64, Map<String, Value>, Vec<String>)> = Vec::new();
        for ch in changes {
            let mut set = Map::new();
            for (k, v) in &ch.set {
                set.insert(k.clone(), check(k, v)?);
            }
            for r in &ch.reset {
                if !FIELDS.contains(&r.as_str()) {
                    bail!("{r} can't be edited");
                }
            }
            checked.push((ch.id, set, ch.reset.clone()));
        }
        let mut c = self.conn.lock();
        let tx = c.transaction()?;
        let now = chrono::Utc::now().timestamp_millis();
        let mut paths = Vec::new();
        let mut before: HashMap<i64, Vec<i64>> = HashMap::new(); // old album → its edited tracks
        let mut old_keys: HashMap<i64, String> = HashMap::new();
        for (id, set, reset) in &checked {
            let (path, album_id): (String, i64) = tx
                .query_row("SELECT path, album_id FROM tracks WHERE id = ?1", [id], |r| Ok((r.get(0)?, r.get(1)?)))
                .optional()?
                .ok_or_else(|| anyhow!("no such track ({id})"))?;
            before.entry(album_id).or_default().push(*id);
            if let std::collections::hash_map::Entry::Vacant(e) = old_keys.entry(album_id) {
                if let Some(k) = album_key(&tx, album_id)? {
                    e.insert(k);
                }
            }
            let mut fields: Map<String, Value> = tx
                .query_row("SELECT fields FROM track_edits WHERE path = ?1", [&path], |r| r.get::<_, String>(0))
                .optional()?
                .and_then(|f| serde_json::from_str(&f).ok())
                .unwrap_or_default();
            for r in reset {
                fields.remove(r);
            }
            for (k, v) in set {
                fields.insert(k.clone(), v.clone());
            }
            if fields.is_empty() {
                tx.execute("DELETE FROM track_edits WHERE path = ?1", [&path])?;
            } else {
                tx.execute(
                    "INSERT OR REPLACE INTO track_edits(path, fields, updated_at) VALUES (?1, ?2, ?3)",
                    params![path, Value::Object(fields).to_string(), now],
                )?;
            }
            paths.push(path);
        }
        let edits = load(&tx)?;
        super::scan::reindex(&tx, &paths, &edits)?;
        let mut after = HashMap::new();
        for (id, _, _) in &checked {
            let a: i64 = tx.query_row("SELECT album_id FROM tracks WHERE id = ?1", [id], |r| r.get(0))?;
            after.insert(*id, a);
        }
        // an album that lost all its tracks to one other album: its key moves along
        let mut rekeyed: Vec<(String, String)> = Vec::new();
        for (old, ids) in &before {
            let gone = tx.query_row("SELECT COUNT(*) FROM tracks WHERE album_id = ?1", [old], |r| r.get::<_, i64>(0))? == 0;
            let targets: std::collections::HashSet<i64> = ids.iter().filter_map(|i| after.get(i).copied()).collect();
            if gone && targets.len() == 1 {
                let target = *targets.iter().next().unwrap();
                if let (Some(ok), Some(nk)) = (old_keys.get(old), album_key(&tx, target)?) {
                    rekey_album(&tx, ok, &nk)?;
                    rekeyed.push((ok.clone(), nk));
                }
            }
        }
        tx.commit()?;
        drop(c);
        // things kept outside the library follow once it is committed (one database file:
        // writing them inside the transaction would wait for it)
        if let Some(h) = REKEY_HOOK.get() {
            for (o, n) in &rekeyed {
                h(o, n);
            }
        }
        Ok(after)
    }

    /// The tracks of an album (for album-wide edits).
    pub fn album_track_ids(&self, album_id: i64) -> Result<Vec<i64>> {
        let c = self.conn.lock();
        let mut st = c.prepare("SELECT id FROM tracks WHERE album_id = ?1 ORDER BY disc_no, track_no, id")?;
        let r = st.query_map([album_id], |r| r.get(0))?;
        Ok(r.collect::<rusqlite::Result<_>>()?)
    }

    /// Which tracks of an album have edits, and which fields (`track id → fields`).
    pub fn album_edits(&self, album_id: i64) -> Result<HashMap<i64, Vec<String>>> {
        let c = self.conn.lock();
        let mut st = c.prepare("SELECT t.id, e.fields FROM tracks t JOIN track_edits e ON e.path = t.path WHERE t.album_id = ?1")?;
        let rows = st.query_map([album_id], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?;
        let mut out = HashMap::new();
        for r in rows {
            let (id, f) = r?;
            if let Ok(Value::Object(m)) = serde_json::from_str::<Value>(&f) {
                out.insert(id, m.keys().cloned().collect());
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn values_are_checked() {
        assert_eq!(check("title", &json!("  Hi ")).unwrap(), json!("Hi"));
        assert!(check("title", &json!(" ")).is_err());
        assert_eq!(check("track_no", &json!("7")).unwrap(), json!(7));
        assert_eq!(check("track_no", &json!("")).unwrap(), Value::Null);
        assert!(check("track_no", &json!(0)).is_err());
        assert!(check("year", &json!(77)).is_err());
        assert_eq!(check("genre", &json!("")).unwrap(), Value::Null);
        assert!(check("path", &json!("x")).is_err());
    }
}

/// What the multi-edit window needs per track: the values shown, the file name, edited fields.
#[derive(Debug, Serialize)]
pub struct TrackBrief {
    pub id: i64,
    pub file: String,
    pub values: Map<String, Value>,
    pub edited: Vec<String>,
    pub duration_ms: i64,
}

impl Library {
    pub fn tracks_brief(&self, ids: &[i64]) -> Result<Vec<TrackBrief>> {
        if ids.len() > 5000 {
            bail!("at most 5000 tracks at once");
        }
        let c = self.conn.lock();
        let mut st = c.prepare(
            "SELECT t.id, t.path, t.title, t.artist, al.title, ar.name, t.track_no, t.disc_no, al.year, t.genre, t.duration_ms, e.fields
               FROM tracks t JOIN albums al ON al.id = t.album_id JOIN artists ar ON ar.id = al.artist_id
               LEFT JOIN track_edits e ON e.path = t.path WHERE t.id = ?1",
        )?;
        let mut out = Vec::new();
        for id in ids {
            let row = st
                .query_row([id], |r| {
                    let path: String = r.get(1)?;
                    let mut v = Map::new();
                    v.insert("title".into(), r.get::<_, String>(2)?.into());
                    v.insert("artist".into(), r.get::<_, String>(3)?.into());
                    v.insert("album".into(), r.get::<_, String>(4)?.into());
                    v.insert("album_artist".into(), r.get::<_, String>(5)?.into());
                    v.insert("track_no".into(), r.get::<_, Option<i64>>(6)?.map(Value::from).unwrap_or(Value::Null));
                    v.insert("disc_no".into(), r.get::<_, Option<i64>>(7)?.map(Value::from).unwrap_or(Value::Null));
                    v.insert("year".into(), r.get::<_, Option<i64>>(8)?.map(Value::from).unwrap_or(Value::Null));
                    v.insert("genre".into(), r.get::<_, Option<String>>(9)?.map(Value::from).unwrap_or(Value::Null));
                    let edited: Vec<String> = r
                        .get::<_, Option<String>>(11)?
                        .and_then(|f| serde_json::from_str::<Map<String, Value>>(&f).ok())
                        .map(|m| m.keys().cloned().collect())
                        .unwrap_or_default();
                    let file = Path::new(&path).file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
                    Ok(TrackBrief { id: *id, file, values: v, edited, duration_ms: r.get(10)? })
                })
                .optional()?;
            if let Some(b) = row {
                out.push(b);
            }
        }
        Ok(out)
    }
}
