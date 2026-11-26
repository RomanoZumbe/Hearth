//! Custom album covers (uploaded, or picked from an online search). They are keyed by album
//! artist and title (`art_key`), so they survive rescans, and they win over every other cover.
//! Restoring the original keeps a row without a picture, so its version still changes and every
//! client reloads the cover.

use std::collections::HashMap;

use anyhow::{anyhow, bail, Result};
use rusqlite::{params, Connection, OptionalExtension};

use super::{art_key, Library};

/// The largest cover (bytes).
pub const MAX_COVER: usize = 10 << 20;

pub(super) fn migrate(c: &Connection) -> rusqlite::Result<()> {
    c.execute_batch(
        "CREATE TABLE IF NOT EXISTS album_covers (
             key    TEXT PRIMARY KEY,      -- art_key(album artist, title)
             mime   TEXT,
             data   BLOB,                  -- NULL: back to the original
             source TEXT,                  -- 'upload', 'itunes', 'deezer', 'discogs', 'caa'
             v      INTEGER NOT NULL       -- when it changed (ms): the cache version
         );",
    )
}

/// A cover's type from its first bytes (JPEG, PNG, WebP).
pub fn cover_type(data: &[u8]) -> Option<&'static str> {
    super::tags::image_type(data)
}

/// A custom cover's state for an album page.
#[derive(Debug, Clone, serde::Serialize)]
pub struct CoverInfo {
    /// A custom cover is set.
    pub custom: bool,
    pub source: Option<String>,
    /// The cache version (absent when the cover never changed).
    pub v: Option<i64>,
}

impl Library {
    fn album_key_of(c: &Connection, album_id: i64) -> Result<Option<String>> {
        Ok(c.query_row(
            "SELECT ar.name, al.title FROM albums al JOIN artists ar ON ar.id = al.artist_id WHERE al.id = ?1",
            [album_id],
            |r| Ok(art_key(&[&r.get::<_, String>(0)?, &r.get::<_, String>(1)?])),
        )
        .optional()?)
    }

    /// An album's key (album artist + title, normalised), which outlives its id.
    pub fn album_key(&self, album_id: i64) -> Result<Option<String>> {
        let c = self.conn.lock();
        Self::album_key_of(&c, album_id)
    }

    /// Set an album's own cover. Returns its version.
    pub fn set_album_cover(&self, album_id: i64, data: &[u8], source: &str) -> Result<i64> {
        if data.len() > MAX_COVER {
            bail!("the cover is larger than {} MB", MAX_COVER >> 20);
        }
        let mime = cover_type(data).ok_or_else(|| anyhow!("a JPEG, PNG or WebP picture, please"))?;
        let c = self.conn.lock();
        let key = Self::album_key_of(&c, album_id)?.ok_or_else(|| anyhow!("no such album"))?;
        let v = next_version(&c, &key)?;
        c.execute(
            "INSERT OR REPLACE INTO album_covers(key, mime, data, source, v) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![key, mime, data, source, v],
        )?;
        Ok(v)
    }

    /// Back to the original cover. Returns its version, `None` when there was no own cover.
    pub fn restore_album_cover(&self, album_id: i64) -> Result<Option<i64>> {
        let c = self.conn.lock();
        let key = Self::album_key_of(&c, album_id)?.ok_or_else(|| anyhow!("no such album"))?;
        let had: bool = c
            .query_row("SELECT data IS NOT NULL FROM album_covers WHERE key = ?1", [&key], |r| r.get(0))
            .optional()?
            .unwrap_or(false);
        if !had {
            return Ok(None);
        }
        let v = next_version(&c, &key)?;
        c.execute("UPDATE album_covers SET mime = NULL, data = NULL, source = NULL, v = ?2 WHERE key = ?1", params![key, v])?;
        Ok(Some(v))
    }

    /// An album's own cover, when it has one.
    pub(super) fn custom_cover(&self, album_id: i64) -> Result<Option<(Vec<u8>, String)>> {
        let c = self.conn.lock();
        let Some(key) = Self::album_key_of(&c, album_id)? else { return Ok(None) };
        Ok(c.query_row("SELECT data, mime FROM album_covers WHERE key = ?1 AND data IS NOT NULL", [key], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()?)
    }

    pub fn cover_info(&self, album_id: i64) -> Result<CoverInfo> {
        let c = self.conn.lock();
        let Some(key) = Self::album_key_of(&c, album_id)? else { return Ok(CoverInfo { custom: false, source: None, v: None }) };
        Ok(c.query_row("SELECT data IS NOT NULL, source, v FROM album_covers WHERE key = ?1", [key], |r| {
            Ok(CoverInfo { custom: r.get(0)?, source: r.get(1)?, v: Some(r.get(2)?) })
        })
        .optional()?
        .unwrap_or(CoverInfo { custom: false, source: None, v: None }))
    }

    /// The cache version of every album whose cover changed (`album id → version`).
    pub fn cover_versions(&self) -> Result<HashMap<i64, i64>> {
        let c = self.conn.lock();
        let by_key: HashMap<String, i64> = {
            let mut st = c.prepare("SELECT key, v FROM album_covers")?;
            let r = st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?;
            r.collect::<rusqlite::Result<_>>()?
        };
        if by_key.is_empty() {
            return Ok(HashMap::new());
        }
        let mut st = c.prepare("SELECT al.id, ar.name, al.title FROM albums al JOIN artists ar ON ar.id = al.artist_id")?;
        let rows = st.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?)))?;
        let mut out = HashMap::new();
        for row in rows {
            let (id, artist, title) = row?;
            if let Some(v) = by_key.get(&art_key(&[&artist, &title])) {
                out.insert(id, *v);
            }
        }
        Ok(out)
    }

    /// The album's artist and title (for the search).
    pub fn album_artist_title(&self, album_id: i64) -> Result<Option<(String, String)>> {
        let c = self.conn.lock();
        Ok(c.query_row(
            "SELECT ar.name, al.title FROM albums al JOIN artists ar ON ar.id = al.artist_id WHERE al.id = ?1",
            [album_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?)
    }

    /// A small setting kept in the library (`meta` table).
    pub fn meta_value(&self, key: &str) -> Option<String> {
        self.conn.lock().query_row("SELECT value FROM meta WHERE key = ?1", [key], |r| r.get::<_, String>(0)).ok()
    }

    pub fn set_meta_value(&self, key: &str, value: Option<&str>) -> Result<()> {
        let c = self.conn.lock();
        match value {
            Some(v) => c.execute("INSERT OR REPLACE INTO meta(key, value) VALUES (?1, ?2)", params![key, v])?,
            None => c.execute("DELETE FROM meta WHERE key = ?1", [key])?,
        };
        Ok(())
    }

    /// The Discogs token for the cover search (set in Settings), if any.
    pub fn discogs_token(&self) -> Option<String> {
        let c = self.conn.lock();
        c.query_row("SELECT value FROM meta WHERE key = 'discogs_token'", [], |r| r.get::<_, String>(0)).ok().filter(|t| !t.is_empty())
    }

    pub fn set_discogs_token(&self, token: Option<&str>) -> Result<()> {
        let c = self.conn.lock();
        match token.map(str::trim).filter(|t| !t.is_empty()) {
            Some(t) => {
                if t.len() > 200 || !t.bytes().all(|b| b.is_ascii_graphic()) {
                    bail!("that doesn't look like a Discogs token");
                }
                c.execute("INSERT OR REPLACE INTO meta(key, value) VALUES ('discogs_token', ?1)", [t])?
            }
            None => c.execute("DELETE FROM meta WHERE key = 'discogs_token'", [])?,
        };
        Ok(())
    }
}

/// A new version, always larger than the last one (two changes within a millisecond still differ).
fn next_version(c: &Connection, key: &str) -> Result<i64> {
    let now = chrono::Utc::now().timestamp_millis();
    let last: Option<i64> = c.query_row("SELECT v FROM album_covers WHERE key = ?1", [key], |r| r.get(0)).optional()?;
    Ok(last.map_or(now, |l| now.max(l + 1)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn types_by_first_bytes() {
        assert_eq!(cover_type(&[0xFF, 0xD8, 0xFF, 0xE0]), Some("image/jpeg"));
        assert_eq!(cover_type(b"GIF89a"), None);
    }
}
