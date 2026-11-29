use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use anyhow::Result;
use lofty::prelude::*;
use rusqlite::{params, OptionalExtension, Transaction};
use serde::Serialize;
use walkdir::WalkDir;

use super::Library;

pub const AUDIO_EXTENSIONS: &[&str] =
    &["flac", "mp3", "m4a", "mp4", "aac", "ogg", "oga", "opus", "wav", "aif", "aiff", "alac", "caf", "mka", "wv"];

const COVER_NAMES: &[&str] = &["cover", "folder", "front", "album", "albumart"];

#[derive(Debug, Default, Clone, Serialize)]
pub struct ScanStats {
    pub added: u64,
    pub updated: u64,
    pub removed: u64,
    pub total: u64,
    /// Music folders that couldn't be read (an unmounted or stale share): their tracks were
    /// kept, not removed.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub unavailable: Vec<String>,
    /// Tracks added or changed by this scan (for the plugins' `scan_track` hook).
    #[serde(skip)]
    pub changed: Vec<i64>,
}

pub(super) struct Meta {
    pub(super) title: String,
    pub(super) artist: String,
    pub(super) album: String,
    pub(super) album_artist: String,
    pub(super) track_no: Option<u32>,
    pub(super) disc_no: Option<u32>,
    pub(super) year: Option<u16>,
    pub(super) genre: Option<String>,
    /// The year was set by an edit (it then overrides the album's year).
    pub(super) year_edited: bool,
    duration_ms: u64,
    sample_rate: Option<u32>,
    bit_depth: Option<u8>,
    channels: Option<u8>,
    codec: String,
    embedded_art: bool,
    rg: [Option<f64>; 4], // track gain, track peak, album gain, album peak
}

/// Artists credited in an artist tag: "A; B", "A / B" and "A feat. B" name several; "&" and
/// commas are left alone ("Simon & Garfunkel", "Crosby, Stills & Nash").
pub fn split_artists(s: &str) -> Vec<String> {
    let mut parts = vec![s.to_string()];
    for sep in [";", " / ", "\0"] {
        parts = parts.iter().flat_map(|p| p.split(sep).map(str::to_string)).collect();
    }
    let mut out: Vec<String> = Vec::new();
    for p in parts {
        let lower = p.to_lowercase();
        // "Main feat. Guest" / "Main ft. Guest" / "Main featuring Guest" / "Main (feat. Guest)"
        let split = [" (feat. ", " feat. ", " feat ", " ft. ", " featuring "]
            .iter()
            .find_map(|m| lower.find(m).map(|i| (i, m.len())));
        match split {
            Some((i, len)) => {
                out.push(p[..i].trim().to_string());
                out.extend(p[i + len..].trim_end_matches(')').split(" & ").map(|g| g.trim().to_string()));
            }
            None => out.push(p.trim().to_string()),
        }
    }
    let mut seen: Vec<String> = Vec::new();
    out.retain(|a| {
        let k = a.to_lowercase();
        let keep = !a.is_empty() && !seen.contains(&k);
        seen.push(k);
        keep
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A short silent WAV file (16-bit mono, 8 kHz, 0.1 s).
    fn wav(path: &Path) {
        let data = vec![0u8; 1600];
        let mut b = Vec::new();
        b.extend_from_slice(b"RIFF");
        b.extend_from_slice(&(36 + data.len() as u32).to_le_bytes());
        b.extend_from_slice(b"WAVEfmt ");
        b.extend_from_slice(&16u32.to_le_bytes());
        b.extend_from_slice(&1u16.to_le_bytes());
        b.extend_from_slice(&1u16.to_le_bytes());
        b.extend_from_slice(&8000u32.to_le_bytes());
        b.extend_from_slice(&16000u32.to_le_bytes());
        b.extend_from_slice(&2u16.to_le_bytes());
        b.extend_from_slice(&16u16.to_le_bytes());
        b.extend_from_slice(b"data");
        b.extend_from_slice(&(data.len() as u32).to_le_bytes());
        b.extend_from_slice(&data);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, b).unwrap();
    }

    fn tracks(lib: &Library) -> i64 {
        lib.conn.lock().query_row("SELECT COUNT(*) FROM tracks", [], |r| r.get(0)).unwrap()
    }

    #[test]
    fn missing_or_empty_music_folder_keeps_its_tracks() {
        let base = std::env::temp_dir().join(format!("hearth-scan-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let music = base.join("music");
        let other = base.join("other");
        wav(&music.join("A/One/01.wav"));
        wav(&music.join("A/One/02.wav"));
        wav(&other.join("B/Two/01.wav"));
        let lib = Library::open(Path::new(":memory:"), vec![music.clone(), other.clone()]).unwrap();
        let s = lib.scan(|_| {}).unwrap();
        assert_eq!((s.added, tracks(&lib)), (3, 3));

        // a file really removed: gone from the library
        std::fs::remove_file(music.join("A/One/02.wav")).unwrap();
        let s = lib.scan(|_| {}).unwrap();
        assert_eq!((s.removed, tracks(&lib)), (1, 2));
        assert!(s.unavailable.is_empty());

        // the folder disappears (an unmounted share): nothing removed, reported
        let away = base.join("away");
        std::fs::rename(&music, &away).unwrap();
        let s = lib.scan(|_| {}).unwrap();
        assert_eq!((s.removed, tracks(&lib)), (0, 2), "tracks of a missing folder are kept");
        assert_eq!(s.unavailable, vec![music.display().to_string()]);

        // an empty mount point looks the same
        std::fs::create_dir_all(&music).unwrap();
        let s = lib.scan(|_| {}).unwrap();
        assert_eq!((s.removed, tracks(&lib)), (0, 2), "tracks of an empty folder are kept");

        // back again: everything as before, the other folder untouched throughout
        std::fs::remove_dir(&music).unwrap();
        std::fs::rename(&away, &music).unwrap();
        let s = lib.scan(|_| {}).unwrap();
        assert_eq!((s.added, s.removed, tracks(&lib)), (0, 0, 2));
        assert!(s.unavailable.is_empty());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn artist_splitting() {
        assert_eq!(split_artists("Simon & Garfunkel"), vec!["Simon & Garfunkel"]);
        assert_eq!(split_artists("Crosby, Stills & Nash"), vec!["Crosby, Stills & Nash"]);
        assert_eq!(split_artists("Daft Punk feat. Pharrell Williams & Nile Rodgers"), vec!["Daft Punk", "Pharrell Williams", "Nile Rodgers"]);
        assert_eq!(split_artists("A; B;A"), vec!["A", "B"]);
        assert_eq!(split_artists("Santana (feat. Rob Thomas)"), vec!["Santana", "Rob Thomas"]);
        assert_eq!(split_artists("X / Y Ft. Z"), vec!["X", "Y", "Z"]);
        assert_eq!(rg_number("-7.10 dB"), Some(-7.1));
        assert_eq!(rg_number("0.988525"), Some(0.988525));
    }
}

/// "−7.10 dB" / "-7.10 dB" / "0.98765" → number.
fn rg_number(s: &str) -> Option<f64> {
    s.trim().trim_end_matches("dB").trim_end_matches("db").trim().replace('\u{2212}', "-").parse().ok()
}

fn is_audio(p: &Path) -> bool {
    p.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| AUDIO_EXTENSIONS.contains(&e.to_ascii_lowercase().as_str()))
}

pub(super) fn read_meta(path: &Path) -> Result<Meta> {
    let tf = lofty::read_from_path(path)?;
    let props = tf.properties();
    let tag = tf.primary_tag().or_else(|| tf.first_tag());
    let get = |k: ItemKey| -> Option<String> {
        tag.and_then(|t| t.get_string(k)).map(str::trim).filter(|s| !s.is_empty()).map(String::from)
    };
    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let dir_name = path
        .parent()
        .and_then(|p| p.file_name())
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "Unknown Album".into());

    let artist = get(ItemKey::TrackArtist).unwrap_or_else(|| "Unknown Artist".into());
    Ok(Meta {
        title: get(ItemKey::TrackTitle).unwrap_or(stem),
        album: get(ItemKey::AlbumTitle).unwrap_or(dir_name),
        album_artist: get(ItemKey::AlbumArtist).unwrap_or_else(|| artist.clone()),
        artist,
        year_edited: false,
        track_no: tag.and_then(|t| t.track()),
        disc_no: tag.and_then(|t| t.disk()),
        year: tag.and_then(|t| t.date()).map(|d| d.year),
        genre: get(ItemKey::Genre),
        duration_ms: props.duration().as_millis() as u64,
        sample_rate: props.sample_rate(),
        bit_depth: props.bit_depth(),
        channels: props.channels(),
        codec: format!("{:?}", tf.file_type()),
        embedded_art: tf.tags().iter().any(|t| !t.pictures().is_empty()),
        rg: [
            get(ItemKey::ReplayGainTrackGain).as_deref().and_then(rg_number),
            get(ItemKey::ReplayGainTrackPeak).as_deref().and_then(rg_number),
            get(ItemKey::ReplayGainAlbumGain).as_deref().and_then(rg_number),
            get(ItemKey::ReplayGainAlbumPeak).as_deref().and_then(rg_number),
        ],
    })
}

pub(super) fn embedded_picture(path: &Path) -> Option<(Vec<u8>, String)> {
    let tf = lofty::read_from_path(path).ok()?;
    let pic = tf.tags().iter().flat_map(|t| t.pictures()).next()?;
    let mime = pic.mime_type().map(|m| m.as_str().to_string()).unwrap_or_else(|| "image/jpeg".into());
    Some((pic.data().to_vec(), mime))
}

fn folder_cover(dir: &Path) -> Option<PathBuf> {
    let entries = std::fs::read_dir(dir).ok()?;
    let mut best: Option<(usize, PathBuf)> = None;
    for e in entries.flatten() {
        let p = e.path();
        let (Some(stem), Some(ext)) = (p.file_stem(), p.extension()) else { continue };
        let ext = ext.to_string_lossy().to_ascii_lowercase();
        if !matches!(ext.as_str(), "jpg" | "jpeg" | "png") {
            continue;
        }
        let stem = stem.to_string_lossy().to_ascii_lowercase();
        if let Some(rank) = COVER_NAMES.iter().position(|n| *n == stem) {
            if best.as_ref().is_none_or(|(r, _)| rank < *r) {
                best = Some((rank, p));
            }
        }
    }
    best.map(|(_, p)| p)
}

fn artist_id(tx: &Transaction<'_>, name: &str) -> rusqlite::Result<i64> {
    tx.execute("INSERT OR IGNORE INTO artists(name) VALUES (?1)", [name])?;
    tx.query_row("SELECT id FROM artists WHERE name = ?1", [name], |r| r.get(0))
}

/// `set_year`: the album takes this track's year even when it has one (edits, re-reads).
fn album_id(tx: &Transaction<'_>, m: &Meta, art: Option<&Path>, set_year: bool) -> rusqlite::Result<i64> {
    let aid = artist_id(tx, &m.album_artist)?;
    tx.execute(
        "INSERT OR IGNORE INTO albums(title, artist_id, year, added_at) VALUES (?1, ?2, ?3, CAST(strftime('%s', 'now') AS INTEGER))",
        params![m.album, aid, m.year],
    )?;
    let id: i64 =
        tx.query_row("SELECT id FROM albums WHERE title = ?1 AND artist_id = ?2", params![m.album, aid], |r| {
            r.get(0)
        })?;
    tx.execute(
        "UPDATE albums SET year = COALESCE(year, ?2), art_path = COALESCE(?3, art_path) WHERE id = ?1",
        params![id, m.year, art.map(|p| p.to_string_lossy().into_owned())],
    )?;
    if set_year {
        tx.execute("UPDATE albums SET year = ?2 WHERE id = ?1", params![id, m.year])?;
    }
    Ok(id)
}

/// Albums without an album-artist tag fall back to each track's artist, which splits
/// compilations into one album per artist. Tracks sharing a folder and album title belong
/// together: re-home them under "Various Artists".
fn merge_compilations(tx: &Transaction<'_>) -> Result<()> {
    let rows: Vec<(i64, String, i64, String, Option<i64>)> = {
        let mut st = tx.prepare(
            "SELECT t.id, t.path, t.album_id, al.title, al.year FROM tracks t JOIN albums al ON al.id = t.album_id",
        )?;
        let r = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))?;
        r.filter_map(|x| x.ok()).collect()
    };
    let mut groups: std::collections::HashMap<(String, String), Vec<(i64, i64, Option<i64>)>> = Default::default();
    for (id, path, album_id, title, year) in rows {
        let dir = Path::new(&path).parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
        groups.entry((dir, title.to_lowercase())).or_default().push((id, album_id, year));
    }
    for ((_, _), tracks) in groups {
        let albums: HashSet<i64> = tracks.iter().map(|t| t.1).collect();
        if albums.len() < 2 {
            continue;
        }
        let (title, year): (String, Option<i64>) = tx.query_row(
            "SELECT title, year FROM albums WHERE id = ?1",
            [tracks[0].1],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let va = artist_id(tx, "Various Artists")?;
        tx.execute("INSERT OR IGNORE INTO albums(title, artist_id, year, added_at) VALUES (?1, ?2, ?3, CAST(strftime('%s', 'now') AS INTEGER))", params![title, va, year])?;
        let target: i64 =
            tx.query_row("SELECT id FROM albums WHERE title = ?1 AND artist_id = ?2", params![title, va], |r| r.get(0))?;
        for (track_id, _, _) in &tracks {
            tx.execute("UPDATE tracks SET album_id = ?1 WHERE id = ?2", params![target, track_id])?;
        }
        tracing::debug!("merged compilation \"{title}\" ({} tracks from {} albums)", tracks.len(), albums.len());
    }
    Ok(())
}


/// Read one file (unless it is unchanged and `force` is off) with its edits applied, and store
/// it. Returns `Some(true)` for an updated track, `Some(false)` for a new one.
fn index_file(tx: &Transaction<'_>, path: &Path, key: &str, mtime: i64, size: i64, edits: &super::edits::Edits, force: bool) -> Result<Option<bool>> {
    let existing: Option<(i64, i64, i64)> = tx
        .query_row("SELECT id, mtime, size FROM tracks WHERE path = ?1", [key], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .optional()?;
    if !force && matches!(existing, Some((_, m, s)) if m == mtime && s == size) {
        return Ok(None);
    }
    let mut meta = match read_meta(path) {
        Ok(m) => m,
        Err(e) => {
            tracing::warn!("skipping {}: {e}", path.display());
            return Ok(None);
        }
    };
    if let Some(e) = edits.get(key) {
        super::edits::apply(&mut meta, e);
    }
    let cover = path.parent().and_then(folder_cover);
    let album = album_id(tx, &meta, cover.as_deref(), force || meta.year_edited)?;
    tx.execute(
        "INSERT INTO tracks(path, mtime, size, title, artist, album_id, track_no, disc_no, genre,
            duration_ms, sample_rate, bit_depth, channels, codec, embedded_art,
            rg_track_gain, rg_track_peak, rg_album_gain, rg_album_peak)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19)
         ON CONFLICT(path) DO UPDATE SET mtime=excluded.mtime, size=excluded.size,
            title=excluded.title, artist=excluded.artist, album_id=excluded.album_id,
            track_no=excluded.track_no, disc_no=excluded.disc_no, genre=excluded.genre,
            duration_ms=excluded.duration_ms, sample_rate=excluded.sample_rate,
            bit_depth=excluded.bit_depth, channels=excluded.channels, codec=excluded.codec,
            embedded_art=excluded.embedded_art, rg_track_gain=excluded.rg_track_gain,
            rg_track_peak=excluded.rg_track_peak, rg_album_gain=excluded.rg_album_gain,
            rg_album_peak=excluded.rg_album_peak",
        params![
            key, mtime, size, meta.title, meta.artist, album, meta.track_no, meta.disc_no, meta.genre,
            meta.duration_ms as i64, meta.sample_rate, meta.bit_depth, meta.channels, meta.codec,
            meta.embedded_art, meta.rg[0], meta.rg[1], meta.rg[2], meta.rg[3]
        ],
    )?;
    let track_id: i64 = tx.query_row("SELECT id FROM tracks WHERE path = ?1", [key], |r| r.get(0))?;
    tx.execute("DELETE FROM track_artists WHERE track_id = ?1", [track_id])?;
    for name in split_artists(&meta.artist) {
        let aid = artist_id(tx, &name)?;
        tx.execute("INSERT OR IGNORE INTO track_artists(track_id, artist_id) VALUES (?1, ?2)", params![track_id, aid])?;
    }
    super::tags::set_track_genres(tx, track_id, meta.genre.as_deref())?;
    Ok(Some(existing.is_some()))
}

/// After files were (re)read: merge compilations, drop orphaned albums and artists, refresh
/// genre tags.
fn tidy(tx: &Transaction<'_>) -> Result<()> {
    merge_compilations(tx)?;
    tx.execute("DELETE FROM albums WHERE id NOT IN (SELECT DISTINCT album_id FROM tracks)", [])?;
    tx.execute("DELETE FROM track_artists WHERE track_id NOT IN (SELECT id FROM tracks)", [])?;
    tx.execute(
        "DELETE FROM artists WHERE id NOT IN (SELECT DISTINCT artist_id FROM albums)
           AND id NOT IN (SELECT DISTINCT artist_id FROM track_artists)",
        [],
    )?;
    super::tags::sync_genre_tags(tx)?;
    Ok(())
}

/// Read these files again at once (after their edits changed), then tidy up.
pub(super) fn reindex(tx: &Transaction<'_>, paths: &[String], edits: &super::edits::Edits) -> Result<()> {
    for key in paths {
        let path = Path::new(key);
        let Ok(md) = std::fs::metadata(path) else { continue };
        let mtime = md.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map(|d| d.as_secs() as i64).unwrap_or(0);
        index_file(tx, path, key, mtime, md.len() as i64, edits, true)?;
    }
    tidy(tx)
}

/// How long a music folder may take to answer before it counts as unavailable (a hard NFS
/// mount whose server is gone blocks instead of failing).
const ROOT_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);

/// Whether a music folder can be listed right now, and has anything in it. Runs in its own
/// thread so a hanging mount can't block the scan.
fn root_readable(root: &Path) -> bool {
    let root = root.to_path_buf();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let ok = std::fs::read_dir(&root).map(|mut d| d.next().is_some_and(|e| e.is_ok())).unwrap_or(false);
        let _ = tx.send(ok);
    });
    rx.recv_timeout(ROOT_TIMEOUT).unwrap_or(false)
}

/// A file found by the walk.
struct Found {
    path: PathBuf,
    key: String,
    mtime: i64,
    size: i64,
}

/// What one music folder holds, read without the database lock: its audio files, and the
/// folders that couldn't be read completely (their tracks must not be taken as removed).
struct Walked {
    files: Vec<Found>,
    broken: Vec<PathBuf>,
}

fn walk(root: &Path, examined: &mut u64, progress: &mut impl FnMut(u64)) -> Walked {
    let mut out = Walked { files: Vec::new(), broken: Vec::new() };
    for entry in WalkDir::new(root).follow_links(true) {
        let entry = match entry {
            Ok(e) => e,
            Err(e) => {
                // an unreadable folder (or file): nothing below it counts as gone
                out.broken.push(e.path().map(Path::to_path_buf).unwrap_or_else(|| root.to_path_buf()));
                continue;
            }
        };
        let path = entry.path();
        if !entry.file_type().is_file() || !is_audio(path) {
            continue;
        }
        *examined += 1;
        if *examined % 200 == 0 {
            progress(*examined);
        }
        let Ok(md) = entry.metadata() else {
            out.broken.push(path.to_path_buf());
            continue;
        };
        let mtime = md.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map(|d| d.as_secs() as i64).unwrap_or(0);
        out.files.push(Found { key: path.to_string_lossy().into_owned(), path: path.to_path_buf(), mtime, size: md.len() as i64 });
    }
    out
}

pub(super) fn scan(lib: &Library, mut progress: impl FnMut(u64)) -> Result<ScanStats> {
    let mut stats = ScanStats::default();
    let mut examined = 0u64;

    // Walk the folders first, without holding the database: a slow or hanging share then
    // can't block everything else. A folder that can't be read at all, or is suddenly empty,
    // is skipped entirely (an unmounted share looks exactly like that); its tracks are kept.
    let mut walked: Vec<(PathBuf, Walked)> = Vec::new();
    let mut keep_under: Vec<PathBuf> = Vec::new();
    for root in &lib.music_dirs() {
        if !root_readable(root) {
            tracing::warn!("music folder {} can't be read (not mounted?): skipped, its tracks are kept", root.display());
            stats.unavailable.push(root.display().to_string());
            keep_under.push(root.clone());
            continue;
        }
        let w = walk(root, &mut examined, &mut progress);
        if !w.broken.is_empty() {
            tracing::warn!("{} folder(s) under {} couldn't be read; their tracks are kept", w.broken.len(), root.display());
        }
        keep_under.extend(w.broken.iter().cloned());
        walked.push((root.clone(), w));
    }

    let mut conn = lib.conn.lock();
    let tx = conn.transaction()?;
    let edits = super::edits::load(&tx)?;
    let mut seen: HashSet<String> = HashSet::new();
    for (_, w) in &walked {
        for f in &w.files {
            seen.insert(f.key.clone());
            let r = index_file(&tx, &f.path, &f.key, f.mtime, f.size, &edits, false)?;
            match r {
                Some(true) => stats.updated += 1,
                Some(false) => stats.added += 1,
                None => {}
            }
            if r.is_some() {
                if let Some(id) = tx.query_row("SELECT id FROM tracks WHERE path = ?1", [&f.key], |r| r.get(0)).optional()? {
                    stats.changed.push(id);
                }
            }
        }
    }

    // Drop tracks whose files disappeared, then orphaned albums/artists. Only tracks under a
    // folder that was read completely count as gone.
    let stale: Vec<(i64, String)> = {
        let mut st = tx.prepare("SELECT id, path FROM tracks")?;
        let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        rows.filter_map(|r| r.ok())
            .filter(|(_, p): &(i64, String)| !seen.contains(p) && !keep_under.iter().any(|k| Path::new(p).starts_with(k)))
            .collect()
    };
    for (id, _) in &stale {
        tx.execute("DELETE FROM tracks WHERE id = ?1", [id])?;
    }
    stats.removed = stale.len() as u64;
    tidy(&tx)?;
    stats.total = tx.query_row("SELECT COUNT(*) FROM tracks", [], |r| r.get::<_, i64>(0))? as u64;
    tx.commit()?;
    progress(examined);
    Ok(stats)
}
