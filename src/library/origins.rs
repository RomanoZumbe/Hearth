//! How music came into the library ("origin"): recorded on an input (which one, from where),
//! ripped from a CD (which drive, the disc ID, AccurateRip), or files that appeared in a music
//! folder by other means. Hearth notes an origin when it imports a draft (by the file's path;
//! the import also writes it into the file's tags as `HEARTH_ORIGIN`). Files without a note
//! were added outside Hearth: their date is when their album first came into the library.

use anyhow::Result;
use rusqlite::{params, OptionalExtension};
use serde::Serialize;
use serde_json::Value;

use super::Library;

pub const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS origins (
    path      TEXT PRIMARY KEY,
    kind      TEXT NOT NULL,              -- recording | rip | import
    source    TEXT NOT NULL DEFAULT '',   -- "Turntable, 26 Nov 20:14", "CD in Living room Pi"
    detail    TEXT NOT NULL DEFAULT '{}', -- JSON: input, device, drive, disc id, AccurateRip, who
    added_at  INTEGER NOT NULL            -- ms: when it was imported
);
"#;

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Origin {
    /// recording, rip, import (a draft of another kind), files (added outside Hearth)
    pub kind: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub source: String,
    pub detail: Value,
    /// ms; `None` for files from before Hearth noted dates.
    pub added_at: Option<i64>,
}

/// An album's origin: its tracks' (the most common kind, with how many tracks have each).
#[derive(Debug, Clone, Serialize)]
pub struct AlbumOrigin {
    #[serde(flatten)]
    pub origin: Origin,
    /// (kind, tracks) when the tracks didn't all come the same way.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub mixed: Vec<(String, usize)>,
}

impl Library {
    pub fn set_origin(&self, path: &str, kind: &str, source: &str, detail: &Value) -> Result<()> {
        self.conn.lock().execute(
            "INSERT OR REPLACE INTO origins(path, kind, source, detail, added_at) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![path, kind, source, detail.to_string(), chrono::Utc::now().timestamp_millis()],
        )?;
        Ok(())
    }

    fn origin_row(c: &rusqlite::Connection, path: &str) -> Result<Option<Origin>> {
        Ok(c.query_row("SELECT kind, source, detail, added_at FROM origins WHERE path = ?1", [path], |r| {
            let detail: String = r.get(2)?;
            Ok(Origin { kind: r.get(0)?, source: r.get(1)?, detail: serde_json::from_str(&detail).unwrap_or(Value::Null), added_at: r.get(3)? })
        })
        .optional()?)
    }

    /// Files without a note: added outside Hearth, when their album came into the library.
    fn outside(c: &rusqlite::Connection, album_id: i64) -> Origin {
        let at: Option<i64> = c.query_row("SELECT added_at FROM albums WHERE id = ?1", [album_id], |r| r.get(0)).optional().ok().flatten().flatten();
        Origin { kind: "files".into(), source: String::new(), detail: Value::Object(Default::default()), added_at: at.map(|s| s * 1000) }
    }

    pub fn track_origin(&self, track_id: i64) -> Result<Option<Origin>> {
        let c = self.conn.lock();
        let Some((path, album)): Option<(String, i64)> = c.query_row("SELECT path, album_id FROM tracks WHERE id = ?1", [track_id], |r| Ok((r.get(0)?, r.get(1)?))).optional()? else {
            return Ok(None);
        };
        Ok(Some(Self::origin_row(&c, &path)?.unwrap_or_else(|| Self::outside(&c, album))))
    }

    pub fn album_origin(&self, album_id: i64) -> Result<Option<AlbumOrigin>> {
        let c = self.conn.lock();
        let paths: Vec<String> = {
            let mut st = c.prepare("SELECT path FROM tracks WHERE album_id = ?1 ORDER BY disc_no, track_no, path")?;
            let r = st.query_map([album_id], |r| r.get(0))?;
            r.collect::<rusqlite::Result<_>>()?
        };
        if paths.is_empty() {
            return Ok(None);
        }
        let all: Vec<Origin> = paths.iter().map(|p| Self::origin_row(&c, p).ok().flatten().unwrap_or_else(|| Self::outside(&c, album_id))).collect();
        let mut counts: Vec<(String, usize)> = Vec::new();
        for o in &all {
            match counts.iter_mut().find(|(k, _)| *k == o.kind) {
                Some(x) => x.1 += 1,
                None => counts.push((o.kind.clone(), 1)),
            }
        }
        counts.sort_by(|a, b| b.1.cmp(&a.1));
        let main = &counts[0].0;
        // the earliest of the main kind (the first rip or recording)
        let origin = all.iter().filter(|o| &o.kind == main).min_by_key(|o| o.added_at.unwrap_or(i64::MAX)).cloned().unwrap();
        Ok(Some(AlbumOrigin { origin, mixed: if counts.len() > 1 { counts } else { Vec::new() } }))
    }

    /// Paths with a note of this kind (for "origin:" searches).
    pub fn origin_paths(&self, kind: &str) -> Result<Vec<String>> {
        let c = self.conn.lock();
        let mut st = c.prepare("SELECT path FROM origins WHERE kind = ?1")?;
        let r = st.query_map([kind], |r| r.get(0))?;
        Ok(r.collect::<rusqlite::Result<_>>()?)
    }
}
