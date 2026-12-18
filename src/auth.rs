//! Who is asking: logins, sessions, guests and devices (multi-user plan, phase 1).
//!
//! **Before the first admin exists** everything works as it always did: open, or with the shared
//! access key (`access_key` in hearth.toml), which the web client asks for once and keeps in an
//! HttpOnly cookie.
//!
//! **Once there are users** every API request is someone:
//! - a person, by their session cookie (`hearth_session`) or an API token (`Authorization:
//!   Bearer`);
//! - a device (bridge, kiosk screen, endpoint, the Android app's speaker), by a device token, a
//!   bridge's kiosk token or the old shared key, which now only serves devices;
//! - a guest (a listener), when guests are allowed and the request comes from the home network
//!   (`guest_networks`);
//! - or nobody, who gets 401 and the login page.
//!
//! Stream URLs (`/stream/...`) stay open because renderers like Sonos can't log in; their ids are
//! random and short-lived. What each role may do is phase 2; here only managing users and
//! devices is for admins.

use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use axum::extract::{ConnectInfo, Path, Request, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use parking_lot::Mutex;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::api::{ApiError, ApiResult, AppState, blocking, not_found};
use crate::settings::Settings;
use crate::users::{self, Role, User};

/// The old key cookie (shared key before users exist; a kiosk's token).
pub const COOKIE: &str = "hearth_key";
/// A person's session.
pub const SESSION: &str = "hearth_session";
/// Single sign-on paused on this browser (set by logging out; FreeIPA, plan/freeipa-login.md).
pub const SSO_PAUSE: &str = "hearth_sso";

/// 128 random bits as hex, for ids that only need to be unguessable (stream and alarm ids).
pub fn random_token() -> String {
    users::new_token()[..32].to_string()
}

/// Compare without leaking where the first difference is.
pub fn same(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    let mut diff = (a.len() ^ b.len()) as u8;
    for i in 0..a.len().max(b.len()) {
        diff |= a.get(i).copied().unwrap_or(0) ^ b.get(i).copied().unwrap_or(0);
    }
    diff == 0
}

// ---- configuration (set once at startup)

struct Config {
    access_key: Option<String>,
    guest_nets: Vec<(IpAddr, u8)>,
}

static CFG: OnceLock<Config> = OnceLock::new();

const DEFAULT_NETS: [&str; 9] = ["127.0.0.0/8", "::1/128", "10.0.0.0/8", "172.16.0.0/12", "192.168.0.0/16", "169.254.0.0/16", "fc00::/7", "fe80::/10", "100.64.0.0/10"];

/// Set the shared key and the guest networks (once, at startup).
pub fn init(access_key: Option<&str>, guest_networks: Option<&[String]>) -> anyhow::Result<()> {
    let nets = match guest_networks {
        Some(list) => list.iter().map(|n| parse_cidr(n)).collect::<anyhow::Result<Vec<_>>>()?,
        None => DEFAULT_NETS.iter().map(|n| parse_cidr(n)).collect::<anyhow::Result<Vec<_>>>()?,
    };
    let _ = CFG.set(Config { access_key: access_key.map(str::to_string), guest_nets: nets });
    Ok(())
}

fn cfg() -> &'static Config {
    CFG.get_or_init(|| Config { access_key: None, guest_nets: DEFAULT_NETS.iter().filter_map(|n| parse_cidr(n).ok()).collect() })
}

pub fn parse_cidr(s: &str) -> anyhow::Result<(IpAddr, u8)> {
    let (ip, bits) = s.trim().split_once('/').map(|(a, b)| (a, Some(b))).unwrap_or((s.trim(), None));
    let ip: IpAddr = ip.parse().map_err(|_| anyhow::anyhow!("guest_networks: {s:?} isn't an address/prefix"))?;
    let max = if ip.is_ipv4() { 32 } else { 128 };
    let bits = match bits {
        Some(b) => b.parse::<u8>().ok().filter(|b| *b <= max).ok_or_else(|| anyhow::anyhow!("guest_networks: bad prefix in {s:?}"))?,
        None => max,
    };
    Ok((ip, bits))
}

fn in_net(ip: IpAddr, (net, bits): (IpAddr, u8)) -> bool {
    match (ip.to_canonical(), net) {
        (IpAddr::V4(a), IpAddr::V4(n)) => {
            let m = if bits == 0 { 0 } else { u32::MAX << (32 - bits) };
            u32::from(a) & m == u32::from(n) & m
        }
        (IpAddr::V6(a), IpAddr::V6(n)) => {
            let m = if bits == 0 { 0 } else { u128::MAX << (128 - bits) };
            u128::from(a) & m == u128::from(n) & m
        }
        _ => false,
    }
}

/// Whether this address is on the home network (`guest_networks`).
pub fn home_network(ip: Option<IpAddr>) -> bool {
    ip.is_some_and(|ip| cfg().guest_nets.iter().any(|n| in_net(ip, *n)))
}

/// Guests allowed (Settings → Users and roles; on unless switched off).
pub fn guests_on(settings: &Settings) -> bool {
    settings.kv("guests").as_deref() != Some("0")
}

// ---- who is asking

#[derive(Debug, Clone)]
pub enum Who {
    /// Not logged in, and not allowed in as a guest.
    Nobody,
    /// No users and no key: everyone may do everything (as before).
    Open,
    /// No users yet; the shared key was given.
    Key,
    /// A person (`session`: "web", "pin" or "api").
    User { user: User, session: String },
    /// A listener who hasn't logged in (home network, guests on).
    Guest,
    /// A bridge, kiosk screen, endpoint or app speaker.
    Device { id: Option<i64>, label: String },
}

impl Who {
    /// May manage users, devices and access (before there are users: whoever is let in).
    pub fn is_admin(&self) -> bool {
        match self {
            Who::Open | Who::Key => true,
            Who::User { user, .. } => user.role == Role::Admin,
            _ => false,
        }
    }
    pub fn user(&self) -> Option<&User> {
        match self {
            Who::User { user, .. } => Some(user),
            _ => None,
        }
    }
    fn json(&self) -> Value {
        match self {
            Who::Nobody => Value::Null,
            Who::Open => json!({ "kind": "open" }),
            Who::Key => json!({ "kind": "key" }),
            Who::User { user, session } => json!({ "kind": "user", "user": user, "session": session }),
            Who::Guest => json!({ "kind": "guest", "role": "listener" }),
            Who::Device { label, .. } => json!({ "kind": "device", "label": label }),
        }
    }
}

fn cookie_value(headers: &HeaderMap, name: &str) -> Option<String> {
    for c in headers.get_all(header::COOKIE).iter().filter_map(|v| v.to_str().ok()) {
        for part in c.split(';') {
            if let Some(v) = part.trim().strip_prefix(name).and_then(|r| r.strip_prefix('=')) {
                if !v.is_empty() {
                    return Some(v.to_string());
                }
            }
        }
    }
    None
}

/// The key or token presented with a request: `Authorization: Bearer`, the key cookie, or `?key=`.
pub fn presented(headers: &HeaderMap, query: Option<&str>) -> Option<String> {
    if let Some(v) = headers.get(header::AUTHORIZATION).and_then(|v| v.to_str().ok()) {
        if let Some(k) = v.strip_prefix("Bearer ") {
            return Some(k.trim().to_string());
        }
    }
    if let Some(k) = cookie_value(headers, COOKIE) {
        return Some(k);
    }
    query?.split('&').find_map(|p| p.strip_prefix("key=")).map(|k| k.to_string())
}

fn is_shared_key(k: &str) -> bool {
    cfg().access_key.as_deref().is_some_and(|key| same(k, key))
}

/// A device's credential: a device token, the shared key or a bridge's kiosk token.
fn device_for(settings: &Settings, k: &str) -> Option<Who> {
    if let Some(d) = users::device_by_token(settings, k) {
        return Some(Who::Device { id: Some(d.id), label: d.label });
    }
    if is_shared_key(k) {
        return Some(Who::Device { id: None, label: "shared access key".into() });
    }
    if crate::bridge::kiosk_token_valid(k) {
        return Some(Who::Device { id: None, label: "kiosk screen".into() });
    }
    None
}

pub fn resolve(settings: &Settings, headers: &HeaderMap, query: Option<&str>, peer: Option<IpAddr>) -> Who {
    let given = presented(headers, query);
    if !users::any(settings) {
        return match &cfg().access_key {
            None => Who::Open,
            Some(_) => match given.as_deref() {
                Some(k) if is_shared_key(k) => Who::Key,
                Some(k) if crate::bridge::kiosk_token_valid(k) => Who::Device { id: None, label: "kiosk screen".into() },
                _ => Who::Nobody,
            },
        };
    }
    if let Some((user, session)) = cookie_value(headers, SESSION).and_then(|t| users::session_user(settings, &t)) {
        return Who::User { user, session };
    }
    if let Some(k) = given.as_deref() {
        if let Some((user, session)) = users::session_user(settings, k).filter(|(_, kind)| kind == "api" || kind == crate::links::KIND) {
            return Who::User { user, session };
        }
        if let Some(d) = device_for(settings, k) {
            return d;
        }
    }
    if guests_on(settings) && home_network(peer) {
        return Who::Guest;
    }
    Who::Nobody
}

/// Whether an endpoint or bridge may connect (HEP hello): with the shared key configured, it
/// needs the key or a device token; with users but no key, a device token or the home network;
/// otherwise anyone, as before.
pub fn device_ok(settings: &Settings, key: Option<&str>, peer: IpAddr) -> bool {
    let valid = key.is_some_and(|k| is_shared_key(k) || users::device_by_token(settings, k).is_some());
    if cfg().access_key.is_some() {
        return valid;
    }
    !users::any(settings) || valid || home_network(Some(peer))
}

/// Whether logging in is on (a key or users): kiosk screens then get a token.
pub fn login_required(settings: &Settings) -> bool {
    cfg().access_key.is_some() || users::any(settings)
}

/// Who someone is for votes and turns in party mode: a person by their id, a guest by their
/// address, a device by its token.
pub fn voter_key(who: &Who, peer: Option<IpAddr>) -> String {
    let ip = peer.map_or_else(|| "?".into(), |p| p.to_canonical().to_string());
    match who {
        Who::User { user, .. } => format!("u:{}", user.id),
        Who::Device { id: Some(id), .. } => format!("d:{id}"),
        Who::Device { label, .. } => format!("d:{label}"),
        _ => format!("g:{ip}"),
    }
}

fn peer_of(req: &Request) -> Option<IpAddr> {
    req.extensions().get::<ConnectInfo<SocketAddr>>().map(|c| c.0.ip())
}

/// Works out who is asking for every `/api/*` request (handlers read it as `Extension<Who>`)
/// and turns away nobody, except on the few routes the login page needs.
pub async fn guard(State(s): State<AppState>, mut req: Request, next: Next) -> Response {
    let path = req.uri().path();
    if !path.starts_with("/api/") {
        return next.run(req).await;
    }
    // the Spotify login's return (checked by its one-time state; no cookie comes along on a
    // navigation from Spotify's site), the Spotify devices' player pages (checked by each
    // device's secret key), and linked apps asking and polling before they have a token
    // (crate::links)
    let open = matches!(path, "/api/login" | "/api/login/sso" | "/api/logout" | "/api/status" | "/api/me" | "/api/setup" | "/api/spotify/callback")
        || (path.starts_with("/api/spotify/devices/") && path.ends_with("/socket"))
        || (path == "/api/links" && req.method() == axum::http::Method::POST)
        || (path.starts_with("/api/links/") && req.method() == axum::http::Method::GET && path.matches('/').count() == 3);
    // made by the server on someone's behalf (undo in the change log)
    let who = match req.extensions().get::<crate::changelog::Internal>() {
        Some(i) => i.0.clone(),
        None => resolve(s.zones.settings(), req.headers(), req.uri().query(), peer_of(&req)),
    };
    if matches!(who, Who::Nobody) && !open {
        let users = users::any(s.zones.settings());
        let msg = if users { "please log in" } else { "access key required" };
        return (StatusCode::UNAUTHORIZED, Json(json!({ "error": msg, "auth": true, "users": users }))).into_response();
    }
    // a built-in plugin switched off in Settings → Plugins: its routes are gone
    if let Some(b) = crate::builtins::blocked_by(path) {
        return (StatusCode::CONFLICT, Json(json!({ "error": format!("{} is switched off (Settings → Plugins)", b.name), "builtin": b.id }))).into_response();
    }
    // what the route needs (by its pattern; see crate::permissions)
    if let Some(mp) = req.extensions().get::<axum::extract::MatchedPath>() {
        if let crate::permissions::Need::Cap(cap) = crate::permissions::route_need(req.method(), mp.as_str()) {
            if !crate::permissions::allowed(s.zones.settings(), &who, cap) {
                return (StatusCode::FORBIDDEN, Json(json!({ "error": crate::permissions::refusal(cap), "need": cap }))).into_response();
            }
        }
        // zone limits: speakers someone may only look at (multi-user phase 7)
        let write = !matches!(*req.method(), axum::http::Method::GET | axum::http::Method::HEAD);
        if write {
            let path = req.uri().path();
            let refused = if let Some(zone) = crate::zonelimits::zone_in_path(mp.as_str(), path) {
                crate::zonelimits::require_control(&s, &who, &zone).err()
            } else if let Some(out) = crate::zonelimits::output_in_path(mp.as_str(), path) {
                crate::zonelimits::require_output(&s, &who, &out, None).err()
            } else {
                None
            };
            if let Some(e) = refused {
                return (e.0, Json(json!({ "error": e.1, "limit": true }))).into_response();
            }
        }
    }
    req.extensions_mut().insert(who);
    next.run(req).await
}

fn forbidden(msg: &str) -> ApiError {
    ApiError(StatusCode::FORBIDDEN, msg.into())
}

fn admin(who: &Who) -> Result<(), ApiError> {
    if who.is_admin() { Ok(()) } else { Err(forbidden("only admins can do that")) }
}

fn set_cookie(name: &str, value: &str, max_age: i64) -> HeaderValue {
    HeaderValue::from_str(&format!("{name}={value}; Path=/; HttpOnly; SameSite=Strict; Max-Age={max_age}")).unwrap_or_else(|_| HeaderValue::from_static("hearth_key=; Path=/; Max-Age=0"))
}

// ---- failed logins, per address: each is slowed down; ten in 15 minutes lock the address out
//      for the rest of that window (a wrong PIN counts double).

const WINDOW: Duration = Duration::from_secs(15 * 60);
const MAX_FAILS: u32 = 10;

fn fails() -> &'static Mutex<HashMap<IpAddr, (u32, Instant)>> {
    static F: OnceLock<Mutex<HashMap<IpAddr, (u32, Instant)>>> = OnceLock::new();
    F.get_or_init(Default::default)
}

/// Seconds until this address may try again, if it is locked out.
fn locked(ip: IpAddr) -> Option<u64> {
    let mut f = fails().lock();
    f.retain(|_, (_, since)| since.elapsed() < WINDOW);
    f.get(&ip).filter(|(n, _)| *n >= MAX_FAILS).map(|(_, since)| WINDOW.saturating_sub(since.elapsed()).as_secs().max(1))
}

async fn failed(ip: IpAddr, weight: u32) {
    {
        let mut f = fails().lock();
        let e = f.entry(ip).or_insert((0, Instant::now()));
        e.0 += weight;
    }
    tokio::time::sleep(Duration::from_millis(600)).await;
}

fn too_many(secs: u64) -> Response {
    let mins = secs.div_ceil(60);
    let mut res = (StatusCode::TOO_MANY_REQUESTS, Json(json!({ "error": format!("too many wrong attempts; try again in {mins} minute{}", if mins == 1 { "" } else { "s" }), "retry_after": secs })))
        .into_response();
    res.headers_mut().insert(header::RETRY_AFTER, HeaderValue::from(secs));
    res
}

fn label_from(headers: &HeaderMap) -> String {
    let ua = headers.get(header::USER_AGENT).and_then(|v| v.to_str().ok()).unwrap_or("");
    let browser = ["Firefox", "Edg", "Chrome", "Safari"].into_iter().find(|b| ua.contains(b)).map(|b| if b == "Edg" { "Edge" } else { b });
    let os = [("Android", "Android"), ("iPhone", "iPhone"), ("iPad", "iPad"), ("Windows", "Windows"), ("Mac OS", "Mac"), ("Linux", "Linux")].into_iter().find(|(k, _)| ua.contains(k)).map(|(_, v)| v);
    match (browser, os) {
        (Some(b), Some(o)) => format!("{b} on {o}"),
        (Some(b), None) => b.to_string(),
        (None, Some(o)) => o.to_string(),
        _ => ua.chars().take(40).collect(),
    }
}

// ---- login, logout, setup, me

#[derive(Deserialize)]
pub struct LoginBody {
    key: Option<String>,
    name: Option<String>,
    password: Option<String>,
    pin: Option<String>,
}

fn logged_in(user: &User, token: &str, ttl: i64) -> Response {
    let mut res = Json(json!({ "user": user })).into_response();
    res.headers_mut().insert(header::SET_COOKIE, set_cookie(SESSION, token, ttl));
    // a login lifts the single sign-on pause of an earlier logout
    res.headers_mut().append(header::SET_COOKIE, set_cookie(SSO_PAUSE, "", 0));
    res
}

/// How a FreeIPA password login went.
enum IpaLogin {
    In(User),
    /// The right password, but FreeIPA or Hearth doesn't let them in (the message says why).
    Refused(String),
    /// Wrong password or unknown uid: local accounts are tried.
    Wrong,
    /// FreeIPA can't be reached; `linked`: the name belongs to a linked account (which then
    /// can't log in).
    Unavailable {
        linked: bool,
        why: String,
    },
}

fn ipa_password(settings: &Settings, ipa: &crate::ipa::Ipa, uid: &str, password: &str) -> IpaLogin {
    use crate::ipa::{Check, Person, admit};
    let person = match ipa.dir.check_password(uid, password) {
        Check::Ok(p) => p,
        Check::Locked => Person { uid: uid.to_string(), groups: vec![], locked: true },
        Check::Wrong => return IpaLogin::Wrong,
        Check::Unavailable(why) => {
            let linked = settings.conn().query_row("SELECT 1 FROM users WHERE ipa_uid = ?1", [uid], |_| Ok(())).is_ok();
            return IpaLogin::Unavailable { linked, why };
        }
    };
    match admit(settings, &ipa.cfg, &person) {
        Ok(Ok(u)) => IpaLogin::In(u),
        Ok(Err(r)) => IpaLogin::Refused(r.message(&ipa.cfg)),
        Err(e) => IpaLogin::Unavailable { linked: true, why: format!("{e:#}") },
    }
}

/// Single sign-on (`GET /api/login/sso`): a browser's Kerberos ticket (HTTP Negotiate) logs its
/// person in. Without a ticket: 401 with `WWW-Authenticate: Negotiate`, which a browser allowed
/// to use Kerberos for this host answers by itself; others hand the 401 to the page, which shows
/// the login form.
pub async fn login_sso(State(s): State<AppState>, ConnectInfoOpt(peer): ConnectInfoOpt, headers: HeaderMap) -> Response {
    let Some(ipa) = crate::ipa::get().filter(|i| i.acceptor.is_some()) else {
        return not_found_msg("single sign-on isn't set up");
    };
    let ip = peer.unwrap_or(IpAddr::from([0, 0, 0, 0]));
    if let Some(secs) = locked(ip) {
        return too_many(secs);
    }
    let token = headers.get(header::AUTHORIZATION).and_then(|v| v.to_str().ok()).and_then(|v| v.strip_prefix("Negotiate ")).map(str::trim).filter(|t| !t.is_empty());
    let Some(token) = token else {
        let mut res = (StatusCode::UNAUTHORIZED, Json(json!({ "error": "this browser sent no Kerberos ticket", "sso": true }))).into_response();
        res.headers_mut().insert(header::WWW_AUTHENTICATE, HeaderValue::from_static("Negotiate"));
        return res;
    };
    use base64::Engine;
    let Ok(raw) = base64::engine::general_purpose::STANDARD.decode(token) else {
        failed(ip, 1).await;
        return (StatusCode::UNAUTHORIZED, Json(json!({ "error": "that isn't a Kerberos ticket" }))).into_response();
    };
    let settings = s.zones.settings().clone();
    let r = tokio::task::spawn_blocking(move || sso_admit(&settings, &ipa, &raw)).await.unwrap_or_else(|e| Sso::Unavailable(e.to_string()));
    match r {
        Sso::In(user, output) => {
            fails().lock().remove(&ip);
            match users::new_session(s.zones.settings(), user.id, "web", &label_from(&headers), Some(users::WEB_TTL)) {
                Ok(token) => {
                    let mut res = logged_in(&user, &token, users::WEB_TTL);
                    if let Some(o) = output.and_then(|o| HeaderValue::from_str(&format!("Negotiate {}", base64::engine::general_purpose::STANDARD.encode(o))).ok()) {
                        res.headers_mut().insert(header::WWW_AUTHENTICATE, o);
                    }
                    res
                }
                Err(e) => ApiError::from(e).into_response(),
            }
        }
        Sso::BadTicket(why) => {
            tracing::warn!("single sign-on: a ticket wasn't accepted: {why}");
            failed(ip, 1).await;
            (StatusCode::UNAUTHORIZED, Json(json!({ "error": "your Kerberos ticket wasn't accepted" }))).into_response()
        }
        Sso::Refused(msg) => (StatusCode::FORBIDDEN, Json(json!({ "error": msg, "ipa": true }))).into_response(),
        Sso::Unavailable(why) => {
            tracing::warn!("single sign-on: FreeIPA can't be reached: {why}");
            ApiError(StatusCode::SERVICE_UNAVAILABLE, "FreeIPA can't be reached; log in with your password".into()).into_response()
        }
    }
}

enum Sso {
    In(User, Option<Vec<u8>>),
    BadTicket(String),
    Refused(String),
    Unavailable(String),
}

fn sso_admit(settings: &Settings, ipa: &crate::ipa::Ipa, token: &[u8]) -> Sso {
    let Some(acceptor) = &ipa.acceptor else { return Sso::Unavailable("no acceptor".into()) };
    let acc = match acceptor.accept(token) {
        Ok(a) => a,
        Err(e) => return Sso::BadTicket(format!("{e:#}")),
    };
    let (who, realm) = acc.principal.rsplit_once('@').unwrap_or((acc.principal.as_str(), ""));
    if !realm.eq_ignore_ascii_case(&ipa.cfg.realm) || who.contains('/') {
        return Sso::BadTicket(format!("{} isn't a person of {}", acc.principal, ipa.cfg.realm));
    }
    let Some(uid) = crate::ipa::uid_of(who, &ipa.cfg.realm) else { return Sso::BadTicket(format!("{} can't be a Hearth name", acc.principal)) };
    let person = match ipa.dir.lookup(&uid) {
        Ok(Some(p)) => p,
        Ok(None) => crate::ipa::Person { uid: uid.clone(), groups: vec![], locked: true },
        Err(e) => return Sso::Unavailable(format!("{e:#}")),
    };
    match crate::ipa::admit(settings, &ipa.cfg, &person) {
        Ok(Ok(u)) => Sso::In(u, acc.output),
        Ok(Err(r)) => Sso::Refused(r.message(&ipa.cfg)),
        Err(e) => Sso::Unavailable(format!("{e:#}")),
    }
}

fn not_found_msg(msg: &str) -> Response {
    (StatusCode::NOT_FOUND, Json(json!({ "error": msg }))).into_response()
}

pub async fn login(State(s): State<AppState>, ConnectInfoOpt(peer): ConnectInfoOpt, headers: HeaderMap, Json(b): Json<LoginBody>) -> Response {
    let settings = s.zones.settings();
    let ip = peer.unwrap_or(IpAddr::from([0, 0, 0, 0]));
    if let Some(secs) = locked(ip) {
        return too_many(secs);
    }
    // the old way: the shared key (before users), or a bridge screen's kiosk token
    if let Some(given) = b.key.as_deref().map(str::trim) {
        let ok = crate::bridge::kiosk_token_valid(given) || (!users::any(settings) && is_shared_key(given));
        if cfg().access_key.is_none() && !users::any(settings) {
            return StatusCode::NO_CONTENT.into_response();
        }
        if !ok {
            failed(ip, 1).await;
            let msg = if users::any(settings) { "log in with your name and password" } else { "wrong access key" };
            return (StatusCode::UNAUTHORIZED, Json(json!({ "error": msg }))).into_response();
        }
        let mut res = StatusCode::NO_CONTENT.into_response();
        res.headers_mut().insert(header::SET_COOKIE, set_cookie(COOKIE, given, 365 * 24 * 3600));
        return res;
    }
    let Some(name) = b.name.as_deref().filter(|n| !n.trim().is_empty()) else {
        return ApiError(StatusCode::BAD_REQUEST, "name and password needed".into()).into_response();
    };
    if b.pin.is_some() && b.password.is_none() && !home_network(peer) {
        return forbidden("the PIN only works on the home network; log in with your password").into_response();
    }
    // FreeIPA first (plan/freeipa-login.md): a password login with a name that can be a uid
    let mut ipa_refusal: Option<String> = None;
    if let (Some(ipa), Some(pw)) = (crate::ipa::get(), b.password.clone())
        && let Some(uid) = crate::ipa::uid_of(name, &ipa.cfg.realm)
    {
        let st = settings.clone();
        match tokio::task::spawn_blocking(move || ipa_password(&st, &ipa, &uid, &pw)).await {
            Ok(IpaLogin::In(user)) => {
                fails().lock().remove(&ip);
                return match users::new_session(settings, user.id, "web", &label_from(&headers), Some(users::WEB_TTL)) {
                    Ok(token) => logged_in(&user, &token, users::WEB_TTL),
                    Err(e) => ApiError::from(e).into_response(),
                };
            }
            Ok(IpaLogin::Refused(msg)) => ipa_refusal = Some(msg),
            Ok(IpaLogin::Unavailable { linked: true, why }) => {
                tracing::warn!("FreeIPA can't be reached for a login: {why}");
                return ApiError(StatusCode::SERVICE_UNAVAILABLE, "FreeIPA can't be reached; try again in a moment".into()).into_response();
            }
            Ok(IpaLogin::Unavailable { linked: false, why }) => tracing::warn!("FreeIPA can't be reached; only local accounts now: {why}"),
            _ => {}
        }
    }
    let (n, pw, pin) = (name.to_string(), b.password.clone(), b.pin.clone());
    let settings2 = s.zones.settings().clone();
    let user = tokio::task::spawn_blocking(move || users::check_login(&settings2, &n, pw.as_deref(), pin.as_deref())).await.ok().flatten();
    let Some(user) = user else {
        if let Some(msg) = ipa_refusal {
            // the right FreeIPA password, but not let in (group, locked): no slow-down
            return (StatusCode::FORBIDDEN, Json(json!({ "error": msg, "ipa": true }))).into_response();
        }
        failed(ip, if b.password.is_some() { 1 } else { 2 }).await;
        let what = if b.password.is_some() { "name or password" } else { "PIN" };
        return (StatusCode::UNAUTHORIZED, Json(json!({ "error": format!("wrong {what}") }))).into_response();
    };
    fails().lock().remove(&ip);
    let (kind, ttl) = if b.password.is_some() { ("web", users::WEB_TTL) } else { ("pin", users::PIN_TTL) };
    match users::new_session(settings, user.id, kind, &label_from(&headers), Some(ttl)) {
        Ok(token) => logged_in(&user, &token, ttl),
        Err(e) => ApiError::from(e).into_response(),
    }
}

pub async fn logout(State(s): State<AppState>, headers: HeaderMap) -> Response {
    let mut res = StatusCode::NO_CONTENT.into_response();
    // A person's session ends (a kiosk screen stays logged in as the device); otherwise the old
    // key cookie goes.
    if let Some(t) = cookie_value(&headers, SESSION) {
        users::end_session(s.zones.settings(), &t);
        res.headers_mut().insert(header::SET_COOKIE, set_cookie(SESSION, "", 0));
        // logging out doesn't log straight back in by single sign-on (the login page offers it)
        if crate::ipa::get().is_some_and(|i| i.acceptor.is_some()) {
            res.headers_mut().append(header::SET_COOKIE, set_cookie(SSO_PAUSE, "off", 365 * 24 * 3600));
        }
    } else {
        res.headers_mut().insert(header::SET_COOKIE, set_cookie(COOKIE, "", 0));
    }
    res
}

#[derive(Deserialize)]
pub struct SetupBody {
    name: String,
    password: String,
    pin: Option<String>,
}

/// Create the first admin (only while there are no users, and only for whoever may use Hearth
/// now: anyone on an open server, the key holder otherwise). Logs them in.
pub async fn setup(State(s): State<AppState>, Extension(who): Extension<Who>, headers: HeaderMap, Json(b): Json<SetupBody>) -> Response {
    static ONE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let _g = ONE.lock().await;
    let settings = s.zones.settings().clone();
    if users::any(&settings) {
        return ApiError(StatusCode::CONFLICT, "there is already an admin; log in".into()).into_response();
    }
    if !matches!(who, Who::Open | Who::Key) {
        return (StatusCode::UNAUTHORIZED, Json(json!({ "error": "access key required", "auth": true }))).into_response();
    }
    let label = label_from(&headers);
    let r = blocking(move || {
        let u = users::create(&settings, &b.name, Role::Admin, &b.password, b.pin.as_deref().filter(|p| !p.is_empty()))?;
        let t = users::new_session(&settings, u.id, "web", &label, Some(users::WEB_TTL))?;
        Ok((u, t))
    })
    .await;
    match r {
        Ok((u, t)) => {
            tracing::info!("first admin created ({}); logins are on", u.name);
            migrate_favorites(&s.lib, s.zones.settings());
            logged_in(&u, &t, users::WEB_TTL)
        }
        Err(e) => e.into_response(),
    }
}

/// Who this is, and what the login page needs: whether there are users, whether guests may
/// come in from here, and who can switch in with a PIN here.
pub async fn me(State(s): State<AppState>, Extension(who): Extension<Who>, ConnectInfoOpt(peer): ConnectInfoOpt, headers: HeaderMap) -> ApiResult<Value> {
    let settings = s.zones.settings();
    let any = users::any(settings);
    let home = home_network(peer);
    let mode = if any {
        "users"
    } else if cfg().access_key.is_some() {
        "key"
    } else {
        "open"
    };
    let pin_users: Vec<Value> = if any && home { users::with_pin(settings)?.into_iter().map(|u| json!({ "id": u.id, "name": u.name, "color": u.color })).collect() } else { vec![] };
    Ok(Json(json!({
        "mode": mode,
        "setup": !any,
        "who": who.json(),
        "admin": who.is_admin(),
        "can": crate::permissions::abilities(settings, &who),
        "prefs": who.user().map(|u| prefs_of(settings, u.id)),
        "voter": voter_key(&who, peer),
        "guests": any && guests_on(settings),
        "guest_here": any && guests_on(settings) && home,
        "pin_users": pin_users,
        // FreeIPA (plan/freeipa-login.md): logins with the FreeIPA password; single sign-on on,
        // and paused on this browser by a logout
        "ipa": any && crate::ipa::get().is_some(),
        "sso": any && crate::ipa::get().is_some_and(|i| i.acceptor.is_some()),
        "sso_paused": cookie_value(&headers, SSO_PAUSE).is_some_and(|v| v == "off"),
        // zone limits that apply to this person, per speaker (multi-user phase 7)
        "limits": crate::zonelimits::for_me(settings, &who),
    })))
}

// ---- what follows a person from device to device: their zone and appearance profile

fn prefs_of(settings: &Settings, user: i64) -> Value {
    settings.kv(&format!("prefs:{user}")).and_then(|j| serde_json::from_str(&j).ok()).unwrap_or_else(|| json!({}))
}

#[derive(Deserialize)]
pub struct PrefsBody {
    zone: Option<String>,
    profile: Option<String>,
}

/// Remember the zone and appearance profile someone uses (a device follows whoever logs in).
pub async fn me_prefs(State(s): State<AppState>, Extension(who): Extension<Who>, Json(b): Json<PrefsBody>) -> ApiResult<Value> {
    let u = me_user(&who)?;
    let settings = s.zones.settings();
    let mut p = prefs_of(settings, u.id);
    for (k, v) in [("zone", b.zone), ("profile", b.profile)] {
        if let Some(v) = v.filter(|v| v.len() <= 200) {
            p[k] = json!(v);
        }
    }
    settings.set_kv(&format!("prefs:{}", u.id), &p.to_string())?;
    Ok(Json(p))
}

/// Favourites became per person: the household's (from before accounts) are copied once to the
/// first admin, so they stay theirs; guests keep seeing the household's.
pub fn migrate_favorites(lib: &crate::library::Library, settings: &Settings) {
    if settings.kv("favorites_per_person").is_some() {
        return;
    }
    let Some(admin) = users::list(settings).ok().and_then(|l| l.into_iter().filter(|u| u.role == Role::Admin).min_by_key(|u| u.id)) else { return };
    match lib.copy_favorites(0, admin.id) {
        Ok(n) => {
            tracing::info!("favourites are per person now: {n} copied to {}", admin.name);
            let _ = settings.set_kv("favorites_per_person", "1");
        }
        Err(e) => tracing::warn!("copying favourites: {e:#}"),
    }
}

#[derive(Deserialize)]
pub struct MeChange {
    current_password: Option<String>,
    password: Option<String>,
    #[serde(default, deserialize_with = "double_option")]
    pin: Option<Option<String>>,
    #[serde(default, deserialize_with = "double_option")]
    color: Option<Option<String>>,
}

fn double_option<'de, D: serde::Deserializer<'de>, T: Deserialize<'de>>(d: D) -> Result<Option<Option<T>>, D::Error> {
    Ok(Some(Option::deserialize(d)?))
}

fn me_user(who: &Who) -> Result<&User, ApiError> {
    who.user().ok_or_else(|| forbidden("log in first"))
}

/// Change your own password (needs the current one; your other logins end), PIN or colour.
pub async fn me_update(State(s): State<AppState>, Extension(who): Extension<Who>, headers: HeaderMap, Json(b): Json<MeChange>) -> ApiResult<Value> {
    let u = me_user(&who)?.clone();
    let settings = s.zones.settings().clone();
    if b.password.is_some() && u.ipa.is_some() {
        return Err(ApiError(StatusCode::BAD_REQUEST, "your password is your FreeIPA password; change it in FreeIPA".into()));
    }
    if b.password.is_some() {
        let (name, cur) = (u.name.clone(), b.current_password.clone().unwrap_or_default());
        let st = settings.clone();
        if blocking(move || Ok(users::check_login(&st, &name, Some(&cur), None))).await?.is_none() {
            tokio::time::sleep(Duration::from_millis(600)).await;
            return Err(ApiError(StatusCode::FORBIDDEN, "your current password isn't right".into()));
        }
    }
    let keep = cookie_value(&headers, SESSION).map(|t| users::token_hash(&t));
    let ch = users::Change { password: b.password.clone(), pin: b.pin, color: b.color, ..Default::default() };
    let pw_changed = b.password.is_some();
    let user = blocking(move || {
        let user = users::update(&settings, u.id, &ch)?;
        if pw_changed {
            let c = settings.conn();
            c.execute("DELETE FROM sessions WHERE user_id = ?1 AND kind != 'api' AND hash IS NOT ?2", rusqlite::params![u.id, keep])?;
        }
        Ok(user)
    })
    .await?;
    let _ = s.events.send(crate::events::Event::PeopleChanged);
    Ok(Json(json!(user)))
}

// ---- avatars and the people list (multi-user phase 8)

/// Everyone's name, colour and picture version, for "added by" and the activity feed (anyone
/// let in; no roles or logins).
pub async fn people(State(s): State<AppState>) -> ApiResult<Value> {
    let list: Vec<Value> = users::list(s.zones.settings())?.into_iter().map(|u| json!({ "id": u.id, "name": u.name, "color": u.color, "avatar": u.avatar })).collect();
    Ok(Json(json!(list)))
}

/// Someone's picture (anyone let in).
pub async fn avatar_get(State(s): State<AppState>, Path(id): Path<i64>) -> Response {
    match users::avatar(s.zones.settings(), id) {
        Ok(Some((mime, data))) => ([(header::CONTENT_TYPE, mime), (header::CACHE_CONTROL, "private, max-age=31536000".to_string())], data).into_response(),
        Ok(None) => not_found("picture").into_response(),
        Err(e) => ApiError::from(e).into_response(),
    }
}

fn set_avatar(s: &AppState, id: i64, body: &[u8]) -> ApiResult<Value> {
    let v = users::set_avatar(s.zones.settings(), id, body).map_err(|e| ApiError(StatusCode::BAD_REQUEST, e.to_string()))?;
    let _ = s.events.send(crate::events::Event::PeopleChanged);
    Ok(Json(json!({ "avatar": v })))
}

fn clear_avatar(s: &AppState, id: i64) -> Result<StatusCode, ApiError> {
    users::clear_avatar(s.zones.settings(), id)?;
    let _ = s.events.send(crate::events::Event::PeopleChanged);
    Ok(StatusCode::NO_CONTENT)
}

/// Your own picture (PNG, JPEG, WebP or GIF, at most 512 KB).
pub async fn my_avatar_put(State(s): State<AppState>, Extension(who): Extension<Who>, body: axum::body::Bytes) -> ApiResult<Value> {
    let id = me_user(&who)?.id;
    set_avatar(&s, id, &body)
}

pub async fn my_avatar_delete(State(s): State<AppState>, Extension(who): Extension<Who>) -> Result<StatusCode, ApiError> {
    let id = me_user(&who)?.id;
    clear_avatar(&s, id)
}

/// Someone else's picture: admins (or yourself).
pub async fn avatar_put(State(s): State<AppState>, Extension(who): Extension<Who>, Path(id): Path<i64>, body: axum::body::Bytes) -> ApiResult<Value> {
    if who.user().map(|u| u.id) != Some(id) {
        admin(&who)?;
    }
    set_avatar(&s, id, &body)
}

pub async fn avatar_delete(State(s): State<AppState>, Extension(who): Extension<Who>, Path(id): Path<i64>) -> Result<StatusCode, ApiError> {
    if who.user().map(|u| u.id) != Some(id) {
        admin(&who)?;
    }
    clear_avatar(&s, id)
}

pub async fn me_sessions(State(s): State<AppState>, Extension(who): Extension<Who>, headers: HeaderMap) -> ApiResult<Value> {
    let u = me_user(&who)?;
    let cur = cookie_value(&headers, SESSION).map(|t| users::token_hash(&t)[..16].to_string());
    let list: Vec<Value> = users::sessions(s.zones.settings(), u.id)?
        .into_iter()
        .map(|x| {
            let this = cur.as_deref() == Some(x.id.as_str());
            let mut v = json!(x);
            v["current"] = json!(this);
            v
        })
        .collect();
    Ok(Json(json!(list)))
}

pub async fn me_session_end(State(s): State<AppState>, Extension(who): Extension<Who>, Path(id): Path<String>) -> Result<StatusCode, ApiError> {
    let u = me_user(&who)?;
    if users::revoke(s.zones.settings(), u.id, None, Some(&id))? == 0 {
        return Err(not_found("session"));
    }
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
pub struct LabelBody {
    label: String,
}

/// An API token for scripts (shown once; works as `Authorization: Bearer`).
pub async fn me_token(State(s): State<AppState>, Extension(who): Extension<Who>, Json(b): Json<LabelBody>) -> ApiResult<Value> {
    let u = me_user(&who)?;
    let label = b.label.trim();
    if label.is_empty() || label.chars().count() > 80 {
        return Err(ApiError(StatusCode::BAD_REQUEST, "a token needs a name of 1–80 characters".into()));
    }
    let t = users::new_session(s.zones.settings(), u.id, "api", label, None)?;
    Ok(Json(json!({ "token": t })))
}

/// A device token for a device you're using (the Android app's speaker and controls).
pub async fn me_device(State(s): State<AppState>, Extension(who): Extension<Who>, Json(b): Json<LabelBody>) -> ApiResult<Value> {
    let u = me_user(&who)?;
    let (d, token) = users::new_device(s.zones.settings(), &b.label, Some(u.id))?;
    Ok(Json(json!({ "device": d, "token": token })))
}

// ---- admins: people, devices, guests

pub async fn users_list(State(s): State<AppState>, Extension(who): Extension<Who>) -> ApiResult<Value> {
    admin(&who)?;
    let settings = s.zones.settings();
    let list: Vec<Value> = users::list(settings)?
        .into_iter()
        .map(|u| {
            let n = users::sessions(settings, u.id).map(|l| l.len()).unwrap_or(0);
            let mut v = json!(u);
            v["sessions"] = json!(n);
            v
        })
        .collect();
    Ok(Json(json!(list)))
}

#[derive(Deserialize)]
pub struct NewUser {
    name: String,
    role: Role,
    password: String,
    pin: Option<String>,
}

pub async fn user_create(State(s): State<AppState>, Extension(who): Extension<Who>, Json(b): Json<NewUser>) -> ApiResult<Value> {
    admin(&who)?;
    let settings = s.zones.settings().clone();
    if !users::any(&settings) {
        return Err(ApiError(StatusCode::CONFLICT, "create the first admin first".into()));
    }
    let u = blocking(move || users::create(&settings, &b.name, b.role, &b.password, b.pin.as_deref().filter(|p| !p.is_empty()))).await?;
    Ok(Json(json!(u)))
}

fn last_admin(e: anyhow::Error) -> ApiError {
    if e.is::<users::LastAdmin>() { ApiError(StatusCode::CONFLICT, e.to_string()) } else { e.into() }
}

pub async fn user_update(State(s): State<AppState>, Extension(who): Extension<Who>, Path(id): Path<i64>, Json(ch): Json<users::Change>) -> ApiResult<Value> {
    admin(&who)?;
    let settings = s.zones.settings().clone();
    let u = tokio::task::spawn_blocking(move || users::update(&settings, id, &ch)).await.map_err(|e| ApiError(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?.map_err(last_admin)?;
    let _ = s.events.send(crate::events::Event::PeopleChanged);
    Ok(Json(json!(u)))
}

pub async fn user_delete(State(s): State<AppState>, Extension(who): Extension<Who>, Path(id): Path<i64>) -> Result<StatusCode, ApiError> {
    admin(&who)?;
    if who.user().is_some_and(|u| u.id == id) {
        return Err(ApiError(StatusCode::CONFLICT, "you can't delete yourself".into()));
    }
    if users::delete(s.zones.settings(), id).map_err(last_admin)? { Ok(StatusCode::NO_CONTENT) } else { Err(not_found("user")) }
}

pub async fn user_sessions(State(s): State<AppState>, Extension(who): Extension<Who>, Path(id): Path<i64>) -> ApiResult<Value> {
    admin(&who)?;
    Ok(Json(json!(users::sessions(s.zones.settings(), id)?)))
}

/// End all of a user's logins (and API tokens).
pub async fn user_sessions_end(State(s): State<AppState>, Extension(who): Extension<Who>, Path(id): Path<i64>) -> ApiResult<Value> {
    admin(&who)?;
    let n = users::revoke(s.zones.settings(), id, None, None)?;
    Ok(Json(json!({ "ended": n })))
}

pub async fn devices_list(State(s): State<AppState>, Extension(who): Extension<Who>) -> ApiResult<Value> {
    admin(&who)?;
    Ok(Json(json!(users::devices(s.zones.settings())?)))
}

pub async fn device_create(State(s): State<AppState>, Extension(who): Extension<Who>, Json(b): Json<LabelBody>) -> ApiResult<Value> {
    admin(&who)?;
    let (d, token) = users::new_device(s.zones.settings(), &b.label, None)?;
    Ok(Json(json!({ "device": d, "token": token })))
}

pub async fn device_delete(State(s): State<AppState>, Extension(who): Extension<Who>, Path(id): Path<i64>) -> Result<StatusCode, ApiError> {
    admin(&who)?;
    if users::delete_device(s.zones.settings(), id)? { Ok(StatusCode::NO_CONTENT) } else { Err(not_found("device")) }
}

fn access_json(settings: &Settings) -> Value {
    let nets: Vec<String> = cfg().guest_nets.iter().map(|(ip, b)| format!("{ip}/{b}")).collect();
    let ipa = crate::ipa::get()
        .map(|i| json!({ "server": i.cfg.url.host, "users_group": i.cfg.users_group, "admins_group": i.cfg.admins_group, "realm": i.cfg.realm, "sso": i.acceptor.is_some(), "check": i.can_lookup }));
    json!({ "guests": guests_on(settings), "guest_networks": nets, "access_key": cfg().access_key.is_some(), "ipa": ipa })
}

pub async fn access_get(State(s): State<AppState>, Extension(who): Extension<Who>) -> ApiResult<Value> {
    admin(&who)?;
    Ok(Json(access_json(s.zones.settings())))
}

#[derive(Deserialize)]
pub struct AccessBody {
    guests: bool,
}

pub async fn access_put(State(s): State<AppState>, Extension(who): Extension<Who>, Json(b): Json<AccessBody>) -> ApiResult<Value> {
    admin(&who)?;
    let settings = s.zones.settings();
    settings.set_kv("guests", if b.guests { "1" } else { "0" })?;
    Ok(Json(access_json(settings)))
}

/// The peer address when the server knows it (it does for the HTTP and HTTPS listeners).
pub struct ConnectInfoOpt(pub Option<IpAddr>);

impl<S: Send + Sync> axum::extract::FromRequestParts<S> for ConnectInfoOpt {
    type Rejection = std::convert::Infallible;
    async fn from_request_parts(parts: &mut axum::http::request::Parts, _: &S) -> Result<Self, Self::Rejection> {
        Ok(ConnectInfoOpt(parts.extensions.get::<ConnectInfo<SocketAddr>>().map(|c| c.0.ip())))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_and_networks() {
        assert!(same("abc", "abc") && !same("abc", "abd") && !same("abc", "abcd") && !same("", "a"));
        let mut h = HeaderMap::new();
        h.insert(header::COOKIE, HeaderValue::from_static("theme=x; hearth_session=sess; hearth_key=s3cret"));
        assert_eq!(presented(&h, None).as_deref(), Some("s3cret"));
        assert_eq!(cookie_value(&h, SESSION).as_deref(), Some("sess"));
        let mut h = HeaderMap::new();
        h.insert(header::AUTHORIZATION, HeaderValue::from_static("Bearer tok"));
        assert_eq!(presented(&h, Some("key=other")).as_deref(), Some("tok"));
        assert_eq!(presented(&HeaderMap::new(), Some("a=1&key=q")).as_deref(), Some("q"));
        let (a, b) = (random_token(), random_token());
        assert!(a.len() == 32 && a != b);

        let net = |s| parse_cidr(s).unwrap();
        let ip = |s: &str| s.parse::<IpAddr>().unwrap();
        assert!(in_net(ip("192.168.1.20"), net("192.168.0.0/16")) && !in_net(ip("192.169.1.20"), net("192.168.0.0/16")));
        assert!(in_net(ip("::ffff:10.1.2.3"), net("10.0.0.0/8")), "IPv4-mapped addresses count as IPv4");
        assert!(in_net(ip("fd12::1"), net("fc00::/7")) && !in_net(ip("2001:db8::1"), net("fc00::/7")));
        assert!(in_net(ip("1.2.3.4"), net("0.0.0.0/0")) && in_net(ip("10.0.0.1"), net("10.0.0.1")));
        assert!(parse_cidr("10.0.0.0/33").is_err() && parse_cidr("nope/8").is_err());
        assert!(home_network(Some(ip("127.0.0.1"))) && home_network(Some(ip("192.168.178.5"))) && !home_network(Some(ip("8.8.8.8"))) && !home_network(None));
        assert_eq!(
            label_from(&{
                let mut h = HeaderMap::new();
                h.insert(header::USER_AGENT, HeaderValue::from_static("Mozilla/5.0 (X11; Linux x86_64; rv:140.0) Gecko/20100101 Firefox/140.0"));
                h
            }),
            "Firefox on Linux"
        );
    }
}
