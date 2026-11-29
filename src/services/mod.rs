//! Streaming services: catalog search and browsing (TIDAL, Spotify) and internet radio.
//!
//! TIDAL exposes its catalog to self-registered apps (client credentials); full-length TIDAL
//! playback happens on Sonos speakers with their own licensed integration, see
//! [`crate::zone::ZoneManager::play_streaming`]. Spotify's catalog is read with the account
//! logged in under Settings → Streaming → Spotify, and Spotify plays through Hearth's own
//! Spotify Connect devices ([`crate::spotify`]). Internet radio plays through Hearth itself.

pub mod radio;
pub mod spotify;
pub mod tidal;

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{anyhow, bail, Result};
use parking_lot::RwLock;
use serde::{Deserialize, Serialize};

use crate::settings::Settings;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Service {
    Tidal,
    Spotify,
}

impl Service {
    pub const ALL: [Service; 2] = [Service::Tidal, Service::Spotify];

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "tidal" => Some(Self::Tidal),
            "spotify" => Some(Self::Spotify),
            _ => None,
        }
    }
    pub fn key(self) -> &'static str {
        match self {
            Self::Tidal => "tidal",
            Self::Spotify => "spotify",
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Tidal => "TIDAL",
            Self::Spotify => "Spotify",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SAlbum {
    pub service: String,
    pub id: String,
    pub title: String,
    pub artist: String,
    pub artist_id: Option<String>,
    pub year: Option<i32>,
    pub cover: Option<String>,
    pub track_count: Option<u32>,
    pub duration_ms: Option<u64>,
    /// "album", "ep", "single", "compilation"
    pub kind: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SArtist {
    pub service: String,
    pub id: String,
    pub name: String,
    pub image: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct STrack {
    pub service: String,
    pub id: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub album_id: Option<String>,
    pub track_no: Option<u32>,
    pub disc_no: Option<u32>,
    pub duration_ms: u64,
    pub cover: Option<String>,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct SearchResult {
    pub albums: Vec<SAlbum>,
    pub artists: Vec<SArtist>,
    pub tracks: Vec<STrack>,
}

pub trait Provider: Send + Sync {
    fn search(&self, query: &str) -> Result<SearchResult>;
    fn album(&self, id: &str) -> Result<(SAlbum, Vec<STrack>)>;
    fn artist(&self, id: &str) -> Result<(SArtist, Vec<SAlbum>)>;
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Credentials {
    pub client_id: String,
    pub client_secret: String,
    /// ISO 3166 country for catalog availability, e.g. "DE".
    pub country: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ServiceStatus {
    pub service: Service,
    pub name: &'static str,
    pub configured: bool,
    pub country: Option<String>,
    /// First characters of the client id, to recognise which app is configured.
    pub client_id_hint: Option<String>,
}

pub(crate) fn http() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(15)))
        .http_status_as_error(false)
        .build()
        .into()
}

pub fn user_agent() -> String {
    format!("Hearth/{} (local music server)", env!("CARGO_PKG_VERSION"))
}

/// Percent-encode a query value.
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

pub(crate) fn base64(input: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in input.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = (b[0] as u32) << 16 | (b[1] as u32) << 8 | b[2] as u32;
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(T[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// Standard base64 (padding optional) back to bytes; None when it isn't base64.
pub(crate) fn unbase64(input: &str) -> Option<Vec<u8>> {
    let val = |c: u8| -> Option<u32> {
        Some(match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        } as u32)
    };
    let s: Vec<u8> = input.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    let s = s.strip_suffix(b"==").or_else(|| s.strip_suffix(b"=")).unwrap_or(&s);
    if s.len() % 4 == 1 {
        return None;
    }
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    for chunk in s.chunks(4) {
        let mut n = 0u32;
        for (i, c) in chunk.iter().enumerate() {
            n |= val(*c)? << (18 - 6 * i);
        }
        out.push((n >> 16) as u8);
        if chunk.len() > 2 {
            out.push((n >> 8) as u8);
        }
        if chunk.len() > 3 {
            out.push(n as u8);
        }
    }
    Some(out)
}

#[cfg(test)]
mod base64_tests {
    #[test]
    fn round_trip() {
        for data in [&b""[..], b"a", b"ab", b"abc", b"abcd", &[0, 255, 10, 13, 0, 128]] {
            assert_eq!(super::unbase64(&super::base64(data)).as_deref(), Some(data));
        }
        assert!(super::unbase64("a").is_none() && super::unbase64("ab!c").is_none());
    }
}

/// OAuth2 client-credentials token, cached until shortly before it expires.
pub(crate) struct TokenCache {
    token: parking_lot::Mutex<Option<(String, std::time::Instant)>>,
}

impl TokenCache {
    pub fn new() -> Self {
        Self { token: parking_lot::Mutex::new(None) }
    }

    pub fn get(&self, token_url: &str, creds: &Credentials, force: bool) -> Result<String> {
        let mut t = self.token.lock();
        if !force {
            if let Some((tok, until)) = t.as_ref() {
                if std::time::Instant::now() < *until {
                    return Ok(tok.clone());
                }
            }
        }
        let basic = base64(format!("{}:{}", creds.client_id, creds.client_secret).as_bytes());
        let mut res = http()
            .post(token_url)
            .header("Authorization", format!("Basic {basic}"))
            .header("Content-Type", "application/x-www-form-urlencoded")
            .header("User-Agent", user_agent())
            .send("grant_type=client_credentials")?;
        let status = res.status();
        let body = res.body_mut().read_to_string().unwrap_or_default();
        if !status.is_success() {
            let v: serde_json::Value = serde_json::from_str(&body).unwrap_or_default();
            let msg = v["error_description"].as_str().or(v["error"].as_str()).unwrap_or("").to_string();
            bail!("login with client credentials failed (HTTP {status}){}", if msg.is_empty() { String::new() } else { format!(": {msg}") });
        }
        let v: serde_json::Value = serde_json::from_str(&body)?;
        let tok = v["access_token"].as_str().ok_or_else(|| anyhow!("no access_token in response"))?.to_string();
        let ttl = v["expires_in"].as_u64().unwrap_or(3600).saturating_sub(60);
        *t = Some((tok.clone(), std::time::Instant::now() + Duration::from_secs(ttl)));
        Ok(tok)
    }
}

/// Year from "2001-06-18", "2001-06" or "2001".
pub(crate) fn year_of(date: Option<&str>) -> Option<i32> {
    date?.get(..4)?.parse().ok()
}

/// Registry of configured services; credentials live in the settings database.
pub struct Services {
    settings: Arc<Settings>,
    providers: RwLock<HashMap<Service, (Credentials, Arc<dyn Provider>)>>,
    /// Spotify: the account login, not client credentials.
    spotify: Arc<crate::spotify::account::Account>,
    spotify_provider: Arc<dyn Provider>,
}

fn build(service: Service, creds: &Credentials) -> Option<Arc<dyn Provider>> {
    match service {
        Service::Tidal => Some(Arc::new(tidal::Tidal::new(creds.clone()))),
        Service::Spotify => None,
    }
}

impl Services {
    pub fn new(settings: Arc<Settings>, spotify: Arc<crate::spotify::account::Account>) -> Arc<Self> {
        let mut map = HashMap::new();
        for s in Service::ALL {
            if let Some(creds) = settings.service_credentials(s.key()) {
                if let Some(p) = build(s, &creds) {
                    map.insert(s, (creds.clone(), p));
                }
            }
        }
        let spotify_provider: Arc<dyn Provider> = Arc::new(spotify::Spotify::new(spotify.clone()));
        Arc::new(Self { settings, providers: RwLock::new(map), spotify, spotify_provider })
    }

    /// Whether the service's built-in plugin is on (Settings → Plugins).
    fn switched_on(service: Service) -> bool {
        crate::builtins::on(&format!("core.{}", service.key()))
    }

    pub fn status(&self) -> Vec<ServiceStatus> {
        let p = self.providers.read();
        Service::ALL
            .iter()
            .filter(|s| Self::switched_on(**s))
            .map(|s| {
                if *s == Service::Spotify {
                    let st = self.spotify.status();
                    return ServiceStatus {
                        service: *s,
                        name: s.name(),
                        configured: st.connected,
                        country: st.user.and_then(|u| u.country),
                        client_id_hint: (!st.client_id.is_empty()).then(|| format!("{}…", st.client_id.chars().take(6).collect::<String>())),
                    };
                }
                let c = p.get(s).map(|(c, _)| c);
                ServiceStatus {
                    service: *s,
                    name: s.name(),
                    configured: c.is_some(),
                    country: c.map(|c| c.country.clone()),
                    client_id_hint: c.map(|c| format!("{}…", c.client_id.chars().take(6).collect::<String>())),
                }
            })
            .collect()
    }

    /// Validate credentials (by fetching a token and running a tiny search) and save them.
    /// An empty secret keeps the stored one, so the UI never needs to read secrets back.
    pub fn configure(&self, service: Service, mut creds: Credentials) -> Result<()> {
        if service == Service::Spotify {
            bail!("Spotify uses an account login now: enter your app's client ID and connect your account (Settings → Streaming → Spotify)");
        }
        creds.client_id = creds.client_id.trim().to_string();
        creds.client_secret = creds.client_secret.trim().to_string();
        creds.country = creds.country.trim().to_uppercase();
        if creds.client_secret.is_empty() {
            if let Some((old, _)) = self.providers.read().get(&service) {
                creds.client_secret = old.client_secret.clone();
            }
        }
        if creds.client_id.is_empty() || creds.client_secret.is_empty() {
            bail!("client ID and client secret are required");
        }
        if creds.country.len() != 2 || !creds.country.chars().all(|c| c.is_ascii_alphabetic()) {
            bail!("country must be a two-letter code such as DE or US");
        }
        let provider = build(service, &creds).ok_or_else(|| anyhow!("unsupported service"))?;
        provider.search("test").map_err(|e| anyhow!("{} rejected the credentials: {e:#}", service.name()))?;
        self.settings.set_service_credentials(service.key(), Some(&creds))?;
        self.providers.write().insert(service, (creds, provider));
        Ok(())
    }

    pub fn remove(&self, service: Service) -> Result<()> {
        if service == Service::Spotify {
            return self.spotify.disconnect();
        }
        self.settings.set_service_credentials(service.key(), None)?;
        self.providers.write().remove(&service);
        Ok(())
    }

    pub fn get(&self, service: Service) -> Result<Arc<dyn Provider>> {
        if !Self::switched_on(service) {
            bail!("{} is switched off (Settings → Plugins)", service.name());
        }
        if service == Service::Spotify {
            if !self.spotify.connected() {
                bail!("Spotify is not connected (Settings → Streaming → Spotify)");
            }
            return Ok(self.spotify_provider.clone());
        }
        self.providers
            .read()
            .get(&service)
            .map(|(_, p)| p.clone())
            .ok_or_else(|| anyhow!("{} is not set up (Settings → Streaming services)", service.name()))
    }

    pub fn configured(&self) -> Vec<Service> {
        let mut v: Vec<Service> = self.providers.read().keys().copied().collect();
        if self.spotify.connected() {
            v.push(Service::Spotify);
        }
        v.retain(|s| Self::switched_on(*s));
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn helpers() {
        assert_eq!(base64(b"id:secret"), "aWQ6c2VjcmV0");
        assert_eq!(base64(b"a"), "YQ==");
        assert_eq!(base64(b"ab"), "YWI=");
        assert_eq!(year_of(Some("1970-09-23")), Some(1970));
        assert_eq!(year_of(Some("2001")), Some(2001));
        assert_eq!(year_of(None), None);
        assert_eq!(enc("a b&c"), "a%20b%26c");
    }
}
