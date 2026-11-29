//! Online cover search for the "Change cover" dialog: Cover Art Archive (through MusicBrainz
//! release groups), iTunes, Deezer and Discogs (with the user's own token). Only the artist and
//! album words are sent. Results are kept on the server for a while and addressed by a token
//! and a number, so clients never make the server fetch an address of their choosing; their
//! thumbnails come through the server too.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow, bail};
use serde::Serialize;
use serde_json::Value;

use crate::metadata::{enc, phrase};

pub const SOURCES: [(&str, &str); 4] = [("caa", "Cover Art Archive"), ("itunes", "iTunes"), ("deezer", "Deezer"), ("discogs", "Discogs")];
const KEEP: Duration = Duration::from_secs(30 * 60);
const PER_SOURCE: usize = 16;

/// One search result.
#[derive(Debug, Clone, Serialize)]
pub struct Candidate {
    pub source: &'static str,
    pub title: String,
    pub artist: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub year: Option<String>,
    /// "up to 1200 px", "1000 px" …
    pub size: String,
    #[serde(skip)]
    pub thumb: String,
    #[serde(skip)]
    pub full: String,
}

#[derive(Debug, Serialize)]
pub struct SourceError {
    pub source: &'static str,
    pub error: String,
}

#[derive(Debug, Serialize)]
pub struct SearchResult {
    pub token: String,
    pub results: Vec<Candidate>,
    pub errors: Vec<SourceError>,
}

static CACHE: parking_lot::Mutex<Option<HashMap<String, (Instant, Vec<Candidate>)>>> = parking_lot::Mutex::new(None);
static SEQ: AtomicU64 = AtomicU64::new(1);

fn base(var: &str, default: &str) -> String {
    std::env::var(var).ok().filter(|v| !v.is_empty()).unwrap_or_else(|| default.to_string()).trim_end_matches('/').to_string()
}

fn agent() -> &'static ureq::Agent {
    static AGENT: std::sync::OnceLock<ureq::Agent> = std::sync::OnceLock::new();
    AGENT.get_or_init(|| ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(10))).http_status_as_error(false).build().into())
}

fn get_json(url: &str, auth: Option<&str>) -> Result<Value> {
    let mut req = agent().get(url).header("User-Agent", &crate::metadata::user_agent()).header("Accept", "application/json");
    if let Some(a) = auth {
        req = req.header("Authorization", a);
    }
    let mut res = req.call()?;
    match res.status().as_u16() {
        200 => Ok(serde_json::from_str(&res.body_mut().with_config().limit(4 << 20).read_to_string()?)?),
        401 | 403 => bail!("not allowed (HTTP {}); check the token", res.status().as_u16()),
        s => bail!("HTTP {s}"),
    }
}

/// Download a picture (at most `limit` bytes), checked by its first bytes.
pub fn fetch_image(url: &str, limit: usize) -> Result<(Vec<u8>, &'static str)> {
    let mut res = agent().get(url).header("User-Agent", &crate::metadata::user_agent()).call()?;
    if res.status().as_u16() != 200 {
        bail!("HTTP {}", res.status().as_u16());
    }
    let data = res.body_mut().with_config().limit(limit as u64 + 1).read_to_vec().map_err(|_| anyhow!("the picture is larger than {} MB", limit >> 20))?;
    if data.len() > limit {
        bail!("the picture is larger than {} MB", limit >> 20);
    }
    let mime = crate::library::covers::cover_type(&data).ok_or_else(|| anyhow!("not a JPEG, PNG or WebP picture"))?;
    Ok((data, mime))
}

fn s(v: &Value) -> String {
    v.as_str().unwrap_or("").to_string()
}

fn caa(artist: &str, album: &str) -> Result<Vec<Candidate>> {
    let mut q = format!("releasegroup:{}", phrase(album));
    if !artist.trim().is_empty() && !crate::library::is_placeholder_artist(artist) {
        q.push_str(&format!(" AND artist:{}", phrase(artist)));
    }
    let v = crate::metadata::client().mb(&format!("release-group/?query={}&fmt=json&limit={PER_SOURCE}", enc(&q)))?;
    let caa = base("HEARTH_COVER_CAA", "https://coverartarchive.org");
    Ok(v["release-groups"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|g| {
            let id = g["id"].as_str()?;
            let artist = g["artist-credit"].as_array().map(|a| a.iter().map(|c| format!("{}{}", s(&c["name"]), s(&c["joinphrase"]))).collect()).unwrap_or_default();
            Some(Candidate {
                source: "caa",
                title: s(&g["title"]),
                artist,
                year: g["first-release-date"].as_str().filter(|d| d.len() >= 4).map(|d| d[..4].to_string()),
                size: "up to 1200 px".into(),
                thumb: format!("{caa}/release-group/{id}/front-250"),
                full: format!("{caa}/release-group/{id}/front-1200"),
            })
        })
        .collect())
}

fn itunes(artist: &str, album: &str) -> Result<Vec<Candidate>> {
    let url = format!("{}/search?term={}&media=music&entity=album&limit={PER_SOURCE}", base("HEARTH_COVER_ITUNES", "https://itunes.apple.com"), enc(&format!("{artist} {album}").trim().to_string()));
    let v = get_json(&url, None)?;
    Ok(v["results"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|r| {
            let art = r["artworkUrl100"].as_str()?;
            Some(Candidate {
                source: "itunes",
                title: s(&r["collectionName"]),
                artist: s(&r["artistName"]),
                year: r["releaseDate"].as_str().filter(|d| d.len() >= 4).map(|d| d[..4].to_string()),
                size: "up to 3000 px".into(),
                thumb: art.replace("100x100bb", "300x300bb"),
                full: art.replace("100x100bb", "3000x3000bb"),
            })
        })
        .collect())
}

fn deezer(artist: &str, album: &str) -> Result<Vec<Candidate>> {
    let b = base("HEARTH_COVER_DEEZER", "https://api.deezer.com");
    let parse = |v: &Value| -> Vec<Candidate> {
        v["data"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|r| {
                let full = r["cover_xl"].as_str().filter(|u| !u.is_empty())?;
                Some(Candidate {
                    source: "deezer",
                    title: s(&r["title"]),
                    artist: s(&r["artist"]["name"]),
                    year: None,
                    size: "1000 px".into(),
                    thumb: r["cover_medium"].as_str().unwrap_or(full).to_string(),
                    full: full.to_string(),
                })
            })
            .collect()
    };
    let exact = if artist.trim().is_empty() { format!("album:{}", phrase(album)) } else { format!("artist:{} album:{}", phrase(artist), phrase(album)) };
    let found = parse(&get_json(&format!("{b}/search/album?q={}&limit={PER_SOURCE}", enc(&exact)), None)?);
    if !found.is_empty() {
        return Ok(found);
    }
    Ok(parse(&get_json(&format!("{b}/search/album?q={}&limit={PER_SOURCE}", enc(format!("{artist} {album}").trim())), None)?))
}

fn discogs(artist: &str, album: &str, token: &str) -> Result<Vec<Candidate>> {
    let mut url = format!("{}/database/search?type=release&per_page={PER_SOURCE}&release_title={}", base("HEARTH_COVER_DISCOGS", "https://api.discogs.com"), enc(album));
    if !artist.trim().is_empty() {
        url.push_str(&format!("&artist={}", enc(artist)));
    }
    let v = get_json(&url, Some(&format!("Discogs token={token}")))?;
    let mut seen = std::collections::HashSet::new();
    Ok(v["results"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|r| {
            let full = r["cover_image"].as_str().filter(|u| !u.is_empty() && !u.contains("spacer.gif"))?;
            if !seen.insert(full.to_string()) {
                return None;
            }
            // "Artist - Title"
            let t = s(&r["title"]);
            let (a, title) = t.split_once(" - ").map(|(a, b)| (a.to_string(), b.to_string())).unwrap_or((String::new(), t.clone()));
            Some(Candidate {
                source: "discogs",
                title,
                artist: a,
                year: r["year"].as_str().map(str::to_string).or_else(|| r["year"].as_i64().map(|y| y.to_string())),
                size: "full size".into(),
                thumb: r["thumb"].as_str().filter(|u| !u.is_empty()).unwrap_or(full).to_string(),
                full: full.to_string(),
            })
        })
        .collect())
}

/// Search the chosen sources at once. Discogs only takes part with a token.
pub fn search(artist: &str, album: &str, sources: &[String], discogs_token: Option<&str>) -> SearchResult {
    let want = |id: &str| sources.is_empty() || sources.iter().any(|s| s == id);
    let mut results: Vec<(usize, Result<Vec<Candidate>>)> = Vec::new();
    std::thread::scope(|sc| {
        let mut jobs = Vec::new();
        for (i, (id, _)) in SOURCES.iter().enumerate() {
            if !want(id) || (*id == "discogs" && discogs_token.is_none()) {
                continue;
            }
            jobs.push((
                i,
                sc.spawn(move || match *id {
                    "caa" => caa(artist, album),
                    "itunes" => itunes(artist, album),
                    "deezer" => deezer(artist, album),
                    _ => discogs(artist, album, discogs_token.unwrap_or_default()),
                }),
            ));
        }
        for (i, j) in jobs {
            results.push((i, j.join().unwrap_or_else(|_| Err(anyhow!("failed")))));
        }
    });
    results.sort_by_key(|(i, _)| *i);
    let mut out = Vec::new();
    let mut errors = Vec::new();
    for (i, r) in results {
        match r {
            Ok(list) => out.extend(list),
            Err(e) => errors.push(SourceError { source: SOURCES[i].0, error: format!("{e:#}") }),
        }
    }
    let token = format!("{:x}{:x}", chrono::Utc::now().timestamp_micros(), SEQ.fetch_add(1, Ordering::Relaxed));
    let mut cache = CACHE.lock();
    let map = cache.get_or_insert_with(HashMap::new);
    map.retain(|_, (t, _)| t.elapsed() < KEEP);
    map.insert(token.clone(), (Instant::now(), out.clone()));
    SearchResult { token, results: out, errors }
}

/// A result of an earlier search.
pub fn candidate(token: &str, n: usize) -> Option<Candidate> {
    let cache = CACHE.lock();
    cache.as_ref()?.get(token).filter(|(t, _)| t.elapsed() < KEEP).and_then(|(_, l)| l.get(n).cloned())
}
