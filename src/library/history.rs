//! Listening history of live inputs ("Recently heard"): every track a source reported (a PC's
//! player, a phone, AcoustID), with when it started and ended. Kept in `plays` (kind 'input',
//! see `plays.rs`) since the listening plan, so there is one history; a track that continues
//! stays one entry, closed when another starts or nothing plays any more. Covers are kept once
//! each (by hash).

use anyhow::Result;
use rusqlite::{params, OptionalExtension};
use serde::Serialize;

use super::plays::counts;
use super::Library;

/// One entry of an input's history.
#[derive(Debug, Clone, Serialize)]
pub struct Heard {
    pub id: i64,
    pub input_id: String,
    pub input_name: String,
    pub zones: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mbid: Option<String>,
    pub source: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub player: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub art_url: Option<String>,
    pub started: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ended: Option<i64>,
}

/// What a newly started entry is about.
pub struct Started<'a> {
    pub input_id: &'a str,
    pub input_name: &'a str,
    pub zones: &'a str,
    pub title: &'a str,
    pub artist: &'a str,
    pub album: &'a str,
    pub source: &'a str,
    pub player: Option<&'a str>,
    pub mbid: Option<&'a str>,
    pub medium: Option<&'a str>,
    pub at: i64,
}

const COLS: &str = "id, input_id, input_name, zone_name, title, artist, album, mbid, source, player, art, started, ended";

fn row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Heard> {
    let id: i64 = r.get(0)?;
    let art: Option<i64> = r.get(10)?;
    Ok(Heard {
        id,
        input_id: r.get::<_, Option<String>>(1)?.unwrap_or_default(),
        input_name: r.get::<_, Option<String>>(2)?.unwrap_or_default(),
        zones: r.get(3)?,
        title: r.get(4)?,
        artist: r.get(5)?,
        album: r.get(6)?,
        mbid: r.get(7)?,
        source: r.get::<_, Option<String>>(8)?.unwrap_or_default(),
        player: r.get(9)?,
        art_url: art.map(|h| format!("/api/history/{id}/art?v={:x}", h as u64)),
        started: r.get(11)?,
        ended: r.get(12)?,
    })
}

/// Close what an input played (heard until `at`).
fn close_open(c: &rusqlite::Connection, input_id: &str, at: i64) -> rusqlite::Result<()> {
    let open: Vec<(i64, i64)> = {
        let mut st = c.prepare("SELECT id, started FROM plays WHERE kind = 'input' AND input_id = ?1 AND ended IS NULL")?;
        let r = st.query_map([input_id], |r| Ok((r.get(0)?, r.get(1)?)))?;
        r.collect::<rusqlite::Result<_>>()?
    };
    for (id, started) in open {
        let played = (at - started).max(0);
        let counted = counts(played, None);
        c.execute("UPDATE plays SET ended = ?2, played_ms = ?3, counted = ?4, skipped = ?5 WHERE id = ?1", params![id, at.max(started), played, counted, !counted])?;
    }
    Ok(())
}

impl Library {
    /// Close what an input was playing (at `at`), then start a new entry. Returns its id.
    pub fn heard_start(&self, s: &Started<'_>) -> Result<i64> {
        if self.plays_paused() {
            return Ok(0);
        }
        let c = self.conn.lock();
        close_open(&c, s.input_id, s.at)?;
        c.execute(
            "INSERT INTO plays(kind, started, title, artist, album, mbid, zone_name, input_id, input_name, source, player, medium)
             VALUES ('input', ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            params![s.at, s.title, s.artist, s.album, s.mbid, s.zones, s.input_id, s.input_name, s.source, s.player, s.medium],
        )?;
        Ok(c.last_insert_rowid())
    }

    /// The input's open entry was a wrong guess.
    pub fn heard_discard(&self, input_id: &str) -> Result<()> {
        self.conn.lock().execute("DELETE FROM plays WHERE kind = 'input' AND input_id = ?1 AND ended IS NULL", [input_id])?;
        Ok(())
    }

    /// Nothing plays on the input any more.
    pub fn heard_end(&self, input_id: &str, at: i64) -> Result<()> {
        close_open(&self.conn.lock(), input_id, at)?;
        Ok(())
    }

    /// The cover of the input's current entry (kept once per picture).
    pub fn heard_art(&self, input_id: &str, hash: u64, mime: &str, data: &[u8]) -> Result<()> {
        let c = self.conn.lock();
        let h = hash as i64;
        c.execute("INSERT OR IGNORE INTO heard_art(hash, mime, data) VALUES (?1, ?2, ?3)", params![h, mime, data])?;
        c.execute("UPDATE plays SET art = ?2 WHERE kind = 'input' AND input_id = ?1 AND ended IS NULL", params![input_id, h])?;
        Ok(())
    }

    /// Entries, newest first: all inputs or one, before a time (paging), at most `limit`.
    pub fn history(&self, input: Option<&str>, before: Option<i64>, limit: usize) -> Result<Vec<Heard>> {
        let c = self.conn.lock();
        let limit = limit.clamp(1, 500) as i64;
        let before = before.unwrap_or(i64::MAX);
        let mut st = c.prepare(&format!(
            "SELECT {COLS} FROM plays WHERE kind = 'input' AND COALESCE(source, '') != 'session' AND (?1 IS NULL OR input_id = ?1) AND started < ?2 ORDER BY started DESC, id DESC LIMIT ?3"
        ))?;
        let r = st.query_map(params![input, before, limit], row)?;
        Ok(r.collect::<rusqlite::Result<_>>()?)
    }

    pub fn heard_one(&self, id: i64) -> Result<Option<Heard>> {
        let c = self.conn.lock();
        Ok(c.query_row(&format!("SELECT {COLS} FROM plays WHERE id = ?1 AND kind = 'input'"), [id], row).optional()?)
    }

    pub fn heard_cover(&self, id: i64) -> Result<Option<(Vec<u8>, String)>> {
        self.play_cover(id)
    }

    /// Delete one entry, or every entry of an input. Returns how many.
    pub fn heard_delete(&self, id: Option<i64>, input: Option<&str>) -> Result<usize> {
        let c = self.conn.lock();
        let n = match (id, input) {
            (Some(id), _) => c.execute("DELETE FROM plays WHERE id = ?1 AND kind = 'input'", [id])?,
            (None, Some(i)) => c.execute("DELETE FROM plays WHERE kind = 'input' AND input_id = ?1", [i])?,
            (None, None) => 0,
        };
        c.execute("DELETE FROM heard_art WHERE hash NOT IN (SELECT art FROM plays WHERE art IS NOT NULL)", [])?;
        Ok(n)
    }

    /// Keep this many days (0: everything). Covers every kind of play.
    pub fn history_days(&self) -> i64 {
        self.meta_value("history_days").and_then(|v| v.parse().ok()).unwrap_or(0)
    }

    pub fn set_history_days(&self, days: i64) -> Result<()> {
        if !(0..=36500).contains(&days) {
            anyhow::bail!("days: 0 (keep everything) to 36500");
        }
        self.set_meta_value("history_days", Some(&days.to_string()))?;
        self.prune_history()?;
        Ok(())
    }

    /// Drop plays older than the retention (if one is set).
    pub fn prune_history(&self) -> Result<usize> {
        let days = self.history_days();
        if days <= 0 {
            return Ok(0);
        }
        let cutoff = chrono::Utc::now().timestamp_millis() - days * 86_400_000;
        let c = self.conn.lock();
        let n = c.execute("DELETE FROM plays WHERE started < ?1 AND ended IS NOT NULL", [cutoff])?;
        c.execute("DELETE FROM heard_art WHERE hash NOT IN (SELECT art FROM plays WHERE art IS NOT NULL)", [])?;
        Ok(n)
    }

    /// At startup: input entries still open belong to a session that ended with the server;
    /// when is unknown, so they end where they started (shown without a length).
    pub fn close_open_history(&self) -> Result<()> {
        self.conn.lock().execute("UPDATE plays SET ended = started, skipped = 1, counted = 0 WHERE kind = 'input' AND ended IS NULL", [])?;
        self.close_open_plays()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lib() -> (Library, ()) {
        (Library::open(std::path::Path::new(":memory:"), vec![]).unwrap(), ())
    }

    fn start(l: &Library, input: &str, title: &str, at: i64) {
        l.heard_start(&Started { input_id: input, input_name: "In", zones: "Z", title, artist: "A", album: "B", source: "test", player: None, mbid: None, medium: None, at }).unwrap();
    }

    #[test]
    fn retention_drops_old_closed_entries() {
        let (l, _db) = lib();
        let now = chrono::Utc::now().timestamp_millis();
        start(&l, "i", "old", now - 40 * 86_400_000);
        start(&l, "i", "recent", now - 3_600_000); // closes "old"
        l.set_history_days(30).unwrap();
        let h = l.history(None, None, 10).unwrap();
        assert_eq!(h.iter().map(|x| x.title.as_str()).collect::<Vec<_>>(), vec!["recent"]);
        assert!(h[0].ended.is_none(), "the open entry stays open");
        l.close_open_history().unwrap();
        let h = l.history(None, None, 10).unwrap();
        assert_eq!(h[0].ended, Some(h[0].started), "an entry left open by a restart ends where it started");
    }

    #[test]
    fn covers_are_kept_once_and_cleaned_up() {
        let (l, _db) = lib();
        start(&l, "i", "a", 1000);
        l.heard_art("i", 42, "image/png", b"pic").unwrap();
        start(&l, "i", "b", 2000);
        l.heard_art("i", 42, "image/png", b"pic").unwrap();
        let h = l.history(None, None, 10).unwrap();
        assert!(h.iter().all(|x| x.art_url.is_some()));
        assert_eq!(l.heard_cover(h[0].id).unwrap().unwrap().0, b"pic");
        l.heard_delete(None, Some("i")).unwrap();
        let c = l.conn.lock();
        assert_eq!(c.query_row("SELECT COUNT(*) FROM heard_art", [], |r| r.get::<_, i64>(0)).unwrap(), 0, "covers nobody uses are gone");
    }
}
