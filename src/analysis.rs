//! Audio analysis of library tracks: a waveform for the seek bar and loudness measurements.
//!
//! * Waveform: 1000 points, each with a peak level (−30…0 dBFS → 0…255) and a brightness
//!   value (share of the energy above ~4 kHz, −40…0 dB → 0…255). Stored as 2001 bytes:
//!   version byte, 1000 peak bytes, 1000 brightness bytes.
//! * Loudness per ITU-R BS.1770-4 / EBU R128: K-weighting, 400 ms blocks with 75 % overlap,
//!   absolute gate −70 LUFS, relative gate −10 LU → integrated loudness (LUFS). Loudness
//!   range per EBU Tech 3342 (3 s short-term windows, −20 LU relative gate, 10th–95th
//!   percentile). Sample peak and true peak (4× oversampling, windowed-sinc interpolation).
//! * Leading/trailing silence: first/last frame above −60 dBFS.
//! * Sound features (version 3): tempo, energy, danceability, brightness, key, acousticness
//!   (`crate::features`), from the mono mix.
//!
//! The analyzer is streaming (`push` decoded chunks, then `finish`), so it never holds a whole
//! track in memory beyond small per-block summaries.

use std::path::Path;

use anyhow::Result;
use serde::Serialize;

/// The analysis version: tracks analysed with an older one are analysed again in the
/// background. 2: waveform loudness (RMS) per point; 3: sound features.
pub const VERSION: u8 = 3;
/// The waveform blob's own format version (its first byte): 2 = loudness (RMS) per point
/// instead of the peak, which sits near 0 dBFS in most modern masters.
pub const WAVEFORM_VERSION: u8 = 2;
pub const POINTS: usize = 1000;
const SILENCE: f32 = 0.001; // −60 dBFS

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Analysis {
    /// Version byte + 1000 peak bytes + 1000 brightness bytes.
    #[serde(skip)]
    pub waveform: Vec<u8>,
    /// Integrated loudness (LUFS); `None` for silence.
    pub lufs: Option<f64>,
    /// Loudness range (LU).
    pub lra: Option<f64>,
    /// Sample peak (linear, 1.0 = full scale).
    pub peak: f64,
    /// True (inter-sample) peak, linear.
    pub true_peak: f64,
    pub silence_start_ms: i64,
    pub silence_end_ms: i64,
    pub duration_ms: i64,
    /// Tempo, energy, key …; `None` for very short or silent tracks.
    pub features: Option<crate::features::Features>,
}

/// Biquad (direct form I) used for the K-weighting stages.
#[derive(Clone, Copy, Default)]
struct Biquad {
    b: [f64; 3],
    a: [f64; 2],
    x: [f64; 2],
    y: [f64; 2],
}

impl Biquad {
    fn run(&mut self, v: f64) -> f64 {
        let y = self.b[0] * v + self.b[1] * self.x[0] + self.b[2] * self.x[1] - self.a[0] * self.y[0] - self.a[1] * self.y[1];
        self.x = [v, self.x[0]];
        self.y = [y, self.y[0]];
        y
    }
}

/// The two K-weighting filters for a sample rate (BS.1770 stage 1 "shelf" and stage 2 "RLB"
/// high-pass), derived from their analogue prototypes so any rate works.
fn k_weighting(rate: u32) -> (Biquad, Biquad) {
    let fs = rate as f64;
    // Stage 1: high shelf, +4 dB above ~1.5 kHz.
    let (f0, g, q) = (1681.974450955533, 3.999843853973347, 0.7071752369554196);
    let k = (std::f64::consts::PI * f0 / fs).tan();
    let vh = 10f64.powf(g / 20.0);
    let vb = vh.powf(0.4996667741545416);
    let a0 = 1.0 + k / q + k * k;
    let shelf =
        Biquad { b: [(vh + vb * k / q + k * k) / a0, 2.0 * (k * k - vh) / a0, (vh - vb * k / q + k * k) / a0], a: [2.0 * (k * k - 1.0) / a0, (1.0 - k / q + k * k) / a0], ..Default::default() };
    // Stage 2: high-pass at ~38 Hz.
    let (f0, q) = (38.13547087602444, 0.5003270373238773);
    let k = (std::f64::consts::PI * f0 / fs).tan();
    let a0 = 1.0 + k / q + k * k;
    let hp = Biquad { b: [1.0, -2.0, 1.0], a: [2.0 * (k * k - 1.0) / a0, (1.0 - k / q + k * k) / a0], ..Default::default() };
    (shelf, hp)
}

/// Channel weight for loudness (BS.1770: surround channels 1.41, LFE excluded). Hearth's
/// files are mostly stereo; for 5.1 the usual order L R C LFE Ls Rs is assumed.
fn channel_weight(ch: usize, channels: usize) -> f64 {
    if channels >= 6 {
        match ch {
            3 => 0.0,
            4 | 5 => 1.41,
            _ => 1.0,
        }
    } else {
        1.0
    }
}

/// 4× true-peak interpolator: 3 interpolated phases between samples (16-tap windowed sinc).
struct TruePeak {
    taps: [[f32; 16]; 3],
    hist: Vec<[f32; 16]>,
    max: f32,
}

impl TruePeak {
    fn new(channels: usize) -> Self {
        let mut taps = [[0f32; 16]; 3];
        for (p, row) in taps.iter_mut().enumerate() {
            let frac = (p + 1) as f64 / 4.0;
            for (i, t) in row.iter_mut().enumerate() {
                // Sample positions −7..=8 around the interpolated point.
                let x = i as f64 - 7.0 - frac;
                let sinc = if x.abs() < 1e-9 { 1.0 } else { (std::f64::consts::PI * x).sin() / (std::f64::consts::PI * x) };
                let w = 0.5 + 0.5 * (std::f64::consts::PI * x / 8.5).cos(); // Hann over ±8.5
                *t = (sinc * w) as f32;
            }
        }
        Self { taps, hist: vec![[0.0; 16]; channels], max: 0.0 }
    }

    fn push(&mut self, ch: usize, v: f32) {
        let h = &mut self.hist[ch];
        h.copy_within(1.., 0);
        h[15] = v;
        self.max = self.max.max(v.abs());
        // Only worth interpolating near loud samples.
        if h[7].abs().max(h[8].abs()) * 1.5 < self.max {
            return;
        }
        for row in &self.taps {
            let s: f32 = row.iter().zip(h.iter()).map(|(a, b)| a * b).sum();
            self.max = self.max.max(s.abs());
        }
    }
}

pub struct Analyzer {
    rate: u32,
    channels: usize,
    filters: Vec<(Biquad, Biquad)>,
    // Loudness: sums of weighted mean squares per 100 ms sub-block.
    sub_len: usize,
    sub_pos: usize,
    sub_acc: f64,
    subs: Vec<f64>,
    // Waveform: per block (~23 ms) peak, total and high-band energy.
    wf_len: usize,
    wf_pos: usize,
    wf_peak: f32,
    wf_all: f64,
    wf_high: f64,
    wf: Vec<(f32, f64, f64)>,
    hp_prev_in: f32,
    hp_prev_out: f32,
    hp_a: f32,
    peak: f32,
    true_peak: TruePeak,
    frames: u64,
    first_loud: Option<u64>,
    last_loud: Option<u64>,
    features: crate::features::FeatureExtractor,
}

impl Analyzer {
    pub fn new(rate: u32, channels: usize) -> Self {
        let channels = channels.max(1);
        let (s, h) = k_weighting(rate);
        // One-pole high-pass at ~4 kHz for the brightness measure.
        let rc = 1.0 / (2.0 * std::f32::consts::PI * 4000.0);
        let dt = 1.0 / rate as f32;
        Self {
            rate,
            channels,
            filters: vec![(s, h); channels],
            sub_len: (rate as usize / 10).max(1),
            sub_pos: 0,
            sub_acc: 0.0,
            subs: Vec::new(),
            wf_len: (rate as usize / 43).max(1),
            wf_pos: 0,
            wf_peak: 0.0,
            wf_all: 0.0,
            wf_high: 0.0,
            wf: Vec::new(),
            hp_prev_in: 0.0,
            hp_prev_out: 0.0,
            hp_a: rc / (rc + dt),
            peak: 0.0,
            true_peak: TruePeak::new(channels),
            frames: 0,
            first_loud: None,
            last_loud: None,
            features: crate::features::FeatureExtractor::new(rate),
        }
    }

    /// Feed interleaved samples.
    pub fn push(&mut self, samples: &[f32]) {
        let ch = self.channels;
        for frame in samples.chunks_exact(ch) {
            let mut ms = 0.0;
            let mut fpeak = 0f32;
            let mut mono = 0f32;
            for (c, &v) in frame.iter().enumerate() {
                let (s, h) = &mut self.filters[c];
                let k = h.run(s.run(v as f64));
                ms += channel_weight(c, ch) * k * k;
                fpeak = fpeak.max(v.abs());
                mono += v;
                self.true_peak.push(c, v);
            }
            mono /= ch as f32;
            self.features.push(mono);
            self.peak = self.peak.max(fpeak);
            if fpeak > SILENCE {
                self.first_loud.get_or_insert(self.frames);
                self.last_loud = Some(self.frames);
            }
            // loudness sub-blocks
            self.sub_acc += ms;
            self.sub_pos += 1;
            if self.sub_pos == self.sub_len {
                self.subs.push(self.sub_acc / self.sub_len as f64);
                self.sub_acc = 0.0;
                self.sub_pos = 0;
            }
            // waveform blocks
            let hp = self.hp_a * (self.hp_prev_out + mono - self.hp_prev_in);
            self.hp_prev_in = mono;
            self.hp_prev_out = hp;
            self.wf_peak = self.wf_peak.max(fpeak);
            self.wf_all += (mono * mono) as f64;
            self.wf_high += (hp * hp) as f64;
            self.wf_pos += 1;
            if self.wf_pos == self.wf_len {
                self.wf.push((self.wf_peak, self.wf_all, self.wf_high));
                self.wf_peak = 0.0;
                self.wf_all = 0.0;
                self.wf_high = 0.0;
                self.wf_pos = 0;
            }
            self.frames += 1;
        }
    }

    pub fn finish(mut self) -> Analysis {
        if self.wf_pos > 0 {
            self.wf.push((self.wf_peak, self.wf_all, self.wf_high));
        }
        let to_lufs = |ms: f64| -0.691 + 10.0 * ms.log10();
        // 400 ms blocks = 4 consecutive 100 ms sub-blocks (75 % overlap).
        let blocks: Vec<f64> = self.subs.windows(4).map(|w| w.iter().sum::<f64>() / 4.0).collect();
        let gated = |blocks: &[f64], rel_lu: f64| -> Vec<f64> {
            let abs: Vec<f64> = blocks.iter().copied().filter(|&b| b > 0.0 && to_lufs(b) > -70.0).collect();
            if abs.is_empty() {
                return abs;
            }
            let rel = to_lufs(abs.iter().sum::<f64>() / abs.len() as f64) + rel_lu;
            abs.into_iter().filter(|&b| to_lufs(b) > rel).collect()
        };
        let g = gated(&blocks, -10.0);
        let lufs = (!g.is_empty()).then(|| to_lufs(g.iter().sum::<f64>() / g.len() as f64));
        // Loudness range: 3 s windows every 1 s, −20 LU relative gate.
        let short: Vec<f64> = self.subs.windows(30).step_by(10).map(|w| w.iter().sum::<f64>() / 30.0).collect();
        let mut st: Vec<f64> = gated(&short, -20.0).into_iter().map(to_lufs).collect();
        let lra = (st.len() >= 2).then(|| {
            st.sort_by(f64::total_cmp);
            let pct = |p: f64| st[((st.len() - 1) as f64 * p).round() as usize];
            pct(0.95) - pct(0.10)
        });
        let waveform = waveform_bytes(&self.wf, self.wf_len);
        let rate = self.rate;
        let ms = |f: u64| (f as f64 * 1000.0 / rate as f64).round() as i64;
        let features = self.features.finish();
        Analysis {
            waveform,
            lufs,
            lra,
            peak: self.peak as f64,
            true_peak: self.true_peak.max.max(self.peak) as f64,
            silence_start_ms: self.first_loud.map_or(0, ms),
            silence_end_ms: self.last_loud.map_or(0, |f| ms(f + 1)),
            duration_ms: ms(self.frames),
            features,
        }
    }
}

/// Group per-block summaries into 1000 points and scale to bytes: `[version][level × 1000]
/// [brightness × 1000]`. The level is the RMS over the point in dBFS, 0..255 for −60..0 dB
/// (clients scale it per track for contrast); brightness is the share of energy above ~4 kHz.
fn waveform_bytes(blocks: &[(f32, f64, f64)], block_len: usize) -> Vec<u8> {
    let mut out = vec![0u8; 1 + 2 * POINTS];
    out[0] = WAVEFORM_VERSION;
    if blocks.is_empty() {
        return out;
    }
    for i in 0..POINTS {
        let a = i * blocks.len() / POINTS;
        let b = (((i + 1) * blocks.len()) / POINTS).max(a + 1).min(blocks.len());
        let (mut peak, mut all, mut high) = (0f32, 0f64, 0f64);
        for &(p, e, h) in &blocks[a..b] {
            peak = peak.max(p);
            all += e;
            high += h;
        }
        let rms = (all / ((b - a) * block_len.max(1)) as f64).sqrt();
        let db = 20.0 * rms.max(1e-6).log10();
        out[1 + i] = if peak < SILENCE { 0 } else { (((db + 60.0) / 60.0).clamp(0.0, 1.0) * 255.0).round().max(1.0) as u8 };
        let bright = if all > 1e-12 { 10.0 * (high / all).max(1e-6).log10() } else { -40.0 };
        out[1 + POINTS + i] = if peak < SILENCE { 0 } else { (((bright + 40.0) / 40.0).clamp(0.0, 1.0) * 255.0).round() as u8 };
    }
    out
}

/// Decode and analyse a file.
pub fn analyze_file(path: &Path) -> Result<Analysis> {
    let mut dec = crate::audio::Decoder::open(path)?;
    let mut an: Option<Analyzer> = None;
    while let Some(chunk) = dec.next_chunk()? {
        let a = an.get_or_insert_with(|| Analyzer::new(chunk.format.rate, chunk.format.channels as usize));
        a.push(chunk.samples);
    }
    Ok(an.map(Analyzer::finish).unwrap_or(Analysis {
        waveform: waveform_bytes(&[], 1),
        lufs: None,
        lra: None,
        peak: 0.0,
        true_peak: 0.0,
        silence_start_ms: 0,
        silence_end_ms: 0,
        duration_ms: 0,
        features: None,
    }))
}

/// Background worker: analyses tracks without a current analysis, one at a time, paced.
pub fn start(lib: std::sync::Arc<crate::library::Library>, events: crate::events::EventTx) {
    std::thread::Builder::new()
        .name("analysis".into())
        .spawn(move || {
            // Let the startup scan and lookups go first (tests: HEARTH_ANALYSIS_IDLE_SECS).
            let first = std::env::var("HEARTH_ANALYSIS_IDLE_SECS").ok().and_then(|v| v.parse().ok()).unwrap_or(10u64).min(10);
            std::thread::sleep(std::time::Duration::from_secs(first));
            let mut announced = false;
            // moods are relative to the library: refresh them for what's already analysed
            if let Err(e) = lib.recompute_moods() {
                tracing::warn!("moods: {e:#}");
            }
            // On small machines (a Pi) analysis takes at most about half of one core.
            let small = std::thread::available_parallelism().map_or(true, |n| n.get() <= 4);
            loop {
                let tasks = lib.tracks_needing_analysis(20).unwrap_or_default();
                if tasks.is_empty() {
                    if announced {
                        tracing::info!("audio analysis: library complete");
                        announced = false;
                    }
                    // (tests shorten the idle wait with HEARTH_ANALYSIS_IDLE_SECS)
                    let idle = std::env::var("HEARTH_ANALYSIS_IDLE_SECS").ok().and_then(|v| v.parse().ok()).unwrap_or(60);
                    std::thread::sleep(std::time::Duration::from_secs(idle));
                    continue;
                }
                if !announced {
                    if let Ok(p) = lib.analysis_progress() {
                        tracing::info!("audio analysis: {} of {} tracks to go", p.total - p.analysed, p.total);
                    }
                    announced = true;
                }
                for t in tasks {
                    let started = std::time::Instant::now();
                    let result = analyze_file(&t.path);
                    if let Err(e) = &result {
                        tracing::debug!("analysis of {} failed: {e:#}", t.path.display());
                    }
                    match lib.store_analysis(&t, &result) {
                        Ok(()) => {
                            let _ = events.send(crate::events::Event::AnalysisUpdated { track_id: t.track_id });
                        }
                        Err(e) => tracing::warn!("storing analysis failed: {e:#}"),
                    }
                    // Stay in the background: playback and the UI come first.
                    let pause = if small { started.elapsed().max(std::time::Duration::from_millis(30)) } else { std::time::Duration::from_millis(30) };
                    std::thread::sleep(pause);
                }
                if let Err(e) = lib.recompute_moods() {
                    tracing::warn!("moods: {e:#}");
                }
            }
        })
        .expect("spawn analysis thread");
}

/// ReplayGain 2.0 reference loudness: measured gains bring tracks to −18 LUFS.
pub const RG_TARGET_LUFS: f64 = -18.0;

/// Loudness of several tracks played together (album gain), from their integrated loudness
/// and duration: an energy average. (Exact gating over the joined audio would need the block
/// data of all tracks; this is within a fraction of a dB for normal albums.)
pub fn combined_lufs(tracks: &[(f64, i64)]) -> Option<f64> {
    let total: f64 = tracks.iter().map(|(_, d)| *d as f64).sum();
    if total <= 0.0 {
        return None;
    }
    let energy: f64 = tracks.iter().map(|(l, d)| 10f64.powf(l / 10.0) * *d as f64).sum::<f64>() / total;
    Some(10.0 * energy.log10())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(rate: u32, freq: f64, amp: f64, secs: f64, channels: usize, phase: f64) -> Vec<f32> {
        let n = (rate as f64 * secs) as usize;
        let mut v = Vec::with_capacity(n * channels);
        for i in 0..n {
            let s = (amp * (2.0 * std::f64::consts::PI * freq * i as f64 / rate as f64 + phase).sin()) as f32;
            for _ in 0..channels {
                v.push(s);
            }
        }
        v
    }

    #[test]
    fn ebu_reference_sine_is_minus_23_lufs() {
        // EBU Tech 3341 case 1: stereo 1 kHz sine at −23 dBFS → −23.0 LUFS (±0.1).
        for rate in [44_100, 48_000, 96_000] {
            let mut a = Analyzer::new(rate, 2);
            a.push(&sine(rate, 1000.0, 10f64.powf(-23.0 / 20.0), 20.0, 2, 0.0));
            let r = a.finish();
            let l = r.lufs.unwrap();
            assert!((l - -23.0).abs() < 0.1, "{rate} Hz: {l:.2} LUFS");
            assert!(r.lra.unwrap() < 0.5, "steady tone has no range: {:?}", r.lra);
        }
    }

    #[test]
    fn gating_ignores_silence() {
        // 10 s of tone with 10 s of near-silence: the gate keeps only the tone.
        let rate = 48_000;
        let mut v = sine(rate, 1000.0, 10f64.powf(-23.0 / 20.0), 10.0, 2, 0.0);
        v.extend(vec![0.0f32; rate as usize * 2 * 10]);
        let mut a = Analyzer::new(rate, 2);
        a.push(&v);
        let r = a.finish();
        assert!((r.lufs.unwrap() - -23.0).abs() < 0.2, "{:?}", r.lufs);
        assert_eq!(r.silence_start_ms, 0);
        assert!((r.silence_end_ms - 10_000).abs() < 5, "{}", r.silence_end_ms);
    }

    #[test]
    fn loudness_range_of_two_levels() {
        // 20 s at −30 dBFS then 20 s at −20 dBFS: LRA ≈ 10 LU.
        let rate = 48_000;
        let mut v = sine(rate, 1000.0, 10f64.powf(-30.0 / 20.0), 20.0, 2, 0.0);
        v.extend(sine(rate, 1000.0, 10f64.powf(-20.0 / 20.0), 20.0, 2, 0.0));
        let mut a = Analyzer::new(rate, 2);
        a.push(&v);
        let lra = a.finish().lra.unwrap();
        assert!((lra - 10.0).abs() < 1.0, "{lra:.2} LU");
    }

    #[test]
    fn true_peak_finds_inter_sample_peaks() {
        // fs/4 sine with 45° phase: samples sit at ±0.707·A, the waveform reaches A.
        let rate = 48_000;
        let mut a = Analyzer::new(rate, 1);
        a.push(&sine(rate, rate as f64 / 4.0, 0.9, 1.0, 1, std::f64::consts::FRAC_PI_4));
        let r = a.finish();
        assert!((r.peak - 0.9 * 0.7071).abs() < 0.01, "sample peak {}", r.peak);
        assert!((r.true_peak - 0.9).abs() < 0.03, "true peak {}", r.true_peak);
    }

    #[test]
    fn waveform_shape() {
        let rate = 44_100;
        // Quiet first half (−24 dBFS, 500 Hz), loud and bright second half (−3 dBFS, 8 kHz).
        let mut v = sine(rate, 500.0, 10f64.powf(-24.0 / 20.0), 5.0, 2, 0.0);
        v.extend(sine(rate, 8000.0, 10f64.powf(-3.0 / 20.0), 5.0, 2, 0.0));
        let mut a = Analyzer::new(rate, 2);
        a.push(&v);
        let w = a.finish().waveform;
        assert_eq!((w.len(), w[0]), (2001, WAVEFORM_VERSION));
        let (peak, bright) = (&w[1..1001], &w[1001..]);
        // A sine's RMS is 3 dB below its peak: (60−27)/60·255 = 140, (60−6)/60·255 = 230.
        assert!((peak[250] as i32 - 140).abs() <= 3, "−24 dB peak → {}", peak[250]);
        assert!((peak[750] as i32 - 230).abs() <= 3, "−3 dB peak → {}", peak[750]);
        assert!(bright[750] > bright[250] + 80, "8 kHz brighter than 500 Hz: {} vs {}", bright[750], bright[250]);
    }

    /// `HEARTH_ANALYSIS_BENCH=a.flac,b.flac cargo test --release analysis::tests::bench -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn bench() {
        for p in std::env::var("HEARTH_ANALYSIS_BENCH").unwrap_or_default().split(',').filter(|p| !p.is_empty()) {
            let t = std::time::Instant::now();
            let r = analyze_file(std::path::Path::new(p)).unwrap();
            if let Some(f) = &r.features {
                println!(
                    "  features: {:?} BPM ({:.2}), key {:?} ({:.2}), energy {:.2}, dance {:.2}, bright {:.2}, acoustic {:.2}",
                    f.bpm, f.bpm_confidence, f.key_name, f.key_confidence, f.energy, f.danceability, f.brightness, f.acousticness
                );
            }
            println!(
                "{:.2}s for {:.0}s audio: {:.1} LUFS, LRA {:.1}, peak {:.3}, true peak {:.3}, silence {}..{} ms | {}",
                t.elapsed().as_secs_f64(),
                r.duration_ms as f64 / 1000.0,
                r.lufs.unwrap_or(f64::NAN),
                r.lra.unwrap_or(f64::NAN),
                r.peak,
                r.true_peak,
                r.silence_start_ms,
                r.silence_end_ms,
                p.rsplit('/').next().unwrap_or(p)
            );
        }
    }

    #[test]
    fn album_loudness() {
        let l = combined_lufs(&[(-20.0, 1000), (-10.0, 1000)]).unwrap();
        assert!((l - -12.6).abs() < 0.1, "{l}");
        assert_eq!(combined_lufs(&[]), None);
    }
}
