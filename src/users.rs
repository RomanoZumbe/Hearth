//! Users, sessions and device tokens (multi-user plan, phase 1). Kept in the settings database.
//!
//! - Passwords and PINs are stored only as Argon2id hashes.
//! - Session, API and device tokens are 256 random bits; only their SHA-256 is stored, so a copy
//!   of the database doesn't let anyone in.
//! - Until the first admin exists Hearth works as before (open, or with the shared access key);
//!   see `crate::auth`.

use std::sync::atomic::{AtomicU8, Ordering};

use anyhow::{Result, anyhow, bail};
use argon2::Argon2;
use argon2::password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};

use crate::settings::Settings;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    Admin,
    User,
    Listener,
}

impl Role {
    fn as_str(self) -> &'static str {
        match self {
            Role::Admin => "admin",
            Role::User => "user",
            Role::Listener => "listener",
        }
    }
    fn parse(s: &str) -> Role {
        match s {
            "admin" => Role::Admin,
            "user" => Role::User,
            _ => Role::Listener,
        }
    }
}

/// A person, as the API shows them (never with hashes).
#[derive(Debug, Clone, Serialize)]
pub struct User {
    pub id: i64,
    pub name: String,
    pub role: Role,
    /// Avatar colour (initials on it); picked from the id unless chosen.
    pub color: String,
    pub has_pin: bool,
    pub disabled: bool,
    pub created: i64,
    pub last_seen: Option<i64>,
    /// An uploaded picture: its version (when it was set), for `/api/users/{id}/avatar?v=`.
    /// Without one, initials on the colour.
    #[serde(default)]
    pub avatar: Option<i64>,
    /// Linked to this FreeIPA user (uid): no local password, logins checked by FreeIPA
    /// (`crate::ipa`).
    #[serde(default)]
    pub ipa: Option<String>,
}

/// Avatar colours, picked by id when none is chosen.
const COLORS: [&str; 8] = ["#d95926", "#3987e5", "#199e70", "#c98500", "#d55181", "#7a5cd6", "#0ca30c", "#2a9fb0"];

/// Session lifetimes.
pub const WEB_TTL: i64 = 365 * 24 * 3600;
pub const PIN_TTL: i64 = 30 * 24 * 3600;

pub(crate) fn create_tables(c: &Connection) -> rusqlite::Result<()> {
    c.execute_batch(
        "CREATE TABLE IF NOT EXISTS users (
             id        INTEGER PRIMARY KEY,
             name      TEXT NOT NULL UNIQUE COLLATE NOCASE,
             role      TEXT NOT NULL,          -- 'admin' | 'user' | 'listener'
             pw_hash   TEXT NOT NULL,          -- Argon2id (PHC string)
             pin_hash  TEXT,                   -- Argon2id, for the quick switch
             color     TEXT,
             disabled  INTEGER NOT NULL DEFAULT 0,
             created   INTEGER NOT NULL,       -- seconds since the epoch
             last_seen INTEGER
         );
         CREATE TABLE IF NOT EXISTS sessions (
             hash      TEXT PRIMARY KEY,       -- SHA-256 of the token
             user_id   INTEGER NOT NULL,
             kind      TEXT NOT NULL,          -- 'web' | 'pin' | 'api'
             label     TEXT NOT NULL DEFAULT '',
             created   INTEGER NOT NULL,
             last_seen INTEGER NOT NULL,
             expires   INTEGER                 -- NULL: until revoked (API tokens)
         );
         CREATE INDEX IF NOT EXISTS sessions_user ON sessions(user_id);
         CREATE TABLE IF NOT EXISTS avatars (
             user_id   INTEGER PRIMARY KEY,
             mime      TEXT NOT NULL,
             data      BLOB NOT NULL,
             updated   INTEGER NOT NULL        -- milliseconds since the epoch (the version)
         );
         CREATE TABLE IF NOT EXISTS device_tokens (
             id        INTEGER PRIMARY KEY,
             hash      TEXT NOT NULL UNIQUE,
             label     TEXT NOT NULL,
             owner     INTEGER,                -- the user who added it (NULL: an admin in Settings)
             created   INTEGER NOT NULL,
             last_used INTEGER
         );",
    )?;
    // FreeIPA (plan/freeipa-login.md): the linked uid, and whether FreeIPA turned the account off
    for col in ["ipa_uid TEXT", "ipa_off INTEGER NOT NULL DEFAULT 0"] {
        let name = col.split(' ').next().unwrap_or("");
        if !c.prepare(&format!("SELECT 1 FROM pragma_table_info('users') WHERE name = '{name}'"))?.exists([])? {
            c.execute_batch(&format!("ALTER TABLE users ADD COLUMN {col}"))?;
        }
    }
    c.execute_batch("CREATE UNIQUE INDEX IF NOT EXISTS users_ipa ON users(ipa_uid) WHERE ipa_uid IS NOT NULL")
}

fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

/// 256 random bits from the OS, as hex.
pub fn new_token() -> String {
    use ring::rand::SecureRandom;
    let mut b = [0u8; 32];
    ring::rand::SystemRandom::new().fill(&mut b).expect("system random");
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// SHA-256 of a token, as hex (what the database keeps).
pub fn token_hash(token: &str) -> String {
    ring::digest::digest(&ring::digest::SHA256, token.as_bytes()).as_ref().iter().map(|x| format!("{x:02x}")).collect()
}

pub fn hash_secret(secret: &str) -> Result<String> {
    use ring::rand::SecureRandom;
    let mut salt = [0u8; 16];
    ring::rand::SystemRandom::new().fill(&mut salt).map_err(|_| anyhow!("system random"))?;
    let salt = SaltString::encode_b64(&salt).map_err(|e| anyhow!("{e}"))?;
    Ok(Argon2::default().hash_password(secret.as_bytes(), &salt).map_err(|e| anyhow!("{e}"))?.to_string())
}

pub fn verify_secret(hash: &str, secret: &str) -> bool {
    PasswordHash::new(hash).is_ok_and(|h| Argon2::default().verify_password(secret.as_bytes(), &h).is_ok())
}

/// A hash to check against when the name is unknown, so a wrong name takes as long as a
/// wrong password.
fn dummy_hash() -> &'static str {
    static H: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    H.get_or_init(|| hash_secret("not a password").unwrap_or_default())
}

pub fn check_name(name: &str) -> Result<String> {
    let n = name.trim();
    if n.is_empty() || n.chars().count() > 40 {
        bail!("a name needs 1–40 characters");
    }
    Ok(n.to_string())
}

pub fn check_password(pw: &str) -> Result<()> {
    if pw.chars().count() < 6 {
        bail!("a password needs at least 6 characters");
    }
    if pw.len() > 256 {
        bail!("that password is too long");
    }
    Ok(())
}

pub fn check_pin(pin: &str) -> Result<()> {
    if !(4..=6).contains(&pin.len()) || !pin.bytes().all(|b| b.is_ascii_digit()) {
        bail!("a PIN has 4–6 digits");
    }
    Ok(())
}

// ---- whether there are users at all (asked on every request; cached)

static ANY: AtomicU8 = AtomicU8::new(2); // 0 no, 1 yes, 2 unknown

/// Whether any user exists (then logins are on).
pub fn any(settings: &Settings) -> bool {
    match ANY.load(Ordering::Relaxed) {
        0 => false,
        1 => true,
        _ => {
            let n: i64 = settings.conn().query_row("SELECT COUNT(*) FROM users", [], |r| r.get(0)).unwrap_or(0);
            ANY.store((n > 0) as u8, Ordering::Relaxed);
            n > 0
        }
    }
}

fn forget_any() {
    ANY.store(2, Ordering::Relaxed);
}

// ---- users

const USER_COLS: &str = "id, name, role, color, pin_hash IS NOT NULL, disabled, created, last_seen, (SELECT updated FROM avatars WHERE user_id = users.id), ipa_uid";

fn row_user(r: &rusqlite::Row) -> rusqlite::Result<User> {
    let id: i64 = r.get(0)?;
    let color: Option<String> = r.get(3)?;
    Ok(User {
        id,
        name: r.get(1)?,
        role: Role::parse(&r.get::<_, String>(2)?),
        color: color.unwrap_or_else(|| COLORS[(id.unsigned_abs() as usize) % COLORS.len()].to_string()),
        has_pin: r.get(4)?,
        disabled: r.get::<_, i64>(5)? != 0,
        created: r.get(6)?,
        last_seen: r.get(7)?,
        avatar: r.get(8)?,
        ipa: r.get(9)?,
    })
}

pub fn list(settings: &Settings) -> Result<Vec<User>> {
    let c = settings.conn();
    let mut st = c.prepare(&format!("SELECT {USER_COLS} FROM users ORDER BY name COLLATE NOCASE"))?;
    let rows = st.query_map([], row_user)?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

pub fn get(settings: &Settings, id: i64) -> Result<Option<User>> {
    Ok(settings.conn().query_row(&format!("SELECT {USER_COLS} FROM users WHERE id = ?1"), [id], row_user).optional()?)
}

// ---- avatars (multi-user phase 8): a small picture per person

/// The largest avatar accepted (the web app makes them small before uploading).
pub const AVATAR_MAX: usize = 512 * 1024;

/// What kind of picture these bytes are (PNG, JPEG, WebP, GIF), by their first bytes.
pub fn image_mime(b: &[u8]) -> Option<&'static str> {
    if b.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if b.starts_with(&[0xff, 0xd8, 0xff]) {
        Some("image/jpeg")
    } else if b.len() > 12 && &b[0..4] == b"RIFF" && &b[8..12] == b"WEBP" {
        Some("image/webp")
    } else if b.starts_with(b"GIF87a") || b.starts_with(b"GIF89a") {
        Some("image/gif")
    } else {
        None
    }
}

/// Sets someone's picture; returns its version.
pub fn set_avatar(settings: &Settings, id: i64, data: &[u8]) -> Result<i64> {
    if data.len() > AVATAR_MAX {
        bail!("the picture is too large (at most 512 KB)");
    }
    let mime = image_mime(data).ok_or_else(|| anyhow!("that isn't a picture (PNG, JPEG, WebP or GIF)"))?;
    if get(settings, id)?.is_none() {
        bail!("no such user");
    }
    let v = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0);
    settings.conn().execute(
        "INSERT INTO avatars (user_id, mime, data, updated) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(user_id) DO UPDATE SET mime = excluded.mime, data = excluded.data, updated = excluded.updated",
        params![id, mime, data, v],
    )?;
    Ok(v)
}

/// Back to initials on the colour.
pub fn clear_avatar(settings: &Settings, id: i64) -> Result<bool> {
    Ok(settings.conn().execute("DELETE FROM avatars WHERE user_id = ?1", [id])? > 0)
}

/// Someone's picture: its type and bytes.
pub fn avatar(settings: &Settings, id: i64) -> Result<Option<(String, Vec<u8>)>> {
    Ok(settings.conn().query_row("SELECT mime, data FROM avatars WHERE user_id = ?1", [id], |r| Ok((r.get(0)?, r.get(1)?))).optional()?)
}

/// People who can switch in with a PIN (enabled, with a PIN).
pub fn with_pin(settings: &Settings) -> Result<Vec<User>> {
    Ok(list(settings)?.into_iter().filter(|u| u.has_pin && !u.disabled).collect())
}

fn active_admins(c: &Connection) -> i64 {
    c.query_row("SELECT COUNT(*) FROM users WHERE role = 'admin' AND disabled = 0", [], |r| r.get(0)).unwrap_or(0)
}

pub fn create(settings: &Settings, name: &str, role: Role, password: &str, pin: Option<&str>) -> Result<User> {
    let name = check_name(name)?;
    check_password(password)?;
    if let Some(p) = pin {
        check_pin(p)?;
    }
    let pw = hash_secret(password)?;
    let pin = pin.map(hash_secret).transpose()?;
    let id = {
        let c = settings.conn();
        let taken: bool = c.query_row("SELECT 1 FROM users WHERE name = ?1", [&name], |_| Ok(true)).optional()?.unwrap_or(false);
        if taken {
            bail!("there is already someone called {name}");
        }
        c.execute("INSERT INTO users(name, role, pw_hash, pin_hash, created) VALUES (?1, ?2, ?3, ?4, ?5)", params![name, role.as_str(), pw, pin, now()])?;
        c.last_insert_rowid()
    };
    forget_any();
    get(settings, id)?.ok_or_else(|| anyhow!("no such user"))
}

/// A new account linked to a FreeIPA user (no local password; `crate::ipa`).
pub fn create_linked(settings: &Settings, name: &str, role: Role, uid: &str) -> Result<User> {
    let name = check_name(name)?;
    let id = {
        let c = settings.conn();
        let taken: bool = c.query_row("SELECT 1 FROM users WHERE name = ?1", [&name], |_| Ok(true)).optional()?.unwrap_or(false);
        if taken {
            bail!("there is already someone called {name}");
        }
        c.execute("INSERT INTO users(name, role, pw_hash, created, ipa_uid) VALUES (?1, ?2, '', ?3, ?4)", params![name, role.as_str(), now(), uid])?;
        c.last_insert_rowid()
    };
    forget_any();
    get(settings, id)?.ok_or_else(|| anyhow!("no such user"))
}

/// What an update changes (None: unchanged). `pin: Some(None)` removes the PIN.
#[derive(Debug, Default, Deserialize)]
pub struct Change {
    pub name: Option<String>,
    pub role: Option<Role>,
    pub password: Option<String>,
    #[serde(default, deserialize_with = "double_option")]
    pub pin: Option<Option<String>>,
    #[serde(default, deserialize_with = "double_option")]
    pub color: Option<Option<String>>,
    pub disabled: Option<bool>,
}

fn double_option<'de, D: serde::Deserializer<'de>, T: Deserialize<'de>>(d: D) -> std::result::Result<Option<Option<T>>, D::Error> {
    Ok(Some(Option::deserialize(d)?))
}

/// Errors an update can give that aren't the caller's typing: the last admin.
#[derive(Debug)]
pub struct LastAdmin;
impl std::fmt::Display for LastAdmin {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Hearth needs at least one admin who can log in")
    }
}
impl std::error::Error for LastAdmin {}

pub fn update(settings: &Settings, id: i64, ch: &Change) -> Result<User> {
    let cur = get(settings, id)?.ok_or_else(|| anyhow!("no such user"))?;
    let name = ch.name.as_deref().map(check_name).transpose()?;
    if let Some(pw) = &ch.password {
        if cur.ipa.is_some() {
            bail!("{} logs in with their FreeIPA password; change it in FreeIPA", cur.name);
        }
        check_password(pw)?;
    }
    if let Some(Some(p)) = &ch.pin {
        check_pin(p)?;
    }
    if let Some(Some(c)) = &ch.color {
        if !(c.len() == 7 && c.starts_with('#') && c[1..].chars().all(|x| x.is_ascii_hexdigit())) {
            bail!("a colour is #rrggbb");
        }
    }
    let pw = ch.password.as_deref().map(hash_secret).transpose()?;
    let pin = match &ch.pin {
        Some(Some(p)) => Some(Some(hash_secret(p)?)),
        Some(None) => Some(None),
        None => None,
    };
    let mut c = settings.conn();
    let tx = c.transaction()?;
    if let Some(n) = &name {
        let taken: bool = tx.query_row("SELECT 1 FROM users WHERE name = ?1 AND id != ?2", params![n, id], |_| Ok(true)).optional()?.unwrap_or(false);
        if taken {
            bail!("there is already someone called {n}");
        }
        tx.execute("UPDATE users SET name = ?1 WHERE id = ?2", params![n, id])?;
    }
    if let Some(r) = ch.role {
        tx.execute("UPDATE users SET role = ?1 WHERE id = ?2", params![r.as_str(), id])?;
    }
    if let Some(d) = ch.disabled {
        tx.execute("UPDATE users SET disabled = ?1, ipa_off = 0 WHERE id = ?2", params![d as i64, id])?;
        if d {
            tx.execute("DELETE FROM sessions WHERE user_id = ?1", [id])?;
        }
    }
    if cur.role == Role::Admin && !cur.disabled && active_admins(&tx) == 0 {
        return Err(LastAdmin.into());
    }
    if let Some(h) = &pw {
        tx.execute("UPDATE users SET pw_hash = ?1 WHERE id = ?2", params![h, id])?;
    }
    if let Some(h) = &pin {
        tx.execute("UPDATE users SET pin_hash = ?1 WHERE id = ?2", params![h, id])?;
    }
    if let Some(col) = &ch.color {
        tx.execute("UPDATE users SET color = ?1 WHERE id = ?2", params![col, id])?;
    }
    tx.commit()?;
    drop(c);
    get(settings, id)?.ok_or_else(|| anyhow!("no such user"))
}

pub fn delete(settings: &Settings, id: i64) -> Result<bool> {
    let mut c = settings.conn();
    let tx = c.transaction()?;
    let was_admin: bool = tx.query_row("SELECT role = 'admin' AND disabled = 0 FROM users WHERE id = ?1", [id], |r| r.get(0)).optional()?.unwrap_or(false);
    let n = tx.execute("DELETE FROM users WHERE id = ?1", [id])?;
    if was_admin && active_admins(&tx) == 0 {
        return Err(LastAdmin.into());
    }
    tx.execute("DELETE FROM sessions WHERE user_id = ?1", [id])?;
    tx.execute("DELETE FROM avatars WHERE user_id = ?1", [id])?;
    tx.execute("UPDATE device_tokens SET owner = NULL WHERE owner = ?1", [id])?;
    tx.commit()?;
    drop(c);
    forget_any();
    Ok(n > 0)
}

/// The user with this name and password (or PIN), if they match and the user may log in.
/// Takes about as long for an unknown name as for a wrong password.
pub fn check_login(settings: &Settings, name: &str, password: Option<&str>, pin: Option<&str>) -> Option<User> {
    let row: Option<(i64, String, Option<String>, bool)> = settings
        .conn()
        .query_row("SELECT id, pw_hash, pin_hash, disabled FROM users WHERE name = ?1", [name.trim()], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get::<_, i64>(3)? != 0)))
        .optional()
        .ok()
        .flatten();
    let (hash, secret) = match (&row, password, pin) {
        (Some((_, pw, _, _)), Some(p), _) => (pw.as_str(), p),
        (Some((_, _, Some(ph), _)), None, Some(p)) => (ph.as_str(), p),
        (_, Some(p), _) | (_, None, Some(p)) => (dummy_hash(), p),
        _ => return None,
    };
    let ok = verify_secret(hash, secret);
    match row {
        Some((id, _, _, false)) if ok => get(settings, id).ok().flatten(),
        _ => None,
    }
}

// ---- sessions (cookies for the web app, tokens for scripts)

/// A login: the token goes to the client once; only its hash is kept.
pub fn new_session(settings: &Settings, user_id: i64, kind: &str, label: &str, ttl: Option<i64>) -> Result<String> {
    let token = new_token();
    let t = now();
    settings.conn().execute(
        "INSERT INTO sessions(hash, user_id, kind, label, created, last_seen, expires) VALUES (?1, ?2, ?3, ?4, ?5, ?5, ?6)",
        params![token_hash(&token), user_id, kind, label, t, ttl.map(|s| t + s)],
    )?;
    settings.conn().execute("UPDATE users SET last_seen = ?1 WHERE id = ?2", params![t, user_id])?;
    Ok(token)
}

/// The user a session token belongs to (and the session's kind), if it is valid.
pub fn session_user(settings: &Settings, token: &str) -> Option<(User, String)> {
    let h = token_hash(token);
    let t = now();
    let (uid, kind, last): (i64, String, i64) = settings
        .conn()
        .query_row("SELECT user_id, kind, last_seen FROM sessions WHERE hash = ?1 AND (expires IS NULL OR expires > ?2)", params![h, t], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .optional()
        .ok()
        .flatten()?;
    let u = get(settings, uid).ok().flatten().filter(|u| !u.disabled)?;
    // last seen: at most once a minute
    if t - last >= 60 {
        let c = settings.conn();
        let _ = c.execute("UPDATE sessions SET last_seen = ?1 WHERE hash = ?2", params![t, h]);
        let _ = c.execute("UPDATE users SET last_seen = ?1 WHERE id = ?2", params![t, uid]);
    }
    Some((u, kind))
}

pub fn end_session(settings: &Settings, token: &str) {
    let _ = settings.conn().execute("DELETE FROM sessions WHERE hash = ?1", [token_hash(token)]);
}

/// A session as listed (its id is the start of the hash; the token itself is never shown).
#[derive(Debug, Serialize)]
pub struct SessionInfo {
    pub id: String,
    pub kind: String,
    pub label: String,
    pub created: i64,
    pub last_seen: i64,
    pub expires: Option<i64>,
}

pub fn sessions(settings: &Settings, user_id: i64) -> Result<Vec<SessionInfo>> {
    let c = settings.conn();
    let mut st = c.prepare("SELECT substr(hash, 1, 16), kind, label, created, last_seen, expires FROM sessions WHERE user_id = ?1 AND (expires IS NULL OR expires > ?2) ORDER BY last_seen DESC")?;
    let rows = st.query_map(params![user_id, now()], |r| Ok(SessionInfo { id: r.get(0)?, kind: r.get(1)?, label: r.get(2)?, created: r.get(3)?, last_seen: r.get(4)?, expires: r.get(5)? }))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Every session of one kind across people (linked apps), with whose it is.
pub fn sessions_of_kind(settings: &Settings, kind: &str) -> Result<Vec<serde_json::Value>> {
    let c = settings.conn();
    let mut st = c.prepare(
        "SELECT substr(s.hash, 1, 16), s.label, s.created, s.last_seen, u.id, u.name FROM sessions s JOIN users u ON u.id = s.user_id
         WHERE s.kind = ?1 AND (s.expires IS NULL OR s.expires > ?2) ORDER BY s.created",
    )?;
    let rows = st.query_map(params![kind, now()], |r| {
        Ok(serde_json::json!({ "id": r.get::<_, String>(0)?, "label": r.get::<_, String>(1)?, "created": r.get::<_, i64>(2)?, "last_seen": r.get::<_, i64>(3)?, "user_id": r.get::<_, i64>(4)?, "user": r.get::<_, String>(5)? }))
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// End one session of a kind by its id (whoever's it is). Returns how many.
pub fn revoke_of_kind(settings: &Settings, kind: &str, id: &str) -> Result<usize> {
    if id.len() != 16 {
        return Ok(0);
    }
    Ok(settings.conn().execute("DELETE FROM sessions WHERE kind = ?1 AND substr(hash, 1, 16) = ?2", params![kind, id])?)
}

/// End a user's sessions: all, those of one kind, or one by id. Returns how many.
pub fn revoke(settings: &Settings, user_id: i64, kind: Option<&str>, id: Option<&str>) -> Result<usize> {
    let c = settings.conn();
    Ok(match (kind, id) {
        (_, Some(id)) if id.len() == 16 => c.execute("DELETE FROM sessions WHERE user_id = ?1 AND substr(hash, 1, 16) = ?2", params![user_id, id])?,
        (_, Some(_)) => 0,
        (Some(k), None) => c.execute("DELETE FROM sessions WHERE user_id = ?1 AND kind = ?2", params![user_id, k])?,
        (None, None) => c.execute("DELETE FROM sessions WHERE user_id = ?1", [user_id])?,
    })
}

// ---- device tokens (bridges, kiosks, endpoints, the Android app's speaker)

#[derive(Debug, Clone, Serialize)]
pub struct Device {
    pub id: i64,
    pub label: String,
    pub owner: Option<i64>,
    pub created: i64,
    pub last_used: Option<i64>,
}

pub fn new_device(settings: &Settings, label: &str, owner: Option<i64>) -> Result<(Device, String)> {
    let label = label.trim();
    if label.is_empty() || label.chars().count() > 80 {
        bail!("a device needs a name of 1–80 characters");
    }
    let token = new_token();
    let id = {
        let c = settings.conn();
        c.execute("INSERT INTO device_tokens(hash, label, owner, created) VALUES (?1, ?2, ?3, ?4)", params![token_hash(&token), label, owner, now()])?;
        c.last_insert_rowid()
    };
    let d = devices(settings)?.into_iter().find(|d| d.id == id).ok_or_else(|| anyhow!("no such device"))?;
    Ok((d, token))
}

pub fn devices(settings: &Settings) -> Result<Vec<Device>> {
    let c = settings.conn();
    let mut st = c.prepare("SELECT id, label, owner, created, last_used FROM device_tokens ORDER BY created")?;
    let rows = st.query_map([], |r| Ok(Device { id: r.get(0)?, label: r.get(1)?, owner: r.get(2)?, created: r.get(3)?, last_used: r.get(4)? }))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

pub fn device_by_token(settings: &Settings, token: &str) -> Option<Device> {
    let h = token_hash(token);
    let c = settings.conn();
    let d = c
        .query_row("SELECT id, label, owner, created, last_used FROM device_tokens WHERE hash = ?1", [&h], |r| {
            Ok(Device { id: r.get(0)?, label: r.get(1)?, owner: r.get(2)?, created: r.get(3)?, last_used: r.get(4)? })
        })
        .optional()
        .ok()
        .flatten()?;
    let t = now();
    if d.last_used.is_none_or(|l| t - l >= 60) {
        let _ = c.execute("UPDATE device_tokens SET last_used = ?1 WHERE id = ?2", params![t, d.id]);
    }
    Some(d)
}

pub fn delete_device(settings: &Settings, id: i64) -> Result<bool> {
    Ok(settings.conn().execute("DELETE FROM device_tokens WHERE id = ?1", [id])? > 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn users_sessions_devices() {
        let s = Settings::in_memory();
        forget_any();
        let a = create(&s, "Anna", Role::Admin, "secret1", Some("1234")).unwrap();
        assert!(a.has_pin && a.color.starts_with('#'));
        assert!(create(&s, "anna", Role::User, "secret2", None).is_err(), "names are unique, ignoring case");
        assert!(create(&s, "Ben", Role::User, "short", None).is_err(), "password too short");
        assert!(create(&s, "Ben", Role::User, "secret2", Some("12")).is_err(), "PIN too short");
        let b = create(&s, "Ben", Role::User, "secret2", None).unwrap();
        assert_eq!(check_login(&s, "anna", Some("secret1"), None).map(|u| u.id), Some(a.id));
        assert!(check_login(&s, "Anna", Some("wrong!"), None).is_none());
        assert_eq!(check_login(&s, "Anna", None, Some("1234")).map(|u| u.id), Some(a.id));
        assert!(check_login(&s, "Ben", None, Some("1234")).is_none(), "no PIN set");
        assert!(check_login(&s, "Nobody", Some("secret1"), None).is_none());
        // the last admin stays
        assert!(update(&s, a.id, &Change { role: Some(Role::User), ..Default::default() }).unwrap_err().is::<LastAdmin>());
        assert!(update(&s, a.id, &Change { disabled: Some(true), ..Default::default() }).unwrap_err().is::<LastAdmin>());
        assert!(delete(&s, a.id).unwrap_err().is::<LastAdmin>());
        assert_eq!(get(&s, a.id).unwrap().unwrap().role, Role::Admin);
        // sessions
        let t = new_session(&s, b.id, "web", "Firefox", Some(WEB_TTL)).unwrap();
        assert_eq!(t.len(), 64);
        assert_eq!(session_user(&s, &t).map(|(u, k)| (u.id, k)), Some((b.id, "web".into())));
        assert!(session_user(&s, "nope").is_none());
        assert_eq!(sessions(&s, b.id).unwrap().len(), 1);
        update(&s, b.id, &Change { disabled: Some(true), ..Default::default() }).unwrap();
        assert!(session_user(&s, &t).is_none(), "disabling ends sessions");
        assert!(check_login(&s, "Ben", Some("secret2"), None).is_none(), "disabled can't log in");
        update(&s, b.id, &Change { disabled: Some(false), password: Some("newpass".into()), pin: Some(Some("98765".into())), ..Default::default() }).unwrap();
        assert!(check_login(&s, "Ben", Some("newpass"), None).is_some() && check_login(&s, "Ben", None, Some("98765")).is_some());
        let t = new_session(&s, b.id, "pin", "", Some(-1)).unwrap();
        assert!(session_user(&s, &t).is_none(), "expired");
        let t = new_session(&s, b.id, "api", "script", None).unwrap();
        assert_eq!(revoke(&s, b.id, Some("api"), None).unwrap(), 1);
        assert!(session_user(&s, &t).is_none());
        // devices
        let (d, tok) = new_device(&s, "Kitchen Pi", None).unwrap();
        assert_eq!(device_by_token(&s, &tok).map(|x| x.id), Some(d.id));
        assert!(delete_device(&s, d.id).unwrap() && device_by_token(&s, &tok).is_none());
        // the database keeps no secrets in the clear
        let c = s.conn();
        let pw: String = c.query_row("SELECT pw_hash FROM users WHERE id = ?1", [a.id], |r| r.get(0)).unwrap();
        assert!(pw.starts_with("$argon2id$"));
        let n: i64 = c.query_row("SELECT COUNT(*) FROM sessions WHERE hash = ?1", [&t], |r| r.get(0)).unwrap();
        assert_eq!(n, 0);
    }
}
