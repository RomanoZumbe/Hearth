//! "Fill from MusicBrainz" in the multi-edit window: search releases by artist and album, then
//! read one release's track list (titles, artists, positions, lengths). Only the search words
//! and the chosen release id are sent; requests are paced like every MusicBrainz lookup.

use anyhow::Result;
use serde::Serialize;
use serde_json::Value;

use crate::metadata::{enc, phrase};

#[derive(Debug, Serialize)]
pub struct Release {
    pub id: String,
    pub title: String,
    pub artist: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub date: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub country: Option<String>,
    pub format: String,
    pub tracks: i64,
}

#[derive(Debug, Serialize)]
pub struct ReleaseTrack {
    pub disc: i64,
    pub number: i64,
    pub title: String,
    pub artist: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub length_ms: Option<i64>,
    /// The MusicBrainz recording id.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub recording: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct ReleaseDetail {
    pub id: String,
    pub title: String,
    pub artist: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub year: Option<i64>,
    pub discs: i64,
    pub tracks: Vec<ReleaseTrack>,
}

fn s(v: &Value) -> String {
    v.as_str().unwrap_or("").to_string()
}

fn credit(v: &Value) -> String {
    v["artist-credit"]
        .as_array()
        .map(|a| a.iter().map(|c| format!("{}{}", s(&c["name"]), s(&c["joinphrase"]))).collect())
        .unwrap_or_default()
}

/// Releases matching artist and album (best first, at most 15).
pub fn search(artist: &str, album: &str) -> Result<Vec<Release>> {
    let mut q = format!("release:{}", phrase(album));
    if !artist.trim().is_empty() && !crate::library::is_placeholder_artist(artist) {
        q.push_str(&format!(" AND artist:{}", phrase(artist)));
    }
    let v = crate::metadata::client().mb(&format!("release/?query={}&fmt=json&limit=15", enc(&q)))?;
    Ok(v["releases"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|r| {
            let media = r["media"].as_array().cloned().unwrap_or_default();
            let mut formats: Vec<String> = media.iter().filter_map(|m| m["format"].as_str().map(str::to_string)).collect();
            formats.dedup();
            let format = match (media.len(), formats.first()) {
                (n, Some(f)) if n > 1 => format!("{n}×{f}"),
                (_, Some(f)) => f.clone(),
                _ => String::new(),
            };
            Some(Release {
                id: r["id"].as_str()?.to_string(),
                title: s(&r["title"]),
                artist: credit(r),
                date: r["date"].as_str().filter(|d| !d.is_empty()).map(str::to_string),
                country: r["country"].as_str().map(str::to_string),
                format,
                tracks: r["track-count"].as_i64().unwrap_or_else(|| media.iter().map(|m| m["track-count"].as_i64().unwrap_or(0)).sum()),
            })
        })
        .collect())
}

/// One release with its track list.
pub fn release(id: &str) -> Result<ReleaseDetail> {
    if id.is_empty() || id.len() > 64 || !id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
        anyhow::bail!("not a MusicBrainz release id");
    }
    let r = crate::metadata::client().mb(&format!("release/{id}?inc=recordings+artist-credits&fmt=json"))?;
    let album_artist = credit(&r);
    let media = r["media"].as_array().cloned().unwrap_or_default();
    let mut tracks = Vec::new();
    for (i, m) in media.iter().enumerate() {
        let disc = m["position"].as_i64().unwrap_or(i as i64 + 1);
        for t in m["tracks"].as_array().into_iter().flatten() {
            let artist = credit(t);
            tracks.push(ReleaseTrack {
                disc,
                number: t["position"].as_i64().or_else(|| t["number"].as_str().and_then(|n| n.parse().ok())).unwrap_or(0),
                title: s(&t["title"]),
                artist: if artist.is_empty() { album_artist.clone() } else { artist },
                length_ms: t["length"].as_i64().or_else(|| t["recording"]["length"].as_i64()),
                recording: t["recording"]["id"].as_str().map(str::to_string),
            });
        }
    }
    Ok(ReleaseDetail {
        id: id.to_string(),
        title: s(&r["title"]),
        artist: album_artist,
        year: r["date"].as_str().and_then(|d| d.get(..4)).and_then(|y| y.parse().ok()),
        discs: media.len() as i64,
        tracks,
    })
}
