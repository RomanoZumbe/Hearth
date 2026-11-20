//! Local music library: SQLite storage, filesystem scanner, artwork.

mod scan;

use std::path::{Path, PathBuf};

use anyhow::Result;
use parking_lot::Mutex;
use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;

pub use scan::ScanStats;

const SCHEMA: &str = r#"
PRAGMA journal_mode = WAL;
PRAGMA foreign_keys = ON;
CREATE TABLE IF NOT EXISTS artists (
    id    INTEGER PRIMARY KEY,
    name  TEXT NOT NULL UNIQUE COLLATE NOCASE
);
CREATE TABLE IF NOT EXISTS albums (
    id        INTEGER PRIMARY KEY,
    title     TEXT NOT NULL COLLATE NOCASE,
    artist_id INTEGER NOT NULL REFERENCES artists(id),
    year      INTEGER,
    art_path  TEXT,
    UNIQUE (title, artist_id)
);
CREATE TABLE IF NOT EXISTS tracks (
    id           INTEGER PRIMARY KEY,
    path         TEXT NOT NULL UNIQUE,
    mtime        INTEGER NOT NULL,
    size         INTEGER NOT NULL,
    title        TEXT NOT NULL,
    artist       TEXT NOT NULL,
    album_id     INTEGER NOT NULL REFERENCES albums(id),
    track_no     INTEGER,
    disc_no      INTEGER,
    genre        TEXT,
    duration_ms  INTEGER NOT NULL,
    sample_rate  INTEGER,
    bit_depth    INTEGER,
    channels     INTEGER,
    codec        TEXT,
    embedded_art INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS tracks_album ON tracks(album_id);
CREATE INDEX IF NOT EXISTS albums_artist ON albums(artist_id);
"#;

#[derive(Debug, Clone, Serialize)]
pub struct Artist {
    pub id: i64,
    pub name: String,
    pub album_count: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct Album {
    pub id: i64,
    pub title: String,
    pub artist_id: i64,
    pub artist: String,
    pub year: Option<i64>,
    pub track_count: i64,
    pub duration_ms: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct Track {
    pub id: i64,
    #[serde(skip)]
    pub path: PathBuf,
    pub title: String,
    pub artist: String,
    pub album_id: i64,
    pub album: String,
    pub album_artist: String,
    pub track_no: Option<i64>,
    pub disc_no: Option<i64>,
    pub genre: Option<String>,
    pub duration_ms: i64,
    pub sample_rate: Option<i64>,
    pub bit_depth: Option<i64>,
    pub channels: Option<i64>,
    pub codec: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Stats {
    pub artists: i64,
    pub albums: i64,
    pub tracks: i64,
    pub duration_ms: i64,
}

pub struct Library {
    conn: Mutex<Connection>,
    pub music_dirs: Vec<PathBuf>,
}

const TRACK_SELECT: &str = "SELECT t.id, t.path, t.title, t.artist, t.album_id, al.title, ar.name,
    t.track_no, t.disc_no, t.genre, t.duration_ms, t.sample_rate, t.bit_depth, t.channels, t.codec
    FROM tracks t JOIN albums al ON al.id = t.album_id JOIN artists ar ON ar.id = al.artist_id";

const ALBUM_SELECT: &str = "SELECT al.id, al.title, al.artist_id, ar.name, al.year,
    COUNT(t.id), COALESCE(SUM(t.duration_ms), 0)
    FROM albums al JOIN artists ar ON ar.id = al.artist_id LEFT JOIN tracks t ON t.album_id = al.id";

fn row_track(r: &rusqlite::Row<'_>) -> rusqlite::Result<Track> {
    Ok(Track {
        id: r.get(0)?,
        path: PathBuf::from(r.get::<_, String>(1)?),
        title: r.get(2)?,
        artist: r.get(3)?,
        album_id: r.get(4)?,
        album: r.get(5)?,
        album_artist: r.get(6)?,
        track_no: r.get(7)?,
        disc_no: r.get(8)?,
        genre: r.get(9)?,
        duration_ms: r.get(10)?,
        sample_rate: r.get(11)?,
        bit_depth: r.get(12)?,
        channels: r.get(13)?,
        codec: r.get(14)?,
    })
}

fn row_album(r: &rusqlite::Row<'_>) -> rusqlite::Result<Album> {
    Ok(Album {
        id: r.get(0)?,
        title: r.get(1)?,
        artist_id: r.get(2)?,
        artist: r.get(3)?,
        year: r.get(4)?,
        track_count: r.get(5)?,
        duration_ms: r.get(6)?,
    })
}

fn like_pattern(q: &str) -> String {
    let escaped = q.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_");
    format!("%{escaped}%")
}

impl Library {
    pub fn open(db: &Path, music_dirs: Vec<PathBuf>) -> Result<Self> {
        let conn = Connection::open(db)?;
        conn.execute_batch(SCHEMA)?;
        Ok(Self { conn: Mutex::new(conn), music_dirs })
    }

    pub fn stats(&self) -> Result<Stats> {
        let c = self.conn.lock();
        Ok(c.query_row(
            "SELECT (SELECT COUNT(*) FROM artists), (SELECT COUNT(*) FROM albums),
                    (SELECT COUNT(*) FROM tracks), (SELECT COALESCE(SUM(duration_ms),0) FROM tracks)",
            [],
            |r| Ok(Stats { artists: r.get(0)?, albums: r.get(1)?, tracks: r.get(2)?, duration_ms: r.get(3)? }),
        )?)
    }

    /// Album artists, with album counts.
    pub fn artists(&self, q: Option<&str>) -> Result<Vec<Artist>> {
        let c = self.conn.lock();
        let mut st = c.prepare(
            "SELECT ar.id, ar.name, COUNT(al.id) FROM artists ar JOIN albums al ON al.artist_id = ar.id
             WHERE ?1 IS NULL OR ar.name LIKE ?1 ESCAPE '\\'
             GROUP BY ar.id ORDER BY ar.name COLLATE NOCASE",
        )?;
        let rows = st.query_map(params![q.map(like_pattern)], |r| {
            Ok(Artist { id: r.get(0)?, name: r.get(1)?, album_count: r.get(2)? })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn albums(&self, artist_id: Option<i64>, q: Option<&str>) -> Result<Vec<Album>> {
        let c = self.conn.lock();
        let sql = format!(
            "{ALBUM_SELECT} WHERE (?1 IS NULL OR al.artist_id = ?1)
               AND (?2 IS NULL OR al.title LIKE ?2 ESCAPE '\\' OR ar.name LIKE ?2 ESCAPE '\\')
             GROUP BY al.id ORDER BY ar.name COLLATE NOCASE, al.year, al.title COLLATE NOCASE"
        );
        let mut st = c.prepare(&sql)?;
        let rows = st.query_map(params![artist_id, q.map(like_pattern)], row_album)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn album(&self, id: i64) -> Result<Option<Album>> {
        let c = self.conn.lock();
        let sql = format!("{ALBUM_SELECT} WHERE al.id = ?1 GROUP BY al.id");
        Ok(c.query_row(&sql, [id], row_album).optional()?)
    }

    pub fn album_tracks(&self, album_id: i64) -> Result<Vec<Track>> {
        let c = self.conn.lock();
        let sql = format!(
            "{TRACK_SELECT} WHERE t.album_id = ?1
             ORDER BY COALESCE(t.disc_no, 1), COALESCE(t.track_no, 9999), t.path"
        );
        let mut st = c.prepare(&sql)?;
        let rows = st.query_map([album_id], row_track)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn track(&self, id: i64) -> Result<Option<Track>> {
        let c = self.conn.lock();
        let sql = format!("{TRACK_SELECT} WHERE t.id = ?1");
        Ok(c.query_row(&sql, [id], row_track).optional()?)
    }

    /// Resolve track ids in order; unknown ids are skipped.
    pub fn tracks_by_ids(&self, ids: &[i64]) -> Result<Vec<Track>> {
        ids.iter().filter_map(|&id| self.track(id).transpose()).collect()
    }

    pub fn search_tracks(&self, q: &str, limit: u32) -> Result<Vec<Track>> {
        let c = self.conn.lock();
        let sql = format!(
            "{TRACK_SELECT} WHERE t.title LIKE ?1 ESCAPE '\\' OR t.artist LIKE ?1 ESCAPE '\\'
                OR al.title LIKE ?1 ESCAPE '\\'
             ORDER BY ar.name COLLATE NOCASE, al.title COLLATE NOCASE, t.disc_no, t.track_no LIMIT ?2"
        );
        let mut st = c.prepare(&sql)?;
        let rows = st.query_map(params![like_pattern(q), limit], row_track)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Cover art for an album: folder image first, then the first embedded picture.
    pub fn album_art(&self, album_id: i64) -> Result<Option<(Vec<u8>, String)>> {
        let (art_path, embedded): (Option<String>, Option<String>) = {
            let c = self.conn.lock();
            let art: Option<Option<String>> = c
                .query_row("SELECT art_path FROM albums WHERE id = ?1", [album_id], |r| r.get(0))
                .optional()?;
            let Some(art) = art else { return Ok(None) };
            let emb = c
                .query_row(
                    "SELECT path FROM tracks WHERE album_id = ?1 AND embedded_art = 1 LIMIT 1",
                    [album_id],
                    |r| r.get(0),
                )
                .optional()?;
            (art, emb)
        };
        if let Some(p) = art_path {
            if let Ok(data) = std::fs::read(&p) {
                let mime = if p.to_lowercase().ends_with(".png") { "image/png" } else { "image/jpeg" };
                return Ok(Some((data, mime.into())));
            }
        }
        if let Some(p) = embedded {
            return Ok(scan::embedded_picture(Path::new(&p)));
        }
        Ok(None)
    }

    /// Rescan all music directories. Calls `progress` with the number of files examined.
    pub fn scan(&self, progress: impl FnMut(u64)) -> Result<ScanStats> {
        scan::scan(self, progress)
    }
}
