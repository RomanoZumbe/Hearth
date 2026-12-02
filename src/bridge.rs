//! Bridges: machines running `hearth-bridge` that offer their sound cards and audio (system
//! sound, line in, microphones) to this server.
//!
//! A bridge keeps one control connection (Hello `kind: "bridge"`): time sync, its device list
//! ([`proto::Devices`]), the configuration from the server ([`proto::BridgeConfig`]) and input
//! audio. Each enabled card plays over a connection of its own (Hello with `parent`/`device`),
//! which runs through the normal endpoint code, so a bridge card has every feature of an
//! endpoint output. The server decides what a bridge offers: which cards and inputs are on,
//! their names and the cards' audio format, stored in the `bridges` table. New cards are on,
//! new system sound is on, new audio inputs are off until switched on (privacy).
//!
//! Ids: bridge key = the bridge's id reduced to `[A-Za-z0-9._-]`; card outputs are
//! `br:<key>:<device>`, inputs are live inputs `bi:<key>:<device>`. "server" is reserved for
//! this server's own devices in the listing.

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::Ordering;
use std::sync::{Arc, OnceLock};

use anyhow::{Result, anyhow, bail};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::capture::{self, Backend, LoopRule, Source, SourceKind};
use crate::events::{Event, EventTx};
use crate::output::net::{EndpointConn, Outgoing};
use crate::proto::{self, Msg, SampleFormat};
use crate::settings::Settings;
use crate::zone::ZoneManager;

/// Id under which this server's own cards and inputs are listed.
pub const THIS_SERVER: &str = "server";

/// What the user chose for a bridge (persisted as JSON per bridge).
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
struct Saved {
    /// Custom name; `None`: the name the bridge reports.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    name: Option<String>,
    /// Last name the bridge reported, host and version (shown while it's offline).
    #[serde(default)]
    reported_name: String,
    #[serde(default)]
    address: String,
    #[serde(default)]
    version: String,
    /// CPU architecture it reported (for updates).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    arch: String,
    /// Last connection (ms since the epoch).
    #[serde(default)]
    last_seen: i64,
    #[serde(default)]
    outputs: BTreeMap<String, DevSaved>,
    #[serde(default)]
    inputs: BTreeMap<String, DevSaved>,
    /// Its screen (bridges with the `display` feature).
    #[serde(default, skip_serializing_if = "DisplaySaved::is_default")]
    display: DisplaySaved,
    /// Its buttons, knob and remote are ignored (`Some(false)`); on by default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    controls: Option<bool>,
}

/// What the user chose for a bridge's screen; `None` everywhere: the defaults.
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
struct DisplaySaved {
    /// Off: the screen stays dark.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    on: Option<bool>,
    /// The output whose zone it shows; `None`: its own first card that is on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    output: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    rotate: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    brightness: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    sleep_minutes: Option<u32>,
    /// The screen looks like an appliance (on unless switched off): the VU view fills it,
    /// edge to edge, without buttons.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    appliance: Option<bool>,
    /// The view this screen always shows ("cover": Now Playing, "vu": the VU meter); `None`:
    /// the one chosen in the appearance profile, like other devices.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    view: Option<String>,
}

impl DisplaySaved {
    fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
struct DevSaved {
    /// `None`: the default (cards and system sound on, audio inputs off).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    name: Option<String>,
    /// Cards: audio format ("f32", "s24", "s16", "flac").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    format: Option<String>,
    /// The device's own name, last seen.
    #[serde(default)]
    device_name: String,
}

/// A connected bridge.
struct Online {
    conn: Arc<EndpointConn>,
    since: i64,
    same_machine: bool,
    devices: proto::Devices,
    /// Sound-card connections by device id.
    cards: HashMap<String, Arc<EndpointConn>>,
    /// Mixer levels the bridge reported, by card.
    levels: HashMap<String, (u32, bool)>,
    /// The bridge has a screen (Hello `kiosk`), and what it was last told to show.
    kiosk: bool,
    kiosk_sent: Option<proto::Kiosk>,
    /// What else the machine can do (Hello `features`: display, brightness, power).
    features: Vec<String>,
    /// Last [`Msg::Activity`] sent: whether the zone its screen shows is playing.
    activity_sent: Option<bool>,
    /// How the last update went (reported by the bridge), while connected.
    update_status: Option<proto::UpdateStatus>,
    /// The last button, knob or remote action and when (ms), while connected.
    last_control: Option<(String, i64)>,
}

impl Online {
    fn has(&self, feature: &str) -> bool {
        self.features.iter().any(|f| f == feature)
    }
}

/// The web port and whether an access key is needed, for kiosk pages (set at startup).
static WEB: OnceLock<(u16, bool)> = OnceLock::new();

pub fn set_web(http_port: u16, access_key: bool) {
    let _ = WEB.set((http_port, access_key));
}

const KIOSK_TOKENS: &str = "kiosk_tokens";

/// Kiosk tokens by bridge: each bridge's screen logs in with its own token, never the key.
fn kiosk_tokens() -> &'static Mutex<Option<BTreeMap<String, String>>> {
    static T: OnceLock<Mutex<Option<BTreeMap<String, String>>>> = OnceLock::new();
    T.get_or_init(|| Mutex::new(None))
}

fn kiosk_token(settings: &Settings, key: &str) -> String {
    let mut g = kiosk_tokens().lock();
    let map = g.get_or_insert_with(|| settings.kv(KIOSK_TOKENS).and_then(|j| serde_json::from_str(&j).ok()).unwrap_or_default());
    if let Some(t) = map.get(key) {
        return t.clone();
    }
    let t = crate::auth::random_token();
    map.insert(key.to_string(), t.clone());
    let _ = settings.set_kv(KIOSK_TOKENS, &serde_json::to_string(&*map).unwrap_or_default());
    t
}

/// Whether `token` is a bridge's kiosk token (accepted like the access key).
pub fn kiosk_token_valid(token: &str) -> bool {
    let mut g = kiosk_tokens().lock();
    if g.is_none() {
        let loaded = registry().lock().as_ref().and_then(|r| r.settings.kv(KIOSK_TOKENS)).and_then(|j| serde_json::from_str(&j).ok());
        *g = Some(loaded.unwrap_or_default());
    }
    g.as_ref().is_some_and(|m| m.values().any(|t| crate::auth::same(t, token)))
}

fn drop_kiosk_token(settings: &Settings, key: &str) {
    let mut g = kiosk_tokens().lock();
    if let Some(map) = g.as_mut() {
        if map.remove(key).is_some() {
            let _ = settings.set_kv(KIOSK_TOKENS, &serde_json::to_string(&*map).unwrap_or_default());
        }
    } else if let Some(mut map) = settings.kv(KIOSK_TOKENS).and_then(|j| serde_json::from_str::<BTreeMap<String, String>>(&j).ok()) {
        if map.remove(key).is_some() {
            let _ = settings.set_kv(KIOSK_TOKENS, &serde_json::to_string(&map).unwrap_or_default());
        }
    }
}

/// The output whose zone a bridge's screen shows (and its buttons control): the one chosen in
/// the settings, else its first card that is switched on, else, for a bridge without cards on
/// this server's machine (the Pi image's server role: screen and buttons only), this server's
/// first sound card.
fn shown_output(r: &Registry, key: &str) -> Option<String> {
    if let Some(o) = r.saved.get(key).and_then(|s| s.display.output.clone()) {
        return Some(o);
    }
    let cfg = config_for(r, key);
    if let Some(o) = cfg.outputs.iter().find(|(_, c)| c.enabled).map(|(dev, _)| output_id(key, dev)) {
        return Some(o);
    }
    let on = r.online.get(key)?;
    if !on.same_machine || !on.devices.outputs.is_empty() {
        return None;
    }
    let zones = ZONES.get()?;
    let mut local: Vec<_> = zones.output_entries().into_iter().filter(|e| e.info.kind == crate::output::OutputKind::Local && e.enabled).map(|e| e.info.id).collect();
    local.sort();
    local.into_iter().next()
}

/// The zones, for [`shown_output`] (set by [`watch_activity`]).
static ZONES: OnceLock<Arc<ZoneManager>> = OnceLock::new();

/// What a bridge's screen shows: the zone of [`shown_output`].
fn kiosk_for(r: &Registry, key: &str) -> Option<proto::Kiosk> {
    let &(http_port, auth) = WEB.get()?;
    let card = shown_output(r, key);
    let mut q = vec!["kiosk=1".to_string()];
    if let Some(c) = card {
        q.push(format!("output={}", url_encode(&c)));
    }
    // which screen this is: the page reads its view and look from the bridge list and follows
    // changes live (they would otherwise change the address and restart the browser)
    q.push(format!("screen={}", url_encode(key)));
    if auth || crate::auth::login_required(&r.settings) {
        q.push(format!("token={}", kiosk_token(&r.settings, key)));
    }
    Some(proto::Kiosk { http_port, path: format!("/?{}#/now", q.join("&")) })
}

fn url_encode(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

struct Registry {
    settings: Arc<Settings>,
    events: EventTx,
    saved: BTreeMap<String, Saved>,
    online: HashMap<String, Online>,
}

fn registry() -> &'static Mutex<Option<Registry>> {
    static R: OnceLock<Mutex<Option<Registry>>> = OnceLock::new();
    R.get_or_init(|| Mutex::new(None))
}

/// Load the bridges the server has seen before.
pub fn init(settings: Arc<Settings>, events: EventTx) {
    let saved = settings.bridges().into_iter().filter_map(|(id, j)| Some((id, serde_json::from_str(&j).ok()?))).collect();
    *registry().lock() = Some(Registry { settings, events, saved, online: HashMap::new() });
}

fn with<T>(f: impl FnOnce(&mut Registry) -> Result<T>) -> Result<T> {
    let mut g = registry().lock();
    f(g.as_mut().ok_or_else(|| anyhow!("bridges are not available"))?)
}

fn notify(r: &Registry) {
    let _ = r.events.send(Event::BridgesChanged);
}

fn persist(r: &Registry, key: &str) {
    if let Some(s) = r.saved.get(key) {
        if let Err(e) = r.settings.put_bridge(key, &serde_json::to_string(s).unwrap_or_default()) {
            tracing::warn!("saving bridge {key}: {e:#}");
        }
    }
}

/// The bridge id as used in output and input ids.
pub fn key_of(id: &str) -> Result<String> {
    let k: String = id.chars().filter(|c| c.is_ascii_alphanumeric() || "._-".contains(*c)).take(64).collect();
    if k.is_empty() || k == THIS_SERVER {
        bail!("bad bridge id {id:?}");
    }
    Ok(k)
}

pub fn output_id(key: &str, dev: &str) -> String {
    format!("br:{key}:{}", crate::endpoint::url_safe(dev))
}

pub fn source_id(key: &str, dev: &str) -> String {
    format!("bi:{key}:{}", crate::endpoint::url_safe(dev))
}

fn display_name(s: &Saved) -> String {
    s.name.clone().unwrap_or_else(|| s.reported_name.clone())
}

fn output_enabled(d: Option<&DevSaved>) -> bool {
    d.and_then(|d| d.enabled).unwrap_or(true)
}

fn input_enabled(d: Option<&DevSaved>, kind: &str) -> bool {
    d.and_then(|d| d.enabled).unwrap_or(kind == "system")
}

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

/// This machine's id, to notice a bridge running next to the server.
fn machine_id() -> Option<String> {
    hearth_core::platform::current().system.machine_id()
}

/// The configuration a bridge should follow now.
fn config_for(r: &Registry, key: &str) -> proto::BridgeConfig {
    let saved = r.saved.get(key).cloned().unwrap_or_default();
    let mut cfg = proto::BridgeConfig::default();
    if let Some(on) = r.online.get(key) {
        for o in &on.devices.outputs {
            let d = saved.outputs.get(&o.dev);
            cfg.outputs.insert(
                o.dev.clone(),
                proto::OutputConfig { enabled: output_enabled(d), format: d.and_then(|d| d.format.clone()), device_volume: use_device_volume(r, key, o), exclusive: use_exclusive(r, key, o) },
            );
        }
        for i in &on.devices.inputs {
            cfg.inputs.insert(i.dev.clone(), proto::InputConfig { enabled: input_enabled(saved.inputs.get(&i.dev), &i.kind) });
        }
        if on.has("display") {
            let d = &saved.display;
            cfg.display =
                Some(proto::DisplayConfig { on: d.on.unwrap_or(true), rotate: d.rotate, brightness: d.brightness.filter(|_| on.has("brightness")), sleep_minutes: d.sleep_minutes.unwrap_or(0) });
        }
    }
    cfg
}

/// Whether a card is opened exclusively: it can be, and that was chosen.
fn use_exclusive(r: &Registry, key: &str, o: &proto::OutputDevice) -> bool {
    o.exclusive && r.settings.output_exclusive(&output_id(key, &o.dev))
}

/// Whether a card's own volume control is used for Hearth's volume: it has one, and it isn't
/// switched off (stored per output id, like for this server's cards).
fn use_device_volume(r: &Registry, key: &str, o: &proto::OutputDevice) -> bool {
    o.volume_control.is_some() && r.settings.output_device_volume(&output_id(key, &o.dev)) != Some(false)
}

/// Let an output's volume move its bridge card's mixer (through the bridge's control
/// connection), starting from the level the bridge reported.
fn attach(o: &crate::output::Output, conn: &Arc<EndpointConn>, dev: &str, level: Option<(u32, bool)>) {
    let (conn, dev) = (conn.clone(), dev.to_string());
    let (v, m) = level.unwrap_or((o.volume(), o.muted()));
    o.attach_volume(
        Box::new(move |volume, muted| {
            let _ = conn.send(Msg::Volume(proto::Volume { dev: dev.clone(), volume, muted }));
        }),
        v,
        m,
    );
}

fn push_config(r: &mut Registry, key: &str) {
    if let Some(on) = r.online.get(key) {
        let _ = on.conn.send(Msg::BridgeConfig(config_for(r, key)));
    }
    // A bridge with a screen: what it shows follows its cards.
    let kiosk = r.online.get(key).filter(|o| o.kiosk).and_then(|_| kiosk_for(r, key));
    if let (Some(k), Some(on)) = (kiosk, r.online.get_mut(key)) {
        if on.kiosk_sent.as_ref() != Some(&k) {
            let _ = on.conn.send(Msg::Kiosk(k.clone()));
            on.kiosk_sent = Some(k);
        }
    }
}

/// Close a card's connection (it was switched off, renamed or its format changed); the bridge
/// opens it again if the card is still on.
fn drop_card(on: &mut Online, dev: &str) {
    if let Some(c) = on.cards.remove(dev) {
        c.alive.store(false, Ordering::Relaxed);
        let _ = c.tx.try_send(Outgoing::Msg(Msg::Ping));
    }
}

/// Register exactly the bridge's inputs that are present and on, as live inputs.
fn sync_sources(r: &Registry, key: &str) {
    let prefix = format!("bi:{key}:");
    let mut wanted: Vec<Arc<Source>> = Vec::new();
    if let Some(on) = r.online.get(key) {
        let saved = r.saved.get(key).cloned().unwrap_or_default();
        let bridge_name = display_name(&saved);
        for i in &on.devices.inputs {
            let d = saved.inputs.get(&i.dev);
            if !input_enabled(d, &i.kind) {
                continue;
            }
            let system = i.kind == "system";
            let name = d.and_then(|d| d.name.clone()).unwrap_or_else(|| if system { format!("{bridge_name} system audio") } else { i.name.clone() });
            wanted.push(Source::with_format(
                source_id(key, &i.dev),
                name,
                bridge_name.clone(),
                if system { SourceKind::System } else { SourceKind::Input },
                crate::audio::Format { rate: i.rate, channels: i.channels },
                i.bits,
                if system { LoopRule::Bridge(key.to_string()) } else { LoopRule::None },
                Box::new(BridgeInput { conn: on.conn.clone(), dev: i.dev.clone(), rate: i.rate, channels: i.channels, system }),
            ));
        }
    }
    for old in capture::list().into_iter().filter(|s| s.id.starts_with(&prefix)) {
        let keep = wanted.iter().any(|w| w.id == old.id && w.name == old.name && w.device == old.device && w.format.rate == old.rate && w.format.channels == old.channels);
        if !keep {
            capture::unregister(&old.id);
        }
    }
    for w in wanted {
        if capture::get(&w.id).is_none() {
            capture::register(w);
        }
    }
}

/// Asks a bridge to start/stop sending one input.
struct BridgeInput {
    conn: Arc<EndpointConn>,
    dev: String,
    rate: u32,
    channels: u16,
    system: bool,
}

impl Backend for BridgeInput {
    fn start(&self, _src: Arc<Source>) -> Result<()> {
        // Audio inputs travel as lossless FLAC (24-bit); system sound is 16-bit to begin with.
        let format = if self.system { "s16" } else { "flac" };
        self.conn
            .send(Msg::InputStart(proto::InputStart { dev: self.dev.clone(), rate: self.rate, channels: self.channels, format: format.into() }))
            .map_err(|e| anyhow!("bridge {} unreachable: {e}", self.conn.name))
    }
    fn stop(&self) {
        let _ = self.conn.send(Msg::InputStop { dev: self.dev.clone() });
    }
}

/// Run a bridge's control connection after its Hello, until it closes.
pub fn serve(hello: proto::Hello, conn: Arc<EndpointConn>, zones: &ZoneManager, server_name: &str, peer: &str, mut next: impl FnMut() -> Result<Msg>) -> Result<()> {
    let key = key_of(&hello.id)?;
    let same_machine = hello.host.is_some() && hello.host == machine_id();
    with(|r| {
        if let Some(mut old) = r.online.remove(&key) {
            tracing::info!("bridge {key} reconnected; closing its old connection");
            old.conn.alive.store(false, Ordering::Relaxed);
            let _ = old.conn.tx.try_send(Outgoing::Msg(Msg::Ping));
            let devs: Vec<String> = old.cards.keys().cloned().collect();
            for d in devs {
                drop_card(&mut old, &d);
            }
        }
        let s = r.saved.entry(key.clone()).or_default();
        s.reported_name = hello.name.clone();
        s.address = peer.split(':').next().unwrap_or(peer).to_string();
        s.version = hello.version.clone();
        s.arch = hello.arch.clone().filter(|a| valid_arch(a)).unwrap_or_default();
        s.last_seen = now_ms();
        r.online.insert(
            key.clone(),
            Online {
                conn: conn.clone(),
                since: now_ms(),
                same_machine,
                devices: Default::default(),
                cards: HashMap::new(),
                levels: HashMap::new(),
                kiosk: hello.kiosk,
                kiosk_sent: None,
                features: hello.features.iter().take(16).map(|f| f.chars().take(32).collect()).collect(),
                activity_sent: None,
                update_status: None,
                last_control: None,
            },
        );
        persist(r, &key);
        notify(r);
        Ok(())
    })?;
    tracing::info!("bridge connected: {} ({key}) from {peer}{}", hello.name, if same_machine { ", on this server's machine" } else { "" });
    conn.send(Msg::Welcome { server: server_name.to_string() })?;
    if hello.features.iter().any(|f| f == "serial") {
        crate::serial::bridge_online(&key);
    }

    let ours = |r: &Registry| r.online.get(&key).is_some_and(|o| Arc::ptr_eq(&o.conn, &conn));
    let result = (|| -> Result<()> {
        loop {
            let msg = next()?;
            if !conn.alive.load(Ordering::Relaxed) {
                return Ok(());
            }
            match msg {
                Msg::TimeReq { t1 } => {
                    let _ = conn.tx.try_send(Outgoing::TimeResp { t1, t2: crate::clock::now_ns() });
                }
                Msg::Ping | Msg::Status(_) => {}
                Msg::Devices(d) => with(|r| {
                    if !ours(r) {
                        return Ok(());
                    }
                    let d = sanitize(d);
                    tracing::info!("bridge {key}: {} card(s), {} input(s)", d.outputs.len(), d.inputs.len());
                    let s = r.saved.entry(key.clone()).or_default();
                    for o in &d.outputs {
                        s.outputs.entry(o.dev.clone()).or_default().device_name = o.name.clone();
                    }
                    for i in &d.inputs {
                        s.inputs.entry(i.dev.clone()).or_default().device_name = i.name.clone();
                    }
                    let on = r.online.get_mut(&key).expect("ours");
                    // Cards that went away lose their connection.
                    let gone: Vec<String> = on.cards.keys().filter(|c| !d.outputs.iter().any(|o| &o.dev == *c)).cloned().collect();
                    for g in gone {
                        drop_card(on, &g);
                    }
                    on.devices = d;
                    persist(r, &key);
                    push_config(r, &key);
                    sync_sources(r, &key);
                    notify(r);
                    Ok(())
                })?,
                Msg::InputData { index, format, captured_at, data } => {
                    let dev = with(|r| Ok(r.online.get(&key).filter(|_| ours(r)).and_then(|o| o.devices.inputs.get(index as usize)).map(|i| i.dev.clone())))?;
                    let Some(dev) = dev else { continue };
                    let Some(src) = capture::get(&source_id(&key, &dev)) else { continue };
                    let Some(samples) = format.decode(&data) else {
                        tracing::debug!("bridge {key}: undecodable input data");
                        continue;
                    };
                    // The bridge stamps capture times on our clock; trust them only if sane.
                    let now = crate::clock::now_ns();
                    let at = if (captured_at - now).abs() < 5_000_000_000 { captured_at } else { now };
                    src.publish_at(at, &samples);
                }
                Msg::Volume(v) => {
                    // The card's level (first report, or changed on the bridge machine).
                    let known = with(|r| {
                        Ok(match r.online.get_mut(&key).filter(|o| Arc::ptr_eq(&o.conn, &conn)) {
                            Some(on) if on.devices.outputs.iter().any(|o| o.dev == v.dev) => {
                                on.levels.insert(v.dev.clone(), (v.volume.min(100), v.muted));
                                true
                            }
                            _ => false,
                        })
                    })?;
                    let oid = output_id(&key, &v.dev);
                    if let Some(o) = zones.output(&oid).filter(|o| known && o.has_device_volume()) {
                        o.note_device_level(v.volume.min(100), v.muted);
                        crate::output::volume_changed(&oid);
                    }
                }
                Msg::InputMeta(m) => {
                    // what plays on one of its inputs (the desktop's media player)
                    let known = with(|r| Ok(r.online.get(&key).filter(|_| ours(r)).is_some_and(|o| o.devices.inputs.iter().any(|i| i.dev == m.dev))))?;
                    if known {
                        crate::recognize::set(&source_id(&key, &m.dev), m);
                    }
                }
                Msg::Control(c) => {
                    // Its buttons, knob and remote act on the bridge's zone (the one its screen shows).
                    let target = with(|r| {
                        if !ours(r) {
                            return Ok(None);
                        }
                        let on = r.saved.get(&key).and_then(|s| s.controls) != Some(false);
                        if let Some(o) = r.online.get_mut(&key) {
                            o.last_control = Some((describe_control(&c), now_ms()));
                        }
                        notify(r);
                        Ok(if on { shown_output(r, &key) } else { None })
                    })?;
                    match target.and_then(|o| zones.zone_of_output(&o)) {
                        Some(z) => control_zone(zones, &z, &c),
                        None => tracing::debug!("bridge {key}: {} ignored (controls off or no zone)", describe_control(&c)),
                    }
                }
                Msg::UpdateStatus(mut st) => with(|r| {
                    st.version = st.version.chars().take(64).collect();
                    st.message = st.message.chars().take(300).collect();
                    tracing::info!("bridge {key}: update to {}: {}{}", st.version, st.state, if st.message.is_empty() { String::new() } else { format!(" ({})", st.message) });
                    if let Some(on) = r.online.get_mut(&key).filter(|o| Arc::ptr_eq(&o.conn, &conn)) {
                        on.update_status = Some(st);
                        notify(r);
                    }
                    Ok(())
                })?,
                Msg::CdDrives(d) => {
                    if with(|r| Ok(ours(r)))? {
                        crate::ripper::bridge_drives(&key, &hello.name, d.drives, d.tools_missing);
                    }
                }
                m @ (Msg::CdEvent(_) | Msg::CdAudio { .. }) => crate::ripper::from_bridge(&key, m),
                // USB serial devices for plugins (crate::serial; the bridge only passes them through)
                Msg::SerialDevices(d) => {
                    if with(|r| Ok(ours(r)))? {
                        crate::serial::bridge_devices(&key, d);
                    }
                }
                Msg::SerialEvent(e) => crate::serial::bridge_event(&key, e),
                Msg::SerialData { handle, data } => crate::serial::bridge_data(&key, handle, data),
                other => tracing::debug!("bridge {key}: unexpected {other:?}"),
            }
        }
    })();

    conn.alive.store(false, Ordering::Relaxed);
    if with(|r| Ok(ours(r))).unwrap_or(false) {
        crate::serial::bridge_gone(&key);
    }
    let _ = with(|r| {
        if ours(r) {
            crate::recognize::clear_prefix(&format!("bi:{key}:"));
            crate::ripper::bridge_gone(&key);
            let mut on = r.online.remove(&key).expect("ours");
            let devs: Vec<String> = on.cards.keys().cloned().collect();
            for d in devs {
                drop_card(&mut on, &d);
            }
            sync_sources(r, &key);
            if let Some(s) = r.saved.get_mut(&key) {
                s.last_seen = now_ms();
            }
            persist(r, &key);
            notify(r);
        }
        Ok(())
    });
    tracing::info!("bridge disconnected: {} ({key})", hello.name);
    result
}

/// Keep device lists sane: unique, non-empty ids, plausible formats.
fn sanitize(mut d: proto::Devices) -> proto::Devices {
    let mut seen = std::collections::HashSet::new();
    d.outputs.retain(|o| !o.dev.is_empty() && o.dev.len() <= 200 && seen.insert(format!("o{}", o.dev)));
    d.inputs.retain(|i| {
        !i.dev.is_empty()
            && i.dev.len() <= 200
            && (i.kind == "system" || i.kind == "input")
            && (8000..=384_000).contains(&i.rate)
            && (1..=8).contains(&i.channels)
            && seen.insert(format!("i{}", i.dev))
    });
    for o in &mut d.outputs {
        o.name = o.name.chars().take(100).collect();
    }
    for i in &mut d.inputs {
        i.name = i.name.chars().take(100).collect();
    }
    d
}

/// A bridge card connection that may play: its output id, name and format.
pub struct Card {
    pub key: String,
    pub dev: String,
    pub output_id: String,
    pub name: String,
    pub format: Option<String>,
    /// The card's own volume control, whether to use it, its last reported level, and the
    /// bridge's control connection that carries volume commands.
    pub volume_control: Option<String>,
    pub device_volume: bool,
    pub level: Option<(u32, bool)>,
    pub bridge_conn: Arc<EndpointConn>,
}

impl Card {
    /// Set up a new output for this card: its volume control (if any) and whether it's used.
    pub fn setup_output(&self, o: &crate::output::Output) {
        o.set_volume_control(self.volume_control.clone());
        if self.device_volume {
            // the level as known now: the bridge's report may have come in after the card's Hello
            // was admitted (it arrives on the control connection, the Hello on the card's own)
            let now = with(|r| Ok(r.online.get(&self.key).and_then(|on| on.levels.get(&self.dev).copied()))).ok().flatten();
            attach(o, &self.bridge_conn, &self.dev, now.or(self.level));
        }
    }
}

/// Check a card connection's Hello: its bridge must be connected and the card present and on.
pub fn admit_card(hello: &proto::Hello) -> Result<Card> {
    let key = key_of(hello.parent.as_deref().unwrap_or_default())?;
    let dev = hello.device.clone().ok_or_else(|| anyhow!("card connection without a device"))?;
    with(|r| {
        let on = r.online.get(&key).ok_or_else(|| anyhow!("bridge {key} is not connected"))?;
        let card = on.devices.outputs.iter().find(|o| o.dev == dev).ok_or_else(|| anyhow!("bridge {key} has no card {dev}"))?;
        let saved = r.saved.get(&key).cloned().unwrap_or_default();
        let d = saved.outputs.get(&dev);
        if !output_enabled(d) {
            bail!("card {dev} of bridge {key} is switched off");
        }
        let name = card_name(r, &key, &dev).unwrap_or_else(|| card.name.clone());
        Ok(Card {
            output_id: output_id(&key, &dev),
            name,
            // The server's choice, else what the bridge asks for (its local default).
            format: d.and_then(|d| d.format.clone()).or_else(|| hello.format.clone()),
            volume_control: card.volume_control.clone(),
            device_volume: use_device_volume(r, &key, card),
            level: on.levels.get(&dev).copied(),
            bridge_conn: on.conn.clone(),
            key: key.clone(),
            dev,
        })
    })
}

/// A card's output name: "Bridge · Card", or just the bridge's name when it is the bridge's
/// only card that is switched on and has no name of its own (a Pi with one DAC, its HDMI off).
fn card_name(r: &Registry, key: &str, dev: &str) -> Option<String> {
    let on = r.online.get(key)?;
    let card = on.devices.outputs.iter().find(|o| o.dev == dev)?;
    let saved = r.saved.get(key).cloned().unwrap_or_default();
    let cards_on = on.devices.outputs.iter().filter(|o| output_enabled(saved.outputs.get(&o.dev))).count();
    Some(match saved.outputs.get(dev).and_then(|d| d.name.clone()) {
        None if cards_on <= 1 => display_name(&saved),
        n => format!("{} · {}", display_name(&saved), n.unwrap_or_else(|| card.name.clone())),
    })
}

/// Give the bridge's playing cards their current names (after a rename), without reconnecting.
fn rename_cards(r: &Registry, key: &str, zones: &ZoneManager) {
    let Some(on) = r.online.get(key) else { return };
    for dev in on.cards.keys() {
        if let (Some(o), Some(n)) = (zones.output(&output_id(key, dev)), card_name(r, key, dev)) {
            o.set_device_name(&n);
        }
    }
    zones.names_changed();
}

/// A card connection started playing (remembered so it can be closed on changes).
pub fn card_connected(card: &Card, conn: &Arc<EndpointConn>, output: &crate::output::Output) {
    let level = with(|r| {
        let mut level = None;
        if let Some(on) = r.online.get_mut(&card.key) {
            if let Some(old) = on.cards.insert(card.dev.clone(), conn.clone()) {
                if !Arc::ptr_eq(&old, conn) {
                    old.alive.store(false, Ordering::Relaxed);
                }
            }
            level = on.levels.get(&card.dev).copied();
        }
        notify(r);
        Ok(level)
    })
    .ok()
    .flatten();
    // A level report that came in while the output was being set up (before it was registered)
    // was only stored: apply it now, so the slider shows the card's real level.
    if let Some((v, m)) = level.filter(|_| output.has_device_volume()) {
        if (v, m) != (output.volume(), output.muted()) {
            output.note_device_level(v, m);
            crate::output::volume_changed(&card.output_id);
        }
    }
}

pub fn card_gone(card: &Card, conn: &Arc<EndpointConn>) {
    let _ = with(|r| {
        if let Some(on) = r.online.get_mut(&card.key) {
            if on.cards.get(&card.dev).is_some_and(|c| Arc::ptr_eq(c, conn)) {
                on.cards.remove(&card.dev);
            }
        }
        notify(r);
        Ok(())
    });
}

// ---------- API ----------

/// All bridges (connected or remembered) and this server's own devices.
pub fn list(zones: &ZoneManager, server_name: &str) -> Vec<Value> {
    let mut out = vec![this_server(zones, server_name)];
    let g = registry().lock();
    let Some(r) = g.as_ref() else { return out };
    for (key, s) in &r.saved {
        let on = r.online.get(key);
        let outputs: Vec<Value> = match on {
            Some(on) => on
                .devices
                .outputs
                .iter()
                .map(|o| {
                    let d = s.outputs.get(&o.dev);
                    let oid = output_id(key, &o.dev);
                    json!({
                        "dev": o.dev, "name": d.and_then(|d| d.name.clone()).unwrap_or_else(|| o.name.clone()), "device_name": o.name,
                        "max_rate": o.max_rate, "enabled": output_enabled(d), "format": d.and_then(|d| d.format.clone()).unwrap_or_else(|| "f32".into()),
                        "output_id": oid, "connected": on.cards.contains_key(&o.dev),
                        "volume_control": o.volume_control, "device_volume": use_device_volume(r, key, o),
                        "exclusive_available": o.exclusive, "exclusive": use_exclusive(r, key, o),
                    })
                })
                .collect(),
            None => Vec::new(),
        };
        let inputs: Vec<Value> = match on {
            Some(on) => on
                .devices
                .inputs
                .iter()
                .map(|i| {
                    let d = s.inputs.get(&i.dev);
                    let sid = source_id(key, &i.dev);
                    let src = capture::get(&sid);
                    json!({
                        "dev": i.dev, "name": src.as_ref().map(|s| s.name.clone()).or_else(|| d.and_then(|d| d.name.clone())).unwrap_or_else(|| i.name.clone()),
                        "device_name": i.name, "kind": i.kind, "rate": i.rate, "channels": i.channels, "bits": i.bits,
                        "enabled": input_enabled(d, &i.kind), "active": src.is_some_and(|s| s.info().active), "source_id": sid,
                    })
                })
                .collect(),
            None => Vec::new(),
        };
        out.push(json!({
            "id": key, "name": display_name(s), "reported_name": s.reported_name, "custom_name": s.name.is_some(),
            "this_server": false, "online": on.is_some(), "address": s.address, "version": s.version,
            "connected_since": on.map(|o| o.since), "last_seen": s.last_seen,
            "same_machine": on.is_some_and(|o| o.same_machine),
            "outputs": outputs, "inputs": inputs,
            "features": on.map(|o| o.features.clone()).unwrap_or_default(),
            "arch": s.arch,
            "update": on.filter(|o| o.has("update")).and_then(|_| build_for(&s.arch)).filter(|b| crate::version::offer_update(&b.version, &s.version))
                .map(|b| json!({ "version": b.version, "size": b.size })),
            "controls": json!({
                "enabled": s.controls != Some(false),
                "last": on.and_then(|o| o.last_control.as_ref()).map(|(a, t)| json!({ "action": a, "at": t })),
            }),
            "update_status": on.and_then(|o| o.update_status.as_ref()).map(|u| json!({ "version": u.version, "state": u.state, "message": u.message })),
            "display": json!({
                "on": s.display.on.unwrap_or(true), "output": s.display.output, "shown_output": shown_output(r, key),
                "rotate": s.display.rotate, "brightness": s.display.brightness, "sleep_minutes": s.display.sleep_minutes.unwrap_or(0),
                "appliance": s.display.appliance != Some(false),
                "view": s.display.view,
            }),
        }));
    }
    out
}

fn this_server(zones: &ZoneManager, server_name: &str) -> Value {
    let outputs: Vec<Value> = zones
        .output_entries()
        .into_iter()
        .filter(|e| e.info.kind == crate::output::OutputKind::Local)
        .map(|e| {
            json!({
                "dev": e.info.id.strip_prefix("local:").unwrap_or(&e.info.id), "name": e.info.name, "device_name": e.info.name,
                "enabled": e.enabled, "output_id": e.info.id, "connected": true,
                "volume_control": e.info.volume_control, "device_volume": e.info.device_volume,
                "exclusive_available": e.info.exclusive.is_some(), "exclusive": e.info.exclusive.unwrap_or(false),
            })
        })
        .collect();
    let inputs: Vec<Value> = crate::inputs::entries()
        .into_iter()
        .map(|i| {
            json!({
                "dev": i.device_id, "name": i.name, "device_name": i.device_name, "kind": "input", "rate": i.rate,
                "channels": i.channels, "bits": i.bits, "enabled": i.enabled, "active": i.active, "source_id": i.id,
            })
        })
        .collect();
    json!({ "id": THIS_SERVER, "name": server_name, "this_server": true, "online": true, "outputs": outputs, "inputs": inputs })
}

/// Rename a bridge (empty: the name it reports). Its cards keep playing under the new name.
pub fn rename(zones: &ZoneManager, key: &str, name: &str) -> Result<()> {
    let name = clean_name(name);
    with(|r| {
        let s = r.saved.get_mut(key).ok_or_else(|| anyhow!("no such bridge: {key}"))?;
        s.name = name;
        persist(r, key);
        rename_cards(r, key, zones);
        sync_sources(r, key);
        notify(r);
        Ok(())
    })
}

fn clean_name(name: &str) -> Option<String> {
    let n = name.trim();
    (!n.is_empty()).then(|| n.chars().take(60).collect())
}

/// Changes to one device of a bridge (or of this server, `key` = "server").
#[derive(Debug, Default, Deserialize)]
pub struct DevicePatch {
    pub enabled: Option<bool>,
    /// Empty: the device's own name.
    pub name: Option<String>,
    pub format: Option<String>,
    /// Cards: Hearth's volume moves the card's own volume control (else software volume).
    pub device_volume: Option<bool>,
    /// Cards that can be: opened in exclusive mode (bit-perfect, the card for Hearth alone).
    pub exclusive: Option<bool>,
    /// "output" (a card) or "input". Needed when both have the same id, which ALSA does for
    /// duplex devices such as `alsa:default`; without it a card is meant if there is one.
    pub kind: Option<String>,
}

/// Which of a device id's two possible meanings a patch is for: `true` = the input.
fn wants_input(kind: Option<&str>, has_output: bool, has_input: bool) -> Result<bool> {
    match kind {
        Some("input") => Ok(true),
        Some("output") => Ok(false),
        None => Ok(!has_output && has_input),
        Some(k) => bail!("unknown device kind {k:?} (output or input)"),
    }
}

pub fn set_device(zones: &ZoneManager, key: &str, dev: &str, p: DevicePatch) -> Result<()> {
    if key == THIS_SERVER {
        return set_server_device(zones, dev, p);
    }
    if let Some(f) = &p.format {
        if !["f32", "s24", "s16", "flac"].contains(&f.as_str()) {
            bail!("unknown format {f:?} (f32, s24, s16 or flac)");
        }
    }
    with(|r| {
        let on = r.online.get(key).ok_or_else(|| anyhow!("no such bridge: {key} (it has to be connected to change its devices)"))?;
        let has_output = on.devices.outputs.iter().any(|o| o.dev == dev);
        let has_input = on.devices.inputs.iter().any(|i| i.dev == dev);
        let is_input = wants_input(p.kind.as_deref(), has_output, has_input)?;
        let (is_input, is_output) = (is_input && has_input, !is_input && has_output);
        if !is_output && !is_input {
            bail!("no such device: {dev}");
        }
        if is_input && (p.format.is_some() || p.device_volume.is_some() || p.exclusive.is_some()) {
            bail!("inputs have no format, volume or exclusive setting");
        }
        if let Some(x) = p.exclusive {
            let card = on.devices.outputs.iter().find(|o| o.dev == dev).expect("is_output");
            if x && !card.exclusive {
                bail!("{dev} can't be opened exclusively on that bridge");
            }
            // the bridge reopens the card in the new mode (push_config below)
            r.settings.set_output_exclusive(&output_id(key, dev), x)?;
        }
        if let Some(dv) = p.device_volume {
            let card = on.devices.outputs.iter().find(|o| o.dev == dev).expect("is_output");
            if dv && card.volume_control.is_none() {
                bail!("{dev} has no volume control of its own");
            }
            r.settings.set_output_device_volume(&output_id(key, dev), dv)?;
            // Switch the live output now (no reconnect needed).
            if let Some(o) = zones.output(&output_id(key, dev)) {
                if dv {
                    attach(&o, &on.conn, dev, on.levels.get(dev).copied());
                } else {
                    o.detach_volume();
                }
                crate::output::volume_changed(&o.id);
            }
        }
        let s = r.saved.get_mut(key).expect("online bridges are saved");
        let d = if is_output { s.outputs.entry(dev.to_string()).or_default() } else { s.inputs.entry(dev.to_string()).or_default() };
        if let Some(e) = p.enabled {
            d.enabled = Some(e);
        }
        if let Some(n) = &p.name {
            d.name = clean_name(n);
        }
        let format = p.format.clone();
        if let Some(f) = p.format {
            d.format = (f != "f32").then_some(f);
        }
        persist(r, key);
        if is_output {
            if p.enabled == Some(false) {
                // Off: its output goes away (the bridge closes the card too).
                drop_card(r.online.get_mut(key).expect("online"), dev);
            }
            // A rename, or a card switched on or off (a bridge with one card on is named
            // by the bridge alone): the playing cards get their names now.
            if p.name.is_some() || p.enabled.is_some() {
                rename_cards(r, key, zones);
            }
            // A new format applies to the playing card at once (endpoints decode every format).
            if let (Some(f), Some(c)) = (format, r.online.get(key).and_then(|o| o.cards.get(dev))) {
                *c.format.lock() = SampleFormat::parse(Some(&f));
            }
        }
        push_config(r, key);
        sync_sources(r, key);
        notify(r);
        Ok(())
    })
}

fn set_server_device(zones: &ZoneManager, dev: &str, p: DevicePatch) -> Result<()> {
    if p.format.is_some() {
        bail!("this server's devices have no format setting");
    }
    let oid = crate::output::local::output_id(dev);
    let output = zones.output(&oid);
    let input = crate::inputs::entries().into_iter().find(|i| i.device_id == dev);
    if wants_input(p.kind.as_deref(), output.is_some(), input.is_some())? {
        let i = input.ok_or_else(|| anyhow!("no such device: {dev}"))?;
        if p.device_volume.is_some() || p.exclusive.is_some() {
            bail!("inputs have no volume or exclusive setting");
        }
        if let Some(e) = p.enabled {
            crate::inputs::set_enabled(&i.id, e)?;
        }
        if let Some(n) = &p.name {
            crate::inputs::set_name(&i.id, Some(n))?;
        }
    } else {
        let o = output.ok_or_else(|| anyhow!("no such device: {dev}"))?;
        if let Some(dv) = p.device_volume {
            if dv && o.volume_control().is_none() {
                bail!("{dev} has no volume control of its own");
            }
            zones.settings().set_output_device_volume(&oid, dv)?;
            crate::output::local::setup_volume(&o, dv);
            crate::output::volume_changed(&oid);
        }
        if let Some(x) = p.exclusive {
            if x && o.exclusive().is_none() {
                bail!("{dev} can't be opened exclusively here");
            }
            zones.settings().set_output_exclusive(&oid, x)?;
            crate::output::local::setup_exclusive(&o, x);
            // the zone opens the card again, in the new mode
            zones.reopen_output(&oid);
        }
        if let Some(n) = &p.name {
            zones.rename_output(&oid, n)?;
        }
        if let Some(e) = p.enabled {
            zones.set_enabled(&oid, e)?;
        }
    }
    with(|r| {
        notify(r);
        Ok(())
    })
}

/// Changes to a bridge's screen. Every field is optional; `null` puts one back to its default
/// (output: its own first card; rotate: as set on the machine; brightness: left alone).
#[derive(Debug, Default, Deserialize)]
pub struct DisplayPatch {
    pub on: Option<bool>,
    #[serde(default, deserialize_with = "present")]
    pub output: Option<Option<String>>,
    #[serde(default, deserialize_with = "present")]
    pub rotate: Option<Option<u16>>,
    #[serde(default, deserialize_with = "present")]
    pub brightness: Option<Option<u8>>,
    pub sleep_minutes: Option<u32>,
    /// The appliance look of the screen's VU view (on by default).
    pub appliance: Option<bool>,
    /// The view the screen always shows: "cover" or "vu"; `null`: the profile's.
    #[serde(default, deserialize_with = "present")]
    pub view: Option<Option<String>>,
}

/// A field that is there, even as `null` (`Some(None)`), versus one left out (`None`).
fn present<'de, D: serde::Deserializer<'de>, T: Deserialize<'de>>(d: D) -> Result<Option<Option<T>>, D::Error> {
    Option::<T>::deserialize(d).map(Some)
}

pub fn set_display(key: &str, p: DisplayPatch) -> Result<()> {
    if let Some(Some(r)) = p.rotate {
        if ![0, 90, 180, 270].contains(&r) {
            bail!("rotate must be 0, 90, 180 or 270");
        }
    }
    if let Some(Some(b)) = p.brightness {
        if b > 100 {
            bail!("brightness is 0–100");
        }
    }
    if let Some(Some(v)) = &p.view {
        if v != "cover" && v != "vu" {
            bail!("view: cover (Now Playing) or vu (the VU meter), or null for the profile's");
        }
    }
    if p.sleep_minutes.is_some_and(|m| m > 24 * 60) {
        bail!("sleep_minutes is at most a day (1440)");
    }
    if let Some(Some(o)) = &p.output {
        if o.is_empty() || o.len() > 300 {
            bail!("bad output id");
        }
    }
    with(|r| {
        let s = r.saved.get_mut(key).ok_or_else(|| anyhow!("no such bridge: {key}"))?;
        let d = &mut s.display;
        if let Some(on) = p.on {
            d.on = (!on).then_some(false);
        }
        if let Some(o) = p.output {
            d.output = o;
        }
        if let Some(rot) = p.rotate {
            d.rotate = rot;
        }
        if let Some(b) = p.brightness {
            d.brightness = b;
        }
        if let Some(m) = p.sleep_minutes {
            d.sleep_minutes = (m > 0).then_some(m);
        }
        if let Some(a) = p.appliance {
            d.appliance = (!a).then_some(false);
        }
        if let Some(v) = p.view {
            d.view = v;
        }
        persist(r, key);
        push_config(r, key);
        // A different zone on the screen may be playing or not.
        if let Some(on) = r.online.get_mut(key) {
            on.activity_sent = None;
        }
        notify(r);
        Ok(())
    })
}

/// Tell a bridge's CD drive what to do (read its TOC, a track, cancel, eject).
pub fn cd_command(key: &str, cmd: proto::CdCommand) -> Result<()> {
    with(|r| {
        let on = r.online.get(key).ok_or_else(|| anyhow!("the bridge isn't connected"))?;
        on.conn.send(Msg::CdCommand(cmd)).map_err(|e| anyhow!("the bridge is unreachable: {e}"))?;
        Ok(())
    })
}

/// Restart (`reboot`) or shut down (`poweroff`) a connected bridge's machine.
pub fn power(key: &str, action: &str) -> Result<()> {
    if action != "reboot" && action != "poweroff" {
        bail!("unknown action {action:?} (reboot or poweroff)");
    }
    with(|r| {
        let on = r.online.get(key).ok_or_else(|| anyhow!("bridge {key} is not connected"))?;
        if !on.has("power") {
            bail!("bridge {key} can't be restarted or shut down from here");
        }
        tracing::info!("bridge {key}: {action}");
        on.conn.send(Msg::Power(proto::Power { action: action.into() })).map_err(|e| anyhow!("bridge {key} unreachable: {e}"))?;
        Ok(())
    })
}

/// Keep bridges' screens informed whether the zone they show is playing (they wake up when
/// it starts). Runs on its own thread, following zone and bridge changes.
pub fn watch_activity(zones: Arc<ZoneManager>, mut rx: tokio::sync::broadcast::Receiver<Event>) {
    let _ = ZONES.set(zones.clone());
    let _ = std::thread::Builder::new().name("bridge-activity".into()).spawn(move || {
        loop {
            match rx.blocking_recv() {
                Ok(Event::OutputsChanged) => {
                    // A screen showing this server's own card follows when its cards change.
                    let _ = with(|r| {
                        let keys: Vec<String> = r.online.iter().filter(|(_, o)| o.kiosk && o.same_machine && o.devices.outputs.is_empty()).map(|(k, _)| k.clone()).collect();
                        for k in keys {
                            push_config(r, &k);
                        }
                        Ok(())
                    });
                    update_activity(&zones)
                }
                Ok(Event::ZoneChanged { .. } | Event::ZoneRemoved { .. } | Event::BridgesChanged) => update_activity(&zones),
                Ok(_) => {}
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => update_activity(&zones),
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
            }
        }
    });
}

fn update_activity(zones: &ZoneManager) {
    let snaps = zones.snapshots();
    let _ = with(|r| {
        let keys: Vec<String> = r.online.iter().filter(|(_, o)| o.has("display")).map(|(k, _)| k.clone()).collect();
        for key in keys {
            let shown = shown_output(r, &key);
            let playing = shown.and_then(|o| snaps.iter().find(|z| z.outputs.iter().any(|x| x.id == o))).is_some_and(|z| z.state == crate::zone::PlayState::Playing);
            let on = r.online.get_mut(&key).expect("listed");
            if on.activity_sent != Some(playing) {
                let _ = on.conn.send(Msg::Activity(proto::Activity { playing }));
                on.activity_sent = Some(playing);
            }
        }
        Ok(())
    });
}

// ---------- buttons, knob, remote ----------

/// Volume change per knob step or key press, in percent.
const VOLUME_STEP: i32 = 2;

fn describe_control(c: &proto::Control) -> String {
    match c.action.as_str() {
        "volume" => format!("volume {:+}", c.steps.clamp(-50, 50) * VOLUME_STEP),
        a => a.chars().take(20).collect(),
    }
}

/// Apply a bridge's button, knob or remote action to a zone.
fn control_zone(zones: &ZoneManager, zone: &str, c: &proto::Control) {
    use crate::zone::Cmd;
    let cmd = match c.action.as_str() {
        "play_pause" => Some(Cmd::PlayPause),
        "play" => Some(Cmd::Play),
        "pause" => Some(Cmd::Pause),
        "stop" => Some(Cmd::Stop),
        "next" => Some(Cmd::Next),
        "previous" => Some(Cmd::Previous),
        "volume" | "mute" => {
            let outputs: Vec<_> = zones.snapshot(zone).map(|z| z.outputs).unwrap_or_default().iter().filter_map(|o| zones.output(&o.id)).collect();
            if c.action == "volume" {
                let delta = c.steps.clamp(-50, 50) * VOLUME_STEP;
                for o in &outputs {
                    o.set_volume((o.volume() as i32 + delta).clamp(0, 100) as u32);
                }
            } else {
                let mute = !outputs.iter().all(|o| o.muted());
                for o in &outputs {
                    o.set_muted(mute);
                }
            }
            Some(Cmd::Refresh)
        }
        other => {
            tracing::debug!("unknown control {other:?}");
            None
        }
    };
    if let Some(cmd) = cmd {
        let _ = zones.send(zone, cmd);
    }
}

/// Use or ignore a bridge's buttons, knob and remote.
pub fn set_controls(key: &str, enabled: bool) -> Result<()> {
    with(|r| {
        let s = r.saved.get_mut(key).ok_or_else(|| anyhow!("no such bridge: {key}"))?;
        s.controls = (!enabled).then_some(false);
        persist(r, key);
        notify(r);
        Ok(())
    })
}

// ---------- updates ----------

static BUILDS_DIR: OnceLock<std::path::PathBuf> = OnceLock::new();

pub fn set_builds_dir(dir: std::path::PathBuf) {
    let _ = BUILDS_DIR.set(dir);
}

/// The folder bridge builds are offered from (`bridge_builds`), once set.
pub fn builds_dir() -> Option<&'static std::path::Path> {
    BUILDS_DIR.get().map(|p| p.as_path())
}

fn valid_arch(a: &str) -> bool {
    !a.is_empty() && a.len() <= 32 && a.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// A bridge build offered as an update.
#[derive(Debug, Clone, Serialize)]
pub struct Build {
    pub arch: String,
    pub version: String,
    pub size: u64,
    pub sha256: String,
    #[serde(skip)]
    pub path: std::path::PathBuf,
}

/// The build for one architecture: `hearth-bridge-<arch>` and its `.version` in the builds
/// folder. The checksum is computed once per file (size and modification time).
pub fn build_for(arch: &str) -> Option<Build> {
    if !valid_arch(arch) {
        return None;
    }
    let dir = BUILDS_DIR.get()?;
    let path = dir.join(format!("hearth-bridge-{arch}"));
    let meta = std::fs::metadata(&path).ok().filter(|m| m.is_file())?;
    let version = std::fs::read_to_string(dir.join(format!("hearth-bridge-{arch}.version"))).ok()?.trim().to_string();
    if version.is_empty() {
        return None;
    }
    static SUMS: OnceLock<Mutex<HashMap<std::path::PathBuf, (u64, std::time::SystemTime, String)>>> = OnceLock::new();
    let stamp = (meta.len(), meta.modified().ok()?);
    let mut sums = SUMS.get_or_init(Default::default).lock();
    let sha256 = match sums.get(&path) {
        Some((len, t, sum)) if (*len, *t) == stamp => sum.clone(),
        _ => {
            let sum = proto_sha256(&path)?;
            sums.insert(path.clone(), (stamp.0, stamp.1, sum.clone()));
            sum
        }
    };
    Some(Build { arch: arch.to_string(), version, size: meta.len(), sha256, path })
}

fn proto_sha256(path: &std::path::Path) -> Option<String> {
    use std::io::Read;
    let mut f = std::fs::File::open(path).ok()?;
    let mut h = crate::sha256::Sha256::new();
    let mut buf = vec![0u8; 1 << 16];
    loop {
        let n = f.read(&mut buf).ok()?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Some(h.hex())
}

/// Every build in the builds folder.
pub fn builds() -> Vec<Build> {
    let Some(dir) = BUILDS_DIR.get() else { return Vec::new() };
    let mut archs: Vec<String> =
        std::fs::read_dir(dir).into_iter().flatten().flatten().filter_map(|e| e.file_name().to_str()?.strip_prefix("hearth-bridge-")?.strip_suffix(".version").map(str::to_string)).collect();
    archs.sort();
    archs.iter().filter_map(|a| build_for(a)).collect()
}

/// Tell a connected bridge to switch to the server's build for its architecture.
pub fn update(key: &str) -> Result<String> {
    let &(http_port, _) = WEB.get().ok_or_else(|| anyhow!("the web server isn't set up"))?;
    with(|r| {
        let on = r.online.get(key).ok_or_else(|| anyhow!("bridge {key} is not connected"))?;
        if !on.has("update") {
            bail!("bridge {key} can't be updated from here (started without --update-dir)");
        }
        let s = r.saved.get(key).cloned().unwrap_or_default();
        let b = build_for(&s.arch).ok_or_else(|| anyhow!("no bridge build for {} here", if s.arch.is_empty() { "its architecture" } else { &s.arch }))?;
        tracing::info!("bridge {key}: update {} → {}", s.version, b.version);
        on.conn
            .send(Msg::Update(proto::Update { version: b.version.clone(), http_port, path: format!("/bridge/{}/hearth-bridge", b.arch), sha256: b.sha256, size: b.size }))
            .map_err(|e| anyhow!("bridge {key} unreachable: {e}"))?;
        let on = r.online.get_mut(key).expect("online");
        on.update_status = Some(proto::UpdateStatus { version: b.version.clone(), state: "requested".into(), message: String::new() });
        notify(r);
        Ok(b.version)
    })
}

/// The server's web port (bridges download from it), once set.
pub fn web_port() -> Option<u16> {
    WEB.get().map(|w| w.0)
}

/// Send a message to a connected bridge's control connection.
pub fn send_to(key: &str, m: Msg) -> Result<()> {
    let conn = with(|r| Ok(r.online.get(key).map(|o| o.conn.clone())))?.ok_or_else(|| anyhow!("bridge {key} is not connected"))?;
    conn.send(m).map_err(|e| anyhow!("bridge {key} unreachable: {e}"))
}

/// Connected bridges with this Hello feature.
pub fn online_with(feature: &str) -> Vec<String> {
    with(|r| Ok(r.online.iter().filter(|(_, o)| o.has(feature)).map(|(k, _)| k.clone()).collect())).unwrap_or_default()
}

/// A bridge's name as shown (its custom name, else what it reported).
pub fn name_of(key: &str) -> String {
    with(|r| Ok(r.saved.get(key).map(display_name))).ok().flatten().unwrap_or_else(|| key.to_string())
}

/// Forget a bridge that isn't connected (its settings are deleted).
pub fn forget(key: &str) -> Result<()> {
    with(|r| {
        if r.online.contains_key(key) {
            bail!("bridge {key} is connected; stop it first");
        }
        if r.saved.remove(key).is_none() {
            bail!("no such bridge: {key}");
        }
        r.settings.delete_bridge(key)?;
        drop_kiosk_token(&r.settings, key);
        notify(r);
        Ok(())
    })
}

/// The bridge an output id belongs to.
pub fn of_output(output_id: &str) -> Option<&str> {
    output_id.strip_prefix("br:").and_then(|r| r.split(':').next())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_and_defaults() {
        assert_eq!(key_of("Kitchen Pi/2").unwrap(), "KitchenPi2");
        assert!(key_of("server").is_err() && key_of("///").is_err());
        assert_eq!(output_id("k", "alsa:hw:CARD=0,DEV=0"), "br:k:alsa:hw:CARD-0-DEV-0");
        assert_eq!(of_output("br:k:alsa:hw:CARD-0-DEV-0"), Some("k"));
        assert_eq!(of_output("ep:x"), None);
        assert!(output_enabled(None) && input_enabled(None, "system") && !input_enabled(None, "input"));
        assert!(!output_enabled(Some(&DevSaved { enabled: Some(false), ..Default::default() })));
    }

    #[test]
    fn sanitize_drops_bad_devices() {
        let d = sanitize(proto::Devices {
            outputs: vec![
                proto::OutputDevice { dev: "a".into(), name: "A".into(), max_rate: 0, volume_control: None, exclusive: false },
                proto::OutputDevice { dev: "a".into(), name: "dup".into(), max_rate: 0, volume_control: None, exclusive: false },
                proto::OutputDevice { dev: "".into(), name: "empty".into(), max_rate: 0, volume_control: None, exclusive: false },
            ],
            inputs: vec![
                proto::InputDevice { dev: "i".into(), name: "I".into(), kind: "input".into(), rate: 96000, channels: 2, bits: Some(24) },
                proto::InputDevice { dev: "j".into(), name: "J".into(), kind: "weird".into(), rate: 48000, channels: 2, bits: None },
                proto::InputDevice { dev: "k".into(), name: "K".into(), kind: "input".into(), rate: 1, channels: 2, bits: None },
            ],
        });
        assert_eq!(d.outputs.len(), 1);
        assert_eq!(d.inputs.iter().map(|i| i.dev.as_str()).collect::<Vec<_>>(), ["i"]);
    }
}
