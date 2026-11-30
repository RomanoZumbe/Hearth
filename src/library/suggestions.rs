//! Suggestions waiting in Review (AI plan, phase 1): proposed metadata fixes and room
//! correction changes that change nothing until someone accepts them. Accepting goes through
//! Hearth's normal edit routes (as the person accepting), so file write-back, the change log
//! and its undo apply as for any edit.
//!
//! - `metadata`: `target` `{"kind": "track" | "album", "ids": [..]}`, `changes` `{"set": {field: value}}`
//!   with the fields of [`super::edits::FIELDS`] (albums: [`super::edits::ALBUM_FIELDS`]).
//! - `correction`: `target` `{"output": id}`, `changes` the speaker's whole correction config
//!   (what `PUT /api/outputs/{id}/correction` takes).

use anyhow::{Result, bail};
use rusqlite::{OptionalExtension, params};
use serde::Serialize;
use serde_json::{Map, Value, json};

use super::Library;
use super::edits::{ALBUM_FIELDS, FIELDS};

/// At most this many items in one suggestion, and this many suggestions waiting.
pub const MAX_IDS: usize = 200;
pub const MAX_OPEN: i64 = 2000;

#[derive(Debug, Clone, Serialize)]
pub struct Suggestion {
    pub id: i64,
    pub kind: String,
    pub target: Value,
    pub changes: Value,
    /// What the items looked like when the suggestion was made (shown next to `changes`).
    pub before: Value,
    pub reason: String,
    /// Who made it: the person (and the tool, e.g. "Romano via Claude Desktop").
    pub source: String,
    pub created_by: Option<i64>,
    pub created_at: i64,
    /// open, accepted, rejected
    pub status: String,
    pub decided_by: Option<String>,
    pub decided_at: Option<i64>,
    /// When accepting failed: why.
    pub error: Option<String>,
}

fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

const TABLE: &str = "CREATE TABLE IF NOT EXISTS suggestions (
    id          INTEGER PRIMARY KEY,
    kind        TEXT NOT NULL,
    target      TEXT NOT NULL,
    changes     TEXT NOT NULL,
    before      TEXT NOT NULL,
    reason      TEXT NOT NULL DEFAULT '',
    source      TEXT NOT NULL DEFAULT '',
    created_by  INTEGER,
    created_at  INTEGER NOT NULL,
    status      TEXT NOT NULL DEFAULT 'open',
    decided_by  TEXT,
    decided_at  INTEGER,
    error       TEXT
)";

fn row(r: &rusqlite::Row) -> rusqlite::Result<Suggestion> {
    let j = |i: usize| -> rusqlite::Result<Value> { Ok(serde_json::from_str::<Value>(&r.get::<_, String>(i)?).unwrap_or(Value::Null)) };
    Ok(Suggestion {
        id: r.get(0)?,
        kind: r.get(1)?,
        target: j(2)?,
        changes: j(3)?,
        before: j(4)?,
        reason: r.get(5)?,
        source: r.get(6)?,
        created_by: r.get(7)?,
        created_at: r.get(8)?,
        status: r.get(9)?,
        decided_by: r.get(10)?,
        decided_at: r.get(11)?,
        error: r.get(12)?,
    })
}

const COLS: &str = "id, kind, target, changes, before, reason, source, created_by, created_at, status, decided_by, decided_at, error";

/// Check a new suggestion's shape; returns the cleaned target and changes.
pub fn validate(kind: &str, target: &Value, changes: &Value) -> Result<(Value, Value)> {
    match kind {
        "metadata" => {
            let k = target["kind"].as_str().unwrap_or("");
            if k != "track" && k != "album" {
                bail!("target.kind: track or album");
            }
            let ids: Vec<i64> = target["ids"].as_array().map(|a| a.iter().filter_map(Value::as_i64).collect()).unwrap_or_default();
            if ids.is_empty() || ids.len() > MAX_IDS {
                bail!("target.ids: 1 to {MAX_IDS} ids");
            }
            let allowed: &[&str] = if k == "album" { &ALBUM_FIELDS } else { &FIELDS };
            let set = changes["set"].as_object().cloned().unwrap_or_default();
            if set.is_empty() {
                bail!("changes.set: at least one field");
            }
            let mut clean = Map::new();
            for (f, v) in set {
                if !allowed.contains(&f.as_str()) {
                    bail!("changes.set: {f} isn't a field that can be changed here ({})", allowed.join(", "));
                }
                let ok = match f.as_str() {
                    "track_no" | "disc_no" | "year" => v.is_null() || v.as_i64().is_some_and(|n| (0..=9999).contains(&n)),
                    _ => v.as_str().is_some_and(|s| s.chars().count() <= 500),
                };
                if !ok {
                    bail!("changes.set.{f}: not a valid value");
                }
                clean.insert(f, v);
            }
            Ok((json!({ "kind": k, "ids": ids }), json!({ "set": clean })))
        }
        "correction" => {
            let out = target["output"].as_str().unwrap_or("");
            if out.is_empty() || out.len() > 200 {
                bail!("target.output: a speaker id");
            }
            if !changes.is_object() {
                bail!("changes: the speaker's correction config (an object)");
            }
            if changes.to_string().len() > 64 * 1024 {
                bail!("changes: too large");
            }
            Ok((json!({ "output": out }), changes.clone()))
        }
        _ => bail!("kind: metadata or correction"),
    }
}

impl Library {
    /// The current values of a metadata suggestion's items (for showing before → after).
    pub fn suggestion_before(&self, target: &Value, changes: &Value) -> Value {
        let fields: Vec<String> = changes["set"].as_object().map(|m| m.keys().cloned().collect()).unwrap_or_default();
        let ids: Vec<i64> = target["ids"].as_array().map(|a| a.iter().filter_map(Value::as_i64).collect()).unwrap_or_default();
        let mut out = Vec::new();
        for id in ids {
            let current = if target["kind"] == "album" {
                // an album: its first track's album fields stand for the album
                let first: Option<i64> = self.conn.lock().query_row("SELECT id FROM tracks WHERE album_id = ?1 ORDER BY disc_no, track_no LIMIT 1", [id], |r| r.get(0)).optional().ok().flatten();
                first.and_then(|t| self.track_meta(t).ok().flatten()).map(|m| m.current)
            } else {
                self.track_meta(id).ok().flatten().map(|m| m.current)
            };
            let mut row = Map::new();
            row.insert("id".into(), id.into());
            if let Some(cur) = current {
                for f in &fields {
                    row.insert(f.clone(), cur.get(f).cloned().unwrap_or(Value::Null));
                }
            } else {
                row.insert("missing".into(), true.into());
            }
            out.push(Value::Object(row));
        }
        Value::Array(out)
    }

    pub fn suggestion_add(&self, kind: &str, target: &Value, changes: &Value, before: &Value, reason: &str, source: &str, by: Option<i64>) -> Result<Suggestion> {
        let c = self.conn.lock();
        c.execute_batch(TABLE)?;
        let open: i64 = c.query_row("SELECT COUNT(*) FROM suggestions WHERE status = 'open'", [], |r| r.get(0))?;
        if open >= MAX_OPEN {
            bail!("{MAX_OPEN} suggestions are already waiting in Review");
        }
        let reason: String = reason.chars().take(2000).collect();
        let source: String = source.chars().take(200).collect();
        c.execute(
            "INSERT INTO suggestions(kind, target, changes, before, reason, source, created_by, created_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![kind, target.to_string(), changes.to_string(), before.to_string(), reason, source, by, now_ms()],
        )?;
        let id = c.last_insert_rowid();
        Ok(c.query_row(&format!("SELECT {COLS} FROM suggestions WHERE id = ?1"), [id], row)?)
    }

    /// Suggestions with this status ("open", "accepted", "rejected", or "all"), newest first.
    pub fn suggestions(&self, status: &str, limit: usize) -> Result<Vec<Suggestion>> {
        let c = self.conn.lock();
        c.execute_batch(TABLE)?;
        let mut st = c.prepare(&format!("SELECT {COLS} FROM suggestions WHERE (?1 = 'all' OR status = ?1) ORDER BY id DESC LIMIT ?2"))?;
        let v = st.query_map(params![status, limit as i64], row)?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(v)
    }

    pub fn suggestion(&self, id: i64) -> Result<Option<Suggestion>> {
        let c = self.conn.lock();
        c.execute_batch(TABLE)?;
        Ok(c.query_row(&format!("SELECT {COLS} FROM suggestions WHERE id = ?1"), [id], row).optional()?)
    }

    pub fn suggestion_decide(&self, id: i64, status: &str, by: &str, error: Option<&str>) -> Result<()> {
        let c = self.conn.lock();
        c.execute("UPDATE suggestions SET status = ?2, decided_by = ?3, decided_at = ?4, error = ?5 WHERE id = ?1", params![id, status, by, now_ms(), error])?;
        Ok(())
    }

    pub fn suggestions_open(&self) -> i64 {
        let c = self.conn.lock();
        if c.execute_batch(TABLE).is_err() {
            return 0;
        }
        c.query_row("SELECT COUNT(*) FROM suggestions WHERE status = 'open'", [], |r| r.get(0)).unwrap_or(0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shapes() {
        assert!(validate("metadata", &json!({"kind": "track", "ids": [1, 2]}), &json!({"set": {"artist": "The Band"}})).is_ok());
        assert!(validate("metadata", &json!({"kind": "track", "ids": []}), &json!({"set": {"artist": "x"}})).is_err());
        assert!(validate("metadata", &json!({"kind": "track", "ids": [1]}), &json!({"set": {"path": "/etc"}})).is_err(), "only known fields"); // platform-ok
        assert!(validate("metadata", &json!({"kind": "album", "ids": [1]}), &json!({"set": {"title": "x"}})).is_err(), "albums: album fields only");
        assert!(validate("metadata", &json!({"kind": "track", "ids": [1]}), &json!({"set": {"year": "soon"}})).is_err());
        assert!(validate("correction", &json!({"output": "local:x"}), &json!({"enabled": true})).is_ok());
        assert!(validate("correction", &json!({}), &json!({})).is_err());
        assert!(validate("other", &json!({}), &json!({})).is_err());
    }

    #[test]
    fn store_and_decide() {
        let lib = Library::open(std::path::Path::new(":memory:"), vec![]).unwrap();
        let (t, ch) = validate("correction", &json!({"output": "o1"}), &json!({"enabled": true})).unwrap();
        let s = lib.suggestion_add("correction", &t, &ch, &json!(null), "flatter bass", "Ann via Test", Some(3)).unwrap();
        assert_eq!(s.status, "open");
        assert_eq!(lib.suggestions_open(), 1);
        lib.suggestion_decide(s.id, "rejected", "Admin", None).unwrap();
        assert_eq!(lib.suggestion(s.id).unwrap().unwrap().status, "rejected");
        assert_eq!(lib.suggestions("open", 10).unwrap().len(), 0);
        assert_eq!(lib.suggestions("all", 10).unwrap().len(), 1);
    }
}
