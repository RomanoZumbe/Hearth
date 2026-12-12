//! Local sound cards through cpal (ALSA on Linux, WASAPI on Windows), synchronized to a reference clock.
//!
//! The writer pushes samples into a lock-free ring buffer and records the reference time of
//! the first frame (the *anchor*). The audio callback knows how many frames it has consumed
//! and when its buffer will reach the DAC (callback→playback latency reported by the driver),
//! so it can compare "when this frame will be heard" with "when it should be heard":
//!
//! * error > 20 ms (start, underrun, clock step): fix at once with silence or by dropping frames
//! * smaller drift (crystal tolerance, clock-offset updates): low-pass the error and drop or
//!   duplicate a single frame when it exceeds ±0.5 ms. That's inaudible and gives up to
//!   ~1000 ppm of correction.
//!
//! The same sink is used by the server (reference = server clock) and by the bridge
//! (reference = local clock + time-sync offset).

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow};
use cpal::traits::{DeviceTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample, StreamConfig};
use crossbeam_channel::{Sender, bounded};
use rtrb::{Consumer, Producer, RingBuffer};

use crate::clock::{self, RefClock};
use crate::dsp::{Linear, map_channels};
use crate::format::Format;
use crate::sink::{Sink, SinkStats};

const RING_SECS: f64 = 4.0;
const HARD_NS: i64 = 20_000_000;
const SOFT_NS: f64 = 500_000.0;
const MAX_CHANNELS: usize = 32;
const UNSET: i64 = i64::MIN;
/// The sound card's own buffer: periods of this many ms (cpal double-buffers, so the card holds
/// twice that). The driver's default on a Raspberry Pi HiFiBerry is 256-frame periods, a 10.7 ms
/// buffer, which runs dry whenever the audio thread waits a little longer for the CPU (a kiosk
/// browser next to it). 20 ms periods (a 40 ms buffer) ride that out; the sync measures the
/// card's latency from its timestamps, so the larger buffer costs no accuracy, only ~30 ms more
/// reaction time for volume and EQ. `HEARTH_OUTPUT_PERIOD_MS` overrides it (0: driver default).
#[cfg(target_os = "linux")]
const PERIOD_MS: u32 = 20;

#[derive(Debug, Clone, PartialEq)]
pub struct DeviceEntry {
    pub id: String,
    pub name: String,
}

#[cfg(test)]
mod card_buffer_tests {
    use super::*;

    #[cfg(target_os = "linux")]
    #[test]
    fn card_buffer_is_20ms_periods_within_the_cards_range() {
        use cpal::{BufferSize::Fixed, SupportedBufferSize::Range};
        // (HEARTH_OUTPUT_PERIOD_MS is not set in tests)
        assert_eq!(buffer_size(48000, &Range { min: 32, max: 65536 }), Fixed(960));
        assert_eq!(buffer_size(44100, &Range { min: 32, max: 65536 }), Fixed(882));
        assert_eq!(buffer_size(192000, &Range { min: 32, max: 2048 }), Fixed(2048), "clamped to the card's maximum");
        assert_eq!(buffer_size(8000, &Range { min: 256, max: 4096 }), Fixed(256), "and its minimum");
        assert_eq!(buffer_size(48000, &cpal::SupportedBufferSize::Unknown), Fixed(960));
    }

    /// Opens ALSA's `null` PCM (silent, accepts any size) through the real cpal/ALSA path:
    /// `cargo test -p hearth-core null_pcm -- --ignored`.
    #[cfg(target_os = "linux")]
    #[test]
    #[ignore]
    fn null_pcm_opens_with_the_card_buffer() {
        let mut sink = LocalSink::new("alsa:null".into(), crate::clock::local());
        sink.configure(Format { rate: 48000, channels: 2 }).unwrap();
        assert_eq!(sink.shared.period_frames.load(Ordering::Relaxed), 960);
        // (null has no clock of its own and reports xruns all the time: no stats checks here)
        sink.write(crate::clock::now_ns() + 100_000_000, &[0.0; 1920]).unwrap();
        sink.drain();
    }
}

/// Highest sample rate the device supports (0 if unknown).
pub fn max_rate(id: &str) -> u32 {
    crate::platform::current().audio.max_rate(id)
}

struct Shared {
    /// Reference time of the first frame written since configure/flush.
    anchor: AtomicI64,
    flush: AtomicBool,
    // Statistics written by the audio callback.
    dropouts: std::sync::atomic::AtomicU64,
    dropout_frames: std::sync::atomic::AtomicU64,
    /// Times the card itself ran dry (ALSA xruns), also counted in `dropouts`.
    card_dropouts: std::sync::atomic::AtomicU64,
    /// Device frames per callback period (to size a dropout when the card itself runs dry).
    period_frames: std::sync::atomic::AtomicU64,
    latency_ns: AtomicI64,
    sync_err_ns: AtomicI64,
    buffered_frames: std::sync::atomic::AtomicU64,
    rate: std::sync::atomic::AtomicU32,
}

struct Stream {
    stop: Sender<()>,
    thread: Option<JoinHandle<()>>,
}

impl Drop for Stream {
    fn drop(&mut self) {
        let _ = self.stop.send(());
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

pub struct LocalSink {
    device_id: String,
    clock: RefClock,
    src: Option<Format>,
    dev: Option<Format>,
    shared: Arc<Shared>,
    producer: Option<Producer<f32>>,
    stream: Option<Stream>,
    resampler: Option<Linear>,
    scratch: Vec<f32>,
    mapped: Vec<f32>,
    end_at: i64,
    /// Integer sample format of the open device stream (None: float).
    out_bits: Option<u16>,
    /// A device that pulls audio itself (Windows' exclusive mode) instead of a cpal stream.
    pull: Option<Arc<dyn PullDevice>>,
}

/// The real-time side of a card that pulls audio on a thread of its own: fills its buffers
/// with what should be heard `latency_ns` from now (the same code as cpal's callback).
pub struct Pull(CallbackCtx);

impl Pull {
    pub fn fill(&mut self, data: &mut [f32], latency_ns: i64) {
        self.0.fill::<f32>(data, latency_ns)
    }
}

/// A card opened for a format: what it runs at and the loop that feeds it (run on a thread
/// the sink owns; it says on `ready` whether the card started and returns when `stop` gets a
/// message).
pub struct Negotiated {
    pub format: Format,
    /// Bits per sample at the card (`None`: float).
    pub bits: Option<u16>,
    #[allow(clippy::type_complexity)]
    pub run: Box<dyn FnOnce(Pull, crossbeam_channel::Receiver<()>, Sender<Result<()>>) + Send>,
}

/// A card that pulls audio itself (a platform's own output, like WASAPI exclusive mode).
pub trait PullDevice: Send + Sync {
    /// Pick the card's format for `want` (unchanged where it can).
    fn negotiate(&self, id: &str, want: Format) -> Result<Negotiated>;
    /// How the card is reached, for the signal path.
    fn route_step(&self, bit_perfect: bool) -> crate::signal::Step;
}

impl LocalSink {
    pub fn new(device_id: String, clock: RefClock) -> Self {
        Self {
            device_id,
            clock,
            src: None,
            dev: None,
            shared: Arc::new(Shared {
                anchor: AtomicI64::new(UNSET),
                flush: AtomicBool::new(false),
                dropouts: Default::default(),
                dropout_frames: Default::default(),
                card_dropouts: Default::default(),
                period_frames: Default::default(),
                latency_ns: AtomicI64::new(-1),
                sync_err_ns: AtomicI64::new(0),
                buffered_frames: Default::default(),
                rate: Default::default(),
            }),
            producer: None,
            stream: None,
            resampler: None,
            scratch: Vec::new(),
            mapped: Vec::new(),
            end_at: 0,
            out_bits: None,
            pull: None,
        }
    }

    /// A card opened by a [`PullDevice`] of the platform's.
    pub fn with_device(device_id: String, clock: RefClock, dev: Arc<dyn PullDevice>) -> Self {
        Self { pull: Some(dev), ..Self::new(device_id, clock) }
    }

    fn open_pull(&mut self, want: Format, device: Arc<dyn PullDevice>) -> Result<()> {
        let n = device.negotiate(&self.device_id, want)?;
        let dev = n.format;
        if dev.channels as usize > MAX_CHANNELS {
            return Err(anyhow!("too many channels: {}", dev.channels));
        }
        if dev != want {
            tracing::info!("{}: {want:?} not supported, using {dev:?}", self.device_id);
        }
        let cap = ((dev.rate as f64 * RING_SECS) as usize).max(4096) * dev.channels as usize;
        let (producer, consumer) = RingBuffer::<f32>::new(cap);
        self.shared.rate.store(dev.rate, Ordering::Relaxed);
        let pull = Pull(CallbackCtx::new(consumer, self.shared.clone(), self.clock.clone(), dev));
        let (stop_tx, stop_rx) = bounded::<()>(1);
        let (ready_tx, ready_rx) = bounded::<Result<()>>(1);
        let run = n.run;
        let thread = std::thread::Builder::new().name(format!("out-{}", self.device_id)).spawn(move || run(pull, stop_rx, ready_tx))?;
        ready_rx.recv().map_err(|_| anyhow!("output thread died"))??;
        self.stream = Some(Stream { stop: stop_tx, thread: Some(thread) });
        self.producer = Some(producer);
        self.dev = Some(dev);
        self.out_bits = n.bits;
        self.resampler = (dev.rate != want.rate).then(|| Linear::new(want.rate, dev.rate, dev.channels as usize));
        Ok(())
    }

    /// A silent device that pulls audio at exactly real-time speed with a fixed 20 ms output
    /// latency, running the same callback code as a sound card. For tests (`--device virtual`, or
    /// `virtual-…` cards from `HEARTH_FAKE_DEVICES`):
    /// ALSA's `null` device isn't paced and so can't show real timing.
    fn open_virtual(&mut self, want: Format) -> Result<()> {
        const LATENCY_NS: i64 = 20_000_000;
        let dev = want;
        let cap = ((dev.rate as f64 * RING_SECS) as usize).max(4096) * dev.channels as usize;
        let (producer, consumer) = RingBuffer::<f32>::new(cap);
        self.shared.rate.store(dev.rate, Ordering::Relaxed);
        let mut ctx = CallbackCtx::new(consumer, self.shared.clone(), self.clock.clone(), dev);
        let (stop_tx, stop_rx) = bounded::<()>(1);
        let thread = std::thread::Builder::new().name("out-virtual".into()).spawn(move || {
            let start = Instant::now();
            let mut done = 0u64;
            let mut buf = vec![0f32; dev.rate as usize / 50 * dev.channels as usize];
            while stop_rx.try_recv().is_err() {
                let due = (start.elapsed().as_secs_f64() * dev.rate as f64) as u64;
                let mut n = (due - done) as usize;
                while n > 0 {
                    let chunk = n.min(buf.len() / dev.channels as usize);
                    ctx.fill::<f32>(&mut buf[..chunk * dev.channels as usize], LATENCY_NS);
                    n -= chunk;
                    done += chunk as u64;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
        })?;
        self.dev = Some(dev);
        self.out_bits = None;
        self.producer = Some(producer);
        self.resampler = None;
        self.stream = Some(Stream { stop: stop_tx, thread: Some(thread) });
        Ok(())
    }

    fn open_stream(&mut self, want: Format) -> Result<()> {
        self.stream = None;
        self.producer = None;
        self.shared.anchor.store(UNSET, Ordering::SeqCst);
        self.shared.flush.store(false, Ordering::SeqCst);
        if let Some(p) = self.pull.clone() {
            return self.open_pull(want, p);
        }
        if crate::devices::is_virtual(&self.device_id) {
            return self.open_virtual(want);
        }
        let device = crate::platform::cpal_audio::find_output(&self.device_id)?;

        // Prefer an exact rate/channel match (bit-perfect path), best sample format first.
        let rank = |f: SampleFormat| match f {
            SampleFormat::F32 => 0,
            SampleFormat::I32 => 1,
            SampleFormat::I24 => 2,
            SampleFormat::I16 => 3,
            _ => 9,
        };
        let exact = device
            .supported_output_configs()
            .context("querying output configs")?
            .filter(|c| c.channels() == want.channels)
            .filter(|c| c.min_sample_rate() <= want.rate && want.rate <= c.max_sample_rate())
            .filter(|c| rank(c.sample_format()) < 9)
            .min_by_key(|c| rank(c.sample_format()))
            .map(|c| c.with_sample_rate(want.rate));
        let supported = match exact {
            Some(c) => c,
            None => device.default_output_config().context("no default output config")?,
        };
        let sample_format = supported.sample_format();
        self.out_bits = match sample_format {
            SampleFormat::I32 => Some(32),
            SampleFormat::I24 => Some(24),
            SampleFormat::I16 | SampleFormat::U16 => Some(16),
            _ => None,
        };
        let buffer_range = supported.buffer_size().clone();
        let mut config: StreamConfig = supported.into();
        config.buffer_size = buffer_size(config.sample_rate, &buffer_range);
        let dev = Format { rate: config.sample_rate, channels: config.channels };
        if dev.channels as usize > MAX_CHANNELS {
            return Err(anyhow!("too many channels: {}", dev.channels));
        }
        if dev != want {
            tracing::info!("{}: {want:?} not supported, using {dev:?} (resampling)", self.device_id);
        }

        let cap = ((dev.rate as f64 * RING_SECS) as usize).max(4096) * dev.channels as usize;
        let (producer, consumer) = RingBuffer::<f32>::new(cap);
        self.shared.rate.store(dev.rate, Ordering::Relaxed);
        if let cpal::BufferSize::Fixed(p) = config.buffer_size {
            self.shared.period_frames.store(p as u64, Ordering::Relaxed);
        }
        let ctx = CallbackCtx::new(consumer, self.shared.clone(), self.clock.clone(), dev);
        let (stop_tx, stop_rx) = bounded::<()>(1);
        let (ready_tx, ready_rx) = bounded::<Result<()>>(1);
        let name = self.device_id.clone();

        let thread = std::thread::Builder::new().name(format!("out-{name}")).spawn(move || {
            let open = |config: &StreamConfig, ctx: CallbackCtx| match sample_format {
                SampleFormat::F32 => build::<f32>(&device, config, ctx),
                SampleFormat::I32 => build::<i32>(&device, config, ctx),
                SampleFormat::I24 => build::<cpal::I24>(&device, config, ctx),
                SampleFormat::I16 => build::<i16>(&device, config, ctx),
                SampleFormat::U16 => build::<u16>(&device, config, ctx),
                f => Err((anyhow!("unsupported sample format {f}"), ctx)),
            };
            let built = match open(&config, ctx) {
                Ok(stream) => Ok(stream),
                // a card that refuses the period size: its own default
                Err((e, ctx)) if config.buffer_size != cpal::BufferSize::Default => {
                    tracing::info!("{name}: buffer {:?} refused ({e:#}), using the driver's default", config.buffer_size);
                    let mut fallback = config;
                    fallback.buffer_size = cpal::BufferSize::Default;
                    ctx.shared.period_frames.store(0, Ordering::Relaxed);
                    open(&fallback, ctx).map_err(|(e, _)| e)
                }
                Err((e, _)) => Err(e),
            };
            match built {
                Ok(stream) => {
                    let _ = ready_tx.send(Ok(()));
                    let _ = stop_rx.recv();
                    drop(stream);
                }
                Err(e) => {
                    let _ = ready_tx.send(Err(e));
                }
            }
        })?;
        ready_rx.recv().map_err(|_| anyhow!("output thread died"))??;

        self.stream = Some(Stream { stop: stop_tx, thread: Some(thread) });
        self.producer = Some(producer);
        self.dev = Some(dev);
        self.resampler = (dev.rate != want.rate).then(|| Linear::new(want.rate, dev.rate, dev.channels as usize));
        Ok(())
    }
}

/// State owned by the real-time audio callback.
struct CallbackCtx {
    consumer: Consumer<f32>,
    shared: Arc<Shared>,
    clock: RefClock,
    rate: u32,
    ch: usize,
    frame_ns: f64,
    /// Frames consumed since the anchor.
    consumed: u64,
    /// Low-passed timing error (ns, positive = late).
    err_avg: f64,
    aligned: bool,
    last: [f32; MAX_CHANNELS],
    stats_at: Instant,
    /// Frames of silence filled because audio was missing; counted as a dropout only if
    /// audio arrives again (the end of a stream also runs the buffer dry).
    pending_underrun: u64,
}

impl CallbackCtx {
    fn new(consumer: Consumer<f32>, shared: Arc<Shared>, clock: RefClock, dev: Format) -> Self {
        Self {
            consumer,
            shared,
            clock,
            rate: dev.rate,
            ch: dev.channels as usize,
            frame_ns: 1e9 / dev.rate as f64,
            consumed: 0,
            err_avg: 0.0,
            aligned: false,
            last: [0.0; MAX_CHANNELS],
            stats_at: Instant::now(),
            pending_underrun: 0,
        }
    }

    fn note_dropout(&self, frames: u64) {
        if frames > 0 {
            self.shared.dropouts.fetch_add(1, Ordering::Relaxed);
            self.shared.dropout_frames.fetch_add(frames, Ordering::Relaxed);
        }
    }

    fn reset(&mut self) {
        while self.consumer.pop().is_ok() {}
        self.consumed = 0;
        self.err_avg = 0.0;
        self.aligned = false;
        self.last = [0.0; MAX_CHANNELS];
        self.pending_underrun = 0;
    }

    fn drop_frames(&mut self, n: usize) {
        for _ in 0..n * self.ch {
            let _ = self.consumer.pop();
        }
        self.consumed += n as u64;
    }

    fn fill<T: SizedSample + FromSample<f32>>(&mut self, data: &mut [T], latency_ns: i64) {
        if self.shared.flush.load(Ordering::Acquire) {
            self.reset();
            self.shared.flush.store(false, Ordering::Release);
        }
        let ch = self.ch;
        let n = data.len() / ch;
        let anchor = self.shared.anchor.load(Ordering::Acquire);
        let avail = self.consumer.slots() / ch;
        self.shared.latency_ns.store(latency_ns, Ordering::Relaxed);
        self.shared.buffered_frames.store(avail as u64, Ordering::Relaxed);
        if anchor == UNSET || avail == 0 {
            if anchor != UNSET && self.aligned {
                self.pending_underrun += n as u64;
            }
            data.fill(T::EQUILIBRIUM);
            return;
        }
        if self.pending_underrun > 0 {
            // Audio came back after running dry mid-stream: that was a dropout.
            self.note_dropout(self.pending_underrun);
            self.pending_underrun = 0;
        }

        let dac = (self.clock)() + latency_ns;
        let expected = anchor + clock::frames_to_ns(self.consumed, self.rate);
        let err = dac - expected; // > 0: we're late, < 0: early
        let mut out = 0usize; // frames already produced in `data`

        if !self.aligned || err.abs() > HARD_NS {
            if self.aligned {
                tracing::debug!("hard resync: {:.2} ms", err as f64 / 1e6);
                self.aligned = false;
                // Audio skipped (late) or silence inserted (early) while playing.
                self.note_dropout(clock::ns_to_frames(err.abs(), self.rate) as u64);
            }
            if err < 0 {
                // Early: wait with silence. Aligned once the first real frame lands in this buffer.
                let want = clock::ns_to_frames(-err, self.rate) as usize;
                if want >= n {
                    data.fill(T::EQUILIBRIUM);
                    return;
                }
                data[..want * ch].fill(T::EQUILIBRIUM);
                out = want;
            } else {
                // Late: skip ahead. Aligned once enough audio is buffered to catch up.
                let want = clock::ns_to_frames(err, self.rate) as usize;
                if want > avail {
                    self.drop_frames(avail);
                    data.fill(T::EQUILIBRIUM);
                    return;
                }
                self.drop_frames(want);
            }
            self.aligned = true;
            self.err_avg = 0.0;
        } else {
            self.err_avg = self.err_avg * 0.98 + err as f64 * 0.02;
            if self.err_avg > SOFT_NS && self.consumer.slots() / ch > n + 1 {
                self.drop_frames(1);
                self.err_avg -= self.frame_ns;
            } else if self.err_avg < -SOFT_NS && n > 0 {
                for (c, s) in data[..ch].iter_mut().enumerate() {
                    *s = T::from_sample(self.last[c]);
                }
                out = 1;
                self.err_avg += self.frame_ns;
            }
        }

        for f in out..n {
            if self.consumer.slots() < ch {
                data[f * ch..].fill(T::EQUILIBRIUM);
                self.pending_underrun += (n - f) as u64;
                break;
            }
            for c in 0..ch {
                let v = self.consumer.pop().unwrap_or(0.0);
                self.last[c] = v;
                data[f * ch + c] = T::from_sample(v);
            }
            self.consumed += 1;
        }

        self.shared.sync_err_ns.store(self.err_avg as i64, Ordering::Relaxed);
        if self.stats_at.elapsed() > Duration::from_secs(10) {
            self.stats_at = Instant::now();
            tracing::debug!("sync error {:.3} ms (avg {:.3} ms)", err as f64 / 1e6, self.err_avg / 1e6);
        }
    }
}

/// The card buffer to ask for: [`PERIOD_MS`] periods within what the card supports.
fn buffer_size(rate: u32, range: &cpal::SupportedBufferSize) -> cpal::BufferSize {
    #[cfg(target_os = "linux")]
    {
        let ms = std::env::var("HEARTH_OUTPUT_PERIOD_MS").ok().and_then(|v| v.trim().parse::<u32>().ok()).unwrap_or(PERIOD_MS);
        if ms == 0 {
            return cpal::BufferSize::Default;
        }
        let want = (rate as u64 * ms as u64 / 1000) as u32;
        match *range {
            cpal::SupportedBufferSize::Range { min, max } if min <= max => cpal::BufferSize::Fixed(want.clamp(min, max)),
            _ => cpal::BufferSize::Fixed(want),
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (rate, range);
        cpal::BufferSize::Default
    }
}

/// Open a stream; on failure the context comes back, for a retry with other settings.
fn build<T>(device: &cpal::Device, config: &StreamConfig, ctx: CallbackCtx) -> std::result::Result<cpal::Stream, (anyhow::Error, CallbackCtx)>
where
    T: SizedSample + FromSample<f32>,
{
    let shared = ctx.shared.clone();
    // The callback owns the context; it comes back only if opening fails. Once the stream runs
    // nobody else touches the slot, so try_lock never fails there (and never blocks).
    let slot = Arc::new(std::sync::Mutex::new(Some(ctx)));
    let cb = slot.clone();
    let built = device.build_output_stream(
        *config,
        move |data: &mut [T], info: &cpal::OutputCallbackInfo| {
            let ts = info.timestamp();
            let latency = ts.playback.saturating_duration_since(ts.callback).as_nanos() as i64;
            match cb.try_lock().ok().as_deref_mut().and_then(Option::as_mut) {
                Some(ctx) => ctx.fill(data, latency),
                None => data.fill(T::EQUILIBRIUM),
            }
        },
        move |e| {
            if e.kind() == cpal::ErrorKind::Xrun {
                // the card itself ran dry (the audio thread came too late): audible, so it
                // counts as a dropout like an empty ring buffer, about one period long
                shared.dropouts.fetch_add(1, Ordering::Relaxed);
                shared.card_dropouts.fetch_add(1, Ordering::Relaxed);
                shared.dropout_frames.fetch_add(shared.period_frames.load(Ordering::Relaxed), Ordering::Relaxed);
            }
            tracing::warn!("output stream error: {e}");
        },
        None,
    );
    let stream = match built {
        Ok(s) => s,
        Err(e) => {
            let ctx = slot.lock().ok().and_then(|mut g| g.take()).expect("context");
            return Err((e.into(), ctx));
        }
    };
    if let Err(e) = stream.play() {
        drop(stream);
        let ctx = slot.lock().ok().and_then(|mut g| g.take()).expect("context");
        return Err((e.into(), ctx));
    }
    Ok(stream)
}

impl Sink for LocalSink {
    fn configure(&mut self, fmt: Format) -> Result<()> {
        if self.src == Some(fmt) && self.stream.is_some() {
            return Ok(());
        }
        self.drain();
        self.open_stream(fmt)?;
        self.src = Some(fmt);
        Ok(())
    }

    fn write(&mut self, play_at: i64, samples: &[f32]) -> Result<()> {
        if self.stream.is_none() && self.pull.is_some() {
            // a card released at a stop or seek (exclusive mode): open it again
            if let Some(src) = self.src {
                self.open_stream(src)?;
            }
        }
        let (src, dev) = (self.src.expect("configured"), self.dev.expect("configured"));
        if self.shared.anchor.load(Ordering::Acquire) == UNSET {
            self.shared.anchor.store(play_at, Ordering::Release);
        }
        self.end_at = play_at + clock::frames_to_ns((samples.len() / src.channels as usize) as u64, src.rate);
        let mut data = samples;
        if src.channels != dev.channels {
            map_channels(data, src.channels as usize, dev.channels as usize, &mut self.mapped);
            data = &self.mapped;
        }
        if let Some(rs) = &mut self.resampler {
            self.scratch.clear();
            rs.process(data, dev.channels as usize, &mut self.scratch);
            data = &self.scratch;
        }
        let producer = self.producer.as_mut().ok_or_else(|| anyhow!("stream not open"))?;
        let mut rest = data;
        while !rest.is_empty() {
            if producer.is_abandoned() {
                return Err(anyhow!("output stream closed"));
            }
            let n = producer.slots().min(rest.len());
            if n == 0 {
                std::thread::sleep(Duration::from_millis(5));
                continue;
            }
            for &s in &rest[..n] {
                let _ = producer.push(s);
            }
            rest = &rest[n..];
        }
        Ok(())
    }

    fn flush(&mut self) {
        self.end_at = 0;
        if self.stream.is_none() {
            return;
        }
        if self.pull.is_some() {
            // a card that is Hearth's alone (exclusive mode) is let go at a stop, so other apps
            // can play; the next write opens it again
            self.stream = None;
            self.producer = None;
            self.shared.anchor.store(UNSET, Ordering::SeqCst);
            return;
        }
        self.shared.anchor.store(UNSET, Ordering::SeqCst);
        self.shared.flush.store(true, Ordering::Release);
        let deadline = Instant::now() + Duration::from_millis(250);
        while self.shared.flush.load(Ordering::Acquire) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(2));
        }
        // Keep the resampler phase consistent with the now-empty stream.
        if let (Some(s), Some(d)) = (self.src, self.dev) {
            if s.rate != d.rate {
                self.resampler = Some(Linear::new(s.rate, d.rate, d.channels as usize));
            }
        }
    }

    fn drain(&mut self) {
        if self.stream.is_none() || self.end_at == 0 {
            return;
        }
        // Small margin for the device period that is still queued in the driver.
        clock::sleep_until(&self.clock, self.end_at + 50_000_000);
        self.end_at = 0;
    }

    fn bit_perfect(&self) -> bool {
        self.resampler.is_none() && self.src.map(|s| s.channels) == self.dev.map(|d| d.channels)
    }

    fn signal_steps(&self) -> Vec<crate::signal::Step> {
        use crate::signal::{Step, channels_step, resample_step};
        let mut v = Vec::new();
        if let (Some(src), Some(dev)) = (self.src, self.dev) {
            if src.channels != dev.channels {
                v.push(channels_step(src.channels, dev.channels));
            }
            if self.resampler.is_some() {
                v.push(resample_step(src.rate, dev.rate));
            }
        }
        if let Some(p) = &self.pull {
            v.push(p.route_step(self.bit_perfect()));
        } else if crate::devices::is_virtual(&self.device_id) {
            v.push(Step::new("mixer", None, "Virtual device").detail("silent test device, paced like a sound card"));
        } else {
            v.push(crate::platform::current().audio.route_step(&self.device_id));
        }
        v
    }

    fn output_bits(&self) -> Option<u16> {
        self.out_bits
    }

    fn stats(&self) -> SinkStats {
        let sh = &self.shared;
        let rate = sh.rate.load(Ordering::Relaxed).max(1) as f64;
        let lat = sh.latency_ns.load(Ordering::Relaxed);
        let open = self.stream.is_some();
        SinkStats {
            dropouts: sh.dropouts.load(Ordering::Relaxed),
            dropout_ms: sh.dropout_frames.load(Ordering::Relaxed) as f64 * 1000.0 / rate,
            card_dropouts: sh.card_dropouts.load(Ordering::Relaxed),
            interruptions: 0,
            latency_ms: (open && lat >= 0).then(|| lat as f64 / 1e6),
            sync_error_ms: open.then(|| sh.sync_err_ns.load(Ordering::Relaxed) as f64 / 1e6),
            buffered_ms: open.then(|| sh.buffered_frames.load(Ordering::Relaxed) as f64 * 1000.0 / rate),
            needs_gesture: false,
            device_rate: if open { self.dev.map(|d| d.rate) } else { None },
            device_bits: if open { self.out_bits } else { None },
            bit_perfect: open.then(|| self.bit_perfect()),
        }
    }
}

#[cfg(test)]
mod pull_tests {
    use super::*;
    use std::sync::atomic::AtomicU64;

    /// A card that takes only 96 kHz stereo, 24-bit, and counts the non-silent samples it
    /// pulled (paced like a card: 10 ms at a time).
    struct FakeCard(Arc<AtomicU64>);

    impl PullDevice for FakeCard {
        fn negotiate(&self, _id: &str, want: Format) -> Result<Negotiated> {
            let heard = self.0.clone();
            let format = Format { rate: 96_000, channels: want.channels };
            Ok(Negotiated {
                format,
                bits: Some(24),
                run: Box::new(move |mut pull, stop, ready| {
                    let _ = ready.send(Ok(()));
                    let mut buf = vec![0f32; 960 * format.channels as usize];
                    while stop.try_recv().is_err() {
                        pull.fill(&mut buf, 5_000_000);
                        heard.fetch_add(buf.iter().filter(|s| **s != 0.0).count() as u64, Ordering::Relaxed);
                        std::thread::sleep(Duration::from_millis(10));
                    }
                }),
            })
        }

        fn route_step(&self, bit_perfect: bool) -> crate::signal::Step {
            crate::signal::Step::new("mixer", None, if bit_perfect { "bit-perfect (exclusive)" } else { "exclusive" })
        }
    }

    #[test]
    fn a_pulling_card_plays_and_resamples() {
        let heard = Arc::new(AtomicU64::new(0));
        let mut s = LocalSink::with_device("card".into(), clock::local(), Arc::new(FakeCard(heard.clone())));
        s.configure(Format { rate: 48_000, channels: 2 }).unwrap();
        let start = clock::now_ns() + 50_000_000;
        let tone: Vec<f32> = (0..9600).map(|i| if i % 2 == 0 { 0.25 } else { -0.25 }).collect();
        for k in 0..5 {
            s.write(start + k * 100_000_000, &tone).unwrap();
        }
        std::thread::sleep(Duration::from_millis(400));
        assert!(heard.load(Ordering::Relaxed) > 10_000, "the card pulled the audio: {}", heard.load(Ordering::Relaxed));
        let st = s.stats();
        assert_eq!((st.device_rate, st.device_bits, st.bit_perfect), (Some(96_000), Some(24), Some(false)), "48 kHz resampled to the card's 96 kHz");
        let steps = s.signal_steps();
        assert!(steps.iter().any(|x| x.label == "exclusive") && steps.iter().any(|x| x.kind == "resample"), "{steps:?}");
        s.flush();
        assert!(s.stats().device_rate.is_none(), "let go at a stop");
        s.write(clock::now_ns() + 50_000_000, &tone).unwrap();
        assert_eq!(s.stats().device_rate, Some(96_000), "opened again by the next write");
        s.flush();
        s.configure(Format { rate: 96_000, channels: 2 }).unwrap();
        assert!(s.bit_perfect());
        assert!(s.signal_steps().iter().any(|x| x.label == "bit-perfect (exclusive)"));
    }
}
