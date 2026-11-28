//! Plugin backends (plugins plan, phase 4): a plugin's `[backend] wasm` module runs in the
//! server under Extism (wasmtime), in a sandbox. It reaches nothing but the host functions
//! below, and each of them checks the permissions an admin approved.
//!
//! - **One thread per backend**, with its own Extism instance. It is started when the plugin is
//!   switched on (its permissions approved) and restarted when the module, its permissions or
//!   its settings change (`Plugins::backends`, re-read on every `plugins_changed`).
//! - **Exports**, all optional: `init` (once at start), `on_event` (each server event as JSON,
//!   in order; needs the `events` permission) and `tick` (a schedule's name, see
//!   `hearth_schedule`).
//! - **Events** go through a bounded queue per backend. A backend that can't keep up loses the
//!   newest events (counted as dropped in Settings → Plugins), never the server's time.
//! - **Limits:** each call has `CALL_TIMEOUT`, memory is capped at `MEMORY_MB`. A call that
//!   traps, times out or runs out of memory counts as a failure; the instance is thrown away
//!   and made anew. The third failure within ten minutes switches the plugin off
//!   (`Plugins::backend_failed`), with the error shown in Settings → Plugins.
//! - **HTTP:** `hearth_http`, only to the hosts in `[backend] hosts` and only with the `http`
//!   permission. A refused request answers an error (it doesn't trap the plugin); redirects
//!   aren't followed (they could lead elsewhere); 10 s and 4 MB per response.
//! - **Compiled modules** are cached on disk (`plugin-cache/` next to the database), so a
//!   restart (or a small Pi) doesn't compile them again.
//!
//! Host functions (namespace `extism:host/user`; strings in and out, as the PDK
//! `crates/hearth-plugin` wraps them):
//!
//! | function | permission | does |
//! |---|---|---|
//! | `hearth_log(level, text)` | – | a line in the server log and Settings → Plugins |
//! | `hearth_settings()` | – | the plugin's settings as JSON, defaults filled in |
//! | `hearth_kv_get(scope, key)` | `storage` | a stored JSON value (`null` when none) |
//! | `hearth_kv_set(scope, key, json)` | `storage` | store (`null` removes) |
//! | `hearth_schedule(name, spec)` | – | `every:<seconds>` or `cron:<m h dom mon dow>`: `tick(name)` then |
//! | `hearth_notify(json)` | `notify` | a toast: `{"title", "body", "user": id or null}` |
//! | `hearth_http(json)` | `http` | `{"method", "url", "headers": {…}, "body"}` → `{"status", "body"}` |
//!
//! `scope` is `shared` or `u:<user id>` (a person's own values, the same the web part keeps
//! with `hearth.storage.user`). Host functions answer `error: …` instead of trapping when a
//! permission is missing or a value is refused.
//!
//! Phase 5 adds zone and library access, hooks and routes; device access for plugins that
//! declare `devices.serial` (a USB serial device on a bridge, see `plan/knob.md`) registers its
//! host functions in `host_functions` below in the same way.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{sync_channel, Receiver, RecvTimeoutError, SyncSender, TrySendError};
use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::{Datelike, Local, TimeZone, Timelike};
use extism::{host_fn, Function, Manifest, Plugin, PluginBuilder, UserData, Wasm, PTR};
use parking_lot::Mutex;
use serde_json::{json, Value};

use crate::events::{Event, EventTx};
use crate::plugins::{BackendSpec, Plugins};

/// One call may take this long.
const CALL_TIMEOUT: Duration = Duration::from_secs(5);
/// Memory a backend may use.
const MEMORY_MB: u32 = 64;
/// Events waiting per backend before new ones are dropped.
const QUEUE: usize = 256;
/// Schedules per backend, and the shortest interval.
const SCHEDULES_MAX: usize = 20;
const EVERY_MIN_SECS: u64 = 1;
/// After a failed start, wait this long before trying again.
const RETRY: Duration = Duration::from_secs(10);
/// HTTP: time per request, largest response body.
const HTTP_TIMEOUT: Duration = Duration::from_secs(10);
const HTTP_MAX: u64 = 4 << 20;

pub struct Host {
    plugins: Arc<Plugins>,
    events: EventTx,
    cache: Option<PathBuf>,
    runners: Mutex<HashMap<String, Runner>>,
}

struct Runner {
    fingerprint: String,
    tx: SyncSender<Job>,
    stop: Arc<AtomicBool>,
    dropped: Arc<AtomicU64>,
    wants_events: bool,
}

enum Job {
    Event(Arc<str>),
    Stop,
}

/// Start the runtime: backends of plugins that are on start now, and follow every change.
pub fn start(plugins: Arc<Plugins>, events: EventTx, data_dir: &Path) -> Arc<Host> {
    let host = Arc::new(Host { plugins, events: events.clone(), cache: cache_config(data_dir), runners: Mutex::new(HashMap::new()) });
    host.sync();
    let h = host.clone();
    let mut rx = events.subscribe();
    let _ = std::thread::Builder::new().name("plugin-events".into()).spawn(move || loop {
        match rx.blocking_recv() {
            Ok(ev) => {
                if matches!(ev, Event::PluginsChanged) {
                    h.sync();
                }
                h.fan_out(&ev);
            }
            Err(tokio::sync::broadcast::error::RecvError::Lagged(n)) => {
                for r in h.runners.lock().values().filter(|r| r.wants_events) {
                    r.dropped.fetch_add(n, Ordering::Relaxed);
                }
            }
            Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
        }
    });
    host
}

/// A wasmtime cache config pointing at `<data dir>/plugin-cache` (None: no cache).
fn cache_config(data_dir: &Path) -> Option<PathBuf> {
    let base = std::path::absolute(data_dir).ok()?;
    let dir = base.join("plugin-cache");
    std::fs::create_dir_all(&dir).ok()?;
    let cfg = base.join("plugin-cache.toml");
    let text = format!("[cache]\ndirectory = {}\n", toml::Value::String(dir.to_string_lossy().into_owned()));
    std::fs::write(&cfg, text).ok()?;
    Some(cfg)
}

impl Host {
    /// Start, restart or stop backends to match what should run.
    pub fn sync(self: &Arc<Self>) {
        let want = self.plugins.backends();
        let mut runners = self.runners.lock();
        runners.retain(|id, r| {
            let keep = want.iter().any(|s| s.id == *id && s.fingerprint == r.fingerprint);
            if !keep {
                r.stop.store(true, Ordering::Relaxed);
                let _ = r.tx.try_send(Job::Stop);
                self.plugins.backend_status(id, json!({ "running": false }));
            }
            keep
        });
        for spec in want {
            if runners.contains_key(&spec.id) {
                continue;
            }
            let (tx, rx) = sync_channel(QUEUE);
            let stop = Arc::new(AtomicBool::new(false));
            let dropped = Arc::new(AtomicU64::new(0));
            let wants_events = spec.permissions.iter().any(|p| p == "events");
            let r = Runner { fingerprint: spec.fingerprint.clone(), tx, stop: stop.clone(), dropped: dropped.clone(), wants_events };
            let worker = Worker { spec: spec.clone(), plugins: self.plugins.clone(), events: self.events.clone(), cache: self.cache.clone(), stop, dropped };
            let id = spec.id.clone();
            match std::thread::Builder::new().name(format!("plugin-{}", spec.id)).spawn(move || worker.run(rx)) {
                Ok(_) => {
                    runners.insert(id, r);
                }
                Err(e) => tracing::warn!("plugin {id}: couldn't start its backend: {e}"),
            }
        }
    }

    fn fan_out(&self, ev: &Event) {
        let runners = self.runners.lock();
        if !runners.values().any(|r| r.wants_events) {
            return;
        }
        let Ok(text) = serde_json::to_string(ev) else { return };
        let text: Arc<str> = text.into();
        for r in runners.values().filter(|r| r.wants_events) {
            match r.tx.try_send(Job::Event(text.clone())) {
                Ok(()) => {}
                Err(TrySendError::Full(_)) => {
                    r.dropped.fetch_add(1, Ordering::Relaxed);
                }
                Err(TrySendError::Disconnected(_)) => {}
            }
        }
    }
}

// ---------- one backend ----------

struct Worker {
    spec: BackendSpec,
    plugins: Arc<Plugins>,
    events: EventTx,
    cache: Option<PathBuf>,
    stop: Arc<AtomicBool>,
    dropped: Arc<AtomicU64>,
}

/// What the host functions of one backend share.
struct Ctx {
    id: String,
    permissions: Vec<String>,
    hosts: Vec<String>,
    plugins: Arc<Plugins>,
    events: EventTx,
    schedules: Arc<Mutex<Vec<Schedule>>>,
}

impl Ctx {
    fn may(&self, p: &str) -> bool {
        self.permissions.iter().any(|x| x == p)
    }
}

#[derive(Clone)]
struct Schedule {
    name: String,
    when: When,
    next: Instant,
}

#[derive(Clone, Debug, PartialEq)]
enum When {
    Every(Duration),
    Cron(Cron),
}

impl Worker {
    fn run(self, rx: Receiver<Job>) {
        let id = self.spec.id.clone();
        let schedules: Arc<Mutex<Vec<Schedule>>> = Arc::new(Mutex::new(Vec::new()));
        let (mut events_seen, mut calls) = (0u64, 0u64);
        let since = chrono::Utc::now().timestamp();
        let status = |running: bool, events_seen: u64, calls: u64, dropped: u64| {
            self.plugins.backend_status(&id, json!({ "running": running, "since": since, "events": events_seen, "calls": calls, "dropped": dropped }));
        };
        'instances: while !self.stop.load(Ordering::Relaxed) {
            let mut plugin = match self.build(&schedules) {
                Ok(p) => p,
                Err(e) => {
                    tracing::warn!("plugin {id}: its backend can't be loaded: {e:#}");
                    if self.failed(&format!("can't be loaded: {e:#}")) || !self.wait(&rx, RETRY) {
                        break;
                    }
                    continue;
                }
            };
            status(true, events_seen, calls, self.dropped.load(Ordering::Relaxed));
            if plugin.function_exists("init") {
                calls += 1;
                if let Err(e) = plugin.call::<&str, &str>("init", "") {
                    if self.failed(&format!("init: {e:#}")) {
                        break;
                    }
                    continue 'instances;
                }
            }
            tracing::info!("plugin {id}: backend running");
            loop {
                // the next schedule that is due, or an hour
                let now = Instant::now();
                let next = schedules.lock().iter().map(|s| s.next).min();
                let wait = next.map_or(Duration::from_secs(3600), |n| n.saturating_duration_since(now));
                let job = match rx.recv_timeout(wait) {
                    Ok(j) => Some(j),
                    Err(RecvTimeoutError::Timeout) => None,
                    Err(RecvTimeoutError::Disconnected) => break 'instances,
                };
                if self.stop.load(Ordering::Relaxed) {
                    break 'instances;
                }
                let result = match job {
                    Some(Job::Stop) => break 'instances,
                    Some(Job::Event(text)) => {
                        events_seen += 1;
                        if plugin.function_exists("on_event") {
                            calls += 1;
                            plugin.call::<&str, &str>("on_event", &text).map(|_| ()).map_err(|e| format!("on_event: {e:#}"))
                        } else {
                            Ok(())
                        }
                    }
                    None => {
                        // every schedule that is due, each once
                        let now = Instant::now();
                        let due: Vec<String> = {
                            let mut s = schedules.lock();
                            let mut due = Vec::new();
                            for sc in s.iter_mut().filter(|sc| sc.next <= now) {
                                due.push(sc.name.clone());
                                sc.next = next_time(&sc.when, now);
                            }
                            due
                        };
                        let mut r = Ok(());
                        for name in due {
                            if plugin.function_exists("tick") {
                                calls += 1;
                                if let Err(e) = plugin.call::<&str, &str>("tick", &name) {
                                    r = Err(format!("tick({name}): {e:#}"));
                                    break;
                                }
                            }
                        }
                        r
                    }
                };
                status(true, events_seen, calls, self.dropped.load(Ordering::Relaxed));
                if let Err(e) = result {
                    tracing::warn!("plugin {id}: backend failed: {e}");
                    if self.failed(&e) {
                        break 'instances;
                    }
                    // a fresh instance: whatever state the failed one had is gone
                    continue 'instances;
                }
            }
        }
        status(false, events_seen, calls, self.dropped.load(Ordering::Relaxed));
        tracing::info!("plugin {id}: backend stopped");
    }

    /// Count a failure; true when the plugin was switched off because of it.
    fn failed(&self, e: &str) -> bool {
        let off = self.plugins.backend_failed(&self.spec.id, &short_error(e));
        if off {
            self.stop.store(true, Ordering::Relaxed);
            let _ = self.events.send(Event::PluginsChanged);
        }
        off
    }

    /// Wait (for a stop, or `d`); false when told to stop.
    fn wait(&self, rx: &Receiver<Job>, d: Duration) -> bool {
        let end = Instant::now() + d;
        while Instant::now() < end && !self.stop.load(Ordering::Relaxed) {
            match rx.recv_timeout(end.saturating_duration_since(Instant::now()).min(Duration::from_millis(500))) {
                Ok(Job::Stop) | Err(RecvTimeoutError::Disconnected) => return false,
                _ => {}
            }
        }
        !self.stop.load(Ordering::Relaxed)
    }

    fn build(&self, schedules: &Arc<Mutex<Vec<Schedule>>>) -> anyhow::Result<Plugin> {
        // read here: Extism's own file loading belongs to its filesystem functions, left out
        let bytes = std::fs::read(&self.spec.wasm)?;
        // HTTP goes through hearth_http (which refuses instead of trapping), never Extism's own
        let manifest = Manifest::new([Wasm::data(bytes)]).with_memory_max(MEMORY_MB * 16).with_timeout(CALL_TIMEOUT).disallow_all_hosts();
        let ctx = Ctx {
            id: self.spec.id.clone(),
            permissions: self.spec.permissions.clone(),
            hosts: self.spec.hosts.clone(),
            plugins: self.plugins.clone(),
            events: self.events.clone(),
            schedules: schedules.clone(),
        };
        let mut b = PluginBuilder::new(manifest).with_wasi(false).with_functions(host_functions(ctx));
        b = match &self.cache {
            Some(c) => b.with_cache_config(c),
            None => b.with_cache_disabled(),
        };
        Ok(b.build()?)
    }
}

/// An error without the wasm backtrace frames ("    3: 0x2915 - <unknown>!…"), keeping the
/// cause wasmtime puts after the last one.
fn short_error(e: &str) -> String {
    let mut out: Vec<String> = Vec::new();
    for l in e.lines() {
        let t = l.trim();
        if t.is_empty() || t == "wasm backtrace:" || t == "Caused by:" {
            continue;
        }
        let frame = l.starts_with(' ') && t.split(':').next().is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
        if frame {
            if let Some(i) = t.find(">: ") {
                out.push(t[i + 3..].to_string());
            }
            continue;
        }
        out.push(t.trim_end_matches(" at wasm backtrace:").trim_end_matches(':').to_string());
    }
    out.join(": ")
}

// ---------- host functions ----------

/// Every host function a backend gets. Phase 5's zone/library access and the device functions
/// (`devices.serial`) are added here the same way, each checking its permission.
fn host_functions(ctx: Ctx) -> Vec<Function> {
    let data = UserData::new(ctx);
    vec![
        func("hearth_log", 2, &data, hearth_log),
        func("hearth_settings", 0, &data, hearth_settings),
        func("hearth_kv_get", 2, &data, hearth_kv_get),
        func("hearth_kv_set", 3, &data, hearth_kv_set),
        func("hearth_schedule", 2, &data, hearth_schedule),
        func("hearth_notify", 1, &data, hearth_notify),
        func("hearth_http", 1, &data, hearth_http),
    ]
}

/// A host function taking `args` strings and answering one.
fn func<F>(name: &str, args: usize, data: &UserData<Ctx>, imp: F) -> Function
where
    F: Fn(&mut extism::CurrentPlugin, &[extism::Val], &mut [extism::Val], UserData<Ctx>) -> Result<(), extism::Error> + Sync + Send + 'static,
{
    Function::new(name, vec![PTR; args], [PTR], data.clone(), imp)
}

fn with_ctx<R>(data: &UserData<Ctx>, f: impl FnOnce(&Ctx) -> R) -> Result<R, extism::Error> {
    let c = data.get()?;
    let c = c.lock().map_err(|_| extism::Error::msg("plugin context poisoned"))?;
    Ok(f(&c))
}

/// A storage scope a backend may use: "shared" or "u:<user id>".
fn valid_scope(s: &str) -> bool {
    s == "shared" || s.strip_prefix("u:").is_some_and(|id| !id.is_empty() && id.len() <= 18 && id.bytes().all(|b| b.is_ascii_digit()))
}

fn valid_key(k: &str) -> bool {
    !k.is_empty() && k.len() <= 100 && k.bytes().all(|b| b.is_ascii_alphanumeric() || b".-_".contains(&b))
}

host_fn!(hearth_log(data: Ctx; level: String, text: String) -> String {
    with_ctx(&data, |c| {
        let text: String = text.chars().take(1000).collect();
        match level.as_str() {
            "error" => tracing::error!("plugin {}: {text}", c.id),
            "warn" => tracing::warn!("plugin {}: {text}", c.id),
            "debug" => tracing::debug!("plugin {}: {text}", c.id),
            _ => tracing::info!("plugin {}: {text}", c.id),
        }
        c.plugins.backend_log(&c.id, format!("{level}: {text}"));
        String::new()
    })
});

host_fn!(hearth_settings(data: Ctx;) -> String {
    with_ctx(&data, |c| c.plugins.backend_settings(&c.id).to_string())
});

host_fn!(hearth_kv_get(data: Ctx; scope: String, key: String) -> String {
    with_ctx(&data, |c| {
        if !c.may("storage") {
            return "error: needs the storage permission".into();
        }
        if !valid_scope(&scope) || !valid_key(&key) {
            return "error: scope is \"shared\" or \"u:<user id>\"; keys are letters, digits and . - _".into();
        }
        match c.plugins.storage_get(&c.id, &scope, &key) {
            Ok(Some(v)) => v.to_string(),
            Ok(None) => "null".into(),
            Err(e) => format!("error: {e}"),
        }
    })
});

host_fn!(hearth_kv_set(data: Ctx; scope: String, key: String, value: String) -> String {
    with_ctx(&data, |c| {
        if !c.may("storage") {
            return "error: needs the storage permission".into();
        }
        if !valid_scope(&scope) || !valid_key(&key) {
            return "error: scope is \"shared\" or \"u:<user id>\"; keys are letters, digits and . - _".into();
        }
        let v: Value = match serde_json::from_str(&value) {
            Ok(v) => v,
            Err(_) => return "error: the value isn't JSON".into(),
        };
        match c.plugins.storage_set(&c.id, &scope, &key, (!v.is_null()).then_some(&v)) {
            Ok(()) => String::new(),
            Err((_, e)) => format!("error: {e}"),
        }
    })
});

host_fn!(hearth_schedule(data: Ctx; name: String, spec: String) -> String {
    with_ctx(&data, |c| {
        let name: String = name.chars().take(60).collect();
        let when = match parse_when(&spec) {
            Ok(w) => w,
            Err(e) => return format!("error: {e}"),
        };
        let mut s = c.schedules.lock();
        s.retain(|x| x.name != name);
        if spec == "off" {
            return String::new();
        }
        if s.len() >= SCHEDULES_MAX {
            return format!("error: at most {SCHEDULES_MAX} schedules");
        }
        let next = next_time(&when, Instant::now());
        s.push(Schedule { name, when, next });
        String::new()
    })
});

host_fn!(hearth_notify(data: Ctx; body: String) -> String {
    with_ctx(&data, |c| {
        if !c.may("notify") {
            return "error: needs the notify permission".into();
        }
        let v: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
        let title: String = v["title"].as_str().unwrap_or("").chars().take(120).collect();
        let text: String = v["body"].as_str().unwrap_or("").chars().take(500).collect();
        if title.is_empty() && text.is_empty() {
            return "error: a notification needs a title or a body".into();
        }
        let _ = c.events.send(Event::PluginNotice { plugin: c.id.clone(), title, body: text, user: v["user"].as_i64() });
        String::new()
    })
});

/// Whether `host` is one of `allowed` ("example.org", or "*.example.org" for its subdomains).
fn host_allowed(host: &str, allowed: &[String]) -> bool {
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    allowed.iter().any(|a| {
        let a = a.to_ascii_lowercase();
        match a.strip_prefix("*.") {
            Some(base) => host.ends_with(&format!(".{base}")),
            None => host == a,
        }
    })
}

fn http_agent() -> &'static ureq::Agent {
    static AGENT: std::sync::OnceLock<ureq::Agent> = std::sync::OnceLock::new();
    AGENT.get_or_init(|| ureq::Agent::config_builder().timeout_global(Some(HTTP_TIMEOUT)).max_redirects(0).http_status_as_error(false).build().into())
}

/// One HTTP request for a plugin: checked against its hosts, then sent.
fn plugin_http(c: &Ctx, req: &Value) -> Result<Value, String> {
    if !c.may("http") {
        return Err("needs the http permission".into());
    }
    let url = req["url"].as_str().ok_or("no url")?;
    let uri: ureq::http::Uri = url.parse().map_err(|_| format!("\"{url}\" isn't an address"))?;
    if !matches!(uri.scheme_str(), Some("http") | Some("https")) {
        return Err("only http and https".into());
    }
    let host = uri.host().unwrap_or("");
    if !host_allowed(host, &c.hosts) {
        return Err(format!("HTTP request to {url} is not allowed (the plugin's hosts: {})", if c.hosts.is_empty() { "none".into() } else { c.hosts.join(", ") }));
    }
    let method = req["method"].as_str().unwrap_or("GET").to_ascii_uppercase();
    if !["GET", "POST", "PUT", "PATCH", "DELETE", "HEAD"].contains(&method.as_str()) {
        return Err(format!("method {method} isn't allowed"));
    }
    let mut b = ureq::http::Request::builder().method(method.as_str()).uri(uri);
    if let Some(h) = req["headers"].as_object() {
        for (k, v) in h {
            if let Some(v) = v.as_str() {
                b = b.header(k.as_str(), v);
            }
        }
    }
    let body = req["body"].as_str().unwrap_or("").as_bytes().to_vec();
    let r = b.body(body).map_err(|e| e.to_string())?;
    let mut res = http_agent().run(r).map_err(|e| e.to_string())?;
    let status = res.status().as_u16();
    let text = res.body_mut().with_config().limit(HTTP_MAX).read_to_string().unwrap_or_default();
    Ok(json!({ "status": status, "body": text }))
}

host_fn!(hearth_http(data: Ctx; request: String) -> String {
    with_ctx(&data, |c| {
        let req: Value = serde_json::from_str(&request).unwrap_or(Value::Null);
        match plugin_http(c, &req) {
            Ok(v) => v.to_string(),
            Err(e) => {
                c.plugins.backend_log(&c.id, format!("http: {e}"));
                format!("error: {e}")
            }
        }
    })
});

// ---------- schedules ----------

/// "every:<seconds>", "cron:<minute hour day-of-month month day-of-week>" or "off".
fn parse_when(spec: &str) -> Result<When, String> {
    if spec == "off" {
        return Ok(When::Every(Duration::from_secs(3600)));
    }
    if let Some(n) = spec.strip_prefix("every:") {
        let secs: u64 = n.trim().parse().map_err(|_| "every:<seconds>".to_string())?;
        if secs < EVERY_MIN_SECS {
            return Err(format!("at least every {EVERY_MIN_SECS} s"));
        }
        return Ok(When::Every(Duration::from_secs(secs)));
    }
    if let Some(c) = spec.strip_prefix("cron:") {
        return Cron::parse(c).map(When::Cron);
    }
    Err("a schedule is \"every:<seconds>\" or \"cron:<m h dom mon dow>\"".into())
}

fn next_time(w: &When, now: Instant) -> Instant {
    match w {
        When::Every(d) => now + *d,
        When::Cron(c) => {
            let at = Local::now();
            match c.next_after(at) {
                Some(t) => now + (t - at).to_std().unwrap_or(Duration::from_secs(60)),
                None => now + Duration::from_secs(366 * 86400),
            }
        }
    }
}

/// A cron expression: minute, hour, day of month, month, day of week (0 or 7 = Sunday), each
/// `*`, a number, a range `a-b`, a step `*/n` or `a-b/n`, or a list of those. As in cron, when
/// both day fields are restricted, either may match.
#[derive(Clone, Debug, PartialEq)]
pub struct Cron {
    minute: Vec<bool>,
    hour: Vec<bool>,
    dom: Vec<bool>,
    month: Vec<bool>,
    dow: Vec<bool>,
    dom_any: bool,
    dow_any: bool,
}

impl Cron {
    pub fn parse(s: &str) -> Result<Cron, String> {
        let f: Vec<&str> = s.split_whitespace().collect();
        if f.len() != 5 {
            return Err("cron needs five fields: minute hour day-of-month month day-of-week".into());
        }
        let field = |t: &str, lo: u32, hi: u32| -> Result<Vec<bool>, String> {
            let mut v = vec![false; hi as usize + 1];
            for part in t.split(',') {
                let (range, step) = match part.split_once('/') {
                    Some((r, st)) => (r, st.parse::<u32>().map_err(|_| format!("bad step in \"{part}\""))?),
                    None => (part, 1),
                };
                if step == 0 {
                    return Err(format!("bad step in \"{part}\""));
                }
                let (a, b) = if range == "*" {
                    (lo, hi)
                } else if let Some((a, b)) = range.split_once('-') {
                    (a.parse().map_err(|_| format!("bad range \"{part}\""))?, b.parse().map_err(|_| format!("bad range \"{part}\""))?)
                } else {
                    let n: u32 = range.parse().map_err(|_| format!("bad value \"{part}\""))?;
                    (n, if part.contains('/') { hi } else { n })
                };
                if a < lo || b > hi || a > b {
                    return Err(format!("\"{part}\" is outside {lo}–{hi}"));
                }
                let mut i = a;
                while i <= b {
                    v[i as usize] = true;
                    i += step;
                }
            }
            Ok(v)
        };
        let mut dow = field(f[4], 0, 7)?;
        if dow[7] {
            dow[0] = true;
        }
        Ok(Cron {
            minute: field(f[0], 0, 59)?,
            hour: field(f[1], 0, 23)?,
            dom: field(f[2], 1, 31)?,
            month: field(f[3], 1, 12)?,
            dow,
            dom_any: f[2] == "*",
            dow_any: f[4] == "*",
        })
    }

    fn day_matches(&self, d: &chrono::DateTime<Local>) -> bool {
        let dom = self.dom[d.day() as usize];
        let dow = self.dow[d.weekday().num_days_from_sunday() as usize];
        match (self.dom_any, self.dow_any) {
            (true, true) => true,
            (false, true) => dom,
            (true, false) => dow,
            (false, false) => dom || dow,
        }
    }

    /// The first whole minute after `t` that matches (within a year).
    pub fn next_after(&self, t: chrono::DateTime<Local>) -> Option<chrono::DateTime<Local>> {
        let start = t.with_second(0)?.with_nanosecond(0)? + chrono::Duration::minutes(1);
        let mut c = start;
        let end = start + chrono::Duration::days(366);
        while c < end {
            if !self.month[c.month() as usize] || !self.day_matches(&c) {
                // the next day, at midnight
                let next = c.date_naive().succ_opt()?.and_hms_opt(0, 0, 0)?;
                c = Local.from_local_datetime(&next).earliest()?;
                continue;
            }
            if !self.hour[c.hour() as usize] {
                c = c.with_minute(0)? + chrono::Duration::hours(1);
                continue;
            }
            if self.minute[c.minute() as usize] {
                return Some(c);
            }
            c += chrono::Duration::minutes(1);
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cron_expressions() {
        let at = |y, mo, d, h, mi| Local.with_ymd_and_hms(y, mo, d, h, mi, 30).unwrap();
        let every5 = Cron::parse("*/5 * * * *").unwrap();
        assert_eq!(every5.next_after(at(2026, 11, 28, 14, 3)).unwrap(), Local.with_ymd_and_hms(2026, 11, 28, 14, 5, 0).unwrap());
        let daily = Cron::parse("30 4 * * *").unwrap();
        assert_eq!(daily.next_after(at(2026, 11, 28, 14, 3)).unwrap(), Local.with_ymd_and_hms(2026, 11, 29, 4, 30, 0).unwrap());
        // Mondays to Fridays at 7:00 (2026-11-28 is a Saturday)
        let weekdays = Cron::parse("0 7 * * 1-5").unwrap();
        assert_eq!(weekdays.next_after(at(2026, 11, 28, 14, 3)).unwrap(), Local.with_ymd_and_hms(2026, 11, 30, 7, 0, 0).unwrap());
        // Sunday as 7, lists
        let sun = Cron::parse("0,30 12 * * 7").unwrap();
        assert_eq!(sun.next_after(at(2026, 11, 28, 14, 3)).unwrap(), Local.with_ymd_and_hms(2026, 11, 29, 12, 0, 0).unwrap());
        // the first of the month
        let first = Cron::parse("0 0 1 * *").unwrap();
        assert_eq!(first.next_after(at(2026, 11, 28, 14, 3)).unwrap(), Local.with_ymd_and_hms(2026, 12, 1, 0, 0, 0).unwrap());
        for bad in ["* * * *", "61 * * * *", "*/0 * * * *", "a * * * *", "5-1 * * * *"] {
            assert!(Cron::parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn schedule_specs_and_scopes() {
        assert_eq!(parse_when("every:30").unwrap(), When::Every(Duration::from_secs(30)));
        assert!(parse_when("every:0").is_err());
        assert!(parse_when("hourly").is_err());
        assert!(matches!(parse_when("cron:0 * * * *").unwrap(), When::Cron(_)));
        assert!(valid_scope("shared") && valid_scope("u:12"));
        assert!(!valid_scope("u:") && !valid_scope("u:x") && !valid_scope("other"));
        assert!(valid_key("token") && valid_key("p.a-b_c") && !valid_key("") && !valid_key("a/b"));
    }

    #[test]
    fn hosts_and_errors() {
        let allowed = vec!["api.listenbrainz.org".to_string(), "*.example.org".to_string(), "127.0.0.1".to_string()];
        assert!(host_allowed("api.listenbrainz.org", &allowed) && host_allowed("API.ListenBrainz.org.", &allowed));
        assert!(host_allowed("a.example.org", &allowed) && host_allowed("b.a.example.org", &allowed));
        assert!(!host_allowed("example.org", &allowed) && !host_allowed("evil-example.org", &allowed));
        assert!(host_allowed("127.0.0.1", &allowed) && !host_allowed("localhost", &allowed) && !host_allowed("listenbrainz.org", &allowed));
        let e = "on_event: error while executing at wasm backtrace:\n    0:  0x14537 - <unknown>!<wasm function 258>\n    3:   0x2915 - <unknown>!<wasm function 43>: unreachable";
        assert_eq!(short_error(e), "on_event: error while executing: unreachable");
        assert_eq!(short_error("init: out of fuel"), "init: out of fuel");
    }
}
