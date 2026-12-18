//! Zones: a zone is one or more outputs playing the same queue in sync. Every output starts
//! in its own zone; zones can be grouped, split, and have their queue transferred.

mod persist;
pub mod player;

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::thread::JoinHandle;

use anyhow::{Result, anyhow, bail};
use crossbeam_channel::{Sender, unbounded};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};

use crate::events::{Event, EventTx};
use crate::library::Track;
use crate::output::{Output, OutputInfo};
use crate::settings::Settings;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QueueItem {
    pub track_id: i64,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub album_id: i64,
    pub duration_ms: i64,
    #[serde(skip)]
    pub path: PathBuf,
    /// Artwork URL for items not from the local library (streaming covers, station logos).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub art_url: Option<String>,
    /// "radio", "tidal", "spotify"; absent for local files.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// ReplayGain from the file's tags (track gain dB, track peak, album gain dB, album peak).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub replaygain: Option<[Option<f64>; 4]>,
    /// The ReplayGain was measured by the audio analysis (the file has no tags).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub rg_measured: bool,
    /// Live HTTP stream (internet radio) instead of a file.
    #[serde(skip)]
    pub stream_url: Option<String>,
    /// Stable id of this entry in its queue (given when it is queued; kept across restarts), so
    /// edits name the item, not its position, and two people editing at once don't clash.
    #[serde(default)]
    pub uid: u64,
    /// Who queued it (multi-user): their user id and name, and when (ms since the epoch).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub added_by: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub added_by_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub added_at: Option<i64>,
    /// A streaming service's own track played through Hearth's queue (`spotify:track:…`, the
    /// Spotify library plan): the zone has a Spotify device play it and plays that device's
    /// sound. Kept across restarts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uri: Option<String>,
    /// Never recorded in the history (plays) or the activity feed: sound an app plays on
    /// Hearth's speakers for something else, e.g. the soundtrack of a film from Haven
    /// (`POST /api/zones/{id}/url` with `history: false`). Kept across restarts.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub no_history: bool,
}

/// A new, unique queue item id (time-seeded, so ids stay unique across restarts).
pub fn new_uid() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let seed = || (std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(1)) << 10;
    let _ = NEXT.compare_exchange(0, seed(), Ordering::SeqCst, Ordering::SeqCst);
    NEXT.fetch_add(1, Ordering::SeqCst)
}

impl QueueItem {
    pub fn is_live(&self) -> bool {
        self.stream_url.is_some()
    }

    /// A Spotify track Hearth's queue plays (through a Spotify device).
    pub fn spotify_uri(&self) -> Option<&str> {
        self.uri.as_deref().filter(|u| u.starts_with("spotify:track:"))
    }
}

/// The zone is playing something the speaker streams itself (TIDAL/Spotify on Sonos).
#[derive(Clone)]
pub struct External {
    /// e.g. "TIDAL via Sonos"
    pub label: String,
    pub coordinator: Arc<crate::upnp::Controller>,
}

impl From<Track> for QueueItem {
    fn from(t: Track) -> Self {
        Self {
            track_id: t.id,
            title: t.title,
            artist: t.artist,
            album: t.album,
            album_id: t.album_id,
            duration_ms: t.duration_ms,
            path: t.path,
            art_url: None,
            source: None,
            replaygain: t.replaygain,
            rg_measured: t.rg_measured,
            stream_url: None,
            uid: 0,
            added_by: None,
            added_by_name: None,
            added_at: None,
            uri: None,
            no_history: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PlayState {
    Stopped,
    Playing,
    Paused,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Repeat {
    Off,
    All,
    One,
}

#[derive(Debug, Clone, Copy, Serialize)]
pub struct StreamInfo {
    pub sample_rate: u32,
    pub channels: u16,
    /// True when every output receives the source rate/channels unmodified.
    pub bit_perfect: bool,
    /// The zone's lead for this stream (ms): decode to playback, from its speakers' buffer
    /// settings (`crate::buffering`).
    #[serde(default)]
    pub lead_ms: u64,
}

pub enum Cmd {
    SetQueue {
        items: Vec<QueueItem>,
        start: usize,
        position_ms: u64,
        play: bool,
    },
    Append(Vec<QueueItem>),
    InsertNext(Vec<QueueItem>),
    /// Play this now without losing the queue (a live input, Spotify taking over): it goes in
    /// before the track being heard, which picks up where it was when it comes round again. A
    /// live item being heard (another input, a radio station) is replaced instead. An empty
    /// queue just gets it.
    PlayNow(Vec<QueueItem>),
    /// The streaming service finished this entry (its device stopped after the track): go on
    /// to the next one (`crate::spotify::queue`).
    ServiceEnded {
        uid: u64,
    },
    /// The service's device went on to the next entry by itself (gapless): move the index on
    /// without reopening the sound.
    ServiceAdvanced {
        from: u64,
        to: u64,
    },
    Remove(usize),
    /// Move the item at `from` to `to` (playback goes on; audio decoded ahead is redone if the
    /// next track changed).
    Move {
        from: usize,
        to: usize,
    },
    /// Remove the item with this id (if it's still there).
    RemoveItem(u64),
    /// Move the item with this id after the one with id `after` (`None`: to the top).
    MoveItem {
        uid: u64,
        after: Option<u64>,
    },
    Clear,
    Play,
    Pause,
    PlayPause,
    Stop,
    Next,
    Previous,
    Jump(usize),
    Seek(u64),
    SetRepeat(Repeat),
    SetShuffle(bool),
    SetOutputs(Vec<Arc<Output>>),
    /// Re-broadcast the zone state (e.g. after a volume change).
    Refresh,
    /// Fade the zone's audio out (then pause) or in, over `ms`.
    Fade {
        out: bool,
        ms: u64,
    },
    /// Hand playback to the speakers' own music-service integration (see `play_streaming`).
    PlayExternal {
        label: String,
        items: Vec<QueueItem>,
        start: usize,
        coordinator: Arc<crate::upnp::Controller>,
        ctl: crate::upnp::Ctl,
    },
    /// Play an announcement on top of the music or instead of it (see `crate::announce`).
    Announce(Arc<crate::announcements::Clip>),
    Shutdown,
}

/// Custom zone names and icons, keyed by the (sorted) set of output ids, persisted in settings.
pub struct Names {
    map: parking_lot::RwLock<std::collections::HashMap<String, String>>,
    icons: parking_lot::RwLock<std::collections::HashMap<String, String>>,
    settings: Arc<Settings>,
}

/// Icon ids are names from the web client's icon set.
pub fn valid_icon(icon: &str) -> bool {
    !icon.is_empty() && icon.len() <= 32 && icon.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

impl Names {
    fn new(settings: Arc<Settings>) -> Arc<Self> {
        Arc::new(Self { map: parking_lot::RwLock::new(settings.zone_names()), icons: parking_lot::RwLock::new(settings.zone_icons()), settings })
    }

    /// The zone's own icon; a group without one uses the first member speaker's icon.
    pub fn icon(&self, outputs: &[Arc<Output>]) -> Option<String> {
        let icons = self.icons.read();
        icons.get(&Self::key(outputs)).or_else(|| outputs.iter().find_map(|o| icons.get(&o.id))).cloned()
    }

    /// Whether the icon is set for exactly this set of outputs (not inherited).
    pub fn has_own_icon(&self, outputs: &[Arc<Output>]) -> bool {
        self.icons.read().contains_key(&Self::key(outputs))
    }

    fn set_icon(&self, outputs: &[Arc<Output>], icon: Option<&str>) -> Result<()> {
        let key = Self::key(outputs);
        self.settings.set_zone_icon(&key, icon)?;
        let mut m = self.icons.write();
        match icon {
            Some(i) => m.insert(key, i.to_string()),
            None => m.remove(&key),
        };
        Ok(())
    }

    pub fn key(outputs: &[Arc<Output>]) -> String {
        let mut ids: Vec<&str> = outputs.iter().map(|o| o.id.as_str()).collect();
        ids.sort_unstable();
        ids.join("+")
    }

    /// Name for a single output: its custom name, else the device name.
    fn output_name(&self, o: &Output) -> String {
        self.map.read().get(&o.id).cloned().unwrap_or_else(|| o.name())
    }

    /// Generated name for a set of outputs (custom single-output names joined with " + ").
    pub fn default_name(&self, outputs: &[Arc<Output>]) -> String {
        if outputs.len() == 1 {
            // What a reset gives back: the device's own name.
            return outputs[0].device_name();
        }
        outputs.iter().map(|o| self.output_name(o)).collect::<Vec<_>>().join(" + ")
    }

    pub fn name(&self, outputs: &[Arc<Output>]) -> String {
        if outputs.is_empty() {
            return String::new();
        }
        self.map.read().get(&Self::key(outputs)).cloned().unwrap_or_else(|| self.default_name(outputs))
    }

    fn set(&self, outputs: &[Arc<Output>], name: Option<&str>) -> Result<()> {
        let key = Self::key(outputs);
        let name = name.map(str::trim).filter(|n| !n.is_empty());
        self.settings.set_zone_name(&key, name)?;
        let mut m = self.map.write();
        match name {
            Some(n) => m.insert(key, n.to_string()),
            None => m.remove(&key),
        };
        // A single speaker's name is that output's name everywhere (settings, signal path).
        if let [o] = outputs {
            o.set_name(name);
        }
        Ok(())
    }

    /// An output's custom name, if it has one.
    fn custom(&self, output_id: &str) -> Option<String> {
        self.map.read().get(output_id).cloned()
    }
}

/// Sleep timer of a zone.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
pub struct Sleep {
    /// Unix time (ms) when the fade-out starts; `None` with `end_of_track`.
    pub until_ms: Option<i64>,
    /// Pause when the current track ends.
    pub end_of_track: bool,
}

pub struct ZoneState {
    /// Processing steps from the source to each output, with quality ratings.
    pub signal_path: Option<crate::signalpath::ZonePath>,
    /// Play-at time (server ns) of the first frame of the most recently started item.
    pub item_started_at: Option<i64>,
    pub sleep: Option<Sleep>,
    pub external: Option<External>,
    /// Current song title reported by a live stream.
    pub live_title: Option<String>,
    pub names: Arc<Names>,
    pub outputs: Vec<Arc<Output>>,
    pub queue: Vec<QueueItem>,
    pub index: Option<usize>,
    pub play_state: PlayState,
    pub position_ms: u64,
    pub repeat: Repeat,
    pub shuffle: bool,
    pub stream: Option<StreamInfo>,
    /// A group with self-buffering devices started together from measurements.
    pub measured_sync: Option<MeasuredSync>,
    /// An announcement is playing (see `crate::announce`).
    pub announcing: Option<crate::announcements::Info>,
}

/// How a group with self-buffering devices (MPD, Sonos) is kept together.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct MeasuredSync {
    /// Still measuring the devices (on silence) before the music starts.
    pub starting: bool,
    /// Delay everything plays at behind Hearth's clock (ms): the reference device's, followed
    /// while playing.
    pub target_ms: f64,
    /// The device everyone follows (the slowest at the start).
    pub reference: Option<String>,
    /// Each output's current delay behind Hearth's clock (ms): applied for Hearth's outputs,
    /// measured (plus corrections on their way) for devices.
    pub outputs: Vec<OutputDelay>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct OutputDelay {
    pub output_id: String,
    pub delay_ms: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct ZoneSnapshot {
    /// Changes on restarts and with grouping; `home` doesn't.
    pub id: String,
    /// The zone's first speaker (output id): stable across restarts, grouping and ungrouping,
    /// so apps (Home Assistant) can follow a zone by it.
    pub home: String,
    pub name: String,
    pub outputs: Vec<OutputInfo>,
    pub state: PlayState,
    pub queue: Vec<QueueItem>,
    pub index: Option<usize>,
    pub now_playing: Option<QueueItem>,
    pub position_ms: u64,
    /// When `position_ms` was true (Unix ms, the server's clock): while playing, the position
    /// now is `position_ms + (now - position_at_ms)`. Apps that line other players up with a
    /// zone (Haven's pictures to Hearth's sound) use it; the player keeps `position_ms` within
    /// ~20 ms of the audio heard.
    pub position_at_ms: i64,
    pub repeat: Repeat,
    pub shuffle: bool,
    pub stream: Option<StreamInfo>,
    /// Signal path (source → each output) with quality ratings; absent when idle.
    pub signal_path: Option<crate::signalpath::ZonePath>,
    /// Generated name, shown as the placeholder when renaming (and used when reset).
    pub default_name: String,
    /// Speaker-side playback (e.g. "TIDAL via Sonos"); Hearth only controls it.
    pub external: Option<String>,
    /// Song title from a live radio stream.
    pub live_title: Option<String>,
    /// What plays on the live input this zone plays, as its source says (see `crate::recognize`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub recognized: Option<crate::recognize::Shown>,
    /// The live input this zone plays, if any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input: Option<String>,
    /// What Spotify plays when that input is one of Hearth's Spotify devices: the upcoming
    /// tracks, shuffle and repeat (see `crate::spotify::playback`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub spotify: Option<crate::spotify::playback::Info>,
    /// Party mode: its settings and requests (see `crate::party`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub party: Option<crate::party::Info>,
    /// Shared listening: who is listening here (see `crate::sessions`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session: Option<crate::sessions::Info>,
    /// What plays on that live input (vinyl, cassette, …; see `crate::media`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub medium: Option<crate::media::Medium>,
    /// Every output is a Sonos speaker, so TIDAL/Spotify can play here.
    pub streaming: bool,
    /// The user gave this zone a name of its own.
    pub custom_name: bool,
    /// Active sleep timer.
    pub sleep: Option<Sleep>,
    /// Icon id from the client's icon set (own, or inherited from a member speaker).
    pub icon: Option<String>,
    /// The icon was set for exactly this zone.
    pub custom_icon: bool,
    /// All outputs share one clock domain (see [`crate::output::sync_domain`]), or the group
    /// was lined up from measurements.
    pub in_sync: bool,
    pub measured_sync: Option<MeasuredSync>,
    /// An announcement is playing (see `crate::announce`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub announcing: Option<crate::announcements::Info>,
}

impl ZoneState {
    fn new(outputs: Vec<Arc<Output>>, names: Arc<Names>) -> Self {
        Self {
            signal_path: None,
            item_started_at: None,
            sleep: None,
            external: None,
            live_title: None,
            names,
            outputs,
            queue: Vec::new(),
            index: None,
            play_state: PlayState::Stopped,
            position_ms: 0,
            repeat: Repeat::Off,
            shuffle: false,
            stream: None,
            measured_sync: None,
            announcing: None,
        }
    }

    /// The live input this zone plays, if it plays one.
    pub fn input_id(&self) -> Option<&str> {
        self.index.and_then(|i| self.queue.get(i)).and_then(|q| q.stream_url.as_deref()).and_then(|u| u.strip_prefix("capture:"))
    }

    pub fn snapshot(&self, id: &str) -> ZoneSnapshot {
        ZoneSnapshot {
            id: id.to_string(),
            home: self.outputs.first().map(|o| o.id.clone()).unwrap_or_default(),
            name: self.names.name(&self.outputs),
            default_name: self.names.default_name(&self.outputs),
            external: self.external.as_ref().map(|e| e.label.clone()),
            live_title: self.live_title.clone(),
            recognized: self.input_id().and_then(crate::recognize::get),
            medium: self.input_id().and_then(crate::media::current),
            party: crate::party::info(id),
            session: crate::sessions::info(id),
            input: self.input_id().map(str::to_string),
            spotify: self.input_id().and_then(crate::spotify::playback::info),
            streaming: crate::output::upnp::sonos_group(&self.outputs).is_some(),
            custom_name: self.names.name(&self.outputs) != self.names.default_name(&self.outputs),
            sleep: self.sleep,
            icon: self.names.icon(&self.outputs),
            custom_icon: self.names.has_own_icon(&self.outputs),
            outputs: self.outputs.iter().map(|o| o.info()).collect(),
            state: self.play_state,
            queue: self.queue.clone(),
            index: self.index,
            now_playing: self.index.and_then(|i| self.queue.get(i).cloned()),
            position_ms: self.position_ms,
            position_at_ms: std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0),
            repeat: self.repeat,
            shuffle: self.shuffle,
            stream: self.stream,
            signal_path: self.signal_path.clone(),
            in_sync: crate::output::in_sync(&self.outputs) || self.measured_sync.as_ref().is_some_and(|m| !m.starting),
            measured_sync: self.measured_sync.clone(),
            announcing: self.announcing.clone(),
        }
    }
}

struct Zone {
    tx: Sender<Cmd>,
    state: Arc<Mutex<ZoneState>>,
    thread: Option<JoinHandle<()>>,
}

impl Zone {
    fn output_ids(&self) -> Vec<String> {
        self.state.lock().outputs.iter().map(|o| o.id.clone()).collect()
    }
}

impl Drop for Zone {
    fn drop(&mut self) {
        let _ = self.tx.send(Cmd::Shutdown);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// An output as listed in settings: device info plus whether it's shown as a zone.
#[derive(Debug, Clone, Serialize)]
pub struct OutputEntry {
    #[serde(flatten)]
    pub info: OutputInfo,
    pub enabled: bool,
    /// Zone currently containing this output (enabled outputs only).
    pub zone_id: Option<String>,
}

/// What an output had when it went away (see `ZoneManager::gone`).
struct Gone {
    volume: u32,
    muted: bool,
    /// Other outputs of its zone.
    peers: Vec<String>,
    at: std::time::Instant,
}

/// Settings key: outputs whose calibration is the delay after their reported position.
const LATENCY_POSITION: &str = "latency_after_position";

/// How long a returning output gets its volume and group back.
const COMEBACK: std::time::Duration = std::time::Duration::from_secs(600);

/// Whose listening an input is and where ([`ZoneManager::input_listener`]).
#[derive(Debug, Default)]
pub struct InputListener {
    pub user_id: Option<i64>,
    pub user_name: Option<String>,
    pub along: Vec<i64>,
    pub zone_id: Option<String>,
    /// `[{id, name, kind}]` like `plays.outputs` (Null: no zone).
    pub outputs: serde_json::Value,
}

pub struct ZoneManager {
    /// Every output currently present, including hidden ones.
    outputs: Mutex<Vec<Arc<Output>>>,
    /// Output ids the user has hidden; they get no zone and are never opened.
    disabled: Mutex<std::collections::HashSet<String>>,
    settings: Arc<Settings>,
    names: Arc<Names>,
    /// Saved zones waiting for their outputs (see `persist`).
    pending: Mutex<Vec<persist::SavedZone>>,
    /// Outputs that went away recently (an endpoint or bridge card reconnecting): their
    /// software volume, mute and group, given back when they return.
    gone: Mutex<std::collections::HashMap<String, Gone>>,
    /// Held while an output is added or removed, so a connection that is being replaced can't
    /// remove its successor (check-then-remove in `remove_output_if` must be one step).
    membership: Mutex<()>,
    last_saved: Mutex<String>,
    lead_ns: i64,
    zones: Mutex<BTreeMap<String, Zone>>,
    next_id: Mutex<u64>,
    events: EventTx,
}

impl ZoneManager {
    /// `lead_ms`: delay between decoding and playback; must cover network and device latency.
    pub fn new(outputs: Vec<Arc<Output>>, events: EventTx, lead_ms: u64, settings: Arc<Settings>) -> Arc<Self> {
        let disabled = settings.disabled_outputs();
        for o in &outputs {
            apply_range(&settings, o);
        }
        let mgr = Arc::new(Self {
            outputs: Mutex::new(outputs.clone()),
            disabled: Mutex::new(disabled),
            names: Names::new(settings.clone()),
            pending: Mutex::new(Vec::new()),
            gone: Mutex::new(Default::default()),
            membership: Mutex::new(()),
            last_saved: Mutex::new(String::new()),
            settings,
            lead_ns: lead_ms as i64 * 1_000_000,
            zones: Mutex::new(BTreeMap::new()),
            next_id: Mutex::new(1),
            events,
        });
        for o in outputs {
            o.set_name(mgr.names.custom(&o.id).as_deref());
            if mgr.is_enabled(&o.id) {
                mgr.spawn_zone(vec![o]);
            }
        }
        mgr.load_saved();
        mgr
    }

    pub fn settings(&self) -> &Arc<Settings> {
        &self.settings
    }

    /// Set or cancel a zone's sleep timer (`seconds` from now, or at the end of the track).
    pub fn set_sleep(&self, zone: &str, seconds: Option<u32>, end_of_track: bool) -> Result<ZoneSnapshot> {
        {
            let zones = self.zones.lock();
            let z = zones.get(zone).ok_or_else(|| anyhow!("no such zone: {zone}"))?;
            let now = chrono::Utc::now().timestamp_millis();
            z.state.lock().sleep = match (seconds, end_of_track) {
                (None, false) => None,
                (s, eot) => Some(Sleep { until_ms: s.map(|s| now + s.clamp(1, 24 * 3600) as i64 * 1000), end_of_track: eot && s.is_none() }),
            };
        }
        self.send(zone, Cmd::Refresh)?;
        self.wait_snapshot(zone)
    }

    /// Start fade-outs for sleep timers that are due (called every second).
    pub(super) fn tick_sleep(&self) {
        let now = chrono::Utc::now().timestamp_millis();
        let due: Vec<String> = {
            let zones = self.zones.lock();
            zones
                .iter()
                .filter(|(_, z)| {
                    let mut st = z.state.lock();
                    let due = st.sleep.and_then(|s| s.until_ms).is_some_and(|t| t <= now);
                    if due {
                        st.sleep = None;
                    }
                    due
                })
                .map(|(id, _)| id.clone())
                .collect()
        };
        for id in due {
            tracing::info!("zone {id}: sleep timer, fading out");
            let _ = self.send(&id, Cmd::Fade { out: true, ms: 10_000 });
        }
    }

    /// Store a calibration result (or with `None`, forget it).
    pub fn set_latency(&self, output_id: &str, ms: Option<i64>) -> Result<()> {
        self.set_latency_measured(output_id, ms, false)
    }

    /// Store a calibration result; `after_position`: measured against the device's reported
    /// position (MPD, Sonos), so it is the delay after that.
    pub fn set_latency_measured(&self, output_id: &str, ms: Option<i64>, after_position: bool) -> Result<()> {
        let output = self.output(output_id).ok_or_else(|| anyhow!("no such output: {output_id}"))?;
        self.settings.set_output_latency(output_id, ms)?;
        let mut ids: std::collections::BTreeSet<String> = self.settings.kv(LATENCY_POSITION).and_then(|j| serde_json::from_str(&j).ok()).unwrap_or_default();
        if after_position && ms.is_some() {
            ids.insert(output_id.to_string());
        } else {
            ids.remove(output_id);
        }
        self.settings.set_kv(LATENCY_POSITION, &serde_json::to_string(&ids)?)?;
        output.set_latency_after_position(after_position && ms.is_some());
        output.set_latency_ms(ms.unwrap_or(0));
        if let Some(z) = self.zone_of_output(output_id) {
            let _ = self.send(&z, Cmd::Refresh);
        }
        let _ = self.events.send(Event::OutputsChanged);
        Ok(())
    }

    /// Set (or with `None`, clear) an output's manual sync offset.
    pub fn set_sync_offset(&self, output_id: &str, ms: Option<i64>) -> Result<i64> {
        let output = self.output(output_id).ok_or_else(|| anyhow!("no such output: {output_id}"))?;
        if let Some(v) = ms {
            if !(crate::output::SYNC_OFFSET_MIN..=crate::output::SYNC_OFFSET_MAX).contains(&v) {
                anyhow::bail!("sync offset must be between {} and {} ms", crate::output::SYNC_OFFSET_MIN, crate::output::SYNC_OFFSET_MAX);
            }
        }
        self.settings.set_output_sync_offset(output_id, ms)?;
        output.set_sync_offset_ms(ms.unwrap_or(0));
        if let Some(z) = self.zone_of_output(output_id) {
            let _ = self.send(&z, Cmd::Refresh);
        }
        let _ = self.events.send(Event::OutputsChanged);
        Ok(output.sync_offset_ms())
    }

    /// When the current item of a zone started (server clock, ns), for calibration.
    pub fn item_started_at(&self, zone: &str) -> Option<i64> {
        self.zones.lock().get(zone).and_then(|z| z.state.lock().item_started_at)
    }

    /// Set (or with `None`, remove) an output's equalizer. Takes effect within one chunk.
    pub fn set_eq(&self, output_id: &str, eq: Option<crate::eq::EqSettings>) -> Result<()> {
        let output = self.output(output_id).ok_or_else(|| anyhow!("no such output: {output_id}"))?;
        let eq = match eq {
            Some(mut e) => {
                e.validate()?;
                Some(e)
            }
            None => None,
        };
        self.settings.set_output_eq(output_id, eq.as_ref())?;
        output.set_eq(eq);
        if let Some(z) = self.zone_of_output(output_id) {
            let _ = self.send(&z, Cmd::Refresh);
        }
        let _ = self.events.send(Event::OutputsChanged);
        Ok(())
    }

    /// Set (or with `None`, remove) an output's room correction and speaker setup.
    pub fn set_correction(&self, output_id: &str, cfg: Option<crate::correction::Correction>) -> Result<()> {
        let output = self.output(output_id).ok_or_else(|| anyhow!("no such output: {output_id}"))?;
        let cfg = match cfg {
            Some(mut c) => {
                // the page sends the filter's name, not its samples: keep the stored ones
                if let Some(f) = c.fir.as_mut().filter(|f| f.data.is_none()) {
                    let old = output.correction().and_then(|o| o.fir.clone()).filter(|o| o.name == f.name && o.taps == f.taps && o.rate == f.rate);
                    match old {
                        Some(o) => f.data = o.data,
                        None => anyhow::bail!("that filter isn't stored for this speaker: upload it"),
                    }
                }
                c.validate()?;
                Some(c)
            }
            None => None,
        };
        self.settings.set_output_correction(output_id, cfg.as_ref())?;
        output.set_correction(cfg);
        if let Some(z) = self.zone_of_output(output_id) {
            let _ = self.send(&z, Cmd::Refresh);
        }
        let _ = self.events.send(Event::OutputsChanged);
        Ok(())
    }

    /// Set (or with `None`, reset to 0–100) the device volume range of an output.
    pub fn set_volume_range(&self, output_id: &str, range: Option<(u32, u32)>) -> Result<()> {
        let output = self.output(output_id).ok_or_else(|| anyhow!("no such output: {output_id}"))?;
        let r = match range {
            Some((min, max)) => crate::output::VolumeRange::new(min, max)?,
            None => crate::output::VolumeRange::default(),
        };
        self.settings.set_volume_range(output_id, (!r.is_full()).then_some((r.min, r.max)))?;
        output.set_range(r);
        if let Some(z) = self.zone_of_output(output_id) {
            let _ = self.send(&z, Cmd::Refresh);
        }
        let _ = self.events.send(Event::OutputsChanged);
        Ok(())
    }

    pub fn is_enabled(&self, output_id: &str) -> bool {
        !self.disabled.lock().contains(output_id)
    }

    /// All present outputs with their enabled flag, for the settings page.
    pub fn output_entries(&self) -> Vec<OutputEntry> {
        let outs = self.outputs.lock().clone();
        outs.iter().map(|o| OutputEntry { info: o.info(), enabled: self.is_enabled(&o.id), zone_id: self.zone_of_output(&o.id) }).collect()
    }

    /// Show or hide an output. Hiding takes it out of its zone (the zone disappears if it was
    /// the only output); showing gives it a zone of its own. The choice is persisted.
    pub fn set_enabled(&self, output_id: &str, enabled: bool) -> Result<()> {
        let output = self.output(output_id).ok_or_else(|| anyhow!("no such output: {output_id}"))?;
        self.settings.set_output_enabled(output_id, enabled)?;
        let changed = {
            let mut d = self.disabled.lock();
            if enabled { d.remove(output_id) } else { d.insert(output_id.to_string()) }
        };
        if changed {
            if enabled {
                if self.zone_of_output(output_id).is_none() {
                    self.spawn_zone(vec![output]);
                }
            } else {
                self.detach(output_id);
            }
            let _ = self.events.send(Event::OutputsChanged);
        }
        Ok(())
    }

    /// Take an output out of whatever zone it's in.
    fn detach(&self, output_id: &str) {
        if let Some(zone_id) = self.zone_of_output(output_id) {
            let remaining: Vec<Arc<Output>> = {
                let zones = self.zones.lock();
                zones[&zone_id].state.lock().outputs.iter().filter(|o| o.id != output_id).cloned().collect()
            };
            if remaining.is_empty() {
                let removed = self.zones.lock().remove(&zone_id);
                drop(removed);
                let _ = self.events.send(Event::ZoneRemoved { zone_id });
            } else {
                let _ = self.send(&zone_id, Cmd::SetOutputs(remaining));
            }
        }
    }

    fn spawn_zone(&self, outputs: Vec<Arc<Output>>) -> String {
        let id = {
            let mut n = self.next_id.lock();
            let id = format!("zone-{n}");
            *n += 1;
            id
        };
        let state = Arc::new(Mutex::new(ZoneState::new(outputs, self.names.clone())));
        let (tx, rx) = unbounded();
        let player = player::Player::new(id.clone(), state.clone(), rx, self.events.clone(), self.lead_ns);
        let thread = std::thread::Builder::new().name(id.clone()).spawn(move || player.run()).expect("spawn zone thread");
        let snap = state.lock().snapshot(&id);
        self.zones.lock().insert(id.clone(), Zone { tx, state, thread: Some(thread) });
        let _ = self.events.send(Event::ZoneChanged { zone: snap });
        id
    }

    pub fn outputs(&self) -> Vec<OutputInfo> {
        self.outputs.lock().iter().map(|o| o.info()).collect()
    }

    /// Names of the zones playing an input.
    pub fn zones_playing_input(&self, input_id: &str) -> Vec<String> {
        self.zones
            .lock()
            .values()
            .filter_map(|z| {
                let st = z.state.lock();
                (st.input_id() == Some(input_id)).then(|| st.names.name(&st.outputs))
            })
            .collect()
    }

    /// Whose listening an input is, and where (for its history entries), from the first zone
    /// playing it: who started it there, who listens along (a shared session's other members),
    /// the zone and its speakers (as plays keep them, so the history's filters find it).
    pub fn input_listener(&self, input_id: &str) -> InputListener {
        let zones = self.zones.lock();
        for (id, z) in zones.iter() {
            let st = z.state.lock();
            if st.input_id() != Some(input_id) {
                continue;
            }
            let item = st.index.and_then(|i| st.queue.get(i));
            let user_id = item.and_then(|q| q.added_by);
            return InputListener {
                user_id,
                user_name: item.and_then(|q| q.added_by_name.clone()),
                along: crate::sessions::info(id).map(|s| s.members.iter().map(|m| m.id).filter(|m| Some(*m) != user_id).collect()).unwrap_or_default(),
                zone_id: Some(id.clone()),
                outputs: serde_json::Value::Array(
                    st.outputs
                        .iter()
                        .map(|o| {
                            let i = o.info();
                            serde_json::json!({ "id": i.id, "name": i.name, "kind": i.kind })
                        })
                        .collect(),
                ),
            };
        }
        InputListener::default()
    }

    /// What an input plays changed: zones playing it are announced again.
    pub fn input_meta_changed(&self, input_id: &str) {
        let snaps: Vec<ZoneSnapshot> = self
            .zones
            .lock()
            .iter()
            .filter_map(|(id, z)| {
                let st = z.state.lock();
                (st.input_id() == Some(input_id)).then(|| st.snapshot(id))
            })
            .collect();
        for snap in snaps {
            let _ = self.events.send(Event::ZoneChanged { zone: snap });
        }
    }

    pub fn output(&self, id: &str) -> Option<Arc<Output>> {
        self.outputs.lock().iter().find(|o| o.id == id).cloned()
    }

    /// Register a new output (e.g. an endpoint that just connected) in a zone of its own.
    /// An existing output with the same id is replaced.
    /// Returns the new zone id, or `None` if the user has hidden this output.
    pub fn add_output(&self, output: Arc<Output>) -> Option<String> {
        let _m = self.membership.lock();
        self.remove_output_now(&output.id);
        apply_range(&self.settings, &output);
        output.set_name(self.names.custom(&output.id).as_deref());
        // Back within a few minutes (reconnected): its software volume and mute as they were.
        let back = self.gone.lock().remove(&output.id).filter(|g| g.at.elapsed() < COMEBACK);
        if let Some(g) = &back {
            if !output.has_device_volume() {
                output.set_volume(g.volume);
                output.set_muted(g.muted);
            }
        }
        self.outputs.lock().push(output.clone());
        let _ = self.events.send(Event::OutputsChanged);
        if self.is_enabled(&output.id) {
            let oid = output.id.clone();
            let id = self.spawn_zone(vec![output]);
            self.restore_pending();
            // …and its group, if one of its partners is still there.
            if let Some(g) = back {
                let mine = self.zone_of_output(&oid);
                let partner = g.peers.iter().filter_map(|p| self.zone_of_output(p)).find(|z| Some(z) != mine.as_ref());
                if let (Some(mine), Some(partner)) = (mine, partner) {
                    if self.group(&partner, &[mine]).is_ok() {
                        tracing::info!("{oid} is back: rejoined its group");
                    }
                }
            }
            // The restore may have grouped the new output into another zone.
            Some(self.zone_of_output(&oid).unwrap_or(id))
        } else {
            None
        }
    }

    /// Unregister this exact output, unless it was already replaced by a newer one with the
    /// same id (an endpoint that reconnected before its old connection timed out).
    pub fn remove_output_if(&self, output: &Arc<Output>) {
        let _m = self.membership.lock();
        let current = self.outputs.lock().iter().any(|o| Arc::ptr_eq(o, output));
        if current {
            self.remove_output_now(&output.id);
        }
    }

    /// Unregister an output; its zone shrinks, or disappears if it was the only output.
    pub fn remove_output(&self, output_id: &str) {
        let _m = self.membership.lock();
        self.remove_output_now(output_id);
    }

    fn remove_output_now(&self, output_id: &str) {
        if let Some(o) = self.output(output_id) {
            let peers = self.zone_of_output(output_id).and_then(|z| self.zones.lock().get(&z).map(|z| z.output_ids())).unwrap_or_default().into_iter().filter(|p| p != output_id).collect();
            let mut gone = self.gone.lock();
            gone.retain(|_, g| g.at.elapsed() < COMEBACK);
            gone.insert(output_id.to_string(), Gone { volume: o.volume(), muted: o.muted(), peers, at: std::time::Instant::now() });
        }
        let existed = {
            let mut outs = self.outputs.lock();
            let before = outs.len();
            outs.retain(|o| o.id != output_id);
            outs.len() != before
        };
        if !existed {
            return;
        }
        self.detach(output_id);
        let _ = self.events.send(Event::OutputsChanged);
    }

    pub fn snapshots(&self) -> Vec<ZoneSnapshot> {
        self.zones.lock().iter().map(|(id, z)| z.state.lock().snapshot(id)).collect()
    }

    pub fn snapshot(&self, id: &str) -> Option<ZoneSnapshot> {
        self.zones.lock().get(id).map(|z| z.state.lock().snapshot(id))
    }

    pub fn send(&self, zone: &str, cmd: Cmd) -> Result<()> {
        let zones = self.zones.lock();
        let z = zones.get(zone).ok_or_else(|| anyhow!("no such zone: {zone}"))?;
        z.tx.send(cmd).map_err(|_| anyhow!("zone {zone} is not running"))
    }

    /// The zone currently containing `output_id`.
    pub fn zone_of_output(&self, output_id: &str) -> Option<String> {
        self.zones.lock().iter().find(|(_, z)| z.output_ids().iter().any(|o| o == output_id)).map(|(id, _)| id.clone())
    }

    /// Merge `others` into `leader`. The leader keeps its queue and playback.
    pub fn group(&self, leader: &str, others: &[String]) -> Result<ZoneSnapshot> {
        let removed: Vec<Zone> = {
            let mut zones = self.zones.lock();
            if !zones.contains_key(leader) {
                bail!("no such zone: {leader}");
            }
            for o in others {
                if o == leader || !zones.contains_key(o) {
                    bail!("cannot group zone {o}");
                }
            }
            others.iter().filter_map(|o| zones.remove(o)).collect()
        };
        let mut outputs = self.zones.lock()[leader].state.lock().outputs.clone();
        for z in &removed {
            outputs.extend(z.state.lock().outputs.iter().cloned());
        }
        let ids: Vec<String> = others.to_vec();
        drop(removed); // stops their players
        for id in ids {
            let _ = self.events.send(Event::ZoneRemoved { zone_id: id });
        }
        self.send(leader, Cmd::SetOutputs(outputs))?;
        self.wait_snapshot(leader)
    }

    /// Detach one output from its zone into a new zone of its own.
    pub fn split(&self, zone: &str, output_id: &str) -> Result<String> {
        let output = self.output(output_id).ok_or_else(|| anyhow!("no such output: {output_id}"))?;
        let remaining: Vec<Arc<Output>> = {
            let zones = self.zones.lock();
            let z = zones.get(zone).ok_or_else(|| anyhow!("no such zone: {zone}"))?;
            let outs = z.state.lock().outputs.clone();
            if !outs.iter().any(|o| o.id == output_id) {
                bail!("output {output_id} is not in zone {zone}");
            }
            if outs.len() == 1 {
                bail!("zone {zone} has only one output");
            }
            outs.into_iter().filter(|o| o.id != output_id).collect()
        };
        self.send(zone, Cmd::SetOutputs(remaining))?;
        Ok(self.spawn_zone(vec![output]))
    }

    /// Split a grouped zone back into one zone per output. The first output keeps the queue.
    pub fn ungroup(&self, zone: &str) -> Result<Vec<String>> {
        let outs: Vec<Arc<Output>> = {
            let zones = self.zones.lock();
            let z = zones.get(zone).ok_or_else(|| anyhow!("no such zone: {zone}"))?;
            let outs = z.state.lock().outputs.clone();
            outs
        };
        if outs.len() < 2 {
            return Ok(Vec::new());
        }
        // One change for the old zone: its outputs only update once its player has handled the
        // command, so splitting one output after another would read a stale list (with three
        // or more, an output ended up in two zones).
        self.send(zone, Cmd::SetOutputs(vec![outs[0].clone()]))?;
        Ok(outs[1..].iter().map(|o| self.spawn_zone(vec![o.clone()])).collect())
    }

    /// Move the queue (and playback position) from one zone to another.
    pub fn transfer(&self, from: &str, to: &str) -> Result<()> {
        if from == to {
            bail!("source and destination are the same zone");
        }
        let (items, start, position_ms, play) = {
            let zones = self.zones.lock();
            let src = zones.get(from).ok_or_else(|| anyhow!("no such zone: {from}"))?;
            if !zones.contains_key(to) {
                bail!("no such zone: {to}");
            }
            let st = src.state.lock();
            (st.queue.clone(), st.index.unwrap_or(0), st.position_ms, st.play_state == PlayState::Playing)
        };
        self.send(from, Cmd::Clear)?;
        self.send(to, Cmd::SetQueue { items, start, position_ms, play })
    }

    /// Commands are async; give the player a moment so API responses reflect the change.
    fn wait_snapshot(&self, zone: &str) -> Result<ZoneSnapshot> {
        std::thread::sleep(std::time::Duration::from_millis(50));
        self.snapshot(zone).ok_or_else(|| anyhow!("no such zone: {zone}"))
    }

    /// Play a TIDAL album or track on the zone's Sonos speakers, which stream it with the
    /// account linked in the Sonos app. Only zones made entirely of Sonos speakers qualify.
    /// Spotify plays through Hearth's own Spotify Connect devices instead (`crate::spotify`).
    pub fn play_streaming(&self, zone: &str, service: &str, kind: &str, id: &str, title: &str, items: Vec<QueueItem>, start: usize) -> Result<()> {
        let outputs = {
            let zones = self.zones.lock();
            let z = zones.get(zone).ok_or_else(|| anyhow!("no such zone: {zone}"))?;
            let o = z.state.lock().outputs.clone();
            o
        };
        let name = match service {
            "tidal" => "TIDAL",
            "spotify" => bail!("Spotify plays through Hearth's Spotify devices: pick this zone's device (\"Hearth – …\") in the Spotify app. Starting Spotify from Hearth comes in a later update."),
            _ => bail!("unknown service {service}"),
        };
        let Some((coord, followers)) = crate::output::upnp::sonos_group(&outputs) else {
            bail!("{name} can only play on Sonos speakers (they stream it with the account linked in the Sonos app); pick a Sonos zone");
        };
        // A single track plays alone; an album starts at `start`.
        let (enqueue_uri, metadata) = crate::upnp::service_enqueue(service, kind, id, title).ok_or_else(|| anyhow!("unsupported {name} item"))?;
        let start_track = if kind == "album" { start as u32 + 1 } else { 1 };
        let ctl = crate::upnp::Ctl::PlayQueue { enqueue_uri, metadata, start_track, followers: followers.iter().map(|f| f.renderer.clone()).collect() };
        let label = format!("{name} via Sonos");
        self.send(zone, Cmd::PlayExternal { label, items, start: if kind == "album" { start } else { 0 }, coordinator: coord, ctl })
    }

    /// Give a zone a custom name (stored for its exact set of outputs). Empty resets it.
    pub fn rename(&self, zone: &str, name: &str) -> Result<ZoneSnapshot> {
        let outputs = {
            let zones = self.zones.lock();
            let z = zones.get(zone).ok_or_else(|| anyhow!("no such zone: {zone}"))?;
            let o = z.state.lock().outputs.clone();
            o
        };
        if name.chars().count() > 80 {
            bail!("name is too long (max 80 characters)");
        }
        self.names.set(&outputs, Some(name))?;
        // Group names may be built from single-output names, so refresh every zone.
        let ids: Vec<String> = self.zones.lock().keys().cloned().collect();
        for id in ids {
            let _ = self.send(&id, Cmd::Refresh);
        }
        self.wait_snapshot(zone)
    }

    /// Output names changed (e.g. a bridge renamed): zones and clients pick them up.
    pub fn names_changed(&self) {
        let ids: Vec<String> = self.zones.lock().keys().cloned().collect();
        for id in ids {
            let _ = self.send(&id, Cmd::Refresh);
        }
        let _ = self.events.send(Event::OutputsChanged);
    }

    /// Rename one output (speaker) everywhere; empty: the device's own name. Same as renaming
    /// the zone it has on its own.
    pub fn rename_output(&self, output_id: &str, name: &str) -> Result<()> {
        let o = self.output(output_id).ok_or_else(|| anyhow!("no such output: {output_id}"))?;
        if name.chars().count() > 80 {
            bail!("name is too long (max 80 characters)");
        }
        self.names.set(&[o], Some(name))?;
        let ids: Vec<String> = self.zones.lock().keys().cloned().collect();
        for id in ids {
            let _ = self.send(&id, Cmd::Refresh);
        }
        let _ = self.events.send(Event::OutputsChanged);
        Ok(())
    }

    /// Set a zone's icon (stored for its exact set of outputs). `None` resets it.
    pub fn set_icon(&self, zone: &str, icon: Option<&str>) -> Result<ZoneSnapshot> {
        if let Some(i) = icon {
            if !valid_icon(i) {
                bail!("invalid icon name");
            }
        }
        let outputs = {
            let zones = self.zones.lock();
            let z = zones.get(zone).ok_or_else(|| anyhow!("no such zone: {zone}"))?;
            let o = z.state.lock().outputs.clone();
            o
        };
        self.names.set_icon(&outputs, icon)?;
        // Groups may inherit a speaker's icon, so refresh every zone.
        let ids: Vec<String> = self.zones.lock().keys().cloned().collect();
        for id in ids {
            let _ = self.send(&id, Cmd::Refresh);
        }
        self.wait_snapshot(zone)
    }

    pub fn shutdown(&self) {
        self.save();
        self.zones.lock().clear();
    }
}

/// Apply stored per-output settings (volume range, equalizer) to a newly registered output.
fn apply_range(settings: &Settings, o: &Output) {
    if let Some(ms) = settings.output_latency(&o.id) {
        o.set_latency_ms(ms);
        let ids: std::collections::BTreeSet<String> = settings.kv(LATENCY_POSITION).and_then(|j| serde_json::from_str(&j).ok()).unwrap_or_default();
        o.set_latency_after_position(ids.contains(&o.id));
    }
    if let Some(ms) = settings.output_sync_offset(&o.id) {
        o.set_sync_offset_ms(ms);
    }
    if let Some(eq) = settings.output_eq(&o.id) {
        o.set_eq(Some(eq));
    }
    if let Some(c) = settings.output_correction(&o.id) {
        o.set_correction(Some(c));
    }
    if let Some((min, max)) = settings.volume_ranges().get(&o.id).copied() {
        if let Ok(r) = crate::output::VolumeRange::new(min, max) {
            o.set_range(r);
        }
    }
}
