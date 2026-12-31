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
    /// one still has to be switched on once in Settings → Speakers; it is only recorded while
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
    /// Settings → Speakers can switch it on or off later; that choice is saved and wins.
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
    /// Address of a homenet pairing service in the home network, e.g. `https://access.example.org`:
    /// the Android app offers to get its own WireGuard access there (Access from away). Unset: the
    /// app only imports WireGuard configurations.
    #[serde(default)]
    pub away_service: Option<String>,
    /// Folder with bridge builds offered as updates: `hearth-bridge-<arch>` (aarch64, x86_64)
    /// and next to each `hearth-bridge-<arch>.version` (`tools/publish_bridge.sh` fills it).
    #[serde(default = "default_bridge_builds")]
    pub bridge_builds: PathBuf,
    /// Look for new Hearth versions once a day (the GitHub releases API; nothing else is sent)
    /// and take this version's bridge builds from its release. False: no such request at all,
    /// and it can't be switched on in Settings → About and updates.
    #[serde(default = "default_true")]
    pub update_check: bool,
    /// Where releases are asked for (a GitHub API repository address).
    #[serde(default = "default_release_api")]
    pub release_api: String,
    /// How this server was installed, for the update steps: "docker", "archive", "pi" or
    /// "source". Unset: detected (the Docker image, the release archive and the Pi image set it).
    #[serde(default)]
    pub install_type: String,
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
    /// How the hidden browser of each Spotify device is started (Settings → Streaming and radio →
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
    /// FreeIPA (plan/freeipa-login.md): people log in with their FreeIPA password, e.g.
    /// "ldaps://ipa.home.lan". Unset: only Hearth's own accounts.
    #[serde(default)]
    pub ipa_url: Option<String>,
    /// The directory's base ("dc=home,dc=lan"); from the url's domain when unset.
    #[serde(default)]
    pub ipa_base: Option<String>,
    /// FreeIPA's CA certificate (PEM, e.g. /etc/ipa/ca.crt) for LDAPS; the public roots when unset.
    #[serde(default)]
    pub ipa_ca: Option<PathBuf>,
    /// Members of this FreeIPA group may log in.
    #[serde(default = "default_ipa_users")]
    pub ipa_users_group: String,
    /// Members of this FreeIPA group are admins (and may log in).
    #[serde(default = "default_ipa_admins")]
    pub ipa_admins_group: String,
    /// The Kerberos realm ("HOME.LAN"); the base in capitals when unset.
    #[serde(default)]
    pub ipa_realm: Option<String>,
    /// Keytab of Hearth's service principal (HTTP/<host>): single sign-on in the browser and
    /// the hourly group check. Read-only for Hearth's user.
    #[serde(default)]
    pub ipa_keytab: Option<PathBuf>,
    /// The keytab's principal Hearth binds to the directory as ("HTTP/hearth.home.lan").
    #[serde(default)]
    pub ipa_principal: Option<String>,
    /// Single sign-on (HTTP Negotiate) when a keytab is set.
    #[serde(default = "default_true")]
    pub ipa_sso: bool,
}

fn default_ipa_users() -> String {
    "hearth-users".into()
}

fn default_ipa_admins() -> String {
    "hearth-admins".into()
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
fn default_release_api() -> String {
    crate::update::DEFAULT_API.into()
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

/// The configuration Hearth runs with, and where it came from (for the log at start).
pub struct Loaded {
    pub cfg: Config,
    /// The file read, if any (without one, every key has its default).
    pub file: Option<PathBuf>,
    /// The environment variables that changed something.
    pub env: Vec<String>,
    /// The data folder, when Hearth chose one: the database, caches, certificates and plugin
    /// data live there.
    pub data_dir: Option<PathBuf>,
}

/// Every key of the config file: each can also be set as `HEARTH_<KEY>` (a unit test keeps
/// this list in step with [`Config`]).
pub const KEYS: &[&str] = &[
    "listen",
    "https_listen",
    "tls_cert",
    "tls_key",
    "music_dirs",
    "database",
    "staging_dir",
    "web_root",
    "local_outputs",
    "all_alsa_devices",
    "name",
    "endpoint_port",
    "network_buffer_ms",
    "browser_buffer_ms",
    "lead_ms",
    "upnp",
    "capture",
    "inputs",
    "upnp_allow",
    "upnp_devices",
    "cast",
    "cast_devices",
    "mpd",
    "mpd_hosts",
    "snapcast",
    "snapcast_port",
    "snapcast_announce",
    "mdns_announce",
    "announce_max_volume",
    "announce_allow_public",
    "online_artwork",
    "audio_analysis",
    "online_genres",
    "access_key",
    "guest_networks",
    "rescan_minutes",
    "app_dir",
    "away_service",
    "bridge_builds",
    "update_check",
    "release_api",
    "install_type",
    "online_info",
    "artist_news",
    "metadata_contact",
    "themes_dir",
    "plugins_dir",
    "null_outputs",
    "spotify_browser",
    "spotify_audio",
    "spotify_capture",
    "spotify_pactl",
    "ipa_url",
    "ipa_base",
    "ipa_ca",
    "ipa_users_group",
    "ipa_admins_group",
    "ipa_realm",
    "ipa_keytab",
    "ipa_principal",
    "ipa_sso",
];

/// The data folder when there is no config file and no `HEARTH_DATA`.
pub const DEFAULT_DATA_DIR: &str = "data";

/// Environment variables Hearth reads (they override the file).
pub const ENV_VARS: &[(&str, &str)] = &[
    ("HEARTH_CONFIG", "the config file (default: hearth.toml here, else $HEARTH_DATA/hearth.toml; none is fine)"),
    ("HEARTH_DATA", "the data folder: database, caches, certificates, plugin data (default: ./data without a config file)"),
    ("HEARTH_MUSIC", "music folders, separated by ':' (more can be added in Settings → Music folders)"),
    ("HEARTH_PORT", "the web app's port (default 9330)"),
    ("HEARTH_NAME", "the server's name"),
    ("HEARTH_PLUGINS", "the plugins folder"),
];

impl Config {
    pub fn load(path: &Path) -> Result<Self> {
        let text = std::fs::read_to_string(path).with_context(|| format!("reading config {}", path.display()))?;
        toml::from_str(&text).with_context(|| format!("parsing config {}", path.display()))
    }

    /// Every key at its default (no file).
    pub fn defaults() -> Self {
        toml::from_str("").expect("defaults")
    }

    /// The configuration to run with: `explicit` (from `--config`) must exist; otherwise
    /// `$HEARTH_CONFIG`, `hearth.toml` here or `$HEARTH_DATA/hearth.toml` when there, else the
    /// defaults. Then the environment variables ([`ENV_VARS`]) override.
    pub fn resolve(explicit: Option<&Path>) -> Result<Loaded> {
        Self::resolve_with(explicit, &|k| std::env::var(k).ok().filter(|v| !v.trim().is_empty()))
    }

    pub fn resolve_with(explicit: Option<&Path>, env: &dyn Fn(&str) -> Option<String>) -> Result<Loaded> {
        Self::resolve_in(explicit, env, Path::new("."))
    }

    /// As [`Config::resolve_with`], looking for the default `hearth.toml` in `dir` (the working
    /// directory; tests pass a folder of their own).
    fn resolve_in(explicit: Option<&Path>, env: &dyn Fn(&str) -> Option<String>, dir: &Path) -> Result<Loaded> {
        let data_env = env("HEARTH_DATA").map(PathBuf::from);
        let config_env = env("HEARTH_CONFIG").map(PathBuf::from);
        let file = match explicit.map(Path::to_path_buf).or_else(|| config_env.clone()) {
            Some(p) => Some(p),
            None => [Some(dir.join("hearth.toml")), data_env.as_ref().map(|d| d.join("hearth.toml"))].into_iter().flatten().find(|p| p.is_file()),
        };
        let mut table: toml::Table = match &file {
            Some(p) => {
                let text = std::fs::read_to_string(p).with_context(|| format!("reading config {}", p.display()))?;
                toml::from_str(&text).with_context(|| format!("parsing config {}", p.display()))?
            }
            None => toml::Table::new(),
        };
        let has_db = table.contains_key("database");
        let mut used = Vec::new();
        // every key also as HEARTH_<KEY> (HEARTH_LOCAL_OUTPUTS=false, HEARTH_UPNP_DEVICES=["…"]):
        // a TOML value, else taken as text
        for key in KEYS {
            let var = format!("HEARTH_{}", key.to_uppercase());
            if let Some(raw) = env(&var) {
                let value = toml::from_str::<toml::Table>(&format!("v = {raw}")).ok().and_then(|mut t| t.remove("v")).unwrap_or_else(|| toml::Value::String(raw.clone()));
                table.insert((*key).to_string(), value);
                used.push(var);
            }
        }
        let mut cfg: Config = toml::Value::Table(table).try_into().context("the config (file and HEARTH_* variables)")?;
        if explicit.is_none() && config_env.is_some() {
            used.push("HEARTH_CONFIG".to_string());
        }
        if data_env.is_some() {
            used.push("HEARTH_DATA".to_string());
        }
        // The data folder: $HEARTH_DATA, or ./data when there's no file. A file keeps its own
        // paths (`database` and what lives next to it) unless HEARTH_DATA says otherwise.
        let data_dir = match (&data_env, &file) {
            (Some(d), _) => Some(d.clone()),
            (None, None) => Some(PathBuf::from(DEFAULT_DATA_DIR)),
            (None, Some(_)) => None,
        };
        if let Some(d) = &data_dir {
            if data_env.is_some() || !has_db {
                cfg.database = d.join("hearth.db");
            }
        }
        if let Some(m) = env("HEARTH_MUSIC") {
            cfg.music_dirs = m.split(':').map(str::trim).filter(|x| !x.is_empty()).map(PathBuf::from).collect();
            used.push("HEARTH_MUSIC".to_string());
        }
        if let Some(p) = env("HEARTH_PORT") {
            let port: u16 = p.trim().parse().with_context(|| format!("HEARTH_PORT: not a port: {p}"))?;
            let host = cfg.listen.rsplit_once(':').map(|(h, _)| h.to_string()).unwrap_or_else(|| "0.0.0.0".into());
            cfg.listen = format!("{host}:{port}");
            used.push("HEARTH_PORT".to_string());
        }
        cfg.name = cfg.name.trim().to_string();
        if let Some(p) = env("HEARTH_PLUGINS") {
            cfg.plugins_dir = PathBuf::from(p);
            used.push("HEARTH_PLUGINS".to_string());
        }
        Ok(Loaded { cfg, file, env: used, data_dir })
    }
}

/// This machine's address on the LAN, for "open http://…" (no packet is sent: a UDP socket
/// only picks the route).
pub fn lan_ip() -> Option<std::net::IpAddr> {
    let s = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    s.connect("192.0.2.1:9").ok()?;
    s.local_addr().ok().map(|a| a.ip()).filter(|ip| !ip.is_unspecified())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    /// Resolve with these variables and no config file: the default file is looked for in an
    /// empty folder of the test's own (the working directory may hold a real hearth.toml).
    fn resolve_env(e: &dyn Fn(&str) -> Option<String>) -> Result<Loaded> {
        let dir = std::env::temp_dir().join(format!("hearth-cfg-empty-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        Config::resolve_in(None, e, &dir)
    }

    fn env(m: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let m: HashMap<String, String> = m.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        move |k| m.get(k).cloned()
    }

    #[test]
    fn no_file_defaults_and_data_folder() {
        let base = std::env::temp_dir().join(format!("hearth-cfg-none-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&base);
        // a missing explicit file is an error; no file at all is fine
        assert!(Config::resolve_with(Some(&base.join("missing.toml")), &env(&[])).is_err());
        // (looked for in an empty folder: the working directory may hold a real hearth.toml)
        let l = Config::resolve_in(None, &env(&[("HEARTH_DATA", base.to_str().unwrap()), ("HEARTH_MUSIC", "/a:/b :"), ("HEARTH_PORT", "9400"), ("HEARTH_NAME", "Den")]), &base).unwrap();
        assert!(l.file.is_none());
        assert_eq!(l.cfg.database, base.join("hearth.db"));
        assert_eq!(l.cfg.music_dirs, vec![PathBuf::from("/a"), PathBuf::from("/b")]);
        assert_eq!(l.cfg.listen, "0.0.0.0:9400");
        assert_eq!(l.cfg.name, "Den");
        let mut used = l.env.clone();
        used.sort();
        assert_eq!(used, vec!["HEARTH_DATA", "HEARTH_MUSIC", "HEARTH_NAME", "HEARTH_PORT"]);
        assert!(resolve_env(&env(&[("HEARTH_PORT", "x")])).is_err());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn every_key_as_a_variable() {
        // KEYS lists exactly the fields of Config
        let src = include_str!("config.rs");
        let body = &src[src.find("pub struct Config {").unwrap()..];
        let body = &body[..body.find("\n}\n").unwrap()];
        let fields: Vec<&str> = body.lines().filter_map(|l| l.strip_prefix("    pub ")).filter_map(|l| l.split(':').next()).collect();
        assert_eq!(fields, KEYS);
        let l = resolve_env(&env(&[("HEARTH_LOCAL_OUTPUTS", "false"), ("HEARTH_UPNP_DEVICES", "[\"http://a/d.xml\"]"), ("HEARTH_METADATA_CONTACT", "me@example.org"), ("HEARTH_NULL_OUTPUTS", "2")]))
            .unwrap();
        assert!(!l.cfg.local_outputs);
        assert_eq!(l.cfg.upnp_devices, vec!["http://a/d.xml".to_string()]);
        assert_eq!(l.cfg.metadata_contact.as_deref(), Some("me@example.org"));
        assert_eq!(l.cfg.null_outputs, 2);
        assert!(resolve_env(&env(&[("HEARTH_NULL_OUTPUTS", "lots")])).is_err());
    }

    #[test]
    fn a_file_keeps_its_paths_unless_hearth_data() {
        let base = std::env::temp_dir().join(format!("hearth-cfg-file-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&base);
        let f = base.join("h.toml");
        std::fs::write(&f, "database = \"/srv/h.db\"\nmusic_dirs = [\"/m\"]\nlisten = \"127.0.0.1:9330\"\n").unwrap();
        let l = Config::resolve_with(Some(&f), &env(&[])).unwrap();
        assert_eq!(l.cfg.database, PathBuf::from("/srv/h.db"));
        assert!(l.data_dir.is_none());
        let l = Config::resolve_with(Some(&f), &env(&[("HEARTH_DATA", "/d"), ("HEARTH_PORT", "9500")])).unwrap();
        assert_eq!(l.cfg.database, PathBuf::from("/d/hearth.db"));
        assert_eq!(l.cfg.listen, "127.0.0.1:9500");
        // a file without `database`: the old default stays (existing setups unchanged)
        std::fs::write(&f, "music_dirs = [\"/m\"]\n").unwrap();
        assert_eq!(Config::resolve_with(Some(&f), &env(&[])).unwrap().cfg.database, PathBuf::from("hearth.db"));
        let _ = std::fs::remove_dir_all(&base);
    }
}
