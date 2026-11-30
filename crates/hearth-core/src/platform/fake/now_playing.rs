//! What a fake media player plays, from `HEARTH_FAKE_NOW_PLAYING=<file.json>` (the format of
//! `tests/fakes/fake_busctl.py`): `{"players": [{"name", "identity", "status", "title",
//! "artist": [..], "album", "length_us", "position_us" or "started_at", "art"}]}`.

use std::path::PathBuf;

use serde_json::Value;

use crate::platform::{NowPlaying, Track};

pub struct FakeNowPlaying(pub PathBuf);

fn track(p: &Value) -> Option<Track> {
    let title = p["title"].as_str().unwrap_or("").trim().to_string();
    if title.is_empty() {
        return None;
    }
    let pos_us = match p["started_at"].as_f64() {
        Some(t) => ((std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0) - t) * 1e6).max(0.0) as u64,
        None => p["position_us"].as_u64().unwrap_or(0),
    };
    let artist: Vec<&str> = p["artist"].as_array().map(|a| a.iter().filter_map(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).collect()).unwrap_or_default();
    Some(Track {
        player: p["identity"].as_str().unwrap_or("").to_string(),
        title,
        artist: artist.join(", "),
        album: p["album"].as_str().unwrap_or("").trim().to_string(),
        duration_ms: p["length_us"].as_u64().filter(|&us| us > 0).map(|us| us / 1000),
        position_ms: Some(pos_us / 1000),
        playing: p["status"].as_str() == Some("Playing"),
        art_url: p["art"].as_str().filter(|s| !s.is_empty()).map(str::to_string),
    })
}

impl NowPlaying for FakeNowPlaying {
    fn now_playing(&self) -> Option<Track> {
        let v: Value = std::fs::read_to_string(&self.0).ok().and_then(|t| serde_json::from_str(&t).ok())?;
        let mut players: Vec<&Value> = v["players"].as_array()?.iter().collect();
        players.sort_by_key(|p| p["name"].as_str().unwrap_or("").to_string());
        let tracks: Vec<Track> = players.into_iter().filter_map(track).collect();
        tracks.iter().find(|t| t.playing).or_else(|| tracks.first()).cloned()
    }

    fn source(&self) -> &'static str {
        "mpris"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn playing_first() {
        let f = std::env::temp_dir().join(format!("hearth-np-{}.json", std::process::id()));
        std::fs::write(
            &f,
            r#"{"players":[{"name":"b","identity":"B","status":"Playing","title":"Song","artist":["X","Y"],"length_us":200000000,"position_us":5000000},{"name":"a","identity":"A","status":"Paused","title":"Old"}]}"#,
        )
        .unwrap();
        let t = FakeNowPlaying(f.clone()).now_playing().unwrap();
        assert_eq!((t.player.as_str(), t.title.as_str(), t.artist.as_str(), t.duration_ms, t.position_ms, t.playing), ("B", "Song", "X, Y", Some(200_000), Some(5_000), true));
        std::fs::write(&f, r#"{"players":[]}"#).unwrap();
        assert!(FakeNowPlaying(f.clone()).now_playing().is_none());
        let _ = std::fs::remove_file(f);
    }
}
