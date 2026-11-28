use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::Deserialize;

#[derive(Debug, Clone, Deserialize)]
pub struct Config {
    /// Address the HTTP/WebSocket API listens on.
    #[serde(default = "default_listen")]
    pub listen: String,
    /// Also serve the web app and API over HTTPS here (e.g. "0.0.0.0:9443"). Off when unset.
    /// Browsers need https for the precise audio engine and the microphone ("This Browser").
    #[serde(default)]
    pub https_listen: Option<String>,
    /// PEM certificate (chain) and private key for HTTPS. When both are unset, Hearth creates a
    /// self-signed certificate in a `tls` folder next to the database.
    #[serde(default)]
    pub tls_cert: Option<PathBuf>,
    #[serde(default)]
    pub tls_key: Option<PathBuf>,
    /// Directories scanned for music.
    #[serde(default)]
    pub music_dirs: Vec<PathBuf>,
    /// SQLite library database.
    #[serde(default = "default_db")]
    pub database: PathBuf,
    /// Where recordings and rips wait for review before they're imported (a "staging" folder
    /// next to the database when unset).
    #[serde(default)]
    pub staging_dir: Option<PathBuf>,
    /// Directory with the web client (served at `/`).
    #[serde(default = "default_web")]
    pub web_root: PathBuf,
    /// Enable local sound card outputs (ALSA via cpal).
    #[serde(default = "default_true")]
    pub local_outputs: bool,
    /// Also list ALSA plugin aliases (plughw, front, surround51, ...), not just hw devices.
    #[serde(default)]
    pub all_alsa_devices: bool,
    /// Name shown to endpoints and clients.
    #[serde(default = "default_name")]
    pub name: String,
    /// TCP port for bridge and endpoint connections (0 disables them).
    #[serde(default = "default_ep_port")]
    pub endpoint_port: u16,
    /// Audio sent ahead to network speakers (Sonos/UPnP, MPD, Cast) when a zone has only those,
    /// so their buffer covers Wi-Fi stalls (ms). EQ changes on them are heard this much later.
    #[serde(default = "default_network_buffer")]
    pub network_buffer_ms: u64,
    /// Audio sent ahead to browsers playing as speakers (the web app's "This Browser"), when a
    /// zone has only those: covers background tabs that get less time (ms).
    #[serde(default = "default_browser_buffer")]
    pub browser_buffer_ms: u64,
    /// Delay between decoding and playback (ms). Covers network and device latency for sync.
    #[serde(default = "default_lead")]
    pub lead_ms: u64,
    /// Discover UPnP/DLNA renderers (Sonos, network streamers, AV receivers) on the LAN.
    #[serde(default = "default_true")]
    pub upnp: bool,
    /// Offer this machine's system audio (what plays on its default output) as a live input.
    #[serde(default = "default_true")]
    pub capture: bool,
    /// Offer this machine's audio inputs (line in, microphone, USB ADC) as live inputs. Each
    /// one still has to be switched on once in Settings → Devices; it is only recorded while
    /// a zone plays it.
    #[serde(default = "default_true")]
    pub inputs: bool,
    /// Only use UPnP/Sonos devices at these IP addresses (empty: all). Handy for tests or to
    /// keep Hearth away from some devices.
    #[serde(default)]
    pub upnp_allow: Vec<std::net::IpAddr>,
    /// UPnP/Sonos device description URLs to use without SSDP discovery, e.g.
    /// "http://10.0.5.20:1400/xml/device_description.xml" for a speaker on another subnet.
    #[serde(default)]
    pub upnp_devices: Vec<String>,
    /// Discover Google Cast devices (Chromecast, Nest speakers, Cast TVs/receivers) via mDNS.
    #[serde(default = "default_true")]
    pub cast: bool,
    /// Cast devices to add without mDNS: "host" or "host:port".
    #[serde(default)]
    pub cast_devices: Vec<String>,
    /// Discover MPD players (HiFiBerry OS, Volumio, moOde, ...) via mDNS.
    #[serde(default = "default_true")]
    pub mpd: bool,
    /// MPD players to add without mDNS: "host", "host:port" or "password@host:port".
    #[serde(default)]
    pub mpd_hosts: Vec<String>,
    /// Run a Snapcast-compatible server so Snapcast clients (snapclient) become outputs.
    /// Settings → Devices can switch it on or off later; that choice is saved and wins.
    #[serde(default)]
    pub snapcast: bool,
    /// TCP port for Snapcast clients.
    #[serde(default = "default_snapcast_port")]
    pub snapcast_port: u16,
    /// Announce the Snapcast server on the network (mDNS `_snapcast._tcp`), so clients started
    /// without a server address find it.
    #[serde(default = "default_true")]
    pub snapcast_announce: bool,
    /// Announce Hearth itself on the network (mDNS `_hearth._tcp`), so apps such as Home
    /// Assistant's integration find it.
    #[serde(default = "default_true")]
    pub mdns_announce: bool,
    /// The loudest an announcement may play (0–100, the volume slider's scale).
    #[serde(default = "default_announce_max_volume")]
    pub announce_max_volume: u32,
    /// Allow announcements from addresses outside the local network (off: only addresses on
    /// this machine or the LAN, such as Home Assistant's TTS).
    #[serde(default)]
    pub announce_allow_public: bool,
    /// Fetch missing album covers and artist pictures online (MusicBrainz, Cover Art Archive,
    /// Wikidata/Wikimedia Commons). Sends album and artist names to those services.
    #[serde(default = "default_true")]
    pub online_artwork: bool,
    /// Analyse every track once in the background: waveform for the seek bar, loudness
    /// (measured ReplayGain for files without tags), peaks, silence.
    #[serde(default = "default_true")]
    pub audio_analysis: bool,
    /// Look up genres on MusicBrainz for albums whose files have none (sends album artist and
    /// title); they become tags in the Genre category.
    #[serde(default = "default_true")]
    pub online_genres: bool,
    /// Require this key for the API, the web interface and endpoints (empty/absent: open).
    #[serde(default)]
    pub access_key: Option<String>,
    /// Networks guests (people who haven't logged in) may come from, once there are users, as
    /// CIDRs (default: the private ranges and this machine). Also where speakers and bridges are
    /// accepted without a device token, and where the PIN quick switch is offered.
    #[serde(default)]
    pub guest_networks: Option<Vec<String>>,
    /// Rescan the library every N minutes (0: never). Needed for network shares, where file
    /// changes made on the server aren't reported; local folders are also watched for changes.
    #[serde(default = "default_rescan")]
    pub rescan_minutes: u64,
    /// Folder with the Android app's APK and Gradle's output-metadata.json; the app checks it
    /// for updates (`/api/app`) and downloads from `/app/hearth.apk`.
    #[serde(default = "default_app_dir")]
    pub app_dir: PathBuf,
    /// Folder with bridge builds offered as updates: `hearth-bridge-<arch>` (aarch64, x86_64)
    /// and next to each `hearth-bridge-<arch>.version` (`tools/publish_bridge.sh` fills it).
    #[serde(default = "default_bridge_builds")]
    pub bridge_builds: PathBuf,
    /// Show album/artist information from MusicBrainz and Wikipedia in the detail views
    /// (sends album and artist names to those services when a detail view is opened).
    #[serde(default = "default_true")]
    pub online_info: bool,
    /// News tab for artists: recent releases (MusicBrainz) and headlines from a Google News
    /// search for the artist's name.
    #[serde(default = "default_true")]
    pub artist_news: bool,
    /// Optional contact (URL or email) for the User-Agent, as MusicBrainz recommends.
    #[serde(default)]
    pub metadata_contact: Option<String>,
    /// Folder with UI theme files (`*.toml`).
    #[serde(default = "default_themes")]
    pub themes_dir: PathBuf,
    /// Folder with plugins, one folder per plugin named by its id (see `crate::plugins`).
    #[serde(default = "default_plugins")]
    pub plugins_dir: PathBuf,
    /// Number of simulated outputs (real-time paced, discard audio). Useful for testing zones.
    #[serde(default)]
    pub null_outputs: u32,
    /// How the hidden browser of each Spotify device is started (Settings → Streaming →
    /// Spotify), run with `sh -c`. Placeholders: `{url}` the device's player page, `{profile}`
    /// a folder for the browser's profile, `{sink}` its audio sink, `{alsa}` its ALSA loopback
    /// device (with `spotify_audio = "alsa-loopback"`). Unset: Chromium headless, from the PATH.
    /// For a virtual display instead of headless: e.g. `xvfb-run -a chromium --kiosk … {url}`.
    #[serde(default)]
    pub spotify_browser: Option<String>,
    /// How each Spotify device's sound reaches Hearth: "pulse" (a PipeWire/PulseAudio null
    /// sink per device, captured from its monitor) or "alsa-loopback" (the `snd-aloop` kernel
    /// module: device N plays to `hw:Loopback,0,N`, captured from `hw:Loopback,1,N`).
    #[serde(default = "default_spotify_audio")]
    pub spotify_audio: String,
    /// Capture command for one device's sound: raw s16le stereo 48 kHz on stdout. Placeholders
    /// `{sink}`, `{alsa}`. Unset: `parec` from the sink's monitor, or `arecord` from the loopback.
    #[serde(default)]
    pub spotify_capture: Option<String>,
    /// The `pactl` command used to create and remove the null sinks.
    #[serde(default = "default_pactl")]
    pub spotify_pactl: String,
}

fn default_spotify_audio() -> String {
    "pulse".into()
}

fn default_pactl() -> String {
    "pactl".into()
}

fn default_listen() -> String {
    "0.0.0.0:9330".into()
}
fn default_db() -> PathBuf {
    "hearth.db".into()
}
fn default_web() -> PathBuf {
    "web".into()
}
fn default_themes() -> PathBuf {
    "themes".into()
}
fn default_plugins() -> PathBuf {
    "plugins".into()
}
fn default_name() -> String {
    "Hearth".into()
}
fn default_ep_port() -> u16 {
    crate::proto::DEFAULT_PORT
}
fn default_snapcast_port() -> u16 {
    crate::snapcast::DEFAULT_PORT
}
fn default_lead() -> u64 {
    400
}
fn default_app_dir() -> PathBuf {
    "android/app/build/outputs/apk/debug".into()
}
fn default_bridge_builds() -> PathBuf {
    "target/bridge-builds".into()
}
fn default_rescan() -> u64 {
    60
}
fn default_network_buffer() -> u64 {
    8000
}

fn default_browser_buffer() -> u64 {
    3000
}

fn default_announce_max_volume() -> u32 {
    60
}

fn default_true() -> bool {
    true
}

impl Config {
    pub fn load(path: &Path) -> Result<Self> {
        let text = std::fs::read_to_string(path)
            .with_context(|| format!("reading config {}", path.display()))?;
        toml::from_str(&text).with_context(|| format!("parsing config {}", path.display()))
    }
}
