//! Spotify tracks in Hearth's queue (Spotify library plan, phases 3 and 4).
//!
//! A queue entry with a `spotify:track:…` uri plays through one of Hearth's Spotify devices:
//! the zone asks [`start`] for it, which has the device play that one track (Web API, at the
//! entry's position) and hands back the device's live input, which the zone then plays like
//! any input. The device is *driven* by that zone while it does ([`Driven`]); the device's own
//! zone-following (`playback.rs`) stands aside meanwhile.
//!
//! From the SDK's reports ([`on_state`]):
//! - **The end:** the track seen playing, then paused at 0 (Spotify stops after the one track),
//!   or another track starting near the end (autoplay): the zone moves on
//!   ([`Cmd::ServiceEnded`]).
//! - **Gapless (phase 4):** 15 s before the end, when the zone's next entry is a Spotify track
//!   too, it's added to Spotify's own queue on the device. When it starts there the zone moves
//!   its index on without reopening the input ([`Cmd::ServiceAdvanced`]). If the zone's next
//!   entry changed meanwhile, the track that started is treated as an end and the right one is
//!   played (a short glitch; Spotify's queue can't be edited).
//! - **One stream per account:** Spotify plays on one device at a time. Starting a track for one
//!   zone stops another zone's, and Spotify moving playback away (the phone, another device)
//!   pauses the zone. Both say why.
//!
//! [`zone_changed`]: the zone paused, stopped or went on to music of its own: the device is
//! paused and no longer driven. Playing again starts the track again at the zone's position.

use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use anyhow::{Result, bail};
use serde_json::json;

use crate::events::Event;
use crate::spotify::devices::{Device, Devices};
use crate::spotify::playback::PageState;
use crate::zone::{Cmd, PlayState, QueueItem, ZoneSnapshot};

/// How long before a track's end the next one goes into Spotify's queue.
const QUEUE_AHEAD: Duration = Duration::from_secs(15);
/// After starting a track, how long older reports of the device are not taken for its end.
const SETTLE: Duration = Duration::from_secs(3);

/// What a driven device plays for which zone.
#[derive(Debug, Clone)]
pub struct Driven {
    pub zone: String,
    /// The queue entry (uid) and its track.
    pub uid: u64,
    pub uri: String,
    pub duration_ms: u64,
    pub started: Instant,
    /// The track was seen playing on the device since it was started.
    pub seen: bool,
    /// The end was reported to the zone already.
    pub ended: bool,
    /// The next entry (uid, uri) added to Spotify's queue for a gapless change.
    pub queued: Option<(u64, String)>,
    /// The last position the device reported.
    pub last_pos: u64,
}

static DEVICES: OnceLock<Arc<Devices>> = OnceLock::new();

/// Called once the devices are attached to the zones.
pub fn init(devices: Arc<Devices>) {
    let _ = DEVICES.set(devices);
}

fn notice(body: String) {
    tracing::info!("Spotify: {body}");
    if let Some(tx) = crate::capture::events_tx() {
        let _ = tx.send(Event::PluginNotice { plugin: "spotify".into(), title: "Spotify".into(), body, user: None });
    }
}

/// The device a zone's queue plays Spotify through: the zone's own when it has one, else one
/// this zone already uses, else one that isn't busy (its own zone not on it), else any ready one.
fn choose(devices: &Devices, zone: &str) -> Result<(Arc<Device>, String)> {
    let ready: Vec<(Arc<Device>, String)> = devices.running_devices().into_iter().filter_map(|d| d.status().spotify_id.map(|sid| (d, sid))).collect();
    if ready.is_empty() {
        bail!("no Spotify device is ready: add one in Settings → Streaming and radio → Spotify");
    }
    let own = devices.for_zone(zone);
    let zones = devices.zones.get();
    let busy = |d: &Device| {
        zones
            .and_then(|z| z.zone_of_output(&d.conf.output))
            .and_then(|zid| zones.and_then(|z| z.snapshot(&zid)))
            .is_some_and(|s| s.input.as_deref() == Some(d.input().as_str()) && s.state == PlayState::Playing)
    };
    let pick = ready
        .iter()
        .find(|(d, _)| own.as_ref().is_some_and(|o| Arc::ptr_eq(o, d)))
        .or_else(|| ready.iter().find(|(d, _)| d.driven.lock().as_ref().is_some_and(|x| x.zone == zone)))
        .or_else(|| ready.iter().find(|(d, _)| !busy(d)))
        .or_else(|| ready.first())
        .cloned();
    pick.ok_or_else(|| anyhow::anyhow!("no Spotify device is ready"))
}

/// Has a Spotify device play `item` from `secs` on for `zone`; returns the device's live input
/// for the zone to play. Blocking (one Web API call).
pub fn start(zone: &str, item: &QueueItem, secs: f64) -> Result<String> {
    let Some(devices) = DEVICES.get() else { bail!("Spotify isn't running") };
    let Some(uri) = item.spotify_uri() else { bail!("not a Spotify track") };
    if !devices.account().connected() {
        bail!("Spotify isn't connected (Settings → Streaming and radio → Spotify)");
    }
    let (dev, sid) = choose(devices, zone)?;
    let zones = devices.zones.get().cloned();
    // one stream per account: whatever else Hearth had Spotify play stops now
    for d in devices.running_devices() {
        let other = d.driven.lock().take();
        if let (Some(o), Some(z)) = (other.filter(|o| o.zone != zone), &zones) {
            let _ = z.send(&o.zone, Cmd::Pause);
            let to = z.snapshot(zone).map(|s| s.name).unwrap_or_else(|| zone.to_string());
            let from = z.snapshot(&o.zone).map(|s| s.name).unwrap_or_else(|| o.zone.clone());
            notice(format!("{from} paused: Spotify plays in {to} now (one account plays in one place)"));
        }
    }
    *dev.driven.lock() = Some(Driven {
        zone: zone.to_string(),
        uid: item.uid,
        uri: uri.to_string(),
        duration_ms: item.duration_ms.max(0) as u64,
        started: Instant::now(),
        seen: false,
        ended: false,
        queued: None,
        last_pos: (secs * 1000.0) as u64,
    });
    {
        let mut l = dev.local.lock();
        l.hearth_changed = Some(Instant::now());
        l.switched = Some(Instant::now());
    }
    let body = json!({ "uris": [uri], "position_ms": (secs.max(0.0) * 1000.0) as u64 });
    let account = devices.account();
    if let Err(e) = dev.call(&sid, |sid| crate::spotify::webapi::play(&account, sid, &body)) {
        dev.driven.lock().take();
        return Err(e);
    }
    tracing::info!("Spotify: zone {zone} plays {uri} through {}", dev.conf.name);
    Ok(dev.input())
}

/// The SDK reported a driven device's state: follow the track to its end (or to the next one
/// in Spotify's queue). Returns false when the device isn't driven (its own zone-following
/// handles the report).
pub fn on_state(devices: &Devices, dev: &Arc<Device>, st: &PageState) -> bool {
    let Some(zones) = devices.zones.get() else { return false };
    let mut guard = dev.driven.lock();
    let Some(d) = guard.as_mut() else { return false };
    let track = st.track.as_ref().map(|t| t.uri.as_str()).unwrap_or("");
    let settled = d.started.elapsed() > SETTLE;
    if track == d.uri {
        if !st.paused {
            d.seen = true;
        }
        d.last_pos = st.position_ms;
        if d.seen && st.paused && st.position_ms == 0 && !d.ended {
            // Spotify played the one track and stopped
            d.ended = true;
            let (zone, uid) = (d.zone.clone(), d.uid);
            drop(guard);
            let _ = zones.send(&zone, Cmd::ServiceEnded { uid });
            return true;
        }
        if d.seen && !st.paused && d.queued.is_none() && d.duration_ms > 0 && d.duration_ms.saturating_sub(st.position_ms) < QUEUE_AHEAD.as_millis() as u64 {
            queue_next(devices, dev, d);
        }
        return true;
    }
    if let Some((next_uid, next_uri)) = d.queued.clone().filter(|(_, u)| u == track) {
        // Spotify went on to the track added to its queue
        let zone = d.zone.clone();
        let from = d.uid;
        let still_next = zones.snapshot(&zone).is_some_and(|z| next_entry(&z, from).is_some_and(|n| n.uid == next_uid));
        if still_next {
            *d = Driven {
                zone: zone.clone(),
                uid: next_uid,
                uri: next_uri,
                duration_ms: entry_duration(zones, &zone, next_uid),
                started: Instant::now(),
                seen: !st.paused,
                ended: false,
                queued: None,
                last_pos: st.position_ms,
            };
            drop(guard);
            let _ = zones.send(&zone, Cmd::ServiceAdvanced { from, to: next_uid });
        } else {
            // the zone's queue changed after Spotify's was set: end here, the zone plays the right one
            d.ended = true;
            drop(guard);
            let _ = zones.send(&zone, Cmd::ServiceEnded { uid: from });
        }
        return true;
    }
    if !settled || !d.seen || d.ended {
        return true; // an older report, or the track hasn't started yet
    }
    let near_end = d.duration_ms > 0 && d.last_pos + 10_000 >= d.duration_ms;
    let (zone, uid) = (d.zone.clone(), d.uid);
    if !track.is_empty() && near_end {
        // autoplay went on after our track: that's its end
        d.ended = true;
        drop(guard);
        let _ = zones.send(&zone, Cmd::ServiceEnded { uid });
        return true;
    }
    // Spotify plays something else here, or plays elsewhere now (the phone, another device):
    // the zone pauses and the device is free again
    guard.take();
    drop(guard);
    let _ = zones.send(&zone, Cmd::Pause);
    let name = zones.snapshot(&zone).map(|s| s.name).unwrap_or(zone);
    notice(format!("{name} paused: Spotify is playing somewhere else now"));
    track.is_empty() // a new track on this device: its own zone-following takes over
}

fn next_entry(z: &ZoneSnapshot, uid: u64) -> Option<&QueueItem> {
    if z.repeat == crate::zone::Repeat::One {
        return None;
    }
    let i = z.queue.iter().position(|q| q.uid == uid)?;
    z.queue.get(i + 1)
}

fn entry_duration(zones: &crate::zone::ZoneManager, zone: &str, uid: u64) -> u64 {
    zones.snapshot(zone).and_then(|z| z.queue.iter().find(|q| q.uid == uid).map(|q| q.duration_ms.max(0) as u64)).unwrap_or(0)
}

/// The zone's next entry is a Spotify track too: add it to Spotify's queue on the device, so
/// it follows without a gap.
fn queue_next(devices: &Devices, dev: &Arc<Device>, d: &mut Driven) {
    let Some(zones) = devices.zones.get() else { return };
    let Some(z) = zones.snapshot(&d.zone) else { return };
    let Some(next) = next_entry(&z, d.uid) else { return };
    let Some(uri) = next.spotify_uri() else { return };
    let Some(sid) = dev.status().spotify_id else { return };
    d.queued = Some((next.uid, uri.to_string()));
    let (account, uri, name, dev) = (devices.account(), uri.to_string(), dev.conf.name.clone(), dev.clone());
    std::thread::spawn(move || {
        if let Err(e) = dev.call(&sid, |sid| crate::spotify::webapi::add_to_queue(&account, sid, &uri)) {
            tracing::warn!("Spotify device {name}: couldn't queue the next track ({e:#}); it follows after a short gap");
        }
    });
}

/// A zone changed: a driven device stops when its zone paused or stopped, or went past the
/// entry. (An entry ahead of the one heard is fine: the zone opens the next one before the
/// current has been heard to its end.)
pub fn zone_changed(devices: &Devices, zone: &ZoneSnapshot) {
    // The zone as it is now, not as the event saw it: events arrive late, and one from just
    // before the zone restarted the entry (outputs changed, a seek) mustn't stop the device the
    // restart has just started again (the end of the track would go unnoticed).
    let now = devices.zones.get().and_then(|z| z.snapshot(&zone.id));
    let zone = now.as_ref().unwrap_or(zone);
    for dev in devices.running_devices() {
        let stop = {
            let g = dev.driven.lock();
            let Some(d) = g.as_ref().filter(|d| d.zone == zone.id) else { continue };
            let at = zone.queue.iter().position(|q| q.uid == d.uid);
            zone.state != PlayState::Playing || at.is_none() || zone.index.is_some_and(|i| at.is_some_and(|a| i > a))
        };
        if stop {
            pause(&dev);
        }
    }
}

fn pause(dev: &Device) {
    dev.driven.lock().take();
    dev.local.lock().hearth_changed = Some(Instant::now());
    dev.command(json!({ "type": "cmd", "action": "pause" }));
}

/// The zone opened something else than the Spotify entry it had a device play (the track
/// ended and the next is music of its own, a jump, a seek elsewhere): that device stops.
pub fn release(zone: &str) {
    let Some(devices) = DEVICES.get() else { return };
    for dev in devices.running_devices() {
        if dev.driven.lock().as_ref().is_some_and(|d| d.zone == zone) {
            pause(&dev);
        }
    }
}

/// Is any Spotify device ready to play for a queue? (Queuing Spotify music without one is
/// refused with a hint instead of failing track by track.)
pub fn any_ready() -> bool {
    DEVICES.get().is_some_and(|d| d.running_devices().iter().any(|x| x.status().spotify_id.is_some()))
}

/// Is this device driven by a zone's queue right now?
pub fn driven(dev: &Device) -> bool {
    dev.driven.lock().is_some()
}
