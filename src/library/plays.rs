//! Everything listened to: library tracks, radio, live inputs (and later streaming on Sonos),
//! one row per play. Written while it plays (so "Recently played" shows it at once), closed
//! when the next item starts or playback stops. A play counts by the Last.fm rule: at least
//! 30 s heard and either half its length or 4 minutes; shorter ones are kept as skipped.

use anyhow::{bail, Result};
use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;

use super::Library;

pub(super) fn migrate(c: &Connection) -> rusqlite::Result<()> {
    c.execute_batch(
        "CREATE TABLE IF NOT EXISTS plays (
             id           INTEGER PRIMARY KEY,
             kind         TEXT NOT NULL,      -- 'library' | 'radio' | 'input' | 'stream'
             started      INTEGER NOT NULL,   -- ms
             ended        INTEGER,            -- ms; NULL while it plays
             played_ms    INTEGER NOT NULL DEFAULT 0,  -- actually heard (pauses, seeks don't count)
             counted      INTEGER NOT NULL DEFAULT 0,
             skipped      INTEGER NOT NULL DEFAULT 0,
             track_id     INTEGER,
             path         TEXT,
             title        TEXT NOT NULL,
             artist       TEXT NOT NULL DEFAULT '',
             album        TEXT NOT NULL DEFAULT '',
             album_artist TEXT NOT NULL DEFAULT '',
             album_id     INTEGER,
             mbid         TEXT,
             duration_ms  INTEGER,
             zone_id      TEXT,
             zone_name    TEXT NOT NULL DEFAULT '',
             outputs      TEXT NOT NULL DEFAULT '[]',   -- JSON [{id, name, kind}]
             input_id     TEXT,
             input_name   TEXT,
             source       TEXT,               -- 'mpris', 'android', 'acoustid', a station …
             player       TEXT,
             codec        TEXT,
             rate         INTEGER,
             bits         INTEGER,
             lossless     INTEGER,
             art          INTEGER,            -- heard_art.hash (inputs)
             art_url      TEXT,               -- a station's logo, a streaming cover
             person       TEXT,
             medium       TEXT                -- vinyl, cassette, … (live inputs)
         );
         CREATE INDEX IF NOT EXISTS plays_started ON plays(started);
         CREATE INDEX IF NOT EXISTS plays_kind ON plays(kind, started);
         CREATE INDEX IF NOT EXISTS plays_zone ON plays(zone_id, started);
         CREATE INDEX IF NOT EXISTS plays_input ON plays(input_id, started);
         CREATE TABLE IF NOT EXISTS heard_art (
             hash INTEGER PRIMARY KEY,
             mime TEXT NOT NULL,
             data BLOB NOT NULL
         );",
    )?;
    // columns added later
    let _ = c.execute("ALTER TABLE plays ADD COLUMN medium TEXT", []);
    // multi-user phase 4: whose play it is (who queued or started it), with their name then
    let _ = c.execute("ALTER TABLE plays ADD COLUMN user_id INTEGER", []);
    let _ = c.execute("ALTER TABLE plays ADD COLUMN user_name TEXT", []);
    let _ = c.execute("CREATE INDEX IF NOT EXISTS plays_user ON plays(user_id, started)", []);
    // multi-user phase 10: who else listened along in a shared session (",3,5,")
    let _ = c.execute("ALTER TABLE plays ADD COLUMN along TEXT", []);
    // the live-input history of recognition phase 3 moves in (once)
    let has_heard: bool = c.query_row("SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'heard'", [], |_| Ok(true)).optional()?.unwrap_or(false);
    if has_heard {
        c.execute_batch(
            "INSERT INTO plays(kind, started, ended, played_ms, counted, skipped, title, artist, album, mbid, zone_name, input_id, input_name, source, player, art)
               SELECT 'input', started, ended, COALESCE(ended - started, 0),
                      COALESCE(ended - started, 0) >= 30000, COALESCE(ended - started, 0) < 30000,
                      title, artist, album, mbid, zones, input_id, input_name, source, player, art
                 FROM heard ORDER BY started, id;
             DROP TABLE heard;",
        )?;
    }
    Ok(())
}

/// Tests shorten the rule's fixed times by this factor (HEARTH_PLAYS_SCALE).
fn scale() -> i64 {
    static S: std::sync::OnceLock<i64> = std::sync::OnceLock::new();
    *S.get_or_init(|| std::env::var("HEARTH_PLAYS_SCALE").ok().and_then(|v| v.parse().ok()).filter(|v| *v > 0).unwrap_or(1))
}

/// The Last.fm rule: at least 30 s, and half its length or 4 minutes.
pub fn counts(played_ms: i64, duration_ms: Option<i64>) -> bool {
    played_ms >= 30_000 / scale() && (duration_ms.is_none_or(|d| d <= 0 || played_ms * 2 >= d) || played_ms >= 240_000 / scale())
}

/// SQL (on alias `p`): the play's speakers include one of these ids (quoted safely).
pub fn outputs_clause(ids: &[String]) -> String {
    if ids.is_empty() {
        return "0".into();
    }
    let list = ids.iter().map(|i| format!("'{}'", i.replace('\'', "''"))).collect::<Vec<_>>().join(", ");
    format!("EXISTS (SELECT 1 FROM json_each(p.outputs) o WHERE json_extract(o.value, '$.id') IN ({list}))")
}

/// One play.
#[derive(Debug, Clone, Serialize)]
pub struct Play {
    pub id: i64,
    pub kind: String,
    pub started: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ended: Option<i64>,
    pub played_ms: i64,
    pub counted: bool,
    pub skipped: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub track_id: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub album_id: Option<i64>,
    pub title: String,
    pub artist: String,
    pub album: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mbid: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub zone_id: Option<String>,
    pub zone_name: String,
    pub outputs: serde_json::Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub player: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub codec: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rate: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bits: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lossless: Option<bool>,
    /// The cover's address on this server (library album, an input's cover, a station's logo).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub art_url: Option<String>,
    /// The physical medium (live inputs): its id.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub medium: Option<String>,
    /// Whose play it is (multi-user): who queued or started it, and their name then.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub user_id: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub user_name: Option<String>,
    /// Who listened along in a shared session (user ids; multi-user phase 10).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub along: Vec<i64>,
}

pub(super) const PLAY_COLS: &str = "id, kind, started, ended, played_ms, counted, skipped, track_id, album_id, title, artist, album, mbid, duration_ms,
    zone_id, zone_name, outputs, input_id, input_name, source, player, codec, rate, bits, lossless, art, art_url, medium, user_id, user_name, along";

/// ",3,5," from user ids (what `plays.along` keeps; None for nobody).
pub fn along_text(ids: &[i64]) -> Option<String> {
    if ids.is_empty() { None } else { Some(format!(",{},", ids.iter().map(|i| i.to_string()).collect::<Vec<_>>().join(","))) }
}


pub(super) fn play_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Play> {
    let id: i64 = r.get(0)?;
    let album_id: Option<i64> = r.get(8)?;
    let art: Option<i64> = r.get(25)?;
    let art_url: Option<String> = r.get(26)?;
    Ok(Play {
        id,
        kind: r.get(1)?,
        started: r.get(2)?,
        ended: r.get(3)?,
        played_ms: r.get(4)?,
        counted: r.get::<_, i64>(5)? != 0,
        skipped: r.get::<_, i64>(6)? != 0,
        track_id: r.get(7)?,
        album_id,
        title: r.get(9)?,
        artist: r.get(10)?,
        album: r.get(11)?,
        mbid: r.get(12)?,
        duration_ms: r.get(13)?,
        zone_id: r.get(14)?,
        zone_name: r.get(15)?,
        outputs: r.get::<_, String>(16).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or(serde_json::Value::Array(vec![])),
        input_id: r.get(17)?,
        input_name: r.get(18)?,
        source: r.get(19)?,
        player: r.get(20)?,
        codec: r.get(21)?,
        rate: r.get(22)?,
        bits: r.get(23)?,
        lossless: r.get::<_, Option<i64>>(24)?.map(|v| v != 0),
        art_url: art
            .map(|h| format!("/api/plays/{id}/art?v={:x}", h as u64))
            .or(art_url)
            .or_else(|| album_id.filter(|a| *a > 0).map(|a| format!("/api/albums/{a}/art"))),
        medium: r.get(27)?,
        user_id: r.get(28)?,
        user_name: r.get(29)?,
        along: r.get::<_, Option<String>>(30)?.map(|s| s.split(',').filter_map(|x| x.parse().ok()).collect()).unwrap_or_default(),
    })
}

/// What a newly started play is.
#[derive(Debug, Clone, Default)]
pub struct PlayStart {
    pub kind: String,
    pub started: i64,
    pub track_id: Option<i64>,
    pub path: Option<String>,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub album_artist: String,
    pub album_id: Option<i64>,
    pub duration_ms: Option<i64>,
    pub zone_id: Option<String>,
    pub zone_name: String,
    pub outputs: serde_json::Value,
    pub source: Option<String>,
    pub codec: Option<String>,
    pub rate: Option<i64>,
    pub bits: Option<i64>,
    pub lossless: Option<bool>,
    pub art_url: Option<String>,
    pub input_id: Option<String>,
    pub input_name: Option<String>,
    pub medium: Option<String>,
    pub user_id: Option<i64>,
    pub user_name: Option<String>,
    /// ",3,5,": the others in a shared listening session.
    pub along: Option<String>,
}

/// Which plays to list.
#[derive(Debug, Clone, Default)]
pub struct PlayFilter {
    pub kind: Option<String>,
    pub zone: Option<String>,
    /// Plays on any of these speakers (alone or in a group); used instead of `zone` when set.
    pub outputs: Option<Vec<String>>,
    pub input: Option<String>,
    pub medium: Option<String>,
    pub counted_only: bool,
    pub before: Option<i64>,
    pub from: Option<i64>,
    pub to: Option<i64>,
    /// One person's plays (multi-user): started by them or listened along.
    pub user: Option<i64>,
}

impl Library {
    /// History paused: nothing is recorded.
    pub fn plays_paused(&self) -> bool {
        self.meta_value("history_paused").as_deref() == Some("1")
    }

    pub fn set_plays_paused(&self, on: bool) -> Result<()> {
        self.set_meta_value("history_paused", on.then_some("1"))
    }

    pub fn play_open(&self, p: &PlayStart) -> Result<i64> {
        let c = self.conn.lock();
        c.execute(
            "INSERT INTO plays(kind, started, track_id, path, title, artist, album, album_artist, album_id, duration_ms, zone_id, zone_name, outputs, source, codec, rate, bits, lossless, art_url, input_id, input_name, medium, user_id, user_name, along)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23, ?24, ?25)",
            params![
                p.kind, p.started, p.track_id, p.path, p.title, p.artist, p.album, p.album_artist, p.album_id, p.duration_ms, p.zone_id, p.zone_name,
                p.outputs.to_string(), p.source, p.codec, p.rate, p.bits, p.lossless, p.art_url, p.input_id, p.input_name, p.medium, p.user_id, p.user_name, p.along
            ],
        )?;
        Ok(c.last_insert_rowid())
    }

    /// Note how much of an open play was heard so far (kept if the server stops).
    /// An open play learns better details of what it is (the speaker's own report of a track it
    /// streams arrives a moment after the play opened).
    pub fn play_set_meta(&self, id: i64, title: &str, artist: &str, album: &str, duration_ms: Option<i64>, art_url: Option<&str>) -> Result<()> {
        self.conn.lock().execute(
            "UPDATE plays SET title = ?2, artist = ?3, album = ?4, duration_ms = COALESCE(?5, duration_ms), art_url = COALESCE(?6, art_url) WHERE id = ?1 AND ended IS NULL",
            params![id, title, artist, album, duration_ms, art_url],
        )?;
        Ok(())
    }

    /// Who listened along (",3,5,"; multi-user phase 10).
    pub fn play_set_along(&self, id: i64, along: Option<&str>) -> Result<()> {
        self.conn.lock().execute("UPDATE plays SET along = ?2 WHERE id = ?1", params![id, along])?;
        Ok(())
    }

    pub fn play_progress(&self, id: i64, played_ms: i64) -> Result<()> {
        let d: Option<i64> = self.conn.lock().query_row("SELECT duration_ms FROM plays WHERE id = ?1", [id], |r| r.get(0)).optional()?.flatten();
        let counted = counts(played_ms, d);
        self.conn.lock().execute("UPDATE plays SET played_ms = ?2, counted = ?3 WHERE id = ?1 AND ended IS NULL", params![id, played_ms, counted])?;
        Ok(())
    }

    /// A play ended: counted by the Last.fm rule, otherwise kept as skipped.
    pub fn play_close(&self, id: i64, ended: i64, played_ms: i64) -> Result<bool> {
        let c = self.conn.lock();
        let d: Option<i64> = c.query_row("SELECT duration_ms FROM plays WHERE id = ?1", [id], |r| r.get(0)).optional()?.flatten();
        let counted = counts(played_ms, d);
        c.execute("UPDATE plays SET ended = ?2, played_ms = ?3, counted = ?4, skipped = ?5 WHERE id = ?1", params![id, ended, played_ms, counted, !counted])?;
        Ok(counted)
    }

    /// Plays, newest first.
    pub fn plays(&self, f: &PlayFilter, limit: usize) -> Result<Vec<Play>> {
        let c = self.conn.lock();
        let (zone, on_outputs) = match &f.outputs {
            Some(o) => (None, format!(" AND {}", outputs_clause(o))),
            None => (f.zone.clone(), String::new()),
        };
        let mut st = c.prepare(&format!(
            "SELECT {PLAY_COLS} FROM plays p
              WHERE (?1 IS NULL OR kind = ?1) AND (?2 IS NULL OR zone_id = ?2) AND (?3 IS NULL OR input_id = ?3){on_outputs}
                AND (?4 = 0 OR counted = 1 OR ended IS NULL) AND started < ?5 AND started >= ?6 AND started < ?7
                AND (?9 IS NULL OR medium = ?9) AND (?10 IS NULL OR user_id = ?10 OR along LIKE '%,' || ?10 || ',%')
              ORDER BY started DESC, id DESC LIMIT ?8"
        ))?;
        let r = st.query_map(
            params![f.kind, zone, f.input, f.counted_only, f.before.unwrap_or(i64::MAX), f.from.unwrap_or(0), f.to.unwrap_or(i64::MAX), limit.clamp(1, 500) as i64, f.medium, f.user],
            play_row,
        )?;
        Ok(r.collect::<rusqlite::Result<_>>()?)
    }

    pub fn play(&self, id: i64) -> Result<Option<Play>> {
        Ok(self.conn.lock().query_row(&format!("SELECT {PLAY_COLS} FROM plays WHERE id = ?1"), [id], play_row).optional()?)
    }

    pub fn play_cover(&self, id: i64) -> Result<Option<(Vec<u8>, String)>> {
        let c = self.conn.lock();
        Ok(c.query_row("SELECT a.data, a.mime FROM plays p JOIN heard_art a ON a.hash = p.art WHERE p.id = ?1", [id], |r| Ok((r.get(0)?, r.get(1)?))).optional()?)
    }

    /// Delete one play, or all plays that started in [from, to). Returns how many.
    pub fn plays_delete(&self, id: Option<i64>, range: Option<(i64, i64)>) -> Result<usize> {
        let c = self.conn.lock();
        let n = match (id, range) {
            (Some(id), _) => c.execute("DELETE FROM plays WHERE id = ?1", [id])?,
            (None, Some((a, b))) => {
                if b <= a {
                    bail!("the range is empty");
                }
                c.execute("DELETE FROM plays WHERE started >= ?1 AND started < ?2", params![a, b])?
            }
            (None, None) => 0,
        };
        c.execute("DELETE FROM heard_art WHERE hash NOT IN (SELECT art FROM plays WHERE art IS NOT NULL)", [])?;
        Ok(n)
    }

    /// At startup: plays still open belong to a session that ended with the server. They end
    /// after what was heard of them (noted while they played).
    pub fn close_open_plays(&self) -> Result<()> {
        let c = self.conn.lock();
        c.execute("UPDATE plays SET ended = started + played_ms, skipped = (counted = 0) WHERE ended IS NULL AND kind != 'input'", [])?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_lastfm_rule() {
        assert!(!counts(29_000, Some(60_000)), "under 30 s never counts");
        assert!(counts(30_000, Some(60_000)), "30 s of a 1-minute track: half");
        assert!(!counts(100_000, Some(600_000)), "100 s of a 10-minute track: neither half nor 4 minutes");
        assert!(counts(240_000, Some(1_200_000)), "4 minutes of a 20-minute track");
        assert!(counts(31_000, None), "no length known: 30 s");
    }

    fn lib() -> Library {
        Library::open(std::path::Path::new(":memory:"), vec![]).unwrap()
    }

    #[test]
    fn open_progress_close() {
        let l = lib();
        let id = l.play_open(&PlayStart { kind: "library".into(), started: 1000, title: "T".into(), duration_ms: Some(200_000), ..Default::default() }).unwrap();
        assert!(l.play(id).unwrap().unwrap().ended.is_none());
        l.play_progress(id, 50_000).unwrap();
        assert!(!l.play(id).unwrap().unwrap().counted);
        assert!(l.play_close(id, 200_000, 120_000).unwrap());
        let p = l.play(id).unwrap().unwrap();
        assert!(p.counted && !p.skipped && p.ended == Some(200_000) && p.played_ms == 120_000);
        let s = l.play_open(&PlayStart { kind: "library".into(), started: 300_000, title: "S".into(), duration_ms: Some(200_000), ..Default::default() }).unwrap();
        assert!(!l.play_close(s, 310_000, 10_000).unwrap());
        assert!(l.play(s).unwrap().unwrap().skipped);
        let f = PlayFilter { counted_only: true, ..Default::default() };
        assert_eq!(l.plays(&f, 10).unwrap().len(), 1);
        assert_eq!(l.plays(&PlayFilter::default(), 10).unwrap().len(), 2);
    }

    #[test]
    fn a_restart_closes_open_plays_after_what_was_heard() {
        let l = lib();
        let id = l.play_open(&PlayStart { kind: "library".into(), started: 1000, title: "T".into(), duration_ms: Some(100_000), ..Default::default() }).unwrap();
        l.play_progress(id, 60_000).unwrap();
        l.close_open_plays().unwrap();
        let p = l.play(id).unwrap().unwrap();
        assert_eq!(p.ended, Some(61_000));
        assert!(p.counted && !p.skipped);
    }

    #[test]
    fn the_old_input_history_moves_in() {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch("CREATE TABLE heard (id INTEGER PRIMARY KEY, input_id TEXT, input_name TEXT, zones TEXT, title TEXT, artist TEXT, album TEXT, mbid TEXT, source TEXT, player TEXT, art INTEGER, started INTEGER, ended INTEGER);
            INSERT INTO heard VALUES (1, 'bi:x:system', 'PC', 'Den', 'Song', 'Band', 'LP', NULL, 'mpris', 'Spotify', NULL, 1000, 61000);").unwrap();
        migrate(&c).unwrap();
        let (kind, title, played, counted, zone): (String, String, i64, i64, String) =
            c.query_row("SELECT kind, title, played_ms, counted, zone_name FROM plays", [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))).unwrap();
        assert_eq!((kind.as_str(), title.as_str(), played, counted, zone.as_str()), ("input", "Song", 60_000, 1, "Den"));
        assert!(c.query_row("SELECT 1 FROM sqlite_master WHERE name = 'heard'", [], |_| Ok(())).optional().unwrap().is_none(), "the old table is gone");
    }
}
