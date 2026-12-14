//! Local music library: SQLite storage, filesystem scanner, artwork.

pub mod analysis;
pub mod collections;
pub mod covers;
mod details;
pub mod drafts;
pub mod edits;
pub mod foryou;
pub mod history;
pub mod moods;
pub mod origins;
pub mod plays;
pub mod query;
pub mod reports;
mod scan;
pub mod suggestions;
pub mod tags;
pub mod writeback;

use std::path::{Path, PathBuf};

use anyhow::Result;
use parking_lot::Mutex;
use rusqlite::{Connection, OptionalExtension, params};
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
-- Streaming albums/artists the user added to the collection (links, not copies).
CREATE TABLE IF NOT EXISTS linked_albums (
    service    TEXT NOT NULL,
    service_id TEXT NOT NULL,
    data       TEXT NOT NULL,         -- JSON (services::SAlbum)
    title      TEXT NOT NULL COLLATE NOCASE,
    artist     TEXT NOT NULL COLLATE NOCASE,
    added_at   INTEGER NOT NULL,
    PRIMARY KEY (service, service_id)
);
CREATE TABLE IF NOT EXISTS linked_artists (
    service    TEXT NOT NULL,
    service_id TEXT NOT NULL,
    data       TEXT NOT NULL,         -- JSON (services::SArtist)
    name       TEXT NOT NULL COLLATE NOCASE,
    added_at   INTEGER NOT NULL,
    PRIMARY KEY (service, service_id)
);
-- The Spotify account's own library, mirrored (Spotify library plan): saved albums, followed
-- artists, playlists. Replaced kind by kind on every sync; read-only.
CREATE TABLE IF NOT EXISTS spotify_library (
    kind       TEXT NOT NULL,         -- album, artist, playlist, track (Liked Songs)
    spotify_id TEXT NOT NULL,
    data       TEXT NOT NULL,         -- JSON (services::SAlbum / SArtist / webapi::Playlist / QueueTrack)
    added_at   INTEGER NOT NULL,      -- when it was saved in Spotify (s; 0: unknown)
    position   INTEGER NOT NULL,      -- Spotify's order
    PRIMARY KEY (kind, spotify_id)
);
CREATE TABLE IF NOT EXISTS radio_stations (
    uuid     TEXT PRIMARY KEY,
    data     TEXT NOT NULL,           -- JSON (services::radio::Station)
    name     TEXT NOT NULL COLLATE NOCASE,
    added_at INTEGER NOT NULL
);
-- Artwork fetched from online sources. Keyed by normalized names so it survives rescans.
CREATE TABLE IF NOT EXISTS remote_art (
    kind       TEXT NOT NULL,          -- 'album' | 'artist'
    key        TEXT NOT NULL,
    status     TEXT NOT NULL,          -- 'ok' | 'missing' | 'error'
    mime       TEXT,
    data       BLOB,
    source     TEXT,
    fetched_at INTEGER NOT NULL,
    PRIMARY KEY (kind, key)
);
-- Every artist credited on a track (split from "A; B", "A feat. B"), incl. the main one.
CREATE TABLE IF NOT EXISTS track_artists (
    track_id  INTEGER NOT NULL REFERENCES tracks(id) ON DELETE CASCADE,
    artist_id INTEGER NOT NULL REFERENCES artists(id),
    PRIMARY KEY (track_id, artist_id)
);
CREATE INDEX IF NOT EXISTS track_artists_artist ON track_artists(artist_id);
-- Playlists keep the file path too, so entries survive a rescan that renumbers tracks.
CREATE TABLE IF NOT EXISTS playlists (
    id         INTEGER PRIMARY KEY,
    name       TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS playlist_tracks (
    playlist_id INTEGER NOT NULL REFERENCES playlists(id) ON DELETE CASCADE,
    pos         INTEGER NOT NULL,
    track_id    INTEGER,
    path        TEXT NOT NULL,
    PRIMARY KEY (playlist_id, pos)
);
-- Favourites by natural key (track path, album artist+title, artist name): rescans renumber ids.
CREATE TABLE IF NOT EXISTS favorites (
    kind     TEXT NOT NULL,     -- 'track' | 'album' | 'artist' | 'spotify' (key: uri; data: JSON)
    key      TEXT NOT NULL,
    added_at INTEGER NOT NULL,
    user_id  INTEGER NOT NULL DEFAULT 0,   -- whose (0: the household's: guests, before accounts)
    PRIMARY KEY (kind, key, user_id)
);
CREATE TABLE IF NOT EXISTS meta (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
);
-- Album/artist information fetched online (Wikipedia, MusicBrainz, news), JSON.
CREATE TABLE IF NOT EXISTS remote_info (
    kind       TEXT NOT NULL,
    key        TEXT NOT NULL,
    data       TEXT NOT NULL,
    fetched_at INTEGER NOT NULL,
    PRIMARY KEY (kind, key)
);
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
    /// ReplayGain from the tags: track gain (dB), track peak, album gain (dB), album peak.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub replaygain: Option<[Option<f64>; 4]>,
    /// The ReplayGain above was measured by the audio analysis (no tags in the file).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub rg_measured: bool,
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
    /// Music folders from the config file or `HEARTH_MUSIC`.
    config_dirs: Vec<PathBuf>,
    /// Music folders added in the web app (Settings → Music folders), kept in the settings table.
    added_dirs: parking_lot::RwLock<Vec<PathBuf>>,
}

/// Tracks with their ReplayGain: from the tags, or (files without any ReplayGain tags)
/// measured by the audio analysis, referenced to −18 LUFS like ReplayGain 2.0.
const TRACK_SELECT: &str = "SELECT t.id, t.path, t.title, t.artist, t.album_id, al.title, ar.name,
    t.track_no, t.disc_no, t.genre, t.duration_ms, t.sample_rate, t.bit_depth, t.channels, t.codec,
    CASE WHEN t.rg_track_gain IS NULL AND t.rg_album_gain IS NULL THEN -18.0 - ta.lufs ELSE t.rg_track_gain END,
    CASE WHEN t.rg_track_gain IS NULL AND t.rg_album_gain IS NULL THEN ta.true_peak ELSE t.rg_track_peak END,
    CASE WHEN t.rg_track_gain IS NULL AND t.rg_album_gain IS NULL THEN -18.0 - alo.lufs ELSE t.rg_album_gain END,
    CASE WHEN t.rg_track_gain IS NULL AND t.rg_album_gain IS NULL THEN alo.peak ELSE t.rg_album_peak END,
    (t.rg_track_gain IS NULL AND t.rg_album_gain IS NULL AND ta.lufs IS NOT NULL)
    FROM tracks t JOIN albums al ON al.id = t.album_id JOIN artists ar ON ar.id = al.artist_id
    LEFT JOIN track_analysis ta ON ta.path = t.path AND ta.mtime = t.mtime AND ta.status = 'ok'
    LEFT JOIN album_keys ak ON ak.album_id = t.album_id
    LEFT JOIN album_loudness alo ON alo.album_key = ak.key";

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
        replaygain: {
            let rg: [Option<f64>; 4] = [r.get(15)?, r.get(16)?, r.get(17)?, r.get(18)?];
            rg.iter().any(Option::is_some).then_some(rg)
        },
        rg_measured: r.get::<_, Option<bool>>(19)?.unwrap_or(false),
    })
}

fn row_album(r: &rusqlite::Row<'_>) -> rusqlite::Result<Album> {
    Ok(Album { id: r.get(0)?, title: r.get(1)?, artist_id: r.get(2)?, artist: r.get(3)?, year: r.get(4)?, track_count: r.get(5)?, duration_ms: r.get(6)? })
}

/// Normalized lookup key for downloaded artwork.
pub fn art_key(parts: &[&str]) -> String {
    parts.iter().map(|p| p.trim().to_lowercase()).collect::<Vec<_>>().join("\u{1f}")
}

/// Artists that are placeholders, not people or bands.
pub fn is_placeholder_artist(name: &str) -> bool {
    matches!(name.trim().to_lowercase().as_str(), "various artists" | "unknown artist" | "various" | "va" | "")
}

/// Work still to do for the online artwork fetcher.
#[derive(Debug, Clone)]
pub struct ArtTask {
    pub id: i64,
    pub key: String,
    pub title: String,
    pub artist: String,
}

fn now_secs() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

fn like_pattern(q: &str) -> String {
    let escaped = q.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_");
    format!("%{escaped}%")
}

impl Library {
    pub fn open(db: &Path, music_dirs: Vec<PathBuf>) -> Result<Self> {
        let mut conn = Connection::open(db)?;
        // settings, plugins and the history share the file through their own connections: wait
        // for another's write instead of failing at once with "database is locked"
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        // transactions take the write lock when they begin: one that started reading could
        // not upgrade after another connection wrote, and would fail at once (the busy
        // timeout doesn't apply to that)
        conn.set_transaction_behavior(rusqlite::TransactionBehavior::Immediate);
        conn.execute_batch(SCHEMA)?;
        conn.execute_batch(tags::SCHEMA)?;
        conn.execute_batch(analysis::SCHEMA)?;
        analysis::migrate(&conn)?;
        conn.execute_batch(drafts::SCHEMA)?;
        conn.execute_batch(origins::SCHEMA)?;
        for col in ["start_sample INTEGER", "end_sample INTEGER"] {
            let _ = conn.execute(&format!("ALTER TABLE draft_tracks ADD COLUMN {col}"), []);
        }
        conn.execute_batch("PRAGMA foreign_keys = ON;")?;
        // Columns added later; "duplicate column" errors on existing databases are expected.
        for col in ["rg_track_gain REAL", "rg_track_peak REAL", "rg_album_gain REAL", "rg_album_peak REAL"] {
            let _ = conn.execute(&format!("ALTER TABLE tracks ADD COLUMN {col}"), []);
        }
        // Multi-user phase 3: playlists have an owner (NULL: the household's, as before) and a
        // visibility; entries have a stable id and who added them, when.
        for col in ["owner INTEGER", "visibility TEXT NOT NULL DEFAULT 'shared'"] {
            let _ = conn.execute(&format!("ALTER TABLE playlists ADD COLUMN {col}"), []);
        }
        for col in ["uid INTEGER", "added_by INTEGER", "added_at INTEGER"] {
            let _ = conn.execute(&format!("ALTER TABLE playlist_tracks ADD COLUMN {col}"), []);
        }
        // Spotify library plan: playlists and favourites hold Spotify tracks too (path/key: the
        // track's uri, `data`: its title, artist, album, cover, length as JSON)
        let _ = conn.execute("ALTER TABLE playlist_tracks ADD COLUMN data TEXT", []);
        let _ = conn.execute("UPDATE playlist_tracks SET uid = rowid WHERE uid IS NULL", []);
        // Multi-user phase 6: favourites per person. Older databases get the table rebuilt with
        // a person column (their favourites become the household's, user 0).
        let has_user: bool = conn.prepare("SELECT user_id FROM favorites LIMIT 0").is_ok();
        if !has_user {
            conn.execute_batch(
                "BEGIN;
                 CREATE TABLE favorites_v2 (kind TEXT NOT NULL, key TEXT NOT NULL, added_at INTEGER NOT NULL, user_id INTEGER NOT NULL DEFAULT 0, PRIMARY KEY (kind, key, user_id));
                 INSERT INTO favorites_v2(kind, key, added_at, user_id) SELECT kind, key, added_at, 0 FROM favorites;
                 DROP TABLE favorites;
                 ALTER TABLE favorites_v2 RENAME TO favorites;
                 COMMIT;",
            )?;
        }
        // Spotify tracks as favourites (kind 'spotify', key: the uri, data: its details as JSON)
        let _ = conn.execute("ALTER TABLE favorites ADD COLUMN data TEXT", []);
        // when an album came into the library ("new from artists you like"); NULL: before this
        let _ = conn.execute("ALTER TABLE albums ADD COLUMN added_at INTEGER", []);
        // Schema v2 reads ReplayGain and multiple artists: re-read every file once.
        let version: i64 = conn.query_row("SELECT value FROM meta WHERE key = 'schema'", [], |r| r.get::<_, String>(0)).ok().and_then(|v| v.parse().ok()).unwrap_or(1);
        if version < 2 {
            conn.execute("UPDATE tracks SET mtime = 0", [])?;
            conn.execute("INSERT OR REPLACE INTO meta(key, value) VALUES ('schema', '2')", [])?;
        }
        // Schema v3: genres as tags; v4: tag categories. Also (re)creates the tag views.
        tags::migrate(&conn, version)?;
        covers::migrate(&conn)?;
        edits::migrate(&conn)?;
        plays::migrate(&conn)?;
        conn.execute("INSERT OR REPLACE INTO meta(key, value) VALUES ('schema', '4')", [])?;
        Ok(Self { conn: Mutex::new(conn), config_dirs: music_dirs, added_dirs: parking_lot::RwLock::new(Vec::new()) })
    }

    /// Every music folder: the config's first, then the ones added in the web app.
    pub fn music_dirs(&self) -> Vec<PathBuf> {
        let mut v = self.config_dirs.clone();
        for d in self.added_dirs.read().iter() {
            if !v.contains(d) {
                v.push(d.clone());
            }
        }
        v
    }

    /// The music folders from the config file or `HEARTH_MUSIC` (not changeable in the app).
    pub fn config_dirs(&self) -> &[PathBuf] {
        &self.config_dirs
    }

    /// The music folders added in the web app.
    pub fn added_dirs(&self) -> Vec<PathBuf> {
        self.added_dirs.read().clone()
    }

    pub fn set_added_dirs(&self, dirs: Vec<PathBuf>) {
        *self.added_dirs.write() = dirs;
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
            "SELECT ar.id, ar.name,
                    (SELECT COUNT(*) FROM albums al WHERE al.artist_id = ar.id)
                  + (SELECT COUNT(DISTINCT t.album_id) FROM track_artists ta JOIN tracks t ON t.id = ta.track_id
                     JOIN albums al ON al.id = t.album_id WHERE ta.artist_id = ar.id AND al.artist_id != ar.id)
             FROM artists ar
             WHERE (?1 IS NULL OR ar.name LIKE ?1 ESCAPE '\\')
               AND (EXISTS (SELECT 1 FROM albums al WHERE al.artist_id = ar.id)
                    OR EXISTS (SELECT 1 FROM track_artists ta WHERE ta.artist_id = ar.id))
             ORDER BY ar.name COLLATE NOCASE",
        )?;
        let rows = st.query_map(params![q.map(like_pattern)], |r| Ok(Artist { id: r.get(0)?, name: r.get(1)?, album_count: r.get(2)? }))?;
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
        // an own cover (uploaded or picked online) wins
        if let Some(c) = self.custom_cover(album_id)? {
            return Ok(Some(c));
        }
        let (art_path, embedded): (Option<String>, Option<String>) = {
            let c = self.conn.lock();
            let art: Option<Option<String>> = c.query_row("SELECT art_path FROM albums WHERE id = ?1", [album_id], |r| r.get(0)).optional()?;
            let Some(art) = art else { return Ok(None) };
            let emb = c.query_row("SELECT path FROM tracks WHERE album_id = ?1 AND embedded_art = 1 LIMIT 1", [album_id], |r| r.get(0)).optional()?;
            (art, emb)
        };
        if let Some(p) = art_path {
            if let Ok(data) = std::fs::read(&p) {
                let mime = if p.to_lowercase().ends_with(".png") { "image/png" } else { "image/jpeg" };
                return Ok(Some((data, mime.into())));
            }
        }
        if let Some(p) = embedded {
            if let Some(pic) = scan::embedded_picture(Path::new(&p)) {
                return Ok(Some(pic));
            }
        }
        // Finally, artwork downloaded by the online fetcher.
        let key = {
            let c = self.conn.lock();
            c.query_row("SELECT ar.name, al.title FROM albums al JOIN artists ar ON ar.id = al.artist_id WHERE al.id = ?1", [album_id], |r| {
                Ok(art_key(&[&r.get::<_, String>(0)?, &r.get::<_, String>(1)?]))
            })
            .optional()?
        };
        match key {
            Some(k) => self.remote_art("album", &k),
            None => Ok(None),
        }
    }

    /// Remove a downloaded album cover and remember not to fetch it again.
    /// Returns false if the album has no downloaded cover (local art can't be removed here).
    pub fn reject_album_art(&self, album_id: i64) -> Result<bool> {
        let key = {
            let c = self.conn.lock();
            c.query_row("SELECT ar.name, al.title FROM albums al JOIN artists ar ON ar.id = al.artist_id WHERE al.id = ?1", [album_id], |r| {
                Ok(art_key(&[&r.get::<_, String>(0)?, &r.get::<_, String>(1)?]))
            })
            .optional()?
        };
        let Some(key) = key else { return Ok(false) };
        self.reject("album", &key)
    }

    pub fn reject_artist_image(&self, artist_id: i64) -> Result<bool> {
        let name: Option<String> = {
            let c = self.conn.lock();
            c.query_row("SELECT name FROM artists WHERE id = ?1", [artist_id], |r| r.get(0)).optional()?
        };
        let Some(name) = name else { return Ok(false) };
        self.reject("artist", &art_key(&[&name]))
    }

    /// Use an uploaded picture for an artist (JPEG, PNG or WebP, at most 4 MB). It counts as
    /// the user's own: the online lookup never replaces it.
    pub fn set_artist_image(&self, artist_id: i64, data: &[u8]) -> Result<()> {
        if data.len() > tags::MAX_IMAGE {
            anyhow::bail!("the picture is larger than {} MB", tags::MAX_IMAGE >> 20);
        }
        let mime = tags::image_type(data).ok_or_else(|| anyhow::anyhow!("a JPEG, PNG or WebP picture, please"))?;
        let name: Option<String> = {
            let c = self.conn.lock();
            c.query_row("SELECT name FROM artists WHERE id = ?1", [artist_id], |r| r.get(0)).optional()?
        };
        let name = name.ok_or_else(|| anyhow::anyhow!("no such artist"))?;
        self.store_remote_art("artist", &art_key(&[&name]), "ok", Some((data, mime)), Some("upload"))
    }

    /// A version of the artist's picture (changes when it's replaced), for the browser cache.
    pub fn artist_image_version(&self, artist_id: i64) -> Result<Option<String>> {
        let c = self.conn.lock();
        let Some(name) = c.query_row("SELECT name FROM artists WHERE id = ?1", [artist_id], |r| r.get::<_, String>(0)).optional()? else { return Ok(None) };
        Ok(c.query_row(
            "SELECT fetched_at || '-' || length(data) || '-' || COALESCE(source, '') FROM remote_art
             WHERE kind = 'artist' AND key = ?1 AND status = 'ok' AND data IS NOT NULL",
            [art_key(&[&name])],
            |r| r.get(0),
        )
        .optional()?)
    }

    fn reject(&self, kind: &str, key: &str) -> Result<bool> {
        let n = self.conn.lock().execute(
            "UPDATE remote_art SET status = 'rejected', data = NULL, mime = NULL, fetched_at = ?3
             WHERE kind = ?1 AND key = ?2 AND status = 'ok'",
            params![kind, key, now_secs()],
        )?;
        Ok(n > 0)
    }

    /// Whether the album's displayed cover came from the online fetcher.
    pub fn album_art_is_remote(&self, album_id: i64) -> Result<bool> {
        let c = self.conn.lock();
        Ok(c.query_row(
            "SELECT al.art_path IS NULL
                AND NOT EXISTS (SELECT 1 FROM tracks t WHERE t.album_id = al.id AND t.embedded_art = 1)
                AND EXISTS (SELECT 1 FROM remote_art r JOIN artists ar ON ar.id = al.artist_id
                            WHERE r.kind = 'album' AND r.status = 'ok'
                              AND r.key = lower(trim(ar.name)) || char(31) || lower(trim(al.title)))
             FROM albums al WHERE al.id = ?1",
            [album_id],
            |r| r.get(0),
        )
        .optional()?
        .unwrap_or(false))
    }

    // ---------- the Spotify account's library (mirror) ----------

    /// Replaces the mirrored items of one kind: (spotify id, JSON, added at (s), position).
    pub fn spotify_library_replace(&self, kind: &str, items: &[(String, String, i64)]) -> Result<()> {
        let mut c = self.conn.lock();
        let tx = c.transaction()?;
        tx.execute("DELETE FROM spotify_library WHERE kind = ?1", params![kind])?;
        {
            let mut st = tx.prepare("INSERT OR REPLACE INTO spotify_library(kind, spotify_id, data, added_at, position) VALUES (?1,?2,?3,?4,?5)")?;
            for (i, (id, data, added)) in items.iter().enumerate() {
                st.execute(params![kind, id, data, added, i as i64])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// The mirrored items of one kind in Spotify's order, each JSON with `added_at` (s).
    pub fn spotify_library(&self, kind: &str) -> Result<Vec<serde_json::Value>> {
        let c = self.conn.lock();
        let mut st = c.prepare("SELECT data, added_at FROM spotify_library WHERE kind = ?1 ORDER BY position")?;
        let rows = st.query_map(params![kind], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?;
        Ok(rows
            .filter_map(|r| r.ok())
            .filter_map(|(d, added)| {
                let mut v: serde_json::Value = serde_json::from_str(&d).ok()?;
                v["added_at"] = added.into();
                Some(v)
            })
            .collect())
    }

    pub fn spotify_library_clear(&self) -> Result<usize> {
        Ok(self.conn.lock().execute("DELETE FROM spotify_library", [])?)
    }

    // ---------- linked streaming items & radio favourites ----------

    pub fn link_album(&self, a: &crate::services::SAlbum) -> Result<()> {
        self.conn.lock().execute(
            "INSERT INTO linked_albums(service, service_id, data, title, artist, added_at) VALUES (?1,?2,?3,?4,?5,?6)
             ON CONFLICT(service, service_id) DO UPDATE SET data=excluded.data, title=excluded.title, artist=excluded.artist",
            params![a.service, a.id, serde_json::to_string(a)?, a.title, a.artist, now_secs()],
        )?;
        Ok(())
    }

    pub fn unlink_album(&self, service: &str, id: &str) -> Result<bool> {
        Ok(self.conn.lock().execute("DELETE FROM linked_albums WHERE service = ?1 AND service_id = ?2", params![service, id])? > 0)
    }

    pub fn linked_albums(&self) -> Result<Vec<crate::services::SAlbum>> {
        let c = self.conn.lock();
        let mut st = c.prepare("SELECT data FROM linked_albums ORDER BY artist, title")?;
        let rows = st.query_map([], |r| r.get::<_, String>(0))?;
        Ok(rows.filter_map(|r| r.ok()).filter_map(|d| serde_json::from_str(&d).ok()).collect())
    }

    pub fn is_album_linked(&self, service: &str, id: &str) -> Result<bool> {
        let c = self.conn.lock();
        Ok(c.query_row("SELECT 1 FROM linked_albums WHERE service = ?1 AND service_id = ?2", params![service, id], |_| Ok(())).optional()?.is_some())
    }

    pub fn link_artist(&self, a: &crate::services::SArtist) -> Result<()> {
        self.conn.lock().execute(
            "INSERT INTO linked_artists(service, service_id, data, name, added_at) VALUES (?1,?2,?3,?4,?5)
             ON CONFLICT(service, service_id) DO UPDATE SET data=excluded.data, name=excluded.name",
            params![a.service, a.id, serde_json::to_string(a)?, a.name, now_secs()],
        )?;
        Ok(())
    }

    pub fn unlink_artist(&self, service: &str, id: &str) -> Result<bool> {
        Ok(self.conn.lock().execute("DELETE FROM linked_artists WHERE service = ?1 AND service_id = ?2", params![service, id])? > 0)
    }

    pub fn linked_artists(&self) -> Result<Vec<crate::services::SArtist>> {
        let c = self.conn.lock();
        let mut st = c.prepare("SELECT data FROM linked_artists ORDER BY name")?;
        let rows = st.query_map([], |r| r.get::<_, String>(0))?;
        Ok(rows.filter_map(|r| r.ok()).filter_map(|d| serde_json::from_str(&d).ok()).collect())
    }

    pub fn is_artist_linked(&self, service: &str, id: &str) -> Result<bool> {
        let c = self.conn.lock();
        Ok(c.query_row("SELECT 1 FROM linked_artists WHERE service = ?1 AND service_id = ?2", params![service, id], |_| Ok(())).optional()?.is_some())
    }

    pub fn save_station(&self, s: &crate::services::radio::Station) -> Result<()> {
        self.conn.lock().execute(
            "INSERT INTO radio_stations(uuid, data, name, added_at) VALUES (?1,?2,?3,?4)
             ON CONFLICT(uuid) DO UPDATE SET data=excluded.data, name=excluded.name",
            params![s.uuid, serde_json::to_string(s)?, s.name, now_secs()],
        )?;
        Ok(())
    }

    pub fn remove_station(&self, uuid: &str) -> Result<bool> {
        Ok(self.conn.lock().execute("DELETE FROM radio_stations WHERE uuid = ?1", [uuid])? > 0)
    }

    pub fn stations(&self) -> Result<Vec<crate::services::radio::Station>> {
        let c = self.conn.lock();
        let mut st = c.prepare("SELECT data FROM radio_stations ORDER BY name")?;
        let rows = st.query_map([], |r| r.get::<_, String>(0))?;
        Ok(rows.filter_map(|r| r.ok()).filter_map(|d| serde_json::from_str(&d).ok()).collect())
    }

    /// Downloaded picture of an artist.
    pub fn artist_image(&self, artist_id: i64) -> Result<Option<(Vec<u8>, String)>> {
        let name: Option<String> = {
            let c = self.conn.lock();
            c.query_row("SELECT name FROM artists WHERE id = ?1", [artist_id], |r| r.get(0)).optional()?
        };
        match name {
            Some(n) => self.remote_art("artist", &art_key(&[&n])),
            None => Ok(None),
        }
    }

    fn remote_art(&self, kind: &str, key: &str) -> Result<Option<(Vec<u8>, String)>> {
        let c = self.conn.lock();
        Ok(c.query_row("SELECT data, mime FROM remote_art WHERE kind = ?1 AND key = ?2 AND status = 'ok' AND data IS NOT NULL", params![kind, key], |r| {
            Ok((r.get::<_, Vec<u8>>(0)?, r.get::<_, Option<String>>(1)?.unwrap_or_else(|| "image/jpeg".into())))
        })
        .optional()?)
    }

    /// Albums with no local artwork that haven't been looked up online yet. Failed lookups
    /// (network errors) are retried after a day; "not found" is remembered for 30 days.
    pub fn albums_needing_art(&self, limit: u32) -> Result<Vec<ArtTask>> {
        let c = self.conn.lock();
        let mut st = c.prepare(
            "SELECT al.id, ar.name, al.title FROM albums al JOIN artists ar ON ar.id = al.artist_id
             WHERE al.art_path IS NULL
               AND NOT EXISTS (SELECT 1 FROM tracks t WHERE t.album_id = al.id AND t.embedded_art = 1)
             ORDER BY al.id",
        )?;
        let rows: Vec<(i64, String, String)> = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.filter_map(|r| r.ok()).collect();
        let mut out = Vec::new();
        for (id, artist, title) in rows {
            let key = art_key(&[&artist, &title]);
            if self.lookup_due(&c, "album", &key)? {
                out.push(ArtTask { id, key, title, artist });
                if out.len() as u32 >= limit {
                    break;
                }
            }
        }
        Ok(out)
    }

    /// Artists without a downloaded picture that are due for a lookup.
    pub fn artists_needing_image(&self, limit: u32) -> Result<Vec<ArtTask>> {
        let c = self.conn.lock();
        let mut st = c.prepare("SELECT DISTINCT ar.id, ar.name FROM artists ar JOIN albums al ON al.artist_id = ar.id ORDER BY ar.id")?;
        let rows: Vec<(i64, String)> = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.filter_map(|r| r.ok()).collect();
        let mut out = Vec::new();
        for (id, name) in rows {
            if is_placeholder_artist(&name) {
                continue;
            }
            let key = art_key(&[&name]);
            if self.lookup_due(&c, "artist", &key)? {
                out.push(ArtTask { id, key, title: String::new(), artist: name });
                if out.len() as u32 >= limit {
                    break;
                }
            }
        }
        Ok(out)
    }

    fn lookup_due(&self, c: &Connection, kind: &str, key: &str) -> Result<bool> {
        let row: Option<(String, i64)> = c.query_row("SELECT status, fetched_at FROM remote_art WHERE kind = ?1 AND key = ?2", params![kind, key], |r| Ok((r.get(0)?, r.get(1)?))).optional()?;
        let age = |t: i64| now_secs() - t;
        Ok(match row {
            None => true,
            Some((s, t)) if s == "error" => age(t) > 86_400,
            Some((s, t)) if s == "missing" => age(t) > 30 * 86_400,
            Some((s, _)) if s == "rejected" => false, // the user removed a wrong image: never refetch
            Some(_) => false,
        })
    }

    pub fn store_remote_art(&self, kind: &str, key: &str, status: &str, image: Option<(&[u8], &str)>, source: Option<&str>) -> Result<()> {
        self.conn.lock().execute(
            "INSERT INTO remote_art(kind, key, status, mime, data, source, fetched_at) VALUES (?1,?2,?3,?4,?5,?6,?7)
             ON CONFLICT(kind, key) DO UPDATE SET status=excluded.status, mime=excluded.mime, data=excluded.data,
                source=excluded.source, fetched_at=excluded.fetched_at",
            params![kind, key, status, image.map(|i| i.1), image.map(|i| i.0), source, now_secs()],
        )?;
        Ok(())
    }

    /// Counts for the status page: (albums with downloaded art, artists with pictures, pending lookups).
    pub fn remote_art_stats(&self) -> Result<(i64, i64)> {
        let c = self.conn.lock();
        Ok(c.query_row(
            "SELECT (SELECT COUNT(*) FROM remote_art WHERE kind='album' AND status='ok'),
                    (SELECT COUNT(*) FROM remote_art WHERE kind='artist' AND status='ok')",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?)
    }

    /// Rescan all music directories. Calls `progress` with the number of files examined.
    pub fn scan(&self, progress: impl FnMut(u64)) -> Result<ScanStats> {
        scan::scan(self, progress)
    }
}
