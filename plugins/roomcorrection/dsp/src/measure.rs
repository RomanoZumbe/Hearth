//! Measuring: sweep, inverse, impulse response, frequency response, smoothing, calibration,
//! averaging.

use std::f64::consts::PI;

use rustfft::num_complex::Complex;
use rustfft::FftPlanner;

/// The sweep's settings.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sweep {
    pub rate: u32,
    pub f1: f64,
    pub f2: f64,
    pub seconds: f64,
}

impl Default for Sweep {
    fn default() -> Self {
        Self { rate: crate::RATE, f1: 20.0, f2: 20_000.0, seconds: 8.0 }
    }
}

impl Sweep {
    fn frames(&self) -> usize {
        (self.seconds * self.rate as f64).round() as usize
    }

    fn k(&self) -> f64 {
        (self.f2 / self.f1).ln()
    }

    /// The exponential (log) sine sweep, peak 1.0, with a 50 ms fade in and a 10 ms fade out.
    pub fn signal(&self) -> Vec<f32> {
        let n = self.frames();
        let (t_total, k, rate) = (self.seconds, self.k(), self.rate as f64);
        let fade_in = (0.05 * rate) as usize;
        let fade_out = (0.01 * rate) as usize;
        (0..n)
            .map(|i| {
                let t = i as f64 / rate;
                let phase = 2.0 * PI * self.f1 * t_total / k * ((t * k / t_total).exp() - 1.0);
                let mut g = 1.0;
                if i < fade_in {
                    g = 0.5 - 0.5 * (PI * i as f64 / fade_in as f64).cos();
                }
                if i + fade_out > n {
                    g *= 0.5 - 0.5 * (PI * (n - i) as f64 / fade_out as f64).cos();
                }
                (phase.sin() * g) as f32
            })
            .collect()
    }

    /// The inverse filter (Farina): the sweep reversed in time, its level falling 6 dB per
    /// octave, scaled so that the sweep through it gives a flat response of 0 dB.
    pub fn inverse(&self) -> Vec<f32> {
        let s = self.signal();
        let n = s.len();
        let (k, t_total, rate) = (self.k(), self.seconds, self.rate as f64);
        // reversed, its level falling over its own time: the high frequencies (first) keep
        // their level, the low ones (last) are lowered, 6 dB per octave
        let mut inv: Vec<f32> = (0..n)
            .map(|i| {
                let t = i as f64 / rate;
                let env = (-t * k / t_total).exp();
                (s[n - 1 - i] as f64 * env) as f32
            })
            .collect();
        // scale: the sweep convolved with its inverse has 0 dB at 1 kHz. Their spectra multiply,
        // so the two single-frequency transforms give it without convolving (1 kHz sits in the
        // middle of both, away from the fades at their ends)
        let g = magnitude_at(&s, rate, 1000.0, 0, n, 1) * magnitude_at(&inv, rate, 1000.0, 0, n, 1);
        if g > 0.0 {
            for v in &mut inv {
                *v = (*v as f64 / g) as f32;
            }
        }
        inv
    }
}

/// Linear convolution through the FFT.
pub fn convolve(a: &[f32], b: &[f32]) -> Vec<f32> {
    if a.is_empty() || b.is_empty() {
        return Vec::new();
    }
    // The plugin runs in at most 64 MB, and a 10 s recording needs a 2^20-point transform: both
    // signals go into one complex buffer (a as the real part, b as the imaginary part), f32,
    // and their spectra are separated from its symmetry, multiplied in place, transformed back.
    let len = a.len() + b.len() - 1;
    let n = len.next_power_of_two();
    let mut planner = FftPlanner::<f32>::new();
    let fwd = planner.plan_fft_forward(n);
    let inv = planner.plan_fft_inverse(n);
    let mut x: Vec<Complex<f32>> = (0..n).map(|i| Complex::new(a.get(i).copied().unwrap_or(0.0), b.get(i).copied().unwrap_or(0.0))).collect();
    let mut scratch = vec![Complex::new(0.0f32, 0.0); fwd.get_inplace_scratch_len().max(inv.get_inplace_scratch_len())];
    fwd.process_with_scratch(&mut x, &mut scratch);
    // A[k] = (X[k] + X*[N-k]) / 2, B[k] = (X[k] - X*[N-k]) / 2j; the product A·B in place,
    // k and N-k together
    let prod = |xk: Complex<f32>, xnk: Complex<f32>| -> Complex<f32> {
        let a = (xk + xnk.conj()) * 0.5;
        let b = (xk - xnk.conj()) * Complex::new(0.0, -0.5);
        a * b
    };
    for k in 0..=n / 2 {
        let nk = (n - k) % n;
        let (xk, xnk) = (x[k], x[nk]);
        x[k] = prod(xk, xnk);
        if nk != k {
            x[nk] = prod(xnk, xk);
        }
    }
    inv.process_with_scratch(&mut x, &mut scratch);
    drop(scratch);
    let scale = 1.0 / n as f32;
    x.iter().take(len).map(|c| c.re * scale).collect()
}

/// The impulse response of a recording of the sweep: deconvolved, and the index of its main
/// peak (where the direct sound arrives; harmonic distortion lands before it).
pub fn impulse_response(recording: &[f32], sweep: &Sweep) -> (Vec<f32>, usize) {
    let inv = sweep.inverse();
    let ir = convolve(recording, &inv);
    let peak = ir.iter().enumerate().max_by(|a, b| a.1.abs().total_cmp(&b.1.abs())).map(|(i, _)| i).unwrap_or(0);
    (ir, peak)
}

/// |DFT| of `x[start..end]` at `freq`: a half-Hann fade in over the first `fade_in` samples
/// (before the impulse) and out over the last 10 %, so the direct sound itself is untouched.
fn magnitude_at(x: &[f32], rate: f64, freq: f64, start: usize, end: usize, fade_in: usize) -> f64 {
    let end = end.min(x.len());
    if end <= start {
        return 0.0;
    }
    let len = end - start;
    let tin = fade_in.max(1) as f64;
    let tout = (len as f64 * 0.1).max(1.0);
    let w = 2.0 * PI * freq / rate;
    let (mut re, mut im) = (0.0, 0.0);
    // rotate a phasor instead of calling sin/cos per sample
    let (sd, cd) = w.sin_cos();
    let (mut s, mut c) = (0.0f64, 1.0f64);
    for i in 0..len {
        let pos = i as f64;
        let win = if pos < tin {
            0.5 - 0.5 * (PI * pos / tin).cos()
        } else if pos > len as f64 - tout {
            0.5 - 0.5 * (PI * (len as f64 - pos) / tout).cos()
        } else {
            1.0
        };
        let v = x[start + i] as f64 * win;
        re += v * c;
        im -= v * s;
        let (ns, nc) = (s * cd + c * sd, c * cd - s * sd);
        s = ns;
        c = nc;
        if i % 4096 == 4095 {
            let r = (s * s + c * c).sqrt();
            s /= r;
            c /= r;
        }
    }
    (re * re + im * im).sqrt()
}

/// Frequencies spaced `per_octave` per octave from `f1` to `f2`.
pub fn log_freqs(f1: f64, f2: f64, per_octave: usize) -> Vec<f64> {
    let n = ((f2 / f1).log2() * per_octave as f64).floor() as usize;
    (0..=n).map(|i| f1 * 2f64.powf(i as f64 / per_octave as f64)).collect()
}

/// The frequency response (dB) of an impulse response at `freqs`, with a frequency-dependent
/// window: `cycles` periods of each frequency (between 5 ms and 500 ms), starting 1 ms before
/// the peak. Long windows in the bass see the room's modes; short ones in the treble keep the
/// reflections out.
pub fn response(ir: &[f32], peak: usize, rate: u32, freqs: &[f64], cycles: f64) -> Vec<f64> {
    let r = rate as f64;
    let pre = (0.001 * r) as usize;
    let start = peak.saturating_sub(pre);
    freqs
        .iter()
        .map(|&f| {
            let secs = (cycles / f).clamp(0.005, 0.5);
            let len = (secs * r) as usize + pre;
            let m = magnitude_at(ir, r, f, start, start + len, peak - start);
            20.0 * m.max(1e-9).log10()
        })
        .collect()
}

/// Smooth a response over 1/`fraction` octave (power average), at the same frequencies.
pub fn smooth(freqs: &[f64], db: &[f64], fraction: f64) -> Vec<f64> {
    if fraction <= 0.0 {
        return db.to_vec();
    }
    let half = 0.5 / fraction;
    freqs
        .iter()
        .map(|&f| {
            let (lo, hi) = (f * 2f64.powf(-half), f * 2f64.powf(half));
            let (mut p, mut n) = (0.0, 0);
            for (g, d) in freqs.iter().zip(db) {
                if *g >= lo && *g <= hi {
                    p += 10f64.powf(d / 10.0);
                    n += 1;
                }
            }
            if n == 0 {
                f64::NAN
            } else {
                10.0 * (p / n as f64).log10()
            }
        })
        .collect()
}

/// A microphone calibration: (frequency, dB) points, sorted.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Calibration {
    pub points: Vec<(f64, f64)>,
    pub sensitivity: Option<f64>,
}

impl Calibration {
    /// The usual text format (UMIK-1, MiniDSP, Dayton…): lines of "frequency dB [phase]",
    /// comments with `*` or `"`, an optional `Sens Factor =…dB` line.
    pub fn parse(text: &str) -> Result<Self, String> {
        let mut c = Calibration::default();
        for line in text.lines() {
            let l = line.trim();
            if l.is_empty() {
                continue;
            }
            let lower = l.to_ascii_lowercase();
            if lower.contains("sens") {
                // "Sens Factor =-1.23dB, SERNO: 7000"
                if let Some(rest) = lower.split_once('=').map(|x| x.1) {
                    let num: String = rest.trim_start().chars().take_while(|c| c.is_ascii_digit() || *c == '-' || *c == '+' || *c == '.').collect();
                    c.sensitivity = num.parse().ok();
                }
                continue;
            }
            if l.starts_with('*') || l.starts_with('"') || l.starts_with('#') {
                continue;
            }
            let nums: Vec<f64> = l.split(|ch: char| ch.is_whitespace() || ch == ',' || ch == ';').filter(|t| !t.is_empty()).filter_map(|t| t.parse().ok()).collect();
            if nums.len() >= 2 && nums[0] > 0.0 && nums[0].is_finite() && nums[1].is_finite() {
                c.points.push((nums[0], nums[1]));
            }
        }
        if c.points.len() < 2 {
            return Err("no calibration points found (lines of frequency and dB)".into());
        }
        c.points.sort_by(|a, b| a.0.total_cmp(&b.0));
        Ok(c)
    }

    /// The correction at `f` in dB (interpolated on a log frequency axis, held at the ends).
    pub fn at(&self, f: f64) -> f64 {
        let p = &self.points;
        if p.is_empty() {
            return 0.0;
        }
        if f <= p[0].0 {
            return p[0].1;
        }
        if f >= p[p.len() - 1].0 {
            return p[p.len() - 1].1;
        }
        let i = p.partition_point(|x| x.0 <= f);
        let (a, b) = (p[i - 1], p[i]);
        let t = (f.ln() - a.0.ln()) / (b.0.ln() - a.0.ln());
        a.1 + t * (b.1 - a.1)
    }

    /// Take the microphone's own response out of a measurement.
    pub fn apply(&self, freqs: &[f64], db: &mut [f64]) {
        for (f, d) in freqs.iter().zip(db.iter_mut()) {
            *d -= self.at(*f);
        }
    }
}

/// Several positions averaged (power average) and their spread (standard deviation, dB).
pub fn average(curves: &[Vec<f64>]) -> (Vec<f64>, Vec<f64>) {
    let Some(first) = curves.first() else { return (Vec::new(), Vec::new()) };
    let n = first.len();
    let mut mean = vec![0.0; n];
    let mut spread = vec![0.0; n];
    for i in 0..n {
        let vals: Vec<f64> = curves.iter().filter_map(|c| c.get(i).copied()).filter(|v| v.is_finite()).collect();
        if vals.is_empty() {
            mean[i] = f64::NAN;
            continue;
        }
        let p = vals.iter().map(|v| 10f64.powf(v / 10.0)).sum::<f64>() / vals.len() as f64;
        mean[i] = 10.0 * p.log10();
        let m = vals.iter().sum::<f64>() / vals.len() as f64;
        spread[i] = (vals.iter().map(|v| (v - m).powi(2)).sum::<f64>() / vals.len() as f64).sqrt();
    }
    (mean, spread)
}

/// A whole measurement from a recording: the impulse response's peak, the response at
/// `freqs` (1/48 octave from 20 Hz to 20 kHz by default), smoothed, with the calibration
/// taken out, and the level of the recording (to warn when it's too quiet or clipped).
#[derive(Debug, Clone)]
pub struct Measurement {
    pub freqs: Vec<f64>,
    pub db: Vec<f64>,
    pub peak_index: usize,
    /// Delay of the direct sound in the recording (ms).
    pub delay_ms: f64,
    /// The recording's peak level (dBFS).
    pub recording_peak_db: f64,
    /// Signal to noise estimate (dB): the impulse's peak against the noise before it.
    pub snr_db: f64,
}

pub fn analyse(recording: &[f32], sweep: &Sweep, smoothing: f64, cal: Option<&Calibration>) -> Result<Measurement, String> {
    if recording.len() < sweep.frames() {
        return Err(format!("the recording is shorter than the sweep ({:.1} s of {:.1} s)", recording.len() as f64 / sweep.rate as f64, sweep.seconds));
    }
    let peak_lvl = recording.iter().fold(0.0f32, |m, v| m.max(v.abs()));
    if peak_lvl < 1e-4 {
        return Err("the recording is silent: is the microphone on, and the speaker playing?".into());
    }
    // only the part with the sweep: from half a second before it starts, for its length and 2 s
    // more. Keeps the transform at 2^20 points (the plugin has 64 MB) however long the
    // microphone recorded before and after.
    let thr = peak_lvl * 0.05;
    let onset = recording.iter().position(|v| v.abs() > thr).unwrap_or(0);
    let start = onset.saturating_sub(sweep.rate as usize / 2);
    let end = (start + sweep.frames() + 2 * sweep.rate as usize).min(recording.len());
    let (ir, peak) = impulse_response(&recording[start..end], sweep);
    let inv_len = sweep.frames();
    // noise: the part of the response after the sweep's harmonics, well before the impulse
    let noise_end = peak.saturating_sub((0.05 * sweep.rate as f64) as usize);
    let noise_start = noise_end.saturating_sub((0.2 * sweep.rate as f64) as usize);
    let noise = if noise_end > noise_start { (ir[noise_start..noise_end].iter().map(|v| (*v as f64).powi(2)).sum::<f64>() / (noise_end - noise_start) as f64).sqrt() } else { 0.0 };
    let snr = 20.0 * ((ir[peak].abs() as f64) / noise.max(1e-12)).log10();
    let freqs = log_freqs(sweep.f1, sweep.f2.min(sweep.rate as f64 * 0.45), 48);
    let raw = response(&ir, peak, sweep.rate, &freqs, 15.0);
    let mut db = smooth(&freqs, &raw, smoothing);
    if let Some(c) = cal {
        c.apply(&freqs, &mut db);
    }
    let delay = peak as f64 - (inv_len as f64 - 1.0) + start as f64;
    Ok(Measurement { freqs, db, peak_index: peak, delay_ms: delay / sweep.rate as f64 * 1000.0, recording_peak_db: 20.0 * (peak_lvl as f64).log10(), snr_db: snr })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A simulated room: a delay, a gain, two reflections and a resonance-like comb, plus
    /// noise; its true response at `f` for checking.
    struct Room {
        delay: usize,
        taps: Vec<(usize, f64)>,
    }

    impl Room {
        fn ir(&self) -> Vec<f32> {
            let len = self.taps.iter().map(|t| t.0).max().unwrap_or(0) + 1;
            let mut h = vec![0.0f32; self.delay + len];
            for (d, g) in &self.taps {
                h[self.delay + d] += *g as f32;
            }
            h
        }
        fn truth_db(&self, f: f64) -> f64 {
            let (mut re, mut im) = (0.0, 0.0);
            for (d, g) in &self.taps {
                let w = 2.0 * PI * f * *d as f64 / 48_000.0;
                re += g * w.cos();
                im -= g * w.sin();
            }
            10.0 * (re * re + im * im).log10()
        }
        fn record(&self, s: &Sweep, noise_db: f64) -> Vec<f32> {
            let mut sig = s.signal();
            sig.extend(std::iter::repeat(0.0).take(48_000 * 2));
            let mut rec = convolve(&sig, &self.ir());
            let amp = 10f32.powf(noise_db as f32 / 20.0);
            let mut x: u32 = 12345;
            for v in &mut rec {
                x ^= x << 13;
                x ^= x >> 17;
                x ^= x << 5;
                *v += (x as f32 / u32::MAX as f32 * 2.0 - 1.0) * amp;
            }
            rec
        }
    }

    #[test]
    fn a_simulated_room_is_measured_within_half_a_db() {
        let s = Sweep::default();
        // direct sound at 0.5 (−6 dB) after 30 ms, a reflection 4 ms later (a comb in the
        // response) and a weak late one
        let room = Room { delay: 1440, taps: vec![(0, 0.5), (192, 0.25), (1900, 0.05)] };
        let rec = room.record(&s, -70.0);
        let m = analyse(&rec, &s, 0.0, None).unwrap();
        assert!((m.delay_ms - 30.0).abs() < 0.1, "delay {}", m.delay_ms);
        assert!(m.snr_db > 40.0, "snr {}", m.snr_db);
        // compare where the window holds the first two taps but not the late one (above
        // ~200 Hz with 15 cycles), smoothed the same way on both sides
        let truth: Vec<f64> = m.freqs.iter().map(|&f| room.truth_db_early(f)).collect();
        let a = smooth(&m.freqs, &m.db, 6.0);
        let b = smooth(&m.freqs, &truth, 6.0);
        let mut worst: f64 = 0.0;
        for (i, &f) in m.freqs.iter().enumerate() {
            if (300.0..15_000.0).contains(&f) {
                worst = worst.max((a[i] - b[i]).abs());
            }
        }
        assert!(worst < 0.5, "worst error {worst:.2} dB");
    }

    impl Room {
        fn truth_db_early(&self, f: f64) -> f64 {
            Room { delay: 0, taps: self.taps.iter().copied().filter(|t| t.0 < 1000).collect() }.truth_db(f)
        }
    }

    #[test]
    fn a_long_recording_is_cropped_and_the_delay_still_counts_from_its_start() {
        let s = Sweep::default();
        let room = Room { delay: 48_000 * 3 / 2, taps: vec![(0, 0.5)] };
        let mut rec = room.record(&s, -80.0);
        rec.extend(std::iter::repeat(0.0).take(48_000 * 4));
        let m = analyse(&rec, &s, 0.0, None).unwrap();
        assert!((m.delay_ms - 1500.0).abs() < 0.1, "delay {}", m.delay_ms);
    }

    #[test]
    fn the_sweep_through_its_inverse_is_flat() {
        let s = Sweep::default();
        let ir = convolve(&s.signal(), &s.inverse());
        let peak = ir.iter().enumerate().max_by(|a, b| a.1.abs().total_cmp(&b.1.abs())).unwrap().0;
        // from 50 Hz: below it the sweep fades in (its first 50 ms)
        let freqs = log_freqs(50.0, 16_000.0, 3);
        let r = response(&ir, peak, 48_000, &freqs, 15.0);
        for (f, d) in freqs.iter().zip(&r) {
            assert!(d.abs() < 0.5, "{f} Hz: {d}");
        }
    }

    #[test]
    fn calibration_files_parse_and_interpolate() {
        let c = Calibration::parse("\"Sens Factor =-1.23dB, SERNO: 7000\"\n* comment\n20 -2.0 0\n100\t0.5\n1000,0.0\n").unwrap();
        assert_eq!(c.sensitivity, Some(-1.23));
        assert_eq!(c.points.len(), 3);
        assert_eq!(c.at(10.0), -2.0);
        assert!((c.at(100.0) - 0.5).abs() < 1e-9);
        let mid = c.at((20f64 * 100.0).sqrt());
        assert!((mid - (-0.75)).abs() < 1e-9, "{mid}");
        assert!(Calibration::parse("hello").is_err());
    }

    #[test]
    fn positions_average_by_power_and_report_spread() {
        let (m, s) = average(&[vec![0.0, -6.0], vec![0.0, -6.0]]);
        assert!(m[0].abs() < 1e-9 && (m[1] + 6.0).abs() < 1e-9 && s[0] == 0.0);
        let (m, s) = average(&[vec![0.0], vec![-100.0]]);
        assert!((m[0] + 3.0103).abs() < 0.01, "{}", m[0]);
        assert!(s[0] > 49.0);
    }

    #[test]
    fn silence_and_short_recordings_are_refused() {
        let s = Sweep::default();
        assert!(analyse(&vec![0.0; 48_000 * 10], &s, 0.0, None).is_err());
        assert!(analyse(&vec![0.1; 48_000], &s, 0.0, None).is_err());
    }
}
