//! Internet radio directory via the community-run Radio Browser API (no key needed).

use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{enc, http, user_agent};

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Station {
    pub uuid: String,
    pub name: String,
    pub url: String,
    pub homepage: Option<String>,
    pub favicon: Option<String>,
    pub country: Option<String>,
    pub codec: Option<String>,
    pub bitrate: Option<u32>,
    pub tags: Option<String>,
}

fn servers() -> Vec<String> {
    match std::env::var("HEARTH_RADIO_API") {
        Ok(u) => vec![u],
        Err(_) => ["https://de1.api.radio-browser.info", "https://de2.api.radio-browser.info", "https://fi1.api.radio-browser.info"]
            .iter()
            .map(|s| s.to_string())
            .collect(),
    }
}

fn nonempty(v: &Value) -> Option<String> {
    v.as_str().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string)
}

pub fn station_from(v: &Value) -> Option<Station> {
    let url = nonempty(&v["url_resolved"]).or_else(|| nonempty(&v["url"]))?;
    Some(Station {
        uuid: nonempty(&v["stationuuid"])?,
        name: nonempty(&v["name"]).unwrap_or_else(|| "Unnamed station".into()),
        url,
        homepage: nonempty(&v["homepage"]),
        favicon: nonempty(&v["favicon"]).filter(|f| f.starts_with("https://") || f.starts_with("http://")),
        country: nonempty(&v["countrycode"]).or_else(|| nonempty(&v["country"])),
        codec: nonempty(&v["codec"]),
        bitrate: v["bitrate"].as_u64().filter(|b| *b > 0).map(|b| b as u32),
        tags: nonempty(&v["tags"]),
    })
}

fn get(path_query: &str) -> Result<Vec<Station>> {
    let mut last = None;
    for base in servers() {
        let url = format!("{base}{path_query}");
        match http().get(&url).header("User-Agent", user_agent()).call() {
            Ok(mut res) if res.status().is_success() => {
                let v: Value = serde_json::from_str(&res.body_mut().read_to_string()?)?;
                // Radio Browser lists HLS (.m3u8) streams too; Hearth plays plain HTTP streams only.
                return Ok(v
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(station_from)
                    .filter(|s| !s.url.to_lowercase().contains(".m3u8") && s.codec.as_deref() != Some("UNKNOWN"))
                    .collect());
            }
            Ok(res) => last = Some(anyhow::anyhow!("radio directory HTTP {}", res.status())),
            Err(e) => last = Some(e.into()),
        }
    }
    match last {
        Some(e) => Err(e),
        None => bail!("no radio directory server configured"),
    }
}

/// Search stations by name (or list the most popular ones for an empty query).
pub fn search(query: &str) -> Result<Vec<Station>> {
    let q = query.trim();
    if q.is_empty() {
        return get("/json/stations/topclick/40?hidebroken=true");
    }
    get(&format!("/json/stations/search?name={}&limit=40&hidebroken=true&order=clickcount&reverse=true", enc(q)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_station() {
        let v: Value = serde_json::from_str(r#"{"stationuuid": "u1", "name": " Radio X ", "url": "http://a/pls",
            "url_resolved": "http://a/stream.mp3", "favicon": "", "countrycode": "DE", "codec": "MP3", "bitrate": 128, "tags": "rock"}"#).unwrap();
        let s = station_from(&v).unwrap();
        assert_eq!((s.name.as_str(), s.url.as_str(), s.bitrate), ("Radio X", "http://a/stream.mp3", Some(128)));
        assert!(s.favicon.is_none());
        assert!(station_from(&serde_json::json!({"name": "no id"})).is_none());
    }
}
