//! What a Spotify device plays, and how its zone follows it (Spotify Connect plan, phase 4).
//!
//! The player page forwards the SDK's `player_state_changed` as a compact `state` message and
//! the SDK's volume as `volume` (see `web/spotify/player.js`). From those:
//!
//! - **Metadata:** the track goes to [`crate::recognize`] for the device's live input, so a
//!   zone playing it shows title, artist, album, cover and position like a library track, and
//!   the listening history counts it. The upcoming tracks, shuffle and repeat are kept here
//!   ([`info`]) and appear in the zone snapshot (`spotify`).
//! - **Which zone:** the zone that holds the device's speaker right now (it follows grouping).
//! - **Switch-over:** when Spotify starts playing, that zone switches to the device's input;
//!   when the zone plays something else (or is paused or stopped by anyone), Spotify is paused,
//!   so two sources never play at once. Short guards keep the two sides from fighting while a
//!   command is on its way.
//! - **Controls:** play/pause, next, previous and seek on such a zone go to the page (the SDK);
//!   shuffle and repeat go through the Web API ([`crate::spotify::webapi`]).
//! - **Volume:** the SDK's volume (what the Spotify app's slider sets) is compensated in the
//!   capture, so the music reaches Hearth at full level. With "Spotify controls the zone
//!   volume" (on by default) the zone's volume follows the slider, and Hearth's volume changes
//!   go back to the slider; off, the slider changes nothing.

use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::events::Event;
use crate::settings::Settings;
use crate::spotify::devices::{Device, Devices};
use crate::zone::{Cmd, PlayState, ZoneManager, ZoneSnapshot};

const OPTIONS_KV: &str = "spotify_options";
/// After one side changed the playing state, the other side doesn't react to the opposite for
/// this long (the command is still on its way).
const GUARD: Duration = Duration::from_secs(4);

/// Settings for playback (kv `spotify_options`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Options {
    /// The Spotify app's volume slider moves the zone's volume (and back).
    #[serde(default = "yes")]
    pub volume_follows: bool,
    /// Spotify devices' sound may be recorded (off by default: Spotify's terms forbid
    /// recording; the choice and its risk are the owner's).
    #[serde(default)]
    pub allow_recording: bool,
    /// Whose listening Spotify plays are (a user id; multi-user): the Spotify account is one
    /// person's, so its plays go into their history. None: the household's (no one's "Me").
    #[serde(default)]
    pub listener: Option<i64>,
}

fn yes() -> bool {
    true
}

impl Default for Options {
    fn default() -> Self {
        Self { volume_follows: true, allow_recording: false, listener: None }
    }
}

pub fn options(settings: &Settings) -> Options {
    settings.kv(OPTIONS_KV).and_then(|j| serde_json::from_str(&j).ok()).unwrap_or_default()
}

/// May Spotify devices be recorded ([`Options::allow_recording`])?
pub fn recording_allowed(settings: &Settings) -> bool {
    options(settings).allow_recording
}

pub fn set_options(settings: &Settings, o: &Options) -> anyhow::Result<()> {
    settings.set_kv(OPTIONS_KV, &serde_json::to_string(o)?)
}

/// A track as the page reports it.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Track {
    #[serde(default)]
    pub uri: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub artists: String,
    #[serde(default)]
    pub album: String,
    #[serde(default)]
    pub image: Option<String>,
    #[serde(default)]
    pub duration_ms: u64,
}

/// The page's `state` message (the SDK's `player_state_changed`, made small).
#[derive(Debug, Clone, Default, Deserialize)]
pub struct PageState {
    #[serde(default)]
    pub paused: bool,
    #[serde(default)]
    pub position_ms: u64,
    #[serde(default)]
    pub shuffle: bool,
    /// 0 off, 1 the whole context, 2 the track.
    #[serde(default)]
    pub repeat: u8,
    pub track: Option<Track>,
    #[serde(default)]
    pub next: Vec<Track>,
}

/// An upcoming track, as zones show it.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Upcoming {
    pub title: String,
    pub artist: String,
    pub uri: String,
}

/// What a device plays, for the zone snapshot (`spotify`).
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Info {
    /// Hearth's id of the device.
    pub device: String,
    /// Its name in the Spotify app.
    pub name: String,
    pub playing: bool,
    pub track_uri: Option<String>,
    pub next: Vec<Upcoming>,
    pub shuffle: bool,
    /// "off", "context" or "track".
    pub repeat: &'static str,
}

static INFO: OnceLock<Mutex<HashMap<String, Info>>> = OnceLock::new();

fn infos() -> &'static Mutex<HashMap<String, Info>> {
    INFO.get_or_init(|| Mutex::new(HashMap::new()))
}

/// What the Spotify device behind a live input plays (none for other inputs).
pub fn info(input_id: &str) -> Option<Info> {
    infos().lock().get(input_id).cloned()
}

/// The device stopped: forget what it played.
pub fn forget(input_id: &str) {
    infos().lock().remove(input_id);
    crate::recognize::set(input_id, hearth_core::proto::InputMeta { dev: String::new(), ..Default::default() });
}

/// What the page last said, and the guards against both sides fighting.
#[derive(Debug, Default)]
pub struct Local {
    /// Spotify is playing (not paused) right now.
    pub playing: bool,
    /// When Spotify itself last started or paused.
    pub spotify_changed: Option<Instant>,
    /// When Hearth last paused or resumed Spotify.
    pub hearth_changed: Option<Instant>,
    /// When Hearth last switched the zone to the input (or told it to play).
    pub switched: Option<Instant>,
    /// The volume both sides agree on (percent), with "Spotify controls the zone volume".
    pub mirrored: Option<u32>,
}

fn recent(t: Option<Instant>) -> bool {
    t.is_some_and(|t| t.elapsed() < GUARD)
}

fn repeat_word(r: u8) -> &'static str {
    match r {
        1 => "context",
        2 => "track",
        _ => "off",
    }
}

/// The zone that holds the device's speaker, and its snapshot.
fn zone_of(zones: &ZoneManager, dev: &Device) -> Option<(String, ZoneSnapshot)> {
    let id = zones.zone_of_output(&dev.conf.output)?;
    let snap = zones.snapshot(&id)?;
    Some((id, snap))
}

/// Switch a zone to the device's input and play it.
fn switch_zone(zones: &ZoneManager, zone: &str, dev: &Device) {
    let Some(src) = crate::capture::get(&dev.input()) else { return };
    let mut item = crate::api::input_item(&src);
    // the Spotify account's person: the plays go into their history
    if let Some(u) = options(zones.settings()).listener.and_then(|id| crate::users::get(zones.settings(), id).ok().flatten()) {
        item.added_by = Some(u.id);
        item.added_by_name = Some(u.name);
    }
    if let Err(e) = zones.send(zone, Cmd::PlayNow(vec![item])) {
        tracing::warn!("Spotify device {}: couldn't switch its zone: {e:#}", dev.conf.name);
    }
}

impl Devices {
    /// Hearth's zones and their events: from now on zones follow the devices (call once, with
    /// the tokio runtime).
    pub fn attach(self: &Arc<Self>, zones: Arc<ZoneManager>, mut events: tokio::sync::broadcast::Receiver<Event>) {
        if self.zones.set(zones).is_err() {
            return;
        }
        crate::spotify::queue::init(self.clone());
        let me = self.clone();
        tokio::spawn(async move {
            loop {
                match events.recv().await {
                    Ok(Event::ZoneChanged { zone }) => me.zone_changed(&zone),
                    Ok(_) => {}
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                }
            }
        });
    }

    fn zones(&self) -> Option<&Arc<ZoneManager>> {
        self.zones.get()
    }

    /// The running device whose speaker is in this zone (the first, if several are).
    pub fn for_zone(&self, zone: &str) -> Option<Arc<Device>> {
        let snap = self.zones()?.snapshot(zone)?;
        let running = self.running_devices();
        running.into_iter().find(|d| snap.outputs.iter().any(|o| o.id == d.conf.output))
    }

    /// The page reported the SDK's state.
    pub fn on_state(&self, dev: &Arc<Device>, state: Option<PageState>) {
        let input = dev.input();
        let st = state.unwrap_or_default();
        let playing = st.track.is_some() && !st.paused;
        // playing a track for a zone's queue: that zone follows it (crate::spotify::queue)
        if crate::spotify::queue::on_state(self, dev, &st) {
            let mut l = dev.local.lock();
            l.playing = playing;
            return;
        }
        // what the zone shows
        let track = st.track.clone().unwrap_or_default();
        crate::recognize::set(
            &input,
            hearth_core::proto::InputMeta {
                dev: String::new(),
                title: track.name.clone(),
                artist: track.artists.clone(),
                album: track.album.clone(),
                duration_ms: (track.duration_ms > 0).then_some(track.duration_ms),
                position_ms: Some(st.position_ms),
                playing,
                art_url: track.image.clone(),
                source: Some("spotify".into()),
                player: Some("Spotify".into()),
                ..Default::default()
            },
        );
        let info = Info {
            device: dev.id.clone(),
            name: dev.conf.name.clone(),
            playing,
            track_uri: st.track.as_ref().map(|t| t.uri.clone()).filter(|u| !u.is_empty()),
            next: st.next.iter().take(10).map(|t| Upcoming { title: t.name.clone(), artist: t.artists.clone(), uri: t.uri.clone() }).collect(),
            shuffle: st.shuffle,
            repeat: repeat_word(st.repeat),
        };
        let changed_info = infos().lock().insert(input.clone(), info.clone()).as_ref() != Some(&info);
        let was_playing = {
            let mut l = dev.local.lock();
            let was = l.playing;
            if was != playing {
                l.spotify_changed = Some(Instant::now());
            }
            l.playing = playing;
            was
        };
        let Some(zones) = self.zones() else { return };
        let Some((zone, snap)) = zone_of(zones, dev) else { return };
        let on_input = snap.input.as_deref() == Some(input.as_str());
        if playing {
            let l = dev.local.lock();
            // Hearth just paused it: that pause is on its way, don't take the zone back
            let paused_by_hearth = recent(l.hearth_changed) && !was_playing;
            drop(l);
            if !on_input && !paused_by_hearth {
                tracing::info!("Spotify device {}: Spotify started playing; zone {} switches to it", dev.conf.name, snap.name);
                dev.local.lock().switched = Some(Instant::now());
                switch_zone(zones, &zone, dev);
            } else if on_input && snap.state != PlayState::Playing {
                dev.local.lock().switched = Some(Instant::now());
                let _ = zones.send(&zone, Cmd::Play);
            }
        } else if on_input && snap.state == PlayState::Playing && was_playing {
            // paused in the Spotify app: the zone pauses too
            let _ = zones.send(&zone, Cmd::Pause);
        }
        if changed_info && on_input {
            let _ = zones.send(&zone, Cmd::Refresh);
        }
    }

    /// Playback was started from Hearth (Play on a zone, Move here): switch the zone to the
    /// device's input right away, before Spotify's state arrives.
    pub fn started_from_hearth(&self, dev: &Arc<Device>) {
        let Some(zones) = self.zones() else { return };
        let Some((zone, snap)) = zone_of(zones, dev) else { return };
        {
            let mut l = dev.local.lock();
            l.switched = Some(Instant::now());
            l.hearth_changed = None;
        }
        if snap.input.as_deref() != Some(dev.input().as_str()) {
            switch_zone(zones, &zone, dev);
        } else if snap.state != PlayState::Playing {
            let _ = zones.send(&zone, Cmd::Play);
        }
    }

    /// The page reported the SDK's volume (0–1): what the Spotify app's slider says.
    pub fn on_volume(&self, dev: &Arc<Device>, v: f32) {
        let v = v.clamp(0.0, 1.0);
        // the music reaches Hearth at full level whatever the slider says
        dev.gain.store((1.0 / v.max(0.01)).to_bits(), Ordering::Relaxed);
        let Some(zones) = self.zones() else { return };
        if !options(&self.settings).volume_follows {
            return;
        }
        let pct = (v * 100.0).round() as u32;
        {
            let mut l = dev.local.lock();
            if l.mirrored == Some(pct) {
                return;
            }
            l.mirrored = Some(pct);
        }
        let Some((_, snap)) = zone_of(zones, dev) else { return };
        if snap.input.as_deref() != Some(dev.input().as_str()) {
            return;
        }
        for o in &snap.outputs {
            if let Some(out) = zones.output(&o.id) {
                out.set_volume(pct);
            }
        }
        let _ = zones.send(&snap.id, Cmd::Refresh);
    }

    /// A zone changed: pause Spotify when its zone left the input (or was paused or stopped by
    /// someone), resume it when the zone was told to play the input again, and send Hearth's
    /// volume back to the Spotify app's slider.
    fn zone_changed(&self, zone: &ZoneSnapshot) {
        crate::spotify::queue::zone_changed(self, zone);
        for dev in self.running_devices() {
            if !zone.outputs.iter().any(|o| o.id == dev.conf.output) || crate::spotify::queue::driven(&dev) {
                continue;
            }
            let input = dev.input();
            let on_input = zone.input.as_deref() == Some(input.as_str());
            let mut l = dev.local.lock();
            if l.playing && (!on_input || zone.state != PlayState::Playing) && !recent(l.switched) && !recent(l.spotify_changed) {
                tracing::info!("Spotify device {}: its zone plays something else or stopped; pausing Spotify", dev.conf.name);
                l.hearth_changed = Some(Instant::now());
                l.playing = false;
                drop(l);
                dev.command(json!({ "type": "cmd", "action": "pause" }));
                continue;
            }
            if !l.playing && on_input && zone.state == PlayState::Playing && info(&input).is_some_and(|i| i.track_uri.is_some()) && !recent(l.spotify_changed) && !recent(l.hearth_changed) {
                l.hearth_changed = Some(Instant::now());
                drop(l);
                dev.command(json!({ "type": "cmd", "action": "resume" }));
                continue;
            }
            if on_input && options(&self.settings).volume_follows {
                if let Some(v) = zone.outputs.first().map(|o| o.volume) {
                    if l.mirrored != Some(v) {
                        l.mirrored = Some(v);
                        drop(l);
                        dev.command(json!({ "type": "cmd", "action": "volume", "value": v as f64 / 100.0 }));
                    }
                }
            }
        }
    }

    /// Hearth's controls on a zone that plays a Spotify device: handled here (true) instead of
    /// by the zone's own queue.
    pub fn control(&self, zone: &str, action: &str, value: Option<u64>) -> anyhow::Result<bool> {
        let Some(zones) = self.zones() else { return Ok(false) };
        let Some(snap) = zones.snapshot(zone) else { return Ok(false) };
        let Some(dev) = self.running_devices().into_iter().find(|d| snap.input.as_deref() == Some(d.input().as_str())) else { return Ok(false) };
        let playing = dev.local.lock().playing;
        let page = |a: &str| {
            dev.local.lock().hearth_changed = Some(Instant::now());
            dev.command(json!({ "type": "cmd", "action": a, "value": value }));
        };
        match action {
            "play" => {
                page("resume");
                if snap.state != PlayState::Playing {
                    dev.local.lock().switched = Some(Instant::now());
                    let _ = zones.send(zone, Cmd::Play);
                }
            }
            "pause" => {
                page("pause");
                dev.local.lock().playing = false;
                let _ = zones.send(zone, Cmd::Pause);
            }
            "playpause" => return self.control(zone, if playing && snap.state == PlayState::Playing { "pause" } else { "play" }, value),
            "next" => dev.command(json!({ "type": "cmd", "action": "next" })),
            "previous" => dev.command(json!({ "type": "cmd", "action": "previous" })),
            "seek" => dev.command(json!({ "type": "cmd", "action": "seek", "value": value.unwrap_or(0) })),
            "stop" => {
                page("pause");
                dev.local.lock().playing = false;
                return Ok(false); // the zone stops as usual
            }
            _ => return Ok(false),
        }
        Ok(true)
    }
}

impl Device {
    /// A message for the player page (dropped while no page is connected).
    pub fn command(&self, v: Value) {
        if let Some((_, tx)) = self.page.lock().as_ref() {
            let _ = tx.send(v.to_string());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_state_parses_and_maps() {
        let s: PageState = serde_json::from_value(json!({
            "paused": false, "position_ms": 1200, "shuffle": true, "repeat": 1,
            "track": { "uri": "spotify:track:a", "name": "A", "artists": "X, Y", "album": "Al", "image": "https://i/a", "duration_ms": 200000 },
            "next": [{ "uri": "spotify:track:b", "name": "B", "artists": "Z" }]
        }))
        .unwrap();
        assert!(!s.paused && s.shuffle && s.track.as_ref().unwrap().artists == "X, Y" && s.next.len() == 1);
        assert_eq!(repeat_word(s.repeat), "context");
        assert_eq!(repeat_word(2), "track");
        assert_eq!(repeat_word(0), "off");
        let empty: PageState = serde_json::from_value(json!({})).unwrap();
        assert!(empty.track.is_none() && empty.next.is_empty());
        let o: Options = serde_json::from_str("{}").unwrap();
        assert!(o.volume_follows);
    }

    #[test]
    fn guards_expire() {
        assert!(!recent(None));
        assert!(recent(Some(Instant::now())));
        assert!(!recent(Some(Instant::now() - GUARD - Duration::from_millis(1))));
    }
}
