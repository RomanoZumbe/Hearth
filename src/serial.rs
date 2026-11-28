//! USB serial devices on bridges, for plugins (knob plan, phase 3; `plan/plugins.md`).
//!
//! A plugin declares USB ids in its manifest (`[devices] serial = ["303a:1001"]`) and asks for
//! the `devices.serial` permission. Once it is approved and switched on, every bridge with the
//! `serial` feature is told to offer devices with those ids ([`proto::SerialOffer`]); the
//! bridges report what is plugged in. A plugin then opens a device, exchanges bytes with it,
//! sets its speed and DTR/RTS lines, and can have an ESP32-based device flashed. The bridge
//! knows nothing about the device; this module knows nothing about it either. What the bytes
//! mean is the plugin's business.
//!
//! **For plugins** (the WASM host functions of plugins phase 4 call these): [`devices`],
//! [`open`] → [`Port`] (`write`, `read`, `set_lines`, `set_baud`, `close`), [`flash`] and
//! [`flash_status`]. Every call names the plugin; a plugin only sees and uses devices its
//! approved manifest declares.
//!
//! **HTTP:** `GET /api/serial` (admins): every device and the flashes, for Settings → Plugins.
//! `GET /serial/flash/<token>.bin`: an image a bridge downloads while it flashes (an
//! unguessable token, only during the flash; bridges can't log in). With `HEARTH_TEST_SERIAL=1`
//! the tests also get `/api/serial/test/...`, which acts as a plugin through this interface.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Result};
use axum::extract::{Path as UrlPath, Query, State};
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::api::{ApiError, ApiResult, AppState};
use crate::auth::Who;
use crate::events::{Event, EventTx};
use crate::proto::{self, Msg, SerialCtl, SerialDevice, SerialEvent, SerialFlash};

/// The largest image a plugin may have flashed.
pub const MAX_IMAGE: usize = 16 << 20;
/// How long `open` waits for the bridge to say it opened the port.
const OPEN_WAIT: Duration = Duration::from_secs(5);
/// Bytes a port keeps for its reader before older ones are dropped.
const READ_BACKLOG: usize = 1 << 20;

/// A device a plugin may use: `id` is `<bridge key>/<device id on the bridge>`.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Device {
    pub id: String,
    pub bridge: String,
    pub bridge_name: String,
    /// What the bridge reports (its own id for the device is `dev.id`).
    #[serde(skip)]
    pub dev: SerialDevice,
    pub vid: String,
    pub pid: String,
    pub serial: String,
    pub manufacturer: String,
    pub product: String,
    pub port: String,
    /// The plugins whose manifest declares it (and that are approved and on).
    pub plugins: Vec<String>,
    /// Open right now, by this plugin.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub open_by: Option<String>,
}

impl Device {
    fn new(id: String, bridge: String, dev: SerialDevice, plugins: Vec<String>, open_by: Option<String>) -> Self {
        Device {
            id,
            bridge,
            bridge_name: String::new(),
            vid: dev.vid.clone(),
            pid: dev.pid.clone(),
            serial: dev.serial.clone(),
            manufacturer: dev.manufacturer.clone(),
            product: dev.product.clone(),
            port: dev.port.clone(),
            dev,
            plugins,
            open_by,
        }
    }
}

/// How a flash goes.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct FlashStatus {
    pub device: String,
    pub plugin: String,
    /// "requested", "downloading", "connecting", "writing", "verifying", "done", "failed"
    pub state: String,
    pub done: u64,
    pub total: u64,
    pub message: String,
    /// Unix ms of the last change.
    pub at: i64,
}

/// What a port's reader gets.
#[derive(Debug, Clone, PartialEq)]
pub enum PortEvent {
    Data(Vec<u8>),
    /// The port closed (unplugged, the bridge went away, a flash took it over).
    Closed(String),
    Error(String),
}

struct Open {
    plugin: String,
    device: String,
    bridge: String,
    tx: mpsc::Sender<PortEvent>,
    /// Bytes in flight to the reader (backlog limit).
    queued: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    opened: Option<mpsc::Sender<Result<(), String>>>,
}

#[derive(Default)]
struct Registry {
    /// Approved, switched-on plugins and the USB ids each declares.
    claims: Vec<(String, Vec<String>)>,
    /// Devices plugged into each bridge (what it offers).
    devices: HashMap<String, Vec<SerialDevice>>,
    handles: HashMap<u32, Open>,
    flashes: HashMap<String, FlashStatus>,
    /// Images being downloaded: token → (image, device).
    images: HashMap<String, (std::sync::Arc<Vec<u8>>, String)>,
}

fn registry() -> &'static Mutex<Registry> {
    static R: OnceLock<Mutex<Registry>> = OnceLock::new();
    R.get_or_init(|| Mutex::new(Registry::default()))
}

static EVENTS: OnceLock<EventTx> = OnceLock::new();
static NEXT: AtomicU32 = AtomicU32::new(1);

pub fn init(events: EventTx) {
    let _ = EVENTS.set(events);
}

/// Tell the web app something changed (devices, a flash), at most every 0.3 s for progress.
fn changed(progress: bool) {
    static LAST: Mutex<Option<Instant>> = Mutex::new(None);
    if progress {
        let mut last = LAST.lock();
        if last.is_some_and(|t| t.elapsed() < Duration::from_millis(300)) {
            return;
        }
        *last = Some(Instant::now());
    }
    if let Some(e) = EVENTS.get() {
        let _ = e.send(Event::SerialChanged);
    }
}

fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

fn offer_ids(r: &Registry) -> Vec<String> {
    let mut ids: Vec<String> = r.claims.iter().flat_map(|(_, p)| p.iter().cloned()).collect();
    ids.sort();
    ids.dedup();
    ids
}

/// The plugins that may use devices, and the ids each declares (from the plugins module,
/// whenever plugins change). Bridges get the new offer; ports of plugins that lost a device
/// are closed.
pub fn set_claims(claims: Vec<(String, Vec<String>)>) {
    let (offer, closed) = {
        let mut r = registry().lock();
        let before = offer_ids(&r);
        r.claims = claims;
        let after = offer_ids(&r);
        // a plugin that may no longer use its open device loses it
        let lost: Vec<u32> = r
            .handles
            .iter()
            .filter(|(_, o)| {
                let Some(dev) = find(&r, &o.device) else { return true };
                !claimed_by(&r, &dev.dev).contains(&o.plugin)
            })
            .map(|(h, _)| *h)
            .collect();
        let closed: Vec<(u32, Open)> = lost.into_iter().filter_map(|h| r.handles.remove(&h).map(|o| (h, o))).collect();
        ((before != after).then_some(after), closed)
    };
    let none_closed = closed.is_empty();
    for (h, o) in closed {
        let _ = crate::bridge::send_to(&o.bridge, Msg::SerialCtl(SerialCtl { handle: h, action: "close".into(), ..Default::default() }));
        let _ = o.tx.send(PortEvent::Closed("the plugin may no longer use it".into()));
    }
    let something = offer.is_some() || !none_closed;
    if let Some(ids) = offer {
        for key in crate::bridge::online_with("serial") {
            let _ = crate::bridge::send_to(&key, Msg::SerialOffer(proto::SerialOffer { ids: ids.clone() }));
        }
    }
    // only when the offer or the open ports really changed: listing the plugins re-sends the
    // claims, and an event every time made Settings → Plugins re-render itself in a loop
    if something {
        changed(false);
    }
}

/// A bridge with the `serial` feature connected: tell it what to offer.
pub fn bridge_online(key: &str) {
    let ids = offer_ids(&registry().lock());
    let _ = crate::bridge::send_to(key, Msg::SerialOffer(proto::SerialOffer { ids }));
}

/// A bridge went away: its devices go, its ports close, its flashes fail.
pub fn bridge_gone(key: &str) {
    let closed: Vec<Open> = {
        let mut r = registry().lock();
        r.devices.remove(key);
        let hs: Vec<u32> = r.handles.iter().filter(|(_, o)| o.bridge == key).map(|(h, _)| *h).collect();
        let prefix = format!("{key}/");
        for f in r.flashes.values_mut().filter(|f| f.device.starts_with(&prefix) && !matches!(f.state.as_str(), "done" | "failed")) {
            f.state = "failed".into();
            f.message = "the bridge went away".into();
            f.at = now_ms();
        }
        r.images.retain(|_, (_, d)| !d.starts_with(&prefix));
        hs.into_iter().filter_map(|h| r.handles.remove(&h)).collect()
    };
    for o in closed {
        let _ = o.tx.send(PortEvent::Closed("the bridge went away".into()));
    }
    changed(false);
}

/// Message 34 from a bridge.
pub fn bridge_devices(key: &str, list: proto::SerialDevices) {
    let list: Vec<SerialDevice> = list
        .devices
        .into_iter()
        .filter(|d| proto::valid_usb_pattern(&format!("{}:{}", d.vid, d.pid)) && !d.id.is_empty() && d.id.len() <= 100 && !d.id.contains('/'))
        .map(|mut d| {
            for s in [&mut d.serial, &mut d.manufacturer, &mut d.product, &mut d.port] {
                *s = s.chars().filter(|c| !c.is_control()).take(100).collect();
            }
            d
        })
        .take(32)
        .collect();
    tracing::info!("bridge {key}: {} serial device(s){}", list.len(), if list.is_empty() { String::new() } else { format!(": {}", list.iter().map(|d| d.id.as_str()).collect::<Vec<_>>().join(", ")) });
    registry().lock().devices.insert(key.to_string(), list);
    changed(false);
}

/// Message 37 from a bridge.
pub fn bridge_event(key: &str, e: SerialEvent) {
    let mut r = registry().lock();
    match e.kind.as_str() {
        "opened" | "closed" | "error" => {
            let Some(o) = r.handles.get_mut(&e.handle).filter(|o| o.bridge == key) else { return };
            match e.kind.as_str() {
                "opened" => {
                    if let Some(tx) = o.opened.take() {
                        let _ = tx.send(Ok(()));
                    }
                }
                "error" => {
                    if let Some(tx) = o.opened.take() {
                        let _ = tx.send(Err(e.message.clone()));
                        r.handles.remove(&e.handle);
                    } else {
                        let _ = o.tx.send(PortEvent::Error(e.message.clone()));
                    }
                }
                _ => {
                    if let Some(o) = r.handles.remove(&e.handle) {
                        if let Some(tx) = o.opened {
                            let _ = tx.send(Err(e.message.clone()));
                        }
                        let _ = o.tx.send(PortEvent::Closed(if e.message.is_empty() { "closed".into() } else { e.message.clone() }));
                    }
                }
            }
        }
        "flash" => {
            let device = format!("{key}/{}", e.dev);
            let Some(f) = r.flashes.get_mut(&device) else { return };
            let done = matches!(e.state.as_str(), "done" | "failed");
            f.state = e.state.chars().take(20).collect();
            f.done = e.done;
            f.total = e.total;
            f.message = e.message.chars().take(300).collect();
            f.at = now_ms();
            if done {
                tracing::info!("serial {device}: flash {}{}", f.state, if f.message.is_empty() { String::new() } else { format!(" ({})", f.message) });
                r.images.retain(|_, (_, d)| d != &device);
            }
            drop(r);
            changed(!done);
        }
        _ => {}
    }
}

/// Message 36 from a bridge: bytes for the port's reader.
pub fn bridge_data(key: &str, handle: u32, data: Vec<u8>) {
    let r = registry().lock();
    let Some(o) = r.handles.get(&handle).filter(|o| o.bridge == key) else { return };
    if o.queued.load(Ordering::Relaxed) + data.len() > READ_BACKLOG {
        return; // the plugin doesn't read: drop rather than grow without bound
    }
    o.queued.fetch_add(data.len(), Ordering::Relaxed);
    let _ = o.tx.send(PortEvent::Data(data));
}

fn find<'a>(r: &'a Registry, id: &str) -> Option<Device> {
    let (key, dev) = id.split_once('/')?;
    let d = r.devices.get(key)?.iter().find(|d| d.id == dev)?;
    Some(Device::new(id.to_string(), key.to_string(), d.clone(), vec![], None))
}

fn claimed_by(r: &Registry, d: &SerialDevice) -> Vec<String> {
    r.claims.iter().filter(|(_, pats)| pats.iter().any(|p| proto::usb_id_matches(p, &d.vid, &d.pid))).map(|(id, _)| id.clone()).collect()
}

/// Every device on every bridge (Settings → Plugins), with the plugins that may use it.
pub fn all() -> Vec<Device> {
    let r = registry().lock();
    let mut out = Vec::new();
    for (key, list) in &r.devices {
        for d in list {
            let id = format!("{key}/{}", d.id);
            let open_by = r.handles.values().find(|o| o.device == id && o.opened.is_none()).map(|o| o.plugin.clone());
            out.push(Device::new(id, key.clone(), d.clone(), claimed_by(&r, d), open_by));
        }
    }
    drop(r);
    for d in &mut out {
        d.bridge_name = crate::bridge::name_of(&d.bridge);
    }
    out.sort_by(|a, b| a.id.cmp(&b.id));
    out
}

/// The devices this plugin may use (plugged in now).
pub fn devices(plugin: &str) -> Vec<Device> {
    all().into_iter().filter(|d| d.plugins.iter().any(|p| p == plugin)).collect()
}

fn may_use(plugin: &str, device: &str) -> Result<Device> {
    let r = registry().lock();
    let d = find(&r, device).ok_or_else(|| anyhow!("no device {device}"))?;
    if !claimed_by(&r, &d.dev).iter().any(|p| p == plugin) {
        bail!("plugin {plugin} may not use {device}");
    }
    Ok(d)
}

/// An open port of a device on a bridge. Dropping it closes the port.
pub struct Port {
    handle: u32,
    bridge: String,
    pub device: String,
    rx: Mutex<mpsc::Receiver<PortEvent>>,
    queued: std::sync::Arc<std::sync::atomic::AtomicUsize>,
}

impl Port {
    pub fn handle(&self) -> u32 {
        self.handle
    }

    fn open_now(&self) -> Result<()> {
        if registry().lock().handles.contains_key(&self.handle) {
            Ok(())
        } else {
            bail!("the port is closed")
        }
    }

    pub fn write(&self, data: &[u8]) -> Result<()> {
        self.open_now()?;
        for chunk in data.chunks(64 * 1024) {
            crate::bridge::send_to(&self.bridge, Msg::SerialData { handle: self.handle, data: chunk.to_vec() })?;
        }
        Ok(())
    }

    /// The next thing that happened (bytes, closed, an error), waiting at most `wait`.
    pub fn read(&self, wait: Duration) -> Option<PortEvent> {
        let ev = self.rx.lock().recv_timeout(wait).ok()?;
        if let PortEvent::Data(d) = &ev {
            self.queued.fetch_sub(d.len(), Ordering::Relaxed);
        }
        Some(ev)
    }

    pub fn set_lines(&self, dtr: Option<bool>, rts: Option<bool>) -> Result<()> {
        self.open_now()?;
        crate::bridge::send_to(&self.bridge, Msg::SerialCtl(SerialCtl { handle: self.handle, action: "lines".into(), dtr, rts, ..Default::default() }))
    }

    pub fn set_baud(&self, baud: u32) -> Result<()> {
        self.open_now()?;
        crate::bridge::send_to(&self.bridge, Msg::SerialCtl(SerialCtl { handle: self.handle, action: "baud".into(), baud, ..Default::default() }))
    }

    pub fn close(self) {}
}

impl Drop for Port {
    fn drop(&mut self) {
        if registry().lock().handles.remove(&self.handle).is_some() {
            let _ = crate::bridge::send_to(&self.bridge, Msg::SerialCtl(SerialCtl { handle: self.handle, action: "close".into(), ..Default::default() }));
            changed(false);
        }
    }
}

/// Open a device for a plugin (blocks until the bridge answers, at most a few seconds).
pub fn open(plugin: &str, device: &str, baud: u32) -> Result<Port> {
    let d = may_use(plugin, device)?;
    let handle = NEXT.fetch_add(1, Ordering::Relaxed).max(1);
    let (tx, rx) = mpsc::channel();
    let (otx, orx) = mpsc::channel();
    let queued = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    {
        let mut r = registry().lock();
        if r.handles.values().any(|o| o.device == device) {
            bail!("{device} is open already");
        }
        if r.flashes.get(device).is_some_and(|f| !matches!(f.state.as_str(), "done" | "failed")) {
            bail!("{device} is being flashed");
        }
        r.handles.insert(handle, Open { plugin: plugin.into(), device: device.into(), bridge: d.bridge.clone(), tx, queued: queued.clone(), opened: Some(otx) });
    }
    let port = Port { handle, bridge: d.bridge.clone(), device: device.into(), rx: Mutex::new(rx), queued };
    crate::bridge::send_to(&d.bridge, Msg::SerialCtl(SerialCtl { handle, action: "open".into(), dev: d.dev.id.clone(), baud, ..Default::default() }))?;
    match orx.recv_timeout(OPEN_WAIT) {
        Ok(Ok(())) => {
            tracing::info!("serial {device}: opened for plugin {plugin}");
            changed(false);
            Ok(port)
        }
        Ok(Err(e)) => Err(anyhow!("opening {device}: {e}")),
        Err(_) => Err(anyhow!("the bridge didn't answer")),
    }
}

/// Have an ESP32-based device flashed (in the background; see [`flash_status`]).
pub fn flash(plugin: &str, device: &str, image: Vec<u8>, offset: u32) -> Result<()> {
    if image.is_empty() || image.len() > MAX_IMAGE {
        bail!("the image must be 1 byte to {} MB", MAX_IMAGE >> 20);
    }
    let d = may_use(plugin, device)?;
    let http_port = crate::bridge::web_port().ok_or_else(|| anyhow!("the web server isn't set up"))?;
    let mut h = crate::sha256::Sha256::new();
    h.update(&image);
    let sha256 = h.hex();
    let token = crate::auth::random_token();
    let size = image.len() as u64;
    {
        let mut r = registry().lock();
        if r.flashes.get(device).is_some_and(|f| !matches!(f.state.as_str(), "done" | "failed")) {
            bail!("{device} is being flashed already");
        }
        // an open port is closed by the bridge before it flashes
        let open: Vec<u32> = r.handles.iter().filter(|(_, o)| o.device == device).map(|(h, _)| *h).collect();
        for h in open {
            if let Some(o) = r.handles.remove(&h) {
                let _ = o.tx.send(PortEvent::Closed("flashing".into()));
            }
        }
        r.images.insert(token.clone(), (std::sync::Arc::new(image), device.to_string()));
        r.flashes.insert(device.into(), FlashStatus { device: device.into(), plugin: plugin.into(), state: "requested".into(), done: 0, total: size, message: String::new(), at: now_ms() });
    }
    tracing::info!("serial {device}: flashing {size} bytes at {offset:#x} for plugin {plugin}");
    let sent = crate::bridge::send_to(&d.bridge, Msg::SerialFlash(SerialFlash { dev: d.dev.id.clone(), http_port, path: format!("/serial/flash/{token}.bin"), sha256, size, offset }));
    if let Err(e) = sent {
        let mut r = registry().lock();
        r.images.remove(&token);
        if let Some(f) = r.flashes.get_mut(device) {
            f.state = "failed".into();
            f.message = e.to_string();
        }
        return Err(e);
    }
    changed(false);
    Ok(())
}

pub fn flash_status(device: &str) -> Option<FlashStatus> {
    registry().lock().flashes.get(device).cloned()
}

/// Every flash this server remembers (Settings → Plugins).
pub fn flashes() -> Vec<FlashStatus> {
    let mut v: Vec<FlashStatus> = registry().lock().flashes.values().cloned().collect();
    v.sort_by(|a, b| a.device.cmp(&b.device));
    v
}

/// Devices and flashes of one plugin, for its entry in Settings → Plugins.
pub fn plugin_json(plugin: &str) -> Value {
    json!({
        "devices": devices(plugin),
        "flashes": flashes().into_iter().filter(|f| f.plugin == plugin).collect::<Vec<_>>(),
    })
}

// ---------- HTTP ----------

pub fn routes(r: Router<AppState>) -> Router<AppState> {
    let r = r.route("/api/serial", get(list)).route("/serial/flash/{file}", get(image));
    if std::env::var("HEARTH_TEST_SERIAL").as_deref() == Ok("1") {
        r.route("/api/serial/test/devices", get(test_devices))
            .route("/api/serial/test/open", post(test_open))
            .route("/api/serial/test/{handle}/write", post(test_write))
            .route("/api/serial/test/{handle}/read", get(test_read))
            .route("/api/serial/test/{handle}/lines", post(test_lines))
            .route("/api/serial/test/{handle}/baud", post(test_baud))
            .route("/api/serial/test/{handle}/close", post(test_close))
            .route("/api/serial/test/flash", post(test_flash).layer(axum::extract::DefaultBodyLimit::max(MAX_IMAGE + (1 << 20))))
    } else {
        r
    }
}

fn admin(who: &Who) -> Result<(), ApiError> {
    if who.is_admin() {
        Ok(())
    } else {
        Err(ApiError(StatusCode::FORBIDDEN, "only admins see serial devices".into()))
    }
}

async fn list(axum::Extension(who): axum::Extension<Who>) -> ApiResult<Value> {
    admin(&who)?;
    Ok(Json(json!({ "devices": all(), "flashes": flashes(), "offer": offer_ids(&registry().lock()) })))
}

async fn image(UrlPath(file): UrlPath<String>) -> Response {
    let token = file.strip_suffix(".bin").unwrap_or("");
    let data = registry().lock().images.get(token).map(|(d, _)| d.clone());
    match data {
        Some(d) if !token.is_empty() => ([(header::CONTENT_TYPE, "application/octet-stream")], d.to_vec()).into_response(),
        _ => StatusCode::NOT_FOUND.into_response(),
    }
}

// The test routes act as a plugin through the interface above (only with HEARTH_TEST_SERIAL=1).

fn test_ports() -> &'static Mutex<HashMap<u32, std::sync::Arc<Port>>> {
    static P: OnceLock<Mutex<HashMap<u32, std::sync::Arc<Port>>>> = OnceLock::new();
    P.get_or_init(|| Mutex::new(HashMap::new()))
}
fn test_port(h: u32) -> Result<std::sync::Arc<Port>, ApiError> {
    test_ports().lock().get(&h).cloned().ok_or_else(|| ApiError(StatusCode::NOT_FOUND, "no such port".into()))
}
fn bad(e: anyhow::Error) -> ApiError {
    ApiError(StatusCode::BAD_REQUEST, format!("{e:#}"))
}

#[derive(Deserialize)]
struct PluginQ {
    plugin: String,
    #[serde(default)]
    device: String,
    #[serde(default)]
    offset: u32,
}

async fn test_devices(axum::Extension(who): axum::Extension<Who>, Query(q): Query<PluginQ>) -> ApiResult<Value> {
    admin(&who)?;
    Ok(Json(json!(devices(&q.plugin))))
}

#[derive(Deserialize)]
struct OpenBody {
    plugin: String,
    device: String,
    #[serde(default)]
    baud: u32,
}

async fn test_open(axum::Extension(who): axum::Extension<Who>, Json(b): Json<OpenBody>) -> ApiResult<Value> {
    admin(&who)?;
    let port = tokio::task::spawn_blocking(move || open(&b.plugin, &b.device, b.baud)).await.map_err(|e| bad(anyhow!(e)))?.map_err(bad)?;
    let h = port.handle();
    test_ports().lock().insert(h, std::sync::Arc::new(port));
    Ok(Json(json!({ "handle": h })))
}

#[derive(Deserialize)]
struct DataBody {
    /// base64
    data: String,
}

async fn test_write(axum::Extension(who): axum::Extension<Who>, UrlPath(h): UrlPath<u32>, Json(b): Json<DataBody>) -> ApiResult<Value> {
    admin(&who)?;
    let data = crate::services::unbase64(&b.data).ok_or_else(|| ApiError(StatusCode::BAD_REQUEST, "bad base64".into()))?;
    test_port(h)?.write(&data).map_err(bad)?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
struct ReadQ {
    #[serde(default)]
    ms: u64,
}

/// Everything that arrived within `ms` (default 300): bytes (base64), and whether it closed.
async fn test_read(axum::Extension(who): axum::Extension<Who>, UrlPath(h): UrlPath<u32>, Query(q): Query<ReadQ>) -> ApiResult<Value> {
    admin(&who)?;
    let port = test_port(h)?;
    let wait = Duration::from_millis(if q.ms == 0 { 300 } else { q.ms.min(10_000) });
    let (data, closed, error) = tokio::task::spawn_blocking(move || {
        let (mut data, mut closed, mut error) = (Vec::new(), None, None);
        let end = Instant::now() + wait;
        while let Some(ev) = port.read(end.saturating_duration_since(Instant::now()).max(Duration::from_millis(1))) {
            match ev {
                PortEvent::Data(d) => data.extend(d),
                PortEvent::Closed(m) => {
                    closed = Some(m);
                    break;
                }
                PortEvent::Error(m) => error = Some(m),
            }
            if Instant::now() >= end {
                break;
            }
        }
        (data, closed, error)
    })
    .await
    .map_err(|e| bad(anyhow!(e)))?;
    Ok(Json(json!({ "data": crate::services::base64(&data), "closed": closed, "error": error })))
}

#[derive(Deserialize)]
struct LinesBody {
    dtr: Option<bool>,
    rts: Option<bool>,
}

async fn test_lines(axum::Extension(who): axum::Extension<Who>, UrlPath(h): UrlPath<u32>, Json(b): Json<LinesBody>) -> ApiResult<Value> {
    admin(&who)?;
    test_port(h)?.set_lines(b.dtr, b.rts).map_err(bad)?;
    Ok(Json(json!({ "ok": true })))
}

#[derive(Deserialize)]
struct BaudBody {
    baud: u32,
}

async fn test_baud(axum::Extension(who): axum::Extension<Who>, UrlPath(h): UrlPath<u32>, Json(b): Json<BaudBody>) -> ApiResult<Value> {
    admin(&who)?;
    test_port(h)?.set_baud(b.baud).map_err(bad)?;
    Ok(Json(json!({ "ok": true })))
}

async fn test_close(axum::Extension(who): axum::Extension<Who>, UrlPath(h): UrlPath<u32>) -> ApiResult<Value> {
    admin(&who)?;
    let removed = test_ports().lock().remove(&h).is_some();
    Ok(Json(json!({ "closed": removed })))
}

async fn test_flash(State(_s): State<AppState>, axum::Extension(who): axum::Extension<Who>, Query(q): Query<PluginQ>, body: axum::body::Bytes) -> ApiResult<Value> {
    admin(&who)?;
    flash(&q.plugin, &q.device, body.to_vec(), q.offset).map_err(bad)?;
    Ok(Json(json!(flash_status(&q.device))))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dev(id: &str, vid: &str, pid: &str) -> SerialDevice {
        SerialDevice { id: id.into(), vid: vid.into(), pid: pid.into(), port: "ttyACM0".into(), ..Default::default() }
    }

    #[test]
    fn claims_decide_who_may_use_what() {
        let mut r = Registry::default();
        r.claims = vec![("knob".into(), vec!["303a:1001".into()]), ("any-esp".into(), vec!["303a:*".into()])];
        r.devices.insert("pi".into(), vec![dev("303a:1001:AA", "303a", "1001"), dev("1a86:7523:ttyUSB0", "1a86", "7523")]);
        assert_eq!(offer_ids(&r), vec!["303a:*".to_string(), "303a:1001".to_string()]);
        let knob = find(&r, "pi/303a:1001:AA").unwrap();
        assert_eq!(claimed_by(&r, &knob.dev), vec!["knob".to_string(), "any-esp".to_string()]);
        let other = find(&r, "pi/1a86:7523:ttyUSB0").unwrap();
        assert!(claimed_by(&r, &other.dev).is_empty());
        assert!(find(&r, "pi/nope").is_none() && find(&r, "nobridge").is_none());
    }
}
