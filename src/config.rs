use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::Deserialize;

#[derive(Debug, Clone, Deserialize)]
pub struct Config {
    /// Address the HTTP/WebSocket API listens on.
    #[serde(default = "default_listen")]
    pub listen: String,
    /// Directories scanned for music.
    #[serde(default)]
    pub music_dirs: Vec<PathBuf>,
    /// SQLite library database.
    #[serde(default = "default_db")]
    pub database: PathBuf,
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
    /// TCP port for hearth-endpoint connections (0 disables endpoints).
    #[serde(default = "default_ep_port")]
    pub endpoint_port: u16,
    /// Delay between decoding and playback (ms). Covers network and device latency for sync.
    #[serde(default = "default_lead")]
    pub lead_ms: u64,
    /// Discover UPnP/DLNA renderers (Sonos, network streamers, AV receivers) on the LAN.
    #[serde(default = "default_true")]
    pub upnp: bool,
    /// Offer this machine's system audio (what plays on its default output) as a live input.
    #[serde(default = "default_true")]
    pub capture: bool,
    /// Discover MPD players (HiFiBerry OS, Volumio, moOde, ...) via mDNS.
    #[serde(default = "default_true")]
    pub mpd: bool,
    /// MPD players to add without mDNS: "host", "host:port" or "password@host:port".
    #[serde(default)]
    pub mpd_hosts: Vec<String>,
    /// Fetch missing album covers and artist pictures online (MusicBrainz, Cover Art Archive,
    /// Wikidata/Wikimedia Commons). Sends album and artist names to those services.
    #[serde(default = "default_true")]
    pub online_artwork: bool,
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
    /// Number of simulated outputs (real-time paced, discard audio). Useful for testing zones.
    #[serde(default)]
    pub null_outputs: u32,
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
fn default_name() -> String {
    "Hearth".into()
}
fn default_ep_port() -> u16 {
    crate::proto::DEFAULT_PORT
}
fn default_lead() -> u64 {
    400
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
