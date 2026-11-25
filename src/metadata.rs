//! Online artwork: album covers from the Cover Art Archive (via MusicBrainz release groups)
//! and artist pictures from Wikimedia Commons (via MusicBrainz → Wikidata). Everything
//! fetched is stored in the library database; local artwork always takes precedence.
//!
//! MusicBrainz allows about one request per second per client and asks for a descriptive
//! User-Agent; this worker paces itself and backs off on HTTP 503.

use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{bail, Result};
use serde_json::Value;

use crate::events::{Event, EventTx};
use crate::library::{ArtTask, Library};

const MB_INTERVAL: Duration = Duration::from_millis(1100);
const MAX_IMAGE: u64 = 8 << 20;
const IDLE: Duration = Duration::from_secs(600);

pub(crate) struct Client {
    agent: ureq::Agent,
    user_agent: String,
}

/// MusicBrainz pacing is shared by the background artwork worker and on-demand lookups.
static LAST_MB: parking_lot::Mutex<Option<Instant>> = parking_lot::Mutex::new(None);
static CONTACT: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();

/// Set the contact used in the User-Agent (call once at startup).
pub fn set_contact(contact: Option<String>) {
    let _ = CONTACT.set(contact);
}

/// The User-Agent: Hearth's version and only the contact the user set.
pub(crate) fn user_agent() -> String {
    match CONTACT.get().and_then(|c| c.as_deref()) {
        Some(c) if !c.trim().is_empty() => format!("Hearth/{} ( {} )", env!("CARGO_PKG_VERSION"), c.trim()),
        _ => format!("Hearth/{} (local music server)", env!("CARGO_PKG_VERSION")),
    }
}

/// A client with the configured User-Agent.
pub(crate) fn client() -> Client {
    Client::new(CONTACT.get().and_then(|c| c.as_deref()))
}

/// Percent-encode a query value (RFC 3986 unreserved characters pass through).
pub(crate) fn enc(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Quote a phrase for a MusicBrainz (Lucene) query.
pub(crate) fn phrase(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

/// Strip edition noise like "(Remastered 2011)" or "[Deluxe Edition]" for a second attempt.
pub(crate) fn simplify_title(t: &str) -> String {
    let mut out = String::new();
    let mut depth = 0;
    for ch in t.chars() {
        match ch {
            '(' | '[' => depth += 1,
            ')' | ']' if depth > 0 => depth -= 1,
            _ if depth == 0 => out.push(ch),
            _ => {}
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Loose comparison key: lowercase, letters/digits only, leading "the" dropped, "&" = "and".
pub(crate) fn norm(s: &str) -> String {
    let s = s.to_lowercase().replace('&', " and ");
    let s = s.strip_prefix("the ").unwrap_or(&s).to_string();
    s.chars().filter(|c| c.is_alphanumeric()).collect()
}

/// Joined artist credit of a MusicBrainz entity ("A feat. B" → "A feat. B").
fn credit(v: &Value) -> String {
    v["artist-credit"]
        .as_array()
        .map(|a| a.iter().map(|c| format!("{}{}", c["name"].as_str().unwrap_or(""), c["joinphrase"].as_str().unwrap_or(""))).collect())
        .unwrap_or_default()
}

impl Client {
    fn new(contact: Option<&str>) -> Self {
        let user_agent = match contact {
            Some(c) if !c.trim().is_empty() => format!("Hearth/{} ( {} )", env!("CARGO_PKG_VERSION"), c.trim()),
            _ => format!("Hearth/{} (local music server)", env!("CARGO_PKG_VERSION")),
        };
        // One shared agent: connections (and TLS sessions) are reused across lookups.
        static AGENT: std::sync::OnceLock<ureq::Agent> = std::sync::OnceLock::new();
        let agent = AGENT
            .get_or_init(|| {
                ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(20))).http_status_as_error(false).build().into()
            })
            .clone();
        Self { agent, user_agent }
    }

    pub(crate) fn mb(&mut self, path_and_query: &str) -> Result<Value> {
        static BASE: std::sync::OnceLock<String> = std::sync::OnceLock::new();
        let base = BASE.get_or_init(|| std::env::var("HEARTH_MB_API").unwrap_or_else(|_| "https://musicbrainz.org/ws/2".into()));
        let url = format!("{base}/{path_and_query}");
        for attempt in 0..4 {
            {
                let mut last = LAST_MB.lock();
                if let Some(t) = *last {
                    std::thread::sleep(MB_INTERVAL.saturating_sub(t.elapsed()));
                }
                *last = Some(Instant::now());
            }
            let mut res = self.agent.get(&url).header("User-Agent", &self.user_agent).header("Accept", "application/json").call()?;
            match res.status().as_u16() {
                200 => return Ok(serde_json::from_str(&res.body_mut().read_to_string()?)?),
                503 | 429 => {
                    let backoff = Duration::from_secs(5 << attempt);
                    tracing::debug!("MusicBrainz busy, backing off {backoff:?}");
                    std::thread::sleep(backoff);
                }
                404 => bail!("not found"),
                s => bail!("MusicBrainz HTTP {s}"),
            }
        }
        bail!("MusicBrainz kept rate-limiting")
    }

    pub(crate) fn json(&self, url: &str) -> Result<Value> {
        let mut res = self.agent.get(url).header("User-Agent", &self.user_agent).call()?;
        if !res.status().is_success() {
            bail!("HTTP {}", res.status());
        }
        Ok(serde_json::from_str(&res.body_mut().read_to_string()?)?)
    }

    /// Download an image. `Ok(None)` when the server says there is none (404).
    /// Fetch a URL as text (RSS feeds).
    pub(crate) fn text(&self, url: &str) -> Result<String> {
        let mut res = self.agent.get(url).header("User-Agent", &self.user_agent).call()?;
        if !res.status().is_success() {
            bail!("HTTP {}", res.status());
        }
        Ok(res.body_mut().with_config().limit(2 << 20).read_to_string()?)
    }

    fn image(&self, url: &str) -> Result<Option<(Vec<u8>, String)>> {
        let mut res = self.agent.get(url).header("User-Agent", &self.user_agent).call()?;
        match res.status().as_u16() {
            200 => {}
            404 => return Ok(None),
            s => bail!("HTTP {s} for {url}"),
        }
        let mime = res
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("image/jpeg")
            .split(';')
            .next()
            .unwrap_or("image/jpeg")
            .trim()
            .to_string();
        if !mime.starts_with("image/") {
            return Ok(None);
        }
        let data = res.body_mut().with_config().limit(MAX_IMAGE).read_to_vec()?;
        Ok(Some((data, mime)))
    }

    fn album_cover(&mut self, artist: &str, title: &str) -> Result<Option<(Vec<u8>, String, String)>> {
        for id in self.find_release_groups(artist, title)? {
            let url = format!("https://coverartarchive.org/release-group/{id}/front-500");
            if let Some((data, mime)) = self.image(&url)? {
                return Ok(Some((data, mime, format!("coverartarchive:release-group/{id}"))));
            }
        }
        Ok(None)
    }

    /// MusicBrainz release groups that match the album exactly (best first, at most 3).
    pub(crate) fn find_release_groups(&mut self, artist: &str, title: &str) -> Result<Vec<String>> {
        let mut titles = vec![title.to_string()];
        let simple = simplify_title(title);
        if !simple.is_empty() && simple != title {
            titles.push(simple);
        }
        for t in titles {
            let mut q = format!("releasegroup:{}", phrase(&t));
            if !crate::library::is_placeholder_artist(artist) || artist.eq_ignore_ascii_case("various artists") {
                q.push_str(&format!(" AND artist:{}", phrase(artist)));
            }
            let v = self.mb(&format!("release-group/?query={}&fmt=json&limit=5", enc(&q)))?;
            let groups = v["release-groups"].as_array().cloned().unwrap_or_default();
            // Only accept exact title and artist matches; a near miss shows the wrong cover.
            let want_title = norm(&t);
            let want_artist = norm(artist);
            let exact = |g: &&Value| {
                g["score"].as_i64().unwrap_or(0) >= 90
                    && g["title"].as_str().is_some_and(|x| norm(x) == want_title || norm(&simplify_title(x)) == want_title)
                    && (norm(&credit(g)) == want_artist || g["artist-credit"][0]["name"].as_str().is_some_and(|n| norm(n) == want_artist))
            };
            let ids: Vec<String> = groups.iter().filter(exact).take(3).filter_map(|g| g["id"].as_str().map(str::to_string)).collect();
            if !ids.is_empty() {
                return Ok(ids);
            }
        }
        Ok(Vec::new())
    }

    /// MusicBrainz id of the artist with exactly this name.
    pub(crate) fn find_artist(&mut self, name: &str) -> Result<Option<String>> {
        let v = self.mb(&format!("artist/?query={}&fmt=json&limit=3", enc(&format!("artist:{}", phrase(name)))))?;
        let artists = v["artists"].as_array().cloned().unwrap_or_default();
        Ok(artists
            .iter()
            .find(|a| a["score"].as_i64().unwrap_or(0) >= 95 && a["name"].as_str().is_some_and(|n| n.eq_ignore_ascii_case(name.trim())))
            .and_then(|a| a["id"].as_str())
            .map(str::to_string))
    }

    fn artist_picture(&mut self, name: &str) -> Result<Option<(Vec<u8>, String, String)>> {
        let Some(mbid) = self.find_artist(name)? else { return Ok(None) };
        let rels = self.mb(&format!("artist/{mbid}?inc=url-rels&fmt=json"))?;
        let Some(qid) = rels["relations"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|r| r["type"] == "wikidata")
            .filter_map(|r| r["url"]["resource"].as_str())
            .filter_map(|u| u.rsplit('/').next())
            .next()
            .map(str::to_string)
        else {
            return Ok(None);
        };
        let wd = self.json(&format!(
            "https://www.wikidata.org/w/api.php?action=wbgetentities&ids={}&props=claims&format=json",
            enc(&qid)
        ))?;
        let Some(file) = wd["entities"][&qid]["claims"]["P18"][0]["mainsnak"]["datavalue"]["value"].as_str() else {
            return Ok(None);
        };
        let url = format!("https://commons.wikimedia.org/wiki/Special:FilePath/{}?width=600", enc(file));
        Ok(self.image(&url)?.map(|(d, m)| (d, m, format!("wikimedia-commons:{file}"))))
    }
}

fn process(
    client: &mut Client,
    lib: &Library,
    events: &EventTx,
    kind: &str,
    task: &ArtTask,
) {
    let result = if kind == "album" {
        client.album_cover(&task.artist, &task.title)
    } else {
        client.artist_picture(&task.artist)
    };
    let what = if kind == "album" { format!("{} – {}", task.artist, task.title) } else { task.artist.clone() };
    let stored = match result {
        Ok(Some((data, mime, source))) => {
            tracing::info!("artwork: found {kind} image for {what} ({} KB)", data.len() / 1024);
            let r = lib.store_remote_art(kind, &task.key, "ok", Some((&data, &mime)), Some(&source));
            if r.is_ok() {
                let _ = events.send(Event::ArtUpdated { kind: kind.to_string(), id: task.id });
            }
            r
        }
        Ok(None) => {
            tracing::debug!("artwork: no {kind} image for {what}");
            lib.store_remote_art(kind, &task.key, "missing", None, None)
        }
        Err(e) => {
            tracing::debug!("artwork: {kind} lookup for {what} failed: {e:#}");
            lib.store_remote_art(kind, &task.key, "error", None, None)
        }
    };
    if let Err(e) = stored {
        tracing::warn!("artwork: storing result failed: {e:#}");
    }
}

/// Start the background fetcher. It works through albums first (more visible), then artists,
/// and re-checks periodically for newly scanned music.
pub fn start(lib: Arc<Library>, events: EventTx, contact: Option<String>) {
    std::thread::Builder::new()
        .name("artwork".into())
        .spawn(move || {
            let mut client = Client::new(contact.as_deref());
            // Give the initial library scan a head start.
            std::thread::sleep(Duration::from_secs(5));
            loop {
                let albums = lib.albums_needing_art(25).unwrap_or_default();
                for t in &albums {
                    process(&mut client, &lib, &events, "album", t);
                }
                let artists = if albums.is_empty() { lib.artists_needing_image(25).unwrap_or_default() } else { Vec::new() };
                for t in &artists {
                    process(&mut client, &lib, &events, "artist", t);
                }
                if albums.is_empty() && artists.is_empty() {
                    std::thread::sleep(IDLE);
                }
            }
        })
        .expect("spawn artwork thread");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn query_helpers() {
        assert_eq!(enc("a b/\"c\""), "a%20b%2F%22c%22");
        assert_eq!(phrase(r#"Say "Hi""#), r#""Say \"Hi\"""#);
        assert_eq!(simplify_title("Abbey Road (Remastered 2009) [Deluxe]"), "Abbey Road");
        assert_eq!(simplify_title("34CE"), "34CE");
        assert_eq!(norm("The Beatles"), norm("beatles"));
        assert_eq!(norm("Simon & Garfunkel"), norm("Simon and Garfunkel"));
        assert_ne!(norm("Origin of Symmetry"), norm("Origin of Symmetry: XX"));
        let g: Value = serde_json::json!({"artist-credit": [{"name": "Santana", "joinphrase": " & "}, {"name": "McLaughlin"}]});
        assert_eq!(credit(&g), "Santana & McLaughlin");
    }
}
