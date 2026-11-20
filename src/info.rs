//! Album and artist information from the web, fetched when a detail view asks for it and
//! cached in the library database.
//!
//! * MusicBrainz: release dates, genres, members, links (shares the artwork worker's pacing).
//! * Wikidata → Wikipedia: a short summary in the reader's language, falling back to English.
//! * News: recent and upcoming releases from MusicBrainz, plus headlines from a Google News
//!   RSS search for the artist's name (only when `artist_news` is enabled).

use anyhow::{anyhow, Result};
use serde_json::{json, Value};

use crate::library::{art_key, Library};
use crate::metadata::{self, enc, Client};

const INFO_TTL: i64 = 30 * 24 * 3600;
const MISSING_TTL: i64 = 3 * 24 * 3600;
const NEWS_TTL: i64 = 3 * 3600;

/// Two-letter language from an Accept-Language-like value ("de-DE" → "de"); English otherwise.
pub fn lang(raw: Option<&str>) -> String {
    let l: String = raw.unwrap_or("en").chars().take_while(|c| c.is_ascii_alphabetic()).collect::<String>().to_ascii_lowercase();
    if l.len() == 2 { l } else { "en".into() }
}

fn wikidata_qid(rels: &Value) -> Option<String> {
    rels["relations"]
        .as_array()?
        .iter()
        .filter(|r| r["type"] == "wikidata")
        .filter_map(|r| r["url"]["resource"].as_str())
        .filter_map(|u| u.rsplit('/').next())
        .next()
        .map(str::to_string)
}

fn genres(v: &Value) -> Vec<String> {
    let mut g: Vec<(i64, String)> = v["genres"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|x| Some((x["count"].as_i64().unwrap_or(0), x["name"].as_str()?.to_string())))
        .collect();
    g.sort_by(|a, b| b.0.cmp(&a.0));
    g.into_iter().take(6).map(|(_, n)| n).collect()
}

/// Wikipedia summary for a Wikidata item, in `lang` or English.
fn wikipedia(client: &Client, qid: &str, lang: &str) -> Option<Value> {
    let wd = client
        .json(&format!(
            "https://www.wikidata.org/w/api.php?action=wbgetentities&ids={}&props=sitelinks&sitefilter={}wiki|enwiki&format=json",
            enc(qid),
            lang
        ))
        .ok()?;
    let links = &wd["entities"][qid]["sitelinks"];
    let (wl, title) = [lang, "en"].iter().find_map(|l| links[format!("{l}wiki")]["title"].as_str().map(|t| (l.to_string(), t.to_string())))?;
    let s = client.json(&format!("https://{wl}.wikipedia.org/api/rest_v1/page/summary/{}", enc(&title.replace(' ', "_")))).ok()?;
    let extract = s["extract"].as_str().filter(|e| !e.trim().is_empty())?;
    Some(json!({
        "title": s["title"],
        "description": s["description"],
        "extract": extract,
        "url": s["content_urls"]["desktop"]["page"],
        "lang": wl,
    }))
}

fn links(rels: &Value) -> Vec<Value> {
    const KEEP: [&str; 6] = ["official homepage", "bandcamp", "discogs", "allmusic", "last.fm", "songkick"];
    rels["relations"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|r| r["type"].as_str().is_some_and(|t| KEEP.contains(&t)))
        .filter_map(|r| Some(json!({ "type": r["type"], "url": r["url"]["resource"].as_str()? })))
        .take(8)
        .collect()
}

pub fn album_info(lib: &Library, album_id: i64, lang: &str) -> Result<Value> {
    let album = lib.album(album_id)?.ok_or_else(|| anyhow!("no such album"))?;
    let key = format!("{}\u{1f}{lang}", art_key(&[&album.artist, &album.title]));
    if let Some(v) = lib.cached_info("album", &key, INFO_TTL) {
        if v["found"].as_bool() == Some(true) || lib.cached_info("album", &key, MISSING_TTL).is_some() {
            return Ok(v);
        }
    }
    let mut client = metadata::client();
    let v = match client.find_release_groups(&album.artist, &album.title)?.into_iter().next() {
        None => json!({ "found": false }),
        Some(rg) => {
            let g = client.mb(&format!("release-group/{rg}?inc=url-rels+genres&fmt=json"))?;
            let summary = wikidata_qid(&g).and_then(|q| wikipedia(&client, &q, lang));
            json!({
                "found": true,
                "musicbrainz": format!("https://musicbrainz.org/release-group/{rg}"),
                "first_release": g["first-release-date"],
                "type": g["primary-type"],
                "secondary_types": g["secondary-types"],
                "genres": genres(&g),
                "links": links(&g),
                "summary": summary,
            })
        }
    };
    lib.store_info("album", &key, &v)?;
    Ok(v)
}

fn artist_mbid(lib: &Library, client: &mut Client, name: &str) -> Result<Option<String>> {
    let key = art_key(&[name]);
    if let Some(v) = lib.cached_info("artist-id", &key, INFO_TTL) {
        return Ok(v.as_str().map(str::to_string));
    }
    let id = client.find_artist(name)?;
    lib.store_info("artist-id", &key, &json!(id))?;
    Ok(id)
}

pub fn artist_info(lib: &Library, name: &str, lang: &str) -> Result<Value> {
    let key = format!("{}\u{1f}{lang}", art_key(&[name]));
    if let Some(v) = lib.cached_info("artist", &key, INFO_TTL) {
        if v["found"].as_bool() == Some(true) || lib.cached_info("artist", &key, MISSING_TTL).is_some() {
            return Ok(v);
        }
    }
    let mut client = metadata::client();
    let v = match artist_mbid(lib, &mut client, name)? {
        None => json!({ "found": false }),
        Some(id) => {
            let a = client.mb(&format!("artist/{id}?inc=url-rels+genres+artist-rels&fmt=json"))?;
            let summary = wikidata_qid(&a).and_then(|q| wikipedia(&client, &q, lang));
            // Band members (current first).
            let mut members: Vec<Value> = a["relations"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|r| r["type"] == "member of band" && r["direction"] == "backward")
                .map(|r| {
                    json!({
                        "name": r["artist"]["name"],
                        "begin": r["begin"],
                        "end": r["end"],
                        "ended": r["ended"],
                        "roles": r["attributes"],
                    })
                })
                .collect();
            members.sort_by_key(|m| m["ended"].as_bool().unwrap_or(false));
            members.truncate(20);
            json!({
                "found": true,
                "musicbrainz": format!("https://musicbrainz.org/artist/{id}"),
                "type": a["type"],
                "country": a["country"],
                "area": a["area"]["name"],
                "begin_area": a["begin-area"]["name"],
                "begin": a["life-span"]["begin"],
                "end": a["life-span"]["end"],
                "ended": a["life-span"]["ended"],
                "disambiguation": a["disambiguation"],
                "genres": genres(&a),
                "members": members,
                "links": links(&a),
                "summary": summary,
            })
        }
    };
    lib.store_info("artist", &key, &v)?;
    Ok(v)
}

/// Parse a Google News style RSS feed: (title, link, source, published).
pub fn parse_rss(xml: &str, limit: usize) -> Vec<Value> {
    let Ok(doc) = roxmltree::Document::parse(xml) else { return Vec::new() };
    doc.descendants()
        .filter(|n| n.has_tag_name("item"))
        .filter_map(|item| {
            let child = |name: &str| item.children().find(|c| c.has_tag_name(name)).and_then(|c| c.text()).map(str::trim);
            let source = child("source").unwrap_or("");
            let mut title = child("title")?.to_string();
            // Google appends " - Source" to every headline.
            if !source.is_empty() {
                if let Some(t) = title.strip_suffix(&format!(" - {source}")) {
                    title = t.to_string();
                }
            }
            let link = child("link")?;
            if !(link.starts_with("https://") || link.starts_with("http://")) {
                return None;
            }
            Some(json!({ "title": title, "url": link, "source": source, "published": child("pubDate") }))
        })
        .take(limit)
        .collect()
}

pub fn artist_news(lib: &Library, name: &str, lang: &str, headlines: bool) -> Result<Value> {
    let key = format!("{}\u{1f}{lang}\u{1f}{headlines}", art_key(&[name]));
    if let Some(v) = lib.cached_info("news", &key, NEWS_TTL) {
        return Ok(v);
    }
    let mut client = metadata::client();
    let today = chrono_today();
    let releases: Vec<Value> = match artist_mbid(lib, &mut client, name)? {
        None => Vec::new(),
        Some(id) => {
            let v = client.mb(&format!("release-group?artist={id}&limit=100&fmt=json"))?;
            let mut groups: Vec<Value> = v["release-groups"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|g| g["first-release-date"].as_str().is_some_and(|d| d.len() >= 4))
                .map(|g| {
                    let date = g["first-release-date"].as_str().unwrap_or("").to_string();
                    json!({
                        "title": g["title"],
                        "date": date,
                        "type": g["primary-type"],
                        "upcoming": date.as_str() > today.as_str(),
                        "url": format!("https://musicbrainz.org/release-group/{}", g["id"].as_str().unwrap_or("")),
                    })
                })
                .collect();
            groups.sort_by(|a, b| b["date"].as_str().cmp(&a["date"].as_str()));
            groups.truncate(8);
            groups
        }
    };
    let news = if headlines {
        let region = match lang {
            "en" => "US".to_string(),
            l => l.to_ascii_uppercase(),
        };
        let q = format!("\"{name}\" (band OR music OR album OR tour)");
        let url = format!("https://news.google.com/rss/search?q={}&hl={lang}&gl={region}&ceid={region}:{lang}", enc(&q));
        match client.text(&url) {
            Ok(xml) => parse_rss(&xml, 12),
            Err(e) => {
                tracing::debug!("news for {name}: {e:#}");
                Vec::new()
            }
        }
    } else {
        Vec::new()
    };
    let v = json!({ "releases": releases, "headlines": news, "headlines_enabled": headlines });
    lib.store_info("news", &key, &v)?;
    Ok(v)
}

/// Today's date as "YYYY-MM-DD" (UTC), for comparing with MusicBrainz release dates.
fn chrono_today() -> String {
    let days = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() / 86_400).unwrap_or(0) as i64;
    // Civil-from-days (Howard Hinnant).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
    format!("{y:04}-{m:02}-{d:02}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lang_and_date() {
        assert_eq!(lang(Some("de-DE")), "de");
        assert_eq!(lang(Some("pt_BR")), "pt");
        assert_eq!(lang(Some("../x")), "en");
        assert_eq!(lang(None), "en");
        let t = chrono_today();
        assert_eq!(t.len(), 10);
        assert!(t.as_str() > "2024-01-01");
    }

    #[test]
    fn rss() {
        let xml = r#"<rss><channel><item><title>Muse announce tour - Example News</title>
            <link>https://news.example/a</link><pubDate>Mon, 02 Nov 2026 10:00:00 GMT</pubDate>
            <source url="https://news.example">Example News</source></item>
            <item><title>bad</title><link>javascript:alert(1)</link></item></channel></rss>"#;
        let v = parse_rss(xml, 10);
        assert_eq!(v.len(), 1);
        assert_eq!(v[0]["title"], "Muse announce tour");
        assert_eq!(v[0]["source"], "Example News");
    }
}
