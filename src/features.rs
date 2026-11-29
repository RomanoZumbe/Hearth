//! Sound features of a track, computed from the decoded audio by the background analysis
//! (`crate::analysis`, version 3): tempo, energy, danceability, brightness, key and an
//! acousticness hint. Written from scratch (no Essentia, no aubio); the key profiles are the
//! published Krumhansl–Kessler probe-tone ratings.
//!
//! How it works, in short:
//! * The mono mix is low-passed and decimated to about 11 kHz (enough for onsets and pitch).
//! * Every 128 samples (~86 frames/s) a 1024-point spectrum gives the **onset strength**
//!   (spectral flux on a log-compressed spectrum), the high-band share and the flatness.
//! * Every 8th frame a 4096-point spectrum (2.7 Hz resolution) adds to a **chroma** profile
//!   (energy per pitch class, 100 Hz–2 kHz).
//! * **Tempo:** the onset envelope's autocorrelation, scored by a comb over the first beat
//!   multiples, minus evidence for a beat at half the period (which would mean the tempo is
//!   twice as fast), with a broad prior around 120 BPM; 60–200 BPM, refined by interpolation.
//! * **Key:** the chroma profile correlated with the 24 rotated major/minor profiles.
//! * **Energy, danceability, brightness, acousticness:** combinations of level-independent
//!   measures (log-spectral flux, transient density, high-band share, flatness, beat strength,
//!   tempo), so a loud master and a quiet one of the same music score alike.
//!
//! Streaming like the rest of the analysis: only the onset envelope (one float per frame,
//! ~20 000 for a four-minute track) and running sums are kept.

use serde::Serialize;

/// Decimated rate the features work at (approximately; the factor is an integer).
const TARGET_RATE: f64 = 11_025.0;
const FRAME: usize = 1024;
const HOP: usize = 128;
const CHROMA_FRAME: usize = 4096;
/// A chroma spectrum every this many frames (~93 ms).
const CHROMA_EVERY: usize = 8;
/// Log compression of magnitudes for the onset strength (large, so log differences are close
/// to log ratios: level-independent).
const COMPRESS: f64 = 1.0e5;
const MIN_BPM: f64 = 60.0;
const MAX_BPM: f64 = 200.0;
/// Below this frame RMS a frame counts as silent (−60 dBFS).
const SILENT_RMS: f64 = 0.001;

/// Krumhansl–Kessler key profiles (probe-tone ratings), C first.
const MAJOR: [f64; 12] = [6.35, 2.23, 3.48, 2.33, 4.38, 4.09, 2.52, 5.19, 2.39, 3.66, 2.29, 2.88];
const MINOR: [f64; 12] = [6.33, 2.68, 3.52, 5.38, 2.60, 3.53, 2.54, 4.75, 3.98, 2.69, 3.34, 3.17];
const NAMES: [&str; 12] = ["C", "C#", "D", "Eb", "E", "F", "F#", "G", "Ab", "A", "Bb", "B"];
/// Camelot wheel number per tonic (C first) for major keys (…B) and minor keys (…A).
const CAMELOT_MAJOR: [u8; 12] = [8, 3, 10, 5, 12, 7, 2, 9, 4, 11, 6, 1];
const CAMELOT_MINOR: [u8; 12] = [5, 12, 7, 2, 9, 4, 11, 6, 1, 8, 3, 10];

/// A musical key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Key {
    /// Pitch class of the tonic, 0 = C.
    pub tonic: u8,
    pub minor: bool,
}

impl Key {
    /// "A minor", "Eb major".
    pub fn name(&self) -> String {
        format!("{} {}", NAMES[self.tonic as usize % 12], if self.minor { "minor" } else { "major" })
    }

    /// The Camelot code: "8A" (A minor), "8B" (C major).
    pub fn camelot(&self) -> String {
        let t = self.tonic as usize % 12;
        if self.minor { format!("{}A", CAMELOT_MINOR[t]) } else { format!("{}B", CAMELOT_MAJOR[t]) }
    }

    /// Parse what people type: "A minor", "Am", "a min", "C#", "Db major", "f# m", or a Camelot
    /// code ("8A").
    pub fn parse(s: &str) -> Option<Key> {
        let s = s.trim().to_lowercase().replace(['♯'], "#").replace(['♭'], "b");
        let compact: String = s.chars().filter(|c| !c.is_whitespace() && *c != '-' && *c != '_').collect();
        if let Some(k) = Self::from_camelot(&compact) {
            return Some(k);
        }
        let mut chars = compact.chars().peekable();
        let letter = chars.next()?;
        let base: i32 = match letter {
            'c' => 0,
            'd' => 2,
            'e' => 4,
            'f' => 5,
            'g' => 7,
            'a' => 9,
            'b' => 11,
            _ => return None,
        };
        let rest: String = chars.collect();
        let (shift, mode) = if let Some(r) = rest.strip_prefix('#') {
            (1, r)
        } else if let Some(r) = rest.strip_prefix("sharp") {
            (1, r)
        } else if let Some(r) = rest.strip_prefix("flat") {
            (-1, r)
        } else if rest.starts_with('b') && !rest.starts_with("ma") {
            (-1, &rest[1..])
        } else {
            (0, rest.as_str())
        };
        let minor = match mode {
            "" | "maj" | "major" | "dur" => false,
            "m" | "min" | "minor" | "moll" => true,
            _ => return None,
        };
        Some(Key { tonic: (base + shift).rem_euclid(12) as u8, minor })
    }

    fn from_camelot(s: &str) -> Option<Key> {
        let (num, letter) = s.split_at(s.len().checked_sub(1)?);
        let n: u8 = num.parse().ok()?;
        let table = match letter {
            "a" => &CAMELOT_MINOR,
            "b" => &CAMELOT_MAJOR,
            _ => return None,
        };
        let tonic = table.iter().position(|&c| c == n)? as u8;
        Some(Key { tonic, minor: letter == "a" })
    }
}

/// The features of one track.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Features {
    /// Tempo in beats per minute; `None` when no steady beat was found.
    pub bpm: Option<f64>,
    /// How clear the beat is, 0–1.
    pub bpm_confidence: f64,
    /// 0 (calm) – 1 (intense), level-independent.
    pub energy: f64,
    /// 0–1: a strong, regular beat at a danceable tempo.
    pub danceability: f64,
    /// 0 (dark) – 1 (bright): the share of energy in the upper frequencies.
    pub brightness: f64,
    #[serde(skip)]
    pub key: Option<Key>,
    /// "A minor".
    pub key_name: Option<String>,
    /// "8A".
    pub camelot: Option<String>,
    /// How clearly the music sits in that key, 0–1.
    pub key_confidence: f64,
    /// 0–1, a weak hint: tonal, soft, few transients.
    pub acousticness: f64,
}

/// Biquad (direct form I) for the decimation low-pass.
#[derive(Clone, Copy)]
struct Lowpass {
    b: [f64; 3],
    a: [f64; 2],
    x: [f64; 2],
    y: [f64; 2],
}

impl Lowpass {
    /// RBJ low-pass at `f` Hz with quality `q`.
    fn new(rate: f64, f: f64, q: f64) -> Self {
        let w = 2.0 * std::f64::consts::PI * f / rate;
        let (sin, cos) = w.sin_cos();
        let alpha = sin / (2.0 * q);
        let a0 = 1.0 + alpha;
        Self { b: [(1.0 - cos) / 2.0 / a0, (1.0 - cos) / a0, (1.0 - cos) / 2.0 / a0], a: [-2.0 * cos / a0, (1.0 - alpha) / a0], x: [0.0; 2], y: [0.0; 2] }
    }

    fn run(&mut self, v: f64) -> f64 {
        let y = self.b[0] * v + self.b[1] * self.x[0] + self.b[2] * self.x[1] - self.a[0] * self.y[0] - self.a[1] * self.y[1];
        self.x = [v, self.x[0]];
        self.y = [y, self.y[0]];
        y
    }
}

/// In-place iterative radix-2 FFT.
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

fn hann(n: usize) -> Vec<f64> {
    (0..n).map(|i| 0.5 - 0.5 * (2.0 * std::f64::consts::PI * i as f64 / n as f64).cos()).collect()
}

/// Streaming extractor: feed the mono mix at the source rate, then `finish`.
pub struct FeatureExtractor {
    dec: usize,
    phase: usize,
    lp: [Lowpass; 2],
    rate: f64,
    /// Decimated samples not yet dropped (the last `CHROMA_FRAME` are always kept).
    buf: Vec<f32>,
    /// Index in `buf` where the next frame ends.
    next_end: usize,
    frames: usize,
    win: Vec<f64>,
    chroma_win: Vec<f64>,
    re: Vec<f64>,
    im: Vec<f64>,
    cre: Vec<f64>,
    cim: Vec<f64>,
    prev_log: Vec<f64>,
    /// Onset strength per frame (0 for silent frames).
    onset: Vec<f32>,
    /// Per-bin mean positive log change, summed over loud frames (level-independent flux).
    flux_sum: f64,
    loud_frames: usize,
    high_energy: f64,
    all_energy: f64,
    flatness_sum: f64,
    chroma: [f64; 12],
    chroma_frames: usize,
    /// Bin range used for the onset strength (≈ 30 Hz – 5 kHz).
    onset_bins: (usize, usize),
    /// First bin above 2 kHz.
    high_bin: usize,
    /// Chroma bins: (bin, pitch class, weight).
    chroma_map: Vec<(usize, usize, f64)>,
}

impl FeatureExtractor {
    pub fn new(rate: u32) -> Self {
        let dec = ((rate as f64 / TARGET_RATE).round() as usize).max(1);
        let r = rate as f64 / dec as f64;
        let cutoff = 0.42 * r;
        let lp = if dec > 1 { [Lowpass::new(rate as f64, cutoff, 0.541), Lowpass::new(rate as f64, cutoff, 1.307)] } else { [Lowpass::new(rate as f64, 0.45 * rate as f64, 0.707); 2] };
        let bin_hz = r / FRAME as f64;
        let onset_bins = (((30.0 / bin_hz) as usize).max(1), ((5000.0 / bin_hz) as usize).min(FRAME / 2));
        let high_bin = ((2000.0 / bin_hz) as usize).min(FRAME / 2);
        let cbin = r / CHROMA_FRAME as f64;
        let mut chroma_map = Vec::new();
        for b in 1..CHROMA_FRAME / 2 {
            let f = b as f64 * cbin;
            if !(100.0..=2000.0).contains(&f) {
                continue;
            }
            let pc = 12.0 * (f / 440.0).log2() + 69.0;
            let n = pc.round();
            let w = 1.0 - 2.0 * (pc - n).abs();
            if w > 0.0 {
                chroma_map.push((b, (n as i64).rem_euclid(12) as usize, w));
            }
        }
        Self {
            dec,
            phase: 0,
            lp,
            rate: r,
            buf: Vec::with_capacity(1 << 16),
            next_end: FRAME,
            frames: 0,
            win: hann(FRAME),
            chroma_win: hann(CHROMA_FRAME),
            re: vec![0.0; FRAME],
            im: vec![0.0; FRAME],
            cre: vec![0.0; CHROMA_FRAME],
            cim: vec![0.0; CHROMA_FRAME],
            prev_log: vec![0.0; FRAME / 2],
            onset: Vec::new(),
            flux_sum: 0.0,
            loud_frames: 0,
            high_energy: 0.0,
            all_energy: 0.0,
            flatness_sum: 0.0,
            chroma: [0.0; 12],
            chroma_frames: 0,
            onset_bins,
            high_bin,
            chroma_map,
        }
    }

    /// One sample of the mono mix at the source rate.
    #[inline]
    pub fn push(&mut self, v: f32) {
        let mut y = v as f64;
        for f in &mut self.lp {
            y = f.run(y);
        }
        self.phase += 1;
        if self.phase < self.dec {
            return;
        }
        self.phase = 0;
        self.buf.push(y as f32);
        while self.buf.len() >= self.next_end {
            self.frame();
            self.next_end += HOP;
        }
        // drop what no frame needs any more
        if self.buf.len() > (1 << 16) {
            let keep_from = self.next_end.saturating_sub(CHROMA_FRAME + HOP);
            self.buf.drain(..keep_from);
            self.next_end -= keep_from;
        }
    }

    fn frame(&mut self) {
        let end = self.next_end;
        let frame = &self.buf[end - FRAME..end];
        let mut ms = 0.0;
        for (i, &s) in frame.iter().enumerate() {
            let s = s as f64;
            ms += s * s;
            self.re[i] = s * self.win[i];
            self.im[i] = 0.0;
        }
        let rms = (ms / FRAME as f64).sqrt();
        fft(&mut self.re, &mut self.im);
        let loud = rms > SILENT_RMS;
        let (lo, hi) = self.onset_bins;
        let mut flux = 0.0;
        let mut pos_change = 0.0;
        let (mut high, mut all, mut log_sum, mut lin_sum) = (0.0, 0.0, 0.0, 0.0);
        for b in 1..FRAME / 2 {
            let p = self.re[b] * self.re[b] + self.im[b] * self.im[b];
            let mag = p.sqrt();
            let l = (1.0 + COMPRESS * mag).ln();
            if (lo..hi).contains(&b) {
                let d = l - self.prev_log[b];
                if d > 0.0 {
                    flux += d;
                    pos_change += d;
                }
            }
            self.prev_log[b] = l;
            all += p;
            if b >= self.high_bin {
                high += p;
            }
            log_sum += (p + 1e-20).ln();
            lin_sum += p;
        }
        let first = self.frames == 0;
        self.frames += 1;
        if first || !loud {
            self.onset.push(0.0);
        } else {
            self.onset.push(flux as f32);
            self.flux_sum += pos_change / (hi - lo) as f64;
            self.loud_frames += 1;
            self.high_energy += high;
            self.all_energy += all;
            let n = (FRAME / 2 - 1) as f64;
            let geo = (log_sum / n).exp();
            let arith = lin_sum / n;
            if arith > 0.0 {
                self.flatness_sum += geo / arith;
            }
        }
        // chroma every few frames, over a longer window
        if loud && self.frames % CHROMA_EVERY == 0 && end >= CHROMA_FRAME {
            let cf = &self.buf[end - CHROMA_FRAME..end];
            for (i, &s) in cf.iter().enumerate() {
                self.cre[i] = s as f64 * self.chroma_win[i];
                self.cim[i] = 0.0;
            }
            fft(&mut self.cre, &mut self.cim);
            let mut c = [0.0; 12];
            for &(b, pc, w) in &self.chroma_map {
                c[pc] += w * (self.cre[b] * self.cre[b] + self.cim[b] * self.cim[b]);
            }
            let total: f64 = c.iter().sum();
            if total > 0.0 {
                for (acc, v) in self.chroma.iter_mut().zip(c) {
                    *acc += v / total;
                }
                self.chroma_frames += 1;
            }
        }
    }

    pub fn finish(self) -> Option<Features> {
        let fr = self.rate / HOP as f64;
        // too short (under 5 s) or (nearly) silent for anything meaningful
        if self.frames < (fr * 5.0) as usize || self.loud_frames < (fr * 0.5) as usize {
            return None;
        }
        let tempo = tempo(&self.onset, fr);
        let (bpm, bpm_confidence, beat) = match tempo {
            Some(t) => (Some(t.bpm), t.confidence, t.beat_strength),
            None => (None, 0.0, 0.0),
        };
        let flux = self.flux_sum / self.loud_frames as f64;
        let transients = transient_share(&self.onset);
        let bright_db = if self.all_energy > 0.0 { 10.0 * (self.high_energy / self.all_energy).max(1e-9).log10() } else { -90.0 };
        let brightness = ((bright_db + 30.0) / 28.0).clamp(0.0, 1.0);
        let flat = self.flatness_sum / self.loud_frames as f64;
        let c_on = (flux / 0.35).clamp(0.0, 1.0);
        let c_tempo = bpm.map_or(0.0, |b| ((b - 60.0) / 120.0).clamp(0.0, 1.0) * bpm_confidence);
        let energy = (0.35 * c_on + 0.3 * brightness + 0.2 * transients + 0.15 * c_tempo).clamp(0.0, 1.0);
        let tempo_window = bpm.map_or(0.0, |b| (-0.5 * ((b - 118.0) / 28.0).powi(2)).exp());
        let danceability = ((beat / 0.6).clamp(0.0, 1.0) * (0.35 + 0.65 * tempo_window) * (0.5 + 0.5 * bpm_confidence)).clamp(0.0, 1.0);
        let acousticness = (1.0 - (0.5 * (flat / 0.3).clamp(0.0, 1.0) + 0.3 * brightness + 0.2 * transients)).clamp(0.0, 1.0);
        let (key, key_confidence) = if self.chroma_frames >= 10 { detect_key(&self.chroma) } else { (None, 0.0) };
        let round = |v: f64, d: f64| (v * d).round() / d;
        Some(Features {
            bpm: bpm.map(|b| round(b, 10.0)),
            bpm_confidence: round(bpm_confidence, 100.0),
            energy: round(energy, 1000.0),
            danceability: round(danceability, 1000.0),
            brightness: round(brightness, 1000.0),
            key,
            key_name: key.map(|k| k.name()),
            camelot: key.map(|k| k.camelot()),
            key_confidence: round(key_confidence, 100.0),
            acousticness: round(acousticness, 1000.0),
        })
    }
}

/// Share of frames with a clear transient (onset well above the track's typical level).
fn transient_share(onset: &[f32]) -> f64 {
    let loud: Vec<f32> = onset.iter().copied().filter(|&v| v > 0.0).collect();
    if loud.len() < 10 {
        return 0.0;
    }
    let mut sorted = loud.clone();
    sorted.sort_by(f32::total_cmp);
    let median = sorted[sorted.len() / 2] as f64;
    let mean = loud.iter().map(|&v| v as f64).sum::<f64>() / loud.len() as f64;
    let threshold = (median * 2.0).max(mean * 1.5);
    let n = loud.iter().filter(|&&v| v as f64 > threshold).count();
    // a beat every half second at 86 fps is ~2.3 % of frames; scale so steady beats score high
    (n as f64 / loud.len() as f64 / 0.06).clamp(0.0, 1.0)
}

struct Tempo {
    bpm: f64,
    confidence: f64,
    /// Normalised autocorrelation at the beat period, 0–1.
    beat_strength: f64,
}

/// Tempo from the onset envelope (`fr` frames per second).
fn tempo(onset: &[f32], fr: f64) -> Option<Tempo> {
    let n = onset.len();
    if n < (fr * 6.0) as usize {
        return None;
    }
    // remove the slow trend (± 0.5 s mean), keep the peaks, smooth a little
    let w = (fr * 0.5) as usize;
    let mut prefix = vec![0.0f64; n + 1];
    for i in 0..n {
        prefix[i + 1] = prefix[i] + onset[i] as f64;
    }
    let detr: Vec<f64> = (0..n)
        .map(|i| {
            let (a, b) = (i.saturating_sub(w), (i + w + 1).min(n));
            let mean = (prefix[b] - prefix[a]) / (b - a) as f64;
            (onset[i] as f64 - mean).max(0.0)
        })
        .collect();
    let o: Vec<f64> = (0..n).map(|i| 0.25 * detr[i.saturating_sub(1)] + 0.5 * detr[i] + 0.25 * detr[(i + 1).min(n - 1)]).collect();
    let mean = o.iter().sum::<f64>() / n as f64;
    let c: Vec<f64> = o.iter().map(|v| v - mean).collect();
    // autocorrelation up to 8 periods of the slowest tempo we score at 2× (comb uses ×4 of 60 BPM
    // and the half-period check needs no more)
    let max_lag = ((60.0 * fr / MIN_BPM) * 4.0).ceil() as usize + 2;
    let max_lag = max_lag.min(n / 2);
    let mut ac = vec![0.0; max_lag + 1];
    for (lag, slot) in ac.iter_mut().enumerate() {
        let mut s = 0.0;
        for i in 0..n - lag {
            s += c[i] * c[i + lag];
        }
        *slot = s / (n - lag) as f64;
    }
    if ac[0] <= 1e-12 {
        return None;
    }
    let a0 = ac[0];
    let a = |lag: f64| -> f64 {
        if lag < 0.0 || lag >= max_lag as f64 {
            return 0.0;
        }
        let i = lag.floor() as usize;
        let f = lag - i as f64;
        (ac[i] * (1.0 - f) + ac[(i + 1).min(max_lag)] * f) / a0
    };
    let score = |bpm: f64| -> f64 {
        let l = 60.0 * fr / bpm;
        let comb = a(l) + 0.5 * a(2.0 * l) + 0.33 * a(3.0 * l) + 0.25 * a(4.0 * l);
        let faster = 0.5 * a(l / 2.0).max(0.0);
        let prior = (-0.5 * ((bpm / 120.0).log2() / 0.8).powi(2)).exp();
        (comb - faster) * prior
    };
    let step = 0.25;
    let grid: Vec<(f64, f64)> = (0..=((MAX_BPM - MIN_BPM) / step) as usize).map(|i| MIN_BPM + i as f64 * step).map(|b| (b, score(b))).collect();
    let (bi, &(best_bpm, best)) = grid.iter().enumerate().max_by(|x, y| x.1.1.total_cmp(&y.1.1))?;
    if best <= 0.0 {
        return None;
    }
    // refine between the neighbours (parabola)
    let bpm = if bi > 0 && bi + 1 < grid.len() {
        let (l, m, r) = (grid[bi - 1].1, best, grid[bi + 1].1);
        let den = l - 2.0 * m + r;
        if den.abs() > 1e-12 { best_bpm + step * (0.5 * (l - r) / den).clamp(-0.5, 0.5) } else { best_bpm }
    } else {
        best_bpm
    };
    let mut scores: Vec<f64> = grid.iter().map(|g| g.1).collect();
    scores.sort_by(f64::total_cmp);
    let median = scores[scores.len() / 2];
    let confidence = ((best - median.max(0.0)) / best).clamp(0.0, 1.0) * (a(60.0 * fr / bpm) / 0.3).clamp(0.0, 1.0);
    Some(Tempo { bpm, confidence, beat_strength: a(60.0 * fr / bpm).clamp(0.0, 1.0) })
}

/// The key from a chroma profile: the best of the 24 rotated Krumhansl–Kessler profiles
/// (Pearson correlation), with a confidence from its correlation and lead over the runner-up.
fn detect_key(chroma: &[f64; 12]) -> (Option<Key>, f64) {
    let corr = |profile: &[f64; 12], tonic: usize| -> f64 {
        let xs: Vec<f64> = (0..12).map(|i| chroma[(i + tonic) % 12]).collect();
        let (mx, my) = (xs.iter().sum::<f64>() / 12.0, profile.iter().sum::<f64>() / 12.0);
        let (mut num, mut dx, mut dy) = (0.0, 0.0, 0.0);
        for i in 0..12 {
            let (a, b) = (xs[i] - mx, profile[i] - my);
            num += a * b;
            dx += a * a;
            dy += b * b;
        }
        if dx <= 0.0 || dy <= 0.0 { 0.0 } else { num / (dx * dy).sqrt() }
    };
    let mut all: Vec<(f64, Key)> = Vec::with_capacity(24);
    for t in 0..12 {
        all.push((corr(&MAJOR, t), Key { tonic: t as u8, minor: false }));
        all.push((corr(&MINOR, t), Key { tonic: t as u8, minor: true }));
    }
    all.sort_by(|a, b| b.0.total_cmp(&a.0));
    let (best, key) = all[0];
    if best <= 0.2 {
        return (None, 0.0);
    }
    let lead = best - all[1].0;
    let confidence = (best.clamp(0.0, 1.0) * (0.5 + (lead / 0.1).clamp(0.0, 1.0) * 0.5)).clamp(0.0, 1.0);
    (Some(key), confidence)
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 44_100;

    fn run(samples: &[f32]) -> Option<Features> {
        let mut e = FeatureExtractor::new(RATE);
        for &s in samples {
            e.push(s);
        }
        e.finish()
    }

    /// Clicks (short decaying 2 kHz bursts with a noise attack) at `bpm` for `secs`.
    fn clicks(bpm: f64, secs: f64, amp: f32) -> Vec<f32> {
        let n = (RATE as f64 * secs) as usize;
        let period = 60.0 / bpm * RATE as f64;
        let mut v = vec![0.0f32; n];
        let mut seed: u32 = 12345;
        let mut k = 0.0;
        while (k * period) as usize + 2000 < n {
            let start = (k * period).round() as usize;
            for i in 0..1500 {
                seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
                let noise = ((seed >> 16) as f32 / 32768.0 - 1.0) * 0.5;
                let env = (-(i as f32) / 220.0).exp();
                let tone = (2.0 * std::f32::consts::PI * 2000.0 * i as f32 / RATE as f32).sin();
                v[start + i] += amp * env * (tone + noise);
            }
            k += 1.0;
        }
        v
    }

    /// A note: fundamental plus decaying harmonics.
    fn note(out: &mut [f32], start: usize, len: usize, midi: f64, amp: f32) {
        let f = 440.0 * 2f64.powf((midi - 69.0) / 12.0);
        for i in 0..len.min(out.len().saturating_sub(start)) {
            let t = i as f64 / RATE as f64;
            let env = (1.0 - (-(i as f64) / 400.0).exp()) * (-t / 3.0).exp();
            let mut s = 0.0;
            for h in 1..=4 {
                s += (2.0 * std::f64::consts::PI * f * h as f64 * t).sin() / h as f64;
            }
            out[start + i] += (amp as f64 * env * s) as f32;
        }
    }

    /// Chords (MIDI notes) of `secs` each, repeated to fill `total` seconds.
    fn chords(progression: &[&[f64]], secs: f64, total: f64) -> Vec<f32> {
        let n = (RATE as f64 * total) as usize;
        let len = (RATE as f64 * secs) as usize;
        let mut v = vec![0.0f32; n];
        let mut start = 0;
        let mut i = 0;
        while start < n {
            for &m in progression[i % progression.len()] {
                note(&mut v, start, len, m, 0.08);
            }
            start += len;
            i += 1;
        }
        v
    }

    #[test]
    fn tempo_of_click_tracks() {
        for bpm in [80.0, 120.0, 174.0] {
            let f = run(&clicks(bpm, 30.0, 0.5)).expect("features");
            let got = f.bpm.expect("a tempo");
            eprintln!("clicks {bpm} BPM → {got} (confidence {}, danceability {})", f.bpm_confidence, f.danceability);
            assert!((got - bpm).abs() <= 2.0, "{bpm} BPM → {got}");
            assert!(f.bpm_confidence > 0.3, "{bpm}: confidence {}", f.bpm_confidence);
        }
    }

    #[test]
    fn keys_of_chord_progressions() {
        // C major: C F G C (with the leading tone B in G)
        let c_major = chords(&[&[60.0, 64.0, 67.0], &[65.0, 69.0, 72.0], &[67.0, 71.0, 74.0], &[60.0, 64.0, 67.0]], 1.5, 24.0);
        // A minor: Am Dm E Am (harmonic minor: G# in E)
        let a_minor = chords(&[&[57.0, 60.0, 64.0], &[62.0, 65.0, 69.0], &[64.0, 68.0, 71.0], &[57.0, 60.0, 64.0]], 1.5, 24.0);
        // G major: G C D G
        let g_major = chords(&[&[55.0, 59.0, 62.0], &[60.0, 64.0, 67.0], &[62.0, 66.0, 69.0], &[55.0, 59.0, 62.0]], 1.5, 24.0);
        // D minor: Dm Gm A Dm
        let d_minor = chords(&[&[62.0, 65.0, 69.0], &[55.0, 58.0, 62.0], &[57.0, 61.0, 64.0], &[62.0, 65.0, 69.0]], 1.5, 24.0);
        for (v, name, camelot) in [(c_major, "C major", "8B"), (a_minor, "A minor", "8A"), (g_major, "G major", "9B"), (d_minor, "D minor", "7A")] {
            let f = run(&v).expect("features");
            eprintln!("{name} → {:?} {:?} (confidence {})", f.key_name, f.camelot, f.key_confidence);
            assert_eq!(f.key_name.as_deref(), Some(name), "expected {name}, confidence {}", f.key_confidence);
            assert_eq!(f.camelot.as_deref(), Some(camelot));
        }
    }

    #[test]
    fn energy_orders_and_ignores_level() {
        // soft sustained chords vs fast bright clicks
        let calm = chords(&[&[57.0, 60.0, 64.0], &[53.0, 57.0, 60.0]], 4.0, 24.0);
        let loud: Vec<f32> = clicks(150.0, 24.0, 0.6);
        let fc = run(&calm).unwrap();
        let fl = run(&loud).unwrap();
        assert!(fl.energy > fc.energy + 0.25, "clicks {} vs chords {}", fl.energy, fc.energy);
        // the same music 14 dB quieter scores (almost) the same
        let quiet: Vec<f32> = loud.iter().map(|v| v * 0.2).collect();
        let fq = run(&quiet).unwrap();
        eprintln!("energy: chords {} clicks {} clicks −14 dB {}; dance {} / {} / {}", fc.energy, fl.energy, fq.energy, fc.danceability, fl.danceability, fq.danceability);
        assert!((fq.energy - fl.energy).abs() < 0.04, "level changed energy: {} vs {}", fq.energy, fl.energy);
        assert!((fq.danceability - fl.danceability).abs() < 0.05, "{} vs {}", fq.danceability, fl.danceability);
        // and the beat makes the clicks danceable, the chords not
        assert!(fl.danceability > fc.danceability + 0.3, "{} vs {}", fl.danceability, fc.danceability);
        assert!(fc.acousticness > fl.acousticness, "{} vs {}", fc.acousticness, fl.acousticness);
    }

    #[test]
    fn short_or_silent_gives_nothing() {
        assert!(run(&vec![0.0; RATE as usize * 20]).is_none());
        assert!(run(&clicks(120.0, 2.0, 0.5)).is_none());
    }

    #[test]
    fn key_parsing_and_camelot() {
        let k = |s: &str| Key::parse(s).map(|k| (k.name(), k.camelot()));
        assert_eq!(k("A minor"), Some(("A minor".into(), "8A".into())));
        assert_eq!(k("am"), Some(("A minor".into(), "8A".into())));
        assert_eq!(k("C"), Some(("C major".into(), "8B".into())));
        assert_eq!(k("Db major"), Some(("C# major".into(), "3B".into())));
        assert_eq!(k("f# m"), Some(("F# minor".into(), "11A".into())));
        assert_eq!(k("Bb"), Some(("Bb major".into(), "6B".into())));
        assert_eq!(k("8A"), Some(("A minor".into(), "8A".into())));
        assert_eq!(k("12b"), Some(("E major".into(), "12B".into())));
        assert_eq!(k("H"), None);
        assert_eq!(k("c#minor"), Some(("C# minor".into(), "12A".into())));
    }
}
