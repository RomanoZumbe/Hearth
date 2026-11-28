//! Write Hearth plugin backends in Rust (plugin API 1).
//!
//! A backend is a WASM module (`wasm32-unknown-unknown`) that Hearth runs in a sandbox. It
//! exports any of these functions (all optional):
//!
//! ```ignore
//! use hearth_plugin::*;
//!
//! #[plugin_fn]
//! pub fn init(_: String) -> FnResult<()> {
//!     every("refresh", 600)?;              // tick("refresh") every 10 minutes
//!     Ok(())
//! }
//!
//! #[plugin_fn]
//! pub fn on_event(input: String) -> FnResult<()> {   // needs the "events" permission
//!     if let Event::PlayEnded { play } = event(&input)? {
//!         info(&format!("{} ended, heard {} ms", play.title, play.heard_ms.unwrap_or(0)));
//!     }
//!     Ok(())
//! }
//!
//! #[plugin_fn]
//! pub fn tick(name: String) -> FnResult<()> { Ok(()) }
//! ```
//!
//! Everything else goes through the functions here, which call Hearth's host functions. Each
//! checks the permissions the admin approved (`storage`, `notify`, `http` with the hosts in
//! `[backend] hosts`); a missing one comes back as an `Err`.

use extism_pdk::*;
use serde::{Deserialize, Serialize};
use serde_json::Value;

// `#[plugin_fn]` expands to paths under `extism_pdk`: `use hearth_plugin::*;` brings it along.
pub use extism_pdk;
pub use extism_pdk::{plugin_fn, Error, FnResult};
pub use serde_json;

#[host_fn("extism:host/user")]
extern "ExtismHost" {
    fn hearth_log(level: String, text: String) -> String;
    fn hearth_settings() -> String;
    fn hearth_kv_get(scope: String, key: String) -> String;
    fn hearth_kv_set(scope: String, key: String, value: String) -> String;
    fn hearth_schedule(name: String, spec: String) -> String;
    fn hearth_notify(body: String) -> String;
    fn hearth_http(request: String) -> String;
}

/// A panic's message goes to the plugin's log (a panic itself only shows up as a trap).
fn panic_to_log() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        std::panic::set_hook(Box::new(|info| {
            let _ = unsafe { hearth_log("error".into(), format!("panic: {info}")) };
        }));
    });
}

/// Hearth answers "error: …" when it refuses something.
fn checked(answer: String) -> Result<String, Error> {
    match answer.strip_prefix("error: ") {
        Some(e) => Err(Error::msg(e.to_string())),
        None => Ok(answer),
    }
}

// ---------- log ----------

/// A line in Hearth's log and in Settings → Plugins. `level`: "debug", "info", "warn", "error".
pub fn log(level: &str, text: &str) {
    panic_to_log();
    let _ = unsafe { hearth_log(level.into(), text.into()) };
}
pub fn info(text: &str) {
    log("info", text)
}
pub fn warn(text: &str) {
    log("warn", text)
}
pub fn error(text: &str) {
    log("error", text)
}

// ---------- settings ----------

/// The plugin's settings (`[settings]` in plugin.toml), as the admin set them, defaults filled in.
pub fn settings() -> Value {
    panic_to_log();
    unsafe { hearth_settings() }.ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or(Value::Null)
}

/// One setting as text ("" when missing).
pub fn setting_str(key: &str) -> String {
    settings()[key].as_str().unwrap_or("").to_string()
}

/// One setting as a yes/no.
pub fn setting_bool(key: &str) -> bool {
    settings()[key].as_bool().unwrap_or(false)
}

// ---------- storage ----------

/// Where a stored value lives: shared by the plugin, or a person's own (the same values the
/// plugin's web part keeps with `hearth.storage.user`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Scope {
    Shared,
    User(i64),
}

impl Scope {
    fn text(self) -> String {
        match self {
            Scope::Shared => "shared".into(),
            Scope::User(id) => format!("u:{id}"),
        }
    }
}

/// Small JSON values (at most 64 KB each, 500 per scope). Needs the `storage` permission.
pub mod kv {
    use super::*;

    /// A stored value; `Value::Null` when there is none.
    pub fn get(scope: Scope, key: &str) -> Result<Value, Error> {
        let s = checked(unsafe { hearth_kv_get(scope.text(), key.into()) }?)?;
        Ok(serde_json::from_str(&s).unwrap_or(Value::Null))
    }

    /// Store a value (`Value::Null` removes it). Keys: letters, digits and `.` `-` `_`.
    pub fn set(scope: Scope, key: &str, value: &Value) -> Result<(), Error> {
        checked(unsafe { hearth_kv_set(scope.text(), key.into(), value.to_string()) }?).map(|_| ())
    }

    pub fn remove(scope: Scope, key: &str) -> Result<(), Error> {
        set(scope, key, &Value::Null)
    }
}

// ---------- schedules ----------

/// Call `tick(name)` every `seconds` (at least 1). The same name again replaces it.
pub fn every(name: &str, seconds: u64) -> Result<(), Error> {
    checked(unsafe { hearth_schedule(name.into(), format!("every:{seconds}")) }?).map(|_| ())
}

/// Call `tick(name)` by a cron expression in the server's local time: minute hour
/// day-of-month month day-of-week, e.g. "30 4 * * *" (daily at 4:30) or "*/15 * * * 1-5".
pub fn cron(name: &str, expr: &str) -> Result<(), Error> {
    checked(unsafe { hearth_schedule(name.into(), format!("cron:{expr}")) }?).map(|_| ())
}

/// Stop a schedule.
pub fn unschedule(name: &str) -> Result<(), Error> {
    checked(unsafe { hearth_schedule(name.into(), "off".into()) }?).map(|_| ())
}

// ---------- notifications ----------

/// A toast in the web app: to one person (`Some(user id)`) or to everyone. Needs `notify`.
pub fn notify(title: &str, body: &str, user: Option<i64>) -> Result<(), Error> {
    let v = serde_json::json!({ "title": title, "body": body, "user": user });
    checked(unsafe { hearth_notify(v.to_string()) }?).map(|_| ())
}

// ---------- HTTP ----------

/// HTTP, only to the hosts in `[backend] hosts` and with the `http` permission. Redirects
/// aren't followed; 10 s and 4 MB per response. A refused request is an `Err`.
pub mod http {
    use super::*;

    /// A response: status and body as text.
    pub struct Response {
        pub status: u16,
        pub body: String,
    }

    /// Send a request. `headers`: (name, value) pairs.
    pub fn request(method: &str, url: &str, headers: &[(&str, &str)], body: Option<&str>) -> Result<Response, Error> {
        let h: serde_json::Map<String, Value> = headers.iter().map(|(k, v)| (k.to_string(), Value::String(v.to_string()))).collect();
        let req = serde_json::json!({ "method": method, "url": url, "headers": h, "body": body });
        let res = checked(unsafe { hearth_http(req.to_string()) }?)?;
        let v: Value = serde_json::from_str(&res)?;
        Ok(Response { status: v["status"].as_u64().unwrap_or(0) as u16, body: v["body"].as_str().unwrap_or("").to_string() })
    }

    pub fn get(url: &str, headers: &[(&str, &str)]) -> Result<Response, Error> {
        request("GET", url, headers, None)
    }

    /// POST a JSON value.
    pub fn post_json(url: &str, headers: &[(&str, &str)], body: &Value) -> Result<Response, Error> {
        let mut h: Vec<(&str, &str)> = headers.to_vec();
        h.push(("Content-Type", "application/json"));
        request("POST", url, &h, Some(&body.to_string()))
    }
}

// ---------- events ----------

/// A play in the listening history (events `play_started` and `play_ended`).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Play {
    pub id: i64,
    /// "library", "radio", "stream" or "input".
    pub kind: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub album_artist: String,
    pub track_id: Option<i64>,
    pub album_id: Option<i64>,
    pub duration_ms: Option<i64>,
    pub zone_id: Option<String>,
    pub zone_name: String,
    pub source: Option<String>,
    /// When it started (ms since 1970).
    pub started: i64,
    /// Whose play it is (who queued or started it), when Hearth has user accounts.
    pub user_id: Option<i64>,
    pub user_name: Option<String>,
    /// Others who listened along (a shared listening session).
    pub along: Vec<i64>,
    /// `play_ended` only: when it ended, how long it was heard, and whether it counts as a play
    /// by the Last.fm rule (at least 30 s, and half its length or 4 minutes).
    pub ended: Option<i64>,
    pub heard_ms: Option<i64>,
    pub counted: Option<bool>,
}

/// A server event (with the `events` permission). The ones a plugin is most likely to want are
/// typed; everything else arrives as `Other` (see `raw` for its JSON).
#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Event {
    PlayStarted { play: Play },
    PlayEnded { play: Play },
    /// A zone changed: its whole state (see Hearth's `/api/zones`).
    ZoneChanged { zone: Value },
    ZoneRemoved { zone_id: String },
    ScanFinished { added: u64, updated: u64, removed: u64, total: u64 },
    PlaylistChanged { id: i64 },
    #[serde(other)]
    Other,
}

/// The event `on_event` received.
pub fn event(input: &str) -> Result<Event, Error> {
    panic_to_log();
    Ok(serde_json::from_str(input)?)
}

/// The event as plain JSON (for events that aren't typed above).
pub fn raw(input: &str) -> Result<Value, Error> {
    panic_to_log();
    Ok(serde_json::from_str(input)?)
}
