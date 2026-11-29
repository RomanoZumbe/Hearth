//! Target curves and fitting parametric bands towards them.
//!
//! Cuts are free (to −15 dB); boosts are limited (+3 dB by default) and never go into a deep,
//! narrow dip: those are cancellations in the room that no boost fills, only louder elsewhere.

use serde::{Deserialize, Serialize};

use crate::peq::{self, Band, Kind};

/// A target curve.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Target {
    Flat,
    /// A straight tilt through 1 kHz, `db_per_decade` (usually negative: a gentle fall).
    Tilt {
        db_per_decade: f64,
    },
    /// A Harman-like in-room curve (approximate): a low shelf lifting the bass by `bass_db`
    /// below ~105 Hz and a fall of ~1 dB per octave above 1 kHz.
    Harman {
        #[serde(default = "five")]
        bass_db: f64,
    },
    /// Own points (frequency, dB), interpolated on a log axis.
    Custom {
        points: Vec<(f64, f64)>,
    },
}

fn five() -> f64 {
    5.0
}

/// Extra on top of any target.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Extras {
    /// Bass lift below 100 Hz (dB).
    pub bass_db: f64,
    /// Treble cut above 10 kHz (dB, positive cuts).
    pub treble_cut_db: f64,
}

impl Target {
    pub fn at(&self, f: f64) -> f64 {
        match self {
            Target::Flat => 0.0,
            Target::Tilt { db_per_decade } => db_per_decade * (f / 1000.0).log10(),
            Target::Harman { bass_db } => {
                let shelf = Band { kind: Kind::LowShelf, freq: 105.0, gain_db: *bass_db, q: 0.707, channel: "both".into() };
                shelf.response_db(f) - if f > 1000.0 { (f / 1000.0).log2() } else { 0.0 }
            }
            Target::Custom { points } => interp(points, f),
        }
    }

    pub fn curve(&self, freqs: &[f64], extras: &Extras) -> Vec<f64> {
        let bass = Band { kind: Kind::LowShelf, freq: 100.0, gain_db: extras.bass_db, q: 0.707, channel: "both".into() };
        let treble = Band { kind: Kind::HighShelf, freq: 10_000.0, gain_db: -extras.treble_cut_db, q: 0.707, channel: "both".into() };
        freqs.iter().map(|&f| self.at(f) + bass.response_db(f) + treble.response_db(f)).collect()
    }
}

fn interp(points: &[(f64, f64)], f: f64) -> f64 {
    let mut p: Vec<(f64, f64)> = points.iter().copied().filter(|x| x.0 > 0.0 && x.1.is_finite()).collect();
    p.sort_by(|a, b| a.0.total_cmp(&b.0));
    match p.len() {
        0 => 0.0,
        1 => p[0].1,
        _ => {
            if f <= p[0].0 {
                return p[0].1;
            }
            if f >= p[p.len() - 1].0 {
                return p[p.len() - 1].1;
            }
            let i = p.partition_point(|x| x.0 <= f);
            let (a, b) = (p[i - 1], p[i]);
            a.1 + (f.ln() - a.0.ln()) / (b.0.ln() - a.0.ln()) * (b.1 - a.1)
        }
    }
}

/// How to fit.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Options {
    pub f_lo: f64,
    pub f_hi: f64,
    pub max_bands: usize,
    pub max_boost_db: f64,
    pub max_cut_db: f64,
    pub q_min: f64,
    pub q_max: f64,
}

impl Default for Options {
    fn default() -> Self {
        Self { f_lo: 20.0, f_hi: 500.0, max_bands: 10, max_boost_db: 3.0, max_cut_db: 15.0, q_min: 0.5, q_max: 10.0 }
    }
}

/// The result: the bands, the level offset that lined the measurement up with the target, the
/// predicted response (measurement + offset + bands) and the error before and after (RMS dB in
/// the range).
#[derive(Debug, Clone, Serialize)]
pub struct Fit {
    pub bands: Vec<Band>,
    pub offset_db: f64,
    pub predicted: Vec<f64>,
    pub error_before_db: f64,
    pub error_after_db: f64,
}

fn rms_in(freqs: &[f64], e: &[f64], lo: f64, hi: f64) -> f64 {
    let v: Vec<f64> = freqs.iter().zip(e).filter(|(f, x)| **f >= lo && **f <= hi && x.is_finite()).map(|(_, x)| x * x).collect();
    if v.is_empty() {
        0.0
    } else {
        (v.iter().sum::<f64>() / v.len() as f64).sqrt()
    }
}

/// Fit up to `opts.max_bands` peaking bands so `measured` (+ a level offset) follows `target`.
pub fn fit(freqs: &[f64], measured: &[f64], target: &[f64], opts: &Options) -> Fit {
    let n = freqs.len().min(measured.len()).min(target.len());
    let (freqs, measured, target) = (&freqs[..n], &measured[..n], &target[..n]);
    // line the levels up where the speaker is usually trusted (200 Hz – 2 kHz), or over the
    // fitted range when the measurement doesn't reach there
    let mut diffs: Vec<f64> = freqs.iter().zip(measured.iter().zip(target)).filter(|(f, (m, _))| **f >= 200.0 && **f <= 2000.0 && m.is_finite()).map(|(_, (m, t))| t - m).collect();
    if diffs.len() < 5 {
        diffs = freqs.iter().zip(measured.iter().zip(target)).filter(|(f, (m, _))| **f >= opts.f_lo && **f <= opts.f_hi && m.is_finite()).map(|(_, (m, t))| t - m).collect();
    }
    diffs.sort_by(|a, b| a.total_cmp(b));
    let offset = diffs.get(diffs.len() / 2).copied().unwrap_or(0.0);
    // residual: positive where the speaker is too loud
    let resid: Vec<f64> = (0..n).map(|i| if measured[i].is_finite() { measured[i] + offset - target[i] } else { 0.0 }).collect();
    let in_range = |f: f64| f >= opts.f_lo && f <= opts.f_hi;
    let err = |bands: &[Band]| -> f64 {
        let r = peq::response(bands, freqs);
        let e: Vec<f64> = resid.iter().zip(&r).map(|(a, b)| a + b).collect();
        rms_in(freqs, &e, opts.f_lo, opts.f_hi)
    };
    let before = rms_in(freqs, &resid, opts.f_lo, opts.f_hi);
    let mut bands: Vec<Band> = Vec::new();
    // nulls: deep, narrow dips (6 dB or more below the average around them, ±1/3 octave);
    // no boost is centred there
    let mut nulls: Vec<(f64, f64)> = Vec::new();
    for i in 1..n.saturating_sub(1) {
        if !(resid[i] < resid[i - 1] && resid[i] <= resid[i + 1]) || !in_range(freqs[i]) {
            continue;
        }
        let around: Vec<f64> = (0..n).filter(|&j| j != i && (freqs[j] / freqs[i]).log2().abs() <= 1.0 / 3.0).map(|j| resid[j]).collect();
        if around.is_empty() {
            continue;
        }
        let avg = around.iter().sum::<f64>() / around.len() as f64;
        if resid[i] < avg - 6.0 {
            nulls.push((freqs[i] / 2f64.powf(1.0 / 8.0), freqs[i] * 2f64.powf(1.0 / 8.0)));
        }
    }
    let in_null = |f: f64| nulls.iter().any(|(lo, hi)| f >= *lo && f <= *hi);
    let mut excluded: Vec<(f64, f64)> = nulls.clone();
    for _ in 0..opts.max_bands * 3 {
        if bands.len() >= opts.max_bands {
            break;
        }
        let r = peq::response(&bands, freqs);
        let e: Vec<f64> = resid.iter().zip(&r).map(|(a, b)| a + b).collect();
        // the worst point not yet given up on
        let Some((i, _)) = e
            .iter()
            .enumerate()
            .filter(|(i, v)| in_range(freqs[*i]) && v.is_finite() && !excluded.iter().any(|(lo, hi)| freqs[*i] >= *lo && freqs[*i] <= *hi))
            .filter(|(_, v)| **v > 0.0 || **v < -0.5)
            .max_by(|a, b| a.1.abs().total_cmp(&b.1.abs()))
        else {
            break;
        };
        let depth = e[i];
        if depth.abs() < 1.0 {
            break;
        }
        // its width at half the depth, in octaves
        let half = depth / 2.0;
        let mut lo = i;
        while lo > 0 && e[lo - 1].signum() == depth.signum() && e[lo - 1].abs() > half.abs() {
            lo -= 1;
        }
        let mut hi = i;
        while hi + 1 < n && e[hi + 1].signum() == depth.signum() && e[hi + 1].abs() > half.abs() {
            hi += 1;
        }
        let bw = (freqs[hi] / freqs[lo]).log2().max(1.0 / 48.0);
        if depth < 0.0 {
            // a dip: boost only if it's broad and shallow enough; deep narrow ones are nulls
            if depth < -6.0 && bw < 1.0 / 3.0 {
                excluded.push((freqs[lo] / 2f64.powf(1.0 / 12.0), freqs[hi] * 2f64.powf(1.0 / 12.0)));
                continue;
            }
        }
        let q = (2f64.powf(bw).sqrt() / (2f64.powf(bw) - 1.0)).clamp(opts.q_min, opts.q_max);
        let gain = (-depth).clamp(-opts.max_cut_db, opts.max_boost_db);
        let mut b = Band::peak(freqs[i], gain, q);
        if gain > 0.0 && in_null(b.freq) {
            excluded.push((freqs[lo], freqs[hi]));
            continue;
        }
        // a short local search over frequency, gain and Q
        let base = err(&bands);
        let mut best = {
            let mut t = bands.clone();
            t.push(b.clone());
            err(&t)
        };
        for _ in 0..4 {
            for (df, dg, dq) in [(1.03, 0.0, 1.0), (1.0 / 1.03, 0.0, 1.0), (1.0, 0.5, 1.0), (1.0, -0.5, 1.0), (1.0, 0.0, 1.2), (1.0, 0.0, 1.0 / 1.2)] {
                let c = Band::peak((b.freq * df).clamp(opts.f_lo, opts.f_hi), (b.gain_db + dg).clamp(-opts.max_cut_db, opts.max_boost_db), (b.q * dq).clamp(opts.q_min, opts.q_max));
                if c.gain_db > 0.0 && in_null(c.freq) {
                    continue;
                }
                let mut t = bands.clone();
                t.push(c.clone());
                let e = err(&t);
                if e < best - 1e-6 {
                    best = e;
                    b = c;
                }
            }
        }
        if best < base - 0.01 {
            bands.push(b);
        } else {
            // didn't help (e.g. a boost at the limit next to a null): don't try here again
            excluded.push((freqs[lo], freqs[hi]));
        }
    }
    let r = peq::response(&bands, freqs);
    let predicted: Vec<f64> = (0..n).map(|i| measured[i] + offset + r[i]).collect();
    let after = err(&bands);
    Fit { bands, offset_db: offset, predicted, error_before_db: before, error_after_db: after }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::measure::log_freqs;

    /// A room with modes: peaks at 45 and 110 Hz, a broad dip around 250 Hz and a deep narrow
    /// null at 80 Hz.
    fn room(freqs: &[f64]) -> Vec<f64> {
        let modes = [Band::peak(45.0, 9.0, 5.0), Band::peak(110.0, 6.0, 4.0), Band::peak(250.0, -4.0, 1.2), Band::peak(80.0, -18.0, 12.0)];
        peq::response(&modes, freqs).into_iter().map(|v| v - 3.0).collect()
    }

    #[test]
    fn fitting_reduces_the_error_and_keeps_the_limits() {
        let freqs = log_freqs(20.0, 20_000.0, 48);
        let m = room(&freqs);
        let t = Target::Flat.curve(&freqs, &Extras::default());
        let opts = Options::default();
        let f = fit(&freqs, &m, &t, &opts);
        assert!((f.offset_db - 3.0).abs() < 1.0, "offset {}", f.offset_db);
        assert!(f.error_after_db < f.error_before_db * 0.6, "{} → {}", f.error_before_db, f.error_after_db);
        assert!(!f.bands.is_empty() && f.bands.len() <= opts.max_bands);
        for b in &f.bands {
            assert!(b.gain_db <= opts.max_boost_db + 1e-9 && b.gain_db >= -opts.max_cut_db - 1e-9, "{b:?}");
            assert!(b.freq >= opts.f_lo && b.freq <= opts.f_hi);
            // never a boost into the null at 80 Hz
            if b.gain_db > 0.0 {
                assert!((b.freq / 80.0).log2().abs() > 1.0 / 8.0, "boost into the null: {b:?}");
            }
        }
        // the two modes are cut
        assert!(f.bands.iter().any(|b| b.gain_db < -4.0 && (b.freq / 45.0).log2().abs() < 0.2), "{:?}", f.bands);
        assert!(f.bands.iter().any(|b| b.gain_db < -3.0 && (b.freq / 110.0).log2().abs() < 0.2), "{:?}", f.bands);
    }

    #[test]
    fn targets() {
        assert_eq!(Target::Flat.at(50.0), 0.0);
        assert!((Target::Tilt { db_per_decade: -1.0 }.at(10_000.0) + 1.0).abs() < 1e-9);
        let h = Target::Harman { bass_db: 5.0 };
        assert!(h.at(20.0) > 4.0 && h.at(1000.0).abs() < 0.3 && h.at(8000.0) < -2.5);
        let c = Target::Custom { points: vec![(100.0, 2.0), (1000.0, 0.0)] };
        assert!((c.at(316.2277) - 1.0).abs() < 0.01);
        let t: Target = serde_json::from_str(r#"{"kind":"tilt","db_per_decade":-0.8}"#).unwrap();
        assert_eq!(t, Target::Tilt { db_per_decade: -0.8 });
    }
}
