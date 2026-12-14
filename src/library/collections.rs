//! Playlists, favourites and "appears on" (albums an artist is credited on as a track artist).

use anyhow::{Result, anyhow, bail};
use rusqlite::{OptionalExtension, params};
use serde::Serialize;

use super::{ALBUM_SELECT, Album, Library, TRACK_SELECT, Track, art_key, now_secs, row_album, row_track};
use crate::spotify::webapi::QueueTrack;

/// Is this playlist entry / favourite a Spotify track (its path or key is the track's uri)?
pub fn is_spotify(path: &str) -> bool {
    path.starts_with("spotify:track:")
}

/// A Spotify track shown where library tracks are: id 0, its uri as the path.
fn spotify_track(t: &QueueTrack) -> Track {
    Track {
        id: 0,
        path: t.uri.clone().into(),
        title: t.title.clone(),
        artist: t.artist.clone(),
        album_id: 0,
        album: t.album.clone(),
        album_artist: String::new(),
        track_no: None,
        disc_no: None,
        genre: None,
        duration_ms: t.duration_ms as i64,
        sample_rate: None,
        bit_depth: None,
        channels: None,
        codec: None,
        replaygain: None,
        rg_measured: false,
    }
}

/// Something to add to a playlist: a library track (by id) or a Spotify track.
#[derive(Debug, Clone)]
pub enum NewEntry {
    Track(i64),
    Spotify(QueueTrack),
}

/// One item of a playlist in order: a library track or a Spotify track.
#[derive(Debug, Clone)]
pub enum PlaylistItem {
    Local(Track),
    Spotify(QueueTrack),
}

#[derive(Debug, Clone, Serialize)]
pub struct Playlist {
    pub id: i64,
    pub name: String,
    pub track_count: i64,
    pub duration_ms: i64,
    pub updated_at: i64,
    /// Who it belongs to (a user id); `None`: the household's (playlists from before accounts).
    pub owner: Option<i64>,
    /// "private" (only its owner), "shared" (others may play it) or "collaborative" (others may
    /// add to it, and reorder it as their role allows).
    pub visibility: String,
}

pub const VISIBILITIES: [&str; 3] = ["private", "shared", "collaborative"];

/// One entry of a playlist: a stable id (kept through reordering), who added it and when.
#[derive(Debug, Clone)]
pub struct Entry {
    pub uid: i64,
    pub track_id: Option<i64>,
    pub path: String,
    pub added_by: Option<i64>,
    pub added_at: Option<i64>,
    /// A Spotify track's details (JSON `QueueTrack`); None for library tracks.
    pub data: Option<String>,
}

/// A playlist's entry with its track, as shown.
#[derive(Debug, Clone, Serialize)]
pub struct ShownEntry {
    pub entry: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub added_by: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub added_at: Option<i64>,
    #[serde(flatten)]
    pub track: Track,
    /// A Spotify track (`track` then has id 0 and the uri as its path).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub spotify: Option<QueueTrack>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Favorites {
    pub tracks: Vec<Track>,
    pub albums: Vec<Album>,
    pub artists: Vec<super::Artist>,
    /// Spotify tracks marked as favourites (newest first).
    pub spotify: Vec<QueueTrack>,
}

impl Library {
    // ---------- playlists ----------

    pub fn playlists(&self) -> Result<Vec<Playlist>> {
        let c = self.conn.lock();
        let mut st = c.prepare(
            "SELECT p.id, p.name, COUNT(t.id) + COUNT(pt.data), COALESCE(SUM(t.duration_ms), 0) + COALESCE(SUM(json_extract(pt.data, '$.duration_ms')), 0),
                    p.updated_at, p.owner, p.visibility
             FROM playlists p LEFT JOIN playlist_tracks pt ON pt.playlist_id = p.id
             LEFT JOIN tracks t ON t.id = pt.track_id OR (pt.track_id IS NULL AND t.path = pt.path)
             GROUP BY p.id ORDER BY p.name COLLATE NOCASE",
        )?;
        let rows =
            st.query_map([], |r| Ok(Playlist { id: r.get(0)?, name: r.get(1)?, track_count: r.get(2)?, duration_ms: r.get(3)?, updated_at: r.get(4)?, owner: r.get(5)?, visibility: r.get(6)? }))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn create_playlist(&self, name: &str, track_ids: &[i64]) -> Result<i64> {
        self.create_playlist_by(name, track_ids, None, "shared")
    }

    /// A new playlist owned by `owner` (None: the household's), with its tracks added by them.
    pub fn create_playlist_by(&self, name: &str, track_ids: &[i64], owner: Option<i64>, visibility: &str) -> Result<i64> {
        let name = name.trim();
        if name.is_empty() || name.chars().count() > 120 {
            bail!("playlist name must be 1–120 characters");
        }
        if !VISIBILITIES.contains(&visibility) {
            bail!("visibility is private, shared or collaborative");
        }
        let id = {
            let c = self.conn.lock();
            let now = now_secs();
            c.execute("INSERT INTO playlists(name, created_at, updated_at, owner, visibility) VALUES (?1, ?2, ?2, ?3, ?4)", params![name, now, owner, visibility])?;
            c.last_insert_rowid()
        };
        if !track_ids.is_empty() {
            self.add_to_playlist_by(id, track_ids, None, owner)?;
        }
        Ok(id)
    }

    pub fn set_playlist_visibility(&self, id: i64, visibility: &str) -> Result<()> {
        if !VISIBILITIES.contains(&visibility) {
            bail!("visibility is private, shared or collaborative");
        }
        if self.conn.lock().execute("UPDATE playlists SET visibility = ?2, updated_at = ?3 WHERE id = ?1", params![id, visibility, now_secs()])? == 0 {
            bail!("no such playlist");
        }
        Ok(())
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
        Ok(self.playlist_entries(id)?.map(|(p, e)| (p, e.into_iter().filter(|e| e.spotify.is_none()).map(|e| e.track).collect())))
    }

    /// Everything of a playlist in order, library and Spotify tracks (what a zone queues).
    pub fn playlist_items(&self, id: i64) -> Result<Option<(Playlist, Vec<PlaylistItem>)>> {
        Ok(self.playlist_entries(id)?.map(|(p, e)| {
            (
                p,
                e.into_iter()
                    .map(|e| match e.spotify {
                        Some(sp) => PlaylistItem::Spotify(sp),
                        None => PlaylistItem::Local(e.track),
                    })
                    .collect(),
            )
        }))
    }

    /// A playlist's entries in order, each with its id, who added it and its track.
    pub fn playlist_entries(&self, id: i64) -> Result<Option<(Playlist, Vec<ShownEntry>)>> {
        let Some(p) = self.playlists()?.into_iter().find(|p| p.id == id) else { return Ok(None) };
        let c = self.conn.lock();
        type Row = (i64, Option<i64>, String, i64, Option<i64>, Option<i64>, Option<String>);
        let entries: Vec<Row> = {
            let mut st = c.prepare("SELECT pos, track_id, path, uid, added_by, added_at, data FROM playlist_tracks WHERE playlist_id = ?1 ORDER BY pos")?;
            let rows = st.query_map([id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?)))?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        let by_id = format!("{TRACK_SELECT} WHERE t.id = ?1");
        let by_path = format!("{TRACK_SELECT} WHERE t.path = ?1");
        let mut tracks = Vec::new();
        for (pos, tid, path, uid, added_by, added_at, data) in entries {
            if is_spotify(&path) {
                if let Some(sp) = data.as_deref().and_then(|d| serde_json::from_str::<QueueTrack>(d).ok()) {
                    tracks.push(ShownEntry { entry: uid, added_by, added_at, track: spotify_track(&sp), spotify: Some(sp) });
                }
                continue;
            }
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
                tracks.push(ShownEntry { entry: uid, added_by, added_at, track: t, spotify: None }); // missing files are skipped (they come back if the file does)
            }
        }
        Ok(Some((p, tracks)))
    }

    /// Insert tracks at `position` (default: the end).
    pub fn add_to_playlist(&self, id: i64, track_ids: &[i64], position: Option<usize>) -> Result<()> {
        self.add_to_playlist_by(id, track_ids, position, None)
    }

    /// Insert tracks at `position` (default: the end), added by `by`.
    pub fn add_to_playlist_by(&self, id: i64, track_ids: &[i64], position: Option<usize>, by: Option<i64>) -> Result<()> {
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
        let mut rows = read_entries(&tx, id)?;
        let at = position.unwrap_or(rows.len()).min(rows.len());
        let mut next = next_uid(&tx, id)?;
        let now = chrono::Utc::now().timestamp_millis();
        let new: Vec<Entry> = tracks
            .iter()
            .map(|t| {
                next += 1;
                Entry { uid: next, track_id: Some(t.id), path: t.path.to_string_lossy().into_owned(), added_by: by, added_at: Some(now), data: None }
            })
            .collect();
        rows.splice(at..at, new);
        write_entries(&tx, id, &rows)?;
        tx.commit()?;
        Ok(())
    }

    /// Insert library and Spotify tracks in the given order at `position` (default: the end),
    /// added by `by`.
    pub fn add_entries_by(&self, id: i64, new: &[NewEntry], position: Option<usize>, by: Option<i64>) -> Result<()> {
        let ids: Vec<i64> = new.iter().filter_map(|e| if let NewEntry::Track(t) = e { Some(*t) } else { None }).collect();
        let tracks: std::collections::HashMap<i64, Track> = self.tracks_by_ids(&ids)?.into_iter().map(|t| (t.id, t)).collect();
        let mut c = self.conn.lock();
        let tx = c.transaction()?;
        let exists: bool = tx.query_row("SELECT 1 FROM playlists WHERE id = ?1", [id], |_| Ok(true)).optional()?.unwrap_or(false);
        if !exists {
            bail!("no such playlist");
        }
        let mut rows = read_entries(&tx, id)?;
        let at = position.unwrap_or(rows.len()).min(rows.len());
        let mut next = next_uid(&tx, id)?;
        let now = chrono::Utc::now().timestamp_millis();
        let mut add = Vec::new();
        for e in new {
            next += 1;
            add.push(match e {
                NewEntry::Track(tid) => {
                    let t = tracks.get(tid).ok_or_else(|| anyhow!("unknown track"))?;
                    Entry { uid: next, track_id: Some(t.id), path: t.path.to_string_lossy().into_owned(), added_by: by, added_at: Some(now), data: None }
                }
                NewEntry::Spotify(t) => Entry { uid: next, track_id: None, path: t.uri.clone(), added_by: by, added_at: Some(now), data: serde_json::to_string(t).ok() },
            });
        }
        rows.splice(at..at, add);
        write_entries(&tx, id, &rows)?;
        tx.commit()?;
        Ok(())
    }

    /// Insert Spotify tracks at `position` (default: the end), added by `by`.
    pub fn add_spotify_to_playlist_by(&self, id: i64, items: &[QueueTrack], position: Option<usize>, by: Option<i64>) -> Result<()> {
        let mut c = self.conn.lock();
        let tx = c.transaction()?;
        let exists: bool = tx.query_row("SELECT 1 FROM playlists WHERE id = ?1", [id], |_| Ok(true)).optional()?.unwrap_or(false);
        if !exists {
            bail!("no such playlist");
        }
        let mut rows = read_entries(&tx, id)?;
        let at = position.unwrap_or(rows.len()).min(rows.len());
        let mut next = next_uid(&tx, id)?;
        let now = chrono::Utc::now().timestamp_millis();
        let new: Vec<Entry> = items
            .iter()
            .map(|t| {
                next += 1;
                Entry { uid: next, track_id: None, path: t.uri.clone(), added_by: by, added_at: Some(now), data: serde_json::to_string(t).ok() }
            })
            .collect();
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

    /// An entry by its id (None if it isn't in the playlist any more).
    pub fn playlist_entry(&self, id: i64, uid: i64) -> Result<Option<Entry>> {
        let mut c = self.conn.lock();
        let tx = c.transaction()?;
        Ok(read_entries(&tx, id)?.into_iter().find(|e| e.uid == uid))
    }

    /// Remove an entry by its id (an error if it's gone: someone else removed it).
    pub fn remove_entry(&self, id: i64, uid: i64) -> Result<()> {
        self.edit_entries(id, |rows| {
            let i = rows.iter().position(|e| e.uid == uid).ok_or_else(|| anyhow!(GONE))?;
            rows.remove(i);
            Ok(())
        })
    }

    /// Move an entry after another one (`None`: to the top), both by id, in one transaction:
    /// edits from several people at once don't lose or double anything.
    pub fn move_entry(&self, id: i64, uid: i64, after: Option<i64>) -> Result<()> {
        self.edit_entries(id, |rows| {
            let i = rows.iter().position(|e| e.uid == uid).ok_or_else(|| anyhow!(GONE))?;
            let e = rows.remove(i);
            let at = match after {
                None => 0,
                Some(a) => rows.iter().position(|x| x.uid == a).map(|p| p + 1).ok_or_else(|| anyhow!("the entry to put it after isn't in the playlist any more"))?,
            };
            rows.insert(at, e);
            Ok(())
        })
    }

    fn edit_entries(&self, id: i64, f: impl FnOnce(&mut Vec<Entry>) -> Result<()>) -> Result<()> {
        let mut c = self.conn.lock();
        let tx = c.transaction()?;
        let exists: bool = tx.query_row("SELECT 1 FROM playlists WHERE id = ?1", [id], |_| Ok(true)).optional()?.unwrap_or(false);
        if !exists {
            bail!("no such playlist");
        }
        let mut rows = read_entries(&tx, id)?;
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
                .query_row("SELECT ar.name, al.title FROM albums al JOIN artists ar ON ar.id = al.artist_id WHERE al.id = ?1", [id], |r| {
                    Ok(art_key(&[&r.get::<_, String>(0)?, &r.get::<_, String>(1)?]))
                })
                .optional()?,
            "artist" => c.query_row("SELECT name FROM artists WHERE id = ?1", [id], |r| Ok(art_key(&[&r.get::<_, String>(0)?]))).optional()?,
            _ => bail!("kind must be track, album or artist"),
        };
        key.ok_or_else(|| anyhow!("no such {kind}"))
    }

    /// Mark or unmark a Spotify track as a person's favourite (`user` 0: the household's).
    pub fn set_spotify_favorite_of(&self, user: i64, t: &QueueTrack, on: bool) -> Result<()> {
        let c = self.conn.lock();
        if on {
            c.execute(
                "INSERT INTO favorites(kind, key, added_at, user_id, data) VALUES ('spotify', ?1, ?2, ?3, ?4) ON CONFLICT(kind, key, user_id) DO UPDATE SET data = excluded.data",
                params![t.uri, now_secs(), user, serde_json::to_string(t)?],
            )?;
        } else {
            c.execute("DELETE FROM favorites WHERE kind = 'spotify' AND key = ?1 AND user_id = ?2", params![t.uri, user])?;
        }
        Ok(())
    }

    pub fn set_favorite(&self, kind: &str, id: i64, on: bool) -> Result<()> {
        self.set_favorite_of(0, kind, id, on)
    }

    /// Mark or unmark a favourite of a person (`user` 0: the household's).
    pub fn set_favorite_of(&self, user: i64, kind: &str, id: i64, on: bool) -> Result<()> {
        let key = self.favorite_key(kind, id)?;
        let c = self.conn.lock();
        if on {
            c.execute("INSERT OR IGNORE INTO favorites(kind, key, added_at, user_id) VALUES (?1, ?2, ?3, ?4)", params![kind, key, now_secs(), user])?;
        } else {
            c.execute("DELETE FROM favorites WHERE kind = ?1 AND key = ?2 AND user_id = ?3", params![kind, key, user])?;
        }
        Ok(())
    }

    /// Give a person a copy of someone's favourites (the household's to the first admin, once).
    pub fn copy_favorites(&self, from: i64, to: i64) -> Result<usize> {
        Ok(self.conn.lock().execute("INSERT OR IGNORE INTO favorites(kind, key, added_at, user_id, data) SELECT kind, key, added_at, ?2, data FROM favorites WHERE user_id = ?1", params![from, to])?)
    }

    pub fn favorites(&self) -> Result<Favorites> {
        self.favorites_of(0)
    }

    /// A person's favourites (`user` 0: the household's).
    pub fn favorites_of(&self, user: i64) -> Result<Favorites> {
        let c = self.conn.lock();
        let tracks = {
            let sql = format!("{TRACK_SELECT} JOIN favorites f ON f.kind = 'track' AND f.key = t.path AND f.user_id = ?1 ORDER BY f.added_at DESC");
            let mut st = c.prepare(&sql)?;
            let r = st.query_map([user], row_track)?;
            r.collect::<rusqlite::Result<Vec<_>>>()?
        };
        let albums = {
            let sql = format!(
                "{ALBUM_SELECT} JOIN favorites f ON f.kind = 'album' AND f.user_id = ?1
                   AND f.key = lower(trim(ar.name)) || char(31) || lower(trim(al.title))
                 GROUP BY al.id ORDER BY MAX(f.added_at) DESC"
            );
            let mut st = c.prepare(&sql)?;
            let r = st.query_map([user], row_album)?;
            r.collect::<rusqlite::Result<Vec<_>>>()?
        };
        let artists = {
            let mut st = c.prepare(
                "SELECT ar.id, ar.name, (SELECT COUNT(*) FROM albums al WHERE al.artist_id = ar.id)
                 FROM artists ar JOIN favorites f ON f.kind = 'artist' AND f.key = lower(trim(ar.name)) AND f.user_id = ?1
                 ORDER BY f.added_at DESC",
            )?;
            let r = st.query_map([user], |r| Ok(super::Artist { id: r.get(0)?, name: r.get(1)?, album_count: r.get(2)? }))?;
            r.collect::<rusqlite::Result<Vec<_>>>()?
        };
        let spotify = {
            let mut st = c.prepare("SELECT data FROM favorites WHERE kind = 'spotify' AND user_id = ?1 AND data IS NOT NULL ORDER BY added_at DESC")?;
            let r = st.query_map([user], |r| r.get::<_, String>(0))?;
            r.filter_map(|d| d.ok()).filter_map(|d| serde_json::from_str(&d).ok()).collect()
        };
        Ok(Favorites { tracks, albums, artists, spotify })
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

/// What an edit of an entry someone else already removed says (the API turns it into 409).
pub const GONE: &str = "that entry isn't in the playlist any more";

fn read_entries(tx: &rusqlite::Transaction<'_>, id: i64) -> Result<Vec<Entry>> {
    let mut st = tx.prepare("SELECT uid, track_id, path, added_by, added_at, data FROM playlist_tracks WHERE playlist_id = ?1 ORDER BY pos")?;
    let r = st.query_map([id], |r| Ok(Entry { uid: r.get(0)?, track_id: r.get(1)?, path: r.get(2)?, added_by: r.get(3)?, added_at: r.get(4)?, data: r.get(5)? }))?;
    Ok(r.collect::<rusqlite::Result<_>>()?)
}

fn next_uid(tx: &rusqlite::Transaction<'_>, id: i64) -> Result<i64> {
    Ok(tx.query_row("SELECT COALESCE(MAX(uid), 0) FROM playlist_tracks WHERE playlist_id = ?1", [id], |r| r.get(0))?)
}

fn write_entries(tx: &rusqlite::Transaction<'_>, id: i64, rows: &[Entry]) -> Result<()> {
    tx.execute("DELETE FROM playlist_tracks WHERE playlist_id = ?1", [id])?;
    for (pos, e) in rows.iter().enumerate() {
        tx.execute(
            "INSERT INTO playlist_tracks(playlist_id, pos, track_id, path, uid, added_by, added_at, data) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![id, pos as i64, e.track_id, e.path, e.uid, e.added_by, e.added_at, e.data],
        )?;
    }
    tx.execute("UPDATE playlists SET updated_at = ?2 WHERE id = ?1", params![id, now_secs()])?;
    Ok(())
}
