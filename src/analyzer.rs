//! Live spectrum of what a zone is playing, for the equalizer view.
//!
//! The player feeds the zone's source audio (before volume and EQ) while somebody is watching.
//! Every ~33 ms a windowed FFT is turned into log-spaced bands and queued with the time the
//! audio will be *heard* (its play-at time). Readers only see frames whose time has come, so
//! the display follows the music rather than the decoder, which runs `lead_ms` ahead.
//! Devices with their own buffering (Sonos, MPD) are heard later still; that isn't corrected.

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};

use parking_lot::Mutex;
use serde::Serialize;

use crate::clock;

const FFT_SIZE: usize = 4096;
pub const BANDS: usize = 72;
const MIN_HZ: f64 = 20.0;
const MAX_HZ: f64 = 20_000.0;
const FLOOR_DB: f64 = -96.0;
/// Upper bound on frames waiting for their play time: ~30 per second, so this covers the
/// deepest write-ahead (network speakers, up to 60 s) with room to spare. Frames are small
/// (~200 bytes). Frames whose time has passed are dropped as they come due (`current`), and
/// pause/seek clear the queue (`reset`).
const MAX_QUEUE: usize = 4096;

#[derive(Debug, Clone, Serialize)]
pub struct Frame {
    pub seq: u64,
    pub rate: u32,
    /// Level per band in dBFS (rounded), low to high.
    pub bands: Vec<i16>,
    /// Peak and RMS of the frame in dBFS.
    pub peak_db: f32,
    pub rms_db: f32,
    /// Per channel (left, right, …), over the audio since the previous frame (~33 ms): what
    /// a VU or peak meter follows. dBFS, one decimal.
    pub ch_peak_db: Vec<f32>,
    pub ch_rms_db: Vec<f32>,
    /// The waveform being heard (oscilloscope view): `WAVE_POINTS` samples of about 25 ms,
    /// starting at a rising zero crossing so consecutive frames line up; −127..127 = full scale.
    pub wave: Vec<i8>,
    /// The raw waveform for visualizers that want it (Milkdrop): the newest `PCM_SAMPLES`
    /// samples of the left channel, then of the right (mono is copied), 0..255 with 128 as
    /// silence, like a Web Audio analyser's byte time-domain data. Empty unless a listener
    /// asked for it (`listen_pcm`).
    #[serde(skip)]
    pub pcm: Vec<u8>,
}

pub const WAVE_POINTS: usize = 192;
/// Samples per channel in `Frame::pcm`: what butterchurn reads (its analyser's fftSize, 2 × 512).
pub const PCM_SAMPLES: usize = 1024;

/// The newest `PCM_SAMPLES` stereo samples as bytes: left block, then right block.
fn pcm_bytes(ring: &VecDeque<[f32; 2]>) -> Vec<u8> {
    let byte = |v: f32| (128.0 + v * 127.0).round().clamp(0.0, 255.0) as u8;
    let mut out = vec![128u8; PCM_SAMPLES * 2];
    let skip = PCM_SAMPLES.saturating_sub(ring.len());
    for (i, [l, r]) in ring.iter().rev().take(PCM_SAMPLES).rev().enumerate() {
        out[skip + i] = byte(*l);
        out[PCM_SAMPLES + skip + i] = byte(*r);
    }
    out
}

/// A steady oscilloscope trace: find a rising zero crossing near the start of the newest
/// `span + search` samples and average `span` samples after it down to `WAVE_POINTS`.
fn scope(ring: &VecDeque<f32>, rate: u32) -> Vec<i8> {
    let span = (rate as usize / 40).clamp(WAVE_POINTS, FFT_SIZE * 3 / 4);
    let search = (rate as usize / 100).min(FFT_SIZE - span);
    if ring.len() < span + search {
        return Vec::new();
    }
    let base = ring.len() - span - search;
    let at = |i: usize| ring[base + i];
    // Prefer the crossing with the steepest rise: it tracks the fundamental, not noise.
    let start = (1..search).filter(|&i| at(i - 1) <= 0.0 && at(i) > 0.0).max_by(|&a, &b| (at(a) - at(a - 1)).total_cmp(&(at(b) - at(b - 1)))).unwrap_or(search);
    (0..WAVE_POINTS)
        .map(|p| {
            let (a, b) = (start + p * span / WAVE_POINTS, start + ((p + 1) * span / WAVE_POINTS).max(p * span / WAVE_POINTS + 1));
            let v = (a..b).map(at).sum::<f32>() / (b - a) as f32;
            (v * 127.0).round().clamp(-127.0, 127.0) as i8
        })
        .collect()
}

/// Band edges (Hz) for a sample rate; `BANDS + 1` values.
pub fn band_edges(rate: u32) -> Vec<f64> {
    let top = MAX_HZ.min(rate as f64 / 2.0);
    (0..=BANDS).map(|i| MIN_HZ * (top / MIN_HZ).powf(i as f64 / BANDS as f64)).collect()
}

/// In-place iterative radix-2 FFT (re, im).
fn fft(re: &mut [f64], im: &mut [f64]) {
    let n = re.len();
    let mut j = 0;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j |= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut len = 2;
    while len <= n {
        let ang = -2.0 * std::f64::consts::PI / len as f64;
        let (wr, wi) = (ang.cos(), ang.sin());
        for start in (0..n).step_by(len) {
            let (mut cr, mut ci) = (1.0, 0.0);
            for k in 0..len / 2 {
                let (a, b) = (start + k, start + k + len / 2);
                let (tr, ti) = (re[b] * cr - im[b] * ci, re[b] * ci + im[b] * cr);
                re[b] = re[a] - tr;
                im[b] = im[a] - ti;
                re[a] += tr;
                im[a] += ti;
                let ncr = cr * wr - ci * wi;
                ci = cr * wi + ci * wr;
                cr = ncr;
            }
        }
        len <<= 1;
    }
}

/// At most this many channels get their own levels (more are rare and wouldn't fit a meter).
const MAX_CH: usize = 8;

struct State {
    rate: u32,
    ring: VecDeque<f32>,
    /// The newest stereo samples (left, right) for `Frame::pcm`, kept only while asked for.
    stereo: VecDeque<[f32; 2]>,
    since_hop: usize,
    /// Per-channel peak and sum of squares since the last frame.
    ch_peak: [f32; MAX_CH],
    ch_sum2: [f64; MAX_CH],
    ch_count: usize,
    channels: usize,
    window: Vec<f64>,
    re: Vec<f64>,
    im: Vec<f64>,
}

pub struct ZoneAnalyzer {
    listeners: AtomicUsize,
    /// Listeners that also want the raw waveform (`Frame::pcm`).
    pcm_listeners: AtomicUsize,
    seq: AtomicU64,
    state: Mutex<State>,
    /// (heard-at time, frame) waiting for their moment.
    pending: Mutex<VecDeque<(i64, Arc<Frame>)>>,
    latest: Mutex<Option<Arc<Frame>>>,
}

impl ZoneAnalyzer {
    fn new() -> Self {
        let window = (0..FFT_SIZE).map(|i| 0.5 - 0.5 * (2.0 * std::f64::consts::PI * i as f64 / (FFT_SIZE - 1) as f64).cos()).collect();
        Self {
            listeners: AtomicUsize::new(0),
            pcm_listeners: AtomicUsize::new(0),
            seq: AtomicU64::new(0),
            state: Mutex::new(State {
                rate: 0,
                ring: VecDeque::with_capacity(FFT_SIZE),
                stereo: VecDeque::with_capacity(PCM_SAMPLES),
                since_hop: 0,
                ch_peak: [0.0; MAX_CH],
                ch_sum2: [0.0; MAX_CH],
                ch_count: 0,
                channels: 0,
                window,
                re: vec![0.0; FFT_SIZE],
                im: vec![0.0; FFT_SIZE],
            }),
            pending: Mutex::new(VecDeque::new()),
            latest: Mutex::new(None),
        }
    }

    pub fn active(&self) -> bool {
        self.listeners.load(Ordering::Relaxed) > 0
    }

    /// Feed interleaved source samples that will be heard starting at `play_at`.
    pub fn feed(&self, samples: &[f32], channels: usize, rate: u32, play_at: i64) {
        if channels == 0 || samples.is_empty() {
            return;
        }
        let mut st = self.state.lock();
        if st.rate != rate || st.channels != channels.min(MAX_CH) {
            st.rate = rate;
            st.ring.clear();
            st.stereo.clear();
            st.since_hop = 0;
            st.channels = channels.min(MAX_CH);
            st.ch_peak = [0.0; MAX_CH];
            st.ch_sum2 = [0.0; MAX_CH];
            st.ch_count = 0;
        }
        let hop = (rate as usize / 30).max(256);
        let want_pcm = self.pcm_listeners.load(Ordering::Relaxed) > 0;
        if !want_pcm && !st.stereo.is_empty() {
            st.stereo.clear();
        }
        for (i, frame) in samples.chunks_exact(channels).enumerate() {
            if want_pcm {
                if st.stereo.len() == PCM_SAMPLES {
                    st.stereo.pop_front();
                }
                let l = frame[0];
                st.stereo.push_back([l, if channels > 1 { frame[1] } else { l }]);
            }
            let mono = frame.iter().sum::<f32>() / channels as f32;
            for (c, s) in frame.iter().take(MAX_CH).enumerate() {
                st.ch_peak[c] = st.ch_peak[c].max(s.abs());
                st.ch_sum2[c] += (*s as f64) * (*s as f64);
            }
            st.ch_count += 1;
            if st.ring.len() == FFT_SIZE {
                st.ring.pop_front();
            }
            st.ring.push_back(mono);
            st.since_hop += 1;
            if st.since_hop >= hop && st.ring.len() == FFT_SIZE {
                st.since_hop = 0;
                let heard_at = play_at + clock::frames_to_ns(i as u64 + 1, rate);
                let frame = self.analyze(&mut st, want_pcm);
                let mut p = self.pending.lock();
                p.push_back((heard_at, Arc::new(frame)));
                while p.len() > MAX_QUEUE {
                    p.pop_front();
                }
            }
        }
    }

    fn analyze(&self, st: &mut State, want_pcm: bool) -> Frame {
        let pcm = if want_pcm { pcm_bytes(&st.stereo) } else { Vec::new() };
        let db1 = |x: f64| ((20.0 * x.max(1e-9).log10()).max(FLOOR_DB) * 10.0).round() as f32 / 10.0;
        let n = st.ch_count.max(1) as f64;
        let ch_peak_db: Vec<f32> = (0..st.channels).map(|c| db1(st.ch_peak[c] as f64)).collect();
        let ch_rms_db: Vec<f32> = (0..st.channels).map(|c| db1((st.ch_sum2[c] / n).sqrt())).collect();
        st.ch_peak = [0.0; MAX_CH];
        st.ch_sum2 = [0.0; MAX_CH];
        st.ch_count = 0;
        let State { rate, ring, window, re, im, .. } = st;
        let rate = *rate;
        let wave = scope(ring, rate);
        let (mut peak, mut sum2) = (0f32, 0f64);
        for (i, s) in ring.iter().enumerate() {
            peak = peak.max(s.abs());
            sum2 += (*s as f64).powi(2);
            re[i] = *s as f64 * window[i];
            im[i] = 0.0;
        }
        fft(re, im);
        // Amplitude normalised so a full-scale sine reads 0 dBFS (Hann coherent gain 0.5).
        let norm = 2.0 / (FFT_SIZE as f64 * 0.5);
        let bin_hz = rate as f64 / FFT_SIZE as f64;
        let mag = |k: usize| (re[k] * re[k] + im[k] * im[k]).sqrt() * norm;
        let edges = band_edges(rate);
        let bands = edges
            .windows(2)
            .map(|e| {
                let (lo, hi) = (e[0] / bin_hz, e[1] / bin_hz);
                let (a, b) = (lo.floor() as usize, (hi.ceil() as usize).min(FFT_SIZE / 2 - 1));
                // Narrow bass bands fall between bins: interpolate at the centre instead.
                let m = if b <= a + 1 {
                    let c = ((lo + hi) / 2.0).min((FFT_SIZE / 2 - 2) as f64);
                    let k = c.floor() as usize;
                    let f = c - k as f64;
                    mag(k) * (1.0 - f) + mag(k + 1) * f
                } else {
                    (a..=b).map(mag).fold(0.0, f64::max)
                };
                (20.0 * m.max(1e-9).log10()).max(FLOOR_DB).round() as i16
            })
            .collect();
        let db = |x: f64| (20.0 * x.max(1e-9).log10()).max(FLOOR_DB) as f32;
        Frame {
            seq: self.seq.fetch_add(1, Ordering::Relaxed) + 1,
            rate,
            bands,
            peak_db: db(peak as f64),
            rms_db: db((sum2 / FFT_SIZE as f64).sqrt()),
            ch_peak_db,
            ch_rms_db,
            wave,
            pcm,
        }
    }

    /// The newest frame whose audio is being heard now.
    pub fn current(&self) -> Option<Arc<Frame>> {
        let now = clock::now_ns();
        let mut p = self.pending.lock();
        let mut latest = self.latest.lock();
        while p.front().is_some_and(|(t, _)| *t <= now) {
            *latest = p.pop_front().map(|(_, f)| f);
        }
        latest.clone()
    }

    /// Stop/seek/pause: forget queued frames so the display doesn't run on.
    pub fn reset(&self) {
        self.pending.lock().clear();
        *self.latest.lock() = None;
        let mut st = self.state.lock();
        st.ring.clear();
        st.stereo.clear();
        st.since_hop = 0;
    }
}

/// Keeps the analyzer running while held (one per watching client).
pub struct Listener(Arc<ZoneAnalyzer>, bool);

impl Listener {
    pub fn analyzer(&self) -> &ZoneAnalyzer {
        &self.0
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        self.0.listeners.fetch_sub(1, Ordering::Relaxed);
        if self.1 {
            self.0.pcm_listeners.fetch_sub(1, Ordering::Relaxed);
        }
    }
}

fn registry() -> &'static Mutex<HashMap<String, Arc<ZoneAnalyzer>>> {
    static R: OnceLock<Mutex<HashMap<String, Arc<ZoneAnalyzer>>>> = OnceLock::new();
    R.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Analyzer for a zone (created on first use).
pub fn for_zone(zone_id: &str) -> Arc<ZoneAnalyzer> {
    registry().lock().entry(zone_id.to_string()).or_insert_with(|| Arc::new(ZoneAnalyzer::new())).clone()
}

pub fn listen(zone_id: &str) -> Listener {
    let a = for_zone(zone_id);
    a.listeners.fetch_add(1, Ordering::Relaxed);
    Listener(a, false)
}

/// Like [`listen`], and the frames carry the raw waveform (`Frame::pcm`) while held.
pub fn listen_pcm(zone_id: &str) -> Listener {
    let a = for_zone(zone_id);
    a.listeners.fetch_add(1, Ordering::Relaxed);
    a.pcm_listeners.fetch_add(1, Ordering::Relaxed);
    Listener(a, true)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pcm_frames_only_when_asked_left_then_right() {
        let a = Arc::new(ZoneAnalyzer::new());
        let rate = 48_000u32;
        // left: a 1 kHz sine at half scale; right: silent
        let samples: Vec<f32> = (0..rate as usize / 2)
            .flat_map(|i| [(0.5 * (2.0 * std::f64::consts::PI * 1000.0 * i as f64 / rate as f64).sin()) as f32, 0.0])
            .collect();
        let past = clock::now_ns() - 10_000_000_000;
        a.feed(&samples, 2, rate, past);
        assert!(a.current().expect("frame").pcm.is_empty(), "no pcm without a pcm listener");

        a.pcm_listeners.fetch_add(1, Ordering::Relaxed);
        a.feed(&samples, 2, rate, past);
        let f = a.current().expect("frame");
        assert_eq!(f.pcm.len(), 2 * PCM_SAMPLES);
        let (l, r) = f.pcm.split_at(PCM_SAMPLES);
        let (lo, hi) = (*l.iter().min().unwrap(), *l.iter().max().unwrap());
        assert!((60..=68).contains(&lo) && (188..=196).contains(&hi), "left swings ±0.5: {lo}..{hi}");
        assert!(r.iter().all(|&b| b == 128), "right is silent");
        // the newest samples: the last byte is the last left sample of the frame's window
        assert!(l.windows(2).any(|w| w[0] < 128 && w[1] >= 128), "a rising crossing inside 1024 samples of 1 kHz");

        // mono is copied to both blocks
        let mono: Vec<f32> = samples.iter().step_by(2).copied().collect();
        a.reset();
        a.feed(&mono, 1, rate, past);
        let f = a.current().expect("frame");
        assert_eq!(&f.pcm[..PCM_SAMPLES], &f.pcm[PCM_SAMPLES..]);

        // the last pcm listener gone: frames are small again
        a.pcm_listeners.fetch_sub(1, Ordering::Relaxed);
        a.reset();
        a.feed(&samples, 2, rate, past);
        assert!(a.current().expect("frame").pcm.is_empty());
    }

    #[test]
    fn sine_shows_up_in_its_band_at_the_right_level() {
        let a = ZoneAnalyzer::new();
        let rate = 48_000u32;
        let f0 = 1000.0;
        let samples: Vec<f32> = (0..rate as usize).flat_map(|i| {
            let v = (0.5 * (2.0 * std::f64::consts::PI * f0 * i as f64 / rate as f64).sin()) as f32;
            [v, v]
        }).collect();
        a.feed(&samples, 2, rate, clock::now_ns() - 10_000_000_000); // already heard
        let fr = a.current().expect("frame due");
        let edges = band_edges(rate);
        let band = edges.windows(2).position(|e| e[0] <= f0 && f0 < e[1]).unwrap();
        let (max_i, max_v) = fr.bands.iter().enumerate().max_by_key(|(_, v)| **v).unwrap();
        assert_eq!(max_i, band, "loudest band holds the sine");
        assert!((*max_v as f64 - 20.0 * 0.5f64.log10()).abs() <= 1.5, "level {max_v} dBFS");
        assert!(fr.bands[0] < -60 && fr.bands[BANDS - 1] < -60);
        assert!((fr.peak_db - -6.02).abs() < 0.2);
        // the scope starts on a rising zero crossing and shows the sine at half scale
        assert_eq!(fr.wave.len(), WAVE_POINTS);
        assert!((0..=35).contains(&fr.wave[0]) && fr.wave[1] > fr.wave[0], "{:?}", &fr.wave[..4]);
        let top = *fr.wave.iter().max().unwrap();
        assert!((55..=64).contains(&top), "amplitude {top}");
    }

    #[test]
    fn levels_per_channel() {
        // a tone on the left only, at half scale: the left meter reads it, the right is silent
        let a = ZoneAnalyzer::new();
        let rate = 48_000u32;
        let samples: Vec<f32> = (0..rate as usize).flat_map(|i| {
            let v = (0.5 * (2.0 * std::f64::consts::PI * 440.0 * i as f64 / rate as f64).sin()) as f32;
            [v, 0.0]
        }).collect();
        a.feed(&samples, 2, rate, clock::now_ns() - 10_000_000_000);
        let fr = a.current().expect("frame due");
        assert_eq!((fr.ch_peak_db.len(), fr.ch_rms_db.len()), (2, 2));
        assert!((fr.ch_peak_db[0] - -6.0).abs() < 0.2, "left peak {}", fr.ch_peak_db[0]);
        assert!((fr.ch_rms_db[0] - -9.0).abs() < 0.3, "left RMS {} (a sine's RMS is 3 dB under its peak)", fr.ch_rms_db[0]);
        assert_eq!((fr.ch_peak_db[1], fr.ch_rms_db[1]), (FLOOR_DB as f32, FLOOR_DB as f32), "right silent");
        // mono sources have one level
        let m = ZoneAnalyzer::new();
        m.feed(&vec![0.25f32; 48_000], 1, rate, clock::now_ns() - 10_000_000_000);
        let fr = m.current().expect("frame due");
        assert_eq!(fr.ch_rms_db.len(), 1);
        assert!((fr.ch_rms_db[0] - -12.0).abs() < 0.1, "{}", fr.ch_rms_db[0]);
    }

    #[test]
    fn frames_wait_for_their_time() {
        let a = ZoneAnalyzer::new();
        let later = clock::now_ns() + 10_000_000_000;
        a.feed(&vec![0.1f32; 48_000], 1, 48_000, later);
        assert!(a.current().is_none(), "audio not heard yet");
        a.reset();
        assert!(a.pending.lock().is_empty());
    }
}
