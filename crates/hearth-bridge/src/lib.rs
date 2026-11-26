//! Hearth bridge: offers this machine's sound cards, system sound and audio inputs to a Hearth
//! server, which decides what is used (see the server's `bridge` module and `proto`).
//!
//! One control connection carries time sync, the device list, the server's configuration and
//! input audio. Every card the server switches on plays over a connection of its own, using
//! the control connection's clock offset, so all cards of a bridge share one time base.
//! Nothing listens on this machine: the bridge only connects out to its server.

use std::collections::HashMap;
use std::io::{BufReader, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{anyhow, bail, Result};
use hearth_core::devices::{self, InputDevice};
use hearth_core::format::Format;
use hearth_core::playback::{self, LocalSink};
use hearth_core::proto::{self, Hello, Msg, SampleFormat};
use hearth_core::sink::Sink;
use hearth_core::timesync::TimeSync;
use hearth_core::mixer::{self, Level, Mixer};
use hearth_core::{client, clock, input, system_sound};
use parking_lot::Mutex;

pub mod keys;
pub mod mpris;
pub mod screen;
pub mod update;

/// What this bridge offers and how it connects.
#[derive(Debug, Clone, Default)]
pub struct Options {
    /// Server `host[:port]`; found by broadcast if `None`.
    pub server: Option<String>,
    /// Name shown in Hearth (default: the host name).
    pub name: Option<String>,
    /// Stable id (default: from the state file, created on first start).
    pub id: Option<String>,
    pub key: Option<String>,
    /// Offer only these devices (cards and inputs). Local flags can only restrict.
    pub only: Vec<String>,
    /// Single-card mode: offer exactly this card (any ALSA name, `default`, `virtual`).
    pub single: Option<String>,
    /// Also list ALSA plugin aliases.
    pub all_devices: bool,
    /// Offer audio inputs (line in, microphones).
    pub inputs: bool,
    /// Offer system sound (what this machine plays), if a capture tool is installed.
    pub system_sound: bool,
    /// Don't tell the server what the media player plays while the system sound is sent.
    pub no_media_info: bool,
    /// Card audio format to ask for when the server has no preference.
    pub format: Option<String>,
    /// State file (stable id, last server).
    pub state: Option<PathBuf>,
    /// A screen shows Hearth: write the page it should open here (server address, web port,
    /// this bridge's zone), whenever it changes.
    pub kiosk_url_file: Option<PathBuf>,
    /// This bridge controls the screen: write its wanted state here (on/off, rotation,
    /// brightness; see [`screen`]), as the server sets it.
    pub display_file: Option<PathBuf>,
    /// The server may restart or shut down this machine: run this command with `reboot` or
    /// `poweroff` as its argument.
    pub power_cmd: Option<String>,
    /// The server may update this bridge: new builds are staged here (see [`update`]); whatever
    /// starts the bridge has to run `DIR/hearth-bridge` when it exists.
    pub update_dir: Option<PathBuf>,
    /// Buttons, a rotary knob, an IR remote and media keys on this machine control its zone
    /// (see [`keys`]).
    pub controls: bool,
}

/// The connection to the server right now (for controls, which come from other threads).
static CURRENT: Mutex<Option<Arc<Shared>>> = Mutex::new(None);

/// Saved between runs.
#[derive(Debug, Default, serde::Serialize, serde::Deserialize)]
struct State {
    id: String,
    #[serde(default)]
    server: Option<String>,
}

fn state_path(opts: &Options) -> PathBuf {
    if let Some(p) = &opts.state {
        return p.clone();
    }
    let base = std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/state")))
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("hearth-bridge").join("state.json")
}

fn load_state(path: &PathBuf) -> State {
    std::fs::read_to_string(path).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

fn save_state(path: &PathBuf, st: &State) {
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Err(e) = std::fs::write(path, serde_json::to_string_pretty(st).unwrap_or_default()) {
        tracing::warn!("can't save {}: {e}", path.display());
    }
}

/// A new stable id: host name plus a few random-ish hex digits (time and pid).
fn new_id(host: &str) -> String {
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    let mix = (t as u64) ^ ((std::process::id() as u64) << 32);
    let h: String = host.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').take(40).collect();
    format!("{}-{:06x}", if h.is_empty() { "bridge" } else { &h }, mix.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 40)
}

/// Run the bridge until the process is stopped: connect, serve, reconnect.
pub fn run(opts: Options) -> ! {
    let host = hearth_core::hostname("bridge");
    let path = state_path(&opts);
    let mut state = load_state(&path);
    let id = match &opts.id {
        Some(i) => i.clone(),
        None => {
            if state.id.is_empty() {
                state.id = new_id(&host);
                save_state(&path, &state);
                tracing::info!("bridge id {} (saved in {})", state.id, path.display());
            }
            state.id.clone()
        }
    };
    let name = opts.name.clone().unwrap_or_else(|| host.split('.').next().unwrap_or(&host).to_string());
    tracing::info!("bridge \"{name}\" ({id})");
    if let Some(f) = &opts.display_file {
        screen::start(f.clone());
    }
    if let Some(d) = &opts.update_dir {
        update::start(d);
    }
    if opts.controls {
        keys::on_event(|e| {
            let Some(c) = keys::control_for(e) else { return };
            match CURRENT.lock().clone() {
                Some(sh) => {
                    tracing::info!("control: {}{}", c.action, if c.steps != 0 { format!(" {:+}", c.steps) } else { String::new() });
                    let _ = sh.send(&Msg::Control(c));
                }
                None => tracing::info!("control {} ignored: not connected to the server", c.action),
            }
        });
    }
    loop {
        let server = opts.server.clone();
        let addr = client::resolve(server.as_deref()).or_else(|e| match (&server, &state.server) {
            // Broadcast found nothing: try where the server was last time.
            (None, Some(last)) => client::resolve(Some(last)).map_err(|_| e),
            _ => Err(e),
        });
        match addr.and_then(|a| {
            if opts.server.is_none() && state.server.as_deref() != Some(&a.to_string()) {
                state.server = Some(a.to_string());
                save_state(&path, &state);
            }
            session(a, &opts, &id, &name)
        }) {
            Ok(()) => tracing::info!("server closed the connection; reconnecting in 3 s"),
            Err(e) => tracing::warn!("{e:#}; retrying in 3 s"),
        }
        std::thread::sleep(Duration::from_secs(3));
    }
}

/// Everything a session shares between its threads.
struct Shared {
    addr: SocketAddr,
    opts: Options,
    id: String,
    writer: Mutex<TcpStream>,
    offset: Arc<AtomicI64>,
    synced: Arc<AtomicBool>,
    running: AtomicBool,
    /// The device list as last sent (input indices refer to it).
    sent: Mutex<proto::Devices>,
    /// Capture details of the listed inputs.
    inputs: Mutex<HashMap<String, InputDevice>>,
    config: Mutex<proto::BridgeConfig>,
    cards: Mutex<HashMap<String, CardHandle>>,
    captures: Mutex<HashMap<String, CaptureHandle>>,
    /// Card mixers in use for Hearth's volume (only while the server asks for it).
    controls: Mutex<HashMap<String, mixer::Control>>,
    /// Each card's mixer, looked up once (finding the system mixer runs a command).
    mixers: Mutex<HashMap<String, Option<Mixer>>>,
    /// The media-player watcher runs (while the system sound is sent).
    meta_watch: AtomicBool,
}

impl Shared {
    fn send(&self, m: &Msg) -> Result<()> {
        proto::write_msg(&mut *self.writer.lock(), m)?;
        Ok(())
    }

    /// Server time now (local clock + offset).
    fn server_now(&self) -> i64 {
        clock::now_ns() + self.offset.load(Ordering::Relaxed)
    }

    fn allowed(&self, dev: &str) -> bool {
        self.opts.only.is_empty() || self.opts.only.iter().any(|o| o == dev)
    }
}

/// The devices this bridge offers now, after the local restrictions.
fn listing(sh: &Shared, max_rates: &mut HashMap<String, u32>) -> (proto::Devices, HashMap<String, InputDevice>) {
    let opts = &sh.opts;
    let mut rate = |dev: &str| *max_rates.entry(dev.to_string()).or_insert_with(|| playback::max_rate(dev));
    let control = |dev: &str| sh.mixers.lock().entry(dev.to_string()).or_insert_with(|| Mixer::find(dev)).as_ref().map(Mixer::describe);
    let outputs: Vec<proto::OutputDevice> = match &opts.single {
        Some(dev) => {
            let name = devices::outputs(true).into_iter().find(|d| &d.id == dev).map(|d| d.name).unwrap_or_else(|| dev.clone());
            vec![proto::OutputDevice { dev: dev.clone(), name, max_rate: rate(dev), volume_control: control(dev) }]
        }
        None => devices::outputs(opts.all_devices)
            .into_iter()
            .filter(|d| sh.allowed(&d.id))
            .map(|d| proto::OutputDevice { max_rate: rate(&d.id), volume_control: control(&d.id), dev: d.id, name: d.name })
            .collect(),
    };
    let mut inputs = Vec::new();
    let mut details = HashMap::new();
    if opts.system_sound && system_sound::available() && (opts.single.is_some() || sh.allowed("system")) {
        inputs.push(proto::InputDevice {
            dev: "system".into(),
            name: "System sound".into(),
            kind: "system".into(),
            rate: system_sound::RATE,
            channels: system_sound::CHANNELS,
            bits: Some(16),
        });
    }
    if opts.inputs && opts.single.is_none() {
        for d in devices::inputs(opts.all_devices).into_iter().filter(|d| sh.allowed(&d.id)) {
            inputs.push(proto::InputDevice { dev: d.id.clone(), name: d.name.clone(), kind: "input".into(), rate: d.rate, channels: d.channels, bits: d.bits });
            details.insert(d.id.clone(), d);
        }
    }
    (proto::Devices { outputs, inputs }, details)
}

/// Send the device list if it changed (`first`: always; an empty list is news to the server
/// too, it answers with the configuration and what the screen shows).
fn send_devices(sh: &Shared, max_rates: &mut HashMap<String, u32>, first: bool) -> Result<bool> {
    let (list, details) = listing(sh, max_rates);
    {
        let mut sent = sh.sent.lock();
        if *sent == list && !first {
            return Ok(false);
        }
        *sh.inputs.lock() = details;
        *sent = list.clone();
    }
    sh.send(&Msg::Devices(list))?;
    Ok(true)
}

/// Write the page the screen should show (atomically: the kiosk watches the file).
fn write_kiosk_url(sh: &Shared, k: &proto::Kiosk) {
    let Some(path) = &sh.opts.kiosk_url_file else { return };
    let host = match sh.addr.ip() {
        std::net::IpAddr::V6(ip) => format!("[{ip}]"),
        ip => ip.to_string(),
    };
    let url = format!("http://{host}:{}{}\n", k.http_port, k.path);
    if std::fs::read_to_string(path).is_ok_and(|old| old == url) {
        return;
    }
    let tmp = path.with_extension("tmp");
    let res = (|| -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(&tmp, &url)?;
        std::fs::rename(&tmp, path)
    })();
    match res {
        Ok(()) => tracing::info!("screen: {}", url.trim().split("token=").next().unwrap_or("")),
        Err(e) => tracing::warn!("writing {}: {e}", path.display()),
    }
}

/// What else this machine offers the server (Hello `features`).
fn features(opts: &Options) -> Vec<String> {
    let mut f = Vec::new();
    if opts.display_file.is_some() {
        f.push("display".to_string());
        if screen::has_backlight() {
            f.push("brightness".to_string());
        }
    }
    if opts.power_cmd.is_some() {
        f.push("power".to_string());
    }
    if opts.update_dir.is_some() {
        f.push("update".to_string());
    }
    if opts.controls {
        f.push("controls".to_string());
    }
    f
}

/// Restart or shut down this machine, as the server asked.
fn power(opts: &Options, p: &proto::Power) {
    let Some(cmd) = &opts.power_cmd else {
        tracing::warn!("server asked to {}, but no --power-cmd is set", p.action);
        return;
    };
    if p.action != "reboot" && p.action != "poweroff" {
        tracing::warn!("unknown power action {:?}", p.action);
        return;
    }
    tracing::info!("server asked to {}: running {cmd} {}", p.action, p.action);
    match std::process::Command::new(cmd).arg(&p.action).status() {
        Ok(st) if st.success() => {}
        Ok(st) => tracing::warn!("{cmd} {}: {st}", p.action),
        Err(e) => tracing::warn!("{cmd}: {e}"),
    }
}

/// One control connection, until it closes.
fn session(addr: SocketAddr, opts: &Options, id: &str, name: &str) -> Result<()> {
    let stream = client::connect(addr)?;
    let hello = Hello {
        protocol: proto::VERSION,
        id: id.to_string(),
        name: name.to_string(),
        version: update::version(),
        max_rate: 0,
        capture: false,
        playback: false,
        format: None,
        kind: Some("bridge".into()),
        key: opts.key.clone(),
        parent: None,
        device: None,
        host: client::machine_id(),
        kiosk: opts.kiosk_url_file.is_some(),
        features: features(opts),
        arch: Some(std::env::consts::ARCH.to_string()),
    };
    proto::write_msg(&mut &stream, &Msg::Hello(hello))?;
    let sh = Arc::new(Shared {
        addr,
        opts: opts.clone(),
        id: id.to_string(),
        writer: Mutex::new(stream.try_clone()?),
        offset: Arc::new(AtomicI64::new(0)),
        synced: Arc::new(AtomicBool::new(false)),
        running: AtomicBool::new(true),
        sent: Mutex::new(proto::Devices::default()),
        inputs: Mutex::new(HashMap::new()),
        config: Mutex::new(proto::BridgeConfig::default()),
        cards: Mutex::new(HashMap::new()),
        captures: Mutex::new(HashMap::new()),
        controls: Mutex::new(HashMap::new()),
        mixers: Mutex::new(HashMap::new()),
        meta_watch: AtomicBool::new(false),
    });

    *CURRENT.lock() = Some(sh.clone());

    // Time sync: a fast burst at the start, then once a second. Doubles as keepalive.
    {
        let sh = sh.clone();
        std::thread::Builder::new().name("timesync".into()).spawn(move || {
            let mut n = 0u32;
            while sh.running.load(Ordering::Relaxed) {
                if sh.send(&Msg::TimeReq { t1: clock::now_ns() }).is_err() {
                    break;
                }
                n += 1;
                std::thread::sleep(Duration::from_millis(if n < 20 { 50 } else { 1000 }));
            }
        })?;
    }

    let result = (|| -> Result<()> {
        let mut reader = BufReader::new(stream.try_clone()?);
        let mut ts = TimeSync::new();
        let mut max_rates = HashMap::new();
        loop {
            match proto::read_msg(&mut reader)? {
                Msg::Welcome { server } => {
                    tracing::info!("connected to \"{server}\"");
                    if let Some(failed) = sh.opts.update_dir.as_deref().and_then(update::confirm) {
                        let _ = sh.send(&Msg::UpdateStatus(proto::UpdateStatus {
                            version: failed,
                            state: "failed".into(),
                            message: format!("the new build didn't start; back to {}", update::version()),
                        }));
                    }
                    send_devices(&sh, &mut max_rates, true)?;
                    spawn_device_watch(sh.clone(), max_rates.clone());
                }
                Msg::TimeResp { t1, t2, t3 } => {
                    if let Some((rtt, off)) = ts.add(t1, t2, t3, clock::now_ns()) {
                        let prev = sh.offset.swap(off, Ordering::Relaxed);
                        if !sh.synced.swap(true, Ordering::Relaxed) {
                            tracing::info!("clock synced: rtt {:.3} ms", rtt as f64 / 1e6);
                        } else if (off - prev).abs() > 1_000_000 {
                            tracing::debug!("offset moved {:.3} ms", (off - prev) as f64 / 1e6);
                        }
                    }
                }
                Msg::BridgeConfig(cfg) => {
                    if let Some(d) = cfg.display.clone() {
                        screen::configure(d);
                    }
                    apply_config(&sh, cfg)
                }
                Msg::Kiosk(k) => write_kiosk_url(&sh, &k),
                Msg::Activity(a) => screen::set_playing(a.playing),
                Msg::Power(p) => power(&sh.opts, &p),
                Msg::Update(u) => match &sh.opts.update_dir {
                    Some(dir) => {
                        let (sh2, dir) = (sh.clone(), dir.clone());
                        let _ = std::thread::Builder::new().name("update".into()).spawn(move || {
                            update::apply(sh2.addr, &dir, &u, |state, message| {
                                let _ = sh2.send(&Msg::UpdateStatus(proto::UpdateStatus { version: u.version.clone(), state: state.into(), message }));
                            })
                        });
                    }
                    None => tracing::warn!("server offered update {}, but no --update-dir is set", u.version),
                },
                Msg::Volume(v) => match sh.controls.lock().get(&v.dev) {
                    Some(c) => c.set(Level { volume: v.volume.min(100), muted: v.muted }),
                    None => tracing::debug!("volume for {} ignored: Hearth doesn't use its mixer", v.dev),
                },
                Msg::InputStart(st) => start_input(&sh, st),
                Msg::InputStop { dev } => {
                    if sh.captures.lock().remove(&dev).is_some() {
                        tracing::info!("stopped sending {}", if dev == "system" { "system audio".to_string() } else { dev });
                    }
                }
                Msg::Ping => {}
                other => tracing::debug!("unexpected {other:?}"),
            }
        }
    })();
    sh.running.store(false, Ordering::Relaxed);
    {
        let mut cur = CURRENT.lock();
        if cur.as_ref().is_some_and(|c| Arc::ptr_eq(c, &sh)) {
            *cur = None;
        }
    }
    screen::set_playing(false);
    sh.captures.lock().clear();
    sh.controls.lock().clear();
    for (_, c) in sh.cards.lock().drain() {
        c.stop();
    }
    let _ = stream.shutdown(std::net::Shutdown::Both);
    result
}

/// Cards and inputs plugged in or removed: send the new list (the server answers with a config).
fn spawn_device_watch(sh: Arc<Shared>, mut max_rates: HashMap<String, u32>) {
    let _ = std::thread::Builder::new().name("devices".into()).spawn(move || {
        while sh.running.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_secs(3));
            if !sh.running.load(Ordering::Relaxed) {
                break;
            }
            match send_devices(&sh, &mut max_rates, false) {
                Ok(true) => {
                    let (cards, inputs) = {
                        let sent = sh.sent.lock();
                        (sent.outputs.len(), sent.inputs.len())
                    };
                    tracing::info!("devices changed: {cards} card(s), {inputs} input(s)");
                }
                Ok(false) => {}
                Err(_) => break,
            }
        }
    });
}

// ---------- cards ----------

struct CardHandle {
    stop: Arc<AtomicBool>,
    stream: Arc<Mutex<Option<TcpStream>>>,
    format: Option<String>,
    /// The format the card's thread asks for when it (re)connects.
    reconnect_format: Arc<Mutex<Option<String>>>,
}

impl CardHandle {
    fn stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(s) = self.stream.lock().take() {
            let _ = s.shutdown(std::net::Shutdown::Both);
        }
    }
}

/// Follow the server's configuration: open the cards that are on, close the others. Inputs
/// that were switched off stop sending.
fn apply_config(sh: &Arc<Shared>, cfg: proto::BridgeConfig) {
    let listed: Vec<String> = sh.sent.lock().outputs.iter().map(|o| o.dev.clone()).collect();
    {
        let mut cards = sh.cards.lock();
        for dev in &listed {
            let want = cfg.outputs.get(dev).filter(|c| c.enabled);
            let format = want.and_then(|c| c.format.clone()).or_else(|| sh.opts.format.clone());
            match (want, cards.get_mut(dev)) {
                (Some(_), Some(h)) if !h.stop.load(Ordering::SeqCst) => {
                    // The server switches a playing card's format itself; a later reconnect
                    // asks for the new one.
                    if h.format != format {
                        tracing::info!("card {dev}: format {}", format.as_deref().unwrap_or("f32"));
                        h.format = format;
                        *h.reconnect_format.lock() = h.format.clone();
                    }
                }
                (Some(_), existing) => {
                    if let Some(h) = existing {
                        h.stop();
                    }
                    tracing::info!("card on: {dev}{}", format.as_deref().map(|f| format!(" ({f})")).unwrap_or_default());
                    let h = start_card(sh.clone(), dev.clone(), format);
                    cards.insert(dev.clone(), h);
                }
                (None, Some(_)) => {
                    tracing::info!("card off: {dev}");
                    if let Some(h) = cards.remove(dev) {
                        h.stop();
                    }
                }
                (None, None) => {}
            }
        }
        // Cards no longer listed.
        let gone: Vec<String> = cards.keys().filter(|d| !listed.contains(d)).cloned().collect();
        for d in gone {
            if let Some(h) = cards.remove(&d) {
                h.stop();
            }
        }
    }
    apply_volume(sh, &cfg, &listed);
    let off: Vec<String> = sh.captures.lock().keys().filter(|d| !cfg.inputs.get(*d).is_some_and(|c| c.enabled)).cloned().collect();
    for d in off {
        sh.captures.lock().remove(&d);
    }
    *sh.config.lock() = cfg;
}

/// Start using a card's mixer for Hearth's volume where the server asks for it (reporting
/// its level now and whenever it's changed on this machine), and leave the others alone.
fn apply_volume(sh: &Arc<Shared>, cfg: &proto::BridgeConfig, listed: &[String]) {
    let mut controls = sh.controls.lock();
    controls.retain(|dev, _| listed.contains(dev) && cfg.outputs.get(dev).is_some_and(|c| c.enabled && c.device_volume));
    for dev in listed {
        if controls.contains_key(dev) || !cfg.outputs.get(dev).is_some_and(|c| c.enabled && c.device_volume) {
            continue;
        }
        let Some(m) = sh.mixers.lock().get(dev).cloned().flatten() else { continue };
        let desc = m.describe();
        let report = {
            let (sh, dev) = (sh.clone(), dev.clone());
            move |l: Level| {
                let _ = sh.send(&Msg::Volume(proto::Volume { dev: dev.clone(), volume: l.volume, muted: l.muted }));
            }
        };
        match mixer::Control::start(m, Duration::from_secs(1), report.clone()) {
            Ok((c, first)) => {
                tracing::info!("card {dev}: Hearth's volume moves its {desc} (now {}%{})", first.volume, if first.muted { ", muted" } else { "" });
                report(first);
                controls.insert(dev.clone(), c);
            }
            Err(e) => tracing::warn!("card {dev}: can't use its {desc}: {e:#}"),
        }
    }
}

fn start_card(sh: Arc<Shared>, dev: String, format: Option<String>) -> CardHandle {
    let stop = Arc::new(AtomicBool::new(false));
    let stream = Arc::new(Mutex::new(None));
    let reconnect_format = Arc::new(Mutex::new(format.clone()));
    let h = CardHandle { stop: stop.clone(), stream: stream.clone(), format, reconnect_format: reconnect_format.clone() };
    let _ = std::thread::Builder::new().name(format!("card-{dev}")).spawn(move || {
        let max_rate = sh.sent.lock().outputs.iter().find(|o| o.dev == dev).map(|o| o.max_rate).unwrap_or(0);
        let mut backoff = Duration::from_millis(300);
        while !stop.load(Ordering::SeqCst) && sh.running.load(Ordering::Relaxed) {
            let format = reconnect_format.lock().clone();
            match card_session(&sh, &dev, format.as_deref(), max_rate, &stop, &stream) {
                Ok(()) => backoff = Duration::from_millis(300),
                Err(e) => {
                    if !stop.load(Ordering::SeqCst) {
                        tracing::debug!("card {dev}: {e:#}");
                    }
                    // A card that can't be opened (HDMI without a screen, in use elsewhere)
                    // keeps failing: try less and less often, up to every 30 s.
                    backoff = (backoff * 2).min(Duration::from_secs(30));
                }
            }
            if stop.load(Ordering::SeqCst) {
                break;
            }
            // Closed by the server (renamed, format changed) or refused for now: try again.
            std::thread::sleep(backoff);
        }
    });
    h
}

/// One card connection: play what the server sends, in sync, until it closes.
fn card_session(sh: &Arc<Shared>, dev: &str, format: Option<&str>, max_rate: u32, stop: &AtomicBool, slot: &Mutex<Option<TcpStream>>) -> Result<()> {
    let stream = client::connect(sh.addr)?;
    *slot.lock() = Some(stream.try_clone()?);
    if stop.load(Ordering::SeqCst) {
        return Ok(());
    }
    let hello = Hello {
        protocol: proto::VERSION,
        id: format!("{}/{dev}", sh.id),
        name: dev.to_string(),
        version: update::version(),
        max_rate,
        capture: false,
        playback: true,
        format: format.map(str::to_string),
        kind: None,
        key: sh.opts.key.clone(),
        parent: Some(sh.id.clone()),
        device: Some(dev.to_string()),
        host: None,
        kiosk: false,
        features: Vec::new(),
        arch: None,
    };
    let writer = Arc::new(Mutex::new(stream.try_clone()?));
    proto::write_msg(&mut *writer.lock(), &Msg::Hello(hello))?;
    let sink = Arc::new(Mutex::new(LocalSink::new(dev.to_string(), clock::with_offset(sh.offset.clone()))));
    let alive = Arc::new(AtomicBool::new(true));
    // Keepalive and playback health every 2 s (card connections don't do time sync).
    {
        let (writer, sink, alive) = (writer.clone(), sink.clone(), alive.clone());
        std::thread::Builder::new().name("card-status".into()).spawn(move || {
            while alive.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_secs(2));
                let stats = sink.lock().stats();
                let mut w = writer.lock();
                if proto::write_msg(&mut *w, &Msg::Status(stats)).is_err() || w.flush().is_err() {
                    break;
                }
            }
        })?;
    }
    let result = (|| -> Result<()> {
        let mut reader = BufReader::new(stream.try_clone()?);
        let mut configured = false;
        let mut welcomed = false;
        loop {
            let msg = match proto::read_msg(&mut reader) {
                Ok(m) => m,
                Err(e) if !welcomed => bail!("refused: {e}"),
                Err(_) => return Ok(()),
            };
            match msg {
                Msg::Welcome { .. } => {
                    welcomed = true;
                    tracing::info!("card {dev} playing for the server");
                }
                Msg::Configure { rate, channels } => {
                    tracing::info!("card {dev}: stream {rate} Hz, {channels} ch");
                    sink.lock().configure(Format { rate, channels })?;
                    configured = true;
                }
                m @ (Msg::Audio { .. } | Msg::AudioS16 { .. } | Msg::AudioS24 { .. } | Msg::AudioFlac { .. }) => {
                    let Some((play_at, samples)) = proto::audio_f32(m) else {
                        tracing::warn!("undecodable audio message skipped");
                        continue;
                    };
                    if configured && sh.synced.load(Ordering::Relaxed) {
                        sink.lock().write(play_at, &samples)?;
                    }
                }
                Msg::Flush => sink.lock().flush(),
                _ => {}
            }
        }
    })();
    alive.store(false, Ordering::Relaxed);
    slot.lock().take();
    let _ = stream.shutdown(std::net::Shutdown::Both);
    result
}

// ---------- what the desktop's media player plays (InputMeta) ----------

/// While the system sound is sent: tell the server what the media player plays (MPRIS),
/// when it changes and every 30 s; clear it when sending stops.
fn watch_media(sh: &Arc<Shared>) {
    if sh.meta_watch.swap(true, Ordering::SeqCst) {
        return;
    }
    let sh = sh.clone();
    let _ = std::thread::Builder::new().name("media-info".into()).spawn(move || {
        let mut last: Option<proto::InputMeta> = None;
        let mut sent_at = std::time::Instant::now();
        let mut art_cache: Option<(String, Option<String>)> = None;
        while sh.running.load(Ordering::Relaxed) && sh.captures.lock().contains_key("system") {
            let m = match mpris::now_playing() {
                Some(t) => {
                    let (art_url, art) = match t.art_url.as_deref() {
                        Some(u) if u.starts_with("http://") || u.starts_with("https://") => (Some(u.to_string()), None),
                        Some(u) if u.starts_with("file://") => {
                            if art_cache.as_ref().is_none_or(|(k, _)| k != u) {
                                art_cache = Some((u.to_string(), mpris::local_art(u).map(|d| hearth_core::b64::encode(&d))));
                            }
                            (None, art_cache.as_ref().and_then(|(_, a)| a.clone()))
                        }
                        _ => (None, None),
                    };
                    proto::InputMeta {
                        dev: "system".into(),
                        title: t.title,
                        artist: t.artist,
                        album: t.album,
                        duration_ms: t.duration_ms,
                        position_ms: t.position_ms,
                        playing: t.playing,
                        art_url,
                        art,
                        source: Some("mpris".into()),
                        player: Some(t.player),
                        mbid: None,
                    }
                }
                None => proto::InputMeta { dev: "system".into(), ..Default::default() },
            };
            let same = |a: &proto::InputMeta, b: &proto::InputMeta| a.title == b.title && a.artist == b.artist && a.album == b.album && a.playing == b.playing && a.art_url == b.art_url && a.art.is_some() == b.art.is_some() && a.player == b.player;
            // a jump in position (seeking) is a change too
            let jumped = last.as_ref().is_some_and(|l| {
                let expected = l.position_ms.map(|p| p + if l.playing { sent_at.elapsed().as_millis() as u64 } else { 0 });
                matches!((expected, m.position_ms), (Some(e), Some(p)) if e.abs_diff(p) > 3000)
            });
            let refresh = !m.title.is_empty() && sent_at.elapsed() >= Duration::from_secs(30);
            if last.as_ref().is_none_or(|l| !same(l, &m)) || jumped || refresh {
                if last.is_some() || !m.title.is_empty() {
                    let _ = sh.send(&Msg::InputMeta(m.clone()));
                }
                sent_at = std::time::Instant::now();
                last = Some(m);
            }
            std::thread::sleep(Duration::from_secs(2));
        }
        if last.is_some_and(|l| !l.title.is_empty()) {
            let _ = sh.send(&Msg::InputMeta(proto::InputMeta { dev: "system".into(), ..Default::default() }));
        }
        sh.meta_watch.store(false, Ordering::SeqCst);
    });
}

// ---------- inputs ----------

/// A running input capture; stops when dropped.
enum CaptureHandle {
    System(std::process::Child),
    Input(#[allow(dead_code)] input::Capture),
}

impl Drop for CaptureHandle {
    fn drop(&mut self) {
        if let CaptureHandle::System(c) = self {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

fn start_input(sh: &Arc<Shared>, st: proto::InputStart) {
    let dev = st.dev.clone();
    let enabled = sh.config.lock().inputs.get(&dev).is_some_and(|c| c.enabled);
    let index = sh.sent.lock().inputs.iter().position(|i| i.dev == dev);
    let Some(index) = index.filter(|_| enabled) else {
        tracing::warn!("server asked for input {dev}, which isn't offered or is off");
        return;
    };
    let format = match st.format.as_str() {
        "s16" => SampleFormat::S16,
        "s24" => SampleFormat::S24,
        "flac" => SampleFormat::Flac,
        _ => SampleFormat::F32,
    };
    sh.captures.lock().remove(&dev); // restart cleanly
    match open_capture(sh, &dev, index as u16, format, st.rate, st.channels) {
        Ok(h) => {
            tracing::info!("sending {} to the server ({})", if dev == "system" { "system audio".to_string() } else { dev.clone() }, format.name());
            let system = dev == "system";
            sh.captures.lock().insert(dev, h);
            if system && !sh.opts.no_media_info {
                watch_media(sh);
            }
        }
        Err(e) => tracing::warn!("cannot capture {dev}: {e:#}"),
    }
}

fn open_capture(sh: &Arc<Shared>, dev: &str, index: u16, format: SampleFormat, rate: u32, channels: u16) -> Result<CaptureHandle> {
    let sender = {
        let sh = sh.clone();
        let mut frames = 0u64;
        move |chunk: &[f32]| -> bool {
            let msg = proto::input_data(index, format, sh.server_now(), chunk, channels, rate, frames);
            frames += (chunk.len() / channels.max(1) as usize) as u64;
            sh.running.load(Ordering::Relaxed) && sh.send(&msg).is_ok()
        }
    };
    if dev == "system" {
        if rate != system_sound::RATE || channels != system_sound::CHANNELS {
            bail!("system sound is {} Hz stereo, not {rate} Hz/{channels} ch", system_sound::RATE);
        }
        let mut child = system_sound::spawn_system_capture()?;
        let stdout = child.stdout.take().ok_or_else(|| anyhow!("capture has no stdout"))?;
        let mut sender = sender;
        std::thread::Builder::new().name("capture".into()).spawn(move || system_sound::read_chunks(stdout, |c| sender(c)))?;
        return Ok(CaptureHandle::System(child));
    }
    let d = sh.inputs.lock().get(dev).cloned().ok_or_else(|| anyhow!("unknown input {dev}"))?;
    if d.rate != rate || d.channels != channels {
        bail!("{dev} is {} Hz/{} ch, the server asked for {rate} Hz/{channels} ch", d.rate, d.channels);
    }
    let cap = input::open(&d, sender, move || tracing::warn!("input stopped by itself (unplugged?)"))?;
    Ok(CaptureHandle::Input(cap))
}

/// Sound cards and inputs as `--list-devices` prints them.
pub fn print_devices(all: bool) {
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "Sound cards:");
    let _ = writeln!(out, "  {:<40} default system output", "default");
    for d in devices::outputs(all) {
        let _ = writeln!(out, "  {:<40} {}", d.id, d.name);
    }
    let _ = writeln!(out, "Audio inputs:");
    for d in devices::inputs(all) {
        let bits = d.bits.map(|b| format!(", {b}-bit")).unwrap_or_default();
        let _ = writeln!(out, "  {:<40} {} ({} Hz, {} ch{bits})", d.id, d.name, d.rate, d.channels);
    }
    let _ = writeln!(out, "System sound: {}", if system_sound::available() { "available (pw-record or parec)" } else { "not available (needs pw-record or parec)" });
}
