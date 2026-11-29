//! "Write to files": an explicit action that writes a track's edits into its file's tags (and,
//! when asked, an album's own cover into its folder or into the files). Only edited fields are
//! written; every other tag stays. Afterwards the written edits are cleared and the file is read
//! again, so the library shows what the file now says. Nothing here runs unless the user starts it.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use anyhow::{anyhow, bail, Context, Result};
use lofty::config::WriteOptions;
use lofty::picture::{MimeType, Picture, PictureType};
use lofty::prelude::*;
use lofty::tag::{ItemKey, Tag};
use rusqlite::OptionalExtension;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::Library;

/// Where an album's own cover goes, if anywhere.
#[derive(Debug, Clone, Copy, Default, PartialEq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CoverTarget {
    #[default]
    None,
    /// cover.jpg / cover.png in each folder of the album's tracks.
    Folder,
    /// Into every track file of the album.
    Embed,
}

#[derive(Debug, Serialize)]
pub struct PlannedFile {
    pub id: i64,
    pub file: String,
    pub folder: String,
    pub fields: Map<String, Value>,
    /// The folder or file can't be written.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct PlannedCover {
    pub album_id: i64,
    pub mime: String,
    pub bytes: usize,
    /// Folders of the album's tracks, and whether a cover file is already there.
    pub folders: Vec<CoverFolder>,
    pub tracks: usize,
}

#[derive(Debug, Serialize)]
pub struct CoverFolder {
    pub folder: String,
    pub file: String,
    pub exists: bool,
}

#[derive(Debug, Serialize)]
pub struct WritePlan {
    pub files: Vec<PlannedFile>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cover: Option<PlannedCover>,
}

#[derive(Debug, Serialize)]
pub struct WriteResult {
    pub file: String,
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct WriteReport {
    pub written: usize,
    pub failed: usize,
    pub results: Vec<WriteResult>,
    /// What happened to the cover: "folder", "embedded", "skipped: …".
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cover: Option<String>,
}

fn writable(path: &Path) -> Option<String> {
    match std::fs::OpenOptions::new().write(true).open(path) {
        Ok(_) => None,
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => Some("this file can't be written (permissions)".into()),
        Err(e) => Some(format!("can't open the file: {e}")),
    }
}

fn cover_file_name(mime: &str) -> Option<&'static str> {
    match mime {
        "image/jpeg" => Some("cover.jpg"),
        "image/png" => Some("cover.png"),
        _ => None,
    }
}

/// Write the given fields into one file's main tag (created when the file has none).
fn write_fields(path: &Path, fields: &Map<String, Value>, picture: Option<(&[u8], &str)>) -> Result<()> {
    let mut tf = lofty::read_from_path(path).context("can't read the file")?;
    if tf.primary_tag().is_none() {
        let tt = tf.primary_tag_type();
        tf.insert_tag(Tag::new(tt));
    }
    let tag = tf.primary_tag_mut().ok_or_else(|| anyhow!("this file type has no tags Hearth can write"))?;
    for (k, v) in fields {
        let text = v.as_str().map(str::to_string);
        let num = v.as_u64().map(|n| n as u32);
        match k.as_str() {
            "title" | "artist" | "album" | "album_artist" | "genre" => {
                let key = match k.as_str() {
                    "title" => ItemKey::TrackTitle,
                    "artist" => ItemKey::TrackArtist,
                    "album" => ItemKey::AlbumTitle,
                    "album_artist" => ItemKey::AlbumArtist,
                    _ => ItemKey::Genre,
                };
                match text {
                    Some(t) => {
                        tag.remove_key(key);
                        if !tag.insert_text(key, t) {
                            bail!("this file's tags can't hold {k}");
                        }
                    }
                    None => tag.remove_key(key),
                }
            }
            "track_no" => match num {
                Some(n) => tag.set_track(n),
                None => tag.remove_track(),
            },
            "disc_no" => match num {
                Some(n) => tag.set_disk(n),
                None => tag.remove_disk(),
            },
            "year" => match num {
                Some(y) => {
                    tag.remove_key(ItemKey::RecordingDate);
                    tag.set_date(lofty::tag::items::Timestamp { year: y as u16, ..Default::default() });
                }
                None => tag.remove_date(),
            },
            _ => {}
        }
    }
    if let Some((data, mime)) = picture {
        let mt = match mime {
            "image/png" => MimeType::Png,
            "image/jpeg" => MimeType::Jpeg,
            other => MimeType::Unknown(other.to_string()),
        };
        tag.remove_picture_type(PictureType::CoverFront);
        tag.push_picture(Picture::unchecked(data.to_vec()).pic_type(PictureType::CoverFront).mime_type(mt).build());
    }
    tf.save_to_path(path, WriteOptions::default()).context("writing failed")?;
    Ok(())
}

impl Library {
    fn tracks_for_write(&self, ids: &[i64]) -> Result<Vec<(i64, String, Map<String, Value>)>> {
        let c = self.conn.lock();
        let mut out = Vec::new();
        for id in ids {
            let row: Option<(String, Option<String>)> = c
                .query_row("SELECT t.path, e.fields FROM tracks t LEFT JOIN track_edits e ON e.path = t.path WHERE t.id = ?1", [id], |r| Ok((r.get(0)?, r.get(1)?)))
                .optional()?;
            let Some((path, fields)) = row else { continue };
            let fields: Map<String, Value> = fields.and_then(|f| serde_json::from_str(&f).ok()).unwrap_or_default();
            out.push((*id, path, fields));
        }
        Ok(out)
    }

    fn inside_music_dirs(&self, path: &Path) -> bool {
        self.music_dirs().iter().any(|d| path.starts_with(d))
    }

    fn album_cover_bytes(&self, album_id: i64) -> Result<Option<(Vec<u8>, String)>> {
        self.custom_cover(album_id)
    }

    /// What "Write to files" would do, without doing it.
    pub fn write_plan(&self, ids: &[i64], album_id: Option<i64>) -> Result<WritePlan> {
        if ids.len() > 5000 {
            bail!("at most 5000 tracks at once");
        }
        let tracks = self.tracks_for_write(ids)?;
        let mut files = Vec::new();
        for (id, path, fields) in &tracks {
            if fields.is_empty() {
                continue;
            }
            let p = Path::new(path);
            let problem = if !self.inside_music_dirs(p) { Some("not in a music folder".to_string()) } else { writable(p) };
            files.push(PlannedFile {
                id: *id,
                file: p.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default(),
                folder: p.parent().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default(),
                fields: fields.clone(),
                problem,
            });
        }
        let cover = match album_id {
            Some(aid) => match self.album_cover_bytes(aid)? {
                Some((data, mime)) => {
                    let album_tracks = self.album_track_ids(aid)?;
                    let paths = self.tracks_for_write(&album_tracks)?;
                    let mut dirs: BTreeMap<String, ()> = BTreeMap::new();
                    for (_, p, _) in &paths {
                        if let Some(d) = Path::new(p).parent() {
                            dirs.insert(d.to_string_lossy().into_owned(), ());
                        }
                    }
                    let name = cover_file_name(&mime).unwrap_or("cover.jpg");
                    Some(PlannedCover {
                        album_id: aid,
                        bytes: data.len(),
                        folders: dirs.keys().map(|d| CoverFolder { folder: d.clone(), file: name.to_string(), exists: Path::new(d).join(name).exists() }).collect(),
                        mime,
                        tracks: paths.len(),
                    })
                }
                None => None,
            },
            None => None,
        };
        Ok(WritePlan { files, cover })
    }

    /// Write the edits of these tracks into their files (and the album's own cover, if asked).
    pub fn write_to_files(&self, ids: &[i64], album_id: Option<i64>, cover: CoverTarget, replace_cover: bool) -> Result<WriteReport> {
        let tracks = self.tracks_for_write(ids)?;
        let cover_data = match (album_id, cover) {
            (Some(aid), CoverTarget::Folder | CoverTarget::Embed) => self.album_cover_bytes(aid)?.map(|c| (aid, c)),
            _ => None,
        };
        let mut results = Vec::new();
        let mut written_paths: Vec<String> = Vec::new();
        let mut written_fields: HashMap<String, Vec<String>> = HashMap::new();
        // the cover into each file of the album (with the edits of those files in the same write)
        let embed_paths: Vec<(i64, String, Map<String, Value>)> = match (&cover_data, cover) {
            (Some((aid, _)), CoverTarget::Embed) => {
                let ids = self.album_track_ids(*aid)?;
                self.tracks_for_write(&ids)?
            }
            _ => Vec::new(),
        };
        let mut todo: BTreeMap<String, (Map<String, Value>, bool)> = BTreeMap::new();
        for (_, p, f) in &tracks {
            if !f.is_empty() {
                todo.insert(p.clone(), (f.clone(), false));
            }
        }
        for (_, p, f) in &embed_paths {
            let e = todo.entry(p.clone()).or_insert_with(|| (f.clone(), false));
            e.1 = true;
        }
        let mut embed_failed = 0;
        for (path, (fields, with_cover)) in &todo {
            let p = Path::new(path);
            let file = p.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
            let r = if !self.inside_music_dirs(p) {
                Err(anyhow!("not in a music folder"))
            } else if let Some(problem) = writable(p) {
                Err(anyhow!(problem))
            } else {
                let pic = if *with_cover { cover_data.as_ref().map(|(_, (d, m))| (d.as_slice(), m.as_str())) } else { None };
                write_fields(p, fields, pic)
            };
            match r {
                Ok(()) => {
                    written_paths.push(path.clone());
                    written_fields.insert(path.clone(), fields.keys().cloned().collect());
                    results.push(WriteResult { file, ok: true, error: None });
                }
                Err(e) => {
                    if *with_cover {
                        embed_failed += 1;
                    }
                    results.push(WriteResult { file, ok: false, error: Some(format!("{e:#}")) });
                }
            }
        }
        // the cover as a file in each folder
        let mut cover_note = None;
        if let (Some((aid, (data, mime))), CoverTarget::Folder) = (&cover_data, cover) {
            match cover_file_name(mime) {
                None => cover_note = Some("skipped: a WebP cover can't be a folder image; embed it, or upload a JPEG or PNG".to_string()),
                Some(name) => {
                    let ids = self.album_track_ids(*aid)?;
                    let mut dirs: Vec<PathBuf> = self.tracks_for_write(&ids)?.iter().filter_map(|(_, p, _)| Path::new(p).parent().map(Path::to_path_buf)).collect();
                    dirs.sort();
                    dirs.dedup();
                    let mut done = 0;
                    let mut problems = Vec::new();
                    for d in &dirs {
                        let target = d.join(name);
                        if !self.inside_music_dirs(d) {
                            problems.push(format!("{}: not in a music folder", d.display()));
                        } else if target.exists() && !replace_cover {
                            problems.push(format!("{} exists (not replaced)", target.display()));
                        } else if let Err(e) = std::fs::write(&target, data) {
                            let why = if e.kind() == std::io::ErrorKind::PermissionDenied { "the folder can't be written (permissions)".to_string() } else { e.to_string() };
                            problems.push(format!("{}: {why}", d.display()));
                        } else {
                            done += 1;
                        }
                    }
                    cover_note = Some(if problems.is_empty() { "folder".into() } else { format!("skipped: {}", problems.join("; ")) });
                    if done > 0 && problems.is_empty() {
                        let c = self.conn.lock();
                        c.execute("UPDATE albums SET art_path = ?2 WHERE id = ?1", rusqlite::params![aid, dirs[0].join(name).to_string_lossy()])?;
                    }
                }
            }
        } else if let (Some(_), CoverTarget::Embed) = (&cover_data, cover) {
            cover_note = Some(if embed_failed == 0 { "embedded".into() } else { format!("skipped: {embed_failed} file(s) couldn't take it") });
        }
        // the written edits are in the files now: clear them, read the files again
        {
            let mut c = self.conn.lock();
            let tx = c.transaction()?;
            for p in &written_paths {
                let fields: Option<String> = tx.query_row("SELECT fields FROM track_edits WHERE path = ?1", [p], |r| r.get(0)).optional()?;
                let mut m: Map<String, Value> = fields.and_then(|f| serde_json::from_str(&f).ok()).unwrap_or_default();
                for k in written_fields.get(p).into_iter().flatten() {
                    m.remove(k);
                }
                if m.is_empty() {
                    tx.execute("DELETE FROM track_edits WHERE path = ?1", [p])?;
                } else {
                    tx.execute("UPDATE track_edits SET fields = ?2 WHERE path = ?1", rusqlite::params![p, Value::Object(m).to_string()])?;
                }
            }
            let edits = super::edits::load(&tx)?;
            super::scan::reindex(&tx, &written_paths, &edits)?;
            tx.commit()?;
        }
        // a cover that is in the files or folders now needn't stay an own cover
        if matches!(cover_note.as_deref(), Some("folder") | Some("embedded")) {
            if let Some((aid, _)) = &cover_data {
                self.restore_album_cover(*aid)?;
            }
        }
        let written = results.iter().filter(|r| r.ok).count();
        Ok(WriteReport { written, failed: results.len() - written, results, cover: cover_note })
    }
}
