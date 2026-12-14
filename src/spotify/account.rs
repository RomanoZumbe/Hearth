//! The Spotify account Hearth plays with: your own Spotify developer app's client ID, a login
//! with the Authorization Code flow and PKCE (no client secret), and the tokens.
//!
//! - The **refresh token** is kept in the settings database (kv `spotify_account`), never in
//!   hearth.toml, logs or API responses.
//! - The **access token** lives in memory only and is refreshed shortly before it expires (or
//!   when Spotify says it is no longer valid). Spotify may hand out a new refresh token while
//!   refreshing; it replaces the stored one.
//! - A login in progress is remembered for ten minutes by its `state`, together with the PKCE
//!   verifier and the redirect address it was started with.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow, bail};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::services::{enc, http, user_agent};
use crate::settings::Settings;

const KV: &str = "spotify_account";
/// What Hearth asks to be allowed: playing in the browser (Web Playback SDK), reading and
/// controlling playback, the account's product (Premium) and country, and the library for
/// browsing.
pub const SCOPES: &str = "streaming user-read-email user-read-private user-read-playback-state user-modify-playback-state user-library-read user-library-modify user-follow-read user-follow-modify playlist-read-private playlist-read-collaborative";

/// The scopes of [`SCOPES`] that a login granted earlier lacks (it predates them): logging in
/// again adds them.
pub fn missing_scopes(granted: &str) -> Vec<&'static str> {
    let have: std::collections::HashSet<&str> = granted.split_whitespace().collect();
    SCOPES.split_whitespace().filter(|s| !have.contains(s)).collect()
}
const LOGIN_FOR: Duration = Duration::from_secs(600);

/// Where Spotify's accounts service is (`HEARTH_SPOTIFY_ACCOUNTS` for tests).
fn accounts_url() -> String {
    std::env::var("HEARTH_SPOTIFY_ACCOUNTS").unwrap_or_else(|_| "https://accounts.spotify.com".into())
}

/// Where the Web API is (`HEARTH_SPOTIFY_API` for tests).
pub fn api_url() -> String {
    std::env::var("HEARTH_SPOTIFY_API").unwrap_or_else(|_| "https://api.spotify.com/v1".into())
}

/// The Spotify user who logged in, as `/me` says.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SpotifyUser {
    pub id: String,
    pub display_name: Option<String>,
    /// "premium", "free", … (the Web Playback SDK needs premium).
    pub product: Option<String>,
    pub country: Option<String>,
}

/// What is stored (the settings database).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct Stored {
    #[serde(default)]
    client_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    refresh_token: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    user: Option<SpotifyUser>,
    /// Scopes Spotify granted.
    #[serde(default)]
    scopes: String,
}

/// A login that was started and not finished yet.
struct Pending {
    verifier: String,
    redirect_uri: String,
    since: Instant,
}

/// What the settings page shows. No tokens.
#[derive(Debug, Clone, Serialize)]
pub struct Status {
    pub client_id: String,
    pub connected: bool,
    pub user: Option<SpotifyUser>,
    /// The last login or refresh failure, until the next success.
    pub error: Option<String>,
    pub scopes: String,
}

pub struct Account {
    settings: Arc<Settings>,
    stored: Mutex<Stored>,
    access: Mutex<Option<(String, Instant)>>,
    pending: Mutex<HashMap<String, Pending>>,
    error: Mutex<Option<String>>,
}

/// 64 characters from the PKCE alphabet (unreserved characters), or a `state`.
fn random_string(n: usize) -> String {
    use ring::rand::SecureRandom;
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-._~";
    let mut bytes = vec![0u8; n];
    ring::rand::SystemRandom::new().fill(&mut bytes).expect("system random");
    bytes.iter().map(|b| ALPHABET[(*b as usize) % ALPHABET.len()] as char).collect()
}

/// base64url without padding (RFC 7636).
fn base64url(input: &[u8]) -> String {
    crate::services::base64(input).trim_end_matches('=').replace('+', "-").replace('/', "_")
}

/// The PKCE code challenge for a verifier (S256).
pub fn challenge(verifier: &str) -> String {
    base64url(ring::digest::digest(&ring::digest::SHA256, verifier.as_bytes()).as_ref())
}

/// Form-encode key/value pairs.
fn form(pairs: &[(&str, &str)]) -> String {
    pairs.iter().map(|(k, v)| format!("{k}={}", enc(v))).collect::<Vec<_>>().join("&")
}

/// A reasonable client ID: Spotify's are 32 hex characters; anything alphanumeric up to 64 is
/// accepted (tests and future formats), nothing that could break a URL.
fn valid_client_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.chars().all(|c| c.is_ascii_alphanumeric())
}

impl Account {
    /// Loads the account. Earlier versions kept a client ID and secret for the catalog
    /// (client credentials): the ID is taken over, the secret is dropped.
    pub fn new(settings: Arc<Settings>) -> Arc<Self> {
        let mut stored: Stored = settings.kv(KV).and_then(|j| serde_json::from_str(&j).ok()).unwrap_or_default();
        if let Some(old) = settings.service_credentials("spotify") {
            if stored.client_id.is_empty() && valid_client_id(old.client_id.trim()) {
                stored.client_id = old.client_id.trim().to_string();
                if let Ok(j) = serde_json::to_string(&stored) {
                    let _ = settings.set_kv(KV, &j);
                }
            }
            let _ = settings.set_service_credentials("spotify", None);
            tracing::info!("Spotify: the old client-credentials setup was replaced by an account login (client ID kept, secret removed)");
        }
        Arc::new(Self { settings, stored: Mutex::new(stored), access: Mutex::new(None), pending: Mutex::new(HashMap::new()), error: Mutex::new(None) })
    }

    fn save(&self, s: &Stored) -> Result<()> {
        self.settings.set_kv(KV, &serde_json::to_string(s)?)
    }

    pub fn status(&self) -> Status {
        let s = self.stored.lock();
        Status { client_id: s.client_id.clone(), connected: s.refresh_token.is_some(), user: s.user.clone(), error: self.error.lock().clone(), scopes: s.scopes.clone() }
    }

    pub fn connected(&self) -> bool {
        self.stored.lock().refresh_token.is_some()
    }

    pub fn client_id(&self) -> String {
        self.stored.lock().client_id.clone()
    }

    /// Set the client ID of your Spotify developer app. A different app means a new login.
    pub fn set_client_id(&self, id: &str) -> Result<()> {
        let id = id.trim();
        if !valid_client_id(id) {
            bail!("that doesn't look like a client ID (copy it from your app in the Spotify developer dashboard)");
        }
        let mut s = self.stored.lock();
        if s.client_id != id {
            s.client_id = id.to_string();
            s.refresh_token = None;
            s.user = None;
            s.scopes.clear();
            *self.access.lock() = None;
        }
        self.save(&s)
    }

    /// Forget the login (the client ID stays).
    pub fn disconnect(&self) -> Result<()> {
        let mut s = self.stored.lock();
        s.refresh_token = None;
        s.user = None;
        s.scopes.clear();
        *self.access.lock() = None;
        *self.error.lock() = None;
        self.save(&s)?;
        crate::spotify::library::wake(); // the mirror empties
        Ok(())
    }

    /// Start a login: the address of Spotify's consent page to send the browser to.
    pub fn begin_login(&self, redirect_uri: &str) -> Result<String> {
        let client_id = self.client_id();
        if client_id.is_empty() {
            bail!("enter your Spotify app's client ID first");
        }
        let verifier = random_string(64);
        let state = random_string(32);
        let url = format!(
            "{}/authorize?{}",
            accounts_url(),
            form(&[
                ("client_id", &client_id),
                ("response_type", "code"),
                ("redirect_uri", redirect_uri),
                ("code_challenge_method", "S256"),
                ("code_challenge", &challenge(&verifier)),
                ("scope", SCOPES),
                ("state", &state),
            ])
        );
        let mut p = self.pending.lock();
        p.retain(|_, v| v.since.elapsed() < LOGIN_FOR);
        p.insert(state, Pending { verifier, redirect_uri: redirect_uri.to_string(), since: Instant::now() });
        Ok(url)
    }

    /// Spotify sent the browser back: exchange the code for tokens and read who logged in.
    /// Errors are also kept for the settings page.
    pub fn finish_login(&self, state: &str, code: Option<&str>, error: Option<&str>) -> Result<()> {
        let r = self.finish(state, code, error);
        *self.error.lock() = r.as_ref().err().map(|e| format!("{e:#}"));
        r
    }

    fn finish(&self, state: &str, code: Option<&str>, error: Option<&str>) -> Result<()> {
        let pending = self.pending.lock().remove(state).filter(|p| p.since.elapsed() < LOGIN_FOR);
        let Some(p) = pending else { bail!("this login link is unknown or too old; start the login again") };
        if let Some(e) = error {
            bail!("Spotify didn't allow the login: {}", if e == "access_denied" { "you declined it" } else { e });
        }
        let code = code.ok_or_else(|| anyhow!("Spotify sent no code"))?;
        let client_id = self.client_id();
        let v = token_request(&form(&[("grant_type", "authorization_code"), ("code", code), ("redirect_uri", &p.redirect_uri), ("client_id", &client_id), ("code_verifier", &p.verifier)]))?;
        let access = v["access_token"].as_str().ok_or_else(|| anyhow!("Spotify sent no access token"))?.to_string();
        let refresh = v["refresh_token"].as_str().ok_or_else(|| anyhow!("Spotify sent no refresh token"))?.to_string();
        let ttl = v["expires_in"].as_u64().unwrap_or(3600);
        let user = me(&access)?;
        let mut s = self.stored.lock();
        s.refresh_token = Some(refresh);
        s.scopes = v["scope"].as_str().unwrap_or(SCOPES).to_string();
        s.user = Some(user);
        self.save(&s)?;
        *self.access.lock() = Some((access, Instant::now() + Duration::from_secs(ttl.saturating_sub(60))));
        tracing::info!("Spotify: logged in as {}", s.user.as_ref().and_then(|u| u.display_name.clone()).unwrap_or_default());
        drop(s);
        crate::spotify::library::wake(); // read the account's library now
        Ok(())
    }

    /// A valid access token (refreshed when it ran out, or always with `force`). Blocking.
    pub fn access_token(&self, force: bool) -> Result<String> {
        if !force {
            if let Some((tok, until)) = self.access.lock().as_ref() {
                if Instant::now() < *until {
                    return Ok(tok.clone());
                }
            }
        }
        let (client_id, refresh) = {
            let s = self.stored.lock();
            (s.client_id.clone(), s.refresh_token.clone())
        };
        let refresh = refresh.ok_or_else(|| anyhow!("Spotify is not connected (Settings → Streaming and radio → Spotify)"))?;
        let r = token_request(&form(&[("grant_type", "refresh_token"), ("refresh_token", &refresh), ("client_id", &client_id)]));
        let v = match r {
            Ok(v) => v,
            Err(e) => {
                *self.error.lock() = Some(format!("{e:#}"));
                return Err(e);
            }
        };
        let tok = v["access_token"].as_str().ok_or_else(|| anyhow!("Spotify sent no access token"))?.to_string();
        let ttl = v["expires_in"].as_u64().unwrap_or(3600);
        if let Some(new_refresh) = v["refresh_token"].as_str() {
            let mut s = self.stored.lock();
            if s.refresh_token.as_deref() != Some(new_refresh) {
                s.refresh_token = Some(new_refresh.to_string());
                self.save(&s)?;
            }
        }
        *self.error.lock() = None;
        *self.access.lock() = Some((tok.clone(), Instant::now() + Duration::from_secs(ttl.saturating_sub(60))));
        Ok(tok)
    }

    /// Seconds the current access token is still valid (for the player pages).
    pub fn access_expires_in(&self) -> u64 {
        self.access.lock().as_ref().map(|(_, until)| until.saturating_duration_since(Instant::now()).as_secs()).unwrap_or(0)
    }
}

/// POST to Spotify's token endpoint (no client secret: PKCE).
fn token_request(body: &str) -> Result<Value> {
    let mut res = http().post(format!("{}/api/token", accounts_url())).header("Content-Type", "application/x-www-form-urlencoded").header("User-Agent", user_agent()).send(body)?;
    let status = res.status();
    let text = res.body_mut().read_to_string().unwrap_or_default();
    let v: Value = serde_json::from_str(&text).unwrap_or_default();
    if !status.is_success() {
        let msg = v["error_description"].as_str().or(v["error"].as_str()).unwrap_or("").to_string();
        if v["error"].as_str() == Some("invalid_grant") {
            bail!("Spotify no longer accepts the login{}; connect your account again", if msg.is_empty() { String::new() } else { format!(" ({msg})") });
        }
        bail!("Spotify login failed (HTTP {status}){}", if msg.is_empty() { String::new() } else { format!(": {msg}") });
    }
    Ok(v)
}

/// Who the token belongs to.
fn me(token: &str) -> Result<SpotifyUser> {
    let mut res = http().get(format!("{}/me", api_url())).header("Authorization", format!("Bearer {token}")).header("User-Agent", user_agent()).call()?;
    let status = res.status();
    let text = res.body_mut().read_to_string().unwrap_or_default();
    if !status.is_success() {
        if status.as_u16() == 403 {
            bail!("Spotify refused the account (HTTP 403). In development mode, add this Spotify user to your app's users in the developer dashboard");
        }
        bail!("Spotify didn't say who logged in (HTTP {status})");
    }
    let v: Value = serde_json::from_str(&text)?;
    Ok(SpotifyUser {
        id: v["id"].as_str().unwrap_or_default().to_string(),
        display_name: v["display_name"].as_str().map(str::to_string),
        product: v["product"].as_str().map(str::to_string),
        country: v["country"].as_str().map(str::to_string),
    })
}

/// Check the address a login is started from and turn it into the redirect address Spotify
/// sends the browser back to. `origin` is what the page says (`location.origin`), `host` the
/// request's Host header: they must agree, so a link can't send the code elsewhere. Spotify
/// only accepts https addresses, or plain http on the loopback address.
pub fn redirect_for(origin: &str, host: &str) -> Result<String> {
    let origin = origin.trim_end_matches('/');
    let (scheme, rest) = origin.split_once("://").ok_or_else(|| anyhow!("bad origin"))?;
    if rest.is_empty() || rest.contains('/') || rest.contains('?') || rest.contains('#') || rest.contains('@') {
        bail!("bad origin");
    }
    if !rest.eq_ignore_ascii_case(host) {
        bail!("the page's address ({rest}) doesn't match the server's ({host})");
    }
    let hostname = rest.rsplit_once(':').map(|(h, _)| h).unwrap_or(rest).trim_start_matches('[').trim_end_matches(']');
    let loopback = hostname == "127.0.0.1" || hostname == "::1" || hostname.starts_with("127.");
    match scheme {
        "https" => {}
        "http" if loopback => {}
        "http" => bail!("Spotify only sends logins back to https addresses (or http://127.0.0.1). Open Hearth over https (https_listen in hearth.toml) and connect from there"),
        _ => bail!("bad origin"),
    }
    Ok(format!("{scheme}://{rest}/api/spotify/callback"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pkce_challenge_matches_rfc7636() {
        // RFC 7636, appendix B
        assert_eq!(challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"), "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM");
        let v = random_string(64);
        assert_eq!(v.len(), 64);
        assert!(v.chars().all(|c| c.is_ascii_alphanumeric() || "-._~".contains(c)));
        assert_ne!(v, random_string(64));
    }

    #[test]
    fn redirect_addresses() {
        assert_eq!(redirect_for("https://hearth.local:9443", "hearth.local:9443").unwrap(), "https://hearth.local:9443/api/spotify/callback");
        assert_eq!(redirect_for("http://127.0.0.1:9330/", "127.0.0.1:9330").unwrap(), "http://127.0.0.1:9330/api/spotify/callback");
        assert!(redirect_for("http://192.168.1.5:9330", "192.168.1.5:9330").unwrap_err().to_string().contains("https"));
        assert!(redirect_for("https://evil.example", "hearth.local:9443").is_err());
        assert!(redirect_for("https://hearth.local:9443/x", "hearth.local:9443").is_err());
        assert!(redirect_for("https://a@hearth.local:9443", "a@hearth.local:9443").is_err());
        assert!(redirect_for("javascript:alert(1)", "x").is_err());
    }

    #[test]
    fn old_client_credentials_are_taken_over_without_the_secret() {
        let settings = Arc::new(Settings::in_memory());
        let old = crate::services::Credentials { client_id: "0123456789abcdef".into(), client_secret: "s3cret".into(), country: "DE".into() };
        settings.set_service_credentials("spotify", Some(&old)).unwrap();
        let a = Account::new(settings.clone());
        let st = a.status();
        assert_eq!(st.client_id, "0123456789abcdef");
        assert!(!st.connected);
        assert!(settings.service_credentials("spotify").is_none(), "the old setup (with its secret) is gone");
        assert!(!settings.kv(KV).unwrap().contains("s3cret"));
        // and it stays that way on the next start
        assert_eq!(Account::new(settings).client_id(), "0123456789abcdef");
    }

    #[test]
    fn a_new_client_id_drops_the_login() {
        let settings = Arc::new(Settings::in_memory());
        let a = Account::new(settings.clone());
        a.set_client_id("aaaa").unwrap();
        {
            let mut s = a.stored.lock();
            s.refresh_token = Some("r".into());
            a.save(&s).unwrap();
        }
        assert!(a.connected());
        a.set_client_id("aaaa").unwrap();
        assert!(a.connected(), "the same ID keeps the login");
        a.set_client_id("bbbb").unwrap();
        assert!(!a.connected());
        assert!(!settings.kv(KV).unwrap().contains("refresh"));
    }

    #[test]
    fn client_ids() {
        assert!(valid_client_id("0123456789abcdef0123456789abcdef"));
        assert!(!valid_client_id(""));
        assert!(!valid_client_id("abc&x=1"));
    }
}
