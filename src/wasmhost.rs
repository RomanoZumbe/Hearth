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
//! Phase 5 (the parts a device plugin such as the knob needs):
//!
//! | function | permission | does |
//! |---|---|---|
//! | `hearth_get(path)` | `zones.read` / `library.read` | a GET through Hearth's own API (see `READ_PATHS`) → `{"status", "body"}` |
//! | `hearth_zone(zone, what, json)` | `zones.control` | POST `/api/zones/<zone>/<what>` (`control`, `queue`, `radio`, `input`, `url`) → `{"status", "body"}` |
//! | `hearth_library(method, path, json)` | `library.write` | POST/PATCH/DELETE through Hearth's API on tags of items, playlists and favourites (see `WRITE_ROUTES`), as the household with an admin's rights → `{"status", "body"}` |
//! | `hearth_cover(json)` | `library.read` | `{"album_id", "w", "h", "fmt": "rgb565le" or "rgb888"}` → the cover cropped square and scaled, base64 |
//! | `hearth_levels(zone)` | `audio.spectrum` | the zone's live levels to `on_levels` (~30/s); `""` stops |
//! | `hearth_serial_devices()` | `devices.serial` | the declared USB devices plugged into bridges, JSON |
//! | `hearth_serial_open(device, baud)` | `devices.serial` | a handle; what arrives goes to `on_serial` |
//! | `hearth_serial_write(handle, base64)` | `devices.serial` | send bytes |
//! | `hearth_serial_set(handle, json)` | `devices.serial` | `{"dtr", "rts", "baud"}` |
//! | `hearth_serial_close(handle)` | `devices.serial` | close |
//! | `hearth_serial_flash(device, base64, offset)` | `devices.serial` | have the bridge flash an ESP32 image |
//! | `hearth_serial_flash_status(device)` | `devices.serial` | how that flash goes, JSON or `null` |
//!
//! Zone and library calls go through Hearth's own API as the plugin (a device principal,
//! "plugin <id>"), so permissions, zone limits, party mode and the Spotify takeover apply
//! exactly as they do for the web app. Pushed calls (`on_serial`, `on_levels`) come through the
//! same queue as events, so a backend handles one thing at a time; ports and level
//! subscriptions end with the instance (a failure, a restart, switching the plugin off).
//!
//! Phase 5, synchronous calls: **hooks** (`crate::hooks`: exports `hook_<name>`, answered
//! within 200 ms or skipped) and **routes** (`/api/plugins/<id>/r/…` → the export `http`,
//! `{"method", "path", "query", "content_type", "body", "user", "role"}` →
//! `{"status", "content_type", "body"}`). They wait in the same queue as everything else, so a
//! busy backend makes a hook skip, never Hearth wait long.
//!
//! Phase 6, **its own database** (with `storage`): `<data>/plugin-data/<id>.db`, its
//! `migrations/NNN*.sql` run once each, in order, when the backend starts. With `library.read`
//! or `history.read` Hearth's database is attached **read-only** as `hearth`, and an SQLite
//! authorizer lets the plugin read only [`HEARTH_TABLES`] there (`plays` with `history.read`):
//! users, sessions, settings, keys and credentials stay out of reach, and nothing in `hearth`
//! can be written. ATTACH, DETACH and most pragmas are refused.
//!
//! | function | permission | does |
//! |---|---|---|
//! | `hearth_db_exec(sql, params)` | `storage` | one statement with `params` (a JSON array) → `{"changes", "last_id"}` |
//! | `hearth_db_query(sql, params)` | `storage` | → `{"columns": […], "rows": [[…], …]}` (at most 10 000 rows; blobs as `{"b64": …}`) |
//!
//! Measuring speakers (room correction plan, part B):
//!
//! | function | permission | does |
//! |---|---|---|
//! | `hearth_test_signal(output, request, samples)` | `outputs.test_signal` | play the plugin's signal (base64 16-bit mono 48 kHz) on one speaker; request `{channel, level_db, confirm}`; the core's limits apply (confirmed, ≤ −20 dBFS RMS, ≤ 30 s, a speaker alone in an idle zone) |
//! | `hearth_test_signal_stop(output)` | `outputs.test_signal` | stop it |
//! | `hearth_capture(input, seconds)` | `audio.capture` | record a live input (≤ 40 s, mono) → a handle |
//! | `hearth_capture_take(handle)` | `audio.capture` | → `{"state": "recording"}` or `{"state": "done", "rate", "samples"}` (base64 16-bit) |
//! | `hearth_correction(output, action, body)` | `outputs.correction` | `get`, `put` (a correction as the API takes it; its filter is kept) or `fir` (`{"name", "wav": base64}`) → the correction |
//! | `hearth_pair_levels(output, action, body)` | `outputs.correction` | a Sonos stereo pair's speaker levels: `get` → `{pair, levels}` (`pair` null when the speaker isn't in one); `put` `{left, right}` (0–100) → the levels it now has |

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, TrySendError, sync_channel};
use std::time::{Duration, Instant};

use chrono::{Datelike, Local, TimeZone, Timelike};
use extism::{Function, Manifest, PTR, Plugin, PluginBuilder, UserData, Wasm, host_fn};
use parking_lot::Mutex;
use serde_json::{Value, json};

use crate::auth::Who;
use crate::events::{Event, EventTx};
use crate::library::Library;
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
    zones: Arc<crate::zone::ZoneManager>,
    plugins: Arc<Plugins>,
    events: EventTx,
    cache: Option<PathBuf>,
    runners: Mutex<HashMap<String, Runner>>,
    lib: Arc<Library>,
    rt: tokio::runtime::Handle,
}

struct Runner {
    fingerprint: String,
    tx: SyncSender<Job>,
    stop: Arc<AtomicBool>,
    dropped: Arc<AtomicU64>,
    wants_events: bool,
    /// Hooks it handles (phase 5).
    hooks: Vec<String>,
}

/// What a synchronous call answers: the export's output, or why there is none.
type Reply = Result<String, String>;

enum Job {
    Event(Arc<str>),
    /// A pushed call: an export (`on_serial`, `on_levels`) with its JSON.
    Call {
        export: &'static str,
        input: String,
    },
    /// A call someone waits for (a hook, a route): the answer goes back on `reply`.
    Request {
        export: &'static str,
        input: String,
        reply: SyncSender<Reply>,
        /// The person a route call comes from (for backends whose routes act as the caller).
        caller: Option<Who>,
    },
    Stop,
}

/// The running runtime, for hooks and routes (`crate::hooks`).
static HOST: std::sync::OnceLock<Arc<Host>> = std::sync::OnceLock::new();

pub fn host() -> Option<Arc<Host>> {
    HOST.get().cloned()
}

/// Start the runtime: backends of plugins that are on start now, and follow every change.
/// Called from within the tokio runtime (zone and library calls are made through it).
pub fn start(plugins: Arc<Plugins>, events: EventTx, data_dir: &Path, lib: Arc<Library>, zones: Arc<crate::zone::ZoneManager>) -> Arc<Host> {
    let host = Arc::new(Host { zones, plugins, events: events.clone(), cache: cache_config(data_dir), runners: Mutex::new(HashMap::new()), lib, rt: tokio::runtime::Handle::current() });
    let _ = HOST.set(host.clone());
    host.sync();
    let h = host.clone();
    let mut rx = events.subscribe();
    let _ = std::thread::Builder::new().name("plugin-events".into()).spawn(move || {
        loop {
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
            let worker = Worker {
                spec: spec.clone(),
                plugins: self.plugins.clone(),
                events: self.events.clone(),
                cache: self.cache.clone(),
                stop: stop.clone(),
                dropped: dropped.clone(),
                lib: self.lib.clone(),
                zones: self.zones.clone(),
                rt: self.rt.clone(),
                jobs: tx.clone(),
                caller: Arc::new(Mutex::new(CallerSlot::default())),
            };
            let r = Runner { fingerprint: spec.fingerprint.clone(), tx, stop, dropped, wants_events, hooks: spec.hooks.clone() };
            let id = spec.id.clone();
            match std::thread::Builder::new().name(format!("plugin-{}", spec.id)).spawn(move || worker.run(rx)) {
                Ok(_) => {
                    runners.insert(id, r);
                }
                Err(e) => tracing::warn!("plugin {id}: couldn't start its backend: {e}"),
            }
        }
    }

    /// The plugins whose running backends handle `hook`, in the order of their ids.
    pub fn with_hook(&self, hook: &str) -> Vec<String> {
        let mut v: Vec<String> = self.runners.lock().iter().filter(|(_, r)| r.hooks.iter().any(|h| h == hook)).map(|(id, _)| id.clone()).collect();
        v.sort();
        v
    }

    /// Call `export` of a plugin's backend and wait for its answer, at most `timeout`. A backend
    /// that is busy (its queue full) or slower counts as no answer; the call itself still runs.
    pub fn request(&self, plugin: &str, export: &'static str, input: String, timeout: Duration) -> Reply {
        self.request_as(plugin, export, input, timeout, None)
    }

    /// As [`Host::request`], made for `caller` (a route call): a backend with
    /// `act_as_caller` then reaches zones, library and suggestions with that person's rights.
    pub fn request_as(&self, plugin: &str, export: &'static str, input: String, timeout: Duration, caller: Option<Who>) -> Reply {
        let (reply, answer) = sync_channel(1);
        {
            let runners = self.runners.lock();
            let r = runners.get(plugin).ok_or("its backend isn't running")?;
            match r.tx.try_send(Job::Request { export, input, reply, caller }) {
                Ok(()) => {}
                Err(TrySendError::Full(_)) => return Err("its backend is busy".into()),
                Err(TrySendError::Disconnected(_)) => return Err("its backend stopped".into()),
            }
        }
        match answer.recv_timeout(timeout) {
            Ok(r) => r,
            Err(RecvTimeoutError::Timeout) => Err(format!("too slow (more than {} ms)", timeout.as_millis())),
            Err(RecvTimeoutError::Disconnected) => Err("its backend stopped".into()),
        }
    }

    /// Call `export` without waiting (a hook that only tells); dropped when the backend is busy.
    pub fn tell(&self, plugin: &str, export: &'static str, input: String) {
        if let Some(r) = self.runners.lock().get(plugin) {
            if r.tx.try_send(Job::Call { export, input }).is_err() {
                r.dropped.fetch_add(1, Ordering::Relaxed);
            }
        }
    }

    /// A line in a plugin's log (Settings → Plugins), e.g. a skipped hook.
    pub fn note(&self, plugin: &str, line: String) {
        tracing::info!("plugin {plugin}: {line}");
        self.plugins.backend_log(plugin, line);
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
    lib: Arc<Library>,
    zones: Arc<crate::zone::ZoneManager>,
    rt: tokio::runtime::Handle,
    /// The backend's own queue, for pushed calls (serial data, levels).
    jobs: SyncSender<Job>,
    /// Who the current route call comes from (`act_as_caller`), shared with the instance.
    caller: Arc<Mutex<CallerSlot>>,
}

/// The person a route call comes from, while that call runs, and the tool they use
/// (`hearth_act_via`, e.g. "Claude Desktop"), which names them in the activity and change log.
#[derive(Default)]
struct CallerSlot {
    who: Option<Who>,
    via: Option<String>,
}

/// What the host functions of one backend instance share.
struct Ctx {
    id: String,
    permissions: Vec<String>,
    hosts: Vec<String>,
    plugins: Arc<Plugins>,
    events: EventTx,
    schedules: Arc<Mutex<Vec<Schedule>>>,
    lib: Arc<Library>,
    zones: Arc<crate::zone::ZoneManager>,
    rt: tokio::runtime::Handle,
    jobs: SyncSender<Job>,
    /// False once this instance is gone: its port readers and level feed stop.
    alive: Arc<AtomicBool>,
    ports: HashMap<u32, Arc<crate::serial::Port>>,
    /// The zone whose levels go to `on_levels`, and the flag that ends that feed.
    levels: Option<(String, Arc<AtomicBool>)>,
    /// Its own database (phase 6), opened when the instance starts.
    db: Option<rusqlite::Connection>,
    /// The person the current route call comes from (`act_as_caller` backends only).
    caller: Arc<Mutex<CallerSlot>>,
}

impl Ctx {
    fn may(&self, p: &str) -> bool {
        self.permissions.iter().any(|x| x == p)
    }

    /// Who the plugin is to Hearth's API: a device, so it follows the users' rules and limits;
    /// during a route call of an `act_as_caller` backend, the person asking (named "… via
    /// <tool>" once the plugin said which tool).
    fn who(&self) -> Who {
        self.caller_who().unwrap_or_else(|| Who::Device { id: None, label: format!("plugin {}", self.id) })
    }

    fn caller_who(&self) -> Option<Who> {
        let slot = self.caller.lock();
        let mut w = slot.who.clone()?;
        if let (Some(via), Who::User { user, .. }) = (&slot.via, &mut w) {
            user.name = format!("{} via {via}", user.name);
        }
        Some(w)
    }

    /// Who library writes (`library.write`) act as: the household (user 0) with an admin's
    /// rights, named after the plugin. An admin approved the permission, and `WRITE_ROUTES`
    /// limits what it reaches; playlists and favourites it makes are the household's.
    fn library_who(&self) -> Who {
        // a route call that acts as the caller: their own rights (a listener can't tag)
        if let Some(w) = self.caller_who() {
            return w;
        }
        Who::User {
            user: crate::users::User {
                id: 0,
                name: format!("plugin {}", self.id),
                role: crate::users::Role::Admin,
                color: String::new(),
                has_pin: false,
                disabled: false,
                created: 0,
                last_seen: None,
                avatar: None,
                ipa: None,
            },
            session: "plugin".into(),
        }
    }
}

impl Drop for Ctx {
    fn drop(&mut self) {
        self.alive.store(false, Ordering::Relaxed);
        if let Some((_, stop)) = self.levels.take() {
            stop.store(true, Ordering::Relaxed);
        }
        self.ports.clear();
    }
}

/// Put a pushed call on a backend's queue, waiting while it's full (as long as `alive`).
fn push(jobs: &SyncSender<Job>, alive: &AtomicBool, export: &'static str, input: String) -> bool {
    let mut job = Job::Call { export, input };
    loop {
        match jobs.try_send(job) {
            Ok(()) => return true,
            Err(TrySendError::Disconnected(_)) => return false,
            Err(TrySendError::Full(j)) => {
                if !alive.load(Ordering::Relaxed) {
                    return false;
                }
                job = j;
                std::thread::sleep(Duration::from_millis(10));
            }
        }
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
                    Some(Job::Call { export, input }) => {
                        if plugin.function_exists(export) {
                            calls += 1;
                            plugin.call::<&str, &str>(export, &input).map(|_| ()).map_err(|e| format!("{export}: {e:#}"))
                        } else {
                            Ok(())
                        }
                    }
                    Some(Job::Request { export, input, reply, caller }) => {
                        if plugin.function_exists(export) {
                            calls += 1;
                            if self.spec.act_as_caller && export == "http" {
                                *self.caller.lock() = CallerSlot { who: caller, via: None };
                            }
                            let out = plugin.call::<&str, String>(export, &input);
                            *self.caller.lock() = CallerSlot::default();
                            match out {
                                Ok(out) => {
                                    let _ = reply.send(Ok(out));
                                    Ok(())
                                }
                                Err(e) => {
                                    let e = format!("{export}: {e:#}");
                                    let _ = reply.send(Err(short_error(&e)));
                                    Err(e)
                                }
                            }
                        } else {
                            let _ = reply.send(Err(format!("it has no {export}")));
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
        let db = match &self.spec.db {
            Some(file) => {
                let has = |p: &str| self.spec.permissions.iter().any(|x| x == p);
                Some(open_db(file, &self.spec.dir, self.spec.hearth_db.as_deref(), has("library.read"), has("history.read")).map_err(|e| anyhow::anyhow!("its database: {e}"))?)
            }
            None => None,
        };
        let ctx = Ctx {
            db,
            id: self.spec.id.clone(),
            permissions: self.spec.permissions.clone(),
            hosts: self.spec.hosts.clone(),
            plugins: self.plugins.clone(),
            events: self.events.clone(),
            schedules: schedules.clone(),
            lib: self.lib.clone(),
            zones: self.zones.clone(),
            rt: self.rt.clone(),
            jobs: self.jobs.clone(),
            alive: Arc::new(AtomicBool::new(true)),
            ports: HashMap::new(),
            levels: None,
            caller: self.caller.clone(),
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
        func("hearth_message", 1, &data, hearth_message),
        func("hearth_http", 1, &data, hearth_http),
        func("hearth_get", 1, &data, hearth_get),
        func("hearth_plugin", 3, &data, hearth_plugin),
        func("hearth_zone", 3, &data, hearth_zone),
        func("hearth_library", 3, &data, hearth_library),
        func("hearth_cover", 1, &data, hearth_cover),
        func("hearth_levels", 1, &data, hearth_levels),
        func("hearth_serial_devices", 0, &data, hearth_serial_devices),
        func("hearth_serial_open", 2, &data, hearth_serial_open),
        func("hearth_serial_write", 2, &data, hearth_serial_write),
        func("hearth_serial_set", 2, &data, hearth_serial_set),
        func("hearth_serial_close", 1, &data, hearth_serial_close),
        func("hearth_serial_flash", 3, &data, hearth_serial_flash),
        func("hearth_serial_flash_status", 1, &data, hearth_serial_flash_status),
        func("hearth_db_exec", 2, &data, hearth_db_exec),
        func("hearth_db_query", 2, &data, hearth_db_query),
        func("hearth_test_signal", 3, &data, hearth_test_signal),
        func("hearth_test_signal_stop", 1, &data, hearth_test_signal_stop),
        func("hearth_capture", 2, &data, hearth_capture),
        func("hearth_capture_take", 1, &data, hearth_capture_take),
        func("hearth_correction", 3, &data, hearth_correction),
        func("hearth_pair_levels", 3, &data, hearth_pair_levels),
        func("hearth_act_via", 1, &data, hearth_act_via),
        func("hearth_suggest", 1, &data, hearth_suggest),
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

fn with_ctx_mut<R>(data: &UserData<Ctx>, f: impl FnOnce(&mut Ctx) -> R) -> Result<R, extism::Error> {
    let c = data.get()?;
    let mut c = c.lock().map_err(|_| extism::Error::msg("plugin context poisoned"))?;
    Ok(f(&mut c))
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

// A message from the backend to the plugin's own web part (`hearth.messages.on` in the
// browsers running it), e.g. the knob driving a kiosk screen. No permission: it only reaches
// the plugin's own code. JSON, at most 16 KB.
host_fn!(hearth_message(data: Ctx; body: String) -> String {
    with_ctx(&data, |c| {
        if body.len() > 16 * 1024 {
            return "error: a message is at most 16 KB".into();
        }
        match serde_json::from_str::<Value>(&body) {
            Ok(v) => {
                let _ = c.events.send(Event::PluginMessage { plugin: c.id.clone(), data: v });
                String::new()
            }
            Err(e) => format!("error: not JSON: {e}"),
        }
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

// ---------- phase 5: zones, library, covers, levels ----------

/// What `hearth_get` may read, and the permission each needs. A path matches when it is one of
/// these or continues with `/` or `?`.
const READ_PATHS: &[(&str, &str)] = &[
    ("/api/zones", "zones.read"),
    ("/api/outputs", "zones.read"),
    ("/api/inputs", "zones.read"),
    ("/api/bridges", "zones.read"),
    ("/api/albums", "library.read"),
    ("/api/artists", "library.read"),
    ("/api/tracks", "library.read"),
    ("/api/search", "library.read"),
    ("/api/query", "library.read"),
    ("/api/playlists", "library.read"),
    ("/api/favorites", "library.read"),
    ("/api/radio", "library.read"),
    ("/api/tags", "library.read"),
    ("/api/foryou", "library.read"),
    ("/api/library/stats", "library.read"),
    ("/api/reports", "history.read"),
    ("/api/suggestions", "suggest"),
];

/// The permission a read needs, or None when the path isn't one plugins may read.
fn read_permission(path: &str) -> Option<&'static str> {
    if path.contains("..") || path.contains('#') || path.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return None;
    }
    READ_PATHS.iter().find_map(|(p, perm)| {
        let rest = path.strip_prefix(p)?;
        (rest.is_empty() || rest.starts_with('/') || rest.starts_with('?')).then_some(*perm)
    })
}

/// What `hearth_zone` may post to, under `/api/zones/<zone>/`.
const ZONE_ACTIONS: &[&str] = &["control", "queue", "radio", "input", "url", "group", "ungroup"];

/// What `hearth_library` may change (`library.write`): tags on items, playlists and favourites,
/// through Hearth's own API for the household with an admin's rights (see `Ctx::library_who`).
/// `{…}` stands for one path part of letters, digits and `_ . : -`. Deleting tags or playlists,
/// merging tags and editing metadata stay out.
const WRITE_ROUTES: &[(&str, &str)] = &[
    ("POST", "/api/tags"),
    ("POST", "/api/tags/of/{kind}/{id}"),
    ("DELETE", "/api/tags/of/{kind}/{id}/{tag}"),
    ("POST", "/api/playlists"),
    ("PATCH", "/api/playlists/{id}"),
    ("POST", "/api/playlists/{id}/tracks"),
    ("DELETE", "/api/playlists/{id}/tracks/{index}"),
    ("DELETE", "/api/playlists/{id}/entries/{uid}"),
    ("POST", "/api/playlists/{id}/move"),
    ("POST", "/api/playlists/{id}/move_entry"),
    ("POST", "/api/favorites"),
    ("DELETE", "/api/favorites/{kind}/{id}"),
];

/// Whether `hearth_library` may send `method` to `path`.
fn write_allowed(method: &str, path: &str) -> bool {
    let part_ok = |p: &str| !p.is_empty() && p.len() <= 200 && p != "." && p != ".." && p.bytes().all(|b| b.is_ascii_alphanumeric() || b"_.:-".contains(&b));
    let parts: Vec<&str> = path.split('/').collect();
    WRITE_ROUTES.iter().any(|(m, pattern)| {
        let want: Vec<&str> = pattern.split('/').collect();
        *m == method && want.len() == parts.len() && want.iter().zip(&parts).all(|(w, p)| if w.starts_with('{') { part_ok(p) } else { w == p })
    })
}

fn api_answer(c: &Ctx, method: axum::http::Method, uri: &str, body: Option<&Value>) -> String {
    api_answer_as(c, &c.who(), method, uri, body)
}

fn api_answer_as(c: &Ctx, who: &Who, method: axum::http::Method, uri: &str, body: Option<&Value>) -> String {
    // changes are logged in the change log (as the plugin, or as "<person> via <tool>")
    let (status, v) =
        if method == axum::http::Method::GET { c.rt.block_on(crate::changelog::call(who, method, uri, body)) } else { c.rt.block_on(crate::changelog::call_logged(who, method, uri, body)) };
    json!({ "status": status.as_u16(), "body": v }).to_string()
}

/// Whether this plugin may call `path`, another plugin's route (`/api/plugins/<other>/r/…`,
/// `plugins.read`, never its own: that would wait on itself). Err: why not.
fn other_plugin_route(c: &Ctx, path: &str) -> Result<(), String> {
    let rest = path.strip_prefix("/api/plugins/").unwrap_or("");
    let other = rest.split('/').next().unwrap_or("");
    let ok_path = rest.strip_prefix(other).is_some_and(|t| t.starts_with("/r/") || t == "/r") && !path.contains("..") && !path.chars().any(|ch| ch.is_whitespace() || ch.is_control());
    if !ok_path || other.is_empty() {
        return Err(format!("error: plugins can't read {path}"));
    }
    if other == c.id {
        return Err("error: a plugin can't call its own routes".into());
    }
    if !c.may("plugins.read") {
        return Err("error: needs the plugins.read permission".into());
    }
    Ok(())
}

host_fn!(hearth_get(data: Ctx; path: String) -> String {
    with_ctx(&data, |c| {
        // another plugin's route (`plugins.read`), as whoever this plugin acts for
        if path.starts_with("/api/plugins/") {
            if let Err(e) = other_plugin_route(c, &path) {
                return e;
            }
            return api_answer(c, axum::http::Method::GET, &path, None);
        }
        let Some(perm) = read_permission(&path) else {
            return format!("error: plugins can't read {path}");
        };
        if !c.may(perm) {
            return format!("error: needs the {perm} permission");
        }
        api_answer(c, axum::http::Method::GET, &path, None)
    })
});

// Another plugin's route with any method (`plugins.read`). Changes (POST, PUT, DELETE) only
// during a route call of an `act_as_caller` backend: then it's the person asking who calls,
// with their role and rights, as they could from the web app themselves.
host_fn!(hearth_plugin(data: Ctx; method: String, path: String, body: String) -> String {
    with_ctx(&data, |c| {
        if let Err(e) = other_plugin_route(c, &path) {
            return e;
        }
        let m = match method.to_ascii_uppercase().as_str() {
            "GET" => axum::http::Method::GET,
            "POST" => axum::http::Method::POST,
            "PUT" => axum::http::Method::PUT,
            "DELETE" => axum::http::Method::DELETE,
            other => return format!("error: plugins can't {other} another plugin's routes"),
        };
        if m != axum::http::Method::GET && c.caller_who().is_none() {
            return "error: changes through another plugin's routes only while acting for a person (act_as_caller)".into();
        }
        let body: Option<Value> = if body.trim().is_empty() {
            None
        } else {
            match serde_json::from_str(&body) {
                Ok(v) => Some(v),
                Err(_) => return "error: the body isn't JSON".into(),
            }
        };
        api_answer(c, m, &path, body.as_ref())
    })
});

host_fn!(hearth_library(data: Ctx; method: String, path: String, body: String) -> String {
    with_ctx(&data, |c| {
        if !c.may("library.write") {
            return "error: needs the library.write permission".into();
        }
        let method = method.to_ascii_uppercase();
        if !write_allowed(&method, &path) {
            return format!("error: plugins can't {method} {path} (see WRITE_ROUTES)");
        }
        let body: Option<Value> = if body.trim().is_empty() {
            None
        } else {
            match serde_json::from_str(&body) {
                Ok(v) => Some(v),
                Err(_) => return "error: the body isn't JSON".into(),
            }
        };
        let m = match method.as_str() {
            "POST" => axum::http::Method::POST,
            "PATCH" => axum::http::Method::PATCH,
            _ => axum::http::Method::DELETE,
        };
        api_answer_as(c, &c.library_who(), m, &path, body.as_ref())
    })
});

host_fn!(hearth_zone(data: Ctx; zone: String, what: String, body: String) -> String {
    with_ctx(&data, |c| {
        if !c.may("zones.control") {
            return "error: needs the zones.control permission".into();
        }
        if zone.is_empty() || zone.len() > 200 || !zone.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_:.".contains(&b)) {
            return "error: not a zone id".into();
        }
        if !ZONE_ACTIONS.contains(&what.as_str()) {
            return format!("error: what is one of {}", ZONE_ACTIONS.join(", "));
        }
        let body: Value = match serde_json::from_str(&body) {
            Ok(v) => v,
            Err(_) => return "error: the body isn't JSON".into(),
        };
        api_answer(c, axum::http::Method::POST, &format!("/api/zones/{zone}/{what}"), Some(&body))
    })
});

/// An album's cover cropped to a centred square and scaled to `w`×`h`, as RGB565
/// (little-endian) or RGB888 bytes.
fn cover_pixels(lib: &Library, album: i64, w: u32, h: u32, fmt: &str) -> Result<Vec<u8>, String> {
    let (bytes, _) = lib.album_art(album).map_err(|e| e.to_string())?.ok_or("no cover")?;
    let img = image::load_from_memory(&bytes).map_err(|e| format!("the cover can't be read: {e}"))?;
    let side = img.width().min(img.height());
    let img = img.crop_imm((img.width() - side) / 2, (img.height() - side) / 2, side, side);
    let rgb = img.resize_exact(w, h, image::imageops::FilterType::Triangle).to_rgb8();
    Ok(match fmt {
        "rgb888" => rgb.into_raw(),
        _ => {
            let mut out = Vec::with_capacity((w * h * 2) as usize);
            for p in rgb.pixels() {
                let v = ((p[0] as u16 & 0xF8) << 8) | ((p[1] as u16 & 0xFC) << 3) | (p[2] as u16 >> 3);
                out.extend_from_slice(&v.to_le_bytes());
            }
            out
        }
    })
}

host_fn!(hearth_cover(data: Ctx; request: String) -> String {
    with_ctx(&data, |c| {
        if !c.may("library.read") {
            return "error: needs the library.read permission".into();
        }
        let r: Value = serde_json::from_str(&request).unwrap_or(Value::Null);
        let Some(album) = r["album_id"].as_i64() else { return "error: album_id".into() };
        let (w, h) = (r["w"].as_u64().unwrap_or(150) as u32, r["h"].as_u64().unwrap_or(150) as u32);
        if !(1..=400).contains(&w) || !(1..=400).contains(&h) {
            return "error: w and h are 1 to 400".into();
        }
        let fmt = r["fmt"].as_str().unwrap_or("rgb565le");
        if !["rgb565le", "rgb888"].contains(&fmt) {
            return "error: fmt is rgb565le or rgb888".into();
        }
        match cover_pixels(&c.lib, album, w, h, fmt) {
            Ok(px) => crate::services::base64(&px),
            Err(e) => format!("error: {e}"),
        }
    })
});

/// How often the level feed looks for a new frame (the analyzer makes one every ~33 ms).
const LEVELS_EVERY: Duration = Duration::from_millis(30);

host_fn!(hearth_levels(data: Ctx; zone: String) -> String {
    with_ctx_mut(&data, |c| {
        if !c.may("audio.spectrum") {
            return "error: needs the audio.spectrum permission".into();
        }
        if let Some((_, stop)) = c.levels.take() {
            stop.store(true, Ordering::Relaxed);
        }
        if zone.is_empty() {
            return String::new();
        }
        let stop = Arc::new(AtomicBool::new(false));
        c.levels = Some((zone.clone(), stop.clone()));
        let (jobs, alive) = (c.jobs.clone(), c.alive.clone());
        let started = std::thread::Builder::new().name(format!("plugin-{}-levels", c.id)).spawn(move || {
            let listener = crate::analyzer::listen(&zone);
            let mut last = None;
            while !stop.load(Ordering::Relaxed) && alive.load(Ordering::Relaxed) {
                std::thread::sleep(LEVELS_EVERY);
                let Some(f) = listener.analyzer().current() else { continue };
                if last == Some(f.seq) {
                    continue;
                }
                last = Some(f.seq);
                let ch = |i: usize| {
                    let rms = f.ch_rms_db.get(i).or(f.ch_rms_db.first()).copied().unwrap_or(f.rms_db);
                    let peak = f.ch_peak_db.get(i).or(f.ch_peak_db.first()).copied().unwrap_or(f.peak_db);
                    json!([rms, peak])
                };
                let v = json!({ "zone": zone, "l": ch(0), "r": ch(1) }).to_string();
                // levels are only worth something now: a busy backend just misses some
                let _ = jobs.try_send(Job::Call { export: "on_levels", input: v });
            }
        });
        match started {
            Ok(_) => String::new(),
            Err(e) => format!("error: {e}"),
        }
    })
});

// ---------- phase 5: USB serial devices on bridges (`devices.serial`, knob plan) ----------

host_fn!(hearth_serial_devices(data: Ctx;) -> String {
    with_ctx(&data, |c| {
        if !c.may("devices.serial") {
            return "error: needs the devices.serial permission".into();
        }
        json!(crate::serial::devices(&c.id)).to_string()
    })
});

host_fn!(hearth_serial_open(data: Ctx; device: String, baud: String) -> String {
    with_ctx_mut(&data, |c| {
        if !c.may("devices.serial") {
            return "error: needs the devices.serial permission".into();
        }
        let baud: u32 = baud.trim().parse().unwrap_or(115_200);
        let port = match crate::serial::open(&c.id, &device, baud) {
            Ok(p) => Arc::new(p),
            Err(e) => return format!("error: {e:#}"),
        };
        let handle = port.handle();
        // the reader holds the port only while it reads, so closing (dropping it from `ports`)
        // really closes it
        let weak = Arc::downgrade(&port);
        c.ports.insert(handle, port);
        let (jobs, alive) = (c.jobs.clone(), c.alive.clone());
        let _ = std::thread::Builder::new().name(format!("plugin-{}-serial", c.id)).spawn(move || {
            while alive.load(Ordering::Relaxed) {
                let Some(port) = weak.upgrade() else { break };
                let ev = port.read(Duration::from_millis(200));
                drop(port);
                let msg = match ev {
                    None => continue,
                    Some(crate::serial::PortEvent::Data(d)) => json!({ "handle": handle, "data": crate::services::base64(&d) }),
                    Some(crate::serial::PortEvent::Closed(why)) => json!({ "handle": handle, "closed": why }),
                    Some(crate::serial::PortEvent::Error(e)) => json!({ "handle": handle, "error": e }),
                };
                let closed = msg.get("closed").is_some();
                if !push(&jobs, &alive, "on_serial", msg.to_string()) || closed {
                    break;
                }
            }
        });
        handle.to_string()
    })
});

fn port_of(c: &Ctx, handle: &str) -> Result<Arc<crate::serial::Port>, String> {
    let h: u32 = handle.trim().parse().map_err(|_| "not a port handle".to_string())?;
    c.ports.get(&h).cloned().ok_or_else(|| "no such open port".to_string())
}

host_fn!(hearth_serial_write(data: Ctx; handle: String, bytes: String) -> String {
    with_ctx(&data, |c| {
        if !c.may("devices.serial") {
            return "error: needs the devices.serial permission".into();
        }
        let port = match port_of(c, &handle) {
            Ok(p) => p,
            Err(e) => return format!("error: {e}"),
        };
        let Some(bytes) = crate::services::unbase64(&bytes) else { return "error: the data isn't base64".into() };
        match port.write(&bytes) {
            Ok(()) => String::new(),
            Err(e) => format!("error: {e:#}"),
        }
    })
});

host_fn!(hearth_serial_set(data: Ctx; handle: String, settings: String) -> String {
    with_ctx(&data, |c| {
        if !c.may("devices.serial") {
            return "error: needs the devices.serial permission".into();
        }
        let port = match port_of(c, &handle) {
            Ok(p) => p,
            Err(e) => return format!("error: {e}"),
        };
        let v: Value = serde_json::from_str(&settings).unwrap_or(Value::Null);
        let (dtr, rts) = (v["dtr"].as_bool(), v["rts"].as_bool());
        let mut r = Ok(());
        if dtr.is_some() || rts.is_some() {
            r = port.set_lines(dtr, rts);
        }
        if let (Ok(()), Some(baud)) = (&r, v["baud"].as_u64()) {
            r = port.set_baud(baud as u32);
        }
        match r {
            Ok(()) => String::new(),
            Err(e) => format!("error: {e:#}"),
        }
    })
});

host_fn!(hearth_serial_close(data: Ctx; handle: String) -> String {
    with_ctx_mut(&data, |c| {
        if let Ok(h) = handle.trim().parse::<u32>() {
            c.ports.remove(&h);
        }
        String::new()
    })
});

host_fn!(hearth_serial_flash(data: Ctx; device: String, image: String, offset: String) -> String {
    with_ctx_mut(&data, |c| {
        if !c.may("devices.serial") {
            return "error: needs the devices.serial permission".into();
        }
        let Some(image) = crate::services::unbase64(&image) else { return "error: the image isn't base64".into() };
        let offset: u32 = offset.trim().parse().unwrap_or(0);
        // the bridge closes the port to flash; let go of ours to that device first
        c.ports.retain(|_, p| p.device != device);
        match crate::serial::flash(&c.id, &device, image, offset) {
            Ok(()) => String::new(),
            Err(e) => format!("error: {e:#}"),
        }
    })
});

host_fn!(hearth_serial_flash_status(data: Ctx; device: String) -> String {
    with_ctx(&data, |c| {
        if !c.may("devices.serial") {
            return "error: needs the devices.serial permission".into();
        }
        match crate::serial::flash_status(&device) {
            Some(f) if f.plugin == c.id => json!(f).to_string(),
            _ => "null".into(),
        }
    })
});

// ---------- phase 6: its own database ----------

/// What a plugin may read in Hearth's database (attached as `hearth`): with `library.read`…
pub const HEARTH_TABLES: &[&str] = &["artists", "albums", "tracks", "track_artists", "tags", "tag_links", "tag_categories", "playlists", "playlist_tracks", "favorites", "origins", "track_analysis"];
/// …and with `history.read`.
pub const HISTORY_TABLES: &[&str] = &["plays"];
/// Pragmas a plugin may use on its own database.
const SAFE_PRAGMAS: &[&str] = &["table_info", "table_xinfo", "index_list", "index_info", "foreign_keys", "foreign_key_list", "user_version"];
/// The largest a plugin's database may grow (pages of 4 KiB): 256 MiB.
const DB_MAX_PAGES: i64 = 65_536;
/// Rows a query answers at most, and how long one statement may run.
const DB_ROWS_MAX: usize = 10_000;
const DB_TIME: Duration = Duration::from_secs(2);

/// The SQLite authorizer of a plugin's connection: its own database freely (no ATTACH, few
/// pragmas), Hearth's only to read, and there only the tables its permissions name.
fn authorize(ctx: rusqlite::hooks::AuthContext<'_>, lib: bool, hist: bool) -> rusqlite::hooks::Authorization {
    use rusqlite::hooks::{AuthAction as A, Authorization as Z};
    let hearth = ctx.database_name == Some("hearth");
    match ctx.action {
        A::Attach { .. } | A::Detach { .. } => Z::Deny,
        A::Pragma { pragma_name, .. } => {
            if !hearth && SAFE_PRAGMAS.contains(&pragma_name.to_ascii_lowercase().as_str()) {
                Z::Allow
            } else {
                Z::Deny
            }
        }
        A::Read { table_name, .. } if hearth => {
            if (lib && HEARTH_TABLES.contains(&table_name)) || (hist && HISTORY_TABLES.contains(&table_name)) {
                Z::Allow
            } else {
                Z::Deny
            }
        }
        A::Function { function_name } if function_name.eq_ignore_ascii_case("load_extension") => Z::Deny,
        A::Select | A::Read { .. } | A::Function { .. } | A::Transaction { .. } | A::Savepoint { .. } | A::Recursive => Z::Allow,
        // anything that would change Hearth's data or schema
        _ if hearth => Z::Deny,
        _ => Z::Allow,
    }
}

/// A path as an SQLite URI (`file:` with the characters URIs reserve escaped).
fn sqlite_uri(p: &Path, query: &str) -> String {
    let mut out = String::from("file:");
    for b in p.to_string_lossy().bytes() {
        match b {
            b'%' | b'?' | b'#' | b' ' => out.push_str(&format!("%{b:02X}")),
            _ => out.push(b as char),
        }
    }
    out.push('?');
    out.push_str(query);
    out
}

/// Open (create) a plugin's database: run its migrations, attach Hearth's read-only, guard it.
fn open_db(file: &Path, dir: &Path, hearth: Option<&Path>, lib: bool, hist: bool) -> Result<rusqlite::Connection, String> {
    if let Some(parent) = file.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let mut conn = rusqlite::Connection::open(file).map_err(|e| e.to_string())?;
    conn.busy_timeout(Duration::from_secs(2)).map_err(|e| e.to_string())?;
    conn.pragma_update(None, "max_page_count", DB_MAX_PAGES).map_err(|e| e.to_string())?;
    conn.execute_batch("CREATE TABLE IF NOT EXISTS _hearth_migrations (version INTEGER PRIMARY KEY, name TEXT NOT NULL, applied_at INTEGER NOT NULL)").map_err(|e| e.to_string())?;
    let guard = move |c: &mut rusqlite::Connection| c.authorizer(Some(move |ctx: rusqlite::hooks::AuthContext<'_>| authorize(ctx, lib, hist)));
    // without its guard, the connection isn't handed to the plugin at all
    guard(&mut conn).map_err(|e| e.to_string())?;
    run_migrations(&conn, &dir.join("migrations"))?;
    if let Some(h) = hearth {
        // our own ATTACH (the authorizer refuses the plugin's)
        conn.authorizer(None::<fn(rusqlite::hooks::AuthContext<'_>) -> rusqlite::hooks::Authorization>).map_err(|e| e.to_string())?;
        let r = conn.execute("ATTACH DATABASE ?1 AS hearth", [sqlite_uri(h, "mode=ro")]);
        guard(&mut conn).map_err(|e| e.to_string())?;
        r.map_err(|e| format!("Hearth's library can't be attached: {e}"))?;
    }
    Ok(conn)
}

/// `migrations/NNN-name.sql`, each run once (in a transaction), in the order of their numbers.
fn run_migrations(conn: &rusqlite::Connection, dir: &Path) -> Result<(), String> {
    let mut files: Vec<(i64, String, PathBuf)> = Vec::new();
    if let Ok(rd) = std::fs::read_dir(dir) {
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if !name.ends_with(".sql") {
                continue;
            }
            let digits: String = name.chars().take_while(|c| c.is_ascii_digit()).collect();
            let Ok(v) = digits.parse::<i64>() else { return Err(format!("migrations/{name}: the name must start with its number (001-…)")) };
            if files.iter().any(|(x, _, _)| *x == v) {
                return Err(format!("migrations: two files numbered {v}"));
            }
            files.push((v, name, e.path()));
        }
    }
    files.sort();
    let done: Vec<i64> = {
        let mut st = conn.prepare("SELECT version FROM _hearth_migrations").map_err(|e| e.to_string())?;
        let rows = st.query_map([], |r| r.get(0)).map_err(|e| e.to_string())?;
        rows.filter_map(|r| r.ok()).collect()
    };
    for (v, name, path) in files {
        if done.contains(&v) {
            continue;
        }
        let sql = std::fs::read_to_string(&path).map_err(|e| format!("migrations/{name}: {e}"))?;
        let r = conn.execute_batch(&format!("BEGIN; {sql}\n; INSERT INTO _hearth_migrations(version, name, applied_at) VALUES ({v}, '{}', strftime('%s','now')); COMMIT;", name.replace('\'', "''")));
        if let Err(e) = r {
            let _ = conn.execute_batch("ROLLBACK");
            return Err(format!("migrations/{name}: {e}"));
        }
    }
    Ok(())
}

/// JSON parameters (an array) as SQLite values.
fn sql_params(params: &str) -> Result<Vec<rusqlite::types::Value>, String> {
    use rusqlite::types::Value as V;
    if params.trim().is_empty() {
        return Ok(vec![]);
    }
    let v: Value = serde_json::from_str(params).map_err(|_| "params: a JSON array".to_string())?;
    let arr = v.as_array().ok_or("params: a JSON array")?;
    Ok(arr
        .iter()
        .map(|p| match p {
            Value::Null => V::Null,
            Value::Bool(b) => V::Integer(*b as i64),
            Value::Number(n) => n.as_i64().map(V::Integer).unwrap_or_else(|| V::Real(n.as_f64().unwrap_or(0.0))),
            Value::String(s) => V::Text(s.clone()),
            other => match other.get("b64").and_then(|b| b.as_str()).and_then(crate::services::unbase64) {
                Some(bytes) => V::Blob(bytes),
                None => V::Text(other.to_string()),
            },
        })
        .collect())
}

fn sql_json(v: rusqlite::types::ValueRef<'_>) -> Value {
    use rusqlite::types::ValueRef as R;
    match v {
        R::Null => Value::Null,
        R::Integer(i) => json!(i),
        R::Real(f) => json!(f),
        R::Text(t) => json!(String::from_utf8_lossy(t)),
        R::Blob(b) => json!({ "b64": crate::services::base64(b) }),
    }
}

/// One statement on a plugin's database, stopped after [`DB_TIME`].
fn with_db<R>(c: &mut Ctx, f: impl FnOnce(&rusqlite::Connection) -> rusqlite::Result<R>) -> Result<R, String> {
    if !c.may("storage") {
        return Err("needs the storage permission".into());
    }
    let db = c.db.as_mut().ok_or("it has no database")?;
    let deadline = Instant::now() + DB_TIME;
    db.progress_handler(10_000, Some(move || Instant::now() > deadline)).map_err(|e| e.to_string())?;
    let r = f(db);
    let _ = db.progress_handler(0, None::<fn() -> bool>);
    r.map_err(|e| match e {
        rusqlite::Error::SqliteFailure(ref f, _) if f.code == rusqlite::ErrorCode::OperationInterrupted => format!("the statement took longer than {} s", DB_TIME.as_secs()),
        rusqlite::Error::SqliteFailure(ref f, _) if f.code == rusqlite::ErrorCode::AuthorizationForStatementDenied => format!("not allowed: {e}"),
        _ => e.to_string(),
    })
}

host_fn!(hearth_db_exec(data: Ctx; sql: String, params: String) -> String {
    with_ctx_mut(&data, |c| {
        let params = match sql_params(&params) {
            Ok(p) => p,
            Err(e) => return format!("error: {e}"),
        };
        match with_db(c, |db| {
            let n = db.prepare(&sql)?.execute(rusqlite::params_from_iter(params.iter()))?;
            Ok((n, db.last_insert_rowid()))
        }) {
            Ok((n, id)) => json!({ "changes": n, "last_id": id }).to_string(),
            Err(e) => format!("error: {e}"),
        }
    })
});

host_fn!(hearth_db_query(data: Ctx; sql: String, params: String) -> String {
    with_ctx_mut(&data, |c| {
        let params = match sql_params(&params) {
            Ok(p) => p,
            Err(e) => return format!("error: {e}"),
        };
        match with_db(c, |db| {
            let mut st = db.prepare(&sql)?;
            let columns: Vec<String> = st.column_names().map(|s| s.to_string()).collect();
            let n = columns.len();
            let mut rows = st.query(rusqlite::params_from_iter(params.iter()))?;
            let mut out: Vec<Value> = Vec::new();
            while let Some(r) = rows.next()? {
                if out.len() >= DB_ROWS_MAX {
                    break;
                }
                out.push(Value::Array((0..n).map(|i| r.get_ref(i).map(sql_json).unwrap_or(Value::Null)).collect()));
            }
            Ok(json!({ "columns": columns, "rows": out }))
        }) {
            Ok(v) => v.to_string(),
            Err(e) => format!("error: {e}"),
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
        Ok(Cron { minute: field(f[0], 0, 59)?, hour: field(f[1], 0, 23)?, dom: field(f[2], 1, 31)?, month: field(f[3], 1, 12)?, dow, dom_any: f[2] == "*", dow_any: f[4] == "*" })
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

// ---------- room correction: test signals, recordings, the correction (room correction part B) ----------

/// Mono 16-bit little-endian samples, base64 (what plugins send and get).
fn pcm16_decode(b64: &str) -> Option<Vec<f32>> {
    let bytes = crate::services::unbase64(b64)?;
    Some(bytes.chunks_exact(2).map(|c| i16::from_le_bytes([c[0], c[1]]) as f32 / 32768.0).collect())
}

fn pcm16_encode(samples: &[f32]) -> String {
    let mut b = Vec::with_capacity(samples.len() * 2);
    for v in samples {
        b.extend(((v.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes());
    }
    crate::services::base64(&b)
}

fn output_id_ok(id: &str) -> bool {
    !id.is_empty() && id.len() <= 300 && !id.chars().any(|c| c.is_control())
}

// Play the plugin's test signal (a sweep) on one speaker, under the core's limits
// (`outputs.test_signal`): request {channel, level_db, confirm}, samples mono 48 kHz.
host_fn!(hearth_test_signal(data: Ctx; output: String, request: String, samples: String) -> String {
    with_ctx(&data, |c| {
        if !c.may("outputs.test_signal") {
            return "error: needs the outputs.test_signal permission".into();
        }
        if !output_id_ok(&output) {
            return "error: not an output id".into();
        }
        let r: crate::correction::testtone::Request = match serde_json::from_str(&request) {
            Ok(r) => r,
            Err(e) => return format!("error: the request: {e}"),
        };
        let Some(pcm) = pcm16_decode(&samples) else { return "error: the samples aren't base64 16-bit PCM".into() };
        match crate::correction::testtone::start_signal(&c.zones, &output, &r, &pcm) {
            Ok(secs) => {
                c.plugins.backend_log(&c.id, format!("test signal on {output}: {secs:.1} s at {} dBFS", r.level_db.min(crate::correction::testtone::MAX_LEVEL_DB)));
                json!({ "playing": true, "seconds": secs, "level_db": r.level_db.min(crate::correction::testtone::MAX_LEVEL_DB) }).to_string()
            }
            Err(e) => format!("error: {e}"),
        }
    })
});

host_fn!(hearth_test_signal_stop(data: Ctx; output: String) -> String {
    with_ctx(&data, |c| {
        if !c.may("outputs.test_signal") {
            return "error: needs the outputs.test_signal permission".into();
        }
        match crate::correction::testtone::stop(&c.zones, &output) {
            Ok(stopped) => json!({ "stopped": stopped }).to_string(),
            Err(e) => format!("error: {e}"),
        }
    })
});

// Record a live input for a few seconds (`audio.capture`): answers a handle.
host_fn!(hearth_capture(data: Ctx; input: String, seconds: String) -> String {
    with_ctx(&data, |c| {
        if !c.may("audio.capture") {
            return "error: needs the audio.capture permission".into();
        }
        let secs: f64 = seconds.trim().parse().unwrap_or(0.0);
        match crate::correction::record::start(&c.id, &input, secs) {
            Ok(h) => h.to_string(),
            Err(e) => format!("error: {e}"),
        }
    })
});

// The recording once done: {"state": "recording"} or {"state": "done", "rate", "samples"}.
host_fn!(hearth_capture_take(data: Ctx; handle: String) -> String {
    with_ctx(&data, |c| {
        if !c.may("audio.capture") {
            return "error: needs the audio.capture permission".into();
        }
        let h: u32 = handle.trim().parse().unwrap_or(0);
        match crate::correction::record::take(&c.id, h) {
            Ok(None) => json!({ "state": "recording" }).to_string(),
            Ok(Some((rate, samples))) => json!({ "state": "done", "rate": rate, "samples": pcm16_encode(&samples) }).to_string(),
            Err(e) => format!("error: {e}"),
        }
    })
});

// A speaker's correction (`outputs.correction`): "get"; "put" with a correction (JSON, as
// `/api/outputs/<id>/correction` takes it); "fir" with {"name", "wav": base64}.
host_fn!(hearth_correction(data: Ctx; output: String, action: String, body: String) -> String {
    with_ctx(&data, |c| {
        if !c.may("outputs.correction") {
            return "error: needs the outputs.correction permission".into();
        }
        if !output_id_ok(&output) {
            return "error: not an output id".into();
        }
        let Some(out) = c.zones.output(&output) else { return format!("error: no such output: {output}") };
        let res: anyhow::Result<()> = match action.as_str() {
            "get" => Ok(()),
            "put" => match serde_json::from_str::<crate::correction::Correction>(&body) {
                Ok(mut new) => {
                    // a filter comes only through "fir": keep the one the speaker has
                    let old = out.correction();
                    new.fir = old.as_deref().and_then(|o| o.fir.clone());
                    c.zones.set_correction(&output, Some(new))
                }
                Err(e) => Err(anyhow::anyhow!("the correction: {e}")),
            },
            "fir" => {
                let v: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
                let name = v["name"].as_str().unwrap_or("filter.wav").to_string();
                match v["wav"].as_str().and_then(crate::services::unbase64) {
                    Some(bytes) => crate::correction::fir::install(&c.zones, &output, &name, &bytes),
                    None => Err(anyhow::anyhow!("wav: base64 WAV or FLAC data")),
                }
            }
            _ => Err(anyhow::anyhow!("action is get, put or fir")),
        };
        if let Err(e) = res {
            return format!("error: {e}");
        }
        if action != "get" {
            c.plugins.backend_log(&c.id, format!("changed the correction of {output} ({action})"));
        }
        let out = c.zones.output(&output).unwrap_or(out);
        let cur = out.correction();
        json!({
            "correction": cur.as_deref().cloned(),
            "active": cur.as_deref().is_some_and(|x| x.is_active()),
            "headroom_db": cur.as_deref().map_or(0.0, |x| if x.enabled { x.headroom_db(48_000.0) } else { 0.0 }),
            "max_bands_per_channel": crate::correction::MAX_PEQ_PER_CHANNEL,
            "test_signal": { "max_level_db": crate::correction::testtone::MAX_LEVEL_DB, "max_seconds": crate::correction::testtone::MAX_SECONDS },
        })
        .to_string()
    })
});

// A Sonos stereo pair's speaker levels (`outputs.correction`): "get" → {pair: {name, left,
// right} or null, levels}; "put" with {left, right} (0–100 each) → the levels it now has.
host_fn!(hearth_pair_levels(data: Ctx; output: String, action: String, body: String) -> String {
    with_ctx(&data, |c| {
        if !c.may("outputs.correction") {
            return "error: needs the outputs.correction permission".into();
        }
        if !output_id_ok(&output) {
            return "error: not an output id".into();
        }
        if c.zones.output(&output).is_none() {
            return format!("error: no such output: {output}");
        }
        let Some(upnp) = crate::upnp::handle() else { return json!({ "pair": null, "levels": null }).to_string() };
        let pair = match upnp.pair_of(&output) {
            Ok(p) => p,
            Err(e) => return format!("error: {e:#}"),
        };
        let Some(pair) = pair else { return json!({ "pair": null, "levels": null }).to_string() };
        let levels = match action.as_str() {
            "get" => pair.levels,
            "put" => match serde_json::from_str::<crate::upnp::PairLevels>(&body) {
                Ok(lv) => match upnp.set_pair_levels(&output, lv) {
                    Ok(now) => {
                        c.plugins.backend_log(&c.id, format!("set the levels of the stereo pair {}: left {}, right {}", pair.name, now.left, now.right));
                        Some(now)
                    }
                    Err(e) => return format!("error: {e:#}"),
                },
                Err(e) => return format!("error: the levels: {e}"),
            },
            _ => return "error: action is get or put".into(),
        };
        json!({ "pair": { "name": pair.name, "left": pair.left, "right": pair.right }, "levels": levels }).to_string()
    })
});

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn library_writes_allowed_only_on_the_list() {
        assert!(write_allowed("POST", "/api/tags/of/album/12"));
        assert!(write_allowed("DELETE", "/api/tags/of/track/3/7"));
        assert!(write_allowed("POST", "/api/playlists"));
        assert!(write_allowed("PATCH", "/api/playlists/5"));
        assert!(write_allowed("POST", "/api/favorites"));
        assert!(write_allowed("DELETE", "/api/favorites/album/9"));
        for (m, p) in [
            ("DELETE", "/api/playlists/5"),      // deleting a playlist: not for plugins
            ("DELETE", "/api/tags/4"),           // nor deleting a tag
            ("POST", "/api/tags/4/merge"),       // nor merging
            ("PATCH", "/api/tracks/1/meta"),     // nor metadata
            ("POST", "/api/users"),              // nor anything else
            ("GET", "/api/playlists"),           // reads go through hearth_get
            ("POST", "/api/tags/of/album/../x"), // no tricks in the parts
            ("POST", "/api/tags/of/album/1?x=1"),
            ("POST", "/api/playlists/5/tracks/extra"),
        ] {
            assert!(!write_allowed(m, p), "{m} {p}");
        }
    }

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

// ---------- AI plan: acting for the person asking, suggestions ----------

host_fn!(hearth_act_via(data: Ctx; tool: String) -> String {
    with_ctx(&data, |c| {
        let tool: String = tool.chars().filter(|ch| !ch.is_control()).take(60).collect::<String>().trim().to_string();
        let mut slot = c.caller.lock();
        if slot.who.is_none() {
            return "error: only during a route call of a plugin that acts as the caller".to_string();
        }
        slot.via = (!tool.is_empty()).then_some(tool);
        "ok".to_string()
    })
});

host_fn!(hearth_suggest(data: Ctx; body: String) -> String {
    with_ctx(&data, |c| {
        if !c.may("suggest") {
            return "error: needs the suggest permission".into();
        }
        let n: crate::suggestions::NewSuggestion = match serde_json::from_str(&body) {
            Ok(n) => n,
            Err(e) => return format!("error: not a suggestion: {e}"),
        };
        let who = c.who();
        if matches!(who, Who::Nobody | Who::Guest) {
            return "error: log in to make suggestions".into();
        }
        let source = crate::activity::name_of(&who);
        match crate::suggestions::file(&c.lib, &c.events, &who, &source, &n) {
            Ok(sug) => json!(sug).to_string(),
            Err(e) => format!("error: {e}"),
        }
    })
});
