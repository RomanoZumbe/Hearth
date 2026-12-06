//! Audio outputs ("devices"). An output is something a zone can play to; a sink is an open
//! stream to it that the zone's player writes PCM into.

pub mod ha;
pub mod local;
pub mod mpd;
pub mod net;
pub mod null;
pub mod upnp;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use anyhow::Result;
use serde::Serialize;

/// The sink interface is shared with `hearth-bridge`.
pub use hearth_core::sink::{Sink, SinkStats};

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum OutputKind {
    Local,
    Endpoint,
    /// The web app in a browser, speaking HEP over a WebSocket.
    Browser,
    Upnp,
    Mpd,
    Cast,
    /// A Snapcast client (`snapclient`), following Hearth's clock.
    Snapcast,
    /// A Home Assistant media player (`crate::homeassistant`).
    Ha,
    Null,
}

pub type SinkFactory = Box<dyn Fn() -> Result<Box<dyn Sink>> + Send + Sync>;

/// Device-side volume control (e.g. UPnP RenderingControl): called with (volume, muted).
pub type VolumeCtl = Box<dyn Fn(u32, bool) + Send + Sync>;

pub struct Output {
    pub id: String,
    /// The name the device or its connection gives (shown next to a custom name).
    device_name: parking_lot::RwLock<String>,
    /// Name shown everywhere: a custom name (Settings → Speakers) or `device_name`.
    name: parking_lot::RwLock<String>,
    pub kind: OutputKind,
    /// Manufacturer/model, when the device reports one.
    pub model: Option<String>,
    /// Whether the output follows Hearth's reference clock (sample-synced in groups).
    pub synced: bool,
    /// Volume as shown to the user (0–100), see [`VolumeRange`].
    volume: AtomicU32,
    muted: AtomicBool,
    range: parking_lot::Mutex<VolumeRange>,
    eq: parking_lot::RwLock<Option<Arc<crate::eq::EqSettings>>>,
    eq_version: std::sync::atomic::AtomicU64,
    /// Room correction and speaker setup (`crate::correction`), after the content EQ.
    correction: parking_lot::RwLock<Option<Arc<crate::correction::Correction>>>,
    correction_version: std::sync::atomic::AtomicU64,
    /// What the correction chain adds to the delay (DSP latency, farthest speaker), in ns.
    correction_latency_ns: std::sync::atomic::AtomicI64,
    /// Chunks that clipped at this output since Hearth started (float, after the whole chain).
    clips: std::sync::atomic::AtomicU64,
    /// Measured delay from play-at time to sound in the room (ms; calibration with a phone).
    latency_ms: std::sync::atomic::AtomicI64,
    /// For self-buffering devices: the calibration was measured against the device's reported
    /// position (the delay after it: sound card, amplifier), not against the stream start.
    latency_after_position: AtomicBool,
    /// Manual fine-tuning by ear (ms; positive = this speaker sounds later than the rest).
    sync_offset_ms: std::sync::atomic::AtomicI64,
    /// Device-side volume; `None`: Hearth scales the samples (software volume). Can change
    /// at runtime (a sound card switched between its mixer and software volume).
    volume_ctl: parking_lot::RwLock<Option<VolumeCtl>>,
    /// The card's own volume control, if it has one (whether in use or not), e.g.
    /// "card mixer “PCM”" or "system volume (PipeWire)".
    volume_control: parking_lot::RwLock<Option<String>>,
    exclusive: parking_lot::RwLock<Option<bool>>,
    factory: SinkFactory,
    /// Device-specific handle (e.g. a UPnP controller) for zone-level coordination.
    pub device: Option<Arc<dyn std::any::Any + Send + Sync>>,
}

#[derive(Debug, Clone, Serialize)]
pub struct OutputInfo {
    pub id: String,
    pub name: String,
    /// The device's own name (differs from `name` when renamed).
    pub device_name: String,
    pub kind: OutputKind,
    pub model: Option<String>,
    pub synced: bool,
    pub volume: u32,
    pub muted: bool,
    /// Device-level bounds the 0–100 slider is mapped onto.
    pub volume_min: u32,
    pub volume_max: u32,
    /// An equalizer is set and changes the sound.
    pub eq_active: bool,
    /// Room correction or speaker setup is on and changes the sound.
    pub correction_active: bool,
    /// What the correction chain adds to the delay (ms; counted by group sync).
    pub correction_latency_ms: f64,
    /// Measured play-at → sound delay (ms), 0 when not calibrated.
    pub latency_ms: i64,
    /// The buffer setting ("fast", "balanced", "stable", "auto", "custom") and what it means
    /// now (ms; `crate::buffering`).
    pub buffer_mode: crate::buffering::Mode,
    pub buffer_ms: u64,
    /// What the calibration was measured against: "position" (MPD/Sonos: the delay after
    /// the device's reported position) or "stream" (from the stream start).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub latency_basis: Option<&'static str>,
    /// A device calibrated the old way (against the stream start): measure it again.
    pub recalibrate: bool,
    /// Manual sync fine-tuning (ms).
    pub sync_offset_ms: i64,
    /// The bridge this card belongs to.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bridge: Option<String>,
    /// The card's own volume control, if it has one ("card mixer “PCM”", "system volume
    /// (PipeWire)"), and whether Hearth's volume uses it (else software volume).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub volume_control: Option<String>,
    pub device_volume: bool,
    /// Cards that can be opened exclusively (Windows): whether they are.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exclusive: Option<bool>,
}

/// Device volume range for the user-facing 0–100 scale. Slider 0 is always silence; 1–100 map
/// evenly onto `min..=max` device volume, so sensitive devices get the whole slider for the
/// part of their range that matters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VolumeRange {
    pub min: u32,
    pub max: u32,
}

impl Default for VolumeRange {
    fn default() -> Self {
        Self { min: 0, max: 100 }
    }
}

impl VolumeRange {
    pub fn new(min: u32, max: u32) -> anyhow::Result<Self> {
        if min >= max || max > 100 {
            anyhow::bail!("volume range must satisfy 0 ≤ min < max ≤ 100");
        }
        Ok(Self { min, max })
    }

    pub fn is_full(&self) -> bool {
        *self == Self::default()
    }

    /// User volume (0–100) → device volume.
    pub fn to_device(&self, v: u32) -> u32 {
        let v = v.min(100);
        if v == 0 {
            return 0;
        }
        self.min + (v * (self.max - self.min) + 50) / 100
    }

    /// Device volume → user volume (0–100). Levels outside the range clamp to 1 / 100.
    pub fn from_device(&self, d: u32) -> u32 {
        if d == 0 {
            return 0;
        }
        if d <= self.min {
            return 1;
        }
        let span = self.max - self.min;
        (((d - self.min) * 100 + span / 2) / span).clamp(1, 100)
    }
}

impl Output {
    pub fn new(id: String, name: String, kind: OutputKind, factory: SinkFactory) -> Arc<Self> {
        Arc::new(Self {
            id,
            device_name: parking_lot::RwLock::new(name.clone()),
            name: parking_lot::RwLock::new(name),
            kind,
            model: None,
            synced: true,
            volume: AtomicU32::new(100),
            muted: AtomicBool::new(false),
            range: parking_lot::Mutex::new(VolumeRange::default()),
            eq: parking_lot::RwLock::new(None),
            eq_version: std::sync::atomic::AtomicU64::new(0),
            correction: parking_lot::RwLock::new(None),
            correction_version: std::sync::atomic::AtomicU64::new(0),
            correction_latency_ns: std::sync::atomic::AtomicI64::new(0),
            clips: std::sync::atomic::AtomicU64::new(0),
            latency_ms: std::sync::atomic::AtomicI64::new(0),
            latency_after_position: AtomicBool::new(false),
            sync_offset_ms: std::sync::atomic::AtomicI64::new(0),
            volume_ctl: parking_lot::RwLock::new(None),
            volume_control: parking_lot::RwLock::new(None),
            exclusive: parking_lot::RwLock::new(None),
            factory,
            device: None,
        })
    }

    /// An output that manages its own volume and timing (network renderers).
    pub fn new_device(
        id: String,
        name: String,
        kind: OutputKind,
        model: Option<String>,
        initial_volume: u32,
        volume_ctl: VolumeCtl,
        factory: SinkFactory,
        device: Option<Arc<dyn std::any::Any + Send + Sync>>,
    ) -> Arc<Self> {
        Arc::new(Self {
            id,
            device_name: parking_lot::RwLock::new(name.clone()),
            name: parking_lot::RwLock::new(name),
            kind,
            model,
            synced: false,
            volume: AtomicU32::new(initial_volume.min(100)),
            muted: AtomicBool::new(false),
            range: parking_lot::Mutex::new(VolumeRange::default()),
            eq: parking_lot::RwLock::new(None),
            eq_version: std::sync::atomic::AtomicU64::new(0),
            correction: parking_lot::RwLock::new(None),
            correction_version: std::sync::atomic::AtomicU64::new(0),
            correction_latency_ns: std::sync::atomic::AtomicI64::new(0),
            clips: std::sync::atomic::AtomicU64::new(0),
            latency_ms: std::sync::atomic::AtomicI64::new(0),
            latency_after_position: AtomicBool::new(false),
            sync_offset_ms: std::sync::atomic::AtomicI64::new(0),
            volume_ctl: parking_lot::RwLock::new(Some(volume_ctl)),
            volume_control: parking_lot::RwLock::new(None),
            exclusive: parking_lot::RwLock::new(None),
            factory,
            device,
        })
    }

    /// The name shown everywhere (custom or the device's own).
    pub fn name(&self) -> String {
        self.name.read().clone()
    }

    /// Show the output under another name (`None`: the device's own name).
    pub fn set_name(&self, name: Option<&str>) {
        *self.name.write() = name.map(str::to_string).unwrap_or_else(|| self.device_name());
    }

    pub fn device_name(&self) -> String {
        self.device_name.read().clone()
    }

    /// The device's own name changed (a bridge or its card renamed). A custom name stays.
    pub fn set_device_name(&self, n: &str) {
        let old = std::mem::replace(&mut *self.device_name.write(), n.to_string());
        let mut name = self.name.write();
        if *name == old {
            *name = n.to_string();
        }
    }

    pub fn open(&self) -> Result<Box<dyn Sink>> {
        (self.factory)()
    }

    pub fn info(&self) -> OutputInfo {
        OutputInfo {
            id: self.id.clone(),
            name: self.name(),
            device_name: self.device_name(),
            kind: self.kind,
            model: self.model.clone(),
            synced: self.synced,
            volume: self.volume(),
            muted: self.muted(),
            volume_min: self.range().min,
            volume_max: self.range().max,
            eq_active: self.eq().is_some_and(|e| e.is_active()),
            correction_active: self.correction().is_some_and(|c| c.is_active()),
            correction_latency_ms: self.correction_latency_ns() as f64 / 1e6,
            latency_ms: self.latency_ms(),
            buffer_mode: crate::buffering::setting(&self.id).mode,
            buffer_ms: crate::buffering::buffer_ms(self),
            latency_basis: (self.latency_ms() != 0).then(|| if self.latency_after_position() { "position" } else { "stream" }),
            recalibrate: !self.synced && matches!(self.kind, OutputKind::Mpd | OutputKind::Upnp | OutputKind::Ha) && self.latency_ms() != 0 && !self.latency_after_position(),
            sync_offset_ms: self.sync_offset_ms(),
            bridge: crate::bridge::of_output(&self.id).map(str::to_string),
            volume_control: self.volume_control(),
            device_volume: self.has_device_volume(),
            exclusive: self.exclusive(),
        }
    }

    pub fn latency_ms(&self) -> i64 {
        self.latency_ms.load(Ordering::Relaxed)
    }

    pub fn set_latency_ms(&self, ms: i64) {
        self.latency_ms.store(ms.clamp(-1000, 10_000), Ordering::Relaxed);
    }

    pub fn sync_offset_ms(&self) -> i64 {
        self.sync_offset_ms.load(Ordering::Relaxed)
    }

    pub fn set_sync_offset_ms(&self, ms: i64) {
        self.sync_offset_ms.store(ms.clamp(SYNC_OFFSET_MIN, SYNC_OFFSET_MAX), Ordering::Relaxed);
    }

    /// Delay used for lining up speakers: calibrated latency plus manual fine-tuning.
    /// Whether the calibrated latency is the delay after the device's reported position.
    pub fn latency_after_position(&self) -> bool {
        self.latency_after_position.load(Ordering::Relaxed)
    }

    pub fn set_latency_after_position(&self, v: bool) {
        self.latency_after_position.store(v, Ordering::Relaxed);
    }

    /// Delay (ns) a measured device adds after its reported position (its calibration, when it
    /// was measured that way).
    pub fn after_position_ns(&self) -> i64 {
        if self.latency_after_position() { self.latency_ms() * 1_000_000 } else { 0 }
    }

    /// The delay group sync lines up: measured latency, fine-tuning by ear, and what the
    /// correction chain adds (its DSP latency and the farthest speaker's distance).
    pub fn effective_latency_ms(&self) -> i64 {
        self.latency_ms() + self.sync_offset_ms() + (self.correction_latency_ns() + 500_000) / 1_000_000
    }

    pub fn correction(&self) -> Option<Arc<crate::correction::Correction>> {
        self.correction.read().clone()
    }

    /// Bumped on every change of the correction, so players rebuild their chain.
    pub fn correction_version(&self) -> u64 {
        self.correction_version.load(Ordering::Relaxed)
    }

    pub fn set_correction(&self, c: Option<crate::correction::Correction>) {
        let lat = c.as_ref().map_or(0, |c| c.latency_ns());
        *self.correction.write() = c.map(Arc::new);
        self.correction_latency_ns.store(lat, Ordering::Relaxed);
        self.correction_version.fetch_add(1, Ordering::Relaxed);
    }

    /// What the correction chain adds to this output's delay (ns).
    pub fn correction_latency_ns(&self) -> i64 {
        self.correction_latency_ns.load(Ordering::Relaxed)
    }

    /// Count a clipped chunk (the signal went over full scale after the whole chain).
    pub fn note_clip(&self) {
        self.clips.fetch_add(1, Ordering::Relaxed);
    }

    pub fn clips(&self) -> u64 {
        self.clips.load(Ordering::Relaxed)
    }

    pub fn eq(&self) -> Option<Arc<crate::eq::EqSettings>> {
        self.eq.read().clone()
    }

    /// Bumped on every change, so players know to rebuild their filters.
    pub fn eq_version(&self) -> u64 {
        self.eq_version.load(Ordering::Relaxed)
    }

    pub fn set_eq(&self, eq: Option<crate::eq::EqSettings>) {
        *self.eq.write() = eq.map(Arc::new);
        self.eq_version.fetch_add(1, Ordering::Relaxed);
    }

    pub fn range(&self) -> VolumeRange {
        *self.range.lock()
    }

    /// Change the device range. The device keeps its current level (the slider position moves
    /// instead), unless that level is outside the new range: then it's pulled to the nearest
    /// bound.
    pub fn set_range(&self, range: VolumeRange) {
        let device = {
            let mut r = self.range.lock();
            let device = r.to_device(self.volume());
            *r = range;
            device
        };
        let clamped = if device == 0 { 0 } else { device.clamp(range.min.max(1), range.max) };
        self.volume.store(range.from_device(clamped), Ordering::Relaxed);
        if clamped != device {
            if let Some(ctl) = &*self.volume_ctl.read() {
                ctl(clamped, self.muted());
            }
        }
    }

    /// Volume the device itself is set to (after mapping through the range).
    pub fn device_volume(&self) -> u32 {
        self.range().to_device(self.volume())
    }

    pub fn volume(&self) -> u32 {
        self.volume.load(Ordering::Relaxed)
    }
    pub fn set_volume(&self, v: u32) {
        self.volume.store(v.min(100), Ordering::Relaxed);
        if let Some(ctl) = &*self.volume_ctl.read() {
            ctl(self.device_volume(), self.muted());
        }
    }
    pub fn muted(&self) -> bool {
        self.muted.load(Ordering::Relaxed)
    }
    pub fn set_muted(&self, m: bool) {
        self.muted.store(m, Ordering::Relaxed);
        if let Some(ctl) = &*self.volume_ctl.read() {
            ctl(self.device_volume(), self.muted());
        }
    }

    /// Record a volume reported by the device itself (no command sent back).
    pub fn note_device_volume(&self, v: u32) {
        self.volume.store(self.range().from_device(v.min(100)), Ordering::Relaxed);
    }

    /// Record a level and mute state reported by the device (no command sent back).
    pub fn note_device_level(&self, v: u32, muted: bool) {
        self.note_device_volume(v);
        self.muted.store(muted, Ordering::Relaxed);
    }

    /// Let the device set the volume from now on (its current level becomes the slider's).
    /// Nothing is sent to the device: its level stays as it is.
    pub fn attach_volume(&self, ctl: VolumeCtl, level: u32, muted: bool) {
        *self.volume_ctl.write() = Some(ctl);
        self.note_device_level(level, muted);
    }

    /// Back to software volume. The device keeps its level and Hearth starts at full scale,
    /// so nothing gets quieter or louder at the moment of switching.
    pub fn detach_volume(&self) {
        if self.volume_ctl.write().take().is_some() {
            self.volume.store(100, Ordering::Relaxed);
        }
    }

    /// The card's own volume control (in use or not).
    /// `None`: the card has no exclusive mode; else whether it is opened so.
    pub fn exclusive(&self) -> Option<bool> {
        *self.exclusive.read()
    }

    pub fn set_exclusive(&self, on: Option<bool>) {
        *self.exclusive.write() = on;
    }

    pub fn volume_control(&self) -> Option<String> {
        self.volume_control.read().clone()
    }

    pub fn set_volume_control(&self, c: Option<String>) {
        *self.volume_control.write() = c;
    }

    /// Linear gain for software volume. Uses a 60 dB range curve so the slider feels even.
    /// The device sets its own volume (UPnP/Sonos, MPD, Cast); Hearth sends full scale.
    pub fn has_device_volume(&self) -> bool {
        self.volume_ctl.read().is_some()
    }

    pub fn gain(&self) -> f32 {
        if self.volume_ctl.read().is_some() {
            return 1.0; // the device applies volume itself
        }
        if self.muted() {
            return 0.0;
        }
        volume_curve(self.device_volume())
    }

    /// The software gain this output would have at slider value `v` (mute ignored): what an
    /// announcement at that volume is scaled by (see `crate::announce`).
    pub fn gain_at(&self, v: u32) -> f32 {
        volume_curve(self.range().to_device(v.min(100)))
    }
}

/// Slider-to-gain curve: a 60 dB range, so the slider feels even.
pub fn volume_curve(v: u32) -> f32 {
    if v >= 100 {
        1.0
    } else if v == 0 {
        0.0
    } else {
        10f32.powf((v as f32 / 100.0 - 1.0) * 3.0)
    }
}

/// Which clock keeps this output in time. Outputs in the same domain stay in sync when grouped:
/// Hearth's own outputs follow the reference clock, and Sonos speakers in one zone are grouped
/// natively so Sonos syncs them. Any other network renderer buffers on its own.
pub fn sync_domain(o: &Output) -> String {
    if o.synced {
        "hearth".into()
    } else if upnp::is_sonos(o) {
        "sonos".into()
    } else {
        format!("device:{}", o.id)
    }
}

/// Range of the manual sync offset (ms).
pub const SYNC_OFFSET_MIN: i64 = -500;
pub const SYNC_OFFSET_MAX: i64 = 2000;

/// Extra delay (ns) for each output so a calibrated mixed group sounds together: outputs that
/// follow Hearth's clock wait for the slowest self-buffering device (e.g. Sonos), and their own
/// measured latency (e.g. Bluetooth) is offset by playing that much earlier. Devices that buffer
/// on their own can't be shifted and get 0.
pub fn delay_plan(outputs: &[Arc<Output>], max_early_ns: i64) -> Vec<i64> {
    let target = outputs.iter().filter(|o| !o.synced).map(|o| o.effective_latency_ms()).max().unwrap_or(0).max(0);
    outputs.iter().map(|o| if o.synced { ((target - o.effective_latency_ms()) * 1_000_000).max(-max_early_ns) } else { 0 }).collect()
}

/// Whether a zone's outputs keep together: one clock domain, or Hearth outputs plus a single
/// self-buffering domain whose delay was measured (compensated by `delay_plan`).
pub fn in_sync(outputs: &[Arc<Output>]) -> bool {
    let domains: std::collections::HashSet<String> = outputs.iter().map(|o| sync_domain(o)).collect();
    if domains.len() <= 1 {
        return true;
    }
    let others: std::collections::HashSet<&String> = domains.iter().filter(|d| d.as_str() != "hearth").collect();
    others.len() == 1 && domains.contains("hearth") && outputs.iter().filter(|o| !o.synced).all(|o| o.effective_latency_ms() > 0)
}

/// Open sinks for all outputs of a zone. Devices that can group natively (several Sonos
/// speakers) get one coordinating sink plus follower sinks instead of independent streams.
pub fn open_zone_sinks(outputs: &[Arc<Output>]) -> Vec<(Arc<Output>, Result<Box<dyn Sink>>)> {
    upnp::open_zone(outputs)
}

/// Called when an output's volume changed on the device itself (volume keys on a bridge,
/// the desktop mixer), so its zone is refreshed for clients. Set once by the server.
static VOLUME_CHANGED: std::sync::OnceLock<Box<dyn Fn(&str) + Send + Sync>> = std::sync::OnceLock::new();

pub fn on_volume_changed(f: impl Fn(&str) + Send + Sync + 'static) {
    let _ = VOLUME_CHANGED.set(Box::new(f));
}

pub fn volume_changed(output_id: &str) {
    if let Some(f) = VOLUME_CHANGED.get() {
        f(output_id);
    }
}

/// Discover all outputs available at startup.
pub fn discover(local: bool, all_alsa: bool, null_count: u32) -> Vec<Arc<Output>> {
    let mut outs = Vec::new();
    if local {
        outs.extend(local::discover(all_alsa));
    }
    for i in 1..=null_count {
        outs.push(null::output(i));
    }
    outs
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delay_plan_lines_up_mixed_groups() {
        let synced = |id: &str, lat: i64| {
            let o = Output::new(id.into(), id.into(), OutputKind::Null, Box::new(|| anyhow::bail!("x")));
            o.set_latency_ms(lat);
            o
        };
        let device = |id: &str, lat: i64| {
            let o = Output::new_device(id.into(), id.into(), OutputKind::Upnp, None, 30, Box::new(|_, _| {}), Box::new(|| anyhow::bail!("x")), None);
            o.set_latency_ms(lat);
            o
        };
        // Sonos-like device at 1.6 s, a sound card, and a Bluetooth endpoint 200 ms late.
        let outs = vec![device("sonos", 1600), synced("card", 0), synced("bt", 200)];
        assert_eq!(delay_plan(&outs, 350_000_000), vec![0, 1_600_000_000, 1_400_000_000]);
        assert!(in_sync(&outs));
        // Alone, a late synced output plays early (limited by the lead time).
        assert_eq!(delay_plan(&[synced("bt", 200)], 350_000_000), vec![-200_000_000]);
        assert_eq!(delay_plan(&[synced("bt", 900)], 350_000_000), vec![-350_000_000]);
        // An uncalibrated device can't be lined up.
        assert!(!in_sync(&[device("sonos", 0), synced("card", 0)]));
        // Manual fine-tuning adds to the calibrated delay (positive: sounds later).
        let card = synced("card", 0);
        card.set_sync_offset_ms(40);
        assert_eq!(delay_plan(&[device("sonos", 1600), card.clone()], 350_000_000), vec![0, 1_560_000_000]);
        let tuned = device("sonos", 0);
        tuned.set_sync_offset_ms(1500);
        assert!(in_sync(&[tuned.clone(), synced("card", 0)]), "a speaker tuned by ear counts as lined up");
        card.set_sync_offset_ms(99_999);
        assert_eq!(card.sync_offset_ms(), SYNC_OFFSET_MAX);
    }

    #[test]
    fn correction_latency_counts_in_group_sync() {
        use crate::correction::speakers::{ChannelSetup, Role, Speakers};
        let synced = |id: &str| Output::new(id.into(), id.into(), OutputKind::Null, Box::new(|| anyhow::bail!("x")));
        let device = Output::new_device("sonos".into(), "sonos".into(), OutputKind::Upnp, None, 30, Box::new(|_, _| {}), Box::new(|| anyhow::bail!("x")), None);
        device.set_latency_ms(1000);
        // the mains 3.432 m from the seat (10 ms of travel), the sub (another output) at 0
        let mains = synced("mains");
        mains.set_correction(Some(crate::correction::Correction {
            speakers: Speakers { role: Role::Mains, channels: vec![ChannelSetup { distance_cm: 343.2, ..Default::default() }; 2], ..Default::default() },
            ..Default::default()
        }));
        let sub = synced("sub");
        sub.set_correction(Some(crate::correction::Correction { speakers: Speakers { role: Role::Sub, ..Default::default() }, ..Default::default() }));
        assert_eq!(mains.correction_latency_ns(), 10_000_000);
        assert_eq!(mains.effective_latency_ms(), 10);
        // with a Sonos at 1 s: the far mains start 10 ms before the sub
        assert_eq!(delay_plan(&[device.clone(), mains.clone(), sub.clone()], 350_000_000), vec![0, 990_000_000, 1_000_000_000]);
        // switched off (A/B): nothing added
        mains.set_correction(Some(crate::correction::Correction { enabled: false, ..(*mains.correction().unwrap()).clone() }));
        assert_eq!(mains.correction_latency_ns(), 0);
    }

    #[test]
    fn volume_range_mapping() {
        let r = VolumeRange::new(20, 40).unwrap();
        assert_eq!((r.to_device(0), r.to_device(1), r.to_device(50), r.to_device(100)), (0, 20, 30, 40));
        assert_eq!((r.from_device(0), r.from_device(10), r.from_device(30), r.from_device(40), r.from_device(90)), (0, 1, 50, 100, 100));
        for v in 1..=100 {
            let back = r.from_device(r.to_device(v));
            assert!((back as i32 - v as i32).abs() <= 3, "{v} -> {back}");
        }
        let full = VolumeRange::default();
        for v in 0..=100 {
            assert_eq!(full.to_device(v), v);
            assert_eq!(full.from_device(v), v);
        }
        assert!(VolumeRange::new(40, 40).is_err() && VolumeRange::new(10, 101).is_err());
    }

    #[test]
    fn set_range_keeps_device_level_and_clamps() {
        let sent = Arc::new(parking_lot::Mutex::new(Vec::new()));
        let s2 = sent.clone();
        let o = Output::new_device("x".into(), "X".into(), OutputKind::Upnp, None, 30, Box::new(move |v, _| s2.lock().push(v)), Box::new(|| anyhow::bail!("no sink")), None);
        o.set_range(VolumeRange::new(20, 40).unwrap());
        assert_eq!((o.volume(), o.device_volume()), (50, 30));
        assert!(sent.lock().is_empty(), "level inside the range: nothing sent");
        o.set_volume(100);
        assert_eq!(*sent.lock().last().unwrap(), 40);
        o.set_range(VolumeRange::new(0, 25).unwrap());
        assert_eq!(*sent.lock().last().unwrap(), 25, "pulled down to the new max");
        assert_eq!(o.volume(), 100);
    }
}
