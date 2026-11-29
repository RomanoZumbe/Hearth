//! Loudness matching (playback fine-tuning plan, phase 4): how much louder or quieter a filter
//! curve makes typical music, so an EQ or a room correction can be compensated for exactly that
//! and switching it on or off sounds equally loud.
//!
//! The curve's effect is measured against a **reference music spectrum**: pink noise (equal power
//! per octave) tilted −3 dB per octave above 1 kHz, close to the long-term average of popular
//! music; and **weighted like hearing** with the K-weighting of ITU-R BS.1770 (the LUFS
//! weighting). Over 400 log-spaced frequencies from 20 Hz to 20 kHz:
//!
//! ΔL = 10·log10( Σ W(f)·S(f)·|H(f)|² / Σ W(f)·S(f) )
//!
//! The compensation is −ΔL. A +6 dB bass shelf then costs about −1 to −2 dB, not −6 dB; a cut
//! makes up the loudness it loses. Peaks that the compensation pushes over full scale are caught
//! by the peak limiter at the end of the chain (`crate::correction::limiter`).

use std::sync::OnceLock;

/// Points of the frequency grid.
const POINTS: usize = 400;

/// (frequency, weight W·S) on the grid, normalised so the weights sum to 1.
fn grid() -> &'static [(f64, f64)] {
    static G: OnceLock<Vec<(f64, f64)>> = OnceLock::new();
    G.get_or_init(|| {
        let mut v: Vec<(f64, f64)> = (0..POINTS)
            .map(|i| {
                let f = 20.0 * 1000f64.powf(i as f64 / (POINTS - 1) as f64);
                // log-spaced points: pink noise has equal power per point; above 1 kHz the music
                // tilt takes another 3 dB per octave (power ∝ 1/f)
                let s = if f > 1000.0 { 1000.0 / f } else { 1.0 };
                let w = k_weight_power(f);
                (f, s * w)
            })
            .collect();
        let sum: f64 = v.iter().map(|p| p.1).sum();
        for p in &mut v {
            p.1 /= sum;
        }
        v
    })
}

/// The K-weighting's power response |K(f)|² (BS.1770's two stages, evaluated at 48 kHz, where
/// the standard defines them).
pub fn k_weight_power(f: f64) -> f64 {
    let fs = 48_000.0;
    // stage 1: high shelf, +4 dB above ~1.5 kHz
    let (f0, g, q) = (1681.974450955533, 3.999843853973347, 0.7071752369554196);
    let k = (std::f64::consts::PI * f0 / fs).tan();
    let vh = 10f64.powf(g / 20.0);
    let vb = vh.powf(0.4996667741545416);
    let a0 = 1.0 + k / q + k * k;
    let shelf = ([(vh + vb * k / q + k * k) / a0, 2.0 * (k * k - vh) / a0, (vh - vb * k / q + k * k) / a0], [2.0 * (k * k - 1.0) / a0, (1.0 - k / q + k * k) / a0]);
    // stage 2: high-pass at ~38 Hz
    let (f0, q) = (38.13547087602444, 0.5003270373238773);
    let k = (std::f64::consts::PI * f0 / fs).tan();
    let a0 = 1.0 + k / q + k * k;
    let hp = ([1.0, -2.0, 1.0], [2.0 * (k * k - 1.0) / a0, (1.0 - k / q + k * k) / a0]);
    biquad_power(shelf, f, fs) * biquad_power(hp, f, fs)
}

fn biquad_power((b, a): ([f64; 3], [f64; 2]), f: f64, fs: f64) -> f64 {
    let w = 2.0 * std::f64::consts::PI * f / fs;
    let (c1, s1) = (w.cos(), w.sin());
    let (c2, s2) = ((2.0 * w).cos(), (2.0 * w).sin());
    let nr = b[0] + b[1] * c1 + b[2] * c2;
    let ni = -(b[1] * s1 + b[2] * s2);
    let dr = 1.0 + a[0] * c1 + a[1] * c2;
    let di = -(a[0] * s1 + a[1] * s2);
    (nr * nr + ni * ni) / (dr * dr + di * di)
}

/// ΔL (dB) of a curve given as its gain in dB at a frequency: positive when the curve makes
/// typical music louder.
pub fn delta_db(response_db: impl Fn(f64) -> f64) -> f64 {
    let g = grid();
    let num: f64 = g.iter().map(|(f, w)| w * 10f64.powf(response_db(*f) / 10.0)).sum();
    let d = 10.0 * num.max(1e-12).log10();
    // a flat curve is exactly 0 (not a rounding error that would count as a change)
    if d.abs() < 1e-6 { 0.0 } else { d }
}

/// A running K-weighted power meter for PCM at any rate (BS.1770's two stages; for the test
/// level recording of the virtual outputs).
pub struct KMeter {
    /// Per channel: (b, a, x, y) of the shelf and the high-pass.
    st: Vec<[([f64; 3], [f64; 2], [f64; 2], [f64; 2]); 2]>,
}

impl KMeter {
    pub fn new(rate: u32, channels: usize) -> Self {
        let fs = rate as f64;
        let (f0, g, q) = (1681.974450955533, 3.999843853973347, 0.7071752369554196);
        let k = (std::f64::consts::PI * f0 / fs).tan();
        let vh = 10f64.powf(g / 20.0);
        let vb = vh.powf(0.4996667741545416);
        let a0 = 1.0 + k / q + k * k;
        let shelf = ([(vh + vb * k / q + k * k) / a0, 2.0 * (k * k - vh) / a0, (vh - vb * k / q + k * k) / a0], [2.0 * (k * k - 1.0) / a0, (1.0 - k / q + k * k) / a0]);
        let (f0, q) = (38.13547087602444, 0.5003270373238773);
        let k = (std::f64::consts::PI * f0 / fs).tan();
        let a0 = 1.0 + k / q + k * k;
        let hp = ([1.0, -2.0, 1.0], [2.0 * (k * k - 1.0) / a0, (1.0 - k / q + k * k) / a0]);
        let one = [(shelf.0, shelf.1, [0.0; 2], [0.0; 2]), (hp.0, hp.1, [0.0; 2], [0.0; 2])];
        Self { st: vec![one; channels.max(1)] }
    }

    /// The mean K-weighted power of interleaved samples (summed over channels, like LUFS).
    pub fn power(&mut self, samples: &[f32]) -> f64 {
        let ch = self.st.len();
        let frames = samples.len() / ch;
        if frames == 0 {
            return 0.0;
        }
        let mut sum = 0.0;
        for (i, x) in samples.iter().enumerate() {
            let mut v = *x as f64;
            for (b, a, xs, ys) in self.st[i % ch].iter_mut() {
                let y = b[0] * v + b[1] * xs[0] + b[2] * xs[1] - a[0] * ys[0] - a[1] * ys[1];
                *xs = [v, xs[0]];
                *ys = [y, ys[0]];
                v = y;
            }
            sum += v * v;
        }
        sum / frames as f64
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::eq::{Band, BandKind, Coef};

    fn curve(bands: Vec<Band>) -> impl Fn(f64) -> f64 {
        move |f| bands.iter().map(|b| Coef::new(b, 48_000.0).magnitude_db(f, 48_000.0)).sum()
    }
    fn band(kind: BandKind, freq: f64, gain_db: f64, q: f64) -> Band {
        Band { kind, freq, gain_db, q, enabled: true }
    }

    #[test]
    fn flat_is_zero_and_a_constant_gain_is_itself() {
        assert!(delta_db(|_| 0.0).abs() < 1e-9);
        assert!((delta_db(|_| 3.0) - 3.0).abs() < 1e-9);
        assert!((delta_db(|_| -6.0) + 6.0).abs() < 1e-9);
    }

    #[test]
    fn k_weighting_shape() {
        // ~0 dB in the mids, +4 dB at high frequencies, strongly down at 20 Hz
        let db = |f: f64| 10.0 * k_weight_power(f).log10();
        assert!(db(1000.0).abs() < 1.0, "{}", db(1000.0));
        assert!((db(10_000.0) - 4.0).abs() < 0.5, "{}", db(10_000.0));
        assert!(db(20.0) < -10.0, "{}", db(20.0));
    }

    #[test]
    fn shelves_and_peaks_give_expected_loudness_changes() {
        // a +6 dB bass shelf at 100 Hz: much less than +6 dB of loudness
        let bass = delta_db(curve(vec![band(BandKind::LowShelf, 100.0, 6.0, 0.7)]));
        assert!(bass > 0.3 && bass < 2.5, "bass shelf ΔL {bass}");
        // a +6 dB treble shelf at 6 kHz: K-weighting counts treble more, the music tilt less
        let treble = delta_db(curve(vec![band(BandKind::HighShelf, 6000.0, 6.0, 0.7)]));
        assert!(treble > 0.5 && treble < 4.0, "treble shelf ΔL {treble}");
        // a narrow −6 dB notch: a small loss
        let notch = delta_db(curve(vec![band(BandKind::Peak, 1000.0, -6.0, 4.0)]));
        assert!(notch < 0.0 && notch > -1.0, "notch ΔL {notch}");
        // a broad +3 dB mid boost: close to +3 where most weight is
        let mid = delta_db(curve(vec![band(BandKind::Peak, 1000.0, 3.0, 0.3)]));
        assert!(mid > 1.5 && mid < 3.0, "broad mid ΔL {mid}");
        // symmetric: a cut compensates upwards by about as much as the same boost costs
        let cut = delta_db(curve(vec![band(BandKind::LowShelf, 100.0, -6.0, 0.7)]));
        assert!(cut < 0.0 && (cut + bass).abs() < 1.0, "cut {cut} vs boost {bass}");
    }
}
