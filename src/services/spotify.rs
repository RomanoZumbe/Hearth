//! Spotify catalog via the Web API with client credentials.
//!
//! Development-mode apps (2026) get at most 10 search results per page; artist pages page
//! through albums 10 at a time.

use anyhow::{bail, Result};
use serde_json::Value;

use super::{enc, http, user_agent, year_of, Credentials, Provider, SAlbum, SArtist, STrack, SearchResult, TokenCache};

const SVC: &str = "spotify";

pub struct Spotify {
    creds: Credentials,
    auth_url: String,
    api_url: String,
    tokens: TokenCache,
}

fn image(images: &Value, want: u64) -> Option<String> {
    let arr = images.as_array()?;
    let mut best: Option<(u64, &str)> = None;
    for i in arr {
        let (Some(url), w) = (i["url"].as_str(), i["width"].as_u64().unwrap_or(0)) else { continue };
        let score = if w >= want { w - want } else { (want - w) * 2 };
        if best.is_none_or(|(s, _)| score < s) {
            best = Some((score, url));
        }
    }
    best.map(|(_, u)| u.to_string())
}

fn artists_joined(v: &Value) -> String {
    v["artists"].as_array().into_iter().flatten().filter_map(|a| a["name"].as_str()).collect::<Vec<_>>().join(", ")
}

pub fn album_from(a: &Value) -> SAlbum {
    SAlbum {
        service: SVC.into(),
        id: a["id"].as_str().unwrap_or_default().to_string(),
        title: a["name"].as_str().unwrap_or_default().to_string(),
        artist: artists_joined(a),
        artist_id: a["artists"][0]["id"].as_str().map(str::to_string),
        year: year_of(a["release_date"].as_str()),
        cover: image(&a["images"], 640),
        track_count: a["total_tracks"].as_u64().map(|n| n as u32),
        duration_ms: None,
        kind: a["album_type"].as_str().map(str::to_string),
    }
}

impl Spotify {
    pub fn new(creds: Credentials) -> Self {
        Self {
            creds,
            auth_url: std::env::var("HEARTH_SPOTIFY_AUTH").unwrap_or_else(|_| "https://accounts.spotify.com/api/token".into()),
            api_url: std::env::var("HEARTH_SPOTIFY_API").unwrap_or_else(|_| "https://api.spotify.com/v1".into()),
            tokens: TokenCache::new(),
        }
    }

    fn get(&self, path_query: &str) -> Result<Value> {
        let url = if path_query.starts_with("http") { path_query.to_string() } else { format!("{}{path_query}", self.api_url) };
        for attempt in 0..2 {
            let token = self.tokens.get(&self.auth_url, &self.creds, attempt > 0)?;
            let mut res = http()
                .get(&url)
                .header("Authorization", format!("Bearer {token}"))
                .header("User-Agent", user_agent())
                .call()?;
            let status = res.status().as_u16();
            let body = res.body_mut().read_to_string().unwrap_or_default();
            match status {
                200 => return Ok(serde_json::from_str(&body)?),
                401 if attempt == 0 => continue,
                404 => bail!("not found on Spotify"),
                429 => bail!("Spotify rate limit reached; try again in a moment"),
                s => {
                    let v: Value = serde_json::from_str(&body).unwrap_or_default();
                    let msg = v["error"]["message"].as_str().unwrap_or("").to_string();
                    bail!("Spotify HTTP {s}{}", if msg.is_empty() { String::new() } else { format!(": {msg}") });
                }
            }
        }
        bail!("Spotify authorization failed")
    }

    fn market(&self) -> String {
        format!("market={}", self.creds.country)
    }
}

impl Provider for Spotify {
    fn search(&self, query: &str) -> Result<SearchResult> {
        let v = self.get(&format!("/search?q={}&type=album,artist,track&limit=10&{}", enc(query), self.market()))?;
        let albums = v["albums"]["items"].as_array().into_iter().flatten().filter(|a| !a.is_null()).map(album_from).collect();
        let artists = v["artists"]["items"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|a| !a.is_null())
            .map(|a| SArtist {
                service: SVC.into(),
                id: a["id"].as_str().unwrap_or_default().to_string(),
                name: a["name"].as_str().unwrap_or_default().to_string(),
                image: image(&a["images"], 480),
            })
            .collect();
        let tracks = v["tracks"]["items"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|t| !t.is_null())
            .map(|t| STrack {
                service: SVC.into(),
                id: t["id"].as_str().unwrap_or_default().to_string(),
                title: t["name"].as_str().unwrap_or_default().to_string(),
                artist: artists_joined(t),
                album: t["album"]["name"].as_str().unwrap_or_default().to_string(),
                album_id: t["album"]["id"].as_str().map(str::to_string),
                track_no: t["track_number"].as_u64().map(|n| n as u32),
                disc_no: t["disc_number"].as_u64().map(|n| n as u32),
                duration_ms: t["duration_ms"].as_u64().unwrap_or(0),
                cover: image(&t["album"]["images"], 300),
            })
            .collect();
        Ok(SearchResult { albums, artists, tracks })
    }

    fn album(&self, id: &str) -> Result<(SAlbum, Vec<STrack>)> {
        let a = self.get(&format!("/albums/{}?{}", enc(id), self.market()))?;
        let mut album = album_from(&a);
        let mut tracks = Vec::new();
        let mut page = a["tracks"].clone();
        for _ in 0..10 {
            for t in page["items"].as_array().into_iter().flatten() {
                tracks.push(STrack {
                    service: SVC.into(),
                    id: t["id"].as_str().unwrap_or_default().to_string(),
                    title: t["name"].as_str().unwrap_or_default().to_string(),
                    artist: artists_joined(t),
                    album: album.title.clone(),
                    album_id: Some(album.id.clone()),
                    track_no: t["track_number"].as_u64().map(|n| n as u32),
                    disc_no: t["disc_number"].as_u64().map(|n| n as u32),
                    duration_ms: t["duration_ms"].as_u64().unwrap_or(0),
                    cover: album.cover.clone(),
                });
            }
            match page["next"].as_str() {
                Some(next) => page = self.get(next)?,
                None => break,
            }
        }
        album.duration_ms = Some(tracks.iter().map(|t| t.duration_ms).sum());
        Ok((album, tracks))
    }

    fn artist(&self, id: &str) -> Result<(SArtist, Vec<SAlbum>)> {
        let a = self.get(&format!("/artists/{}", enc(id)))?;
        let artist = SArtist {
            service: SVC.into(),
            id: id.to_string(),
            name: a["name"].as_str().unwrap_or_default().to_string(),
            image: image(&a["images"], 480),
        };
        let mut albums = Vec::new();
        let mut page = self.get(&format!("/artists/{}/albums?include_groups=album,single,compilation&limit=10&{}", enc(id), self.market()))?;
        for _ in 0..6 {
            albums.extend(page["items"].as_array().into_iter().flatten().filter(|a| !a.is_null()).map(album_from));
            match page["next"].as_str() {
                Some(next) => page = self.get(next)?,
                None => break,
            }
        }
        Ok((artist, albums))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_album() {
        let v: Value = serde_json::from_str(r#"{"id": "abc", "name": "Origin of Symmetry", "album_type": "album",
            "release_date": "2001-06-18", "total_tracks": 11,
            "artists": [{"id": "m", "name": "Muse"}],
            "images": [{"url": "https://i/640", "width": 640}, {"url": "https://i/300", "width": 300}, {"url": "https://i/64", "width": 64}]}"#).unwrap();
        let a = album_from(&v);
        assert_eq!((a.title.as_str(), a.artist.as_str(), a.year, a.track_count), ("Origin of Symmetry", "Muse", Some(2001), Some(11)));
        assert_eq!(a.cover.as_deref(), Some("https://i/640"));
        assert_eq!(a.artist_id.as_deref(), Some("m"));
    }
}
