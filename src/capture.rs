//! Live inputs: a device's system audio (what it is playing on its default output) or an audio
//! input (line in, microphone, USB ADC) as a source that any zone can play.
//!
//! Sources are the Hearth server itself (system audio via the PipeWire monitor of the default
//! output, `pw-record` or `parec`; its audio inputs, see [`crate::inputs`]) and endpoints
//! started with `--capture`, which send their system audio over the endpoint protocol. A
//! source captures only while at least one zone plays it. Playing a device's system audio back
//! onto that same device would feed back, so those outputs are refused.
//!
//! Each chunk carries its arrival time on the reference clock, so the player can keep a source
//! whose clock runs slightly fast or slow in step without gaps ([`Slip`]).

use std::process::Child;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};

use anyhow::{Result, anyhow, bail};
use crossbeam_channel::{Receiver, Sender, TrySendError, bounded};
use parking_lot::Mutex;
use serde::Serialize;

use crate::audio::Format;
use crate::output::{Output, OutputKind};
/// Capture process and format, shared with `hearth-bridge`.
pub use hearth_core::system_sound::{self, CHANNELS, CHUNK_SAMPLES, RATE, read_chunks, spawn_system_capture};

/// Per-listener backlog in chunks (~0.5 s). If a zone falls behind the capture clock, audio is
/// dropped instead of letting latency grow.
const BACKLOG: usize = 25;

/// Backlog for a browser tab (~5 s). A page whose thread was busy (YouTube loading the next
/// video) hands over the sound it held back all at once; the player takes it as fast as it
/// can, but not within the microseconds it arrives in, and a short backlog would drop most of
/// it (and the stream would come out that much short).
const BROWSER_BACKLOG: usize = 250;

/// Which outputs would play the captured audio back into the device it comes from.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", content = "id", rename_all = "snake_case")]
pub enum LoopRule {
    /// The server's own sound cards.
    LocalOutputs,
    /// One endpoint output.
    Output(String),
    /// Every card of one bridge (its system sound comes from whichever card is its default).
    Bridge(String),
    /// Nothing is refused (audio inputs: a turntable on a machine's ADC playing through that
    /// machine's DAC is a normal setup).
    None,
}

impl LoopRule {
    pub fn loops_into(&self, o: &Output) -> bool {
        match self {
            LoopRule::LocalOutputs => o.kind == OutputKind::Local,
            LoopRule::Output(id) => &o.id == id,
            LoopRule::Bridge(key) => crate::bridge::of_output(&o.id) == Some(key.as_str()),
            LoopRule::None => false,
        }
    }
}

/// What a source captures.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceKind {
    /// What a device plays on its default output.
    System,
    /// An audio input: line in, microphone, ADC.
    Input,
    /// A browser tab, sent by the Hearth browser extension.
    Browser,
}

/// A chunk of captured audio and when it arrived (reference clock, ns).
#[derive(Debug, Clone, PartialEq)]
pub struct Captured {
    pub at: i64,
    pub samples: Vec<f32>,
}

/// Starts and stops the actual capture; captured audio goes to [`Source::publish`].
pub trait Backend: Send + Sync {
    fn start(&self, src: Arc<Source>) -> Result<()>;
    fn stop(&self);
}

pub struct Source {
    pub id: String,
    pub name: String,
    /// Device the audio comes from, e.g. "This server" or the endpoint's name.
    pub device: String,
    pub kind: SourceKind,
    /// Rate and channels of the published chunks.
    pub format: Format,
    /// Sample size delivered by the device (`None`: float or unknown).
    pub bits: Option<u16>,
    pub loop_rule: LoopRule,
    /// Audio that may only be listened to, never recorded or kept (Spotify: its terms forbid
    /// recording). The recorder refuses it.
    pub protected: bool,
    backend: Box<dyn Backend>,
    /// Listeners, each with a count of 20 ms chunks it lost because it fell behind.
    subs: Mutex<Vec<(Sender<Captured>, Arc<AtomicU64>)>>,
    /// Chunks lost by any listener since the last log line (logged at most every 10 s).
    lost_log: Mutex<(Option<std::time::Instant>, u64)>,
    /// Passive listeners (track recognition): they get the audio while someone else listens, but
    /// never keep the capture running; they end when it stops.
    taps: Mutex<Vec<Sender<Captured>>>,
    running: AtomicBool,
}

#[derive(Debug, Clone, Serialize)]
pub struct SourceInfo {
    pub id: String,
    pub name: String,
    pub device: String,
    pub kind: SourceKind,
    pub rate: u32,
    pub channels: u16,
    pub bits: Option<u16>,
    /// Capturing (recording) right now.
    pub active: bool,
    pub listeners: usize,
    pub loop_rule: LoopRule,
    /// Never recorded (see [`Source::protected`]).
    pub protected: bool,
}

impl Source {
    /// A device's system audio (48 kHz, 16-bit stereo).
    pub fn new(id: String, name: String, device: String, loop_rule: LoopRule, backend: Box<dyn Backend>) -> Arc<Self> {
        Self::with_format(id, name, device, SourceKind::System, Format { rate: RATE, channels: CHANNELS }, Some(16), loop_rule, backend)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn with_format(id: String, name: String, device: String, kind: SourceKind, format: Format, bits: Option<u16>, loop_rule: LoopRule, backend: Box<dyn Backend>) -> Arc<Self> {
        Arc::new(Self {
            id,
            name,
            device,
            kind,
            format,
            bits,
            loop_rule,
            protected: false,
            backend,
            subs: Mutex::new(Vec::new()),
            lost_log: Mutex::new((None, 0)),
            taps: Mutex::new(Vec::new()),
            running: AtomicBool::new(false),
        })
    }

    /// A system-audio source (48 kHz, 16-bit stereo) that may be listened to but never
    /// recorded ([`Source::protected`]).
    pub fn protected(id: String, name: String, device: String, loop_rule: LoopRule, backend: Box<dyn Backend>) -> Arc<Self> {
        Arc::new(Self {
            id,
            name,
            device,
            kind: SourceKind::System,
            format: Format { rate: RATE, channels: CHANNELS },
            bits: Some(16),
            loop_rule,
            protected: true,
            backend,
            subs: Mutex::new(Vec::new()),
            lost_log: Mutex::new((None, 0)),
            taps: Mutex::new(Vec::new()),
            running: AtomicBool::new(false),
        })
    }

    pub fn info(&self) -> SourceInfo {
        let subs = self.subs.lock();
        SourceInfo {
            id: self.id.clone(),
            name: self.name.clone(),
            device: self.device.clone(),
            kind: self.kind,
            rate: self.format.rate,
            channels: self.format.channels,
            bits: self.bits,
            active: self.running.load(Ordering::Relaxed),
            listeners: subs.len(),
            loop_rule: self.loop_rule.clone(),
            protected: self.protected,
        }
    }

    /// Start receiving audio (starts the capture if this is the first listener).
    pub fn subscribe(self: &Arc<Self>) -> Result<Receiver<Captured>> {
        self.subscribe_with(BACKLOG)
    }

    /// Like [`Source::subscribe`] with a backlog of `chunks` (a recording rides out a slow disk
    /// instead of dropping audio).
    pub fn subscribe_with(self: &Arc<Self>, chunks: usize) -> Result<Receiver<Captured>> {
        self.subscribe_counted(chunks).map(|(rx, _)| rx)
    }

    /// Like [`Source::subscribe_with`], with the count of 20 ms chunks this listener lost
    /// because it fell behind (the player reports them as dropouts).
    pub fn subscribe_counted(self: &Arc<Self>, chunks: usize) -> Result<(Receiver<Captured>, Arc<AtomicU64>)> {
        let (tx, rx) = bounded(chunks);
        let lost = Arc::new(AtomicU64::new(0));
        self.subs.lock().push((tx, lost.clone()));
        if !self.running.swap(true, Ordering::SeqCst) {
            tracing::info!("capture started: {}", self.name);
            if let Err(e) = self.backend.start(self.clone()) {
                self.running.store(false, Ordering::SeqCst);
                self.subs.lock().clear();
                return Err(e);
            }
            notify();
        }
        Ok((rx, lost))
    }

    /// Listen along passively while the capture runs (`None` when it doesn't). The receiver sees
    /// the end of the stream when the capture stops.
    pub fn tap(&self) -> Option<Receiver<Captured>> {
        if !self.running.load(Ordering::SeqCst) {
            return None;
        }
        let (tx, rx) = bounded(BACKLOG * 4);
        self.taps.lock().push(tx);
        Some(rx)
    }

    /// Someone listens along passively.
    pub fn tapped(&self) -> bool {
        !self.taps.lock().is_empty()
    }

    /// Hand captured audio (interleaved, in [`Source::format`]) that just arrived to every
    /// listener. Stops the capture once nobody listens any more.
    pub fn publish(&self, chunk: &[f32]) {
        self.publish_at(crate::clock::now_ns(), chunk);
    }

    /// Like [`Source::publish`], for audio that arrived at `at` (reference clock).
    pub fn publish_at(&self, at: i64, chunk: &[f32]) {
        let mut subs = self.subs.lock();
        let mut lost_now = 0;
        subs.retain(|(tx, lost)| match tx.try_send(Captured { at, samples: chunk.to_vec() }) {
            Ok(()) => true,
            Err(TrySendError::Full(_)) => {
                // audible: the listener's player counts it as a dropout
                lost.fetch_add(1, Ordering::Relaxed);
                lost_now += 1;
                true
            }
            Err(TrySendError::Disconnected(_)) => false,
        });
        if lost_now > 0 {
            let mut log = self.lost_log.lock();
            log.1 += lost_now;
            let now = std::time::Instant::now();
            if log.0.is_none_or(|t| now.duration_since(t) >= std::time::Duration::from_secs(10)) {
                tracing::warn!("capture {}: a listener fell behind, {} × 20 ms of audio dropped", self.name, log.1);
                *log = (Some(now), 0);
            }
        }
        {
            let mut taps = self.taps.lock();
            if subs.is_empty() {
                taps.clear();
            } else {
                taps.retain(|tx| !matches!(tx.try_send(Captured { at, samples: chunk.to_vec() }), Err(TrySendError::Disconnected(_))));
            }
        }
        if subs.is_empty() && self.running.swap(false, Ordering::SeqCst) {
            drop(subs);
            tracing::info!("capture stopped: {} (no listeners)", self.name);
            self.backend.stop();
            notify();
        }
    }

    /// The capture died or the device went away: listeners see the end of the stream.
    pub fn ended(&self) {
        self.subs.lock().clear();
        self.taps.lock().clear();
        if self.running.swap(false, Ordering::SeqCst) {
            tracing::info!("capture ended: {}", self.name);
            notify();
        }
    }
}

// ---------- change events ----------

fn events() -> &'static OnceLock<crate::events::EventTx> {
    static E: OnceLock<crate::events::EventTx> = OnceLock::new();
    &E
}

/// Where to announce changes to the list of live inputs (added, removed, started, stopped).
pub fn set_events(tx: crate::events::EventTx) {
    let _ = events().set(tx);
}

pub fn events_tx() -> Option<&'static crate::events::EventTx> {
    events().get()
}

pub fn notify() {
    if let Some(tx) = events_tx() {
        let _ = tx.send(crate::events::Event::InputsChanged);
    }
}

// ---------- registry ----------

fn registry() -> &'static Mutex<Vec<Arc<Source>>> {
    static R: OnceLock<Mutex<Vec<Arc<Source>>>> = OnceLock::new();
    R.get_or_init(|| Mutex::new(Vec::new()))
}

pub fn register(src: Arc<Source>) {
    let mut r = registry().lock();
    r.retain(|s| s.id != src.id);
    tracing::info!("live input available: {}", src.name);
    r.push(src);
    drop(r);
    notify();
}

pub fn unregister(id: &str) {
    let removed: Vec<Arc<Source>> = {
        let mut r = registry().lock();
        let (gone, keep): (Vec<_>, Vec<_>) = r.drain(..).partition(|s| s.id == id);
        *r = keep;
        gone
    };
    let any = !removed.is_empty();
    for s in removed {
        // Listeners see the end, and the capture itself stops (device closed, process ended).
        let was_running = s.running.load(Ordering::SeqCst);
        s.ended();
        if was_running {
            s.backend.stop();
        }
    }
    if any {
        notify();
    }
}

pub fn get(id: &str) -> Option<Arc<Source>> {
    registry().lock().iter().find(|s| s.id == id).cloned()
}

pub fn list() -> Vec<SourceInfo> {
    registry().lock().iter().map(|s| s.info()).collect()
}

/// Open a source for the player.
pub fn open(id: &str) -> Result<(Receiver<Captured>, Arc<AtomicU64>, Arc<Source>)> {
    let src = get(id).ok_or_else(|| anyhow!("live input {id:?} is not available"))?;
    let backlog = if src.kind == SourceKind::Browser { BROWSER_BACKLOG } else { BACKLOG };
    let (rx, lost) = src.subscribe_counted(backlog)?;
    Ok((rx, lost, src))
}

// ---------- drift correction ----------

/// Keeps a live source in step with the reference clock. A capture device's clock runs a
/// little fast or slow (±100 ppm is about 0.1 s over a 20-minute LP side); left alone, a zone
/// would slowly fall behind (and drop 20 ms chunks) or run dry (and stutter).
///
/// Chunks never arrive *early*, only late by a varying amount (scheduling, buffering, Wi-Fi),
/// so the lowest lateness over a few seconds shows the source's clock without that jitter.
/// When it has moved by more than [`Slip::THRESHOLD_S`] from where it started, one frame is
/// dropped (source fast) or repeated (source slow), at most one per chunk: up to 1000 ppm,
/// inaudible, and every other sample passes unchanged. The same technique the sound-card
/// sink uses for its own drift.
///
/// A sudden step of more than [`Slip::GAP_S`] is different: audio was lost on the way (a
/// browser tab whose page was too busy to hand over its sound, chunks dropped for a listener
/// that fell behind). Slipping that back one frame at a time would take minutes, with every
/// chunk late meanwhile, so the gap is filled with silence at once.
pub struct Slip {
    rate: f64,
    channels: usize,
    t0: Option<i64>,
    frames_in: u64,
    /// Net frames added (negative: dropped).
    slips: i64,
    bucket_start: i64,
    bucket_min: f64,
    /// Lowest lateness of each of the last few one-second buckets.
    mins: std::collections::VecDeque<f64>,
    buckets_seen: u32,
    baseline: Option<f64>,
    /// Frames dropped and repeated so far.
    pub dropped: u64,
    pub repeated: u64,
    /// Frames of silence put in for lost audio.
    pub filled: u64,
}

impl Slip {
    /// Correction starts once the source's clock has moved this far (seconds).
    pub const THRESHOLD_S: f64 = 0.0005;
    /// A step this large (seconds) is lost audio, filled with silence at once.
    pub const GAP_S: f64 = 0.1;
    const BUCKET_NS: i64 = 1_000_000_000;
    const WINDOW: usize = 3;

    pub fn new(format: Format) -> Self {
        Self {
            rate: format.rate as f64,
            channels: format.channels.max(1) as usize,
            t0: None,
            frames_in: 0,
            slips: 0,
            bucket_start: 0,
            bucket_min: f64::INFINITY,
            mins: Default::default(),
            buckets_seen: 0,
            baseline: None,
            dropped: 0,
            repeated: 0,
            filled: 0,
        }
    }

    /// Account for a chunk that arrived at `at` (ns) and correct it in place if needed.
    pub fn process(&mut self, at: i64, samples: &mut Vec<f32>) {
        let frames = samples.len() / self.channels;
        if frames < 2 {
            self.frames_in += frames as u64;
            return;
        }
        let t0 = *self.t0.get_or_insert_with(|| {
            self.bucket_start = at;
            at
        });
        // How late this chunk is compared with the frames received so far (seconds).
        let lateness = (at - t0) as f64 / 1e9 - self.frames_in as f64 / self.rate;
        self.frames_in += frames as u64;
        if at - self.bucket_start >= Self::BUCKET_NS {
            self.buckets_seen += 1;
            // The first second often has a start-up burst; leave it out.
            if self.buckets_seen > 1 {
                self.mins.push_back(self.bucket_min);
                while self.mins.len() > Self::WINDOW {
                    self.mins.pop_front();
                }
            }
            self.bucket_start = at;
            self.bucket_min = f64::INFINITY;
        }
        self.bucket_min = self.bucket_min.min(lateness);
        if self.mins.len() < Self::WINDOW {
            return;
        }
        let now = self.mins.iter().copied().fold(self.bucket_min, f64::min);
        let baseline = *self.baseline.get_or_insert(now);
        // Positive: the source delivers fewer frames than time passes (slow) → add frames.
        let want = (now - baseline) * self.rate;
        let err = want - self.slips as f64;
        let threshold = Self::THRESHOLD_S * self.rate;
        let ch = self.channels;
        if err > Self::GAP_S * self.rate {
            let n = err.round() as usize;
            samples.splice(0..0, std::iter::repeat_n(0.0, n * ch));
            self.slips += n as i64;
            self.filled += n as u64;
            tracing::info!("live input: {} ms of audio lost on the way, filled with silence", n as f64 * 1000.0 / self.rate);
        } else if err > threshold {
            let last: Vec<f32> = samples[samples.len() - ch..].to_vec();
            samples.extend_from_slice(&last);
            self.slips += 1;
            self.repeated += 1;
        } else if err < -threshold {
            samples.truncate(samples.len() - ch);
            self.slips -= 1;
            self.dropped += 1;
        }
    }
}

// ---------- system audio capture (shared by server and endpoint) ----------

/// Start capturing the default output's monitor as raw s16le stereo 48 kHz on stdout.
/// `HEARTH_CAPTURE_CMD` replaces the capture command (run with `sh -c`), e.g. to record a
/// specific PipeWire sink; it must write the same raw format to stdout.
/// The server's own system audio.
pub struct LocalBackend {
    child: Mutex<Option<Child>>,
    generation: Arc<AtomicU64>,
}

impl LocalBackend {
    pub fn new() -> Self {
        Self { child: Mutex::new(None), generation: Arc::new(AtomicU64::new(0)) }
    }
}

impl Backend for LocalBackend {
    fn start(&self, src: Arc<Source>) -> Result<()> {
        let mut child = spawn_system_capture()?;
        let stdout = child.stdout.take().ok_or_else(|| anyhow!("capture has no stdout"))?;
        let my_gen = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        let generation = self.generation.clone();
        *self.child.lock() = Some(child);
        // what this machine's media player plays (MPRIS), for zones playing its system audio
        let (g2, id) = (generation.clone(), src.id.clone());
        let _ = std::thread::Builder::new().name("media-info-local".into()).spawn(move || {
            hearth_core::mpris::watch("system", || g2.load(Ordering::SeqCst) == my_gen, |m| crate::recognize::set(&id, m));
        });
        std::thread::Builder::new().name("capture-local".into()).spawn(move || {
            read_chunks(stdout, |chunk| {
                src.publish(chunk);
                generation.load(Ordering::SeqCst) == my_gen
            });
            // Ended on its own (not replaced by a newer capture): tell the listeners.
            if generation.load(Ordering::SeqCst) == my_gen {
                src.ended();
            }
        })?;
        Ok(())
    }

    fn stop(&self) {
        self.generation.fetch_add(1, Ordering::SeqCst);
        if let Some(mut c) = self.child.lock().take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

impl Drop for LocalBackend {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Register the server's own system audio if a capture tool is installed.
pub fn register_local(server_name: &str) {
    if !system_sound::available() {
        tracing::info!("system audio capture unavailable (needs pw-record or parec)");
        return;
    }
    let host = std::fs::read_to_string("/proc/sys/kernel/hostname").map(|s| s.trim().split('.').next().unwrap_or("").to_string()).unwrap_or_default();
    let device = if host.is_empty() { server_name.to_string() } else { host };
    register(Source::new("local".into(), format!("{device} system audio"), device, LoopRule::LocalOutputs, Box::new(LocalBackend::new())));
}

/// Refuse outputs that would feed the source's audio back into its own device.
pub fn check_outputs(src: &Source, outputs: &[Arc<Output>]) -> Result<()> {
    let looping: Vec<String> = outputs.iter().filter(|o| src.loop_rule.loops_into(o)).map(|o| o.name()).collect();
    if !looping.is_empty() {
        bail!(
            "{} can't play in a zone with {}: that's the device it comes from, so it would feed back. Remove {} from the zone or pick another zone.",
            src.name,
            looping.join(", "),
            if looping.len() == 1 { "it" } else { "them" }
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    struct Counting(Arc<AtomicUsize>, Arc<AtomicUsize>);
    impl Backend for Counting {
        fn start(&self, _src: Arc<Source>) -> Result<()> {
            self.0.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }
        fn stop(&self) {
            self.1.fetch_add(1, Ordering::SeqCst);
        }
    }

    #[test]
    fn starts_on_first_listener_stops_after_last() {
        let (starts, stops) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        let src = Source::new("t".into(), "T".into(), "dev".into(), LoopRule::LocalOutputs, Box::new(Counting(starts.clone(), stops.clone())));
        let a = src.subscribe().unwrap();
        let b = src.subscribe().unwrap();
        assert_eq!(starts.load(Ordering::SeqCst), 1);
        src.publish(&[0.5; 4]);
        assert_eq!(a.try_recv().unwrap().samples, vec![0.5; 4]);
        assert_eq!(b.try_recv().unwrap().samples.len(), 4);
        drop(a);
        src.publish(&[0.0; 4]);
        assert_eq!(stops.load(Ordering::SeqCst), 0);
        drop(b);
        src.publish(&[0.0; 4]);
        assert_eq!(stops.load(Ordering::SeqCst), 1);
        // Backlog: a slow listener loses audio instead of growing latency.
        let c = src.subscribe().unwrap();
        for _ in 0..BACKLOG + 10 {
            src.publish(&[0.1; 2]);
        }
        assert_eq!(c.len(), BACKLOG);
        assert_eq!(starts.load(Ordering::SeqCst), 2);
        // …and each lost chunk is counted for that listener (the player reports it)
        let (d, lost) = src.subscribe_counted(BACKLOG).unwrap();
        while c.try_recv().is_ok() {}
        for _ in 0..BACKLOG + 7 {
            src.publish(&[0.1; 2]);
        }
        assert_eq!((d.len(), lost.load(Ordering::SeqCst)), (BACKLOG, 7));
    }

    /// Simulated arrival times: a source `ppm` fast or slow with up to 30 ms of random delay
    /// per chunk; returns (frames out − real time in frames, dropped, repeated).
    fn simulate(ppm: f64, minutes: u64) -> (f64, u64, u64) {
        let fmt = Format { rate: 48_000, channels: 2 };
        let mut slip = Slip::new(fmt);
        let mut seed = 12345u64;
        let mut rnd = || {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (seed >> 33) as f64 / (1u64 << 31) as f64
        };
        let chunk = 960; // 20 ms
        let n = minutes * 60 * 50;
        let mut out = 0u64;
        let mut last_ideal = 0.0;
        for k in 0..n {
            let ideal = (k + 1) as f64 * 0.02 / (1.0 + ppm / 1e6);
            last_ideal = ideal;
            let at = ((ideal + rnd() * 0.03) * 1e9) as i64;
            let mut s = vec![0.25f32; chunk * 2];
            slip.process(at, &mut s);
            out += (s.len() / 2) as u64;
        }
        // Frames that real time asks for by the last chunk's (ideal) arrival.
        let wall_frames = last_ideal * 48_000.0;
        (out as f64 - wall_frames, slip.dropped, slip.repeated)
    }

    #[test]
    fn drift_is_corrected_without_dropping_chunks() {
        // 0.05 % fast for 10 minutes: 14 400 surplus frames, removed one at a time.
        let (err, dropped, repeated) = simulate(500.0, 10);
        assert!(err.abs() < 48.0 * 6.0, "output off by {err} frames");
        assert!((13_000..=15_000).contains(&dropped) && repeated < 20, "dropped {dropped}, repeated {repeated}");
        let (err, dropped, repeated) = simulate(-300.0, 10);
        assert!(err.abs() < 48.0 * 6.0, "output off by {err} frames");
        assert!((7_800..=9_400).contains(&repeated) && dropped < 20, "dropped {dropped}, repeated {repeated}");
        // A source that keeps time: only rare single frames from 30 ms of arrival jitter
        // (fewer than one every 10 s).
        let (err, dropped, repeated) = simulate(0.0, 10);
        assert!(err.abs() < 48.0 * 6.0 && dropped + repeated < 60, "{err} {dropped} {repeated}");
    }

    #[test]
    fn lost_audio_is_filled_at_once() {
        // A steady source that loses 0.5 s of audio after 10 s (a busy browser tab).
        let fmt = Format { rate: 48_000, channels: 2 };
        let mut slip = Slip::new(fmt);
        let mut out = 0u64;
        let mut filled_at = None;
        for k in 0..2000i64 {
            if (500..525).contains(&k) {
                continue; // lost
            }
            let mut s = vec![0.25f32; 960 * 2];
            slip.process((k + 1) * 20_000_000, &mut s);
            if s.len() > 2000 && filled_at.is_none() {
                filled_at = Some(k);
                assert!(s[..2000].iter().all(|&x| x == 0.0) && s[s.len() - 1920..].iter().all(|&x| x == 0.25), "silence first, then the chunk");
            }
            out += (s.len() / 2) as u64;
        }
        // noticed within a few seconds (the window), and whole again
        let k = filled_at.expect("filled");
        assert!((525..760).contains(&k), "filled at chunk {k}");
        assert!((slip.filled as i64 - 24_000).abs() < 100, "filled {}", slip.filled);
        assert!((out as i64 - 2000 * 960).abs() < 100, "off by {}", out as i64 - 2000 * 960);
        assert!(slip.dropped + slip.repeated < 20, "{} {}", slip.dropped, slip.repeated);
    }

    #[test]
    fn slips_change_single_frames_only() {
        let fmt = Format { rate: 1000, channels: 2 };
        let mut slip = Slip::new(fmt);
        // 1000 frames/s source delivering only 900 frames per second: repeats one per chunk.
        let mut changed = 0;
        for k in 0..1000i64 {
            let mut s: Vec<f32> = (0..18).map(|i| i as f32).collect(); // 9 frames per 10 ms
            slip.process(k * 10_000_000, &mut s);
            if s.len() != 18 {
                assert_eq!(s.len(), 20);
                assert_eq!(&s[18..], &[16.0, 17.0], "the last frame is repeated");
                changed += 1;
            }
            assert_eq!(&s[..18], &(0..18).map(|i| i as f32).collect::<Vec<_>>()[..]);
        }
        // Correction starts after the warm-up (first second skipped, then three to compare).
        assert!(changed > 100, "{changed}");
    }
}
