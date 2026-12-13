//! The review inbox (ripping and recording plan, phase 1).
//!
//! - **Drafts** are albums-to-be: FLAC files in the staging folder (`staging_dir/<draft id>/`),
//!   metadata in the library database (`crate::library::drafts`), and a cover file next to the
//!   tracks. Recordings and rips Hearth isn't sure about become drafts.
//! - **Writing** a track: [`hearth_core::flacfile`], then the file is decoded again (symphonia)
//!   and its audio compared with the MD5 written while encoding, before the source lets go.
//! - **Import:** tags and the cover go into the files, which move to
//!   `music folder/<naming pattern>.flac` (default `Album artist/Album/NN Title`, "Disc N"
//!   folders for sets, "Various Artists" for compilations). An album folder that already exists
//!   is either added to or a new " (2)" folder is used: the caller chooses. A library scan picks
//!   the files up.
//! - **Space:** writing and importing refuse when the disk would get too full.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use anyhow::{Context, Result, anyhow, bail, ensure};
use serde::{Deserialize, Serialize};

use crate::library::Library;
use crate::library::drafts::{Draft, NewDraft, NewTrack};
use crate::settings::Settings;

/// Space left free on a disk after writing (staging and importing).
pub const KEEP_FREE: u64 = 256 << 20;
pub const DEFAULT_PATTERN: &str = "{albumartist}/{album}/{track} {title}";
pub const VARIOUS: &str = "Various Artists";

static STAGING: OnceLock<PathBuf> = OnceLock::new();

/// The staging folder (created if missing).
pub fn init(dir: PathBuf) {
    if let Err(e) = std::fs::create_dir_all(&dir) {
        tracing::warn!("can't create the staging folder {}: {e}", dir.display());
    }
    let _ = STAGING.set(dir);
}

pub fn staging() -> PathBuf {
    STAGING.get().cloned().unwrap_or_else(|| PathBuf::from("staging"))
}

pub fn draft_dir(id: i64) -> PathBuf {
    staging().join(id.to_string())
}

/// Free bytes on the disk holding `path` (or its nearest existing parent).
pub fn free_bytes(path: &Path) -> Option<u64> {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    let mut p = path.to_path_buf();
    while !p.exists() {
        p = p.parent()?.to_path_buf();
    }
    let c = CString::new(p.as_os_str().as_bytes()).ok()?;
    let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(c.as_ptr(), &mut st) } != 0 {
        return None;
    }
    Some(st.f_bavail as u64 * st.f_frsize as u64)
}

/// Refuse when writing `need` bytes under `path` would leave less than [`KEEP_FREE`].
pub fn check_space(path: &Path, need: u64) -> Result<()> {
    if let Some(free) = free_bytes(path) {
        if free < need + KEEP_FREE {
            bail!("not enough free space on the disk of {} ({} MB free, {} MB needed)", path.display(), free >> 20, (need + KEEP_FREE) >> 20);
        }
    }
    Ok(())
}

// ---------- writing and checking tracks ----------

/// Decode a FLAC file with symphonia and compare its audio with the MD5 in its STREAMINFO
/// (and the length). Returns the samples per channel.
pub fn verify(path: &Path) -> Result<u64> {
    use symphonia::core::codecs::audio::AudioDecoderOptions;
    use symphonia::core::formats::FormatOptions;
    use symphonia::core::formats::probe::Hint;
    use symphonia::core::io::MediaSourceStream;
    use symphonia::core::meta::MetadataOptions;
    let (_, channels, bits, samples, md5) = hearth_core::flacfile::read_streaminfo(path)?;
    let mss = MediaSourceStream::new(Box::new(std::fs::File::open(path)?), Default::default());
    let mut hint = Hint::new();
    hint.with_extension("flac");
    let mut format = symphonia::default::get_probe().probe(&hint, mss, FormatOptions::default(), MetadataOptions::default())?;
    let track = format.default_track(symphonia::core::formats::TrackType::Audio).ok_or_else(|| anyhow!("no audio in the file"))?.clone();
    let params = track.codec_params.as_ref().and_then(|p| p.audio()).ok_or_else(|| anyhow!("no audio in the file"))?.clone();
    let mut dec = symphonia::default::get_codecs().make_audio_decoder(&params, &AudioDecoderOptions::default())?;
    let mut m = hearth_core::md5::Md5::new();
    let bytes = bits.div_ceil(8) as usize;
    let mut got = 0u64;
    let mut buf: Vec<i32> = Vec::new();
    let mut out = Vec::new();
    // the end of the stream comes as an error in some versions: the length check below catches
    // a file that ends early
    while let Ok(Some(p)) = format.next_packet() {
        let d = dec.decode(&p)?;
        buf.resize(d.samples_interleaved(), 0);
        d.copy_to_slice_interleaved(&mut buf);
        // symphonia gives i32 scaled to full range: back to the file's depth
        out.clear();
        for s in &buf {
            out.extend(&(s >> (32 - bits)).to_le_bytes()[..bytes]);
        }
        m.update(&out);
        got += (buf.len() / channels) as u64;
    }
    ensure!(got == samples, "the file decodes to {got} samples, not {samples}");
    ensure!(m.finish() == md5, "the decoded audio doesn't match what was written");
    Ok(samples)
}

/// Decode a FLAC file in pieces, as interleaved integers at its own bit depth.
pub fn decode_each(path: &Path, mut f: impl FnMut(&[i32]) -> Result<()>) -> Result<(u32, usize, u32)> {
    use symphonia::core::codecs::audio::AudioDecoderOptions;
    use symphonia::core::formats::FormatOptions;
    use symphonia::core::formats::probe::Hint;
    use symphonia::core::io::MediaSourceStream;
    use symphonia::core::meta::MetadataOptions;
    let (rate, channels, bits, _, _) = hearth_core::flacfile::read_streaminfo(path)?;
    let mss = MediaSourceStream::new(Box::new(std::fs::File::open(path)?), Default::default());
    let mut hint = Hint::new();
    hint.with_extension("flac");
    let mut format = symphonia::default::get_probe().probe(&hint, mss, FormatOptions::default(), MetadataOptions::default())?;
    let track = format.default_track(symphonia::core::formats::TrackType::Audio).ok_or_else(|| anyhow!("no audio in the file"))?.clone();
    let params = track.codec_params.as_ref().and_then(|p| p.audio()).ok_or_else(|| anyhow!("no audio in the file"))?.clone();
    let mut dec = symphonia::default::get_codecs().make_audio_decoder(&params, &AudioDecoderOptions::default())?;
    let mut buf: Vec<i32> = Vec::new();
    while let Ok(Some(p)) = format.next_packet() {
        let d = dec.decode(&p)?;
        buf.resize(d.samples_interleaved(), 0);
        d.copy_to_slice_interleaved(&mut buf);
        for s in &mut buf {
            *s >>= 32 - bits;
        }
        f(&buf)?;
    }
    Ok((rate, channels, bits))
}

/// Cut a session file into track files: `ranges` are (first sample, end sample) per channel,
/// in order, not overlapping; each becomes `dir/<name>`, checked by decoding it again.
/// Returns each file's samples per channel.
pub fn cut(session: &Path, ranges: &[(u64, u64)], dir: &Path, names: &[String]) -> Result<Vec<u64>> {
    ensure!(ranges.len() == names.len(), "a name per range");
    ensure!(ranges.windows(2).all(|w| w[0].1 <= w[1].0) && ranges.iter().all(|r| r.0 < r.1), "the parts overlap or are empty");
    let (rate, channels, bits, total, _) = hearth_core::flacfile::read_streaminfo(session)?;
    // the parts take about their share of the session's size (not the whole session again)
    let size = std::fs::metadata(session)?.len();
    let samples: u64 = ranges.iter().map(|r| r.1 - r.0).sum();
    check_space(dir, part_size(size, samples, total))?;
    // tests: a full disk while cutting (the file named by HEARTH_TEST_FULL_DISK exists)
    if std::env::var_os("HEARTH_TEST_FULL_DISK").is_some_and(|f| Path::new(&f).exists()) {
        bail!("not enough free space on the disk of {} (test)", dir.display());
    }
    let mut at = 0u64; // samples per channel decoded so far
    let mut i = 0;
    let mut w: Option<hearth_core::flacfile::Writer> = None;
    let mut done = Vec::new();
    let finish = |w: hearth_core::flacfile::Writer, name: &str, done: &mut Vec<u64>| -> Result<()> {
        w.finish()?;
        done.push(verify(&dir.join(name)).with_context(|| format!("checking {name}"))?);
        Ok(())
    };
    decode_each(session, |buf| {
        let frames = (buf.len() / channels) as u64;
        let mut f = 0u64;
        while f < frames && i < ranges.len() {
            let (s, e) = ranges[i];
            let pos = at + f;
            if pos < s {
                f = (s - at).min(frames);
                continue;
            }
            if w.is_none() {
                w = Some(hearth_core::flacfile::Writer::create(&dir.join(&names[i]), rate, channels, bits, &Default::default(), Some(e - s))?);
            }
            let upto = (e - at).min(frames);
            w.as_mut().unwrap().push(&buf[f as usize * channels..upto as usize * channels])?;
            f = upto;
            if at + f >= e {
                finish(w.take().unwrap(), &names[i], &mut done)?;
                i += 1;
            }
        }
        at += frames;
        Ok(())
    })?;
    // a range running past the end of the session ends with it
    if let Some(wr) = w.take() {
        finish(wr, &names[i], &mut done)?;
        i += 1;
    }
    ensure!(i == ranges.len(), "the session ends at {total} samples, before part {}", i + 1);
    Ok(done)
}

/// Write one track into a draft's folder from interleaved integer samples, check it, and add
/// it to the draft.
pub fn write_track(lib: &Library, draft: i64, t: NewTrack, rate: u32, channels: usize, bits: u32, samples: &[i32]) -> Result<i64> {
    let dir = draft_dir(draft);
    std::fs::create_dir_all(&dir)?;
    check_space(&dir, (samples.len() * bits.div_ceil(8) as usize) as u64)?;
    let n = lib.draft(draft)?.map(|d| d.tracks.len()).unwrap_or(0) + 1;
    let file = format!("{n:03}.flac");
    let path = dir.join(&file);
    let mut w = hearth_core::flacfile::Writer::create(&path, rate, channels, bits, &Default::default(), Some((samples.len() / channels) as u64))?;
    w.push(samples)?;
    let info = w.finish()?;
    verify(&path).with_context(|| format!("checking {}", path.display()))?;
    lib.add_draft_track(draft, &NewTrack { file, rate: rate as i64, channels: channels as i64, bits: bits as i64, samples: info.samples as i64, ..t })
}

// ---------- the cover ----------

fn cover_ext(mime: &str) -> &'static str {
    match mime {
        "image/png" => "png",
        "image/webp" => "webp",
        _ => "jpg",
    }
}

pub fn cover_path(d: &Draft) -> Option<PathBuf> {
    d.cover_mime.as_deref().map(|m| draft_dir(d.id).join(format!("cover.{}", cover_ext(m))))
}

pub fn cover(lib: &Library, id: i64) -> Result<Option<(Vec<u8>, String)>> {
    let d = lib.draft(id)?.ok_or_else(|| anyhow!("no such draft"))?;
    Ok(match (cover_path(&d), d.cover_mime) {
        (Some(p), Some(m)) => std::fs::read(p).ok().map(|b| (b, m)),
        _ => None,
    })
}

pub fn set_cover(lib: &Library, id: i64, data: &[u8]) -> Result<i64> {
    let d = lib.draft(id)?.ok_or_else(|| anyhow!("no such draft"))?;
    ensure!(data.len() <= crate::library::covers::MAX_COVER, "the picture is larger than 10 MB");
    let mime = crate::library::covers::cover_type(data).ok_or_else(|| anyhow!("not a JPEG, PNG or WebP picture"))?;
    if let Some(old) = cover_path(&d) {
        let _ = std::fs::remove_file(old);
    }
    let dir = draft_dir(id);
    std::fs::create_dir_all(&dir)?;
    std::fs::write(dir.join(format!("cover.{}", cover_ext(mime))), data)?;
    lib.set_draft_cover(id, Some(mime))
}

pub fn remove_cover(lib: &Library, id: i64) -> Result<i64> {
    let d = lib.draft(id)?.ok_or_else(|| anyhow!("no such draft"))?;
    if let Some(old) = cover_path(&d) {
        let _ = std::fs::remove_file(old);
    }
    lib.set_draft_cover(id, None)
}

// ---------- MusicBrainz ----------

/// Fill a draft from a MusicBrainz release: album, artist, year, and each track (in the order
/// of the draft) its number, disc, title, artist and recording. A cover from the Cover Art
/// Archive when the draft has none.
/// `disc`: only that disc of a set (a ripped CD is one disc of it).
pub fn apply_release(lib: &Library, id: i64, release: &str, disc: Option<i64>) -> Result<usize> {
    let d = lib.draft(id)?.ok_or_else(|| anyhow!("no such draft"))?;
    let rel = crate::mbfill::release(release)?;
    let mut tracks = Vec::new();
    let of_disc: Vec<&crate::mbfill::ReleaseTrack> = rel.tracks.iter().filter(|t| disc.is_none_or(|n| t.disc == n)).collect();
    for (t, r) in d.tracks.iter().zip(of_disc) {
        tracks.push(crate::library::drafts::TrackEdit {
            id: t.id,
            number: Some(Some(r.number)),
            disc_no: Some((rel.discs > 1).then_some(r.disc)),
            title: Some(r.title.clone()),
            artist: Some(r.artist.clone()),
            keep: None,
            mb_recording: Some(r.recording.clone()),
        });
    }
    let n = tracks.len();
    lib.edit_draft(
        id,
        &crate::library::drafts::DraftEdit {
            album: Some(rel.title.clone()),
            album_artist: Some(rel.artist.clone()),
            year: rel.year.map(Some),
            mb_release: Some(Some(rel.id.clone())),
            compilation: Some(rel.artist == VARIOUS),
            tracks: Some(tracks),
            ..Default::default()
        },
    )?;
    // the genre (and the year if the release has none) from its release group
    if let Ok(Some((year, genres))) = crate::genres::album_facts(Some(&rel.id), &rel.artist, &rel.title) {
        let edit = crate::library::drafts::DraftEdit { year: if rel.year.is_none() { year.map(Some) } else { None }, genre: (!genres.is_empty()).then(|| genres.join("; ")), ..Default::default() };
        let _ = lib.edit_draft(id, &edit);
    }
    if !d.cover {
        let caa = std::env::var("HEARTH_COVER_CAA").ok().filter(|v| !v.is_empty()).unwrap_or_else(|| "https://coverartarchive.org".into());
        match crate::covers::fetch_image(&format!("{}/release/{}/front-500", caa.trim_end_matches('/'), rel.id), crate::library::covers::MAX_COVER) {
            Ok((data, _)) => {
                let _ = set_cover(lib, id, &data);
            }
            Err(e) => tracing::debug!("no cover for release {}: {e:#}", rel.id),
        }
    }
    Ok(n)
}

// ---------- naming and importing ----------

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ImportSettings {
    /// One of the music folders (the first when unset or gone).
    #[serde(default)]
    pub music_dir: Option<String>,
    #[serde(default = "default_pattern")]
    pub pattern: String,
    /// Also put the cover in the album folder (cover.jpg); it's always embedded.
    #[serde(default)]
    pub folder_cover: bool,
}

fn default_pattern() -> String {
    DEFAULT_PATTERN.into()
}

impl Default for ImportSettings {
    fn default() -> Self {
        Self { music_dir: None, pattern: default_pattern(), folder_cover: false }
    }
}

pub fn import_settings(settings: &Settings) -> ImportSettings {
    settings.kv("import").and_then(|j| serde_json::from_str(&j).ok()).unwrap_or_default()
}

pub fn set_import_settings(settings: &Settings, lib: &Library, mut s: ImportSettings) -> Result<ImportSettings> {
    s.pattern = s.pattern.trim().trim_matches('/').to_string();
    if s.pattern.is_empty() {
        s.pattern = default_pattern();
    }
    ensure!(s.pattern.contains("{title}") || s.pattern.contains("{track}"), "the pattern needs {{title}} or {{track}}, or files would get the same name");
    ensure!(!s.pattern.split('/').any(|c| c.trim() == ".."), "the pattern can't go up a folder");
    if let Some(d) = &s.music_dir {
        ensure!(lib.music_dirs().iter().any(|m| m.to_string_lossy() == *d), "that isn't one of the music folders");
    }
    settings.set_kv("import", &serde_json::to_string(&s)?)?;
    Ok(s)
}

/// Can this process write into the folder?
fn writable(dir: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    std::ffi::CString::new(dir.as_os_str().as_bytes()).is_ok_and(|c| unsafe { libc::access(c.as_ptr(), libc::W_OK) } == 0)
}

/// The chosen music folder, else the first one Hearth may write to (a read-only USB drive or
/// share next to a writable folder: the writable one), else the first.
pub fn music_dir(lib: &Library, s: &ImportSettings) -> Result<PathBuf> {
    let dirs = lib.music_dirs();
    s.music_dir
        .as_ref()
        .and_then(|d| dirs.iter().find(|m| m.to_string_lossy() == *d))
        .or_else(|| dirs.iter().find(|m| writable(m)))
        .or_else(|| dirs.first())
        .cloned()
        .ok_or_else(|| anyhow!("there is no music folder to import into (add one in Settings → Music folders)"))
}

/// A name that is safe as one file or folder name on any file system.
pub fn safe_name(s: &str) -> String {
    let mut out: String = s.chars().map(|c| if c.is_control() || r#"/\:*?"<>|"#.contains(c) { '_' } else { c }).collect();
    out = out.trim().trim_end_matches(['.', ' ']).to_string();
    if out.starts_with('.') {
        out.replace_range(..1, "_");
    }
    // at most 120 bytes, on a character boundary
    if out.len() > 120 {
        let mut end = 120;
        while !out.is_char_boundary(end) {
            end -= 1;
        }
        out.truncate(end);
        out = out.trim_end().to_string();
    }
    if out.is_empty() { "_".into() } else { out }
}

/// Where a draft's kept tracks would go: (album folder, file paths by track id).
#[derive(Debug, Clone, Serialize)]
pub struct Plan {
    pub music_dir: PathBuf,
    /// Relative to the music folder.
    pub folder: String,
    pub files: Vec<(i64, String)>,
    pub album_artist: String,
    pub compilation: bool,
    /// The album folder exists and has files.
    pub exists: bool,
}

/// The album artist an import uses: the draft's; "Various Artists" for compilations; the
/// tracks' when they all agree.
pub fn album_artist_of(d: &Draft) -> (String, bool) {
    let kept: Vec<&str> = d.tracks.iter().filter(|t| t.keep).map(|t| t.artist.trim()).filter(|a| !a.is_empty()).collect();
    if d.compilation {
        return (if d.album_artist.trim().is_empty() { VARIOUS.into() } else { d.album_artist.trim().into() }, true);
    }
    if !d.album_artist.trim().is_empty() {
        return (d.album_artist.trim().into(), d.album_artist.trim() == VARIOUS);
    }
    match kept.first() {
        Some(a) if kept.iter().all(|x| x == a) => (a.to_string(), false),
        Some(_) => (VARIOUS.into(), true),
        None => ("Unknown artist".into(), false),
    }
}

pub fn plan(lib: &Library, s: &ImportSettings, d: &Draft) -> Result<Plan> {
    let root = music_dir(lib, s)?;
    let (album_artist, compilation) = album_artist_of(d);
    let album = if d.album.trim().is_empty() { "Unknown album".to_string() } else { d.album.trim().to_string() };
    let kept: Vec<_> = d.tracks.iter().filter(|t| t.keep).collect();
    let discs: std::collections::BTreeSet<i64> = kept.iter().map(|t| t.disc_no.unwrap_or(1)).collect();
    let multi = discs.len() > 1;
    let comps: Vec<&str> = s.pattern.split('/').filter(|c| !c.trim().is_empty()).collect();
    let mut folder: Option<String> = None;
    let mut files = Vec::new();
    for (i, t) in kept.iter().enumerate() {
        let number = t.number.unwrap_or(i as i64 + 1);
        let title = if t.title.trim().is_empty() { format!("Track {number}") } else { t.title.trim().to_string() };
        let artist = if t.artist.trim().is_empty() { album_artist.clone() } else { t.artist.trim().to_string() };
        let disc = t.disc_no.unwrap_or(1);
        let fill = |c: &str| {
            let v = c
                .replace("{albumartist}", &album_artist)
                .replace("{album}", &album)
                .replace("{year}", &d.year.map(|y| y.to_string()).unwrap_or_default())
                .replace("{genre}", d.genre.trim())
                .replace("{disc}", &disc.to_string())
                .replace("{track}", &format!("{number:02}"))
                .replace("{title}", &title)
                .replace("{artist}", &artist);
            safe_name(v.trim_matches([' ', '-', '_', '.', ',']))
        };
        let mut parts: Vec<String> = comps.iter().map(|c| fill(c)).collect();
        if multi && !s.pattern.contains("{disc}") {
            parts.insert(parts.len() - 1, format!("Disc {disc}"));
        }
        let name = parts.pop().unwrap_or_else(|| safe_name(&title));
        // the album folder: the folders above the file, without a "Disc N" level
        let dirs = parts.join("/");
        let album_dir = if multi && !s.pattern.contains("{disc}") { parts[..parts.len() - 1].join("/") } else { dirs.clone() };
        if folder.is_none() {
            folder = Some(album_dir);
        }
        files.push((t.id, if dirs.is_empty() { format!("{name}.flac") } else { format!("{dirs}/{name}.flac") }));
    }
    let folder = folder.unwrap_or_default();
    let exists = !folder.is_empty() && std::fs::read_dir(root.join(&folder)).map(|mut r| r.next().is_some()).unwrap_or(false);
    Ok(Plan { music_dir: root, folder, files, album_artist, compilation, exists })
}

#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Conflict {
    /// Add the tracks to the existing album folder.
    Add,
    /// Use a new folder: "Album (2)".
    New,
}

#[derive(Debug)]
pub enum ImportError {
    /// The album folder exists: the caller asks whether to add to it or use a new one.
    FolderExists(String),
    Other(anyhow::Error),
}

impl From<anyhow::Error> for ImportError {
    fn from(e: anyhow::Error) -> Self {
        Self::Other(e)
    }
}

impl From<std::io::Error> for ImportError {
    fn from(e: std::io::Error) -> Self {
        Self::Other(e.into())
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Imported {
    pub folder: String,
    pub files: Vec<String>,
}

/// How a draft's music came: (kind, source) for the library's origins and the files' tags.
pub fn origin_of(d: &Draft) -> (&'static str, String) {
    let kind = match d.kind.as_str() {
        "recording" => "recording",
        "rip" => "rip",
        _ => "import",
    };
    (kind, d.source.clone())
}

fn write_tags(path: &Path, d: &Draft, p: &Plan, t: &crate::library::drafts::DraftTrack, number: i64, total: usize, discs: usize, cover: Option<&(Vec<u8>, String)>) -> Result<()> {
    use lofty::config::WriteOptions;
    use lofty::picture::{MimeType, Picture, PictureType};
    use lofty::prelude::*;
    use lofty::tag::{ItemKey, Tag, TagType};
    let mut tag = Tag::new(TagType::VorbisComments);
    let title = if t.title.trim().is_empty() { format!("Track {number}") } else { t.title.trim().to_string() };
    tag.insert_text(ItemKey::TrackTitle, title);
    tag.insert_text(ItemKey::TrackArtist, if t.artist.trim().is_empty() { p.album_artist.clone() } else { t.artist.trim().to_string() });
    tag.insert_text(ItemKey::AlbumTitle, if d.album.trim().is_empty() { "Unknown album".into() } else { d.album.trim().to_string() });
    tag.insert_text(ItemKey::AlbumArtist, p.album_artist.clone());
    if !d.genre.trim().is_empty() {
        tag.insert_text(ItemKey::Genre, d.genre.trim().to_string());
    }
    if let Some(y) = d.year {
        tag.insert_text(ItemKey::RecordingDate, y.to_string());
    }
    tag.set_track(number as u32);
    tag.set_track_total(total as u32);
    if discs > 1 || t.disc_no.is_some() {
        tag.set_disk(t.disc_no.unwrap_or(1) as u32);
        tag.set_disk_total(discs.max(1) as u32);
    }
    if p.compilation {
        tag.insert_text(ItemKey::FlagCompilation, "1".into());
    }
    if let Some(r) = &d.mb_release {
        tag.insert_text(ItemKey::MusicBrainzReleaseId, r.clone());
    }
    if let Some(r) = &t.mb_recording {
        tag.insert_text(ItemKey::MusicBrainzRecordingId, r.clone());
    }

    if let Some((data, mime)) = cover {
        let mt = match mime.as_str() {
            "image/png" => MimeType::Png,
            "image/jpeg" => MimeType::Jpeg,
            other => MimeType::Unknown(other.to_string()),
        };
        tag.push_picture(Picture::unchecked(data.clone()).pic_type(PictureType::CoverFront).mime_type(mt).build());
    }
    tag.save_to_path(path, WriteOptions::default()).with_context(|| format!("writing the tags of {}", path.display()))?;
    // how it came into the library, kept with the file (a Vorbis comment of its own)
    let (kind, source) = origin_of(d);
    let when = chrono::Local::now().format("%Y-%m-%d").to_string();
    let value = if source.is_empty() { format!("{kind}; {when}") } else { format!("{kind}; {source}; {when}") };
    let mut f = std::fs::File::options().read(true).write(true).open(path)?;
    let mut flac = <lofty::flac::FlacFile as lofty::file::AudioFile>::read_from(&mut f, lofty::config::ParseOptions::new())?;
    if let Some(vc) = flac.vorbis_comments_mut() {
        vc.push("HEARTH_ORIGIN".into(), value);
    }
    drop(f);
    lofty::file::AudioFile::save_to_path(&flac, path, WriteOptions::default()).with_context(|| format!("writing the tags of {}", path.display()))?;
    Ok(())
}

/// Import a draft: tags and cover into its files, the files into the music folder, the draft
/// gone. The caller starts a library scan.
/// `by`: who imported it (`None`: Hearth by itself, a rip it was sure about).
pub fn import(lib: &Library, settings: &Settings, id: i64, conflict: Option<Conflict>, by: Option<(i64, String)>) -> Result<Imported, ImportError> {
    let d = lib.draft(id)?.ok_or_else(|| anyhow!("no such draft"))?;
    if matches!(d.state.as_str(), "recording" | "ripping" | "cutting") {
        return Err(anyhow!(
            "this draft is still being {}",
            match d.state.as_str() {
                "ripping" => "ripped",
                "cutting" => "cut",
                _ => "recorded",
            }
        )
        .into());
    }
    let s = import_settings(settings);
    let mut p = plan(lib, &s, &d)?;
    if p.files.is_empty() {
        return Err(anyhow!("no tracks are kept: tick at least one").into());
    }
    if d.album.trim().is_empty() {
        return Err(anyhow!("give the album a name first").into());
    }
    if p.exists {
        match conflict {
            None => return Err(ImportError::FolderExists(p.folder.clone())),
            Some(Conflict::Add) => {}
            Some(Conflict::New) => {
                let base = p.folder.clone();
                let n = (2..1000).find(|n| !p.music_dir.join(format!("{base} ({n})")).exists()).ok_or_else(|| anyhow!("too many folders named {base}"))?;
                let new = format!("{base} ({n})");
                for (_, f) in &mut p.files {
                    *f = format!("{new}{}", &f[base.len()..]);
                }
                p.folder = new;
            }
        }
    }
    let dir = draft_dir(id);
    let size: u64 = d.tracks.iter().filter(|t| t.keep).filter_map(|t| std::fs::metadata(dir.join(&t.file)).ok()).map(|m| m.len()).sum();
    check_space(&p.music_dir, size)?;
    let cover = cover(lib, id)?;
    let kept: Vec<_> = d.tracks.iter().filter(|t| t.keep).collect();
    let discs = kept.iter().map(|t| t.disc_no.unwrap_or(1)).collect::<std::collections::BTreeSet<_>>().len();
    // 1. tags into the staging files
    for (i, t) in kept.iter().enumerate() {
        let number = t.number.unwrap_or(i as i64 + 1);
        let total = kept.iter().filter(|x| x.disc_no == t.disc_no).count();
        write_tags(&dir.join(&t.file), &d, &p, t, number, total, discs, cover.as_ref())?;
    }
    // 2. copied next to their place (".part"), then renamed, so a scan never sees half a file
    let mut placed = Vec::new();
    let mut moved: Vec<PathBuf> = Vec::new();
    let result = (|| -> Result<()> {
        for (tid, rel) in &p.files {
            let t = kept.iter().find(|t| t.id == *tid).unwrap();
            let mut dest = p.music_dir.join(rel);
            if dest.exists() {
                let stem = dest.file_stem().unwrap_or_default().to_string_lossy().to_string();
                let n = (2..1000).find(|n| !dest.with_file_name(format!("{stem} ({n}).flac")).exists()).ok_or_else(|| anyhow!("too many files named {stem}"))?;
                dest = dest.with_file_name(format!("{stem} ({n}).flac"));
            }
            std::fs::create_dir_all(dest.parent().unwrap())?;
            let part = dest.with_extension("flac.part");
            std::fs::copy(dir.join(&t.file), &part).with_context(|| format!("copying to {}", part.display()))?;
            moved.push(part.clone());
            std::fs::rename(&part, &dest)?;
            moved.pop();
            moved.push(dest.clone());
            placed.push(dest.strip_prefix(&p.music_dir).unwrap_or(&dest).to_string_lossy().to_string());
        }
        Ok(())
    })();
    if let Err(e) = result {
        // take back what was placed: the draft stays as it was
        for f in &moved {
            let _ = std::fs::remove_file(f);
        }
        return Err(e.into());
    }
    if s.folder_cover {
        if let Some((data, mime)) = &cover {
            let f = p.music_dir.join(&p.folder).join(format!("cover.{}", cover_ext(mime)));
            if !f.exists() {
                let _ = std::fs::write(f, data);
            }
        }
    }
    // where each file came from
    let (kind, source) = origin_of(&d);
    let keep_keys = ["input", "input_name", "device", "input_kind", "drive", "discid", "accuraterip", "toc", "stopped", "cut_by"];
    let mut base = serde_json::Map::new();
    if let Some(extra) = d.extra.as_object() {
        for k in keep_keys {
            if let Some(v) = extra.get(k).filter(|v| !v.is_null()) {
                base.insert(k.to_string(), v.clone());
            }
        }
    }
    base.insert("drafted".into(), serde_json::json!(d.created));
    match &by {
        Some((uid, name)) => {
            base.insert("imported_by".into(), serde_json::json!(name));
            base.insert("imported_by_id".into(), serde_json::json!(uid));
        }
        None => {
            base.insert("imported_by".into(), serde_json::json!(null));
        }
    }
    for ((tid, _), file) in p.files.iter().zip(&placed) {
        let mut detail = base.clone();
        if let Some(note) = kept.iter().find(|t| t.id == *tid).and_then(|t| t.note.as_deref()).and_then(|n| serde_json::from_str::<serde_json::Value>(n).ok()) {
            detail.insert("track".into(), note);
        }
        let full = p.music_dir.join(file);
        if let Err(e) = lib.set_origin(&full.to_string_lossy(), kind, &source, &serde_json::Value::Object(detail)) {
            tracing::warn!("noting where {} came from: {e:#}", full.display());
        }
    }
    discard(lib, id)?;
    tracing::info!("imported draft {id} into {}", p.music_dir.join(&p.folder).display());
    Ok(Imported { folder: p.folder, files: placed })
}

/// Remove a draft and its files.
pub fn discard(lib: &Library, id: i64) -> Result<bool> {
    let gone = lib.delete_draft(id)?;
    let dir = draft_dir(id);
    if dir.exists() {
        std::fs::remove_dir_all(&dir).with_context(|| format!("removing {}", dir.display()))?;
    }
    Ok(gone)
}

// ---------- recordings: levels, waveform, parts (phase 3) ----------

/// Level buckets are this long (ms).
pub const LEVEL_MS: u64 = 10;

/// A recording's session file.
pub fn session_path(d: &Draft) -> Option<PathBuf> {
    d.extra.get("session").and_then(|v| v.as_str()).map(|f| draft_dir(d.id).join(f)).filter(|p| p.exists())
}

/// About how many bytes `samples` of a session of `size` bytes and `total` samples take (with a
/// little more for the files' own headers and a less compressible part).
pub fn part_size(size: u64, samples: u64, total: u64) -> u64 {
    if total == 0 {
        return size;
    }
    let share = (size as u128 * samples.min(total) as u128 / total as u128) as u64;
    share + share / 10 + (1 << 20)
}

fn peak(v: i32, scale: f64) -> i8 {
    (v as f64 * scale).round().clamp(-127.0, 127.0) as i8
}

/// The session's peaks per 10 ms (min and max of all channels, as −127..127), worked out once
/// and kept next to it (`levels.bin`).
pub fn levels(d: &Draft) -> Result<(u32, u64, Vec<(i8, i8)>)> {
    let session = session_path(d).ok_or_else(|| anyhow!("this draft has no recording to edit"))?;
    let (rate, channels, bits, total, _) = hearth_core::flacfile::read_streaminfo(&session)?;
    let per = (rate as usize * LEVEL_MS as usize / 1000).max(1);
    let cache = draft_dir(d.id).join("levels.bin");
    if let Ok(b) = std::fs::read(&cache) {
        if b.len() as u64 == total.div_ceil(per as u64) * 2 {
            return Ok((rate, total, b.chunks_exact(2).map(|c| (c[0] as i8, c[1] as i8)).collect()));
        }
    }
    let scale = 127.0 / (1i64 << (bits - 1)) as f64;
    let mut out: Vec<(i8, i8)> = Vec::with_capacity((total as usize).div_ceil(per));
    let (mut lo, mut hi, mut n) = (i32::MAX, i32::MIN, 0usize);
    decode_each(&session, |buf| {
        for frame in buf.chunks_exact(channels) {
            for v in frame {
                lo = lo.min(*v);
                hi = hi.max(*v);
            }
            n += 1;
            if n == per {
                out.push((peak(lo, scale), peak(hi, scale)));
                (lo, hi, n) = (i32::MAX, i32::MIN, 0);
            }
        }
        Ok(())
    })?;
    if n > 0 {
        out.push((peak(lo, scale), peak(hi, scale)));
    }
    let bytes: Vec<u8> = out.iter().flat_map(|(a, b)| [*a as u8, *b as u8]).collect();
    let _ = std::fs::write(&cache, bytes);
    Ok((rate, total, out))
}

#[derive(Debug, Serialize)]
pub struct Waveform {
    pub rate: u32,
    /// Samples per channel in the session.
    pub samples: u64,
    pub from: u64,
    pub to: u64,
    /// Peaks (min, max as −127..127) in `n` equal steps from `from` to `to`.
    pub peaks: Vec<(i8, i8)>,
}

pub fn waveform(d: &Draft, from: Option<u64>, to: Option<u64>, n: usize) -> Result<Waveform> {
    let (rate, total, lv) = levels(d)?;
    let per = (rate as u64 * LEVEL_MS / 1000).max(1);
    let from = from.unwrap_or(0).min(total);
    let to = to.unwrap_or(total).clamp(from, total);
    let n = n.clamp(1, 8000);
    let mut peaks = Vec::with_capacity(n);
    for i in 0..n as u64 {
        let a = from + (to - from) * i / n as u64;
        let b = (from + (to - from) * (i + 1) / n as u64).max(a + 1);
        let ba = ((a / per) as usize).min(lv.len());
        let bb = (b.div_ceil(per) as usize).clamp(ba, lv.len());
        let (mut lo, mut hi) = (0i8, 0i8);
        for (x, y) in &lv[ba..bb] {
            lo = lo.min(*x);
            hi = hi.max(*y);
        }
        peaks.push((lo, hi));
    }
    Ok(Waveform { rate, samples: total, from, to, peaks })
}

/// A part as the editor sends it: an existing track (its id) or a new one.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PartEdit {
    #[serde(default)]
    pub id: Option<i64>,
    pub start: u64,
    pub end: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artist: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keep: Option<bool>,
}

/// Set a recording's parts: cut points moved, added or removed, parts deleted or trimmed. Only
/// parts whose range changed are cut again from the session.
pub fn set_parts(lib: &Library, id: i64, parts: &[PartEdit]) -> Result<()> {
    let d = lib.draft(id)?.ok_or_else(|| anyhow!("no such draft"))?;
    if matches!(d.state.as_str(), "recording" | "ripping" | "cutting") {
        bail!("wait until the recording has stopped");
    }
    let session = session_path(&d).ok_or_else(|| anyhow!("this draft has no recording to edit"))?;
    let (rate, channels, bits, total, _) = hearth_core::flacfile::read_streaminfo(&session)?;
    ensure!(!parts.is_empty(), "keep at least one part (or discard the draft)");
    ensure!(parts.len() <= 500, "too many parts");
    for p in parts {
        ensure!(p.end <= total && p.start < p.end, "a part lies outside the recording");
        ensure!(p.end - p.start >= rate as u64 / 2, "a part is shorter than half a second");
    }
    ensure!(parts.windows(2).all(|w| w[0].end <= w[1].start), "the parts overlap or are out of order");
    let mut seen = std::collections::HashSet::new();
    ensure!(parts.iter().filter_map(|p| p.id).all(|i| seen.insert(i)), "a track is named twice");
    let dir = draft_dir(id);
    let by_id: HashMap<i64, &crate::library::drafts::DraftTrack> = d.tracks.iter().map(|t| (t.id, t)).collect();
    let mut used: std::collections::HashSet<String> = d.tracks.iter().map(|t| t.file.clone()).collect();
    let mut next = 1;
    let mut fresh = || loop {
        let f = format!("{next:03}.flac");
        next += 1;
        if used.insert(f.clone()) {
            return f;
        }
    };
    // parts whose range didn't change keep their file; the others are cut again
    let mut files: Vec<(String, i64)> = Vec::new();
    let mut todo: Vec<(usize, String)> = Vec::new();
    for (i, p) in parts.iter().enumerate() {
        let same = p.id.and_then(|i| by_id.get(&i)).filter(|t| t.start_sample == Some(p.start as i64) && t.end_sample == Some(p.end as i64) && dir.join(&t.file).exists());
        match same {
            Some(t) => files.push((t.file.clone(), t.samples)),
            None => {
                let f = fresh();
                todo.push((i, f.clone()));
                files.push((f, 0));
            }
        }
    }
    if !todo.is_empty() {
        let ranges: Vec<(u64, u64)> = todo.iter().map(|(i, _)| (parts[*i].start, parts[*i].end)).collect();
        let names: Vec<String> = todo.iter().map(|(_, f)| f.clone()).collect();
        let done = cut(&session, &ranges, &dir, &names)?;
        for ((i, _), n) in todo.iter().zip(done) {
            files[*i].1 = n as i64;
        }
    }
    let rows: Vec<crate::library::drafts::PartRow> = parts
        .iter()
        .zip(&files)
        .map(|(p, (f, n))| crate::library::drafts::PartRow {
            id: p.id,
            start: p.start as i64,
            end: p.end as i64,
            file: f.clone(),
            samples: *n,
            rate: rate as i64,
            channels: channels as i64,
            bits: bits as i64,
            title: p.title.clone(),
            artist: p.artist.clone(),
            keep: p.keep,
        })
        .collect();
    lib.set_draft_parts(id, &rows)?;
    // files no track uses any more
    let still: std::collections::HashSet<&String> = files.iter().map(|(f, _)| f).collect();
    for t in &d.tracks {
        if !still.contains(&t.file) {
            let _ = std::fs::remove_file(dir.join(&t.file));
        }
    }
    Ok(())
}

/// Each part without the silence at its start and end (`pad_ms` of it kept), by the silence
/// threshold. Not saved: the editor shows it first.
pub fn trimmed(lib: &Library, d: &Draft, pad_ms: u64) -> Result<Vec<PartEdit>> {
    let (rate, total, lv) = levels(d)?;
    let per = (rate as u64 * LEVEL_MS / 1000).max(1);
    let db = crate::acoustid::settings(lib).silence_db;
    let floor = (127.0 * 10f64.powf(db / 20.0)).max(1.0);
    let loud = |b: usize| lv.get(b).is_some_and(|(lo, hi)| (*lo as f64).abs().max(*hi as f64) > floor);
    let pad = rate as u64 * pad_ms / 1000;
    Ok(d.tracks
        .iter()
        .filter_map(|t| {
            let (s, e) = (t.start_sample? as u64, t.end_sample? as u64);
            let (bs, be) = ((s / per) as usize, (e / per) as usize);
            let first = (bs..be).find(|b| loud(*b));
            let last = (bs..be).rev().find(|b| loud(*b));
            let (ns, ne) = match (first, last) {
                (Some(a), Some(b)) => (((a as u64) * per).saturating_sub(pad).max(s), ((b as u64 + 1) * per + pad).min(e).min(total)),
                _ => (s, e),
            };
            let ok = ne > ns && ne - ns >= rate as u64 / 2;
            Some(PartEdit { id: Some(t.id), start: if ok { ns } else { s }, end: if ok { ne } else { e }, title: None, artist: None, keep: None })
        })
        .collect())
}

// ---------- test drafts ----------

#[derive(Debug, Deserialize)]
pub struct TestTrack {
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub artist: String,
    #[serde(default = "one")]
    pub seconds: f64,
    #[serde(default = "a440")]
    pub freq: f64,
    #[serde(default)]
    pub incomplete: bool,
    /// Silence before it (seconds), in a session draft.
    #[serde(default)]
    pub gap: f64,
}

fn one() -> f64 {
    1.0
}
fn a440() -> f64 {
    440.0
}
fn cd_rate() -> u32 {
    44_100
}
fn sixteen() -> u32 {
    16
}
fn two() -> usize {
    2
}

/// A draft made from generated tones (only with `HEARTH_TEST_DRAFTS=1`; for the tests).
#[derive(Debug, Deserialize)]
pub struct TestDraft {
    #[serde(default)]
    pub kind: Option<String>,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub album: String,
    #[serde(default)]
    pub album_artist: String,
    #[serde(default)]
    pub year: Option<i64>,
    #[serde(default = "cd_rate")]
    pub rate: u32,
    #[serde(default = "sixteen")]
    pub bits: u32,
    #[serde(default = "two")]
    pub channels: usize,
    pub tracks: Vec<TestTrack>,
    /// Made like a recording: one session file (tones with their gaps, then `tail` seconds of
    /// silence), the tracks cut from it.
    #[serde(default)]
    pub session: bool,
    #[serde(default)]
    pub tail: f64,
}

pub fn tone(seconds: f64, freq: f64, rate: u32, channels: usize, bits: u32) -> Vec<i32> {
    let n = (seconds * rate as f64).round() as usize;
    let amp = (1i64 << (bits - 1)) as f64 * 0.25;
    (0..n)
        .flat_map(|i| {
            let v = ((i as f64 * freq * std::f64::consts::TAU / rate as f64).sin() * amp) as i32;
            (0..channels).map(move |c| if c % 2 == 0 { v } else { -v })
        })
        .collect()
}

pub fn make_test_draft(lib: &Library, t: TestDraft) -> Result<i64> {
    ensure!(t.tracks.len() <= 50 && t.tracks.iter().all(|x| x.seconds > 0.0 && x.seconds <= 600.0), "at most 50 tracks of up to 10 minutes");
    let id = lib.create_draft(&NewDraft { kind: t.kind.unwrap_or_else(|| "test".into()), source: t.source, album: t.album, album_artist: t.album_artist, year: t.year, ..Default::default() })?;
    if t.session {
        let dir = draft_dir(id);
        std::fs::create_dir_all(&dir)?;
        let silence = |s: f64| vec![0i32; (s * t.rate as f64).round() as usize * t.channels];
        let mut all: Vec<i32> = Vec::new();
        let mut ranges = Vec::new();
        for tr in &t.tracks {
            all.extend(silence(tr.gap));
            let s = (all.len() / t.channels) as u64;
            all.extend(tone(tr.seconds, tr.freq, t.rate, t.channels, t.bits));
            ranges.push((s, (all.len() / t.channels) as u64));
        }
        all.extend(silence(t.tail));
        let mut w = hearth_core::flacfile::Writer::create(&dir.join("session.flac"), t.rate, t.channels, t.bits, &Default::default(), Some((all.len() / t.channels) as u64))?;
        w.push(&all)?;
        w.finish()?;
        let names: Vec<String> = (1..=ranges.len()).map(|i| format!("{i:03}.flac")).collect();
        let samples = cut(&dir.join("session.flac"), &ranges, &dir, &names)?;
        for (i, tr) in t.tracks.iter().enumerate() {
            lib.add_draft_track(
                id,
                &NewTrack {
                    start_sample: Some(ranges[i].0 as i64),
                    end_sample: Some(ranges[i].1 as i64),
                    number: Some(i as i64 + 1),
                    title: tr.title.clone(),
                    artist: tr.artist.clone(),
                    incomplete: tr.incomplete,
                    file: names[i].clone(),
                    rate: t.rate as i64,
                    channels: t.channels as i64,
                    bits: t.bits as i64,
                    samples: samples[i] as i64,
                    ..Default::default()
                },
            )?;
        }
        lib.set_draft_extra(id, &serde_json::json!({ "session": "session.flac" }))?;
        return Ok(id);
    }
    for (i, tr) in t.tracks.iter().enumerate() {
        let samples = tone(tr.seconds, tr.freq, t.rate, t.channels, t.bits);
        write_track(
            lib,
            id,
            NewTrack { number: Some(i as i64 + 1), title: tr.title.clone(), artist: tr.artist.clone(), incomplete: tr.incomplete, ..Default::default() },
            t.rate,
            t.channels,
            t.bits,
            &samples,
        )?;
    }
    Ok(id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cut_needs_room_for_its_parts_only() {
        let gb = 1u64 << 30;
        // the whole session: its size and a tenth more
        assert!(part_size(gb, 1000, 1000) > gb && part_size(gb, 1000, 1000) < gb + gb / 5);
        // a quarter of it: about a quarter
        let q = part_size(gb, 250, 1000);
        assert!(q > gb / 4 && q < gb / 3, "{q}");
        assert_eq!(part_size(gb, 5, 0), gb, "an empty session's header");
    }

    #[test]
    fn safe_names() {
        assert_eq!(safe_name("AC/DC"), "AC_DC");
        assert_eq!(safe_name("What?: \"Yes\" <no>|*"), "What__ _Yes_ _no___");
        assert_eq!(safe_name("..."), "_");
        assert_eq!(safe_name(".hidden"), "_hidden");
        assert_eq!(safe_name("Trailing. "), "Trailing");
        assert_eq!(safe_name(""), "_");
        assert!(safe_name(&"ä".repeat(100)).len() <= 120);
    }
}
