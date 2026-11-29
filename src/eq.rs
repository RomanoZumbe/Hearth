//! Parametric equalizer applied on the server, per output.
//!
//! Each band is a second-order IIR filter (biquad) with the well-known "Audio EQ Cookbook"
//! (R. Bristow-Johnson) coefficient formulas, run in transposed direct form II with f64 state.
//! The web client evaluates the same formulas to draw the response curve, so what you see is
//! what gets applied.

use serde::{Deserialize, Serialize};

pub const MAX_BANDS: usize = 10;

/// Names of the web app's built-in presets (own presets can't take them).
pub const BUILTIN_PRESETS: [&str; 7] = ["Flat", "Bass boost", "Warm", "Vocal", "Bright", "Loudness", "Late night"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BandKind {
    Peak,
    LowShelf,
    HighShelf,
    LowPass,
    HighPass,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Band {
    pub kind: BandKind,
    /// Centre / corner frequency in Hz.
    pub freq: f64,
    /// Gain in dB (ignored by low/high pass).
    #[serde(default)]
    pub gain_db: f64,
    /// Quality factor: higher is narrower.
    #[serde(default = "default_q")]
    pub q: f64,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

fn default_q() -> f64 {
    0.9
}
fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EqSettings {
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// Gain applied before the filters, in dB.
    #[serde(default)]
    pub preamp_db: f64,
    /// Older setting: lower the preamp automatically (now `level`; kept so older clients and
    /// saved EQs keep working: true reads as "matched", false as "manual").
    #[serde(default = "default_true")]
    pub auto_preamp: bool,
    /// How the level is kept (playback fine-tuning plan): matched loudness (with the peak
    /// limiter), safe (lower by the largest boost), or the manual preamp only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub level: Option<Level>,
    pub bands: Vec<Band>,
}

/// How an EQ (or a correction's headroom) keeps the level.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Level {
    /// As loud as without the EQ, measured like hearing (`crate::loudness`); rare peaks are
    /// caught by the peak limiter.
    Matched,
    /// Lowered by the curve's largest boost: never over full scale, but boosts make it quieter.
    Safe,
    /// Only the preamp set by hand.
    Manual,
}

impl EqSettings {
    pub fn validate(&mut self) -> anyhow::Result<()> {
        if let Some(l) = self.level {
            self.auto_preamp = l != Level::Manual;
        }
        if self.bands.len() > MAX_BANDS {
            anyhow::bail!("at most {MAX_BANDS} bands");
        }
        if !self.preamp_db.is_finite() || self.preamp_db.abs() > 24.0 {
            anyhow::bail!("preamp must be between -24 and +24 dB");
        }
        for b in &mut self.bands {
            if !(b.freq.is_finite() && b.gain_db.is_finite() && b.q.is_finite()) {
                anyhow::bail!("band values must be numbers");
            }
            b.freq = b.freq.clamp(10.0, 24_000.0);
            b.gain_db = b.gain_db.clamp(-24.0, 24.0);
            b.q = b.q.clamp(0.1, 18.0);
        }
        Ok(())
    }

    /// Does this setting change the sound at all?
    pub fn is_active(&self) -> bool {
        self.enabled && (self.preamp_db != 0.0 || self.bands.iter().any(|b| b.enabled && (b.gain_db != 0.0 || matches!(b.kind, BandKind::LowPass | BandKind::HighPass))))
    }

    /// Combined response of all bands at `freq` (dB), excluding the preamp.
    pub fn response_db(&self, freq: f64, rate: f64) -> f64 {
        self.bands.iter().filter(|b| b.enabled).map(|b| Coef::new(b, rate).magnitude_db(freq, rate)).sum()
    }

    /// The largest gain at any frequency (dB): the effective preamp plus the curve's largest
    /// boost. Above 0 the peak limiter is armed.
    pub fn max_gain_db(&self, rate: f64) -> f64 {
        let max = (0..240).map(|i| 20.0 * 1000f64.powf(i as f64 / 239.0)).filter(|f| *f < rate * 0.49).map(|f| self.response_db(f, rate)).fold(f64::MIN, f64::max).max(0.0);
        self.effective_preamp_db(rate) + max
    }

    /// The level mode in effect: `level`, or for EQs saved before it existed, "matched" when they
    /// had the automatic preamp and "manual" when not.
    pub fn level(&self) -> Level {
        self.level.unwrap_or(if self.auto_preamp { Level::Matched } else { Level::Manual })
    }

    /// How much louder (dB, K-weighted, on typical music) the curve makes things.
    pub fn loudness_db(&self, rate: f64) -> f64 {
        crate::loudness::delta_db(|f| self.response_db(f.min(rate * 0.49), rate))
    }

    /// Effective preamp in dB, including the automatic part of the level mode: matched
    /// compensates the curve's loudness change, safe lowers by its largest boost.
    pub fn effective_preamp_db(&self, rate: f64) -> f64 {
        match self.level() {
            Level::Manual => self.preamp_db,
            Level::Matched => self.preamp_db - self.loudness_db(rate),
            Level::Safe => {
                let max = (0..240)
                    .map(|i| 20.0 * 1000f64.powf(i as f64 / 239.0)) // 20 Hz .. 20 kHz
                    .filter(|f| *f < rate * 0.49)
                    .map(|f| self.response_db(f, rate))
                    .fold(0.0f64, f64::max);
                self.preamp_db - max
            }
        }
    }
}

/// Normalised biquad coefficients (a0 = 1).
#[derive(Debug, Clone, Copy)]
pub struct Coef {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
}

impl Coef {
    pub fn new(b: &Band, rate: f64) -> Self {
        let f = b.freq.min(rate * 0.49).max(1.0);
        let w0 = 2.0 * std::f64::consts::PI * f / rate;
        let (sin, cos) = w0.sin_cos();
        let alpha = sin / (2.0 * b.q);
        let a = 10f64.powf(b.gain_db / 40.0);
        let sa = 2.0 * a.sqrt() * alpha;
        let (b0, b1, b2, a0, a1, a2) = match b.kind {
            BandKind::Peak => (1.0 + alpha * a, -2.0 * cos, 1.0 - alpha * a, 1.0 + alpha / a, -2.0 * cos, 1.0 - alpha / a),
            BandKind::LowShelf => (
                a * ((a + 1.0) - (a - 1.0) * cos + sa),
                2.0 * a * ((a - 1.0) - (a + 1.0) * cos),
                a * ((a + 1.0) - (a - 1.0) * cos - sa),
                (a + 1.0) + (a - 1.0) * cos + sa,
                -2.0 * ((a - 1.0) + (a + 1.0) * cos),
                (a + 1.0) + (a - 1.0) * cos - sa,
            ),
            BandKind::HighShelf => (
                a * ((a + 1.0) + (a - 1.0) * cos + sa),
                -2.0 * a * ((a - 1.0) + (a + 1.0) * cos),
                a * ((a + 1.0) + (a - 1.0) * cos - sa),
                (a + 1.0) - (a - 1.0) * cos + sa,
                2.0 * ((a - 1.0) - (a + 1.0) * cos),
                (a + 1.0) - (a - 1.0) * cos - sa,
            ),
            BandKind::LowPass => ((1.0 - cos) / 2.0, 1.0 - cos, (1.0 - cos) / 2.0, 1.0 + alpha, -2.0 * cos, 1.0 - alpha),
            BandKind::HighPass => ((1.0 + cos) / 2.0, -(1.0 + cos), (1.0 + cos) / 2.0, 1.0 + alpha, -2.0 * cos, 1.0 - alpha),
        };
        Self { b0: b0 / a0, b1: b1 / a0, b2: b2 / a0, a1: a1 / a0, a2: a2 / a0 }
    }

    /// The coefficients as [b0, b1, b2, a1, a2] (for the correction chain, `crate::correction`).
    pub fn coeffs(&self) -> [f64; 5] {
        [self.b0, self.b1, self.b2, self.a1, self.a2]
    }

    /// |H(e^jw)| in dB at `freq`.
    pub fn magnitude_db(&self, freq: f64, rate: f64) -> f64 {
        let w = 2.0 * std::f64::consts::PI * freq / rate;
        let (s1, c1) = w.sin_cos();
        let (s2, c2) = (2.0 * w).sin_cos();
        let (nr, ni) = (self.b0 + self.b1 * c1 + self.b2 * c2, -(self.b1 * s1 + self.b2 * s2));
        let (dr, di) = (1.0 + self.a1 * c1 + self.a2 * c2, -(self.a1 * s1 + self.a2 * s2));
        let mag2 = (nr * nr + ni * ni) / (dr * dr + di * di).max(1e-30);
        10.0 * mag2.max(1e-30).log10()
    }
}

/// Running equalizer for one output stream.
#[derive(Clone)]
pub struct EqProcessor {
    version: u64,
    rate: u32,
    channels: usize,
    preamp: f64,
    coefs: Vec<Coef>,
    /// Per band, per channel: (z1, z2).
    state: Vec<[f64; 2]>,
    active: bool,
}

impl EqProcessor {
    pub fn new() -> Self {
        Self { version: u64::MAX, rate: 0, channels: 0, preamp: 1.0, coefs: Vec::new(), state: Vec::new(), active: false }
    }

    /// Rebuild filters when the settings (by version), rate or channel count change.
    /// Filter memory is kept when the band layout stays the same, so dragging a band doesn't click.
    pub fn update(&mut self, version: u64, settings: Option<&EqSettings>, rate: u32, channels: usize) {
        if version == self.version && rate == self.rate && channels == self.channels {
            return;
        }
        let old_len = self.coefs.len();
        let same_shape = rate == self.rate && channels == self.channels;
        self.version = version;
        self.rate = rate;
        self.channels = channels;
        match settings.filter(|s| s.is_active()) {
            Some(s) => {
                self.coefs = s.bands.iter().filter(|b| b.enabled).map(|b| Coef::new(b, rate as f64)).collect();
                self.preamp = 10f64.powf(s.effective_preamp_db(rate as f64) / 20.0);
                self.active = true;
            }
            None => {
                self.coefs.clear();
                self.active = false;
            }
        }
        if !(same_shape && old_len == self.coefs.len()) {
            self.state = vec![[0.0; 2]; self.coefs.len() * channels];
        }
    }

    pub fn active(&self) -> bool {
        self.active
    }

    /// Filter interleaved samples in place.
    pub fn process(&mut self, samples: &mut [f32]) {
        if !self.active || self.channels == 0 {
            return;
        }
        let ch = self.channels;
        for frame in samples.chunks_exact_mut(ch) {
            for (c, s) in frame.iter_mut().enumerate() {
                let mut x = *s as f64 * self.preamp;
                for (bi, k) in self.coefs.iter().enumerate() {
                    let z = &mut self.state[bi * ch + c];
                    let y = k.b0 * x + z[0];
                    z[0] = k.b1 * x - k.a1 * y + z[1];
                    z[1] = k.b2 * x - k.a2 * y;
                    x = y;
                }
                *s = x as f32;
            }
        }
    }
}

impl Default for EqProcessor {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn band(kind: BandKind, freq: f64, gain_db: f64, q: f64) -> Band {
        Band { kind, freq, gain_db, q, enabled: true }
    }

    /// Run a sine through the processor and measure the output level (dB) after settling.
    fn measure(p: &mut EqProcessor, freq: f64, rate: f64) -> f64 {
        let n = rate as usize;
        let mut buf: Vec<f32> = (0..n).map(|i| (0.25 * (2.0 * std::f64::consts::PI * freq * i as f64 / rate).sin()) as f32).collect();
        p.process(&mut buf);
        let tail = &buf[n / 2..];
        let rms = (tail.iter().map(|x| (*x as f64).powi(2)).sum::<f64>() / tail.len() as f64).sqrt();
        20.0 * (rms / (0.25 / 2f64.sqrt())).log10()
    }

    #[test]
    fn peak_and_shelves_match_their_curves() {
        let rate = 48_000.0;
        let s = EqSettings {
            enabled: true,
            preamp_db: 0.0,
            auto_preamp: false,
            level: None,
            bands: vec![band(BandKind::Peak, 1000.0, 6.0, 1.0), band(BandKind::LowShelf, 100.0, -4.0, 0.7), band(BandKind::HighShelf, 8000.0, 3.0, 0.7)],
        };
        for f in [50.0, 1000.0, 3000.0, 15000.0] {
            let mut p = EqProcessor::new();
            p.update(1, Some(&s), 48_000, 1);
            let got = measure(&mut p, f, rate);
            let want = s.response_db(f, rate);
            assert!((got - want).abs() < 0.2, "{f} Hz: measured {got:.2} dB, curve {want:.2} dB");
        }
        assert!((s.response_db(1000.0, rate) - 6.0).abs() < 0.3);
    }

    #[test]
    fn auto_preamp_prevents_boost_above_0db() {
        let s = EqSettings { enabled: true, preamp_db: 0.0, auto_preamp: true, level: Some(Level::Safe), bands: vec![band(BandKind::Peak, 60.0, 9.0, 0.8)] };
        let pre = s.effective_preamp_db(44_100.0);
        assert!((pre + 9.0).abs() < 0.3, "{pre}");
        // saved before levels existed with the automatic preamp: matched, a much smaller cut
        let old = EqSettings { level: None, ..s.clone() };
        assert_eq!(old.level(), Level::Matched);
        let m = old.effective_preamp_db(44_100.0);
        assert!(m < 0.0 && m > -4.0, "{m}");
        assert!(old.max_gain_db(44_100.0) > 0.0, "the limiter is armed");
        let manual = EqSettings { auto_preamp: false, level: None, ..s.clone() };
        assert_eq!(manual.level(), Level::Manual);
        assert_eq!(manual.effective_preamp_db(44_100.0), 0.0);
        let flat = EqSettings { enabled: true, preamp_db: 0.0, auto_preamp: true, level: None, bands: vec![band(BandKind::Peak, 60.0, 0.0, 1.0)] };
        assert!(!flat.is_active());
    }

    #[test]
    fn low_pass_cuts() {
        let s = EqSettings { enabled: true, preamp_db: 0.0, auto_preamp: false, level: None, bands: vec![band(BandKind::LowPass, 500.0, 0.0, 0.707)] };
        let mut p = EqProcessor::new();
        p.update(1, Some(&s), 44_100, 1);
        assert!(measure(&mut p, 5000.0, 44_100.0) < -30.0);
        let mut p = EqProcessor::new();
        p.update(1, Some(&s), 44_100, 1);
        assert!(measure(&mut p, 100.0, 44_100.0).abs() < 0.5);
    }

    #[test]
    fn validate_clamps_and_limits() {
        let mut s = EqSettings { enabled: true, preamp_db: 0.0, auto_preamp: true, level: None, bands: vec![band(BandKind::Peak, 5.0, 40.0, 50.0)] };
        s.validate().unwrap();
        assert_eq!((s.bands[0].freq, s.bands[0].gain_db, s.bands[0].q), (10.0, 24.0, 18.0));
        s.bands = vec![band(BandKind::Peak, 100.0, 0.0, 1.0); 11];
        assert!(s.validate().is_err());
    }
}
