//! Hearth's Spotify Connect devices: one per chosen speaker (output), each a hidden browser
//! running Spotify's Web Playback SDK on Hearth's player page (`web/spotify/player.html`).
//!
//! - **Which:** Settings → Streaming and radio → Spotify picks speakers and names ("Hearth – Kitchen"),
//!   kept in the settings database (kv `spotify_devices`). A device is anchored to an output id,
//!   because zone ids change when speakers are grouped.
//! - **Browser:** started with `sh -c` from `spotify_browser` (hearth.toml), Chromium headless
//!   by default; it gets its own profile folder and the player page's address with a secret
//!   per-device key (never logged). It is restarted when it stops, after 1, 2, 4 … 60 s
//!   (back to 1 s after a minute of running).
//! - **Sound:** with `spotify_audio = "pulse"` each device gets a PipeWire/PulseAudio null sink
//!   (`pactl load-module module-null-sink`), the browser plays into it (`PULSE_SINK`), and its
//!   monitor is captured (`parec`). With `"alsa-loopback"` device N plays to
//!   `hw:Loopback,0,N` (`snd-aloop`) and is captured from `hw:Loopback,1,N`.
//! - **Input:** the capture is a live input `spotify:<device>` that any zone can play, marked
//!   protected: Spotify's terms forbid recording, so the recorder refuses it.
//! - **Login:** devices only run while the Spotify account is connected; the page gets its
//!   tokens from Hearth over its WebSocket ([`crate::spotify::web::socket`]).

use std::collections::HashMap;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow, bail};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use tokio::sync::{mpsc, watch};

use crate::capture::{self, Backend, LoopRule, Source};
use crate::settings::Settings;
use crate::spotify::account::Account;

const KV: &str = "spotify_devices";
/// How many devices at most (each is a browser: 150–250 MB; `snd-aloop` has 8 substreams).
pub const MAX_DEVICES: usize = 8;
const SINK_PREFIX: &str = "hearth_spotify_";

/// How sound gets from a device's browser to Hearth.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Audio {
    Pulse,
    AlsaLoopback,
}

/// How devices are started (from hearth.toml).
#[derive(Debug, Clone)]
pub struct Launch {
    /// Browser command template; `None`: Chromium headless found on the PATH.
    pub browser: Option<String>,
    pub audio: Audio,
    /// Capture command template; `None`: parec / arecord.
    pub capture: Option<String>,
    /// pactl command (may carry arguments).
    pub pactl: String,
    /// Where the player page is, e.g. "http://127.0.0.1:9330".
    pub page_base: String,
    /// Parent folder of the browsers' profiles.
    pub profiles: PathBuf,
}

impl Launch {
    pub fn from_config(cfg: &crate::config::Config) -> Self {
        let audio = if cfg.spotify_audio.eq_ignore_ascii_case("alsa-loopback") { Audio::AlsaLoopback } else { Audio::Pulse };
        let (host, port) = cfg.listen.rsplit_once(':').unwrap_or(("127.0.0.1", "9330"));
        let host = match host.trim_start_matches('[').trim_end_matches(']') {
            "" | "0.0.0.0" | "::" => "127.0.0.1".to_string(),
            h if h.contains(':') => format!("[{h}]"),
            h => h.to_string(),
        };
        let data = cfg.database.parent().filter(|p| !p.as_os_str().is_empty()).map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
        Self {
            browser: cfg.spotify_browser.clone().filter(|s| !s.trim().is_empty()),
            audio,
            capture: cfg.spotify_capture.clone().filter(|s| !s.trim().is_empty()),
            pactl: cfg.spotify_pactl.clone(),
            page_base: format!("http://{host}:{port}"),
            profiles: data.join("spotify-browser"),
        }
    }
}

/// A device as chosen in the settings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceConf {
    /// The speaker it plays on (output id).
    pub output: String,
    /// Its name in the Spotify app.
    pub name: String,
}

/// What the settings page shows for a device.
#[derive(Debug, Clone, Serialize)]
pub struct DeviceStatus {
    pub id: String,
    pub output: String,
    pub name: String,
    /// "waiting" (no Spotify login), "starting", "running" (the browser runs), "ready" (the
    /// Spotify app lists it), "restarting" (after the browser stopped), "error".
    pub state: &'static str,
    pub error: Option<String>,
    /// How often the browser was started again.
    pub restarts: u32,
    /// Its live input.
    pub input: String,
    /// Spotify's id for the device, once the SDK made it.
    pub spotify_id: Option<String>,
}

/// Stable short id for a device, from its output.
pub fn device_id(output: &str) -> String {
    let d = ring::digest::digest(&ring::digest::SHA256, output.as_bytes());
    d.as_ref()[..5].iter().map(|b| format!("{b:02x}")).collect()
}

/// Quote a value for `sh -c`.
fn sh_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// Fill a command template's placeholders (each value shell-quoted).
fn fill(template: &str, vals: &[(&str, &str)]) -> String {
    let mut out = template.to_string();
    for (k, v) in vals {
        out = out.replace(&format!("{{{k}}}"), &sh_quote(v));
    }
    out
}

/// The first Chromium-like browser on the PATH.
fn find_browser() -> Option<String> {
    let path = std::env::var_os("PATH")?;
    for name in ["chromium", "chromium-browser", "google-chrome-stable", "google-chrome"] {
        for dir in std::env::split_paths(&path) {
            if dir.join(name).is_file() {
                return Some(name.to_string());
            }
        }
    }
    None
}

/// The default browser command: Chromium headless with autoplay allowed.
fn default_browser(audio: Audio) -> Option<String> {
    let bin = find_browser()?;
    let alsa = if audio == Audio::AlsaLoopback { "--alsa-output-device={alsa} " } else { "" };
    Some(format!("{bin} --headless=new --no-first-run --no-default-browser-check --disable-background-networking --autoplay-policy=no-user-gesture-required --user-data-dir={{profile}} {alsa}{{url}}"))
}

/// Captures one device's sound (raw s16le stereo 48 kHz from a command) into its live input.
struct SinkCapture {
    cmd: String,
    child: Mutex<Option<Child>>,
    generation: Arc<std::sync::atomic::AtomicU64>,
    /// Gain (f32 bits) that undoes the SDK's volume, so the music arrives at full level
    /// ([`crate::spotify::playback`]).
    gain: Arc<std::sync::atomic::AtomicU32>,
}

impl Backend for SinkCapture {
    fn start(&self, src: Arc<Source>) -> Result<()> {
        use std::sync::atomic::Ordering;
        let mut child = Command::new("sh")
            .args(["-c", &format!("exec {}", self.cmd)])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| anyhow!("the capture of {} didn't start: {e}", src.name))?;
        let stdout = child.stdout.take().ok_or_else(|| anyhow!("capture has no stdout"))?;
        let my_gen = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        let generation = self.generation.clone();
        let gain = self.gain.clone();
        *self.child.lock() = Some(child);
        std::thread::Builder::new().name("capture-spotify".into()).spawn(move || {
            let mut scaled: Vec<f32> = Vec::new();
            capture::read_chunks(stdout, |chunk| {
                let g = f32::from_bits(gain.load(Ordering::Relaxed));
                if (g - 1.0).abs() < 1e-4 {
                    src.publish(chunk);
                } else {
                    scaled.clear();
                    scaled.extend(chunk.iter().map(|x| (x * g).clamp(-1.0, 1.0)));
                    src.publish(&scaled);
                }
                generation.load(Ordering::SeqCst) == my_gen
            });
            if generation.load(Ordering::SeqCst) == my_gen {
                src.ended();
            }
        })?;
        Ok(())
    }

    fn stop(&self) {
        self.generation.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        if let Some(mut c) = self.child.lock().take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

impl Drop for SinkCapture {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Run a pactl subcommand; its output.
async fn pactl(launch: &Launch, args: &str) -> Result<String> {
    let out = tokio::process::Command::new("sh").args(["-c", &format!("{} {args}", launch.pactl)]).stdin(Stdio::null()).output().await.map_err(|e| anyhow!("pactl didn't start: {e}"))?;
    if !out.status.success() {
        bail!("pactl {}: {}", args.split_whitespace().next().unwrap_or(""), String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// A device's audio: the sink (pulse) or loopback substream (ALSA).
struct DeviceAudio {
    /// Sink name (pulse).
    sink: String,
    /// pactl module of the sink, to remove it.
    module: Option<u32>,
    /// Loopback devices: (playback, capture).
    alsa: (String, String),
}

async fn create_audio(launch: &Launch, id: &str, slot: usize) -> Result<DeviceAudio> {
    let sink = format!("{SINK_PREFIX}{id}");
    let alsa = (format!("hw:Loopback,0,{slot}"), format!("hw:Loopback,1,{slot}"));
    match launch.audio {
        Audio::AlsaLoopback => Ok(DeviceAudio { sink, module: None, alsa }),
        Audio::Pulse => {
            let out = pactl(launch, &format!("load-module module-null-sink sink_name={sink} rate=48000 channels=2 sink_properties=device.description={sink}"))
                .await
                .map_err(|e| anyhow!("couldn't create the sound sink (needs PipeWire or PulseAudio): {e:#}"))?;
            let module = out.lines().last().and_then(|l| l.trim().parse().ok());
            Ok(DeviceAudio { sink, module, alsa })
        }
    }
}

async fn remove_audio(launch: &Launch, a: &DeviceAudio) {
    if let Some(m) = a.module {
        if let Err(e) = pactl(launch, &format!("unload-module {m}")).await {
            tracing::warn!("Spotify: removing sink {}: {e:#}", a.sink);
        }
    }
}

/// Sinks a previous run left behind (crash, kill): removed at start.
async fn remove_stale_sinks(launch: &Launch) {
    if launch.audio != Audio::Pulse {
        return;
    }
    let Ok(list) = pactl(launch, "list short modules").await else { return };
    for line in list.lines().filter(|l| l.contains(&format!("sink_name={SINK_PREFIX}"))) {
        if let Some(idx) = line.split_whitespace().next().and_then(|i| i.parse::<u32>().ok()) {
            let _ = pactl(launch, &format!("unload-module {idx}")).await;
        }
    }
}

/// One running device.
pub struct Device {
    pub id: String,
    pub conf: DeviceConf,
    /// Secret in the player page's address: only that page gets tokens.
    pub key: String,
    status: Mutex<DeviceStatus>,
    stop: watch::Sender<bool>,
    /// Set once the device stopped and cleaned up (its sink and input gone): a device started
    /// again under the same id (renamed) waits for it.
    finished: watch::Sender<bool>,
    /// Messages to the player page, while it is connected.
    pub(crate) page: Mutex<Option<(u64, mpsc::UnboundedSender<String>)>>,
    /// What Spotify plays here, and the guards of the zone switch-over.
    pub(crate) local: Mutex<crate::spotify::playback::Local>,
    /// Gain undoing the SDK's volume in the capture (f32 bits).
    pub(crate) gain: Arc<std::sync::atomic::AtomicU32>,
    /// Playing a track for a zone's queue (`crate::spotify::queue`).
    pub(crate) driven: Mutex<Option<crate::spotify::queue::Driven>>,
    /// How often the SDK reported the device ready (a reconnect waits for the next one).
    readies: std::sync::atomic::AtomicU64,
}

impl Device {
    /// Its live input.
    pub fn input(&self) -> String {
        format!("spotify:{}", self.id)
    }

    pub fn status(&self) -> DeviceStatus {
        self.status.lock().clone()
    }

    fn set(&self, f: impl FnOnce(&mut DeviceStatus)) {
        f(&mut self.status.lock());
        if let Some(tx) = capture::events_tx() {
            let _ = tx.send(crate::events::Event::SpotifyChanged);
        }
    }

    /// The player page connected: messages for it go to `tx`. Returns a ticket so a page that
    /// was replaced by a newer one doesn't clear the newer one's channel when it goes.
    pub fn page_connected(&self, tx: mpsc::UnboundedSender<String>) -> u64 {
        let mut p = self.page.lock();
        let ticket = p.as_ref().map(|(t, _)| t + 1).unwrap_or(1);
        *p = Some((ticket, tx));
        ticket
    }

    pub fn page_gone(&self, ticket: u64) {
        let mut p = self.page.lock();
        if p.as_ref().is_some_and(|(t, _)| *t == ticket) {
            *p = None;
            drop(p);
            self.set(|s| {
                s.spotify_id = None;
                if s.state == "ready" {
                    s.state = "running";
                }
            });
        }
    }

    /// The SDK made the device (`Some(id)`) or lost it (`None`).
    pub fn sdk_ready(&self, spotify_id: Option<String>) {
        if spotify_id.is_some() {
            self.readies.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
        self.set(|s| {
            s.state = if spotify_id.is_some() { "ready" } else { "running" };
            if spotify_id.is_some() {
                s.error = None;
            }
            s.spotify_id = spotify_id;
        });
    }

    /// Spotify forgot the device (Web API "Device not found") while its page still thinks it is
    /// there, which happens after it sat idle for a while: has the page connect the SDK again
    /// and waits up to `wait` for its next "ready". Returns Spotify's id then. Blocking.
    pub fn reconnect_sdk(&self, wait: Duration) -> Option<String> {
        use std::sync::atomic::Ordering;
        let before = self.readies.load(Ordering::SeqCst);
        tracing::info!("Spotify: {} is unknown to Spotify, connecting it again", self.conf.name);
        self.command(serde_json::json!({ "type": "cmd", "action": "reconnect" }));
        let end = Instant::now() + wait;
        while Instant::now() < end {
            std::thread::sleep(Duration::from_millis(100));
            if self.readies.load(Ordering::SeqCst) > before
                && let Some(id) = self.status().spotify_id
            {
                return Some(id);
            }
        }
        tracing::warn!("Spotify: {} didn't come back within {} s", self.conf.name, wait.as_secs());
        None
    }

    /// Runs a Web API call aimed at this device (`f` gets Spotify's id for it). When Spotify
    /// says it doesn't know the device, it is connected again and the call made once more
    /// (Spotify may take a moment to list it again: up to three tries a second apart).
    pub fn call<T>(&self, sid: &str, f: impl Fn(&str) -> Result<T>) -> Result<T> {
        let e = match f(sid) {
            Err(e) if crate::spotify::webapi::device_missing(&e) => e,
            r => return r,
        };
        let Some(new) = self.reconnect_sdk(Duration::from_secs(15)) else {
            return Err(e.context(format!("{} didn't come back in Spotify; try again in a moment", self.conf.name)));
        };
        let mut last = e;
        for attempt in 0..3 {
            if attempt > 0 {
                std::thread::sleep(Duration::from_secs(1));
            }
            match f(&new) {
                Err(e) if crate::spotify::webapi::device_missing(&e) => last = e,
                r => return r,
            }
        }
        Err(last.context(format!("Spotify still doesn't list {}; try again in a moment", self.conf.name)))
    }

    /// The SDK reported a problem (bad login, no Premium, playback failed).
    pub fn sdk_error(&self, kind: &str, message: &str) {
        let what = match kind {
            "authentication_error" => "Spotify didn't accept the login",
            "account_error" => "Spotify says this account can't play here (Premium is needed)",
            "initialization_error" => "the browser can't play Spotify (it needs Widevine)",
            "playback_error" => "playback failed",
            _ => "error",
        };
        let message: String = message.chars().take(300).collect();
        self.set(|s| s.error = Some(format!("{what}: {message}")));
    }
}

/// All devices.
pub struct Devices {
    pub(crate) settings: Arc<Settings>,
    /// Hearth's zones, once attached ([`Devices::attach`]).
    pub(crate) zones: std::sync::OnceLock<Arc<crate::zone::ZoneManager>>,
    account: Arc<Account>,
    launch: Launch,
    running: Mutex<HashMap<String, Arc<Device>>>,
    /// Sinks left by a previous run were removed (once, before the first device starts).
    cleaned: tokio::sync::OnceCell<()>,
}

fn random_key() -> String {
    use ring::rand::SecureRandom;
    let mut b = [0u8; 24];
    ring::rand::SystemRandom::new().fill(&mut b).expect("system random");
    b.iter().map(|x| format!("{x:02x}")).collect()
}

impl Devices {
    pub fn new(settings: Arc<Settings>, account: Arc<Account>, launch: Launch) -> Arc<Self> {
        Arc::new(Self { settings, zones: std::sync::OnceLock::new(), account, launch, running: Mutex::new(HashMap::new()), cleaned: tokio::sync::OnceCell::new() })
    }

    pub(crate) fn account(&self) -> Arc<Account> {
        self.account.clone()
    }

    pub fn confs(&self) -> Vec<DeviceConf> {
        self.settings.kv(KV).and_then(|j| serde_json::from_str(&j).ok()).unwrap_or_default()
    }

    /// Choose the devices (the whole list), then start and stop browsers to match.
    pub fn set_confs(self: &Arc<Self>, list: Vec<DeviceConf>) -> Result<()> {
        if list.len() > MAX_DEVICES {
            bail!("at most {MAX_DEVICES} Spotify devices (each runs its own browser)");
        }
        let mut seen = std::collections::HashSet::new();
        let mut clean = Vec::new();
        for mut c in list {
            c.name = c.name.trim().to_string();
            c.output = c.output.trim().to_string();
            if c.output.is_empty() {
                bail!("a device needs a speaker");
            }
            if c.name.is_empty() || c.name.chars().count() > 60 || c.name.chars().any(char::is_control) {
                bail!("a device name needs 1 to 60 characters");
            }
            if !seen.insert(c.output.clone()) {
                bail!("a speaker can have only one Spotify device");
            }
            clean.push(c);
        }
        self.settings.set_kv(KV, &serde_json::to_string(&clean)?)?;
        self.reconcile();
        Ok(())
    }

    pub fn get(&self, id: &str) -> Option<Arc<Device>> {
        self.running.lock().get(id).cloned()
    }

    /// Every running device.
    pub fn running_devices(&self) -> Vec<Arc<Device>> {
        self.running.lock().values().cloned().collect()
    }

    /// Every chosen device with its state (devices waiting for the login included).
    pub fn statuses(&self) -> Vec<DeviceStatus> {
        let running = self.running.lock();
        self.confs()
            .into_iter()
            .map(|c| {
                let id = device_id(&c.output);
                running.get(&id).map(|d| d.status()).unwrap_or(DeviceStatus {
                    input: format!("spotify:{id}"),
                    id,
                    output: c.output,
                    name: c.name,
                    state: "waiting",
                    error: None,
                    restarts: 0,
                    spotify_id: None,
                })
            })
            .collect()
    }

    /// Start what should run and stop the rest: the chosen devices, while the account is
    /// connected. A renamed device starts again under its new name.
    pub fn reconcile(self: &Arc<Self>) {
        let want: Vec<DeviceConf> = if self.account.connected() { self.confs() } else { Vec::new() };
        let mut running = self.running.lock();
        let keep: HashMap<String, (usize, DeviceConf)> = want.into_iter().enumerate().map(|(i, c)| (device_id(&c.output), (i, c))).collect();
        let mut stopping: HashMap<String, watch::Receiver<bool>> = HashMap::new();
        running.retain(|id, d| {
            let ok = keep.get(id).is_some_and(|(_, c)| *c == d.conf);
            if !ok {
                d.stop.send_replace(true);
                stopping.insert(id.clone(), d.finished.subscribe());
            }
            ok
        });
        for (id, (slot, conf)) in keep {
            if running.contains_key(&id) {
                continue;
            }
            let (stop, stop_rx) = watch::channel(false);
            let dev = Arc::new(Device {
                id: id.clone(),
                key: random_key(),
                status: Mutex::new(DeviceStatus {
                    id: id.clone(),
                    output: conf.output.clone(),
                    name: conf.name.clone(),
                    state: "starting",
                    error: None,
                    restarts: 0,
                    input: format!("spotify:{id}"),
                    spotify_id: None,
                }),
                conf,
                stop,
                finished: watch::channel(false).0,
                page: Mutex::new(None),
                local: Mutex::new(Default::default()),
                driven: Mutex::new(None),
                readies: std::sync::atomic::AtomicU64::new(0),
                gain: Arc::new(std::sync::atomic::AtomicU32::new(1.0f32.to_bits())),
            });
            let before = stopping.remove(&id);
            running.insert(id, dev.clone());
            let me = self.clone();
            tokio::spawn(async move {
                if let Some(mut b) = before {
                    let _ = b.wait_for(|done| *done).await;
                }
                me.run(dev.clone(), slot, stop_rx).await;
                dev.finished.send_replace(true);
            });
        }
        drop(running);
        if let Some(tx) = capture::events_tx() {
            let _ = tx.send(crate::events::Event::SpotifyChanged);
        }
    }

    /// Stop every device (server shutdown).
    pub fn stop_all(&self) {
        for d in self.running.lock().drain().map(|(_, d)| d) {
            d.stop.send_replace(true);
        }
    }

    /// The address the device's browser opens.
    fn page_url(&self, dev: &Device) -> String {
        format!("{}/spotify/player.html?device={}&key={}", self.launch.page_base, dev.id, dev.key)
    }

    async fn run(self: Arc<Self>, dev: Arc<Device>, slot: usize, mut stop: watch::Receiver<bool>) {
        let launch = &self.launch;
        self.cleaned.get_or_init(|| remove_stale_sinks(launch)).await;
        let audio = loop {
            match create_audio(launch, &dev.id, slot).await {
                Ok(a) => break a,
                Err(e) => {
                    tracing::warn!("Spotify device {}: {e:#}", dev.conf.name);
                    dev.set(|s| {
                        s.state = "error";
                        s.error = Some(format!("{e:#}"));
                    });
                    tokio::select! {
                        _ = tokio::time::sleep(Duration::from_secs(30)) => {}
                        _ = stop.changed() => return,
                    }
                }
            }
        };
        let capture_cmd = match (&launch.capture, launch.audio) {
            (Some(t), _) => fill(t, &[("sink", &audio.sink), ("alsa", &audio.alsa.1)]),
            // a 20 ms latency: parec otherwise sends ~2 s bursts, which overflow the input's backlog
            (None, Audio::Pulse) => fill("parec --device={monitor} --format=s16le --rate=48000 --channels=2 --raw --latency-msec=20", &[("monitor", &format!("{}.monitor", audio.sink))]),
            (None, Audio::AlsaLoopback) => fill("arecord -q -D {alsa} -f S16_LE -r 48000 -c 2 -t raw", &[("alsa", &audio.alsa.1)]),
        };
        let input = format!("spotify:{}", dev.id);
        capture::register(Source::protected(
            input.clone(),
            format!("Spotify ({})", dev.conf.name),
            "Spotify".into(),
            LoopRule::None,
            Box::new(SinkCapture { cmd: capture_cmd, child: Mutex::new(None), generation: Arc::new(std::sync::atomic::AtomicU64::new(0)), gain: dev.gain.clone() }),
        ));
        let profile = launch.profiles.join(&dev.id);
        let _ = std::fs::create_dir_all(&profile);
        let template = launch.browser.clone().or_else(|| default_browser(launch.audio));
        let mut fails: u32 = 0;
        loop {
            if *stop.borrow() {
                break;
            }
            let Some(template) = template.as_deref() else {
                dev.set(|s| {
                    s.state = "error";
                    s.error = Some("no browser found: install Chromium, or set spotify_browser in hearth.toml".into());
                });
                let _ = stop.changed().await;
                break;
            };
            let cmd = fill(template, &[("url", &self.page_url(&dev)), ("profile", &profile.to_string_lossy()), ("sink", &audio.sink), ("alsa", &audio.alsa.0)]);
            dev.set(|s| s.state = "starting");
            let started = Instant::now();
            let mut command = tokio::process::Command::new("sh");
            command.args(["-c", &format!("exec {cmd}")]).env("PULSE_SINK", &audio.sink).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).kill_on_drop(true);
            // the browser goes when Hearth goes (a new start gives every device a new key)
            #[cfg(target_os = "linux")]
            unsafe {
                command.pre_exec(|| {
                    libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM);
                    Ok(())
                });
            }
            let child = command.spawn();
            let why = match child {
                Err(e) => format!("the browser didn't start: {e}"),
                Ok(mut child) => {
                    tracing::info!("Spotify device {}: browser started", dev.conf.name);
                    dev.set(|s| {
                        if s.state == "starting" {
                            s.state = "running";
                        }
                    });
                    tokio::select! {
                        r = child.wait() => match r {
                            Ok(st) => format!("the browser stopped ({st})"),
                            Err(e) => format!("the browser stopped: {e}"),
                        },
                        _ = stop.changed() => {
                            let _ = child.kill().await;
                            break;
                        }
                    }
                }
            };
            fails = if started.elapsed() > Duration::from_secs(60) { 1 } else { fails + 1 };
            let wait = Duration::from_secs((1u64 << (fails - 1).min(6)).min(60));
            tracing::warn!("Spotify device {}: {why}; starting it again in {} s", dev.conf.name, wait.as_secs());
            dev.set(|s| {
                s.state = "restarting";
                s.spotify_id = None;
                s.restarts += 1;
                s.error = Some(format!("{why}; starting it again in {} s", wait.as_secs()));
            });
            tokio::select! {
                _ = tokio::time::sleep(wait) => {}
                _ = stop.changed() => break,
            }
        }
        capture::unregister(&input);
        crate::spotify::playback::forget(&input);
        remove_audio(launch, &audio).await;
        tracing::info!("Spotify device {}: stopped", dev.conf.name);
        if let Some(tx) = capture::events_tx() {
            let _ = tx.send(crate::events::Event::SpotifyChanged);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn templates_quote_their_values() {
        assert_eq!(fill("b --x={profile} {url}", &[("url", "http://h/p?a=1&b=2"), ("profile", "/tmp/it's")]), "b --x='/tmp/it'\\''s' 'http://h/p?a=1&b=2'");
        assert_eq!(device_id("null-1").len(), 10);
        assert_eq!(device_id("null-1"), device_id("null-1"));
        assert_ne!(device_id("null-1"), device_id("null-2"));
    }

    #[test]
    fn page_address_follows_the_listen_address() {
        let mut cfg: crate::config::Config = toml::from_str("").unwrap();
        cfg.listen = "0.0.0.0:9330".into();
        assert_eq!(Launch::from_config(&cfg).page_base, "http://127.0.0.1:9330");
        cfg.listen = "192.168.1.2:8080".into();
        assert_eq!(Launch::from_config(&cfg).page_base, "http://192.168.1.2:8080");
        cfg.listen = "[::]:9330".into();
        assert_eq!(Launch::from_config(&cfg).page_base, "http://127.0.0.1:9330");
        assert_eq!(Launch::from_config(&cfg).audio, Audio::Pulse);
        cfg.spotify_audio = "alsa-loopback".into();
        assert_eq!(Launch::from_config(&cfg).audio, Audio::AlsaLoopback);
    }
}
