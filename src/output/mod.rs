//! Audio outputs ("devices"). An output is something a zone can play to; a sink is an open
//! stream to it that the zone's player writes PCM into.

pub mod local;
pub mod mpd;
pub mod net;
pub mod null;
pub mod upnp;

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;

use anyhow::Result;
use serde::Serialize;

use crate::audio::Format;

/// An open audio stream. Every chunk carries the reference time (see [`crate::clock`]) at which
/// its first frame must reach the listener; the sink is responsible for hitting that time.
/// The player paces writes, so `write` normally doesn't block for long.
pub trait Sink: Send {
    /// Prepare for `fmt`. Called before the first write and whenever the source format changes;
    /// lets already-written audio finish first.
    fn configure(&mut self, fmt: Format) -> Result<()>;
    /// Queue interleaved samples. Consecutive writes after a configure/flush are contiguous.
    fn write(&mut self, play_at: i64, samples: &[f32]) -> Result<()>;
    /// Discard buffered audio (pause, seek, skip, stop).
    fn flush(&mut self);
    /// Block until everything written has been played.
    fn drain(&mut self);
    /// Whether the last `configure` could be honoured without resampling.
    fn bit_perfect(&self) -> bool {
        true
    }
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum OutputKind {
    Local,
    Endpoint,
    Upnp,
    Mpd,
    Null,
}

pub type SinkFactory = Box<dyn Fn() -> Result<Box<dyn Sink>> + Send + Sync>;

/// Device-side volume control (e.g. UPnP RenderingControl): called with (volume, muted).
pub type VolumeCtl = Box<dyn Fn(u32, bool) + Send + Sync>;

pub struct Output {
    pub id: String,
    pub name: String,
    pub kind: OutputKind,
    /// Manufacturer/model, when the device reports one.
    pub model: Option<String>,
    /// Whether the output follows Hearth's reference clock (sample-synced in groups).
    pub synced: bool,
    volume: AtomicU32,
    muted: AtomicBool,
    volume_ctl: Option<VolumeCtl>,
    factory: SinkFactory,
    /// Device-specific handle (e.g. a UPnP controller) for zone-level coordination.
    pub device: Option<Arc<dyn std::any::Any + Send + Sync>>,
}

#[derive(Debug, Clone, Serialize)]
pub struct OutputInfo {
    pub id: String,
    pub name: String,
    pub kind: OutputKind,
    pub model: Option<String>,
    pub synced: bool,
    pub volume: u32,
    pub muted: bool,
}

impl Output {
    pub fn new(id: String, name: String, kind: OutputKind, factory: SinkFactory) -> Arc<Self> {
        Arc::new(Self {
            id,
            name,
            kind,
            model: None,
            synced: true,
            volume: AtomicU32::new(100),
            muted: AtomicBool::new(false),
            volume_ctl: None,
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
            name,
            kind,
            model,
            synced: false,
            volume: AtomicU32::new(initial_volume.min(100)),
            muted: AtomicBool::new(false),
            volume_ctl: Some(volume_ctl),
            factory,
            device,
        })
    }

    pub fn open(&self) -> Result<Box<dyn Sink>> {
        (self.factory)()
    }

    pub fn info(&self) -> OutputInfo {
        OutputInfo {
            id: self.id.clone(),
            name: self.name.clone(),
            kind: self.kind,
            model: self.model.clone(),
            synced: self.synced,
            volume: self.volume(),
            muted: self.muted(),
        }
    }

    pub fn volume(&self) -> u32 {
        self.volume.load(Ordering::Relaxed)
    }
    pub fn set_volume(&self, v: u32) {
        self.volume.store(v.min(100), Ordering::Relaxed);
        if let Some(ctl) = &self.volume_ctl {
            ctl(self.volume(), self.muted());
        }
    }
    pub fn muted(&self) -> bool {
        self.muted.load(Ordering::Relaxed)
    }
    pub fn set_muted(&self, m: bool) {
        self.muted.store(m, Ordering::Relaxed);
        if let Some(ctl) = &self.volume_ctl {
            ctl(self.volume(), self.muted());
        }
    }

    /// Record a volume reported by the device itself (no command sent back).
    pub fn note_device_volume(&self, v: u32) {
        self.volume.store(v.min(100), Ordering::Relaxed);
    }

    /// Linear gain for software volume. Uses a 60 dB range curve so the slider feels even.
    pub fn gain(&self) -> f32 {
        if self.volume_ctl.is_some() {
            return 1.0; // the device applies volume itself
        }
        if self.muted() {
            return 0.0;
        }
        let v = self.volume();
        if v >= 100 {
            1.0
        } else if v == 0 {
            0.0
        } else {
            10f32.powf((v as f32 / 100.0 - 1.0) * 3.0)
        }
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

/// Open sinks for all outputs of a zone. Devices that can group natively (several Sonos
/// speakers) get one coordinating sink plus follower sinks instead of independent streams.
pub fn open_zone_sinks(outputs: &[Arc<Output>]) -> Vec<(Arc<Output>, Result<Box<dyn Sink>>)> {
    upnp::open_zone(outputs)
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
