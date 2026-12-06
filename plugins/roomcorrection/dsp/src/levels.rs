//! Matching the two sides of a stereo pair by measuring (level match plan): each side's
//! perceptual level from its measured response, and the next speaker level to try.
//!
//! Both sides are measured at the same seat with the same microphone, so the microphone's own
//! colouring cancels in their difference: a phone is good enough. Sonos' speaker levels (0–100)
//! aren't in dB, so the level is found by measuring again: an estimate first, then a secant
//! through the last two measurements of the side being turned down.

/// The band that decides how loud a side sounds: room modes below it and the microphone's
/// treble above it don't.
pub const BAND: (f64, f64) = (200.0, 6000.0);
/// Close enough: below what anyone hears as a difference in level.
pub const GOOD_DB: f64 = 0.5;
/// The first guess for Sonos' steps near the top of the scale (dB per step).
pub const GUESS_DB_PER_STEP: f64 = 0.5;
/// Lower than this, something else is wrong (the seat, a blocked speaker): stop and say so.
pub const MIN_LEVEL: u8 = 50;
/// At most this many corrections after the first measurement of both sides.
pub const MAX_ROUNDS: usize = 3;

/// The ear's extra sensitivity in the presence region, like the high shelf of K-weighting
/// (ITU-R BS.1770): about +4 dB above 2 kHz, rising from 1 kHz. As a power factor.
fn weight(f: f64) -> f64 {
    let shelf_db = 4.0 / (1.0 + (1500.0 / f).powi(2));
    10f64.powf(shelf_db / 10.0)
}

/// A side's level (dB, relative) from its response (`freqs` log-spaced, `db`): the weighted
/// power average over [`BAND`], each frequency counting for its share of octaves (like pink
/// noise played through it). None when the response has nothing in the band.
pub fn band_level(freqs: &[f64], db: &[f64]) -> Option<f64> {
    let (mut sum, mut wsum) = (0.0, 0.0);
    for i in 0..freqs.len().min(db.len()) {
        let f = freqs[i];
        if !(BAND.0..=BAND.1).contains(&f) || !db[i].is_finite() {
            continue;
        }
        // the octaves this point stands for: half-way to its neighbours (log scale)
        let lo = if i > 0 { (freqs[i - 1] * f).sqrt() } else { f };
        let hi = if i + 1 < freqs.len() { (freqs[i + 1] * f).sqrt() } else { f };
        let span = (hi.min(BAND.1) / lo.max(BAND.0)).log2().max(0.0);
        let w = weight(f) * span;
        sum += 10f64.powf(db[i] / 10.0) * w;
        wsum += w;
    }
    (wsum > 0.0).then(|| 10.0 * (sum / wsum).log10())
}

/// One measurement of both sides at some speaker levels: `diff_db` = left − right.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Point {
    pub left: u8,
    pub right: u8,
    pub diff_db: f64,
}

/// What to do next.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Next {
    /// Try these levels and measure the side that changed again.
    Try { left: u8, right: u8 },
    /// Matched (within [`GOOD_DB`]), or as close as the scale gets: keep the best point.
    Done { left: u8, right: u8, diff_db: f64 },
    /// It would have to go below [`MIN_LEVEL`], or the levels don't change the sound: keep the
    /// best point and say why.
    Stuck { left: u8, right: u8, diff_db: f64, why: &'static str },
}

fn best(history: &[Point]) -> Point {
    *history.iter().min_by(|a, b| a.diff_db.abs().total_cmp(&b.diff_db.abs())).expect("a point")
}

/// The next levels from what was measured so far (oldest first). The louder side of the first
/// measurement is turned down; the other one keeps its level.
pub fn next(history: &[Point]) -> Option<Next> {
    let first = *history.first()?;
    let last = *history.last()?;
    let b = best(history);
    let done = |why: Option<&'static str>| match why {
        None => Next::Done { left: b.left, right: b.right, diff_db: b.diff_db },
        Some(why) => Next::Stuck { left: b.left, right: b.right, diff_db: b.diff_db, why },
    };
    if last.diff_db.abs() <= GOOD_DB {
        return Some(Next::Done { left: last.left, right: last.right, diff_db: last.diff_db });
    }
    if history.len() > MAX_ROUNDS {
        return Some(done(None));
    }
    // the side being turned down, and how much louder it still is (positive: still louder)
    let left_louder = first.diff_db > 0.0;
    let level = |p: &Point| if left_louder { p.left } else { p.right } as f64;
    let excess = |p: &Point| if left_louder { p.diff_db } else { -p.diff_db };
    let slope = if history.len() >= 2 {
        let a = history[history.len() - 2];
        let dv = level(&a) - level(&last);
        let s = if dv.abs() >= 1.0 { (excess(&a) - excess(&last)) / dv } else { f64::NAN };
        if s.is_finite() && s > 0.05 {
            s
        } else if s.is_finite() && s.abs() <= 0.05 && dv.abs() >= 3.0 {
            return Some(done(Some("changing the level didn't change what the microphone heard: was the phone moved, or is something else playing?")));
        } else {
            GUESS_DB_PER_STEP
        }
    } else {
        GUESS_DB_PER_STEP
    };
    let target = (level(&last) - excess(&last) / slope).round();
    if target < MIN_LEVEL as f64 {
        return Some(done(Some("the louder side would have to go below 50: check the seat and that nothing blocks the quieter speaker")));
    }
    let target = target.min(100.0) as u8;
    if target as f64 == level(&last) || history.iter().any(|p| level(p) == target as f64) {
        // the scale's steps are too coarse to get closer
        return Some(done(None));
    }
    Some(if left_louder { Next::Try { left: target, right: last.right } } else { Next::Try { left: last.left, right: target } })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn freqs() -> Vec<f64> {
        crate::measure::log_freqs(20.0, 20_000.0, 48)
    }

    #[test]
    fn a_flat_response_is_its_own_level_and_bass_or_treble_outside_the_band_dont_count() {
        let f = freqs();
        let flat: Vec<f64> = f.iter().map(|_| -12.0).collect();
        assert!((band_level(&f, &flat).unwrap() + 12.0).abs() < 1e-9);
        let boomy: Vec<f64> = f.iter().map(|&x| if x < 150.0 || x > 8000.0 { 0.0 } else { -12.0 }).collect();
        assert!((band_level(&f, &boomy).unwrap() + 12.0).abs() < 1e-9, "outside the band: ignored");
        // 3 dB more everywhere is 3 dB more
        let louder: Vec<f64> = flat.iter().map(|d| d + 3.0).collect();
        assert!((band_level(&f, &louder).unwrap() - band_level(&f, &flat).unwrap() - 3.0).abs() < 1e-9);
    }

    #[test]
    fn the_presence_region_counts_more_than_the_low_mids() {
        let f = freqs();
        let lift = |lo: f64, hi: f64| -> Vec<f64> { f.iter().map(|&x| if (lo..hi).contains(&x) { 6.0 } else { 0.0 }).collect() };
        // an octave lifted at 2–4 kHz is louder than the same octave at 250–500 Hz
        assert!(band_level(&f, &lift(2000.0, 4000.0)).unwrap() > band_level(&f, &lift(250.0, 500.0)).unwrap() + 0.5);
    }

    /// A Sonos-like level curve (not linear in dB): what a side at `level` adds in dB.
    fn curve(level: u8) -> f64 {
        let x = level as f64 / 100.0;
        40.0 * x.log10() - 6.0 * (1.0 - x)
    }

    /// Run the match against a pair whose right side is `offset_db` louder at equal levels.
    fn simulate(offset_db: f64) -> (Next, usize) {
        let measure = |l: u8, r: u8| Point { left: l, right: r, diff_db: curve(l) - (curve(r) + offset_db) };
        let mut h = vec![measure(100, 100)];
        for round in 0..10 {
            match next(&h).unwrap() {
                Next::Try { left, right } => h.push(measure(left, right)),
                other => return (other, round),
            }
        }
        panic!("didn't finish: {h:?}")
    }

    #[test]
    fn matches_within_half_a_db_in_at_most_three_corrections() {
        for offset in [1.0, 2.5, -2.5, 4.0, -6.0] {
            let (r, rounds) = simulate(offset);
            match r {
                Next::Done { left, right, diff_db } => {
                    assert!(diff_db.abs() <= GOOD_DB + 0.3, "offset {offset}: {diff_db} at {left}/{right}");
                    assert!(rounds <= MAX_ROUNDS);
                    // the quieter side keeps 100
                    assert!(if offset > 0.0 { left == 100 && right < 100 } else { right == 100 && left < 100 }, "offset {offset}: {left}/{right}");
                }
                other => panic!("offset {offset}: {other:?}"),
            }
        }
    }

    #[test]
    fn already_matched_is_done_at_once() {
        assert_eq!(next(&[Point { left: 100, right: 100, diff_db: 0.3 }]), Some(Next::Done { left: 100, right: 100, diff_db: 0.3 }));
    }

    #[test]
    fn a_huge_difference_stops_instead_of_going_below_50() {
        match next(&[Point { left: 100, right: 100, diff_db: 40.0 }]).unwrap() {
            Next::Stuck { left: 100, right: 100, why, .. } => assert!(why.contains("below 50")),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn levels_that_change_nothing_stop_with_a_reason() {
        let h = [Point { left: 100, right: 100, diff_db: 3.0 }, Point { left: 94, right: 100, diff_db: 3.0 }];
        match next(&h).unwrap() {
            Next::Stuck { why, .. } => assert!(why.contains("didn't change")),
            other => panic!("{other:?}"),
        }
    }
}
