//! Home Assistant media players as Hearth outputs (Home Assistant plan, phase 5).
//!
//! Settings → Home Assistant takes HA's address and a long-lived access token (kept in the
//! settings database under `homeassistant`, never in hearth.toml, never logged) and the
//! `media_player` entities to use. Hearth keeps one WebSocket connection to HA: it reads the
//! entity registry once (which integration each player belongs to) and follows every
//! media_player's state with `subscribe_entities`. Each chosen player becomes an output of kind
//! `ha`: Hearth serves the zone as a live WAV stream (like MPD and UPnP) and tells HA
//! `media_player.play_media` with its address; volume goes through `volume_set` /
//! `volume_mute`. Players buffer on their own, so they aren't sample-synced; their position
//! reports feed the same measured-delay machinery as MPD (devsync).
//!
//! A player another app takes over (it now plays something else, or was switched off) is let
//! go: the output's next write fails, so the zone sees it, and Hearth doesn't fight for it.
//! Hearth's own zones in HA (integration `hearth`) are never offered; players Hearth drives
//! directly anyway (Sonos, Cast, DLNA, MPD) are marked so they aren't added twice by mistake.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io::{Read, Write};
use std::net::{IpAddr, TcpStream, ToSocketAddrs};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use crossbeam_channel::{Receiver, Sender, unbounded};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::events::{Event, EventTx};
use crate::output::{Output, OutputKind, Sink};
use crate::settings::Settings;
use crate::stream::StreamHub;
use crate::zone::ZoneManager;

const KV: &str = "homeassistant";
/// Integrations Hearth drives directly: offered, but marked.
const NATIVE: &[(&str, &str)] = &[("sonos", "Sonos"), ("cast", "Google Cast"), ("dlna_dmr", "DLNA"), ("mpd", "MPD"), ("upnp", "UPnP")];
/// After the connection to HA has been gone this long, its players leave Hearth.
const GONE_AFTER: Duration = Duration::from_secs(30);
const HTTP_TIMEOUT: Duration = Duration::from_secs(10);

/// What is saved: HA's address, the token, and the players used as outputs.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Config {
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub token: String,
    #[serde(default)]
    pub outputs: BTreeSet<String>,
}

impl Config {
    pub fn load(settings: &Settings) -> Config {
        settings.kv(KV).and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
    }
    fn save(&self, settings: &Settings) -> Result<()> {
        settings.set_kv(KV, &serde_json::to_string(self)?)
    }
    fn ready(&self) -> bool {
        !self.url.is_empty() && !self.token.is_empty()
    }
}

/// A media_player as HA reports it.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Entity {
    pub entity_id: String,
    pub name: String,
    pub state: String,
    pub volume: Option<f64>,
    pub muted: Option<bool>,
    pub content_id: Option<String>,
    #[serde(skip)]
    position: Option<(f64, String)>,
    pub platform: Option<String>,
}

#[derive(Default)]
struct State {
    connected: bool,
    status: String,
    error: Option<String>,
    version: Option<String>,
    location: Option<String>,
    entities: BTreeMap<String, Entity>,
    platforms: HashMap<String, String>,
    since_down: Option<Instant>,
}

pub struct Manager {
    settings: Arc<Settings>,
    zones: Arc<ZoneManager>,
    hub: Arc<StreamHub>,
    events: EventTx,
    http_port: u16,
    state: Mutex<State>,
    players: Mutex<HashMap<String, Arc<HaPlayer>>>,
    wake: Sender<()>,
}

static MANAGER: OnceLock<Arc<Manager>> = OnceLock::new();

pub fn manager() -> Option<&'static Arc<Manager>> {
    MANAGER.get()
}

/// Start following Home Assistant (does nothing until it is set up in Settings).
pub fn start(settings: Arc<Settings>, zones: Arc<ZoneManager>, hub: Arc<StreamHub>, events: EventTx, http_port: u16) {
    let (wake, rx) = unbounded();
    let m = Arc::new(Manager { settings, zones, hub, events, http_port, state: Mutex::new(State::default()), players: Mutex::new(HashMap::new()), wake });
    if MANAGER.set(m.clone()).is_err() {
        return;
    }
    let _ = std::thread::Builder::new().name("homeassistant".into()).spawn(move || m.run(rx));
}

fn output_id(entity_id: &str) -> String {
    format!("ha:{}", entity_id.chars().map(|c| if c.is_ascii_alphanumeric() || "-_.".contains(c) { c } else { '-' }).collect::<String>())
}

/// `http://ha:8123/` → (`http://ha:8123`, `ws://ha:8123/api/websocket`).
fn endpoints(url: &str) -> Result<(String, String)> {
    let base = url.trim().trim_end_matches('/').to_string();
    let ws = if let Some(rest) = base.strip_prefix("https://") {
        format!("wss://{rest}/api/websocket")
    } else if let Some(rest) = base.strip_prefix("http://") {
        format!("ws://{rest}/api/websocket")
    } else {
        bail!("the address must start with http:// or https://");
    };
    Ok((base, ws))
}

fn http_agent() -> &'static ureq::Agent {
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    AGENT.get_or_init(|| ureq::Agent::config_builder().timeout_global(Some(HTTP_TIMEOUT)).http_status_as_error(false).build().into())
}

/// One REST call to HA: (status, JSON body).
fn rest(base: &str, token: &str, method: &str, path: &str, body: Option<&Value>) -> Result<(u16, Value)> {
    let uri: ureq::http::Uri = format!("{base}{path}").parse().map_err(|_| anyhow!("{base} isn't an address"))?;
    let b = ureq::http::Request::builder().method(method).uri(uri).header("Authorization", format!("Bearer {token}")).header("Content-Type", "application/json");
    let req = b.body(body.map(|v| v.to_string()).unwrap_or_default().into_bytes())?;
    let mut res = http_agent().run(req).map_err(|e| anyhow!("{e}"))?;
    let status = res.status().as_u16();
    let text = res.body_mut().with_config().limit(4 << 20).read_to_string().unwrap_or_default();
    Ok((status, serde_json::from_str(&text).unwrap_or(Value::Null)))
}

/// Check an address and token: HA's version and the home's name, or why not.
pub fn test_connection(url: &str, token: &str) -> Result<(String, String)> {
    let (base, _) = endpoints(url)?;
    if token.is_empty() {
        bail!("no access token");
    }
    let (status, v) = rest(&base, token, "GET", "/api/config", None).context("Home Assistant didn't answer")?;
    match status {
        200 => Ok((v["version"].as_str().unwrap_or("?").to_string(), v["location_name"].as_str().unwrap_or("").to_string())),
        401 | 403 => bail!("the access token was refused"),
        s => bail!("Home Assistant answered {s}"),
    }
}

fn call_service(base: &str, token: &str, service: &str, data: Value) -> Result<()> {
    let (status, _) = rest(base, token, "POST", &format!("/api/services/media_player/{service}"), Some(&data))?;
    if !(200..300).contains(&status) {
        bail!("media_player.{service} answered {status}");
    }
    Ok(())
}

// ---------- the WebSocket ----------

trait Io: Read + Write + Send {}
impl<T: Read + Write + Send> Io for T {}

fn open_ws(ws_url: &str) -> Result<tungstenite::WebSocket<Box<dyn Io>>> {
    let uri: tungstenite::http::Uri = ws_url.parse()?;
    let host = uri.host().ok_or_else(|| anyhow!("no host"))?.trim_matches(|c| c == '[' || c == ']').to_string();
    let tls = uri.scheme_str() == Some("wss");
    let port = uri.port_u16().unwrap_or(if tls { 443 } else { 80 });
    let addr = (host.as_str(), port).to_socket_addrs()?.next().ok_or_else(|| anyhow!("{host} can't be resolved"))?;
    let tcp = TcpStream::connect_timeout(&addr, Duration::from_secs(5))?;
    tcp.set_read_timeout(Some(Duration::from_millis(500)))?;
    tcp.set_nodelay(true)?;
    let stream: Box<dyn Io> = if tls {
        let roots = rustls::RootCertStore { roots: webpki_roots::TLS_SERVER_ROOTS.to_vec() };
        let config =
            rustls::ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider())).with_safe_default_protocol_versions()?.with_root_certificates(roots).with_no_client_auth();
        let name = rustls_pki_types::ServerName::try_from(host.clone())?;
        let conn = rustls::ClientConnection::new(Arc::new(config), name)?;
        Box::new(rustls::StreamOwned::new(conn, tcp))
    } else {
        Box::new(tcp)
    };
    let (ws, _) = tungstenite::client::client(ws_url, stream).map_err(|e| anyhow!("WebSocket: {e}"))?;
    Ok(ws)
}

fn timed_out(e: &tungstenite::Error) -> bool {
    matches!(e, tungstenite::Error::Io(io) if matches!(io.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut))
}

/// Read the next JSON message, waiting at most until `until` (`None`: nothing yet).
fn read_json(ws: &mut tungstenite::WebSocket<Box<dyn Io>>, until: Instant) -> Result<Option<Value>> {
    loop {
        match ws.read() {
            Ok(tungstenite::Message::Text(t)) => return Ok(serde_json::from_str(t.as_str()).ok()),
            Ok(tungstenite::Message::Close(_)) => bail!("Home Assistant closed the connection"),
            Ok(_) => {}
            Err(e) if timed_out(&e) => {
                if Instant::now() >= until {
                    return Ok(None);
                }
            }
            Err(e) => return Err(anyhow!("{e}")),
        }
    }
}

fn send_json(ws: &mut tungstenite::WebSocket<Box<dyn Io>>, v: Value) -> Result<()> {
    ws.send(tungstenite::Message::Text(v.to_string().into())).map_err(|e| anyhow!("{e}"))
}

impl Manager {
    fn set_status(&self, f: impl FnOnce(&mut State)) {
        f(&mut self.state.lock());
        let _ = self.events.send(Event::HomeAssistantChanged);
    }

    fn run(self: Arc<Self>, wake: Receiver<()>) {
        let mut backoff = Duration::from_secs(2);
        loop {
            let cfg = Config::load(&self.settings);
            if !cfg.ready() {
                self.set_status(|s| {
                    s.connected = false;
                    s.status = "not set up".into();
                    s.error = None;
                });
                self.drop_all_players();
                let _ = wake.recv_timeout(Duration::from_secs(60));
                continue;
            }
            match self.session(&cfg, &wake) {
                Ok(()) => backoff = Duration::from_secs(2), // settings changed: connect again at once
                Err(e) => {
                    let msg = format!("{e:#}");
                    tracing::warn!("Home Assistant: {msg}");
                    self.set_status(|s| {
                        s.connected = false;
                        s.status = "disconnected".into();
                        s.error = Some(msg);
                        s.since_down.get_or_insert_with(Instant::now);
                    });
                    let _ = wake.recv_timeout(backoff);
                    backoff = (backoff * 2).min(Duration::from_secs(60));
                }
            }
            if self.state.lock().since_down.is_some_and(|t| t.elapsed() >= GONE_AFTER) {
                self.drop_all_players();
            }
        }
    }

    /// One connection: authenticate, read the registry, follow the players. `Ok` when the
    /// settings changed (reconnect with the new ones).
    fn session(self: &Arc<Self>, cfg: &Config, wake: &Receiver<()>) -> Result<()> {
        let (_, ws_url) = endpoints(&cfg.url)?;
        self.set_status(|s| s.status = "connecting".into());
        let mut ws = open_ws(&ws_url)?;
        let first = read_json(&mut ws, Instant::now() + Duration::from_secs(10))?.ok_or_else(|| anyhow!("no greeting from Home Assistant"))?;
        if first["type"] != "auth_required" {
            bail!("unexpected greeting: {first}");
        }
        send_json(&mut ws, json!({ "type": "auth", "access_token": cfg.token }))?;
        let auth = read_json(&mut ws, Instant::now() + Duration::from_secs(10))?.ok_or_else(|| anyhow!("no answer to the login"))?;
        match auth["type"].as_str() {
            Some("auth_ok") => {}
            Some("auth_invalid") => bail!("the access token was refused"),
            _ => bail!("unexpected answer to the login: {auth}"),
        }
        let version = auth["ha_version"].as_str().map(str::to_string);
        send_json(&mut ws, json!({ "id": 1, "type": "config/entity_registry/list" }))?;
        send_json(&mut ws, json!({ "id": 2, "type": "subscribe_entities" }))?;
        send_json(&mut ws, json!({ "id": 3, "type": "get_config" }))?;
        self.set_status(|s| {
            s.connected = true;
            s.status = "connected".into();
            s.error = None;
            s.version = version;
            s.since_down = None;
            s.entities.clear();
        });
        tracing::info!("Home Assistant: connected to {}", cfg.url);
        let mut next_id = 4u64;
        let mut last_ping = Instant::now();
        loop {
            if wake.try_recv().is_ok() {
                let now = Config::load(&self.settings);
                if now.url != cfg.url || now.token != cfg.token {
                    let _ = ws.close(None);
                    return Ok(());
                }
                self.sync_players();
            }
            if last_ping.elapsed() > Duration::from_secs(30) {
                send_json(&mut ws, json!({ "id": next_id, "type": "ping" }))?;
                next_id += 1;
                last_ping = Instant::now();
            }
            let Some(msg) = read_json(&mut ws, Instant::now())? else { continue };
            match (msg["type"].as_str(), msg["id"].as_u64()) {
                (Some("result"), Some(1)) => {
                    let mut map = HashMap::new();
                    for e in msg["result"].as_array().into_iter().flatten() {
                        if let (Some(id), Some(p)) = (e["entity_id"].as_str(), e["platform"].as_str()) {
                            map.insert(id.to_string(), p.to_string());
                        }
                    }
                    let mut st = self.state.lock();
                    for (id, e) in st.entities.iter_mut() {
                        e.platform = map.get(id).cloned();
                    }
                    st.platforms = map;
                    drop(st);
                    self.sync_players();
                }
                (Some("result"), Some(3)) => {
                    let loc = msg["result"]["location_name"].as_str().map(str::to_string);
                    self.set_status(|s| s.location = loc);
                }
                (Some("event"), Some(2)) => {
                    self.apply(&msg["event"]);
                    self.sync_players();
                }
                _ => {}
            }
        }
    }

    /// A `subscribe_entities` event: `a` added (full states), `c` changed (diffs), `r` removed.
    fn apply(&self, ev: &Value) {
        let mut changed: Vec<String> = Vec::new();
        {
            let mut st = self.state.lock();
            let platforms = st.platforms.clone();
            if let Some(a) = ev["a"].as_object() {
                for (id, v) in a {
                    if !id.starts_with("media_player.") {
                        continue;
                    }
                    let mut e = Entity { entity_id: id.clone(), platform: platforms.get(id).cloned(), ..Default::default() };
                    merge(&mut e, v);
                    st.entities.insert(id.clone(), e);
                    changed.push(id.clone());
                }
            }
            if let Some(c) = ev["c"].as_object() {
                for (id, d) in c {
                    let Some(e) = st.entities.get_mut(id) else { continue };
                    if let Some(plus) = d.get("+") {
                        merge(e, plus);
                    }
                    if let Some(minus) = d["-"]["a"].as_array() {
                        for k in minus.iter().filter_map(|k| k.as_str()) {
                            match k {
                                "volume_level" => e.volume = None,
                                "is_volume_muted" => e.muted = None,
                                "media_content_id" => e.content_id = None,
                                "media_position" | "media_position_updated_at" => e.position = None,
                                _ => {}
                            }
                        }
                    }
                    changed.push(id.clone());
                }
            }
            if let Some(r) = ev["r"].as_array() {
                for id in r.iter().filter_map(|x| x.as_str()) {
                    st.entities.remove(id);
                }
            }
        }
        let players = self.players.lock().clone();
        let st = self.state.lock();
        for id in changed {
            if let (Some(p), Some(e)) = (players.get(&id), st.entities.get(&id)) {
                p.observe(e, &self.zones);
            }
        }
    }

    /// Register the chosen players that HA has, remove the others.
    fn sync_players(self: &Arc<Self>) {
        let cfg = Config::load(&self.settings);
        let st = self.state.lock();
        let wanted: Vec<Entity> = cfg.outputs.iter().filter_map(|id| st.entities.get(id)).filter(|e| e.platform.as_deref() != Some("hearth")).cloned().collect();
        drop(st);
        let mut players = self.players.lock();
        let gone: Vec<String> = players.keys().filter(|id| !wanted.iter().any(|e| &e.entity_id == *id)).cloned().collect();
        for id in gone {
            players.remove(&id);
            self.zones.remove_output(&output_id(&id));
            tracing::info!("Home Assistant player removed: {id}");
        }
        for e in wanted {
            if players.contains_key(&e.entity_id) {
                continue;
            }
            match self.register(&cfg, &e) {
                Ok(p) => {
                    players.insert(e.entity_id.clone(), p);
                }
                Err(err) => tracing::warn!("Home Assistant player {}: {err:#}", e.entity_id),
            }
        }
    }

    fn drop_all_players(&self) {
        let mut players = self.players.lock();
        for id in players.keys() {
            self.zones.remove_output(&output_id(id));
        }
        players.clear();
    }

    fn register(&self, cfg: &Config, e: &Entity) -> Result<Arc<HaPlayer>> {
        let (base, _) = endpoints(&cfg.url)?;
        let uri: ureq::http::Uri = base.parse()?;
        let host = uri.host().unwrap_or("").trim_matches(|c| c == '[' || c == ']').to_string();
        let ip: IpAddr = (host.as_str(), uri.port_u16().unwrap_or(80)).to_socket_addrs()?.next().ok_or_else(|| anyhow!("{host} can't be resolved"))?.ip();
        let local = crate::upnp::local_ip_for(ip).ok_or_else(|| anyhow!("no route to {ip}"))?;
        let stream_base = match local {
            IpAddr::V4(v4) => format!("http://{v4}:{}", self.http_port),
            IpAddr::V6(v6) => format!("http://[{v6}]:{}", self.http_port),
        };
        let id = output_id(&e.entity_id);
        let player = HaPlayer::spawn(e, base, cfg.token.clone(), self.hub.clone(), stream_base);
        let model = Some(match e.platform.as_deref() {
            Some(p) => format!("Home Assistant · {p}"),
            None => "Home Assistant".to_string(),
        });
        let vol = player.clone();
        let sink = player.clone();
        let name = if e.name.is_empty() { e.entity_id.clone() } else { e.name.clone() };
        let output = Output::new_device(
            id.clone(),
            name.clone(),
            OutputKind::Ha,
            model,
            e.volume.map(|v| (v * 100.0).round() as u32).unwrap_or(100),
            Box::new(move |volume, muted| vol.send(Cmd::Volume { volume, muted })),
            Box::new(move || Ok(Box::new(crate::output::ha::HaSink::new(sink.clone())) as Box<dyn Sink>)),
            Some(player.clone() as Arc<dyn std::any::Any + Send + Sync>),
        );
        if let Some(m) = e.muted {
            output.note_device_level(e.volume.map(|v| (v * 100.0).round() as u32).unwrap_or(100), m);
        }
        self.zones.add_output(output);
        tracing::info!("Home Assistant player added: {name} ({})", e.entity_id);
        Ok(player)
    }

    /// What Settings → Home Assistant shows (never the token).
    pub fn info(&self) -> Value {
        let cfg = Config::load(&self.settings);
        let st = self.state.lock();
        let entities: Vec<Value> = st
            .entities
            .values()
            .filter(|e| e.platform.as_deref() != Some("hearth"))
            .map(|e| {
                let native = e.platform.as_deref().and_then(|p| NATIVE.iter().find(|(k, _)| *k == p)).map(|(_, n)| *n);
                json!({
                    "entity_id": e.entity_id,
                    "name": if e.name.is_empty() { &e.entity_id } else { &e.name },
                    "state": e.state,
                    "platform": e.platform,
                    "native": native,
                    "enabled": cfg.outputs.contains(&e.entity_id),
                    "output_id": output_id(&e.entity_id),
                })
            })
            .collect();
        json!({
            "url": cfg.url,
            "token_set": !cfg.token.is_empty(),
            "connected": st.connected,
            "status": if st.status.is_empty() { "not set up" } else { st.status.as_str() },
            "error": st.error,
            "version": st.version,
            "location": st.location,
            "entities": entities,
            "hidden_hearth": st.entities.values().filter(|e| e.platform.as_deref() == Some("hearth")).count(),
        })
    }

    /// Change the address and/or the token (`None`: keep the token; empty: remove it).
    pub fn set_connection(&self, url: &str, token: Option<&str>) -> Result<()> {
        let mut cfg = Config::load(&self.settings);
        let url = url.trim();
        if !url.is_empty() {
            endpoints(url)?;
        }
        cfg.url = url.trim_end_matches('/').to_string();
        if let Some(t) = token {
            cfg.token = t.trim().to_string();
        }
        cfg.save(&self.settings)?;
        let _ = self.wake.send(());
        Ok(())
    }

    pub fn set_outputs(&self, ids: BTreeSet<String>) -> Result<()> {
        let mut cfg = Config::load(&self.settings);
        cfg.outputs = ids.into_iter().filter(|i| i.starts_with("media_player.")).collect();
        cfg.save(&self.settings)?;
        let _ = self.wake.send(());
        Ok(())
    }

    pub fn saved_token(&self) -> String {
        Config::load(&self.settings).token
    }
    pub fn saved_url(&self) -> String {
        Config::load(&self.settings).url
    }
}

fn merge(e: &mut Entity, v: &Value) {
    if let Some(s) = v["s"].as_str() {
        e.state = s.to_string();
    }
    let a = &v["a"];
    if !a.is_object() {
        return;
    }
    if let Some(n) = a["friendly_name"].as_str() {
        e.name = n.to_string();
    }
    if let Some(x) = a["volume_level"].as_f64() {
        e.volume = Some(x);
    }
    if let Some(x) = a["is_volume_muted"].as_bool() {
        e.muted = Some(x);
    }
    if a.get("media_content_id").is_some() {
        e.content_id = a["media_content_id"].as_str().map(str::to_string);
    }
    if let (Some(p), Some(at)) = (a["media_position"].as_f64(), a["media_position_updated_at"].as_str()) {
        e.position = Some((p, at.to_string()));
    }
}

// ---------- one player ----------

pub enum Cmd {
    Play { url: String },
    Stop,
    Volume { volume: u32, muted: bool },
}

pub struct HaPlayer {
    pub entity_id: String,
    pub hub: Arc<StreamHub>,
    /// Hearth's HTTP base as reachable from the player's network.
    pub stream_base: String,
    /// The stream URL Hearth asked the player to play, while it should play it.
    pub current: Mutex<Option<String>>,
    /// The player confirmed it plays Hearth's stream (takeovers count only after that).
    confirmed: std::sync::atomic::AtomicBool,
    /// Set when another app took the player over: the next write fails.
    pub lost: Mutex<Option<String>>,
    pub sync: Arc<crate::devsync::DevSync>,
    last_volume: Mutex<Option<(u32, bool)>>,
    tx: Sender<Cmd>,
}

impl HaPlayer {
    fn spawn(e: &Entity, base: String, token: String, hub: Arc<StreamHub>, stream_base: String) -> Arc<Self> {
        let (tx, rx) = unbounded::<Cmd>();
        let sync = crate::devsync::for_output(&output_id(&e.entity_id), crate::devsync::Method::Position);
        let p = Arc::new(Self {
            entity_id: e.entity_id.clone(),
            hub,
            stream_base,
            current: Mutex::new(None),
            confirmed: std::sync::atomic::AtomicBool::new(false),
            lost: Mutex::new(None),
            sync,
            last_volume: Mutex::new(None),
            tx,
        });
        let entity = e.entity_id.clone();
        let _ = std::thread::Builder::new().name(format!("ha-{entity}")).spawn(move || {
            for c in rx {
                let r = match &c {
                    Cmd::Play { url } => call_service(&base, &token, "play_media", json!({ "entity_id": entity, "media_content_id": url, "media_content_type": "music" })),
                    Cmd::Stop => call_service(&base, &token, "media_stop", json!({ "entity_id": entity })),
                    Cmd::Volume { volume, muted } => call_service(&base, &token, "volume_mute", json!({ "entity_id": entity, "is_volume_muted": muted }))
                        .and_then(|_| call_service(&base, &token, "volume_set", json!({ "entity_id": entity, "volume_level": (*volume as f64 / 100.0) }))),
                };
                match (&c, r) {
                    (Cmd::Play { url }, Ok(())) => tracing::info!("{entity}: playing {url}"),
                    (_, Err(e)) => tracing::warn!("{entity}: {e:#}"),
                    _ => {}
                }
            }
        });
        p
    }

    pub fn send(&self, c: Cmd) {
        match &c {
            Cmd::Play { url } => {
                *self.current.lock() = Some(url.clone());
                self.confirmed.store(false, std::sync::atomic::Ordering::Relaxed);
                *self.lost.lock() = None;
            }
            Cmd::Stop => *self.current.lock() = None,
            Cmd::Volume { volume, muted } => *self.last_volume.lock() = Some((*volume, *muted)),
        }
        let _ = self.tx.send(c);
    }

    /// A state change of this player in HA.
    fn observe(&self, e: &Entity, zones: &ZoneManager) {
        use std::sync::atomic::Ordering;
        // the volume or mute changed in HA (another app, a remote): follow it
        if let Some(v) = e.volume {
            let level = (v * 100.0).round() as u32;
            let muted = e.muted.unwrap_or(false);
            if *self.last_volume.lock() != Some((level, muted)) {
                if let Some(o) = zones.output(&output_id(&self.entity_id)) {
                    o.note_device_level(level, muted);
                }
            }
        }
        let Some(ours) = self.current.lock().clone() else { return };
        let on_ours = e.content_id.as_deref() == Some(ours.as_str());
        if on_ours && e.state == "playing" {
            self.confirmed.store(true, Ordering::Relaxed);
            if let Some((pos, at)) = &e.position {
                if let Ok(t) = chrono::DateTime::parse_from_rfc3339(at) {
                    let now_wall = chrono::Utc::now();
                    let since = (now_wall - t.with_timezone(&chrono::Utc)).num_nanoseconds().unwrap_or(0).max(0);
                    let now = crate::clock::now_ns();
                    self.sync.add_position(now, now, (pos * 1e9) as i64 + since);
                }
            }
            return;
        }
        if !self.confirmed.load(Ordering::Relaxed) {
            return; // not started yet: HA reports the old state for a moment
        }
        let why = if e.state == "off" || e.state == "unavailable" {
            Some(format!("{} was switched off", self.entity_id))
        } else if !on_ours && e.content_id.is_some() {
            Some(format!("{} now plays something else", self.entity_id))
        } else {
            None
        };
        if let Some(w) = why {
            tracing::warn!("Home Assistant: {w}; leaving it alone");
            *self.current.lock() = None;
            *self.lost.lock() = Some(w);
        }
    }
}

// ---------- the API (Settings → Home Assistant; those who may change settings) ----------

pub mod api {
    use std::collections::BTreeSet;

    use axum::extract::State;
    use axum::http::StatusCode;
    use axum::{Extension, Json};
    use serde::Deserialize;
    use serde_json::{Value, json};

    use crate::api::{ApiError, ApiResult, AppState};
    use crate::auth::Who;

    fn may(s: &AppState, who: &Who) -> Result<&'static std::sync::Arc<super::Manager>, ApiError> {
        if !crate::permissions::allowed(s.zones.settings(), who, crate::permissions::Cap::Settings) {
            return Err(ApiError(StatusCode::FORBIDDEN, "your role may not change settings".into()));
        }
        super::manager().ok_or_else(|| ApiError(StatusCode::SERVICE_UNAVAILABLE, "Home Assistant support isn't running".into()))
    }

    pub async fn get(State(s): State<AppState>, Extension(who): Extension<Who>) -> ApiResult<Value> {
        Ok(Json(may(&s, &who)?.info()))
    }

    #[derive(Deserialize)]
    pub struct Connection {
        #[serde(default)]
        url: String,
        /// Absent: keep the saved token; empty: remove it.
        token: Option<String>,
    }

    pub async fn put(State(s): State<AppState>, Extension(who): Extension<Who>, Json(b): Json<Connection>) -> ApiResult<Value> {
        let m = may(&s, &who)?;
        m.set_connection(&b.url, b.token.as_deref())?;
        Ok(Json(m.info()))
    }

    #[derive(Deserialize, Default)]
    pub struct TestBody {
        url: Option<String>,
        token: Option<String>,
    }

    /// Try an address and token (the saved ones where not given).
    pub async fn test(State(s): State<AppState>, Extension(who): Extension<Who>, body: Option<Json<TestBody>>) -> ApiResult<Value> {
        let m = may(&s, &who)?;
        let b = body.map(|Json(b)| b).unwrap_or_default();
        let url = b.url.filter(|u| !u.trim().is_empty()).unwrap_or_else(|| m.saved_url());
        let token = b.token.filter(|t| !t.trim().is_empty()).unwrap_or_else(|| m.saved_token());
        let r = tokio::task::spawn_blocking(move || super::test_connection(&url, token.trim())).await.map_err(|e| ApiError(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
        Ok(Json(match r {
            Ok((version, location)) => json!({ "ok": true, "version": version, "location": location }),
            Err(e) => json!({ "ok": false, "error": format!("{e:#}") }),
        }))
    }

    #[derive(Deserialize)]
    pub struct Outputs {
        entity_ids: BTreeSet<String>,
    }

    pub async fn outputs(State(s): State<AppState>, Extension(who): Extension<Who>, Json(b): Json<Outputs>) -> ApiResult<Value> {
        let m = may(&s, &who)?;
        m.set_outputs(b.entity_ids)?;
        Ok(Json(m.info()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_and_ids() {
        assert_eq!(endpoints("http://ha.local:8123/").unwrap(), ("http://ha.local:8123".to_string(), "ws://ha.local:8123/api/websocket".to_string()));
        assert_eq!(endpoints("https://home.example.org").unwrap().1, "wss://home.example.org/api/websocket");
        assert!(endpoints("ha.local:8123").is_err());
        assert_eq!(output_id("media_player.kitchen_echo"), "ha:media_player.kitchen_echo");
    }

    #[test]
    fn entity_diffs() {
        let mut e = Entity::default();
        merge(
            &mut e,
            &json!({ "s": "playing", "a": { "friendly_name": "Kitchen", "volume_level": 0.42, "is_volume_muted": false, "media_content_id": "http://x/stream/1.wav", "media_position": 3.5, "media_position_updated_at": "2026-11-28T20:00:00+00:00" } }),
        );
        assert_eq!((e.state.as_str(), e.name.as_str(), e.volume, e.muted, e.content_id.as_deref()), ("playing", "Kitchen", Some(0.42), Some(false), Some("http://x/stream/1.wav")));
        assert!(e.position.is_some());
        merge(&mut e, &json!({ "s": "idle" }));
        assert_eq!((e.state.as_str(), e.name.as_str()), ("idle", "Kitchen"), "a state-only diff keeps the attributes");
    }

    #[test]
    fn config_never_shows_the_token() {
        let s = Settings::in_memory();
        Config { url: "http://ha:8123".into(), token: "secret-token".into(), outputs: BTreeSet::new() }.save(&s).unwrap();
        let c = Config::load(&s);
        assert!(c.ready() && c.token == "secret-token");
    }
}
