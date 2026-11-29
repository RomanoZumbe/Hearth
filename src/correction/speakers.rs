//! Speaker setup stages: bass management, routing, levels and polarity, distances.
//!
//! - **Bass management:** Linkwitz-Riley crossovers (LR2, LR4, LR8: cascaded Butterworth
//!   sections with the exact Q values). The *mains* get the high-pass; a *sub* gets the mono
//!   sum, low-passed. A sub is its own output (e.g. a bridge in the same room), grouped with the
//!   mains so group sync keeps them together.
//! - **Routing:** swap left and right, or mono.
//! - **Level and polarity** per channel.
//! - **Distances:** each channel is delayed so all arrive together with the farthest one
//!   (fractional samples by 4-point Lagrange interpolation). The farthest speaker's own travel
//!   time is the output's acoustic latency, which group sync counts, so a sub and mains on
//!   different outputs line up too.

use serde::{Deserialize, Serialize};

use super::{Correction, SPEED_OF_SOUND, Stage};

/// What the output drives.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    /// Full-range speakers, no crossover.
    #[default]
    Full,
    /// Main speakers next to a subwoofer: they get the high-pass.
    Mains,
    /// A subwoofer: the mono sum, low-passed.
    Sub,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Crossover {
    /// Crossover frequency (Hz), 40–200.
    pub freq: f64,
    /// Linkwitz-Riley order: 2, 4 or 8.
    pub order: u8,
}

impl Default for Crossover {
    fn default() -> Self {
        Self { freq: 80.0, order: 4 }
    }
}

/// One channel's setup.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ChannelSetup {
    /// Level trim in dB (−20 … +6).
    #[serde(default)]
    pub level_db: f64,
    /// Distance from the listening seat in cm (0: not set).
    #[serde(default)]
    pub distance_cm: f64,
    /// Polarity inverted.
    #[serde(default)]
    pub invert: bool,
}

/// The output's speaker setup.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Speakers {
    #[serde(default)]
    pub role: Role,
    #[serde(default)]
    pub crossover: Crossover,
    /// Per channel (left, right; a sub uses the first).
    #[serde(default)]
    pub channels: Vec<ChannelSetup>,
    /// Swap left and right.
    #[serde(default)]
    pub swap: bool,
    /// Play both channels mixed to mono.
    #[serde(default)]
    pub mono: bool,
}

pub const MAX_DISTANCE_CM: f64 = 3000.0;

impl Speakers {
    pub fn validate(&mut self) -> anyhow::Result<()> {
        if self.channels.len() > 8 {
            anyhow::bail!("at most 8 channels");
        }
        if !self.crossover.freq.is_finite() {
            anyhow::bail!("crossover frequency must be a number");
        }
        self.crossover.freq = self.crossover.freq.clamp(40.0, 200.0);
        if ![2, 4, 8].contains(&self.crossover.order) {
            anyhow::bail!("crossover order must be 2, 4 or 8 (Linkwitz-Riley)");
        }
        for c in &mut self.channels {
            if !(c.level_db.is_finite() && c.distance_cm.is_finite()) {
                anyhow::bail!("levels and distances must be numbers");
            }
            c.level_db = c.level_db.clamp(-20.0, 6.0);
            c.distance_cm = c.distance_cm.clamp(0.0, MAX_DISTANCE_CM);
        }
        Ok(())
    }

    /// The setup of output channel `c` (a sub uses the first entry for every channel).
    fn channel(&self, c: usize) -> ChannelSetup {
        let i = if self.role == Role::Sub { 0 } else { c };
        self.channels.get(i).cloned().unwrap_or_default()
    }
}

// ---------- biquads ----------

#[derive(Clone, Copy)]
struct Biquad {
    k: [f64; 5],
}

impl Biquad {
    fn butterworth(lowpass: bool, freq: f64, q: f64, rate: f64) -> Self {
        let w0 = 2.0 * std::f64::consts::PI * freq.min(rate * 0.45) / rate;
        let (sin, cos) = w0.sin_cos();
        let alpha = sin / (2.0 * q);
        let a0 = 1.0 + alpha;
        let (b0, b1, b2) = if lowpass { ((1.0 - cos) / 2.0, 1.0 - cos, (1.0 - cos) / 2.0) } else { ((1.0 + cos) / 2.0, -(1.0 + cos), (1.0 + cos) / 2.0) };
        Self { k: [b0 / a0, b1 / a0, b2 / a0, (-2.0 * cos) / a0, (1.0 - alpha) / a0] }
    }
}

/// The Q values of the Butterworth sections that, applied twice, make a Linkwitz-Riley filter
/// of `order` (LR2 is a single section with Q 0.5).
fn lr_sections(order: u8) -> Vec<f64> {
    match order {
        2 => vec![0.5],
        8 => vec![0.541_196_100_146_197, 1.306_562_964_876_376_7, 0.541_196_100_146_197, 1.306_562_964_876_376_7],
        _ => vec![std::f64::consts::FRAC_1_SQRT_2, std::f64::consts::FRAC_1_SQRT_2],
    }
}

/// A Linkwitz-Riley low- or high-pass as a cascade of biquads.
fn lr_filter(lowpass: bool, freq: f64, order: u8, rate: f64) -> Vec<Biquad> {
    lr_sections(order).into_iter().map(|q| Biquad::butterworth(lowpass, freq, q, rate)).collect()
}

struct Crossed {
    /// Per channel: the cascade and its states.
    filters: Vec<Vec<(Biquad, [f64; 2])>>,
    /// A sub: sum the channels to mono first.
    sum: bool,
}

impl Stage for Crossed {
    fn id(&self) -> &'static str {
        "crossover"
    }

    fn process(&mut self, buf: &mut [f64], ch: usize) {
        for frame in buf.chunks_exact_mut(ch) {
            if self.sum && ch > 1 {
                let m = frame.iter().sum::<f64>() / ch as f64;
                frame.iter_mut().for_each(|x| *x = m);
            }
            for (c, x) in frame.iter_mut().enumerate() {
                let mut v = *x;
                for (bq, z) in self.filters[c].iter_mut() {
                    let [b0, b1, b2, a1, a2] = bq.k;
                    let y = b0 * v + z[0];
                    z[0] = b1 * v - a1 * y + z[1];
                    z[1] = b2 * v - a2 * y;
                    v = y;
                }
                *x = v;
            }
        }
    }
}

pub fn build_crossover(cfg: &Correction, rate: u32, ch: usize) -> Option<Box<dyn Stage>> {
    let s = &cfg.speakers;
    let lowpass = match s.role {
        Role::Full => return None,
        Role::Mains => false,
        Role::Sub => true,
    };
    let cascade = lr_filter(lowpass, s.crossover.freq, s.crossover.order, rate as f64);
    Some(Box::new(Crossed { filters: (0..ch).map(|_| cascade.iter().map(|b| (*b, [0.0; 2])).collect()).collect(), sum: lowpass }))
}

/// Magnitude and phase (complex response) of a Linkwitz-Riley filter at `freq`, for tests and
/// the web app's preview.
pub fn lr_response(lowpass: bool, xo: f64, order: u8, freq: f64, rate: f64) -> (f64, f64) {
    let w = 2.0 * std::f64::consts::PI * freq / rate;
    let (mut re, mut im) = (1.0, 0.0);
    for bq in lr_filter(lowpass, xo, order, rate) {
        let [b0, b1, b2, a1, a2] = bq.k;
        let (c1, s1, c2, s2) = (w.cos(), w.sin(), (2.0 * w).cos(), (2.0 * w).sin());
        let (nr, ni) = (b0 + b1 * c1 + b2 * c2, -(b1 * s1 + b2 * s2));
        let (dr, di) = (1.0 + a1 * c1 + a2 * c2, -(a1 * s1 + a2 * s2));
        let d = dr * dr + di * di;
        let (hr, hi) = ((nr * dr + ni * di) / d, (ni * dr - nr * di) / d);
        let (r2, i2) = (re * hr - im * hi, re * hi + im * hr);
        re = r2;
        im = i2;
    }
    (re, im)
}

// ---------- routing ----------

struct Routing {
    swap: bool,
    mono: bool,
}

impl Stage for Routing {
    fn id(&self) -> &'static str {
        "routing"
    }

    fn process(&mut self, buf: &mut [f64], ch: usize) {
        if ch < 2 {
            return;
        }
        for frame in buf.chunks_exact_mut(ch) {
            if self.mono {
                let m = (frame[0] + frame[1]) / 2.0;
                frame[0] = m;
                frame[1] = m;
            } else if self.swap {
                frame.swap(0, 1);
            }
        }
    }
}

pub fn build_routing(cfg: &Correction, _: u32, ch: usize) -> Option<Box<dyn Stage>> {
    let s = &cfg.speakers;
    // a sub is mono already (summed in the crossover)
    (ch >= 2 && s.role != Role::Sub && (s.swap || s.mono)).then(|| Box::new(Routing { swap: s.swap, mono: s.mono }) as Box<dyn Stage>)
}

// ---------- level and polarity ----------

struct Level {
    gains: Vec<f64>,
}

impl Stage for Level {
    fn id(&self) -> &'static str {
        "level"
    }

    fn process(&mut self, buf: &mut [f64], ch: usize) {
        for frame in buf.chunks_exact_mut(ch) {
            for (x, g) in frame.iter_mut().zip(&self.gains) {
                *x *= *g;
            }
        }
    }
}

pub fn build_level(cfg: &Correction, _: u32, ch: usize) -> Option<Box<dyn Stage>> {
    let gains: Vec<f64> = (0..ch)
        .map(|c| {
            let s = cfg.speakers.channel(c);
            10f64.powf(s.level_db / 20.0) * if s.invert { -1.0 } else { 1.0 }
        })
        .collect();
    gains.iter().any(|g| *g != 1.0).then(|| Box::new(Level { gains }) as Box<dyn Stage>)
}

/// The largest level boost of any channel (dB, ≥ 0).
pub fn level_boost_db(cfg: &Correction, _: f64) -> f64 {
    cfg.speakers.channels.iter().map(|c| c.level_db).fold(0.0f64, f64::max)
}

// ---------- distances ----------

/// Per-channel delays (in frames, fractional) so every channel arrives with the farthest one.
pub fn channel_delays(s: &Speakers, rate: f64, ch: usize) -> Vec<f64> {
    let dist: Vec<f64> = (0..ch).map(|c| s.channel(c).distance_cm).collect();
    let max = dist.iter().copied().fold(0.0f64, f64::max);
    dist.iter().map(|d| (max - d) / 100.0 / SPEED_OF_SOUND * rate).collect()
}

struct Delay {
    /// Per channel: delay in frames (fractional) and a ring buffer.
    lines: Vec<(f64, Vec<f64>)>,
    pos: usize,
    len: usize,
}

impl Stage for Delay {
    fn id(&self) -> &'static str {
        "delay"
    }

    fn process(&mut self, buf: &mut [f64], ch: usize) {
        let len = self.len;
        for frame in buf.chunks_exact_mut(ch) {
            for (c, x) in frame.iter_mut().enumerate() {
                let (d, ring) = &mut self.lines[c];
                ring[self.pos] = *x;
                if *d == 0.0 {
                    continue;
                }
                // 4-point Lagrange interpolation around the delayed position
                let n = d.floor();
                let f = *d - n;
                let at = |k: f64| ring[(self.pos + len * 4 - (n + k) as usize % len) % len];
                let (ym1, y0, y1, y2) = (at(-1.0), at(0.0), at(1.0), at(2.0));
                // positions: −1 (one frame newer), 0, 1, 2 (older); evaluate at f
                let c0 = -f * (f - 1.0) * (f - 2.0) / 6.0;
                let c1 = (f + 1.0) * (f - 1.0) * (f - 2.0) / 2.0;
                let c2 = -(f + 1.0) * f * (f - 2.0) / 2.0;
                let c3 = (f + 1.0) * f * (f - 1.0) / 6.0;
                *x = c0 * ym1 + c1 * y0 + c2 * y1 + c3 * y2;
            }
            self.pos = (self.pos + 1) % len;
        }
    }
}

pub fn build_delay(cfg: &Correction, rate: u32, ch: usize) -> Option<Box<dyn Stage>> {
    let delays = channel_delays(&cfg.speakers, rate as f64, ch);
    let max = delays.iter().copied().fold(0.0f64, f64::max);
    if max < 1e-6 {
        return None;
    }
    let len = max.ceil() as usize + 4;
    Some(Box::new(Delay { lines: delays.into_iter().map(|d| (if d < 1e-6 { 0.0 } else { d.max(1.0) }, vec![0.0; len])).collect(), pos: 0, len }))
}

/// The farthest speaker's travel time to the seat (ns): the output's sound arrives this much
/// later, so group sync starts it earlier.
pub fn acoustic_latency_ns(cfg: &Correction) -> i64 {
    let max = cfg.speakers.channels.iter().map(|c| c.distance_cm).fold(0.0f64, f64::max);
    (max / 100.0 / SPEED_OF_SOUND * 1e9).round() as i64
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::correction::{Chain, Headroom};

    fn cfg(s: Speakers) -> Correction {
        Correction { speakers: s, headroom: Headroom { auto: false, db: 0.0, mode: None }, ..Default::default() }
    }

    #[test]
    fn linkwitz_riley_mains_and_sub_sum_flat() {
        for order in [4u8, 8] {
            for f in [20.0, 50.0, 80.0, 120.0, 300.0, 2000.0] {
                let (lr, li) = lr_response(true, 80.0, order, f, 48_000.0);
                let (hr, hi) = lr_response(false, 80.0, order, f, 48_000.0);
                let sum = ((lr + hr).powi(2) + (li + hi).powi(2)).sqrt();
                assert!((20.0 * sum.log10()).abs() < 0.05, "LR{order} at {f} Hz: {sum}");
            }
            // −6 dB each at the crossover
            let (lr, li) = lr_response(true, 80.0, order, 80.0, 48_000.0);
            assert!((20.0 * (lr * lr + li * li).sqrt().log10() + 6.02).abs() < 0.1);
        }
        // LR2: flat when one side's polarity is inverted
        for f in [30.0, 80.0, 400.0] {
            let (lr, li) = lr_response(true, 80.0, 2, f, 48_000.0);
            let (hr, hi) = lr_response(false, 80.0, 2, f, 48_000.0);
            let sum = ((lr - hr).powi(2) + (li - hi).powi(2)).sqrt();
            assert!((20.0 * sum.log10()).abs() < 0.05, "LR2 at {f}: {sum}");
        }
    }

    #[test]
    fn sub_gets_the_mono_sum_low_passed() {
        let c = cfg(Speakers { role: Role::Sub, ..Default::default() });
        let mut chain = Chain::new();
        chain.update(1, Some(&c), 48_000, 2);
        // a 1 kHz tone only on the left, a 40 Hz tone only on the right
        let mut buf: Vec<f32> = (0..48_000)
            .flat_map(|i| {
                let t = i as f32 / 48_000.0;
                [(t * 2.0 * std::f32::consts::PI * 1000.0).sin() * 0.5, (t * 2.0 * std::f32::consts::PI * 40.0).sin() * 0.5]
            })
            .collect();
        chain.process(&mut buf);
        let tail = &buf[48_000..];
        assert!(tail.chunks(2).all(|f| (f[0] - f[1]).abs() < 1e-6), "both channels carry the same mono signal");
        let peak = tail.iter().fold(0.0f32, |m, x| m.max(x.abs()));
        // the 40 Hz half of the mono sum (0.25) passes, the 1 kHz is gone
        assert!((peak - 0.25).abs() < 0.03, "{peak}");
    }

    #[test]
    fn distances_delay_the_nearer_channel_exactly() {
        // right is 34.32 cm nearer: 1 ms = 48 frames later; plus a fractional case
        for (near_cm, frames) in [(34.32, 48.0), (0.5 * 34.32 / 48.0 + 34.32, 48.5)] {
            let s = Speakers { channels: vec![ChannelSetup { distance_cm: 300.0, ..Default::default() }, ChannelSetup { distance_cm: 300.0 - near_cm, ..Default::default() }], ..Default::default() };
            let d = channel_delays(&s, 48_000.0, 2);
            assert!(d[0] == 0.0 && (d[1] - frames).abs() < 1e-6, "{d:?}");
            let mut chain = Chain::new();
            chain.update(1, Some(&cfg(s.clone())), 48_000, 2);
            // a slow sine: the right channel equals the left delayed by `frames`
            let f = 200.0f64;
            let mut buf: Vec<f32> = (0..4800)
                .flat_map(|i| {
                    let v = (i as f64 * 2.0 * std::f64::consts::PI * f / 48_000.0).sin() as f32 * 0.5;
                    [v, v]
                })
                .collect();
            chain.process(&mut buf);
            for i in 200..4800 {
                let want = ((i as f64 - frames) * 2.0 * std::f64::consts::PI * f / 48_000.0).sin() * 0.5;
                assert!((buf[i * 2 + 1] as f64 - want).abs() < 2e-4, "frame {i}: {} vs {want}", buf[i * 2 + 1]);
                assert!((buf[i * 2] as f64 - (i as f64 * 2.0 * std::f64::consts::PI * f / 48_000.0).sin() * 0.5).abs() < 1e-6);
            }
            let lat = acoustic_latency_ns(&cfg(s));
            assert_eq!(lat, (3.0 / SPEED_OF_SOUND * 1e9).round() as i64, "the farthest speaker's travel time");
        }
    }

    #[test]
    fn polarity_level_and_routing() {
        let s = Speakers { channels: vec![ChannelSetup { level_db: -6.0206, invert: true, ..Default::default() }, ChannelSetup::default()], swap: true, ..Default::default() };
        let mut chain = Chain::new();
        chain.update(1, Some(&cfg(s)), 48_000, 2);
        let mut buf: Vec<f32> = (0..960).flat_map(|_| [0.4f32, 0.2]).collect();
        chain.process(&mut buf);
        // swapped first (left gets 0.2), then left at −6 dB, inverted
        let f = &buf[buf.len() - 2..];
        assert!((f[0] + 0.1).abs() < 1e-4 && (f[1] - 0.4).abs() < 1e-6, "{f:?}");
        let mono = Speakers { mono: true, ..Default::default() };
        let mut chain = Chain::new();
        chain.update(1, Some(&cfg(mono)), 48_000, 2);
        let mut buf = vec![0.4f32, 0.2];
        chain.process(&mut buf);
        assert!((buf[0] - 0.3).abs() < 1e-6 && (buf[1] - 0.3).abs() < 1e-6);
    }

    #[test]
    fn checks_and_headroom() {
        let mut s = Speakers { crossover: Crossover { freq: 10.0, order: 4 }, channels: vec![ChannelSetup { level_db: 9.0, distance_cm: -5.0, invert: false }], ..Default::default() };
        s.validate().unwrap();
        assert_eq!((s.crossover.freq, s.channels[0].level_db, s.channels[0].distance_cm), (40.0, 6.0, 0.0));
        let mut bad = Speakers { crossover: Crossover { freq: 80.0, order: 3 }, ..Default::default() };
        assert!(bad.validate().is_err());
        // a +3 dB level trim needs 3 dB of automatic headroom
        let c = Correction {
            speakers: Speakers { channels: vec![ChannelSetup { level_db: 3.0, ..Default::default() }], ..Default::default() },
            headroom: Headroom { auto: true, db: 0.0, mode: Some(crate::eq::Level::Safe) },
            ..Default::default()
        };
        assert!((c.headroom_db(48_000.0) + 3.0).abs() < 1e-9);
        // matched: level trims are deliberate (no compensation); the limiter catches peaks
        let m = Correction { speakers: c.speakers.clone(), ..Default::default() };
        assert_eq!(m.headroom_db(48_000.0), 0.0);
        assert!(m.max_gain_db(48_000.0) > 2.9);
    }
}
