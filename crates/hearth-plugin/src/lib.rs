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
    fn hearth_message(body: String) -> String;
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

/// A message to the plugin's own web part: browsers running it get `data` through
/// `hearth.messages.on(fn)`. JSON, at most 16 KB. Every browser running the plugin gets it, so
/// say in it whom it is for.
pub fn message(data: &serde_json::Value) -> Result<(), Error> {
    checked(unsafe { hearth_message(data.to_string()) }?).map(|_| ())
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

// ---------- base64 (serial data and covers travel as base64) ----------

/// Standard base64 with padding.
pub mod b64 {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

    pub fn encode(input: &[u8]) -> String {
        let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
        for c in input.chunks(3) {
            let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
            out.push(T[(n >> 18) as usize & 63] as char);
            out.push(T[(n >> 12) as usize & 63] as char);
            out.push(if c.len() > 1 { T[(n >> 6) as usize & 63] as char } else { '=' });
            out.push(if c.len() > 2 { T[n as usize & 63] as char } else { '=' });
        }
        out
    }

    /// None when it isn't base64.
    pub fn decode(input: &str) -> Option<Vec<u8>> {
        let mut out = Vec::with_capacity(input.len() / 4 * 3);
        let (mut acc, mut bits) = (0u32, 0u32);
        for &b in input.as_bytes() {
            let v = match b {
                b'A'..=b'Z' => b - b'A',
                b'a'..=b'z' => b - b'a' + 26,
                b'0'..=b'9' => b - b'0' + 52,
                b'+' => 62,
                b'/' => 63,
                b'=' | b'\n' | b'\r' => continue,
                _ => return None,
            };
            acc = acc << 6 | v as u32;
            bits += 6;
            if bits >= 8 {
                bits -= 8;
                out.push((acc >> bits) as u8);
            }
        }
        Some(out)
    }
}

// ---------- zones and the library (phase 5) ----------

#[host_fn("extism:host/user")]
extern "ExtismHost" {
    fn hearth_get(path: String) -> String;
    fn hearth_zone(zone: String, what: String, body: String) -> String;
    fn hearth_library(method: String, path: String, body: String) -> String;
    fn hearth_cover(request: String) -> String;
    fn hearth_levels(zone: String) -> String;
    fn hearth_serial_devices() -> String;
    fn hearth_serial_open(device: String, baud: String) -> String;
    fn hearth_serial_write(handle: String, data: String) -> String;
    fn hearth_serial_set(handle: String, settings: String) -> String;
    fn hearth_serial_close(handle: String) -> String;
    fn hearth_serial_flash(device: String, image: String, offset: String) -> String;
    fn hearth_serial_flash_status(device: String) -> String;
}

/// The answer of a call through Hearth's API: an HTTP status and the JSON body.
fn api_body(answer: String) -> Result<Value, Error> {
    let v: Value = serde_json::from_str(&checked(answer)?)?;
    let status = v["status"].as_u64().unwrap_or(0);
    if (200..300).contains(&status) {
        Ok(v["body"].clone())
    } else {
        let msg = v["body"]["error"].as_str().map(str::to_string).unwrap_or_else(|| v["body"].to_string());
        Err(Error::msg(format!("HTTP {status}: {msg}")))
    }
}

/// Read from Hearth's API as the plugin: `/api/zones…`, `/api/outputs…`, `/api/inputs…`,
/// `/api/bridges…` (`zones.read`) or `/api/albums…`, `/api/artists…`, `/api/tracks…`,
/// `/api/search…`, `/api/query…`, `/api/playlists…`, `/api/favorites…`, `/api/radio…`,
/// `/api/tags…`, `/api/foryou…` (`library.read`).
pub fn get(path: &str) -> Result<Value, Error> {
    api_body(unsafe { hearth_get(path.into()) }?)
}

/// Zones: what plays, and telling them what to do (`zones.read`, `zones.control`). Commands go
/// through Hearth's API as the plugin, so zone limits and party mode apply.
pub mod zones {
    use super::*;

    /// Every zone (as `/api/zones` gives them).
    pub fn list() -> Result<Vec<Value>, Error> {
        Ok(get("/api/zones")?.as_array().cloned().unwrap_or_default())
    }

    /// POST `/api/zones/<zone>/<what>`: `what` is `control`, `queue`, `radio`, `input` or `url`.
    pub fn post(zone: &str, what: &str, body: &Value) -> Result<Value, Error> {
        api_body(unsafe { hearth_zone(zone.into(), what.into(), body.to_string()) }?)
    }

    /// A control: `{"action": "play_pause"}`, `{"action": "next"}`, `{"action": "volume", "volume": 40}` …
    pub fn control(zone: &str, body: &Value) -> Result<(), Error> {
        post(zone, "control", body).map(|_| ())
    }
}

/// Changing the library through Hearth's API (`library.write`): tags on items, playlists and
/// favourites. The plugin acts for the household with an admin's rights on these routes only (an
/// admin approved the permission): playlists and favourites it makes are the household's, and the
/// change log names "plugin <id>". Deleting tags or playlists and editing metadata aren't
/// available to plugins.
pub mod library {
    use super::*;

    fn send(method: &str, path: &str, body: Option<&Value>) -> Result<Value, Error> {
        api_body(unsafe { hearth_library(method.into(), path.into(), body.map(|b| b.to_string()).unwrap_or_default()) }?)
    }

    /// Tag an album, artist or track (`kind`) with an existing tag (`{"id": …}`) or a new one
    /// by name (`{"name": …}`), as `POST /api/tags/of/<kind>/<id>` takes it.
    pub fn tag(kind: &str, id: i64, body: &Value) -> Result<Value, Error> {
        send("POST", &format!("/api/tags/of/{kind}/{id}"), Some(body))
    }

    /// Take a tag off an item.
    pub fn untag(kind: &str, id: i64, tag: i64) -> Result<(), Error> {
        send("DELETE", &format!("/api/tags/of/{kind}/{id}/{tag}"), None).map(|_| ())
    }

    /// A new tag (`POST /api/tags`).
    pub fn create_tag(body: &Value) -> Result<Value, Error> {
        send("POST", "/api/tags", Some(body))
    }

    /// A new playlist (`{"name", "track_ids"?}`); returns it with its id.
    pub fn create_playlist(body: &Value) -> Result<Value, Error> {
        send("POST", "/api/playlists", Some(body))
    }

    /// Rename a playlist or change its visibility (`PATCH /api/playlists/<id>`).
    pub fn edit_playlist(id: i64, body: &Value) -> Result<Value, Error> {
        send("PATCH", &format!("/api/playlists/{id}"), Some(body))
    }

    /// Add tracks to a playlist (`{"track_ids": [...]}`).
    pub fn add_to_playlist(id: i64, body: &Value) -> Result<Value, Error> {
        send("POST", &format!("/api/playlists/{id}/tracks"), Some(body))
    }

    /// Add a favourite (`{"kind", "id"}` as `POST /api/favorites` takes it).
    pub fn favorite(body: &Value) -> Result<Value, Error> {
        send("POST", "/api/favorites", Some(body))
    }

    /// Remove a favourite.
    pub fn unfavorite(kind: &str, id: i64) -> Result<(), Error> {
        send("DELETE", &format!("/api/favorites/{kind}/{id}"), None).map(|_| ())
    }

    /// Any other allowed change: `method` POST/PATCH/DELETE on one of the routes above.
    pub fn send_raw(method: &str, path: &str, body: Option<&Value>) -> Result<Value, Error> {
        send(method, path, body)
    }
}

/// An album's cover, cropped square and scaled to `w`×`h` (at most 400), as RGB565
/// little-endian bytes (`library.read`).
pub fn cover_rgb565(album_id: i64, w: u32, h: u32) -> Result<Vec<u8>, Error> {
    let req = serde_json::json!({ "album_id": album_id, "w": w, "h": h, "fmt": "rgb565le" });
    let s = checked(unsafe { hearth_cover(req.to_string()) }?)?;
    b64::decode(&s).ok_or_else(|| Error::msg("bad cover data"))
}

/// The live levels of a zone arrive at the export `on_levels` (about 30 a second) until this
/// is called with another zone or `""` (`audio.spectrum`).
pub fn follow_levels(zone: &str) -> Result<(), Error> {
    checked(unsafe { hearth_levels(zone.into()) }?).map(|_| ())
}

/// What `on_levels` receives: per channel [rms, peak] in dBFS.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Levels {
    pub zone: String,
    pub l: [f32; 2],
    pub r: [f32; 2],
}

pub fn levels(input: &str) -> Result<Levels, Error> {
    Ok(serde_json::from_str(input)?)
}

// ---------- USB serial devices on bridges (`devices.serial`) ----------

/// USB serial devices the plugin declared (`[devices] serial`), plugged into Hearth's bridges.
/// What an open port receives arrives at the export `on_serial` (see [`serial::message`]).
pub mod serial {
    use super::*;

    /// The declared devices plugged in now (`id`, `bridge`, `bridge_name`, `vid`, `pid`,
    /// `serial`, `product`, `port`, `open_by`).
    pub fn devices() -> Result<Vec<Value>, Error> {
        let s = checked(unsafe { hearth_serial_devices() }?)?;
        Ok(serde_json::from_str::<Value>(&s)?.as_array().cloned().unwrap_or_default())
    }

    /// Open a device (by its `id`); the handle names it in `on_serial` and the calls below.
    pub fn open(device: &str, baud: u32) -> Result<u32, Error> {
        let s = checked(unsafe { hearth_serial_open(device.into(), baud.to_string()) }?)?;
        s.trim().parse().map_err(|_| Error::msg(format!("odd handle {s}")))
    }

    pub fn write(handle: u32, data: &[u8]) -> Result<(), Error> {
        checked(unsafe { hearth_serial_write(handle.to_string(), b64::encode(data)) }?).map(|_| ())
    }

    /// Set the modem lines (`None` leaves one as it is).
    pub fn set_lines(handle: u32, dtr: Option<bool>, rts: Option<bool>) -> Result<(), Error> {
        let v = serde_json::json!({ "dtr": dtr, "rts": rts });
        checked(unsafe { hearth_serial_set(handle.to_string(), v.to_string()) }?).map(|_| ())
    }

    pub fn close(handle: u32) {
        let _ = unsafe { hearth_serial_close(handle.to_string()) };
    }

    /// Have the bridge flash an ESP32 image at `offset` (in the background; the port closes).
    pub fn flash(device: &str, image: &[u8], offset: u32) -> Result<(), Error> {
        checked(unsafe { hearth_serial_flash(device.into(), b64::encode(image), offset.to_string()) }?).map(|_| ())
    }

    /// How a flash of this plugin's goes (`state`, `done`, `total`, `message`), or `Null`.
    pub fn flash_status(device: &str) -> Result<Value, Error> {
        let s = checked(unsafe { hearth_serial_flash_status(device.into()) }?)?;
        Ok(serde_json::from_str(&s).unwrap_or(Value::Null))
    }

    /// What `on_serial` received.
    #[derive(Clone, Debug, Default)]
    pub struct Message {
        pub handle: u32,
        pub data: Vec<u8>,
        /// The port closed (unplugged, the bridge went, a flash took it), and why.
        pub closed: Option<String>,
        pub error: Option<String>,
    }

    pub fn message(input: &str) -> Result<Message, Error> {
        let v: Value = serde_json::from_str(input)?;
        Ok(Message {
            handle: v["handle"].as_u64().unwrap_or(0) as u32,
            data: v["data"].as_str().and_then(b64::decode).unwrap_or_default(),
            closed: v["closed"].as_str().map(str::to_string),
            error: v["error"].as_str().map(str::to_string),
        })
    }
}

// ---------- hooks and routes (phase 5) ----------

/// Synchronous hooks (`[backend] hooks = [...]`, the `hooks` permission). Export
/// `hook_<name>(input: String) -> FnResult<String>` and answer with one of these; Hearth waits
/// at most 200 ms for each plugin and goes ahead without it when it is slower or fails.
///
/// ```ignore
/// #[plugin_fn]
/// pub fn hook_queue_add(input: String) -> FnResult<String> {
///     let q: Value = serde_json::from_str(&input)?;
///     if q["items"].as_array().map_or(0, |a| a.len()) > 500 {
///         return Ok(hooks::veto("that's a lot at once"));
///     }
///     Ok(hooks::pass())
/// }
/// ```
pub mod hooks {
    use super::*;

    /// No change.
    pub fn pass() -> String {
        "{}".into()
    }
    /// Stop the action (`queue_add`, `import`), with a reason people see.
    pub fn veto(why: &str) -> String {
        serde_json::json!({ "veto": why }).to_string()
    }
    /// `queue_add`: keep only these items (indices into `items`, in this order).
    pub fn keep(indices: &[usize]) -> String {
        serde_json::json!({ "keep": indices }).to_string()
    }
    /// `scan_track`: tags to give the track.
    pub fn tags(names: &[&str]) -> String {
        serde_json::json!({ "tags": names }).to_string()
    }
    /// `search`: results of the plugin's own, (title, subtitle, url); `url` is `https://…` or
    /// an app link `#/…`.
    pub fn results(results: &[(&str, &str, &str)]) -> String {
        let r: Vec<Value> = results.iter().map(|(t, s, u)| serde_json::json!({ "title": t, "subtitle": s, "url": u })).collect();
        serde_json::json!({ "results": r }).to_string()
    }
}

/// A request to one of the plugin's routes (`[backend] routes = "any" | "user" | "admin"`): the
/// export `http(input: String) -> FnResult<String>` answers `/api/plugins/<id>/r/<path>`.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Request {
    pub method: String,
    /// Below the plugin's routes: "/album/12".
    pub path: String,
    pub query: String,
    pub content_type: String,
    pub body: String,
    /// The person asking (`{"id", "name"}`), or null for guests and devices.
    pub user: Value,
    /// "admin", "user", "listener", "device".
    pub role: String,
    /// A few request headers, lowercased (`mcp-session-id`, `mcp-protocol-version`, `accept`,
    /// `user-agent`, `last-event-id`).
    pub headers: Value,
}

impl Request {
    pub fn parse(input: &str) -> Result<Request, Error> {
        Ok(serde_json::from_str(input)?)
    }
    /// The person's id, when a person asks.
    pub fn user_id(&self) -> Option<i64> {
        self.user["id"].as_i64()
    }
    /// The body as JSON (Null when empty or not JSON).
    pub fn json(&self) -> Value {
        serde_json::from_str(&self.body).unwrap_or(Value::Null)
    }
    /// A request header (lowercase name), when it was sent.
    pub fn header(&self, name: &str) -> Option<String> {
        self.headers[name].as_str().map(str::to_string)
    }
    /// One query parameter (as given, not decoded).
    pub fn param(&self, key: &str) -> Option<String> {
        self.query.split('&').find_map(|kv| kv.split_once('=').filter(|(k, _)| *k == key).map(|(_, v)| v.to_string()))
    }
}

/// A route's answer: JSON with a status.
pub fn respond(status: u16, body: &Value) -> String {
    serde_json::json!({ "status": status, "content_type": "application/json", "body": body.to_string() }).to_string()
}

/// A route's answer with response headers (only `mcp-session-id`, `allow` and `cache-control`
/// get through). `body` None: an empty body (e.g. 202 Accepted).
pub fn respond_with(status: u16, body: Option<&Value>, headers: &[(&str, &str)]) -> String {
    let h: serde_json::Map<String, Value> = headers.iter().map(|(k, v)| ((*k).to_string(), Value::String((*v).to_string()))).collect();
    serde_json::json!({ "status": status, "content_type": "application/json", "body": body.map(|b| b.to_string()).unwrap_or_default(), "headers": h }).to_string()
}

/// A route's answer as plain text.
pub fn respond_text(status: u16, text: &str) -> String {
    serde_json::json!({ "status": status, "content_type": "text/plain; charset=utf-8", "body": text }).to_string()
}

// ---------- its own database (phase 6) ----------

#[host_fn("extism:host/user")]
extern "ExtismHost" {
    fn hearth_db_exec(sql: String, params: String) -> String;
    fn hearth_db_query(sql: String, params: String) -> String;
}

/// The plugin's own SQLite database (with the `storage` permission): its `migrations/NNN-….sql`
/// run once each, in order, when the backend starts. With `library.read` (and `history.read`
/// for `plays`) Hearth's library is attached read-only as `hearth`:
/// `SELECT t.title, r.stars FROM ratings r JOIN hearth.tracks t ON t.id = r.track_id`.
pub mod db {
    use super::*;

    /// What a query answered.
    #[derive(Clone, Debug, Default, Deserialize)]
    pub struct Rows {
        pub columns: Vec<String>,
        pub rows: Vec<Vec<Value>>,
    }

    impl Rows {
        /// Each row as an object by column name.
        pub fn objects(&self) -> Vec<serde_json::Map<String, Value>> {
            self.rows.iter().map(|r| self.columns.iter().cloned().zip(r.iter().cloned()).collect()).collect()
        }
    }

    /// One statement with parameters (`?1`, `?2` … or `?`): how many rows changed, the last id.
    pub fn exec(sql: &str, params: &[Value]) -> Result<(u64, i64), Error> {
        let s = checked(unsafe { hearth_db_exec(sql.into(), Value::Array(params.to_vec()).to_string()) }?)?;
        let v: Value = serde_json::from_str(&s)?;
        Ok((v["changes"].as_u64().unwrap_or(0), v["last_id"].as_i64().unwrap_or(0)))
    }

    /// A query (at most 10 000 rows; blobs come as `{"b64": …}`).
    pub fn query(sql: &str, params: &[Value]) -> Result<Rows, Error> {
        let s = checked(unsafe { hearth_db_query(sql.into(), Value::Array(params.to_vec()).to_string()) }?)?;
        Ok(serde_json::from_str(&s)?)
    }
}

// ---------- measuring speakers (room correction plan, part B) ----------

#[host_fn("extism:host/user")]
extern "ExtismHost" {
    fn hearth_test_signal(output: String, request: String, samples: String) -> String;
    fn hearth_test_signal_stop(output: String) -> String;
    fn hearth_capture(input: String, seconds: String) -> String;
    fn hearth_capture_take(handle: String) -> String;
    fn hearth_correction(output: String, action: String, body: String) -> String;
    fn hearth_pair_levels(output: String, action: String, body: String) -> String;
}

fn pcm16(samples: &[f32]) -> String {
    let mut b = Vec::with_capacity(samples.len() * 2);
    for v in samples {
        b.extend(((v.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes());
    }
    b64::encode(&b)
}

/// Mono 16-bit base64 back to samples.
pub fn pcm16_decode(data: &str) -> Option<Vec<f32>> {
    Some(b64::decode(data)?.chunks_exact(2).map(|c| i16::from_le_bytes([c[0], c[1]]) as f32 / 32768.0).collect())
}

/// Test signals on a speaker (`outputs.test_signal`). Hearth enforces the limits: the person
/// confirmed, at most −20 dBFS RMS (the signal is scaled to `level_db`), at most 30 s, on a
/// speaker alone in an idle zone.
pub mod test_signal {
    use super::*;

    /// Play `samples` (mono, 48 kHz) on `output`'s `channel` ("left", "right", "both").
    /// Answers how long it plays (s).
    pub fn play(output: &str, channel: &str, level_db: f64, confirm: bool, samples: &[f32]) -> Result<f64, Error> {
        let req = serde_json::json!({ "channel": channel, "level_db": level_db, "confirm": confirm });
        let s = checked(unsafe { hearth_test_signal(output.into(), req.to_string(), pcm16(samples)) }?)?;
        let v: Value = serde_json::from_str(&s)?;
        Ok(v["seconds"].as_f64().unwrap_or(0.0))
    }

    pub fn stop(output: &str) -> Result<(), Error> {
        checked(unsafe { hearth_test_signal_stop(output.into()) }?).map(|_| ())
    }
}

/// Short recordings from a live input (`audio.capture`): at most 40 s, mono.
pub mod capture {
    use super::*;

    pub fn start(input: &str, seconds: f64) -> Result<u32, Error> {
        let s = checked(unsafe { hearth_capture(input.into(), seconds.to_string()) }?)?;
        s.trim().parse().map_err(|_| Error::msg("bad recording handle"))
    }

    /// `None` while it records; then (rate, samples). Taking it forgets it.
    pub fn take(handle: u32) -> Result<Option<(u32, Vec<f32>)>, Error> {
        let s = checked(unsafe { hearth_capture_take(handle.to_string()) }?)?;
        let v: Value = serde_json::from_str(&s)?;
        if v["state"] != "done" {
            return Ok(None);
        }
        let samples = pcm16_decode(v["samples"].as_str().unwrap_or("")).ok_or_else(|| Error::msg("bad recording data"))?;
        Ok(Some((v["rate"].as_u64().unwrap_or(48_000) as u32, samples)))
    }
}

/// A speaker's room correction (`outputs.correction`).
pub mod correction {
    use super::*;

    /// `{"correction": …, "active", "headroom_db", …}`.
    pub fn get(output: &str) -> Result<Value, Error> {
        Ok(serde_json::from_str(&checked(unsafe { hearth_correction(output.into(), "get".into(), String::new()) }?)?)?)
    }

    /// Replace the correction (as `/api/outputs/<id>/correction` takes it; its filter stays).
    pub fn put(output: &str, correction: &Value) -> Result<Value, Error> {
        Ok(serde_json::from_str(&checked(unsafe { hearth_correction(output.into(), "put".into(), correction.to_string()) }?)?)?)
    }

    /// Install an impulse response (WAV or FLAC bytes) as the speaker's filter.
    pub fn fir(output: &str, name: &str, wav: &[u8]) -> Result<Value, Error> {
        let body = serde_json::json!({ "name": name, "wav": b64::encode(wav) });
        Ok(serde_json::from_str(&checked(unsafe { hearth_correction(output.into(), "fir".into(), body.to_string()) }?)?)?)
    }
}

/// A Sonos stereo pair's speaker levels (`outputs.correction`): how loud each side plays under
/// the pair's volume, 0–100 (Sonos' channel volumes; not dB).
pub mod pair_levels {
    use super::*;

    /// `{"pair": {"name", "left", "right"} or null, "levels": {"left", "right"} or null}`:
    /// `pair` is null for a speaker that isn't in a stereo pair.
    pub fn get(output: &str) -> Result<Value, Error> {
        Ok(serde_json::from_str(&checked(unsafe { hearth_pair_levels(output.into(), "get".into(), String::new()) }?)?)?)
    }

    /// Set both sides (0–100 each); answers as [`get`], with the levels the pair now has.
    pub fn set(output: &str, left: u8, right: u8) -> Result<Value, Error> {
        let body = serde_json::json!({ "left": left, "right": right });
        Ok(serde_json::from_str(&checked(unsafe { hearth_pair_levels(output.into(), "put".into(), body.to_string()) }?)?)?)
    }
}

// ---------- acting for the person asking; suggestions (AI plan) ----------

#[host_fn("extism:host/user")]
extern "ExtismHost" {
    fn hearth_act_via(tool: String) -> String;
    fn hearth_suggest(body: String) -> String;
}

/// During a route call of a plugin with `[backend] act_as_caller = true`: name the tool the
/// person uses (e.g. "Claude Desktop"), so what they change shows as "<person> via <tool>" in
/// the activity feed and the change log.
pub fn act_via(tool: &str) -> Result<(), Error> {
    checked(unsafe { hearth_act_via(tool.into()) }?).map(|_| ())
}

/// File a suggestion into Review (`suggest`): nothing changes until someone accepts it there.
/// `{"kind": "metadata", "target": {"kind": "track"|"album", "ids": [..]}, "changes": {"set": {..}}, "reason": "…"}`
/// or `{"kind": "correction", "target": {"output": id}, "changes": {correction config}, "reason": "…"}`.
/// Returns the stored suggestion.
pub fn suggest(suggestion: &Value) -> Result<Value, Error> {
    Ok(serde_json::from_str(&checked(unsafe { hearth_suggest(suggestion.to_string()) }?)?)?)
}

// ---------- other plugins' routes (plugins.read) ----------

#[host_fn("extism:host/user")]
extern "ExtismHost" {
    fn hearth_plugin(method: String, path: String, body: String) -> String;
}

/// Other plugins' routes (`plugins.read`), as whoever this plugin acts for; never its own.
/// `get("/api/plugins/<other>/r/…")` reads them too.
pub mod plugins {
    use super::*;

    /// `method` (GET, POST, PUT or DELETE) to `/api/plugins/<other>/r/…`. Changes only during a
    /// route call of an `act_as_caller` backend, as the person asking. The answer's JSON body,
    /// or the status and error.
    pub fn call(method: &str, path: &str, body: Option<&Value>) -> Result<Value, Error> {
        api_body(unsafe { hearth_plugin(method.into(), path.into(), body.map(|b| b.to_string()).unwrap_or_default()) }?)
    }

    /// POST JSON to another plugin's route.
    pub fn post(path: &str, body: &Value) -> Result<Value, Error> {
        call("POST", path, Some(body))
    }
}
