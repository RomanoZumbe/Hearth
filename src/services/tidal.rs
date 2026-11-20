//! TIDAL catalog via the official JSON:API (`openapi.tidal.com/v2`) with client credentials.

use std::collections::HashMap;

use anyhow::{bail, Result};
use serde_json::Value;

use super::{enc, http, user_agent, year_of, Credentials, Provider, SAlbum, SArtist, STrack, SearchResult, TokenCache};

const SVC: &str = "tidal";

pub struct Tidal {
    creds: Credentials,
    auth_url: String,
    api_url: String,
    tokens: TokenCache,
}

/// ISO 8601 duration ("PT1H2M3S", "PT46M17.5S") → milliseconds.
pub fn iso_duration_ms(s: &str) -> u64 {
    let Some(rest) = s.strip_prefix("PT").or_else(|| s.strip_prefix("P")) else { return 0 };
    let mut total = 0f64;
    let mut num = String::new();
    for ch in rest.chars() {
        match ch {
            '0'..='9' | '.' => num.push(ch),
            'H' | 'M' | 'S' | 'D' | 'T' => {
                let v: f64 = num.parse().unwrap_or(0.0);
                total += match ch {
                    'D' => v * 86_400.0,
                    'H' => v * 3_600.0,
                    'M' => v * 60.0,
                    'S' => v,
                    _ => 0.0,
                };
                num.clear();
            }
            _ => {}
        }
    }
    (total * 1000.0).round() as u64
}

/// Index of a JSON:API `included` array by (type, id).
struct Included<'a>(HashMap<(String, String), &'a Value>);

impl<'a> Included<'a> {
    fn new(doc: &'a Value) -> Self {
        let mut m = HashMap::new();
        for r in doc["included"].as_array().into_iter().flatten() {
            if let (Some(t), Some(id)) = (r["type"].as_str(), r["id"].as_str()) {
                m.insert((t.to_string(), id.to_string()), r);
            }
        }
        // Primary data is also addressable.
        let data = &doc["data"];
        for r in data.as_array().map(|a| a.iter().collect::<Vec<_>>()).unwrap_or_else(|| vec![data]) {
            if let (Some(t), Some(id)) = (r["type"].as_str(), r["id"].as_str()) {
                m.insert((t.to_string(), id.to_string()), r);
            }
        }
        Self(m)
    }
    fn get(&self, t: &str, id: &str) -> Option<&'a Value> {
        self.0.get(&(t.to_string(), id.to_string())).copied()
    }
    /// Resources a relationship points to, in order.
    fn rel(&self, res: &Value, name: &str) -> Vec<&'a Value> {
        rel_ids(res, name).iter().filter_map(|(t, id)| self.get(t, id)).collect()
    }
}

fn rel_ids(res: &Value, name: &str) -> Vec<(String, String)> {
    res["relationships"][name]["data"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|r| Some((r["type"].as_str()?.to_string(), r["id"].as_str()?.to_string())))
        .collect()
}

/// Pick an artwork file around `want` px wide.
fn artwork_url(art: &Value, want: u64) -> Option<String> {
    let files = art["attributes"]["files"].as_array()?;
    let mut best: Option<(u64, &str)> = None;
    for f in files {
        let (Some(href), w) = (f["href"].as_str(), f["meta"]["width"].as_u64().unwrap_or(0)) else { continue };
        let score = if w >= want { w - want } else { (want - w) * 2 };
        if best.is_none_or(|(s, _)| score < s) {
            best = Some((score, href));
        }
    }
    best.map(|(_, h)| h.to_string())
}

impl Tidal {
    pub fn new(creds: Credentials) -> Self {
        Self {
            creds,
            auth_url: std::env::var("HEARTH_TIDAL_AUTH").unwrap_or_else(|_| "https://auth.tidal.com/v1/oauth2/token".into()),
            api_url: std::env::var("HEARTH_TIDAL_API").unwrap_or_else(|_| "https://openapi.tidal.com/v2".into()),
            tokens: TokenCache::new(),
        }
    }

    fn get(&self, path_query: &str) -> Result<Value> {
        let sep = if path_query.contains('?') { '&' } else { '?' };
        let url = format!("{}{path_query}{sep}countryCode={}", self.api_url, self.creds.country);
        for attempt in 0..2 {
            let token = self.tokens.get(&self.auth_url, &self.creds, attempt > 0)?;
            let mut res = http()
                .get(&url)
                .header("Authorization", format!("Bearer {token}"))
                .header("Accept", "application/vnd.api+json")
                .header("User-Agent", user_agent())
                .call()?;
            let status = res.status().as_u16();
            let body = res.body_mut().read_to_string().unwrap_or_default();
            match status {
                200 => return Ok(serde_json::from_str(&body)?),
                401 if attempt == 0 => continue, // token expired early: refresh once
                404 => bail!("not found on TIDAL"),
                429 => bail!("TIDAL rate limit reached; try again in a moment"),
                s => {
                    let v: Value = serde_json::from_str(&body).unwrap_or_default();
                    let detail = v["errors"][0]["detail"].as_str().unwrap_or("").to_string();
                    bail!("TIDAL HTTP {s}{}", if detail.is_empty() { String::new() } else { format!(": {detail}") });
                }
            }
        }
        bail!("TIDAL authorization failed")
    }

    fn ids_query(ids: &[String]) -> String {
        ids.iter().map(|id| format!("filter%5Bid%5D={}", enc(id))).collect::<Vec<_>>().join("&")
    }

    /// Album details (artist, cover, year) for up to 20 ids per request.
    fn albums_batch(&self, ids: &[String]) -> Result<HashMap<String, SAlbum>> {
        let mut out = HashMap::new();
        for chunk in ids.chunks(20) {
            let doc = self.get(&format!("/albums?{}&include=artists&include=coverArt", Self::ids_query(chunk)))?;
            let inc = Included::new(&doc);
            for a in doc["data"].as_array().into_iter().flatten() {
                let album = self.album_from(a, &inc);
                out.insert(album.id.clone(), album);
            }
        }
        Ok(out)
    }

    fn album_from(&self, a: &Value, inc: &Included<'_>) -> SAlbum {
        let at = &a["attributes"];
        let artists = inc.rel(a, "artists");
        let artist_ids = rel_ids(a, "artists");
        SAlbum {
            service: SVC.into(),
            id: a["id"].as_str().unwrap_or_default().to_string(),
            title: [at["title"].as_str().unwrap_or(""), at["version"].as_str().unwrap_or("")]
                .iter()
                .filter(|s| !s.is_empty())
                .cloned()
                .collect::<Vec<_>>()
                .join(" – "),
            artist: artists
                .iter()
                .filter_map(|r| r["attributes"]["name"].as_str())
                .collect::<Vec<_>>()
                .join(", "),
            artist_id: artist_ids.first().map(|(_, id)| id.clone()),
            year: year_of(at["releaseDate"].as_str()),
            cover: inc.rel(a, "coverArt").first().and_then(|art| artwork_url(art, 640)),
            track_count: at["numberOfItems"].as_u64().map(|n| n as u32),
            duration_ms: at["duration"].as_str().map(iso_duration_ms),
            kind: at["albumType"].as_str().map(|s| s.to_lowercase()),
        }
    }

    fn artists_batch(&self, ids: &[String]) -> Result<Vec<SArtist>> {
        let mut out = Vec::new();
        for chunk in ids.chunks(20) {
            let doc = self.get(&format!("/artists?{}&include=profileArt", Self::ids_query(chunk)))?;
            let inc = Included::new(&doc);
            let mut by_id: HashMap<String, SArtist> = HashMap::new();
            for a in doc["data"].as_array().into_iter().flatten() {
                let id = a["id"].as_str().unwrap_or_default().to_string();
                by_id.insert(
                    id.clone(),
                    SArtist {
                        service: SVC.into(),
                        id,
                        name: a["attributes"]["name"].as_str().unwrap_or_default().to_string(),
                        image: inc.rel(a, "profileArt").first().and_then(|art| artwork_url(art, 480)),
                    },
                );
            }
            // keep the requested order
            out.extend(chunk.iter().filter_map(|id| by_id.remove(id)));
        }
        Ok(out)
    }
}

impl Provider for Tidal {
    fn search(&self, query: &str) -> Result<SearchResult> {
        let doc = self.get(&format!(
            "/searchResults?filter%5Bquery%5D={}&explicitFilter=include&include=albums&include=artists&include=tracks",
            enc(query)
        ))?;
        let data = if doc["data"].is_array() { doc["data"][0].clone() } else { doc["data"].clone() };
        let album_ids: Vec<String> = rel_ids(&data, "albums").into_iter().map(|(_, id)| id).take(12).collect();
        let artist_ids: Vec<String> = rel_ids(&data, "artists").into_iter().map(|(_, id)| id).take(12).collect();
        let track_ids: Vec<String> = rel_ids(&data, "tracks").into_iter().map(|(_, id)| id).take(15).collect();

        // Track details: title, duration, album and artist names.
        let mut tracks = Vec::new();
        let mut track_album_ids = Vec::new();
        if !track_ids.is_empty() {
            let tdoc = self.get(&format!("/tracks?{}&include=albums&include=artists", Self::ids_query(&track_ids)))?;
            let inc = Included::new(&tdoc);
            let mut by_id = HashMap::new();
            for t in tdoc["data"].as_array().into_iter().flatten() {
                let album_id = rel_ids(t, "albums").first().map(|(_, id)| id.clone());
                if let Some(a) = &album_id {
                    track_album_ids.push(a.clone());
                }
                let id = t["id"].as_str().unwrap_or_default().to_string();
                by_id.insert(
                    id.clone(),
                    STrack {
                        service: SVC.into(),
                        id,
                        title: t["attributes"]["title"].as_str().unwrap_or_default().to_string(),
                        artist: inc.rel(t, "artists").iter().filter_map(|r| r["attributes"]["name"].as_str()).collect::<Vec<_>>().join(", "),
                        album: inc.rel(t, "albums").first().and_then(|a| a["attributes"]["title"].as_str()).unwrap_or("").to_string(),
                        album_id,
                        duration_ms: t["attributes"]["duration"].as_str().map(iso_duration_ms).unwrap_or(0),
                        ..Default::default()
                    },
                );
            }
            tracks = track_ids.iter().filter_map(|id| by_id.remove(id)).collect();
        }

        let mut want: Vec<String> = album_ids.clone();
        for a in &track_album_ids {
            if !want.contains(a) && want.len() < 40 {
                want.push(a.clone());
            }
        }
        let albums_map = if want.is_empty() { HashMap::new() } else { self.albums_batch(&want)? };
        for t in &mut tracks {
            if let Some(a) = t.album_id.as_ref().and_then(|id| albums_map.get(id)) {
                t.cover = a.cover.clone();
            }
        }
        let albums = album_ids.iter().filter_map(|id| albums_map.get(id).cloned()).collect();
        let artists = if artist_ids.is_empty() { Vec::new() } else { self.artists_batch(&artist_ids)? };
        Ok(SearchResult { albums, artists, tracks })
    }

    fn album(&self, id: &str) -> Result<(SAlbum, Vec<STrack>)> {
        let doc = self.get(&format!("/albums/{}?include=artists&include=coverArt&include=items", enc(id)))?;
        let inc = Included::new(&doc);
        let a = &doc["data"];
        let album = self.album_from(a, &inc);
        let mut tracks = Vec::new();
        let mut push_items = |items: &Value, inc: &Included<'_>| {
            for it in items.as_array().into_iter().flatten() {
                let (Some(t), Some(tid)) = (it["type"].as_str(), it["id"].as_str()) else { continue };
                if t != "tracks" {
                    continue; // videos
                }
                let res = inc.get(t, tid);
                let at = res.map(|r| &r["attributes"]);
                tracks.push(STrack {
                    service: SVC.into(),
                    id: tid.to_string(),
                    title: at.and_then(|a| a["title"].as_str()).unwrap_or("").to_string(),
                    artist: album.artist.clone(),
                    album: album.title.clone(),
                    album_id: Some(album.id.clone()),
                    track_no: it["meta"]["trackNumber"].as_u64().map(|n| n as u32),
                    disc_no: it["meta"]["volumeNumber"].as_u64().map(|n| n as u32),
                    duration_ms: at.and_then(|a| a["duration"].as_str()).map(iso_duration_ms).unwrap_or(0),
                    cover: album.cover.clone(),
                });
            }
        };
        push_items(&a["relationships"]["items"]["data"], &inc);
        // Long albums are paginated.
        let mut next = a["relationships"]["items"]["links"]["next"].as_str().map(str::to_string);
        let mut pages = 0;
        while let Some(n) = next.take() {
            pages += 1;
            if pages > 10 {
                break;
            }
            let path = n.strip_prefix(&self.api_url).unwrap_or(&n).to_string();
            let path = if path.contains("include=") { path } else { format!("{path}&include=items") };
            let page = self.get(&path)?;
            let pinc = Included::new(&page);
            push_items(&page["data"], &pinc);
            next = page["links"]["next"].as_str().map(str::to_string);
        }
        Ok((album, tracks))
    }

    fn artist(&self, id: &str) -> Result<(SArtist, Vec<SAlbum>)> {
        let doc = self.get(&format!("/artists/{}?include=albums&include=profileArt", enc(id)))?;
        let inc = Included::new(&doc);
        let a = &doc["data"];
        let artist = SArtist {
            service: SVC.into(),
            id: id.to_string(),
            name: a["attributes"]["name"].as_str().unwrap_or_default().to_string(),
            image: inc.rel(a, "profileArt").first().and_then(|art| artwork_url(art, 480)),
        };
        let mut ids: Vec<String> = rel_ids(a, "albums").into_iter().map(|(_, id)| id).collect();
        let mut next = a["relationships"]["albums"]["links"]["next"].as_str().map(str::to_string);
        let mut pages = 0;
        while let (Some(n), true) = (next.take(), pages < 4) {
            pages += 1;
            let path = n.strip_prefix(&self.api_url).unwrap_or(&n).to_string();
            let page = self.get(&path)?;
            ids.extend(page["data"].as_array().into_iter().flatten().filter_map(|r| r["id"].as_str().map(str::to_string)));
            next = page["links"]["next"].as_str().map(str::to_string);
        }
        ids.dedup();
        let map = self.albums_batch(&ids)?;
        let mut albums: Vec<SAlbum> = ids.iter().filter_map(|id| map.get(id).cloned()).collect();
        albums.sort_by(|x, y| y.year.cmp(&x.year));
        Ok((artist, albums))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations() {
        assert_eq!(iso_duration_ms("PT46M17S"), 2_777_000);
        assert_eq!(iso_duration_ms("PT1H2M3S"), 3_723_000);
        assert_eq!(iso_duration_ms("PT3M20.5S"), 200_500);
        assert_eq!(iso_duration_ms("garbage"), 0);
    }

    #[test]
    fn jsonapi_album() {
        let doc: Value = serde_json::from_str(r#"{
          "data": {"id": "1", "type": "albums",
            "attributes": {"title": "Abraxas", "releaseDate": "1970-09-23", "numberOfItems": 9, "duration": "PT37M", "albumType": "ALBUM"},
            "relationships": {"artists": {"data": [{"id": "7", "type": "artists"}]},
                              "coverArt": {"data": [{"id": "c", "type": "artworks"}]},
                              "items": {"data": [{"id": "t1", "type": "tracks", "meta": {"trackNumber": 1, "volumeNumber": 1}}]}}},
          "included": [
            {"id": "7", "type": "artists", "attributes": {"name": "Santana"}},
            {"id": "c", "type": "artworks", "attributes": {"files": [
               {"href": "https://img/160.jpg", "meta": {"width": 160, "height": 160}},
               {"href": "https://img/640.jpg", "meta": {"width": 640, "height": 640}},
               {"href": "https://img/1280.jpg", "meta": {"width": 1280, "height": 1280}}]}},
            {"id": "t1", "type": "tracks", "attributes": {"title": "Singing Winds, Crying Beasts", "duration": "PT4M48S"}}
          ]}"#).unwrap();
        let t = Tidal::new(Credentials { client_id: "x".into(), client_secret: "y".into(), country: "DE".into() });
        let inc = Included::new(&doc);
        let a = t.album_from(&doc["data"], &inc);
        assert_eq!(a.title, "Abraxas");
        assert_eq!(a.artist, "Santana");
        assert_eq!(a.artist_id.as_deref(), Some("7"));
        assert_eq!(a.year, Some(1970));
        assert_eq!(a.cover.as_deref(), Some("https://img/640.jpg"));
        assert_eq!(a.track_count, Some(9));
        assert_eq!(a.kind.as_deref(), Some("album"));
        assert_eq!(inc.rel(&doc["data"], "items").len(), 1);
    }
}
