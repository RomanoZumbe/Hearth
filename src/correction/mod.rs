//! The per-output correction chain (room correction plan, part A).
//!
//! After the content EQ (album/track/speaker EQ, `crate::eq`), every output can run a chain of
//! **stages** that belong to the room and the speakers rather than to taste:
//!
//! ```text
//! headroom → correction stages (parametric EQ, FIR) → speaker setup (crossover, routing,
//!            level, polarity, delay) → clip detection (in the player) → output
//! ```
//!
//! - **Stage registry** ([`STAGES`]): each stage has an id, a slot, a factory that builds it
//!   from the output's [`Correction`] config (or declines: not configured), the largest boost
//!   it can make (for automatic headroom) and the latency it adds. New stages (crossfeed,
//!   loudness) slot in by adding an entry.
//! - **Processing** is f64, per channel, on interleaved frames. A disabled or empty config
//!   leaves the samples untouched (bit-exact bypass).
//! - **Changes** rebuild the chain at the next block; the old chain is mixed out over 10 ms so
//!   a change (or A/B) doesn't click.
//! - **Latency** ([`Correction::latency_ns`]) is known from the config alone (DSP latency plus
//!   the acoustic delay of the farthest speaker), so group sync can count it before playback.

pub mod fir;
pub mod limiter;
pub mod peq;
pub mod record;
pub mod speakers;
pub mod testtone;

use serde::{Deserialize, Serialize};

/// Speed of sound used for speaker distances (m/s, ~20 °C).
pub const SPEED_OF_SOUND: f64 = 343.2;

/// Where in the chain a stage runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Slot {
    /// Room correction: filters made for the room (measured, imported or by hand).
    Correction,
    /// Speaker setup: bass management, routing, levels, polarity, distances.
    Speakers,
}

/// A running stage. Buffers are interleaved f64 frames with `channels` samples each.
pub trait Stage: Send {
    fn id(&self) -> &'static str;
    /// Frames of delay this stage adds to everything (not per-channel alignment delays).
    fn latency_frames(&self) -> usize {
        0
    }
    fn process(&mut self, buf: &mut [f64], channels: usize);
}

/// A registered stage kind.
pub struct StageDef {
    pub id: &'static str,
    pub slot: Slot,
    /// Build the stage for this config, rate and channel count; `None` when it has nothing to do.
    pub build: fn(&Correction, u32, usize) -> Option<Box<dyn Stage>>,
    /// The largest boost (dB) the stage can make at any frequency, for automatic headroom.
    pub max_boost_db: fn(&Correction, f64) -> f64,
    /// Latency (ns) the stage adds, known from the config (for group sync).
    pub latency_ns: fn(&Correction) -> i64,
}

fn zero_boost(_: &Correction, _: f64) -> f64 {
    0.0
}
fn zero_latency(_: &Correction) -> i64 {
    0
}

/// All stage kinds, in chain order (correction slot first, then speaker setup).
pub static STAGES: &[StageDef] = &[
    StageDef { id: "peq", slot: Slot::Correction, build: peq::build, max_boost_db: peq::max_boost_db, latency_ns: zero_latency },
    StageDef { id: "fir", slot: Slot::Correction, build: fir::build, max_boost_db: fir::max_boost_db, latency_ns: fir::latency_ns },
    StageDef { id: "crossover", slot: Slot::Speakers, build: speakers::build_crossover, max_boost_db: zero_boost, latency_ns: zero_latency },
    StageDef { id: "routing", slot: Slot::Speakers, build: speakers::build_routing, max_boost_db: zero_boost, latency_ns: zero_latency },
    StageDef { id: "level", slot: Slot::Speakers, build: speakers::build_level, max_boost_db: speakers::level_boost_db, latency_ns: zero_latency },
    StageDef { id: "delay", slot: Slot::Speakers, build: speakers::build_delay, max_boost_db: zero_boost, latency_ns: speakers::acoustic_latency_ns },
];

// ---------- the config ----------

/// Which channels a band applies to.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Channel {
    #[default]
    Both,
    Left,
    Right,
}

impl Channel {
    pub fn applies(self, c: usize) -> bool {
        match self {
            Channel::Both => true,
            Channel::Left => c == 0,
            Channel::Right => c == 1,
        }
    }
}

/// A parametric band of the correction (the EQ's band plus the channel it applies to).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PeqBand {
    #[serde(flatten)]
    pub band: crate::eq::Band,
    #[serde(default)]
    pub channel: Channel,
}

/// Gain before the correction, so its boosts can't clip.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Headroom {
    /// Lower the level by the chain's largest boost automatically.
    #[serde(default = "yes")]
    pub auto: bool,
    /// Manual headroom (dB, ≤ 0), used when `auto` is off.
    #[serde(default)]
    pub db: f64,
    /// The level mode (playback fine-tuning plan): matched loudness with the peak limiter, safe
    /// (lower by the largest boost) or manual. Saved corrections without it: automatic headroom
    /// reads as "matched", manual as "manual".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<crate::eq::Level>,
}

impl Headroom {
    pub fn mode(&self) -> crate::eq::Level {
        self.mode.unwrap_or(if self.auto { crate::eq::Level::Matched } else { crate::eq::Level::Manual })
    }
}

impl Default for Headroom {
    fn default() -> Self {
        Self { auto: true, db: 0.0, mode: None }
    }
}

/// Where the correction came from.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    #[default]
    Manual,
    Measured,
    Imported,
}

fn yes() -> bool {
    true
}
fn v1() -> u32 {
    1
}

/// An output's correction and speaker setup (stored per output, `output_correction`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Correction {
    #[serde(default = "v1")]
    pub version: u32,
    /// Off: the chain is bypassed (A/B), the settings stay.
    #[serde(default = "yes")]
    pub enabled: bool,
    #[serde(default)]
    pub headroom: Headroom,
    #[serde(default)]
    pub peq: Vec<PeqBand>,
    #[serde(default)]
    pub speakers: speakers::Speakers,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fir: Option<fir::FirConfig>,
    #[serde(default)]
    pub source: Source,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub measurement_id: Option<String>,
}

impl Default for Correction {
    fn default() -> Self {
        Self { version: 1, enabled: true, headroom: Headroom::default(), peq: Vec::new(), speakers: Default::default(), fir: None, source: Source::Manual, target: None, measurement_id: None }
    }
}

/// At most this many correction bands per channel.
pub const MAX_PEQ_PER_CHANNEL: usize = 20;

impl Correction {
    /// Check and clamp values; refuse what can't be applied.
    pub fn validate(&mut self) -> anyhow::Result<()> {
        if self.version != 1 {
            anyhow::bail!("unknown correction version {}", self.version);
        }
        for c in 0..2 {
            if self.peq.iter().filter(|b| b.channel.applies(c)).count() > MAX_PEQ_PER_CHANNEL {
                anyhow::bail!("at most {MAX_PEQ_PER_CHANNEL} bands per channel");
            }
        }
        for b in &mut self.peq {
            let band = &mut b.band;
            if !(band.freq.is_finite() && band.gain_db.is_finite() && band.q.is_finite()) {
                anyhow::bail!("band values must be numbers");
            }
            band.freq = band.freq.clamp(10.0, 24_000.0);
            band.gain_db = band.gain_db.clamp(-24.0, 24.0);
            band.q = band.q.clamp(0.1, 18.0);
        }
        if !self.headroom.db.is_finite() {
            anyhow::bail!("headroom must be a number");
        }
        self.headroom.db = self.headroom.db.clamp(-24.0, 0.0);
        self.speakers.validate()?;
        if let Some(f) = &self.fir {
            f.validate()?;
        }
        Ok(())
    }

    /// Does the chain change the sound at all? (Off, or nothing configured: bypass.)
    pub fn is_active(&self) -> bool {
        self.enabled && (STAGES.iter().any(|d| (d.build)(self, 48_000, 2).is_some()) || self.headroom_db(48_000.0) != 0.0)
    }

    /// The largest gain the chain can apply at any frequency (dB): headroom plus every
    /// stage's largest boost. Above 0 the peak limiter is armed.
    pub fn max_gain_db(&self, rate: f64) -> f64 {
        self.headroom_db(rate) + STAGES.iter().map(|d| (d.max_boost_db)(self, rate)).sum::<f64>()
    }

    /// The gain applied before the stages (dB): matched compensates the room correction's
    /// loudness change (its parametric bands and FIR; speaker levels are deliberate and stay),
    /// safe lowers by the chain's largest boost, manual is the value set.
    pub fn headroom_db(&self, rate: f64) -> f64 {
        match self.headroom.mode() {
            crate::eq::Level::Manual => self.headroom.db,
            crate::eq::Level::Safe => -STAGES.iter().map(|d| (d.max_boost_db)(self, rate)).sum::<f64>().max(0.0),
            crate::eq::Level::Matched => -self.loudness_db(rate),
        }
    }

    /// How much louder (dB, K-weighted) the room correction makes typical music: its bands per
    /// channel plus the FIR, averaged over the two channels by power.
    pub fn loudness_db(&self, rate: f64) -> f64 {
        let fir = self.fir.as_ref().filter(|f| f.enabled).and_then(|f| f.data.as_ref().map(|d| (f, d)));
        let per: Vec<f64> = (0..2)
            .map(|c| {
                let peq = crate::loudness::delta_db(|f| peq::response_db(self, c, f.min(rate * 0.49), rate));
                let fir_db = fir.map_or(0.0, |(f, d)| fir::loudness_db(d, c, f.rate));
                peq + fir_db
            })
            .collect();
        let d = 10.0 * (per.iter().map(|d| 10f64.powf(d / 10.0)).sum::<f64>() / per.len() as f64).log10();
        if d.abs() < 1e-6 { 0.0 } else { d }
    }

    /// Latency (ns) of the whole chain, known from the config: DSP latency plus the acoustic
    /// delay of the farthest speaker. Group sync adds it to the output's latency.
    pub fn latency_ns(&self) -> i64 {
        if !self.enabled {
            return 0;
        }
        STAGES.iter().map(|d| (d.latency_ns)(self)).sum()
    }
}

// ---------- the running chain ----------

struct Running {
    gain: f64,
    stages: Vec<Box<dyn Stage>>,
}

impl Running {
    fn run(&mut self, buf: &mut [f64], ch: usize) {
        if self.gain != 1.0 {
            for x in buf.iter_mut() {
                *x *= self.gain;
            }
        }
        for s in &mut self.stages {
            s.process(buf, ch);
        }
    }
}

/// The chain for one output stream.
pub struct Chain {
    version: u64,
    rate: u32,
    channels: usize,
    cur: Option<Running>,
    /// The previous chain, mixed out over `left` of `total` frames after a change.
    fade: Option<(Option<Running>, usize, usize)>,
    buf: Vec<f64>,
    old: Vec<f64>,
    ids: Vec<&'static str>,
}

impl Default for Chain {
    fn default() -> Self {
        Self::new()
    }
}

impl Chain {
    pub fn new() -> Self {
        Self { version: u64::MAX, rate: 0, channels: 0, cur: None, fade: None, buf: Vec::new(), old: Vec::new(), ids: Vec::new() }
    }

    fn build(cfg: Option<&Correction>, rate: u32, ch: usize) -> Option<Running> {
        let cfg = cfg.filter(|c| c.is_active())?;
        let stages: Vec<Box<dyn Stage>> = STAGES.iter().filter_map(|d| (d.build)(cfg, rate, ch)).collect();
        let gain = 10f64.powf(cfg.headroom_db(rate as f64) / 20.0);
        if stages.is_empty() && gain == 1.0 {
            return None;
        }
        Some(Running { gain, stages })
    }

    /// Rebuild when the config (by version), rate or channel count changed. A change of config
    /// at the same rate fades from the old chain to the new one.
    pub fn update(&mut self, version: u64, cfg: Option<&Correction>, rate: u32, channels: usize) {
        if version == self.version && rate == self.rate && channels == self.channels {
            return;
        }
        let same_shape = rate == self.rate && channels == self.channels && self.version != u64::MAX;
        let next = Self::build(cfg, rate, channels);
        self.ids = next.as_ref().map(|r| r.stages.iter().map(|s| s.id()).collect()).unwrap_or_default();
        let prev = std::mem::replace(&mut self.cur, next);
        if same_shape && (prev.is_some() || self.cur.is_some()) {
            let total = (rate as usize / 100).max(1);
            self.fade = Some((prev, total, total));
        } else {
            self.fade = None;
        }
        self.version = version;
        self.rate = rate;
        self.channels = channels;
    }

    /// The config version the chain was built for (`u64::MAX` before the first build).
    pub fn version(&self) -> u64 {
        self.version
    }

    /// Something to do (a chain, or a fade still running)?
    pub fn active(&self) -> bool {
        self.cur.is_some() || self.fade.is_some()
    }

    /// The running stages' ids (for the signal path).
    pub fn stage_ids(&self) -> &[&'static str] {
        &self.ids
    }

    /// Process interleaved samples in place.
    pub fn process(&mut self, samples: &mut [f32]) {
        let ch = self.channels;
        if !self.active() || ch == 0 {
            return;
        }
        self.buf.clear();
        self.buf.extend(samples.iter().map(|&x| x as f64));
        let fade_n = self.fade.as_ref().map(|f| (f.1 * ch).min(self.buf.len())).unwrap_or(0);
        if fade_n > 0 {
            self.old.clear();
            self.old.extend_from_slice(&self.buf[..fade_n]);
        }
        if let Some(r) = self.cur.as_mut() {
            r.run(&mut self.buf, ch);
        }
        if let Some((prev, left, total)) = self.fade.as_mut() {
            if let Some(p) = prev.as_mut() {
                p.run(&mut self.old[..fade_n], ch);
            }
            let done = *total - *left;
            for i in 0..fade_n / ch {
                let w = (done + i + 1) as f64 / *total as f64;
                for k in i * ch..(i + 1) * ch {
                    self.buf[k] = self.old[k] * (1.0 - w) + self.buf[k] * w;
                }
            }
            *left -= fade_n / ch;
            if *left == 0 {
                self.fade = None;
            }
        }
        for (s, x) in samples.iter_mut().zip(&self.buf) {
            *s = *x as f32;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::eq::{Band, BandKind};

    fn peak(freq: f64, gain_db: f64, channel: Channel) -> PeqBand {
        PeqBand { band: Band { kind: BandKind::Peak, freq, gain_db, q: 2.0, enabled: true }, channel }
    }

    fn noise(frames: usize) -> Vec<f32> {
        let mut x = 12345u32;
        (0..frames * 2)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 17;
                x ^= x << 5;
                (x as f32 / u32::MAX as f32 - 0.5) * 0.5
            })
            .collect()
    }

    #[test]
    fn bypass_is_bit_exact() {
        let input = noise(4800);
        for cfg in [None, Some(Correction { enabled: false, peq: vec![peak(100.0, -6.0, Channel::Both)], ..Default::default() }), Some(Correction::default())] {
            let mut c = Chain::new();
            c.update(1, cfg.as_ref(), 48_000, 2);
            let mut out = input.clone();
            c.process(&mut out);
            assert_eq!(out, input, "{cfg:?}");
            assert!(!c.active());
        }
    }

    #[test]
    fn per_channel_bands_only_touch_their_channel() {
        let cfg = Correction { peq: vec![peak(1000.0, -12.0, Channel::Left)], headroom: Headroom { auto: false, db: 0.0, mode: None }, ..Default::default() };
        let mut c = Chain::new();
        c.update(1, Some(&cfg), 48_000, 2);
        let input = noise(4800);
        let mut out = input.clone();
        c.process(&mut out);
        let right_same = out.iter().skip(1).step_by(2).zip(input.iter().skip(1).step_by(2)).all(|(a, b)| (a - b).abs() < 1e-6);
        let left_changed = out.iter().step_by(2).zip(input.iter().step_by(2)).any(|(a, b)| (a - b).abs() > 1e-3);
        assert!(right_same && left_changed);
    }

    #[test]
    fn automatic_headroom_takes_the_largest_boost() {
        let safe = || Headroom { auto: true, db: 0.0, mode: Some(crate::eq::Level::Safe) };
        let cfg = Correction { peq: vec![peak(60.0, 4.0, Channel::Both), peak(2000.0, -8.0, Channel::Both)], headroom: safe(), ..Default::default() };
        let h = cfg.headroom_db(48_000.0);
        assert!((h + 4.0).abs() < 0.2, "{h}");
        let cuts = Correction { peq: vec![peak(60.0, -4.0, Channel::Both)], headroom: safe(), ..Default::default() };
        assert_eq!(cuts.headroom_db(48_000.0), 0.0);
        // matched (the default): compensates the loudness change; a cut is made up, a boost costs
        // far less than its peak
        let matched_cut = Correction { peq: vec![peak(1000.0, -6.0, Channel::Both)], ..Default::default() };
        assert!(matched_cut.headroom_db(48_000.0) > 0.0, "a cut is compensated upwards");
        let matched_boost = Correction { peq: vec![peak(60.0, 4.0, Channel::Both)], ..Default::default() };
        let hb = matched_boost.headroom_db(48_000.0);
        assert!(hb < 0.0 && hb > -2.0, "{hb}");
        assert!(matched_boost.max_gain_db(48_000.0) > 0.0, "peaks can exceed full scale: the limiter is armed");
        let manual = Correction { headroom: Headroom { auto: false, db: -3.0, mode: None }, ..Default::default() };
        assert_eq!(manual.headroom_db(48_000.0), -3.0);
        assert!(manual.is_active(), "manual headroom alone changes the sound");
    }

    #[test]
    fn a_change_fades_instead_of_jumping() {
        let on = Correction { peq: vec![peak(1000.0, -12.0, Channel::Both)], headroom: Headroom { auto: false, db: 0.0, mode: None }, ..Default::default() };
        let mut c = Chain::new();
        c.update(1, Some(&on), 48_000, 2);
        let tone: Vec<f32> = (0..9600)
            .flat_map(|i| {
                let v = (i as f32 * 2.0 * std::f32::consts::PI * 1000.0 / 48_000.0).sin() * 0.5;
                [v, v]
            })
            .collect();
        let mut warm = tone.clone();
        c.process(&mut warm);
        // switch it off (A/B): the next block starts where the filtered signal was
        c.update(2, Some(&Correction { enabled: false, ..on.clone() }), 48_000, 2);
        assert!(c.active(), "fading out");
        let mut out = tone.clone();
        c.process(&mut out);
        let first = out[0].abs();
        assert!(first < 0.3, "no jump to the unfiltered level at once: {first}");
        assert!(!c.active(), "the fade is over after 10 ms");
        let mut after = tone.clone();
        c.process(&mut after);
        assert_eq!(after, tone);
    }

    #[test]
    fn config_checks() {
        let mut too_many = Correction { peq: (0..21).map(|i| peak(100.0 + i as f64, -1.0, Channel::Left)).collect(), ..Default::default() };
        assert!(too_many.validate().is_err());
        let mut ok = Correction {
            peq: (0..20).map(|i| peak(100.0 + i as f64, -1.0, Channel::Left)).chain((0..20).map(|_| peak(80.0, -1.0, Channel::Right))).collect(),
            headroom: Headroom { auto: false, db: 5.0, mode: None },
            ..Default::default()
        };
        ok.validate().unwrap();
        assert_eq!(ok.headroom.db, 0.0, "headroom can't add gain");
        let json = serde_json::to_value(&Correction::default()).unwrap();
        let back: Correction = serde_json::from_value(json).unwrap();
        assert_eq!(back, Correction::default());
        let old: Correction = serde_json::from_str("{}").unwrap();
        assert!(old.enabled && old.headroom.auto && old.version == 1);
    }
}
