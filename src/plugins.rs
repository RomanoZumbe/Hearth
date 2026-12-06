//! Plugins (plugins plan, phase 2): packages in `plugins_dir`, one folder per plugin named by
//! its id, each with a `plugin.toml` manifest. This phase runs their **frontend** (an ES module
//! the web app loads); backends (WASM) and their databases come in later phases.
//!
//! - **Installing:** admins put a folder into `plugins_dir`, or upload a `.zip` in Settings →
//!   Plugins. A plugin starts switched off; it is switched on once an admin approved the
//!   permissions it asks for. An update that asks for more is switched off until those are
//!   approved too.
//! - **State** (switched on, approved permissions, settings values, which roles may use it) is
//!   kept in the database (`plugins`); small JSON values a plugin keeps per user or shared live
//!   in `plugin_storage`.
//! - **Files:** a plugin's `web/` folder is served at `/plugins/<id>/web/…` while it is on.
//! - **Settings:** the manifest's `[settings]` are typed like theme files (numbers with ranges,
//!   yes/no, short text, a choice of words), so the web app builds a form from them and values
//!   are checked here.
//! - **Backends** (phase 4): a plugin's `[backend] wasm` module runs in the server
//!   (`crate::wasmhost`, the `plugins` Cargo feature). This module tells the runtime which
//!   backends should run (`backends`) and keeps what it reports: running or not, events dropped,
//!   the last lines it logged, and its last error. A backend that fails three times within ten
//!   minutes is switched off, with that error shown in Settings → Plugins.

use std::collections::{BTreeSet, HashMap, VecDeque};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Result, anyhow, bail};
use axum::extract::{Path as UrlPath, Query, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use parking_lot::{Mutex, RwLock};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::api::{ApiError, ApiResult, AppState};
use crate::auth::Who;
use crate::events::Event;
use crate::users::Role;

/// The plugin API version this Hearth runs (`hearth = 1` in a manifest).
pub const API_VERSION: u32 = 1;

/// Every permission a plugin may ask for (see `plan/plugins.md`), with what it allows.
pub const PERMISSIONS: &[(&str, &str)] = &[
    ("storage", "Keep its own data"),
    ("library.read", "Read the library (artists, albums, tracks, tags, playlists, favourites)"),
    ("history.read", "Read the listening history"),
    ("library.write", "Tag items, and change playlists and favourites"),
    ("zones.read", "See the zones"),
    ("zones.control", "Control the zones (play, pause, skip, queue, volume)"),
    ("audio.spectrum", "Read the live spectrum of a zone"),
    ("audio.waveform", "Read the live waveform of a zone"),
    ("events", "Receive server events"),
    ("hooks", "Change or stop actions before they happen"),
    ("http", "Connect to the internet hosts it names"),
    ("notify", "Show notifications"),
    ("audio.capture", "Record from an input while its own tool runs"),
    ("outputs.test_signal", "Play test signals on a speaker (under Hearth's volume cap)"),
    ("outputs.correction", "Change a speaker's room correction (its EQ bands and filter, a Sonos stereo pair's speaker levels)"),
    ("devices.serial", "Use the USB devices it names on bridges (and update their firmware)"),
    ("suggest", "File suggestions into Review (nothing changes until someone accepts them)"),
    ("plugins.read", "Use other plugins' pages (their routes), as the person asking"),
];

/// The synchronous hooks a backend may handle (`[backend] hooks`): each is an export
/// `hook_<name>`. `track_start` / `track_end` only tell (they can't stop anything).
pub const HOOKS: &[&str] = &["queue_add", "track_start", "track_end", "import", "scan_track", "search"];

/// Request headers passed to a plugin's routes (`headers`, lowercased), and the response
/// headers it may set. Kept short: a plugin can't set cookies or security headers.
pub const ROUTE_REQUEST_HEADERS: &[&str] = &["mcp-session-id", "mcp-protocol-version", "accept", "user-agent", "last-event-id"];
pub const ROUTE_RESPONSE_HEADERS: &[&str] = &["mcp-session-id", "allow", "cache-control"];

/// Who may call a plugin's routes (`[backend] routes`).
pub const ROUTE_ROLES: &[&str] = &["any", "user", "admin"];

/// Limits of an uploaded zip.
const ZIP_MAX: usize = 30 << 20;
const UNZIPPED_MAX: u64 = 60 << 20;
const FILES_MAX: usize = 2000;
/// Limits of a plugin's stored values.
const VALUE_MAX: usize = 64 << 10;
const KEYS_MAX: i64 = 500;

// ---------- the manifest ----------

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawManifest {
    id: String,
    name: String,
    version: String,
    hearth: u32,
    #[serde(default)]
    description: String,
    #[serde(default)]
    permissions: Vec<String>,
    frontend: Option<RawFrontend>,
    backend: Option<RawBackend>,
    devices: Option<RawDevices>,
    storage: Option<RawStorage>,
    #[serde(default)]
    settings: toml::Table,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawStorage {
    /// Who may write its shared values from the web app: "admin" (default) or "user".
    shared_writes: Option<String>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawDevices {
    /// USB serial devices it uses on bridges, `vvvv:pppp` or `vvvv:*` (needs `devices.serial`).
    #[serde(default)]
    serial: Vec<String>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawFrontend {
    entry: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawBackend {
    wasm: Option<String>,
    #[serde(default)]
    hosts: Vec<String>,
    /// Synchronous hooks it handles (phase 5; needs the `hooks` permission), see [`HOOKS`].
    #[serde(default)]
    hooks: Vec<String>,
    /// It answers `/api/plugins/<id>/r/…` (its `http` export): who may call them, "any" (anyone
    /// who may use the plugin), "user" (users and admins) or "admin".
    routes: Option<String>,
    /// Its routes act as the person asking (AI plan): during a route call, zone, library and
    /// suggestion calls run with that person's rights and limits instead of the plugin's own.
    #[serde(default)]
    act_as_caller: bool,
    /// It adds rows to "For you" (autoplaylists plan, phase 2): its routes answer `GET /foryou`
    /// (the rows) and `GET /foryou/<item>/tracks` (an item's tracks).
    #[serde(default)]
    foryou: bool,
}

/// One typed setting: the web app builds its form from these.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct SettingDef {
    pub key: String,
    /// "num", "bool", "text" or "choice".
    pub kind: &'static str,
    pub label: String,
    pub default: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max: Option<f64>,
    /// text: the longest value; lines > 1 is a multi-line field.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_len: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lines: Option<u32>,
    /// choice: [value, label] pairs.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<(String, String)>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Manifest {
    pub id: String,
    pub name: String,
    pub version: String,
    pub hearth: u32,
    pub description: String,
    pub permissions: Vec<String>,
    /// The frontend module, relative to the plugin's folder (always under `web/`).
    pub entry: Option<String>,
    pub wasm: Option<String>,
    pub hosts: Vec<String>,
    /// USB serial devices (`vvvv:pppp` / `vvvv:*`) it uses on bridges (`[devices] serial`).
    pub serial: Vec<String>,
    /// Hooks it handles (`[backend] hooks`).
    pub hooks: Vec<String>,
    /// Who may call its routes (`[backend] routes`), None: it has none.
    pub routes: Option<String>,
    /// Its routes act as the person asking (`[backend] act_as_caller`).
    pub act_as_caller: bool,
    /// It adds rows to "For you" through its routes (`[backend] foryou`).
    pub foryou: bool,
    /// Who may write its shared storage through the API (`[storage] shared_writes`): "admin"
    /// (the default) or "user" (users and admins).
    pub shared_writes: String,
    pub settings: Vec<SettingDef>,
}

pub fn valid_id(s: &str) -> bool {
    !s.is_empty() && s.len() <= 41 && !s.starts_with('-') && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-') && s != "core"
}

/// A relative path inside a plugin, safe on every system: no `..`, no absolute paths (Unix
/// `/…`, Windows `C:…`, `\\server\…`), no backslashes, no `:` (drive letters, NTFS streams), no
/// names Windows reserves (`CON`, `NUL`, `COM1`, …) and none ending in a dot or space.
fn safe_rel(p: &str) -> bool {
    const RESERVED: [&str; 22] =
        ["con", "prn", "aux", "nul", "com1", "com2", "com3", "com4", "com5", "com6", "com7", "com8", "com9", "lpt1", "lpt2", "lpt3", "lpt4", "lpt5", "lpt6", "lpt7", "lpt8", "lpt9"];
    let reserved = |c: &str| RESERVED.contains(&c.split('.').next().unwrap_or(c).to_ascii_lowercase().as_str());
    !p.is_empty() && !p.starts_with('/') && !p.contains(['\\', ':', '\0']) && p.split('/').all(|c| !c.is_empty() && c != "." && c != ".." && !c.ends_with(['.', ' ']) && !reserved(c))
}

fn setting(key: &str, v: &toml::Value) -> Result<SettingDef> {
    let t = v.as_table().ok_or_else(|| anyhow!("settings.{key}: a table like {{ kind = \"num\", … }}"))?;
    let s = |k: &str| t.get(k).and_then(|v| v.as_str()).map(str::to_string);
    let n = |k: &str| t.get(k).and_then(|v| v.as_float().or_else(|| v.as_integer().map(|i| i as f64)));
    let label = s("label").unwrap_or_else(|| key.to_string());
    if label.chars().count() > 120 {
        bail!("settings.{key}: the label is too long");
    }
    let mut d = SettingDef { key: key.into(), kind: "text", label, default: Value::Null, min: None, max: None, max_len: None, lines: None, options: vec![] };
    match s("kind").as_deref() {
        Some("num") => {
            let (min, max) = (n("min").unwrap_or(f64::MIN), n("max").unwrap_or(f64::MAX));
            if min > max {
                bail!("settings.{key}: min is above max");
            }
            let def = n("default").unwrap_or(min.max(0.0).min(max));
            if !(min..=max).contains(&def) {
                bail!("settings.{key}: the default is outside min…max");
            }
            d.kind = "num";
            d.min = n("min");
            d.max = n("max");
            d.default = json!(def);
        }
        Some("bool") => {
            d.kind = "bool";
            d.default = json!(t.get("default").and_then(|v| v.as_bool()).unwrap_or(false));
        }
        Some("text") | None => {
            let max_len = n("max").map(|m| m as usize).unwrap_or(500).clamp(1, 10_000);
            let lines = n("lines").map(|l| l as u32).unwrap_or(1).clamp(1, 20);
            let def = s("default").unwrap_or_default();
            if def.chars().count() > max_len {
                bail!("settings.{key}: the default is longer than max");
            }
            d.kind = "text";
            d.max_len = Some(max_len);
            d.lines = Some(lines);
            d.default = json!(def);
        }
        Some("choice") => {
            let opts = t.get("options").and_then(|v| v.as_array()).ok_or_else(|| anyhow!("settings.{key}: options = [\"a\", \"b\"] or [[\"a\", \"Label\"], …]"))?;
            for o in opts {
                let pair = match o {
                    toml::Value::String(v) => (v.clone(), v.clone()),
                    toml::Value::Array(a) if a.len() == 2 => match (a[0].as_str(), a[1].as_str()) {
                        (Some(v), Some(l)) => (v.to_string(), l.to_string()),
                        _ => bail!("settings.{key}: an option is [value, label]"),
                    },
                    _ => bail!("settings.{key}: an option is a word or [value, label]"),
                };
                d.options.push(pair);
            }
            if d.options.is_empty() || d.options.len() > 50 {
                bail!("settings.{key}: 1 to 50 options");
            }
            let def = s("default").unwrap_or_else(|| d.options[0].0.clone());
            if !d.options.iter().any(|(v, _)| *v == def) {
                bail!("settings.{key}: the default isn't one of the options");
            }
            d.kind = "choice";
            d.default = json!(def);
        }
        Some(k) => bail!("settings.{key}: unknown kind \"{k}\" (num, bool, text, choice)"),
    }
    Ok(d)
}

/// Read and check a manifest. `dir`, when given, is checked too (the entry file exists).
pub fn parse_manifest(text: &str, dir: Option<&Path>) -> Result<Manifest> {
    let raw: RawManifest = toml::from_str(text).map_err(|e| anyhow!("plugin.toml: {}", e.message()))?;
    if !valid_id(&raw.id) {
        bail!("id \"{}\": lowercase letters, digits and dashes, at most 41", raw.id);
    }
    if raw.name.trim().is_empty() || raw.name.chars().count() > 80 {
        bail!("name: 1 to 80 characters");
    }
    if raw.version.is_empty() || raw.version.len() > 32 || !raw.version.bytes().all(|b| b.is_ascii_alphanumeric() || b".-+".contains(&b)) {
        bail!("version: like 1.0.0");
    }
    if raw.description.chars().count() > 500 {
        bail!("description: at most 500 characters");
    }
    let mut perms = Vec::new();
    for p in &raw.permissions {
        if !PERMISSIONS.iter().any(|(k, _)| k == p) {
            bail!("unknown permission \"{p}\"");
        }
        if !perms.contains(p) {
            perms.push(p.clone());
        }
    }
    let entry = match raw.frontend {
        Some(f) => {
            if !safe_rel(&f.entry) || !f.entry.starts_with("web/") || !(f.entry.ends_with(".js") || f.entry.ends_with(".mjs")) {
                bail!("frontend.entry: a .js file under web/");
            }
            if let Some(d) = dir {
                if !d.join(&f.entry).is_file() {
                    bail!("frontend.entry: {} is missing", f.entry);
                }
            }
            Some(f.entry)
        }
        None => None,
    };
    let (wasm, hosts, hooks, routes, act_as_caller, foryou) = match raw.backend {
        Some(b) => {
            if let Some(w) = &b.wasm {
                if !safe_rel(w) || !w.ends_with(".wasm") {
                    bail!("backend.wasm: a .wasm file in the plugin");
                }
            }
            for h in &b.hosts {
                if h.is_empty() || h.len() > 253 || !h.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'.' || c == b'-') {
                    bail!("backend.hosts: \"{h}\" isn't a host name");
                }
            }
            let mut hooks: Vec<String> = Vec::new();
            for h in &b.hooks {
                if !HOOKS.contains(&h.as_str()) {
                    bail!("backend.hooks: unknown hook \"{h}\" ({})", HOOKS.join(", "));
                }
                if !hooks.contains(h) {
                    hooks.push(h.clone());
                }
            }
            if !hooks.is_empty() && !perms.iter().any(|p| p == "hooks") {
                bail!("backend.hooks: also ask for the \"hooks\" permission");
            }
            if let Some(r) = &b.routes {
                if !ROUTE_ROLES.contains(&r.as_str()) {
                    bail!("backend.routes: \"any\", \"user\" or \"admin\"");
                }
            }
            if b.wasm.is_none() && (!hooks.is_empty() || b.routes.is_some()) {
                bail!("backend: hooks and routes need a wasm module");
            }
            if b.act_as_caller && b.routes.is_none() {
                bail!("backend.act_as_caller: only with routes");
            }
            if b.foryou && b.routes.is_none() {
                bail!("backend.foryou: its rows come from its routes, so it needs `routes` too");
            }
            (b.wasm, b.hosts, hooks, b.routes, b.act_as_caller, b.foryou)
        }
        None => (None, vec![], vec![], None, false, false),
    };
    let mut serial: Vec<String> = Vec::new();
    for p in raw.devices.map(|d| d.serial).unwrap_or_default() {
        let p = p.to_ascii_lowercase();
        if !crate::proto::valid_usb_pattern(&p) {
            bail!("devices.serial: \"{p}\" isn't a USB id (like \"303a:1001\" or \"303a:*\")");
        }
        if !serial.contains(&p) {
            serial.push(p);
        }
    }
    if serial.len() > 16 {
        bail!("devices.serial: at most 16 ids");
    }
    if !serial.is_empty() && !perms.iter().any(|p| p == "devices.serial") {
        bail!("devices.serial: also ask for the \"devices.serial\" permission");
    }
    let shared_writes = raw.storage.and_then(|s| s.shared_writes).unwrap_or_else(|| "admin".into());
    if !["admin", "user"].contains(&shared_writes.as_str()) {
        bail!("storage.shared_writes: \"admin\" or \"user\"");
    }
    let mut settings = Vec::new();
    for (k, v) in &raw.settings {
        if k.is_empty() || k.len() > 40 || !k.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
            bail!("settings: \"{k}\" isn't a valid key");
        }
        settings.push(setting(k, v)?);
    }
    Ok(Manifest {
        id: raw.id,
        name: raw.name.trim().into(),
        version: raw.version,
        hearth: raw.hearth,
        description: raw.description,
        permissions: perms,
        entry,
        wasm,
        hosts,
        serial,
        hooks,
        routes,
        act_as_caller,
        foryou,
        shared_writes,
        settings,
    })
}

/// A settings value checked against its definition.
fn check_value(d: &SettingDef, v: &Value) -> Result<Value, String> {
    let bad = |m: &str| Err(format!("{}: {m}", d.key));
    match d.kind {
        "num" => match v.as_f64() {
            Some(n) if d.min.is_none_or(|m| n >= m) && d.max.is_none_or(|m| n <= m) && n.is_finite() => Ok(json!(n)),
            _ => bad("a number in range"),
        },
        "bool" => v.as_bool().map(Value::Bool).ok_or(()).or_else(|_| bad("true or false")),
        "choice" => match v.as_str() {
            Some(s) if d.options.iter().any(|(o, _)| o == s) => Ok(json!(s)),
            _ => bad("one of the options"),
        },
        _ => match v.as_str() {
            Some(s) if s.chars().count() <= d.max_len.unwrap_or(500) && !s.chars().any(|c| c.is_control() && !(c == '\n' && d.lines.unwrap_or(1) > 1)) => Ok(json!(s)),
            _ => bad("text, not too long"),
        },
    }
}

// ---------- zip ----------

/// The files of a zip (stored or deflated entries), checked: no paths outside it, no links,
/// size limits. A zip of the plugin's folder (everything under one top folder) is unwrapped.
pub fn unzip(data: &[u8]) -> Result<Vec<(String, Vec<u8>)>> {
    let u16_at = |o: usize| -> Result<u16> { data.get(o..o + 2).map(|b| u16::from_le_bytes([b[0], b[1]])).ok_or_else(|| anyhow!("not a zip file")) };
    let u32_at = |o: usize| -> Result<u32> { data.get(o..o + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])).ok_or_else(|| anyhow!("not a zip file")) };
    if data.len() < 22 {
        bail!("not a zip file");
    }
    // the end of central directory record, within the last 64 KiB (a comment may follow it)
    let from = data.len().saturating_sub(22 + 65535);
    let eocd = (from..=data.len() - 22).rev().find(|&i| data[i..i + 4] == [0x50, 0x4b, 0x05, 0x06]).ok_or_else(|| anyhow!("not a zip file"))?;
    let count = u16_at(eocd + 10)? as usize;
    let mut at = u32_at(eocd + 16)? as usize;
    if count == 0xffff || at == 0xffff_ffff {
        bail!("zip64 files aren't supported");
    }
    if count > FILES_MAX {
        bail!("too many files (at most {FILES_MAX})");
    }
    let mut out = Vec::new();
    let mut total = 0u64;
    for _ in 0..count {
        if u32_at(at)? != 0x0201_4b50 {
            bail!("damaged zip file");
        }
        let flags = u16_at(at + 8)?;
        let method = u16_at(at + 10)?;
        let crc = u32_at(at + 16)?;
        let csize = u32_at(at + 20)? as usize;
        let usize_ = u32_at(at + 24)? as u64;
        let (nlen, xlen, clen) = (u16_at(at + 28)? as usize, u16_at(at + 30)? as usize, u16_at(at + 32)? as usize);
        let attrs = u32_at(at + 38)?;
        let local = u32_at(at + 42)? as usize;
        let name = std::str::from_utf8(data.get(at + 46..at + 46 + nlen).ok_or_else(|| anyhow!("damaged zip file"))?).map_err(|_| anyhow!("a file name isn't UTF-8"))?.to_string();
        at += 46 + nlen + xlen + clen;
        if flags & 1 != 0 {
            bail!("encrypted zip files aren't supported");
        }
        if (attrs >> 16) & 0o170000 == 0o120000 {
            bail!("{name}: links aren't allowed");
        }
        if name.ends_with('/') {
            continue; // a folder
        }
        if !safe_rel(&name) {
            bail!("{name}: a path outside the plugin");
        }
        total += usize_;
        if total > UNZIPPED_MAX {
            bail!("unpacked it would be more than {} MB", UNZIPPED_MAX >> 20);
        }
        if u32_at(local)? != 0x0403_4b50 {
            bail!("damaged zip file");
        }
        let start = local + 30 + u16_at(local + 26)? as usize + u16_at(local + 28)? as usize;
        let raw = data.get(start..start + csize).ok_or_else(|| anyhow!("damaged zip file"))?;
        let bytes = match method {
            0 => raw.to_vec(),
            8 => {
                let mut v = Vec::with_capacity(usize_.min(1 << 20) as usize);
                flate2::read::DeflateDecoder::new(raw).take(usize_ + 1).read_to_end(&mut v).map_err(|_| anyhow!("{name}: damaged"))?;
                v
            }
            m => bail!("{name}: compression method {m} isn't supported (use deflate)"),
        };
        if bytes.len() as u64 != usize_ {
            bail!("{name}: damaged");
        }
        let mut h = flate2::Crc::new();
        h.update(&bytes);
        if h.sum() != crc {
            bail!("{name}: damaged (checksum)");
        }
        out.push((name, bytes));
    }
    // a zip of the plugin's folder: everything under one top folder, plugin.toml inside it
    if !out.iter().any(|(n, _)| n == "plugin.toml") {
        let top = out.first().and_then(|(n, _)| n.split_once('/')).map(|(t, _)| format!("{t}/"));
        if let Some(top) = top {
            if out.iter().all(|(n, _)| n.starts_with(&top)) && out.iter().any(|(n, _)| *n == format!("{top}plugin.toml")) {
                for (n, _) in out.iter_mut() {
                    *n = n[top.len()..].to_string();
                }
            }
        }
    }
    if !out.iter().any(|(n, _)| n == "plugin.toml") {
        bail!("no plugin.toml in the zip");
    }
    Ok(out)
}

// ---------- the plugins ----------

/// A plugin folder as found.
#[derive(Clone)]
struct Found {
    id: String,
    dir: PathBuf,
    manifest: Result<Manifest, String>,
}

/// Its state in the database.
#[derive(Clone, Default)]
struct Row {
    enabled: bool,
    approved: BTreeSet<String>,
    settings: Map<String, Value>,
    users: bool,
    listeners: bool,
}

pub struct Plugins {
    dir: PathBuf,
    /// Hearth's own database file (attached read-only for `library.read`), None in tests.
    db: Option<PathBuf>,
    /// Where plugins' own databases live (`<data>/plugin-data/<id>.db`), None in tests.
    data: Option<PathBuf>,
    conn: Mutex<Connection>,
    found: RwLock<Vec<Found>>,
    /// What the backend runtime reports per plugin (not kept across restarts).
    runtime: Mutex<HashMap<String, Runtime>>,
}

/// A backend's state as the runtime reports it.
#[derive(Default)]
struct Runtime {
    status: Value,
    log: VecDeque<String>,
    /// When it failed recently (three within `FAULT_WINDOW` switch it off).
    faults: VecDeque<std::time::Instant>,
}

/// A backend that should run: what the runtime needs to start it.
#[derive(Debug, Clone, PartialEq)]
pub struct BackendSpec {
    pub id: String,
    /// The plugin's folder (its `migrations/`).
    pub dir: PathBuf,
    pub wasm: PathBuf,
    pub hooks: Vec<String>,
    pub routes: Option<String>,
    pub act_as_caller: bool,
    /// Its own database file (with `storage`), and Hearth's to attach read-only.
    pub db: Option<PathBuf>,
    pub hearth_db: Option<PathBuf>,
    pub permissions: Vec<String>,
    pub hosts: Vec<String>,
    /// Changes when the module, its permissions or its settings change (the runtime restarts it).
    pub fingerprint: String,
}

/// Lines of a backend's log kept for Settings → Plugins.
const LOG_LINES: usize = 50;
const FAULTS_MAX: usize = 3;
const FAULT_WINDOW: std::time::Duration = std::time::Duration::from_secs(600);

fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

impl Plugins {
    /// `db`: the database file (":memory:" in tests); `dir`: `plugins_dir`.
    pub fn open(db: &Path, dir: PathBuf) -> Result<Arc<Self>> {
        let conn = Connection::open(db)?;
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS plugins (
                 id           TEXT PRIMARY KEY,
                 enabled      INTEGER NOT NULL DEFAULT 0,
                 approved     TEXT NOT NULL DEFAULT '[]',   -- JSON list of permissions
                 settings     TEXT NOT NULL DEFAULT '{}',   -- JSON object
                 users        INTEGER NOT NULL DEFAULT 1,   -- users may use it (admins always)
                 listeners    INTEGER NOT NULL DEFAULT 0,   -- listeners and guests may use it
                 installed_at INTEGER NOT NULL DEFAULT 0
             );
             CREATE TABLE IF NOT EXISTS plugin_storage (
                 plugin TEXT NOT NULL,
                 scope  TEXT NOT NULL,                      -- 'shared' or 'u:<user id>'
                 key    TEXT NOT NULL,
                 value  TEXT NOT NULL,                      -- JSON
                 PRIMARY KEY (plugin, scope, key)
             );",
        )?;
        // phase 4: a backend's last error (shown until it is switched on again)
        let has_err: bool = conn.prepare("SELECT 1 FROM pragma_table_info('plugins') WHERE name = 'backend_error'")?.exists([])?;
        if !has_err {
            conn.execute_batch("ALTER TABLE plugins ADD COLUMN backend_error TEXT NOT NULL DEFAULT ''")?;
        }
        let file = db.to_str().is_some_and(|d| d != ":memory:" && !d.is_empty());
        let hearth_db = file.then(|| std::path::absolute(db).unwrap_or_else(|_| db.to_path_buf()));
        let data = hearth_db.as_ref().map(|d| d.parent().map(Path::to_path_buf).unwrap_or_default().join("plugin-data"));
        let p = Arc::new(Plugins { dir, db: hearth_db, data, conn: Mutex::new(conn), found: RwLock::new(vec![]), runtime: Mutex::new(HashMap::new()) });
        p.rescan();
        Ok(p)
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Look at the plugins folder again (a folder added or changed by hand).
    pub fn rescan(&self) {
        let mut found = Vec::new();
        if let Ok(rd) = std::fs::read_dir(&self.dir) {
            for e in rd.flatten() {
                let name = e.file_name().to_string_lossy().into_owned();
                if name.starts_with('.') || !e.path().is_dir() {
                    continue;
                }
                let dir = e.path();
                let manifest = std::fs::read_to_string(dir.join("plugin.toml"))
                    .map_err(|_| "no plugin.toml".to_string())
                    .and_then(|t| parse_manifest(&t, Some(&dir)).map_err(|e| e.to_string()))
                    .and_then(|m| if m.id == name { Ok(m) } else { Err(format!("the folder must be named like its id ({})", m.id)) });
                found.push(Found { id: name, dir, manifest });
            }
        }
        found.sort_by(|a, b| a.id.cmp(&b.id));
        *self.found.write() = found;
    }

    fn get(&self, id: &str) -> Option<Found> {
        self.found.read().iter().find(|f| f.id == id).cloned()
    }

    fn row(&self, id: &str) -> Row {
        let c = self.conn.lock();
        c.query_row("SELECT enabled, approved, settings, users, listeners FROM plugins WHERE id = ?1", [id], |r| {
            Ok(Row {
                enabled: r.get::<_, i64>(0)? != 0,
                approved: serde_json::from_str(&r.get::<_, String>(1)?).unwrap_or_default(),
                settings: serde_json::from_str(&r.get::<_, String>(2)?).unwrap_or_default(),
                users: r.get::<_, i64>(3)? != 0,
                listeners: r.get::<_, i64>(4)? != 0,
            })
        })
        .optional()
        .ok()
        .flatten()
        .unwrap_or(Row { users: true, ..Default::default() })
    }

    fn save(&self, id: &str, r: &Row) -> Result<()> {
        self.conn.lock().execute(
            "INSERT INTO plugins(id, enabled, approved, settings, users, listeners, installed_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(id) DO UPDATE SET enabled = excluded.enabled, approved = excluded.approved, settings = excluded.settings,
                 users = excluded.users, listeners = excluded.listeners",
            params![id, r.enabled as i64, serde_json::to_string(&r.approved)?, serde_json::to_string(&r.settings)?, r.users as i64, r.listeners as i64, now()],
        )?;
        Ok(())
    }

    /// Settings values with the defaults filled in.
    fn values(m: &Manifest, r: &Row) -> Map<String, Value> {
        m.settings.iter().map(|d| (d.key.clone(), r.settings.get(&d.key).and_then(|v| check_value(d, v).ok()).unwrap_or_else(|| d.default.clone()))).collect()
    }

    fn usable(f: &Found, r: &Row) -> Option<Manifest> {
        let m = f.manifest.as_ref().ok()?;
        (r.enabled && m.hearth == API_VERSION && m.permissions.iter().all(|p| r.approved.contains(p))).then(|| m.clone())
    }

    /// Everything about every plugin (Settings → Plugins).
    pub fn list(&self) -> Vec<Value> {
        let found = self.found.read().clone();
        found.iter().map(|f| self.describe(f)).collect()
    }

    fn describe(&self, f: &Found) -> Value {
        let r = self.row(&f.id);
        match &f.manifest {
            Err(e) => json!({ "id": f.id, "name": f.id, "error": e, "enabled": false, "compatible": false }),
            Ok(m) => {
                let missing: Vec<&String> = m.permissions.iter().filter(|p| !r.approved.contains(*p)).collect();
                let compatible = m.hearth == API_VERSION;
                json!({
                    "id": m.id, "name": m.name, "version": m.version, "description": m.description, "hearth": m.hearth,
                    "compatible": compatible,
                    "error": if compatible { Value::Null } else { json!(format!("written for plugin API {}, this Hearth runs {API_VERSION}", m.hearth)) },
                    "enabled": r.enabled && compatible && missing.is_empty(),
                    "permissions": m.permissions.iter().map(|p| json!({ "id": p, "text": PERMISSIONS.iter().find(|(k, _)| k == p).map(|x| x.1).unwrap_or("") })).collect::<Vec<_>>(),
                    "approved": r.approved, "missing": missing,
                    "frontend": m.entry.is_some(), "backend": m.wasm.is_some(),
                    "hooks": m.hooks, "routes": m.routes, "foryou": m.foryou, "shared_writes": m.shared_writes,
                    "data_file": self.data_file(&m.id).filter(|f| f.exists()).map(|f| f.display().to_string()),
                    "devices": { "serial": m.serial },
                    "serial": if m.serial.is_empty() { Value::Null } else { crate::serial::plugin_json(&m.id) },
                    "backend_error": self.backend_error(&m.id),
                    "backend_status": self.runtime.lock().get(&m.id).map(|r| r.status.clone()).unwrap_or(Value::Null),
                    "backend_log": self.runtime.lock().get(&m.id).map(|r| r.log.iter().cloned().collect::<Vec<_>>()).unwrap_or_default(),
                    "roles": { "user": r.users, "listener": r.listeners },
                    "settings_schema": m.settings, "settings": Self::values(m, &r),
                })
            }
        }
    }

    /// Switched-on plugins allowed to use USB serial devices, and the ids each declares.
    pub fn serial_claims(&self) -> Vec<(String, Vec<String>)> {
        let found = self.found.read().clone();
        found
            .iter()
            .filter_map(|f| {
                let m = Self::usable(f, &self.row(&f.id))?;
                (m.permissions.iter().any(|p| p == "devices.serial") && !m.serial.is_empty()).then(|| (m.id.clone(), m.serial.clone()))
            })
            .collect()
    }

    /// Tell the serial module (and through it the bridges) which devices plugins may use now.
    pub fn sync_serial(&self) {
        crate::serial::set_claims(self.serial_claims());
    }

    /// The plugins `who` runs in the web app.
    pub fn active(&self, who: &Who) -> Vec<Value> {
        let found = self.found.read().clone();
        found
            .iter()
            .filter_map(|f| {
                let r = self.row(&f.id);
                let m = Self::usable(f, &r)?;
                let entry = m.entry.as_ref()?;
                if !may_use(who, &r) {
                    return None;
                }
                Some(json!({ "id": m.id, "name": m.name, "version": m.version, "entry": format!("/plugins/{}/{entry}", m.id), "settings": Self::values(&m, &r), "permissions": m.permissions }))
            })
            .collect()
    }

    /// Switch a built-in plugin on or off (kept as a `plugins` row; no row means on).
    pub fn set_builtin(&self, id: &str, on: bool) -> Result<()> {
        self.conn
            .lock()
            .execute("INSERT INTO plugins(id, enabled, installed_at) VALUES (?1, ?2, ?3) ON CONFLICT(id) DO UPDATE SET enabled = excluded.enabled", rusqlite::params![id, on as i64, now()])?;
        crate::builtins::set(id, on);
        tracing::info!("built-in plugin {id} switched {}", if on { "on" } else { "off" });
        Ok(())
    }

    /// Change a plugin: approve permissions, switch on or off, settings, roles.
    pub fn update(&self, id: &str, body: &Value) -> Result<Value, (StatusCode, String)> {
        let f = self.get(id).ok_or((StatusCode::NOT_FOUND, "no such plugin".into()))?;
        let m = f.manifest.clone().map_err(|e| (StatusCode::CONFLICT, format!("it can't be used: {e}")))?;
        let mut r = self.row(id);
        if let Some(a) = body.get("approve").and_then(|v| v.as_array()) {
            r.approved = a.iter().filter_map(|v| v.as_str()).filter(|p| m.permissions.iter().any(|q| q == p)).map(str::to_string).collect();
        }
        if let Some(s) = body.get("settings").and_then(|v| v.as_object()) {
            for (k, v) in s {
                let d = m.settings.iter().find(|d| d.key == *k).ok_or((StatusCode::BAD_REQUEST, format!("no setting \"{k}\"")))?;
                let v = check_value(d, v).map_err(|e| (StatusCode::BAD_REQUEST, e))?;
                r.settings.insert(k.clone(), v);
            }
        }
        if let Some(roles) = body.get("roles") {
            if let Some(u) = roles.get("user").and_then(|v| v.as_bool()) {
                r.users = u;
            }
            if let Some(l) = roles.get("listener").and_then(|v| v.as_bool()) {
                r.listeners = l;
            }
        }
        if let Some(on) = body.get("enabled").and_then(|v| v.as_bool()) {
            if on {
                if m.hearth != API_VERSION {
                    return Err((StatusCode::CONFLICT, format!("written for plugin API {}, this Hearth runs {API_VERSION}", m.hearth)));
                }
                if let Some(p) = m.permissions.iter().find(|p| !r.approved.contains(*p)) {
                    return Err((StatusCode::CONFLICT, format!("approve its permissions first (\"{p}\")")));
                }
            }
            if on && !r.enabled {
                // switched on again: a fresh start for its backend
                self.runtime.lock().entry(id.to_string()).or_default().faults.clear();
                let _ = self.conn.lock().execute("UPDATE plugins SET backend_error = '' WHERE id = ?1", [id]);
            }
            r.enabled = on;
        }
        self.save(id, &r).map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
        Ok(self.describe(&f))
    }

    /// Install (or update) from a zip. Returns the plugin and the permissions it newly asks for.
    pub fn install(&self, zip: &[u8]) -> Result<(Value, Vec<String>)> {
        if zip.len() > ZIP_MAX {
            bail!("the zip is larger than {} MB", ZIP_MAX >> 20);
        }
        let files = unzip(zip)?;
        let text = files.iter().find(|(n, _)| n == "plugin.toml").map(|(_, b)| String::from_utf8_lossy(b).into_owned()).unwrap_or_default();
        let m = parse_manifest(&text, None)?;
        if let Some(e) = &m.entry {
            if !files.iter().any(|(n, _)| n == e) {
                bail!("frontend.entry: {e} is missing");
            }
        }
        std::fs::create_dir_all(&self.dir)?;
        let tmp = self.dir.join(format!(".incoming-{}-{}", m.id, now()));
        let write = || -> Result<()> {
            for (name, bytes) in &files {
                let path = tmp.join(name);
                if let Some(parent) = path.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                std::fs::write(&path, bytes)?;
            }
            Ok(())
        };
        if let Err(e) = write() {
            let _ = std::fs::remove_dir_all(&tmp);
            return Err(e);
        }
        let target = self.dir.join(&m.id);
        let old = self.dir.join(format!(".old-{}-{}", m.id, now()));
        if target.exists() {
            std::fs::rename(&target, &old)?;
        }
        if let Err(e) = std::fs::rename(&tmp, &target) {
            let _ = std::fs::rename(&old, &target);
            return Err(e.into());
        }
        let _ = std::fs::remove_dir_all(&old);
        // asks for more than was approved: off until approved
        let mut r = self.row(&m.id);
        let new: Vec<String> = m.permissions.iter().filter(|p| !r.approved.contains(*p)).cloned().collect();
        if !new.is_empty() {
            r.enabled = false;
        }
        self.save(&m.id, &r)?;
        self.rescan();
        let f = self.get(&m.id).ok_or_else(|| anyhow!("installed, but not found again"))?;
        Ok((self.describe(&f), new))
    }

    /// Remove a plugin's files and state; its stored values too unless `keep_data`.
    pub fn remove(&self, id: &str, keep_data: bool) -> Result<bool> {
        let Some(f) = self.get(id) else { return Ok(false) };
        if f.dir.starts_with(&self.dir) && f.dir != self.dir {
            std::fs::remove_dir_all(&f.dir)?;
        }
        let c = self.conn.lock();
        c.execute("DELETE FROM plugins WHERE id = ?1", [id])?;
        if !keep_data {
            c.execute("DELETE FROM plugin_storage WHERE plugin = ?1", [id])?;
        }
        drop(c);
        // its own database (phase 6) goes with its data
        if let (false, Some(file)) = (keep_data, self.data_file(id)) {
            for suffix in ["", "-wal", "-shm", "-journal"] {
                let f = PathBuf::from(format!("{}{suffix}", file.display()));
                if f.exists() {
                    std::fs::remove_file(&f)?;
                }
            }
        }
        self.rescan();
        Ok(true)
    }

    /// A file of a plugin that is switched on, from its `web/` folder.
    pub fn file(&self, id: &str, rel: &str) -> Option<(PathBuf, &'static str)> {
        let f = self.get(id)?;
        Self::usable(&f, &self.row(id))?;
        if !safe_rel(rel) || !rel.starts_with("web/") {
            return None;
        }
        let web = f.dir.join("web").canonicalize().ok()?;
        let path = f.dir.join(rel).canonicalize().ok()?;
        if !path.starts_with(&web) || !path.is_file() {
            return None;
        }
        let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
        let ct = match ext.as_str() {
            "js" | "mjs" => "text/javascript; charset=utf-8",
            "css" => "text/css; charset=utf-8",
            "json" => "application/json",
            "html" => "text/html; charset=utf-8",
            "txt" | "md" | "milk" => "text/plain; charset=utf-8",
            "svg" => "image/svg+xml",
            "png" => "image/png",
            "jpg" | "jpeg" => "image/jpeg",
            "webp" => "image/webp",
            "gif" => "image/gif",
            "woff2" => "font/woff2",
            "woff" => "font/woff",
            "wasm" => "application/wasm",
            _ => "application/octet-stream",
        };
        Some((path, ct))
    }

    // ---------- for the backend runtime (crate::wasmhost) ----------

    /// The backends that should run now: plugins switched on, compatible, permissions approved,
    /// with a `[backend] wasm` module inside their folder.
    pub fn backends(&self) -> Vec<BackendSpec> {
        let found = self.found.read().clone();
        found
            .iter()
            .filter_map(|f| {
                let r = self.row(&f.id);
                let m = Self::usable(f, &r)?;
                let rel = m.wasm.as_ref()?;
                let dir = f.dir.canonicalize().ok()?;
                let wasm = f.dir.join(rel).canonicalize().ok()?;
                if !wasm.starts_with(&dir) || !wasm.is_file() {
                    return None;
                }
                let md = std::fs::metadata(&wasm).ok()?;
                let mtime = md.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_nanos());
                let settings = Value::Object(Self::values(&m, &r));
                let fingerprint = format!("{}|{}|{}|{:?}|{}|{}|{:?}|{:?}", m.version, md.len(), mtime, m.permissions, m.hosts.join(","), settings, m.hooks, m.routes);
                let has = |p: &str| m.permissions.iter().any(|x| x == p);
                let db = has("storage").then(|| self.data_file(&m.id)).flatten();
                let hearth_db = (db.is_some() && (has("library.read") || has("history.read"))).then(|| self.db.clone()).flatten();
                Some(BackendSpec {
                    id: m.id.clone(),
                    dir,
                    wasm,
                    hooks: m.hooks.clone(),
                    routes: m.routes.clone(),
                    act_as_caller: m.act_as_caller,
                    db,
                    hearth_db,
                    permissions: m.permissions.clone(),
                    hosts: m.hosts.clone(),
                    fingerprint,
                })
            })
            .collect()
    }

    /// A plugin's own database file (phase 6), None without a data folder (tests in memory).
    pub fn data_file(&self, id: &str) -> Option<PathBuf> {
        valid_id(id).then(|| self.data.as_ref().map(|d| d.join(format!("{id}.db")))).flatten()
    }

    /// Whether `who` may call a plugin's routes: it is on, has routes, `who` may use it, and has
    /// the role its manifest asks for. Err: the status and why.
    /// Whether a usable plugin's routes act as the person asking (`act_as_caller`).
    pub fn acts_as_caller(&self, id: &str) -> bool {
        self.get(id).is_some_and(|f| Self::usable(&f, &self.row(id)).is_some_and(|m| m.act_as_caller))
    }

    pub fn route_allowed(&self, id: &str, who: &Who) -> Result<(), (StatusCode, String)> {
        let nf = || (StatusCode::NOT_FOUND, format!("no plugin {id} with routes"));
        let f = self.get(id).ok_or_else(nf)?;
        let r = self.row(id);
        let m = Self::usable(&f, &r).ok_or_else(nf)?;
        let need = m.routes.as_deref().ok_or_else(nf)?;
        if !may_use(who, &r) {
            return Err((StatusCode::FORBIDDEN, format!("you may not use the plugin {}", m.name)));
        }
        let ok = match need {
            "admin" => who.is_admin(),
            "user" => match who {
                Who::Open | Who::Key => true,
                Who::User { user, .. } => matches!(user.role, Role::Admin | Role::User),
                _ => false,
            },
            _ => true,
        };
        if ok { Ok(()) } else { Err((StatusCode::FORBIDDEN, format!("only {} may use this", if need == "admin" { "admins" } else { "users" }))) }
    }

    /// Plugins that are on and add rows to "For you" (`[backend] foryou`): (id, name).
    pub fn foryou_plugins(&self) -> Vec<(String, String)> {
        let found = self.found.read().clone();
        found
            .iter()
            .filter_map(|f| {
                let m = Self::usable(f, &self.row(&f.id))?;
                m.foryou.then(|| (m.id.clone(), m.name.clone()))
            })
            .collect()
    }

    /// A backend's settings, defaults filled in (the `settings_get` host function).
    pub fn backend_settings(&self, id: &str) -> Value {
        match self.get(id).and_then(|f| f.manifest.ok()) {
            Some(m) => Value::Object(Self::values(&m, &self.row(id))),
            None => Value::Object(Map::new()),
        }
    }

    /// What the runtime reports about a backend (running, events dropped, …).
    pub fn backend_status(&self, id: &str, status: Value) {
        self.runtime.lock().entry(id.to_string()).or_default().status = status;
    }

    /// A line a backend logged (kept for Settings → Plugins, and in the server log).
    pub fn backend_log(&self, id: &str, line: String) {
        let mut rt = self.runtime.lock();
        let r = rt.entry(id.to_string()).or_default();
        if r.log.len() >= LOG_LINES {
            r.log.pop_front();
        }
        r.log.push_back(line);
    }

    /// A backend failed (trapped, ran out of time or memory). Returns true when this was the
    /// third time within ten minutes: the plugin has then been switched off.
    pub fn backend_failed(&self, id: &str, error: &str) -> bool {
        let now = std::time::Instant::now();
        let off = {
            let mut rt = self.runtime.lock();
            let r = rt.entry(id.to_string()).or_default();
            while r.faults.front().is_some_and(|t| now.duration_since(*t) > FAULT_WINDOW) {
                r.faults.pop_front();
            }
            r.faults.push_back(now);
            r.faults.len() >= FAULTS_MAX
        };
        let msg: String = error.chars().take(500).collect();
        let _ = self.conn.lock().execute("UPDATE plugins SET backend_error = ?2 WHERE id = ?1", params![id, msg]);
        self.backend_log(id, format!("error: {msg}"));
        if off {
            let mut r = self.row(id);
            r.enabled = false;
            let _ = self.save(id, &r);
            self.backend_log(id, format!("switched off after {FAULTS_MAX} errors within {} minutes", FAULT_WINDOW.as_secs() / 60));
            tracing::warn!("plugin {id}: switched off after {FAULTS_MAX} backend errors: {msg}");
        }
        off
    }

    /// A backend's last error ("" when none).
    pub fn backend_error(&self, id: &str) -> String {
        self.conn.lock().query_row("SELECT backend_error FROM plugins WHERE id = ?1", [id], |r| r.get(0)).optional().ok().flatten().unwrap_or_default()
    }

    /// Whether `id` is on and may keep data.
    fn storage_allowed(&self, id: &str) -> bool {
        self.get(id).is_some_and(|f| Self::usable(&f, &self.row(id)).is_some_and(|m| m.permissions.iter().any(|p| p == "storage")))
    }

    /// Whether users (not only admins) may write the plugin's shared values through the API
    /// (`[storage] shared_writes = "user"`).
    fn users_write_shared(&self, id: &str) -> bool {
        self.get(id).is_some_and(|f| Self::usable(&f, &self.row(id)).is_some_and(|m| m.shared_writes == "user"))
    }

    pub fn storage_get(&self, id: &str, scope: &str, key: &str) -> Result<Option<Value>> {
        let c = self.conn.lock();
        let v: Option<String> = c.query_row("SELECT value FROM plugin_storage WHERE plugin = ?1 AND scope = ?2 AND key = ?3", params![id, scope, key], |r| r.get(0)).optional()?;
        Ok(v.and_then(|s| serde_json::from_str(&s).ok()))
    }

    pub fn storage_keys(&self, id: &str, scope: &str) -> Result<Vec<String>> {
        let c = self.conn.lock();
        let mut st = c.prepare("SELECT key FROM plugin_storage WHERE plugin = ?1 AND scope = ?2 ORDER BY key")?;
        let keys = st.query_map(params![id, scope], |r| r.get(0))?.collect::<rusqlite::Result<Vec<String>>>()?;
        Ok(keys)
    }

    pub fn storage_set(&self, id: &str, scope: &str, key: &str, value: Option<&Value>) -> Result<(), (StatusCode, String)> {
        let c = self.conn.lock();
        let ise = |e: rusqlite::Error| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string());
        match value {
            None => {
                c.execute("DELETE FROM plugin_storage WHERE plugin = ?1 AND scope = ?2 AND key = ?3", params![id, scope, key]).map_err(ise)?;
            }
            Some(v) => {
                let text = v.to_string();
                if text.len() > VALUE_MAX {
                    return Err((StatusCode::PAYLOAD_TOO_LARGE, format!("a value may be at most {} KB", VALUE_MAX >> 10)));
                }
                let exists: bool =
                    c.query_row("SELECT 1 FROM plugin_storage WHERE plugin = ?1 AND scope = ?2 AND key = ?3", params![id, scope, key], |_| Ok(true)).optional().map_err(ise)?.unwrap_or(false);
                if !exists {
                    let n: i64 = c.query_row("SELECT COUNT(*) FROM plugin_storage WHERE plugin = ?1 AND scope = ?2", params![id, scope], |r| r.get(0)).map_err(ise)?;
                    if n >= KEYS_MAX {
                        return Err((StatusCode::PAYLOAD_TOO_LARGE, format!("at most {KEYS_MAX} values")));
                    }
                }
                c.execute(
                    "INSERT INTO plugin_storage(plugin, scope, key, value) VALUES (?1, ?2, ?3, ?4) ON CONFLICT(plugin, scope, key) DO UPDATE SET value = excluded.value",
                    params![id, scope, key, text],
                )
                .map_err(ise)?;
            }
        }
        Ok(())
    }
}

/// Whether `who` may use a plugin (its pages and storage): admins always, users and listeners
/// as chosen (guests count as listeners, devices as users).
fn may_use(who: &Who, r: &Row) -> bool {
    match who {
        Who::Open | Who::Key => true,
        Who::Nobody => false,
        Who::User { user, .. } => match user.role {
            Role::Admin => true,
            Role::User => r.users,
            _ => r.listeners,
        },
        Who::Guest => r.listeners,
        Who::Device { .. } => r.users,
    }
}

// ---------- HTTP ----------

fn plugins(s: &AppState) -> Result<&Arc<Plugins>, ApiError> {
    s.plugins.as_ref().ok_or_else(|| ApiError(StatusCode::NOT_FOUND, "plugins are off".into()))
}
fn admin(who: &Who) -> Result<(), ApiError> {
    if who.is_admin() { Ok(()) } else { Err(ApiError(StatusCode::FORBIDDEN, "only admins manage plugins".into())) }
}
fn err((code, msg): (StatusCode, String)) -> ApiError {
    ApiError(code, msg)
}
fn changed(s: &AppState) {
    if let Some(p) = &s.plugins {
        p.sync_serial();
    }
    let _ = s.events.send(Event::PluginsChanged);
}

pub fn routes(r: Router<AppState>) -> Router<AppState> {
    let r = r
        .route("/api/plugins", get(list).post(upload).layer(axum::extract::DefaultBodyLimit::max(ZIP_MAX + (1 << 20))))
        .route("/api/plugins/active", get(active))
        .route("/api/plugins/{id}", axum::routing::put(update).delete(remove))
        .route("/api/plugins/{id}/storage/{scope}", get(storage_keys))
        .route("/api/plugins/{id}/storage/{scope}/{key}", get(storage_get).put(storage_put).delete(storage_delete))
        .route("/api/plugins/{id}/r", axum::routing::any(route_root))
        .route("/api/plugins/{id}/r/{*rest}", axum::routing::any(route))
        .route("/api/foryou/plugins", get(foryou_rows))
        .route("/api/foryou/plugins/{id}/{item}/tracks", get(foryou_tracks))
        .route("/api/foryou/plugins/{id}/{item}/play", axum::routing::post(foryou_play))
        .route("/plugins/{id}/{*path}", get(file));
    // tests: send a plugin's backend message (`hearth_message`) without a backend
    if std::env::var("HEARTH_TEST_PLUGIN_MESSAGES").as_deref() == Ok("1") { r.route("/api/plugins/{id}/test-message", axum::routing::post(test_message)) } else { r }
}

async fn test_message(State(s): State<AppState>, axum::extract::Path(id): axum::extract::Path<String>, Json(data): Json<Value>) -> StatusCode {
    let _ = s.events.send(Event::PluginMessage { plugin: id, data });
    StatusCode::NO_CONTENT
}

/// Largest request body a plugin route takes.
const ROUTE_BODY_MAX: usize = 1 << 20;

async fn route_root(
    s: State<AppState>,
    who: axum::Extension<Who>,
    UrlPath(id): UrlPath<String>,
    q: axum::extract::RawQuery,
    method: axum::http::Method,
    headers: axum::http::HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    plugin_route(s, who, id, String::new(), q, method, headers, body).await
}

async fn route(
    s: State<AppState>,
    who: axum::Extension<Who>,
    UrlPath((id, rest)): UrlPath<(String, String)>,
    q: axum::extract::RawQuery,
    method: axum::http::Method,
    headers: axum::http::HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    plugin_route(s, who, id, rest, q, method, headers, body).await
}

/// A plugin's own route (phase 5): checked here (it is on, has routes, who may call them),
/// then answered by its backend's `http` export.
#[allow(clippy::too_many_arguments)]
async fn plugin_route(
    State(s): State<AppState>,
    axum::Extension(who): axum::Extension<Who>,
    id: String,
    rest: String,
    axum::extract::RawQuery(q): axum::extract::RawQuery,
    method: axum::http::Method,
    headers: axum::http::HeaderMap,
    body: axum::body::Bytes,
) -> Response {
    let fail = |code: StatusCode, msg: String| (code, Json(json!({ "error": msg }))).into_response();
    let Some(p) = s.plugins.as_ref() else { return fail(StatusCode::NOT_FOUND, "plugins are off".into()) };
    // a plugin acting as the caller needs a person: without a login (or with a wrong token),
    // 401 with a Bearer challenge, so API clients (MCP) know to ask for a token
    if matches!(who, Who::Nobody | Who::Guest) && p.acts_as_caller(&id) {
        let mut res = fail(StatusCode::UNAUTHORIZED, "log in with a person's Hearth API token (Authorization: Bearer)".into());
        res.headers_mut().insert(axum::http::header::WWW_AUTHENTICATE, axum::http::HeaderValue::from_static("Bearer realm=\"Hearth\""));
        return res;
    }
    if let Err((code, msg)) = p.route_allowed(&id, &who) {
        return fail(code, msg);
    }
    if body.len() > ROUTE_BODY_MAX {
        return fail(StatusCode::PAYLOAD_TOO_LARGE, "the request is too large".into());
    }
    let ct = headers.get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).unwrap_or("");
    let mut req = route_request(&who, method.as_str(), &format!("/{rest}"), &q.unwrap_or_default(), ct, &String::from_utf8_lossy(&body));
    // a few request headers a plugin may need (MCP sessions and versions), lowercased
    let mut hdrs = serde_json::Map::new();
    for name in ROUTE_REQUEST_HEADERS {
        if let Some(v) = headers.get(*name).and_then(|v| v.to_str().ok()) {
            hdrs.insert((*name).to_string(), Value::String(v.chars().take(500).collect()));
        }
    }
    req["headers"] = Value::Object(hdrs);
    match crate::hooks::route(&id, req, Some(who.clone())).await {
        Err(e) => fail(StatusCode::BAD_GATEWAY, format!("the plugin didn't answer: {e}")),
        Ok(v) => {
            let status = v["status"].as_u64().and_then(|c| StatusCode::from_u16(c as u16).ok()).unwrap_or(StatusCode::OK);
            let ct = v["content_type"].as_str().unwrap_or("application/json");
            // only text types: a plugin route can't serve pages that run as Hearth
            let ct = if ct.starts_with("application/json") || ct.starts_with("text/plain") { ct.to_string() } else { "text/plain; charset=utf-8".into() };
            let body = match &v["body"] {
                Value::String(t) => t.clone(),
                Value::Null => String::new(),
                other => other.to_string(),
            };
            let mut res = (status, [(header::CONTENT_TYPE, ct), (header::X_CONTENT_TYPE_OPTIONS, "nosniff".to_string())], body).into_response();
            // response headers from a short list only (MCP's session id, Allow on 405)
            if let Some(h) = v["headers"].as_object() {
                for (k, val) in h {
                    let k = k.to_ascii_lowercase();
                    if let (true, Some(val)) = (ROUTE_RESPONSE_HEADERS.contains(&k.as_str()), val.as_str()) {
                        if let (Ok(n), Ok(hv)) = (axum::http::HeaderName::from_bytes(k.as_bytes()), axum::http::HeaderValue::from_str(&val.chars().take(200).collect::<String>())) {
                            res.headers_mut().insert(n, hv);
                        }
                    }
                }
            }
            res
        }
    }
}

/// What a plugin's `http` export gets: the request, and who asks (their id and role).
fn route_request(who: &Who, method: &str, path: &str, query: &str, content_type: &str, body: &str) -> Value {
    let (user, role) = match who {
        Who::User { user, .. } => (json!({ "id": user.id, "name": user.name }), json!(user.role)),
        Who::Open | Who::Key => (Value::Null, json!("admin")),
        Who::Guest => (Value::Null, json!("listener")),
        Who::Device { label, .. } => (json!({ "device": label }), json!("device")),
        Who::Nobody => (Value::Null, Value::Null),
    };
    json!({ "method": method, "path": path, "query": query, "content_type": content_type, "body": body, "user": user, "role": role })
}

/// Call a plugin's route from Hearth itself, for `who` (the same checks as a request from
/// outside): the JSON it answered, or the status and why.
pub async fn call_route(s: &AppState, who: &Who, id: &str, method: &str, path: &str, body: Option<&Value>) -> Result<Value, (StatusCode, String)> {
    let p = s.plugins.as_ref().ok_or((StatusCode::NOT_FOUND, "plugins are off".to_string()))?;
    p.route_allowed(id, who)?;
    let (path, query) = path.split_once('?').unwrap_or((path, ""));
    let body = body.map(|b| b.to_string()).unwrap_or_default();
    let req = route_request(who, method, path, query, if body.is_empty() { "" } else { "application/json" }, &body);
    let v = crate::hooks::route(id, req, Some(who.clone())).await.map_err(|e| (StatusCode::BAD_GATEWAY, format!("the plugin {id} didn't answer: {e}")))?;
    let status = v["status"].as_u64().unwrap_or(200) as u16;
    let parsed: Value = match &v["body"] {
        Value::String(t) if t.is_empty() => Value::Null,
        Value::String(t) => serde_json::from_str(t).unwrap_or(Value::String(t.clone())),
        other => other.clone(),
    };
    if (200..300).contains(&status) {
        Ok(parsed)
    } else {
        let msg = parsed["error"].as_str().map(str::to_string).unwrap_or_else(|| format!("the plugin {id} answered {status}"));
        Err((StatusCode::from_u16(status).unwrap_or(StatusCode::BAD_GATEWAY), msg))
    }
}

// ---------- plugins' rows on "For you" (autoplaylists plan, phase 2) ----------

/// An item id from a plugin: letters, digits and `_ . : -`, so it fits one path part.
fn item_ok(s: &str) -> bool {
    !s.is_empty() && s.len() <= 120 && s != "." && s != ".." && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"_.:-".contains(&b))
}

/// The rows plugins add to "For you" for whoever asks: `{rows: [{plugin, plugin_name, id,
/// title, items: [{id, title, subtitle, covers, count, minutes, kind}]}]}`. A plugin that fails
/// or may not be used is left out (logged), so the page still shows the rest.
async fn foryou_rows(State(s): State<AppState>, axum::Extension(who): axum::Extension<Who>) -> ApiResult<Value> {
    let list = s.plugins.as_ref().map(|p| p.foryou_plugins()).unwrap_or_default();
    let mut rows = Vec::new();
    for (id, name) in list {
        match call_route(&s, &who, &id, "GET", "/foryou", None).await {
            Ok(v) => {
                for mut r in v["rows"].as_array().cloned().unwrap_or_default() {
                    let items: Vec<Value> = r["items"].as_array().cloned().unwrap_or_default().into_iter().filter(|it| it["id"].as_str().is_some_and(item_ok)).collect();
                    if items.is_empty() || r["title"].as_str().is_none() {
                        continue;
                    }
                    r["items"] = json!(items);
                    r["plugin"] = json!(id);
                    r["plugin_name"] = json!(name);
                    rows.push(r);
                }
            }
            Err((code, msg)) if code != StatusCode::FORBIDDEN && code != StatusCode::NOT_FOUND => tracing::warn!("plugin {id}: For you rows failed: {msg}"),
            Err(_) => {}
        }
    }
    Ok(Json(json!({ "rows": rows })))
}

/// One item's tracks (`{tracks: [ids], radio?: {…}}`), as the plugin gives them.
async fn foryou_tracks(State(s): State<AppState>, axum::Extension(who): axum::Extension<Who>, UrlPath((id, item)): UrlPath<(String, String)>) -> ApiResult<Value> {
    if !item_ok(&item) {
        return Err(ApiError(StatusCode::NOT_FOUND, "no such item".into()));
    }
    Ok(Json(call_route(&s, &who, &id, "GET", &format!("/foryou/{item}/tracks"), None).await.map_err(err)?))
}

#[derive(Deserialize)]
struct ForYouPlay {
    zone: String,
    /// "replace" (the default), "next" or "append".
    #[serde(default)]
    mode: Option<String>,
    #[serde(default)]
    shuffle: bool,
}

/// Play an item on a zone **as the caller**: the plugin only says which tracks; the queue is
/// changed through Hearth's own API with the caller's rights (zone limits, party mode). A radio
/// item then asks the plugin to keep the queue topped up (`POST /radio/follow`).
async fn foryou_play(State(s): State<AppState>, axum::Extension(who): axum::Extension<Who>, UrlPath((id, item)): UrlPath<(String, String)>, Json(b): Json<ForYouPlay>) -> ApiResult<Value> {
    if !item_ok(&item) || !item_ok(&b.zone) {
        return Err(ApiError(StatusCode::NOT_FOUND, "no such item or zone".into()));
    }
    let v = call_route(&s, &who, &id, "GET", &format!("/foryou/{item}/tracks?zone={}", b.zone), None).await.map_err(err)?;
    let mut ids: Vec<i64> = v["tracks"].as_array().map(|a| a.iter().filter_map(Value::as_i64).collect()).unwrap_or_default();
    if ids.is_empty() {
        return Err(ApiError(StatusCode::CONFLICT, "nothing to play yet".into()));
    }
    if b.shuffle {
        shuffle(&mut ids);
    }
    let mode = match b.mode.as_deref() {
        Some("next") => "next",
        Some("append") => "append",
        _ => "replace",
    };
    let (status, answer) = crate::changelog::call(&who, axum::http::Method::POST, &format!("/api/zones/{}/queue", b.zone), Some(&json!({ "track_ids": ids, "mode": mode }))).await;
    if !status.is_success() {
        return Err(ApiError(status, answer["error"].as_str().unwrap_or("the zone refused it").to_string()));
    }
    // (not when party mode made it a request: then the guests decide what plays)
    if v["radio"].is_object() && mode == "replace" && answer.get("requested").is_none() {
        if let Err((_, msg)) = call_route(&s, &who, &id, "POST", "/radio/follow", Some(&json!({ "zone": b.zone, "seed": v["radio"], "tracks": ids }))).await {
            tracing::warn!("plugin {id}: radio follow failed: {msg}");
        }
    }
    Ok(Json(json!({ "ok": true, "tracks": ids.len(), "zone": answer })))
}

/// Fisher–Yates with a small time-seeded generator (no need for good randomness here).
fn shuffle(v: &mut [i64]) {
    let mut x = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(7) | 1;
    for i in (1..v.len()).rev() {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        v.swap(i, (x % (i as u64 + 1)) as usize);
    }
}

async fn list(State(s): State<AppState>, axum::Extension(who): axum::Extension<Who>) -> ApiResult<Value> {
    admin(&who)?;
    let p = plugins(&s)?;
    p.rescan();
    p.sync_serial();
    Ok(Json(
        json!({ "api": API_VERSION, "dir": p.dir().display().to_string(), "permissions": PERMISSIONS.iter().map(|(k, t)| json!({ "id": k, "text": t })).collect::<Vec<_>>(), "plugins": p.list(), "builtins": crate::builtins::list() }),
    ))
}

async fn active(State(s): State<AppState>, axum::Extension(who): axum::Extension<Who>) -> ApiResult<Value> {
    let list = s.plugins.as_ref().map(|p| p.active(&who)).unwrap_or_default();
    Ok(Json(json!({ "api": API_VERSION, "plugins": list, "builtins_off": crate::builtins::off() })))
}

async fn upload(State(s): State<AppState>, axum::Extension(who): axum::Extension<Who>, body: axum::body::Bytes) -> ApiResult<Value> {
    admin(&who)?;
    let p = plugins(&s)?.clone();
    let (plugin, new) = tokio::task::spawn_blocking(move || p.install(&body))
        .await
        .map_err(|e| ApiError(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
        .map_err(|e| ApiError(StatusCode::BAD_REQUEST, e.to_string()))?;
    changed(&s);
    Ok(Json(json!({ "plugin": plugin, "new_permissions": new })))
}

async fn update(State(s): State<AppState>, axum::Extension(who): axum::Extension<Who>, UrlPath(id): UrlPath<String>, Json(body): Json<Value>) -> ApiResult<Value> {
    admin(&who)?;
    let p = plugins(&s)?;
    // a built-in plugin: only on or off (plugins plan, phase 7)
    if crate::builtins::is_builtin(&id) {
        let on = body.get("enabled").and_then(|v| v.as_bool()).ok_or_else(|| ApiError(StatusCode::BAD_REQUEST, "a built-in plugin can only be switched on or off".into()))?;
        p.set_builtin(&id, on).map_err(|e| ApiError(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
        changed(&s);
        return Ok(Json(crate::builtins::list().into_iter().find(|b| b["id"] == id.as_str()).unwrap_or(Value::Null)));
    }
    let v = p.update(&id, &body).map_err(err)?;
    changed(&s);
    Ok(Json(v))
}

#[derive(Deserialize)]
struct RemoveQuery {
    #[serde(default)]
    keep_data: bool,
}

async fn remove(State(s): State<AppState>, axum::Extension(who): axum::Extension<Who>, UrlPath(id): UrlPath<String>, Query(q): Query<RemoveQuery>) -> ApiResult<Value> {
    admin(&who)?;
    let p = plugins(&s)?;
    if !p.remove(&id, q.keep_data).map_err(|e| ApiError(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))? {
        return Err(ApiError(StatusCode::NOT_FOUND, "no such plugin".into()));
    }
    changed(&s);
    Ok(Json(json!({ "removed": id, "kept_data": q.keep_data })))
}

/// The storage scope for `who`: "shared", or "u:<id>" for "user". Writing shared values needs an
/// admin, or also a user when the plugin's manifest says `[storage] shared_writes = "user"`
/// (never listeners, guests or devices). A plugin's backend writes its storage itself.
fn scope(p: &Plugins, id: &str, who: &Who, scope: &str, write: bool) -> Result<String, ApiError> {
    if !p.storage_allowed(id) {
        return Err(ApiError(StatusCode::FORBIDDEN, "this plugin isn't on or may not keep data".into()));
    }
    let r = p.row(id);
    if !may_use(who, &r) {
        return Err(ApiError(StatusCode::FORBIDDEN, "your role may not use this plugin".into()));
    }
    match scope {
        "shared" => {
            let may_write = match who {
                Who::Open | Who::Key => true,
                Who::User { user, .. } => user.role == Role::Admin || (user.role == Role::User && p.users_write_shared(id)),
                _ => false,
            };
            if write && !may_write {
                return Err(ApiError(StatusCode::FORBIDDEN, "only admins change this plugin's shared values".into()));
            }
            Ok("shared".into())
        }
        "user" => match who {
            Who::Open | Who::Key => Ok("u:0".into()),
            Who::User { user, .. } => Ok(format!("u:{}", user.id)),
            _ => Err(ApiError(StatusCode::FORBIDDEN, "only people who are logged in keep their own values".into())),
        },
        _ => Err(ApiError(StatusCode::NOT_FOUND, "scope: user or shared".into())),
    }
}
fn valid_key(k: &str) -> Result<(), ApiError> {
    if !k.is_empty() && k.len() <= 100 && k.bytes().all(|b| b.is_ascii_alphanumeric() || b".-_".contains(&b)) {
        Ok(())
    } else {
        Err(ApiError(StatusCode::BAD_REQUEST, "key: letters, digits, . - _ (at most 100)".into()))
    }
}
fn ise(e: anyhow::Error) -> ApiError {
    ApiError(StatusCode::INTERNAL_SERVER_ERROR, e.to_string())
}

async fn storage_keys(State(s): State<AppState>, axum::Extension(who): axum::Extension<Who>, UrlPath((id, sc)): UrlPath<(String, String)>) -> ApiResult<Value> {
    let p = plugins(&s)?;
    let sc = scope(p, &id, &who, &sc, false)?;
    Ok(Json(json!({ "keys": p.storage_keys(&id, &sc).map_err(ise)? })))
}

async fn storage_get(State(s): State<AppState>, axum::Extension(who): axum::Extension<Who>, UrlPath((id, sc, key)): UrlPath<(String, String, String)>) -> ApiResult<Value> {
    let p = plugins(&s)?;
    valid_key(&key)?;
    let sc = scope(p, &id, &who, &sc, false)?;
    Ok(Json(json!({ "value": p.storage_get(&id, &sc, &key).map_err(ise)? })))
}

async fn storage_put(State(s): State<AppState>, axum::Extension(who): axum::Extension<Who>, UrlPath((id, sc, key)): UrlPath<(String, String, String)>, Json(body): Json<Value>) -> ApiResult<Value> {
    let p = plugins(&s)?;
    valid_key(&key)?;
    let sc = scope(p, &id, &who, &sc, true)?;
    let value = body.get("value").ok_or_else(|| ApiError(StatusCode::BAD_REQUEST, "{\"value\": …} needed".into()))?;
    p.storage_set(&id, &sc, &key, Some(value)).map_err(err)?;
    Ok(Json(json!({ "ok": true })))
}

async fn storage_delete(State(s): State<AppState>, axum::Extension(who): axum::Extension<Who>, UrlPath((id, sc, key)): UrlPath<(String, String, String)>) -> ApiResult<Value> {
    let p = plugins(&s)?;
    valid_key(&key)?;
    let sc = scope(p, &id, &who, &sc, true)?;
    p.storage_set(&id, &sc, &key, None).map_err(err)?;
    Ok(Json(json!({ "ok": true })))
}

async fn file(State(s): State<AppState>, UrlPath((id, path)): UrlPath<(String, String)>) -> Response {
    let Some(p) = s.plugins.as_ref() else { return StatusCode::NOT_FOUND.into_response() };
    let Some((full, ct)) = p.file(&id, &path) else { return StatusCode::NOT_FOUND.into_response() };
    match tokio::fs::read(&full).await {
        Ok(bytes) => ([(header::CONTENT_TYPE, ct), (header::CACHE_CONTROL, "no-cache"), (header::X_CONTENT_TYPE_OPTIONS, "nosniff")], bytes).into_response(),
        Err(_) => StatusCode::NOT_FOUND.into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MANIFEST: &str = r#"
id = "links"
name = "Links"
version = "1.0.0"
hearth = 1
permissions = ["storage", "storage"]
[frontend]
entry = "web/main.js"
[settings]
title = { kind = "text", label = "Title", default = "Links", max = 40 }
count = { kind = "num", min = 1, max = 9, default = 3 }
style = { kind = "choice", options = [["list", "List"], ["grid", "Grid"]], default = "grid" }
show = { kind = "bool", default = true }
"#;

    #[test]
    fn manifests() {
        let m = parse_manifest(MANIFEST, None).unwrap();
        assert_eq!(m.permissions, vec!["storage"], "duplicates dropped");
        assert_eq!(m.shared_writes, "admin", "shared values: admins only by default");
        let users = format!("{MANIFEST}\n[storage]\nshared_writes = \"user\"\n");
        assert_eq!(parse_manifest(&users, None).unwrap().shared_writes, "user");
        assert!(parse_manifest(&users.replace("\"user\"", "\"anyone\""), None).is_err());
        assert_eq!(m.settings.iter().map(|d| d.key.as_str()).collect::<Vec<_>>(), vec!["title", "count", "style", "show"], "in the file's order");
        assert_eq!(m.settings[2].default, json!("grid"));
        for (bad, why) in [
            (MANIFEST.replace("\"links\"", "\"Links\""), "id"),
            (MANIFEST.replace("\"links\"", "\"core\""), "reserved id"),
            (MANIFEST.replace("[\"storage\", \"storage\"]", "[\"root\"]"), "permission"),
            (MANIFEST.replace("web/main.js", "../main.js"), "entry outside"),
            (MANIFEST.replace("web/main.js", "main.js"), "entry not under web/"),
            (MANIFEST.replace("default = 3", "default = 30"), "default out of range"),
            (MANIFEST.replace("default = \"grid\"", "default = \"tiles\""), "choice default"),
            (MANIFEST.replace("hearth = 1", "hearth = 1\nsurprise = 2"), "unknown key"),
        ] {
            assert!(parse_manifest(&bad, None).is_err(), "{why}");
        }
        let d = &m.settings[1];
        assert!(check_value(d, &json!(5)).is_ok() && check_value(d, &json!(10)).is_err() && check_value(d, &json!("5")).is_err());
        assert!(check_value(&m.settings[0], &json!("a\nb")).is_err(), "one line only");
    }

    fn zip(files: &[(&str, &[u8])]) -> Vec<u8> {
        // stored entries, like `zip -0`
        let (mut out, mut central) = (Vec::new(), Vec::new());
        for (name, data) in files {
            let mut h = flate2::Crc::new();
            h.update(data);
            let off = out.len() as u32;
            out.extend_from_slice(&[0x50, 0x4b, 0x03, 0x04, 20, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
            out.extend_from_slice(&h.sum().to_le_bytes());
            out.extend_from_slice(&(data.len() as u32).to_le_bytes());
            out.extend_from_slice(&(data.len() as u32).to_le_bytes());
            out.extend_from_slice(&(name.len() as u16).to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(name.as_bytes());
            out.extend_from_slice(data);
            central.extend_from_slice(&[0x50, 0x4b, 0x01, 0x02, 20, 0, 20, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
            central.extend_from_slice(&h.sum().to_le_bytes());
            central.extend_from_slice(&(data.len() as u32).to_le_bytes());
            central.extend_from_slice(&(data.len() as u32).to_le_bytes());
            central.extend_from_slice(&(name.len() as u16).to_le_bytes());
            central.extend_from_slice(&[0; 12]);
            central.extend_from_slice(&off.to_le_bytes());
            central.extend_from_slice(name.as_bytes());
        }
        let cd = out.len() as u32;
        out.extend_from_slice(&central);
        out.extend_from_slice(&[0x50, 0x4b, 0x05, 0x06, 0, 0, 0, 0]);
        out.extend_from_slice(&(files.len() as u16).to_le_bytes());
        out.extend_from_slice(&(files.len() as u16).to_le_bytes());
        out.extend_from_slice(&(central.len() as u32).to_le_bytes());
        out.extend_from_slice(&cd.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out
    }

    #[test]
    fn zips() {
        let z = zip(&[("links/plugin.toml", MANIFEST.as_bytes()), ("links/web/main.js", b"export function activate() {}")]);
        let files = unzip(&z).unwrap();
        assert_eq!(files.iter().map(|f| f.0.as_str()).collect::<Vec<_>>(), vec!["plugin.toml", "web/main.js"], "the top folder unwrapped");
        assert!(unzip(&zip(&[("plugin.toml", b"x"), ("../evil", b"x")])).is_err());
        assert!(unzip(&zip(&[("plugin.toml", b"x"), ("/etc/passwd", b"x")])).is_err()); // platform-ok
        // Windows paths are refused on every system
        for evil in ["C:/Windows/evil.dll", "C:evil", "web/x:stream", "\\\\server\\share\\x", "web\\..\\..\\x", "web/CON", "web/nul.txt", "web/x.", "web/x "] {
            assert!(unzip(&zip(&[("plugin.toml", b"x"), (evil, b"x")])).is_err(), "{evil}");
        }
        assert!(safe_rel("web/main.js") && safe_rel("web/icons/console.svg") && safe_rel("a.b/c"));
        assert!(unzip(&zip(&[("readme.txt", b"x")])).is_err(), "no manifest");
        assert!(unzip(b"PK not really").is_err());
        let mut broken = zip(&[("plugin.toml", b"hello")]);
        let i = broken.windows(5).position(|w| w == b"hello").unwrap();
        broken[i] = b'j';
        assert!(unzip(&broken).is_err(), "checksum");
    }

    #[test]
    fn install_approve_enable_store() {
        let dir = std::env::temp_dir().join(format!("hearth-plugins-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let p = Plugins::open(Path::new(":memory:"), dir.clone()).unwrap();
        let (v, new) = p.install(&zip(&[("plugin.toml", MANIFEST.as_bytes()), ("web/main.js", b"export function activate() {}")])).unwrap();
        assert_eq!(new, vec!["storage"]);
        assert_eq!(v["enabled"], false);
        assert!(p.update("links", &json!({ "enabled": true })).is_err(), "permissions first");
        let v = p.update("links", &json!({ "approve": ["storage"], "enabled": true, "settings": { "count": 5 } })).unwrap();
        assert_eq!((v["enabled"].clone(), v["settings"]["count"].clone(), v["settings"]["title"].clone()), (json!(true), json!(5.0), json!("Links")));
        assert!(p.update("links", &json!({ "settings": { "count": 99 } })).is_err());
        assert!(p.file("links", "web/main.js").is_some() && p.file("links", "plugin.toml").is_none() && p.file("links", "web/../plugin.toml").is_none());
        let guest = Who::Guest;
        assert!(p.active(&Who::Open).len() == 1 && p.active(&guest).is_empty(), "listeners only when allowed");
        p.storage_set("links", "shared", "k", Some(&json!({ "a": 1 }))).unwrap();
        assert_eq!(p.storage_get("links", "shared", "k").unwrap(), Some(json!({ "a": 1 })));
        assert!(p.storage_set("links", "shared", "big", Some(&json!("x".repeat(VALUE_MAX + 1)))).is_err());
        // an update asking for more: off until approved
        let more = MANIFEST.replace("[\"storage\", \"storage\"]", "[\"storage\", \"notify\"]").replace("1.0.0", "1.1.0");
        let (v, new) = p.install(&zip(&[("plugin.toml", more.as_bytes()), ("web/main.js", b"export function activate() {}")])).unwrap();
        assert_eq!((v["enabled"].clone(), new), (json!(false), vec!["notify".to_string()]));
        assert!(p.file("links", "web/main.js").is_none(), "files only while on");
        assert!(p.remove("links", false).unwrap() && !dir.join("links").exists());
        assert_eq!(p.storage_get("links", "shared", "k").unwrap(), None, "data removed");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
