//! The correction's parametric EQ stage: RBJ biquads (the same formulas as the content EQ,
//! `crate::eq`), each band on both channels or one, transposed direct form II in f64.

use super::{Correction, Stage};
use crate::eq::Coef;

struct Peq {
    /// Per channel: its filters' coefficients and state (z1, z2).
    channels: Vec<Vec<([f64; 5], [f64; 2])>>,
}

impl Stage for Peq {
    fn id(&self) -> &'static str {
        "peq"
    }

    fn process(&mut self, buf: &mut [f64], ch: usize) {
        for frame in buf.chunks_exact_mut(ch) {
            for (c, x) in frame.iter_mut().enumerate() {
                let Some(filters) = self.channels.get_mut(c) else { continue };
                let mut v = *x;
                for ([b0, b1, b2, a1, a2], z) in filters.iter_mut() {
                    let y = *b0 * v + z[0];
                    z[0] = *b1 * v - *a1 * y + z[1];
                    z[1] = *b2 * v - *a2 * y;
                    v = y;
                }
                *x = v;
            }
        }
    }
}

fn active_bands(cfg: &Correction) -> impl Iterator<Item = &super::PeqBand> {
    cfg.peq.iter().filter(|b| b.band.enabled && (b.band.gain_db != 0.0 || matches!(b.band.kind, crate::eq::BandKind::LowPass | crate::eq::BandKind::HighPass)))
}

pub fn build(cfg: &Correction, rate: u32, ch: usize) -> Option<Box<dyn Stage>> {
    if active_bands(cfg).next().is_none() {
        return None;
    }
    let channels: Vec<Vec<([f64; 5], [f64; 2])>> = (0..ch)
        // a mono stream can't tell left from right: only the bands for both channels apply
        .map(|c| active_bands(cfg).filter(|b| if ch == 1 { b.channel == super::Channel::Both } else { b.channel.applies(c) }).map(|b| (Coef::new(&b.band, rate as f64).coeffs(), [0.0; 2])).collect())
        .collect();
    Some(Box::new(Peq { channels }))
}

/// Response (dB) of the bands for channel `c` at `freq`.
pub fn response_db(cfg: &Correction, c: usize, freq: f64, rate: f64) -> f64 {
    active_bands(cfg).filter(|b| b.channel.applies(c)).map(|b| Coef::new(&b.band, rate).magnitude_db(freq, rate)).sum()
}

/// The largest boost of either channel between 20 Hz and 20 kHz.
pub fn max_boost_db(cfg: &Correction, rate: f64) -> f64 {
    if active_bands(cfg).next().is_none() {
        return 0.0;
    }
    (0..2)
        .map(|c| (0..240).map(|i| 20.0 * 1000f64.powf(i as f64 / 239.0)).filter(|f| *f < rate * 0.49).map(|f| response_db(cfg, c, f, rate)).fold(0.0f64, f64::max))
        .fold(0.0f64, f64::max)
}
