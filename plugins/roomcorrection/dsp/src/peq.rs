//! The response of parametric bands: the same RBJ biquads as Hearth's EQ (`src/eq.rs`) and
//! correction chain, so the predicted curve is what the speaker will do.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Peak,
    LowShelf,
    HighShelf,
    LowPass,
    HighPass,
}

/// A band as Hearth's correction stores it (`kind`, `freq`, `gain_db`, `q`, `channel`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Band {
    pub kind: Kind,
    pub freq: f64,
    #[serde(default)]
    pub gain_db: f64,
    #[serde(default = "default_q")]
    pub q: f64,
    /// "both", "left" or "right".
    #[serde(default = "both")]
    pub channel: String,
}

fn default_q() -> f64 {
    0.707
}
fn both() -> String {
    "both".into()
}

impl Band {
    pub fn peak(freq: f64, gain_db: f64, q: f64) -> Self {
        Band { kind: Kind::Peak, freq, gain_db, q, channel: both() }
    }

    /// Gain in dB at `f` (rate 48 kHz).
    pub fn response_db(&self, f: f64) -> f64 {
        let rate = crate::RATE as f64;
        let fc = self.freq.min(rate * 0.49).max(1.0);
        let w0 = 2.0 * std::f64::consts::PI * fc / rate;
        let (sin, cos) = w0.sin_cos();
        let alpha = sin / (2.0 * self.q.max(0.05));
        let a = 10f64.powf(self.gain_db / 40.0);
        let sa = 2.0 * a.sqrt() * alpha;
        let (b0, b1, b2, a0, a1, a2) = match self.kind {
            Kind::Peak => (1.0 + alpha * a, -2.0 * cos, 1.0 - alpha * a, 1.0 + alpha / a, -2.0 * cos, 1.0 - alpha / a),
            Kind::LowShelf => (
                a * ((a + 1.0) - (a - 1.0) * cos + sa),
                2.0 * a * ((a - 1.0) - (a + 1.0) * cos),
                a * ((a + 1.0) - (a - 1.0) * cos - sa),
                (a + 1.0) + (a - 1.0) * cos + sa,
                -2.0 * ((a - 1.0) + (a + 1.0) * cos),
                (a + 1.0) + (a - 1.0) * cos - sa,
            ),
            Kind::HighShelf => (
                a * ((a + 1.0) + (a - 1.0) * cos + sa),
                -2.0 * a * ((a - 1.0) + (a + 1.0) * cos),
                a * ((a + 1.0) + (a - 1.0) * cos - sa),
                (a + 1.0) - (a - 1.0) * cos + sa,
                2.0 * ((a - 1.0) - (a + 1.0) * cos),
                (a + 1.0) - (a - 1.0) * cos - sa,
            ),
            Kind::LowPass => ((1.0 - cos) / 2.0, 1.0 - cos, (1.0 - cos) / 2.0, 1.0 + alpha, -2.0 * cos, 1.0 - alpha),
            Kind::HighPass => ((1.0 + cos) / 2.0, -(1.0 + cos), (1.0 + cos) / 2.0, 1.0 + alpha, -2.0 * cos, 1.0 - alpha),
        };
        let w = 2.0 * std::f64::consts::PI * f / rate;
        let (s1, c1) = w.sin_cos();
        let (s2, c2) = (2.0 * w).sin_cos();
        let num = ((b0 + b1 * c1 + b2 * c2).powi(2) + (b1 * s1 + b2 * s2).powi(2)).sqrt();
        let den = ((a0 + a1 * c1 + a2 * c2).powi(2) + (a1 * s1 + a2 * s2).powi(2)).sqrt();
        20.0 * (num / den).max(1e-12).log10()
    }
}

/// The summed response of `bands` at each frequency.
pub fn response(bands: &[Band], freqs: &[f64]) -> Vec<f64> {
    freqs.iter().map(|&f| bands.iter().map(|b| b.response_db(f)).sum()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_peak_has_its_gain_at_its_frequency_and_none_far_away() {
        let b = Band::peak(100.0, -6.0, 4.0);
        assert!((b.response_db(100.0) + 6.0).abs() < 0.01);
        assert!(b.response_db(2000.0).abs() < 0.05);
        let s = Band { kind: Kind::LowShelf, freq: 100.0, gain_db: 4.0, q: 0.707, channel: "both".into() };
        assert!((s.response_db(20.0) - 4.0).abs() < 0.2);
        assert!(s.response_db(5000.0).abs() < 0.05);
    }

    #[test]
    fn serde_matches_hearths_bands() {
        let b: Band = serde_json::from_str(r#"{"kind":"low_shelf","freq":80,"gain_db":3,"q":0.7}"#).unwrap();
        assert_eq!(b.kind, Kind::LowShelf);
        assert_eq!(b.channel, "both");
    }
}
