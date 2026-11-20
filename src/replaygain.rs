//! ReplayGain: even loudness from the gain values in the files' tags. Applied in the zone
//! player right after decoding (so EQ, volume and the spectrum see the levelled signal), limited
//! by the stored peak so nothing clips.

use parking_lot::RwLock;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    #[default]
    Off,
    Track,
    Album,
    /// Album gain when an album plays in order, track gain otherwise (shuffle, mixed queues).
    Auto,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Default)]
pub struct Config {
    pub mode: Mode,
    /// Added to the tag gain (dB); ReplayGain targets about −18 LUFS, many like +3 to +6.
    #[serde(default)]
    pub preamp_db: f64,
}

static CONFIG: RwLock<Config> = RwLock::new(Config { mode: Mode::Off, preamp_db: 0.0 });

pub fn config() -> Config {
    *CONFIG.read()
}

pub fn set(c: Config) {
    *CONFIG.write() = Config { mode: c.mode, preamp_db: c.preamp_db.clamp(-15.0, 15.0) };
}

/// Linear gain for a track: `tags` = [track gain dB, track peak, album gain dB, album peak];
/// `album_context`: the track plays as part of its album (for `Auto`).
pub fn gain(tags: Option<&[Option<f64>; 4]>, album_context: bool) -> f32 {
    let c = config();
    let Some(t) = tags else { return 1.0 };
    let use_album = match c.mode {
        Mode::Off => return 1.0,
        Mode::Track => false,
        Mode::Album => true,
        Mode::Auto => album_context,
    };
    let (g, peak) = if use_album && t[2].is_some() { (t[2], t[3]) } else { (t[0].or(t[2]), t[1].or(t[3])) };
    let Some(g) = g else { return 1.0 };
    let mut lin = 10f64.powf((g + c.preamp_db) / 20.0);
    if let Some(p) = peak.filter(|p| *p > 0.0) {
        lin = lin.min(1.0 / p); // never push the loudest sample over full scale
    }
    lin as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gains() {
        let tags = [Some(-6.0), Some(0.9), Some(-8.0), Some(0.95)];
        set(Config { mode: Mode::Off, preamp_db: 0.0 });
        assert_eq!(gain(Some(&tags), true), 1.0);
        set(Config { mode: Mode::Track, preamp_db: 0.0 });
        assert!((gain(Some(&tags), true) - 0.501).abs() < 0.01);
        set(Config { mode: Mode::Auto, preamp_db: 0.0 });
        assert!((gain(Some(&tags), true) - 0.398).abs() < 0.01); // album
        assert!((gain(Some(&tags), false) - 0.501).abs() < 0.01); // track
        // A positive gain is limited by the peak.
        set(Config { mode: Mode::Track, preamp_db: 0.0 });
        assert!((gain(Some(&[Some(6.0), Some(0.8), None, None]), false) - 1.25).abs() < 0.001);
        assert_eq!(gain(None, false), 1.0);
        set(Config::default());
    }
}
