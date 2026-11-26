//! Playlists, favourites and "appears on" (albums an artist is credited on as a track artist).

use anyhow::{anyhow, bail, Result};
use rusqlite::{params, OptionalExtension};
use serde::Serialize;

use super::{art_key, now_secs, row_album, row_track, Album, Library, Track, ALBUM_SELECT, TRACK_SELECT};

#[derive(Debug, Clone, Serialize)]
pub struct Playlist {
    pub id: i64,
    pub name: String,
    pub track_count: i64,
    pub duration_ms: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct Favorites {
    pub tracks: Vec<Track>,
    pub albums: Vec<Album>,
    pub artists: Vec<super::Artist>,
}

impl Library {
    // ---------- playlists ----------

    pub fn playlists(&self) -> Result<Vec<Playlist>> {
        let c = self.conn.lock();
        let mut st = c.prepare(
            "SELECT p.id, p.name, COUNT(t.id), COALESCE(SUM(t.duration_ms), 0), p.updated_at
             FROM playlists p LEFT JOIN playlist_tracks pt ON pt.playlist_id = p.id
             LEFT JOIN tracks t ON t.id = pt.track_id OR (pt.track_id IS NULL AND t.path = pt.path)
             GROUP BY p.id ORDER BY p.name COLLATE NOCASE",
        )?;
        let rows = st.query_map([], |r| {
            Ok(Playlist { id: r.get(0)?, name: r.get(1)?, track_count: r.get(2)?, duration_ms: r.get(3)?, updated_at: r.get(4)? })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn create_playlist(&self, name: &str, track_ids: &[i64]) -> Result<i64> {
        let name = name.trim();
        if name.is_empty() || name.chars().count() > 120 {
            bail!("playlist name must be 1–120 characters");
        }
        let id = {
            let c = self.conn.lock();
            let now = now_secs();
            c.execute("INSERT INTO playlists(name, created_at, updated_at) VALUES (?1, ?2, ?2)", params![name, now])?;
            c.last_insert_rowid()
        };
        if !track_ids.is_empty() {
            self.add_to_playlist(id, track_ids, None)?;
        }
        Ok(id)
    }

    pub fn rename_playlist(&self, id: i64, name: &str) -> Result<()> {
        let name = name.trim();
        if name.is_empty() || name.chars().count() > 120 {
            bail!("playlist name must be 1–120 characters");
        }
        let n = self.conn.lock().execute("UPDATE playlists SET name = ?2, updated_at = ?3 WHERE id = ?1", params![id, name, now_secs()])?;
        if n == 0 {
            bail!("no such playlist");
        }
        Ok(())
    }

    pub fn delete_playlist(&self, id: i64) -> Result<()> {
        let c = self.conn.lock();
        c.execute("DELETE FROM playlist_tracks WHERE playlist_id = ?1", [id])?;
        Library::forget_playlist_tags(&c, id)?;
        c.execute("DELETE FROM playlists WHERE id = ?1", [id])?;
        Ok(())
    }

    /// Tracks of a playlist in order; entries whose track id changed (rescan) are found by path.
    pub fn playlist(&self, id: i64) -> Result<Option<(Playlist, Vec<Track>)>> {
        let Some(p) = self.playlists()?.into_iter().find(|p| p.id == id) else { return Ok(None) };
        let c = self.conn.lock();
        let entries: Vec<(i64, Option<i64>, String)> = {
            let mut st = c.prepare("SELECT pos, track_id, path FROM playlist_tracks WHERE playlist_id = ?1 ORDER BY pos")?;
            let rows = st.query_map([id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        let by_id = format!("{TRACK_SELECT} WHERE t.id = ?1");
        let by_path = format!("{TRACK_SELECT} WHERE t.path = ?1");
        let mut tracks = Vec::new();
        for (pos, tid, path) in entries {
            let t = match tid {
                Some(tid) => c.query_row(&by_id, [tid], row_track).optional()?.filter(|t| t.path.to_string_lossy() == path),
                None => None,
            };
            let t = match t {
                Some(t) => Some(t),
                None => {
                    let t = c.query_row(&by_path, [&path], row_track).optional()?;
                    if let Some(t) = &t {
                        c.execute("UPDATE playlist_tracks SET track_id = ?3 WHERE playlist_id = ?1 AND pos = ?2", params![id, pos, t.id])?;
                    }
                    t
                }
            };
            if let Some(t) = t {
                tracks.push(t); // missing files are skipped (they come back if the file does)
            }
        }
        Ok(Some((p, tracks)))
    }

    /// Insert tracks at `position` (default: the end).
    pub fn add_to_playlist(&self, id: i64, track_ids: &[i64], position: Option<usize>) -> Result<()> {
        let tracks = self.tracks_by_ids(track_ids)?;
        if tracks.len() != track_ids.len() {
            bail!("unknown track");
        }
        let mut c = self.conn.lock();
        let tx = c.transaction()?;
        let exists: bool = tx.query_row("SELECT 1 FROM playlists WHERE id = ?1", [id], |_| Ok(true)).optional()?.unwrap_or(false);
        if !exists {
            bail!("no such playlist");
        }
        let mut rows: Vec<(Option<i64>, String)> = {
            let mut st = tx.prepare("SELECT track_id, path FROM playlist_tracks WHERE playlist_id = ?1 ORDER BY pos")?;
            let r = st.query_map([id], |r| Ok((r.get(0)?, r.get(1)?)))?;
            r.collect::<rusqlite::Result<_>>()?
        };
        let at = position.unwrap_or(rows.len()).min(rows.len());
        let new: Vec<(Option<i64>, String)> = tracks.iter().map(|t| (Some(t.id), t.path.to_string_lossy().into_owned())).collect();
        rows.splice(at..at, new);
        write_entries(&tx, id, &rows)?;
        tx.commit()?;
        Ok(())
    }

    pub fn remove_from_playlist(&self, id: i64, index: usize) -> Result<()> {
        self.edit_entries(id, |rows| {
            if index >= rows.len() {
                bail!("no entry {index}");
            }
            rows.remove(index);
            Ok(())
        })
    }

    pub fn move_in_playlist(&self, id: i64, from: usize, to: usize) -> Result<()> {
        self.edit_entries(id, |rows| {
            if from >= rows.len() || to >= rows.len() {
                bail!("position out of range");
            }
            let e = rows.remove(from);
            rows.insert(to, e);
            Ok(())
        })
    }

    fn edit_entries(&self, id: i64, f: impl FnOnce(&mut Vec<(Option<i64>, String)>) -> Result<()>) -> Result<()> {
        let mut c = self.conn.lock();
        let tx = c.transaction()?;
        let mut rows: Vec<(Option<i64>, String)> = {
            let mut st = tx.prepare("SELECT track_id, path FROM playlist_tracks WHERE playlist_id = ?1 ORDER BY pos")?;
            let r = st.query_map([id], |r| Ok((r.get(0)?, r.get(1)?)))?;
            r.collect::<rusqlite::Result<_>>()?
        };
        f(&mut rows)?;
        write_entries(&tx, id, &rows)?;
        tx.commit()?;
        Ok(())
    }

    // ---------- favourites ----------

    fn favorite_key(&self, kind: &str, id: i64) -> Result<String> {
        let c = self.conn.lock();
        let key: Option<String> = match kind {
            "track" => c.query_row("SELECT path FROM tracks WHERE id = ?1", [id], |r| r.get(0)).optional()?,
            "album" => c
                .query_row(
                    "SELECT ar.name, al.title FROM albums al JOIN artists ar ON ar.id = al.artist_id WHERE al.id = ?1",
                    [id],
                    |r| Ok(art_key(&[&r.get::<_, String>(0)?, &r.get::<_, String>(1)?])),
                )
                .optional()?,
            "artist" => c.query_row("SELECT name FROM artists WHERE id = ?1", [id], |r| Ok(art_key(&[&r.get::<_, String>(0)?]))).optional()?,
            _ => bail!("kind must be track, album or artist"),
        };
        key.ok_or_else(|| anyhow!("no such {kind}"))
    }

    pub fn set_favorite(&self, kind: &str, id: i64, on: bool) -> Result<()> {
        let key = self.favorite_key(kind, id)?;
        let c = self.conn.lock();
        if on {
            c.execute("INSERT OR IGNORE INTO favorites(kind, key, added_at) VALUES (?1, ?2, ?3)", params![kind, key, now_secs()])?;
        } else {
            c.execute("DELETE FROM favorites WHERE kind = ?1 AND key = ?2", params![kind, key])?;
        }
        Ok(())
    }

    pub fn favorites(&self) -> Result<Favorites> {
        let c = self.conn.lock();
        let tracks = {
            let sql = format!("{TRACK_SELECT} JOIN favorites f ON f.kind = 'track' AND f.key = t.path ORDER BY f.added_at DESC");
            let mut st = c.prepare(&sql)?;
            let r = st.query_map([], row_track)?;
            r.collect::<rusqlite::Result<Vec<_>>>()?
        };
        let albums = {
            let sql = format!(
                "{ALBUM_SELECT} JOIN favorites f ON f.kind = 'album'
                   AND f.key = lower(trim(ar.name)) || char(31) || lower(trim(al.title))
                 GROUP BY al.id ORDER BY MAX(f.added_at) DESC"
            );
            let mut st = c.prepare(&sql)?;
            let r = st.query_map([], row_album)?;
            r.collect::<rusqlite::Result<Vec<_>>>()?
        };
        let artists = {
            let mut st = c.prepare(
                "SELECT ar.id, ar.name, (SELECT COUNT(*) FROM albums al WHERE al.artist_id = ar.id)
                 FROM artists ar JOIN favorites f ON f.kind = 'artist' AND f.key = lower(trim(ar.name))
                 ORDER BY f.added_at DESC",
            )?;
            let r = st.query_map([], |r| Ok(super::Artist { id: r.get(0)?, name: r.get(1)?, album_count: r.get(2)? }))?;
            r.collect::<rusqlite::Result<Vec<_>>>()?
        };
        Ok(Favorites { tracks, albums, artists })
    }

    // ---------- multiple artists ----------

    /// Albums by others on which the artist is credited on at least one track.
    /// The artist's songs on other people's albums (compilations, soundtracks, guest spots),
    /// in album order.
    pub fn artist_tracks_elsewhere(&self, artist_id: i64) -> Result<Vec<Track>> {
        let c = self.conn.lock();
        let sql = format!(
            "{TRACK_SELECT} WHERE al.artist_id != ?1 AND t.id IN (SELECT ta2.track_id FROM track_artists ta2 WHERE ta2.artist_id = ?1)
             ORDER BY al.year, al.title COLLATE NOCASE, t.disc_no, t.track_no"
        );
        let mut st = c.prepare(&sql)?;
        let r = st.query_map([artist_id], row_track)?;
        Ok(r.collect::<rusqlite::Result<_>>()?)
    }

    pub fn appearances(&self, artist_id: i64) -> Result<Vec<Album>> {
        let c = self.conn.lock();
        let sql = format!(
            "{ALBUM_SELECT} WHERE al.artist_id != ?1 AND al.id IN (
                SELECT t2.album_id FROM track_artists ta JOIN tracks t2 ON t2.id = ta.track_id WHERE ta.artist_id = ?1)
             GROUP BY al.id ORDER BY al.year, al.title"
        );
        let mut st = c.prepare(&sql)?;
        let r = st.query_map([artist_id], row_album)?;
        Ok(r.collect::<rusqlite::Result<_>>()?)
    }
}

fn write_entries(tx: &rusqlite::Transaction<'_>, id: i64, rows: &[(Option<i64>, String)]) -> Result<()> {
    tx.execute("DELETE FROM playlist_tracks WHERE playlist_id = ?1", [id])?;
    for (pos, (tid, path)) in rows.iter().enumerate() {
        tx.execute("INSERT INTO playlist_tracks(playlist_id, pos, track_id, path) VALUES (?1, ?2, ?3, ?4)", params![id, pos as i64, tid, path])?;
    }
    tx.execute("UPDATE playlists SET updated_at = ?2 WHERE id = ?1", params![id, now_secs()])?;
    Ok(())
}
