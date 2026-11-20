//! Live inputs: a device's system audio (what it is playing on its default output) as a source
//! that any zone can play.
//!
//! Sources are the Hearth server itself (PipeWire monitor of the default output, via
//! `pw-record`, falling back to `parec`) and endpoints started with `--capture`, which run the
//! same capture and send the PCM over the endpoint protocol. A source captures only while at
//! least one zone plays it. Playing a device's audio back onto that same device would feed
//! back, so those outputs are refused.

use std::io::Read;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};

use anyhow::{anyhow, bail, Result};
use crossbeam_channel::{bounded, Receiver, Sender, TrySendError};
use parking_lot::Mutex;
use serde::Serialize;

use crate::audio::Format;
use crate::output::{Output, OutputKind};

pub const RATE: u32 = 48_000;
pub const CHANNELS: u16 = 2;
/// Samples per chunk (20 ms of stereo at 48 kHz).
pub const CHUNK_SAMPLES: usize = (RATE as usize / 50) * CHANNELS as usize;
/// Per-listener backlog in chunks (~0.5 s). If a zone falls behind the capture clock, audio is
/// dropped instead of letting latency grow.
const BACKLOG: usize = 25;

/// Which outputs would play the captured audio back into the device it comes from.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", content = "id", rename_all = "snake_case")]
pub enum LoopRule {
    /// The server's own sound cards.
    LocalOutputs,
    /// One endpoint output.
    Output(String),
}

impl LoopRule {
    pub fn loops_into(&self, o: &Output) -> bool {
        match self {
            LoopRule::LocalOutputs => o.kind == OutputKind::Local,
            LoopRule::Output(id) => &o.id == id,
        }
    }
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
    pub loop_rule: LoopRule,
    backend: Box<dyn Backend>,
    subs: Mutex<Vec<Sender<Vec<f32>>>>,
    running: AtomicBool,
}

#[derive(Debug, Clone, Serialize)]
pub struct SourceInfo {
    pub id: String,
    pub name: String,
    pub device: String,
    pub active: bool,
    pub listeners: usize,
    pub loop_rule: LoopRule,
}

impl Source {
    pub fn new(id: String, name: String, device: String, loop_rule: LoopRule, backend: Box<dyn Backend>) -> Arc<Self> {
        Arc::new(Self { id, name, device, loop_rule, backend, subs: Mutex::new(Vec::new()), running: AtomicBool::new(false) })
    }

    pub fn info(&self) -> SourceInfo {
        let subs = self.subs.lock();
        SourceInfo {
            id: self.id.clone(),
            name: self.name.clone(),
            device: self.device.clone(),
            active: self.running.load(Ordering::Relaxed),
            listeners: subs.len(),
            loop_rule: self.loop_rule.clone(),
        }
    }

    /// Start receiving audio (starts the capture if this is the first listener).
    pub fn subscribe(self: &Arc<Self>) -> Result<Receiver<Vec<f32>>> {
        let (tx, rx) = bounded(BACKLOG);
        self.subs.lock().push(tx);
        if !self.running.swap(true, Ordering::SeqCst) {
            tracing::info!("capture started: {}", self.name);
            if let Err(e) = self.backend.start(self.clone()) {
                self.running.store(false, Ordering::SeqCst);
                self.subs.lock().clear();
                return Err(e);
            }
        }
        Ok(rx)
    }

    /// Hand captured audio (interleaved, [`RATE`]/[`CHANNELS`]) to every listener. Stops the
    /// capture once nobody listens any more.
    pub fn publish(&self, chunk: &[f32]) {
        let mut subs = self.subs.lock();
        subs.retain(|tx| match tx.try_send(chunk.to_vec()) {
            Ok(()) => true,
            Err(TrySendError::Full(_)) => {
                tracing::debug!("capture {}: listener behind, dropping 20 ms", self.id);
                true
            }
            Err(TrySendError::Disconnected(_)) => false,
        });
        if subs.is_empty() && self.running.swap(false, Ordering::SeqCst) {
            drop(subs);
            tracing::info!("capture stopped: {} (no listeners)", self.name);
            self.backend.stop();
        }
    }

    /// The capture died or the device went away: listeners see the end of the stream.
    pub fn ended(&self) {
        self.subs.lock().clear();
        if self.running.swap(false, Ordering::SeqCst) {
            tracing::info!("capture ended: {}", self.name);
        }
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
}

pub fn unregister(id: &str) {
    let removed: Vec<Arc<Source>> = {
        let mut r = registry().lock();
        let (gone, keep): (Vec<_>, Vec<_>) = r.drain(..).partition(|s| s.id == id);
        *r = keep;
        gone
    };
    for s in removed {
        s.ended();
    }
}

pub fn get(id: &str) -> Option<Arc<Source>> {
    registry().lock().iter().find(|s| s.id == id).cloned()
}

pub fn list() -> Vec<SourceInfo> {
    registry().lock().iter().map(|s| s.info()).collect()
}

/// Open a source for the player.
pub fn open(id: &str) -> Result<(Receiver<Vec<f32>>, Format)> {
    let src = get(id).ok_or_else(|| anyhow!("live input {id:?} is not available"))?;
    Ok((src.subscribe()?, Format { rate: RATE, channels: CHANNELS }))
}

// ---------- system audio capture (shared by server and endpoint) ----------

/// Start capturing the default output's monitor as raw s16le stereo 48 kHz on stdout.
/// `HEARTH_CAPTURE_CMD` replaces the capture command (run with `sh -c`), e.g. to record a
/// specific PipeWire sink; it must write the same raw format to stdout.
pub fn spawn_system_capture() -> Result<Child> {
    if let Ok(cmd) = std::env::var("HEARTH_CAPTURE_CMD") {
        return Command::new("sh")
            .args(["-c", &format!("exec {cmd}")])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| anyhow!("HEARTH_CAPTURE_CMD failed to start: {e}"));
    }
    let pw = Command::new("pw-record")
        .args([
            "-P",
            "{ stream.capture.sink=true node.name=hearth-capture media.name=\"Hearth capture\" }",
            "--format",
            "s16",
            "--rate",
            &RATE.to_string(),
            "--channels",
            &CHANNELS.to_string(),
            "--raw",
            "-",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn();
    if let Ok(child) = pw {
        return Ok(child);
    }
    Command::new("parec")
        .args(["--device=@DEFAULT_MONITOR@", "--format=s16le", &format!("--rate={RATE}"), &format!("--channels={CHANNELS}"), "--raw"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| anyhow!("neither pw-record (PipeWire) nor parec (PulseAudio) could be started: {e}"))
}

/// Read 20 ms chunks of s16le from `r` and call `f` with them as f32, until EOF or `f` says stop.
pub fn read_chunks(mut r: impl Read, mut f: impl FnMut(&[f32]) -> bool) {
    let mut bytes = vec![0u8; CHUNK_SAMPLES * 2];
    let mut samples = vec![0f32; CHUNK_SAMPLES];
    loop {
        if r.read_exact(&mut bytes).is_err() {
            return;
        }
        for (s, b) in samples.iter_mut().zip(bytes.chunks_exact(2)) {
            *s = i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.0;
        }
        if !f(&samples) {
            return;
        }
    }
}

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
    let available = std::env::var_os("HEARTH_CAPTURE_CMD").is_some() || ["pw-record", "parec"].iter().any(|t| {
        std::env::var_os("PATH").is_some_and(|p| std::env::split_paths(&p).any(|d| d.join(t).is_file()))
    });
    if !available {
        tracing::info!("system audio capture unavailable (needs pw-record or parec)");
        return;
    }
    let host = std::fs::read_to_string("/proc/sys/kernel/hostname")
        .map(|s| s.trim().split('.').next().unwrap_or("").to_string())
        .unwrap_or_default();
    let device = if host.is_empty() { server_name.to_string() } else { host };
    register(Source::new(
        "local".into(),
        format!("{device} system audio"),
        device,
        LoopRule::LocalOutputs,
        Box::new(LocalBackend::new()),
    ));
}

/// Refuse outputs that would feed the source's audio back into its own device.
pub fn check_outputs(src: &Source, outputs: &[Arc<Output>]) -> Result<()> {
    let looping: Vec<&str> = outputs.iter().filter(|o| src.loop_rule.loops_into(o)).map(|o| o.name.as_str()).collect();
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
        assert_eq!(a.try_recv().unwrap(), vec![0.5; 4]);
        assert_eq!(b.try_recv().unwrap().len(), 4);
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
    }

    #[test]
    fn s16_conversion() {
        let mut raw = Vec::new();
        for i in 0..CHUNK_SAMPLES {
            raw.extend((if i == 0 { i16::MIN } else if i == 1 { 16384 } else { 0 }).to_le_bytes());
        }
        let mut got = Vec::new();
        read_chunks(&raw[..], |c| {
            got.extend_from_slice(&c[..2]);
            true
        });
        assert_eq!(got, vec![-1.0, 0.5]);
    }
}
