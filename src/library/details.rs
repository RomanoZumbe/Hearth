//! Detail views: everything known locally about an album or a track (files, formats, tags),
//! plus a small cache for information fetched online (see `crate::info`).

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use anyhow::Result;
use lofty::prelude::*;
use lofty::tag::{ItemKey, ItemValue};
use rusqlite::{params, OptionalExtension};
use serde::Serialize;
use serde_json::Value;

use super::{art_key, now_secs, Library};

#[derive(Debug, Serialize)]
pub struct AlbumDetails {
    pub folder: Option<String>,
    pub files: usize,
    pub total_size: u64,
    pub duration_ms: i64,
    pub codecs: Vec<String>,
    pub sample_rates: Vec<i64>,
    pub bit_depths: Vec<i64>,
    pub channels: Vec<i64>,
    /// Average bitrate over all files (kbit/s).
    pub avg_bitrate_kbps: Option<u64>,
    pub genres: Vec<String>,
    /// "folder", "embedded", "online" or none.
    pub art_source: Option<String>,
    pub art_detail: Option<String>,
    pub replaygain: Option<ReplayGain>,
    pub discs: i64,
}

#[derive(Debug, Serialize, Default)]
pub struct ReplayGain {
    pub album_gain: Option<String>,
    pub album_peak: Option<String>,
    pub track_gain: Option<String>,
    pub track_peak: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct TrackDetails {
    pub path: String,
    pub file_name: String,
    pub size: u64,
    pub modified: i64,
    pub codec: Option<String>,
    pub sample_rate: Option<u32>,
    pub bit_depth: Option<u8>,
    pub channels: Option<u8>,
    pub duration_ms: u64,
    pub audio_bitrate_kbps: Option<u32>,
    pub overall_bitrate_kbps: Option<u32>,
    pub replaygain: ReplayGain,
    /// All text tags, in file order: (name, value).
    pub tags: Vec<(String, String)>,
    pub pictures: usize,
}

/// Directory shared by all paths (the album folder, or the common parent of a multi-disc set).
fn common_dir(paths: &[PathBuf]) -> Option<PathBuf> {
    let mut it = paths.iter().filter_map(|p| p.parent());
    let mut common: PathBuf = it.next()?.to_path_buf();
    for p in it {
        while !p.starts_with(&common) {
            if !common.pop() {
                return None;
            }
        }
    }
    Some(common)
}

/// "TrackTitle" → "Track title" (lofty's generic tag view holds known keys only).
fn key_name(k: &ItemKey) -> String {
    let raw = format!("{k:?}");
    let mut out = String::new();
    for (i, ch) in raw.chars().enumerate() {
        if ch.is_uppercase() && i > 0 {
            out.push(' ');
            out.extend(ch.to_lowercase());
        } else {
            out.push(ch);
        }
    }
    out
}

fn replaygain(tag: Option<&lofty::tag::Tag>) -> ReplayGain {
    let get = |k: ItemKey| tag.and_then(|t| t.get_string(k)).map(str::trim).filter(|s| !s.is_empty()).map(String::from);
    ReplayGain {
        album_gain: get(ItemKey::ReplayGainAlbumGain),
        album_peak: get(ItemKey::ReplayGainAlbumPeak),
        track_gain: get(ItemKey::ReplayGainTrackGain),
        track_peak: get(ItemKey::ReplayGainTrackPeak),
    }
}

impl Library {
    pub fn album_details(&self, album_id: i64) -> Result<Option<AlbumDetails>> {
        let rows: Vec<(String, u64, i64, Option<i64>, Option<i64>, Option<i64>, Option<String>, Option<String>, Option<i64>, bool)> = {
            let c = self.conn.lock();
            let mut st = c.prepare(
                "SELECT path, size, duration_ms, sample_rate, bit_depth, channels, codec, genre, disc_no, embedded_art
                 FROM tracks WHERE album_id = ?1 ORDER BY disc_no, track_no",
            )?;
            let rows = st
                .query_map([album_id], |r| {
                    Ok((r.get(0)?, r.get::<_, i64>(1)? as u64, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?, r.get(8)?, r.get(9)?))
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            rows
        };
        if rows.is_empty() {
            return Ok(None);
        }
        let (art_path, artist, title): (Option<String>, String, String) = {
            let c = self.conn.lock();
            c.query_row(
                "SELECT al.art_path, ar.name, al.title FROM albums al JOIN artists ar ON ar.id = al.artist_id WHERE al.id = ?1",
                [album_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )?
        };
        let paths: Vec<PathBuf> = rows.iter().map(|r| PathBuf::from(&r.0)).collect();
        let total_size: u64 = rows.iter().map(|r| r.1).sum();
        let duration_ms: i64 = rows.iter().map(|r| r.2).sum();
        let set_i = |f: fn(&(String, u64, i64, Option<i64>, Option<i64>, Option<i64>, Option<String>, Option<String>, Option<i64>, bool)) -> Option<i64>| {
            rows.iter().filter_map(f).collect::<BTreeSet<_>>().into_iter().collect::<Vec<_>>()
        };
        let codecs: Vec<String> = rows.iter().filter_map(|r| r.6.clone()).collect::<BTreeSet<_>>().into_iter().collect();
        let genres: Vec<String> = rows.iter().filter_map(|r| r.7.clone()).collect::<BTreeSet<_>>().into_iter().collect();
        let discs = rows.iter().filter_map(|r| r.8).max().unwrap_or(1).max(1);
        let embedded = rows.iter().find(|r| r.9).map(|r| r.0.clone());
        let (art_source, art_detail) = if let Some(p) = art_path.filter(|p| Path::new(p).exists()) {
            (Some("folder".to_string()), Path::new(&p).file_name().map(|n| n.to_string_lossy().into_owned()))
        } else if let Some(p) = embedded {
            (Some("embedded".to_string()), Path::new(&p).file_name().map(|n| n.to_string_lossy().into_owned()))
        } else {
            let c = self.conn.lock();
            let src: Option<Option<String>> = c
                .query_row(
                    "SELECT source FROM remote_art WHERE kind = 'album' AND key = ?1 AND status = 'ok'",
                    [art_key(&[&artist, &title])],
                    |r| r.get(0),
                )
                .optional()?;
            match src {
                Some(s) => (Some("online".to_string()), s),
                None => (None, None),
            }
        };
        let replaygain = lofty::read_from_path(&paths[0])
            .ok()
            .map(|tf| replaygain(tf.primary_tag().or_else(|| tf.first_tag())))
            .filter(|rg| rg.album_gain.is_some() || rg.track_gain.is_some());
        Ok(Some(AlbumDetails {
            folder: common_dir(&paths).map(|p| p.to_string_lossy().into_owned()),
            files: rows.len(),
            total_size,
            duration_ms,
            codecs,
            sample_rates: set_i(|r| r.3),
            bit_depths: set_i(|r| r.4),
            channels: set_i(|r| r.5),
            avg_bitrate_kbps: (duration_ms > 0).then(|| total_size * 8 / duration_ms as u64),
            genres,
            art_source,
            art_detail,
            replaygain,
            discs,
        }))
    }

    pub fn track_details(&self, track_id: i64) -> Result<Option<TrackDetails>> {
        let row: Option<(String, u64, i64)> = {
            let c = self.conn.lock();
            c.query_row("SELECT path, size, mtime FROM tracks WHERE id = ?1", [track_id], |r| Ok((r.get(0)?, r.get::<_, i64>(1)? as u64, r.get(2)?)))
                .optional()?
        };
        let Some((path, size, mtime)) = row else { return Ok(None) };
        let p = Path::new(&path);
        let file_name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let mut d = TrackDetails {
            path: path.clone(),
            file_name,
            size,
            modified: mtime,
            codec: None,
            sample_rate: None,
            bit_depth: None,
            channels: None,
            duration_ms: 0,
            audio_bitrate_kbps: None,
            overall_bitrate_kbps: None,
            replaygain: ReplayGain::default(),
            tags: Vec::new(),
            pictures: 0,
        };
        // The file may be gone or unreadable; the database facts are still worth showing.
        if let Ok(tf) = lofty::read_from_path(p) {
            let props = tf.properties();
            d.codec = Some(format!("{:?}", tf.file_type()));
            d.sample_rate = props.sample_rate();
            d.bit_depth = props.bit_depth();
            d.channels = props.channels();
            d.duration_ms = props.duration().as_millis() as u64;
            d.audio_bitrate_kbps = props.audio_bitrate();
            d.overall_bitrate_kbps = props.overall_bitrate();
            let tag = tf.primary_tag().or_else(|| tf.first_tag());
            d.replaygain = replaygain(tag);
            d.pictures = tf.tags().iter().map(|t| t.pictures().len()).sum();
            if let Some(t) = tag {
                for item in t.items() {
                    if let ItemValue::Text(v) | ItemValue::Locator(v) = item.value() {
                        let v = v.trim();
                        if !v.is_empty() && v.len() <= 2000 {
                            d.tags.push((key_name(&item.key()), v.to_string()));
                        }
                    }
                }
            }
        }
        Ok(Some(d))
    }

    pub fn artist_name(&self, artist_id: i64) -> Result<Option<String>> {
        let c = self.conn.lock();
        Ok(c.query_row("SELECT name FROM artists WHERE id = ?1", [artist_id], |r| r.get(0)).optional()?)
    }

    // ---------- cache for online info ----------

    /// Cached online info if younger than `max_age_secs`.
    pub fn cached_info(&self, kind: &str, key: &str, max_age_secs: i64) -> Option<Value> {
        let c = self.conn.lock();
        let (data, at): (String, i64) = c
            .query_row("SELECT data, fetched_at FROM remote_info WHERE kind = ?1 AND key = ?2", params![kind, key], |r| Ok((r.get(0)?, r.get(1)?)))
            .ok()?;
        (now_secs() - at <= max_age_secs).then(|| serde_json::from_str(&data).ok()).flatten()
    }

    pub fn store_info(&self, kind: &str, key: &str, data: &Value) -> Result<()> {
        self.conn.lock().execute(
            "INSERT INTO remote_info(kind, key, data, fetched_at) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(kind, key) DO UPDATE SET data = excluded.data, fetched_at = excluded.fetched_at",
            params![kind, key, data.to_string(), now_secs()],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn common_folder() {
        let p = |s: &str| PathBuf::from(s);
        assert_eq!(common_dir(&[p("/m/A/Album/01.flac"), p("/m/A/Album/02.flac")]), Some(p("/m/A/Album")));
        assert_eq!(common_dir(&[p("/m/A/Album/CD1/01.flac"), p("/m/A/Album/CD2/01.flac")]), Some(p("/m/A/Album")));
        assert_eq!(key_name(&ItemKey::TrackTitle), "Track title");
        assert_eq!(key_name(&ItemKey::ReplayGainAlbumGain), "Replay gain album gain");
    }
}
