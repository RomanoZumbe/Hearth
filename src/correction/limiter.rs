//! The peak limiter at the very end of each output's chain (playback fine-tuning plan, phase 3).
//!
//! Loudness matching (`crate::loudness`) can raise the level where an EQ cuts, and boosts can
//! push peaks over full scale. Instead of turning everything down, this limiter catches the rare
//! peaks:
//!
//! - **true peak:** each frame's peak includes the inter-sample peaks of a 4× oversampled
//!   reconstruction (windowed-sinc, 8 taps per phase), so the ceiling holds after the DAC's own
//!   reconstruction too;
//! - **ceiling** −1 dBTP; **lookahead** 2 ms with a linear attack inside it, so the gain is at
//!   its target exactly when the peak arrives; **release** ~80 ms with smooth recovery;
//! - **stereo-linked:** one gain for all channels, so the image doesn't shift.
//!
//! The lookahead is a delay every output always has (whether or not the limiter works), so
//! every speaker of a group is delayed the same 2 ms and group sync stays exact. While nothing
//! in the chain can raise a peak above full scale the limiter isn't *armed*: samples only pass
//! through the delay line, unchanged (bit-exact). When armed, the gain stays exactly 1.0 until a
//! peak needs it, so quiet passages stay bit-exact too.

/// Ceiling (linear): −1 dBTP.
pub const CEILING_DB: f64 = -1.0;
/// Lookahead / delay (s).
pub const LOOKAHEAD_S: f64 = 0.002;
/// Release time constant (s).
pub const RELEASE_S: f64 = 0.08;

/// Half-length of the interpolation filter (taps on each side).
const HALF: usize = 4;
/// Oversampling for the true-peak estimate.
const OVER: usize = 4;

pub struct Limiter {
    channels: usize,
    /// Frames of lookahead.
    look: usize,
    ceiling: f64,
    release: f64,
    /// Delay line: interleaved frames, `look + HALF` long (lookahead plus the interpolator's
    /// future samples).
    delay: Vec<f64>,
    /// Write position in frames.
    pos: usize,
    /// Required gain per frame for the frames in the delay line (aligned with `delay`).
    req: Vec<f64>,
    gain: f64,
    /// Interpolation taps per phase (phases 1..OVER-1), `2*HALF` each.
    taps: Vec<[f64; 2 * HALF]>,
    /// Statistics since the last `take_stats`.
    frames: u64,
    limited_frames: u64,
    min_gain: f64,
}

impl Limiter {
    pub fn new(rate: u32, channels: usize) -> Self {
        let channels = channels.max(1);
        let look = ((rate as f64 * LOOKAHEAD_S).round() as usize).max(1);
        let len = look + HALF;
        let taps = (1..OVER)
            .map(|p| {
                let frac = p as f64 / OVER as f64;
                let mut t = [0.0; 2 * HALF];
                let mut sum = 0.0;
                for (k, tap) in t.iter_mut().enumerate() {
                    // sample index relative to the left neighbour: -HALF+1 ..= HALF
                    let x = k as f64 - (HALF as f64 - 1.0) - frac;
                    let sinc = if x.abs() < 1e-12 { 1.0 } else { (std::f64::consts::PI * x).sin() / (std::f64::consts::PI * x) };
                    // Hann window over the filter span
                    let w = 0.5 + 0.5 * (std::f64::consts::PI * x / (HALF as f64 + 0.5)).cos();
                    *tap = sinc * w;
                    sum += *tap;
                }
                for tap in t.iter_mut() {
                    *tap /= sum;
                }
                t
            })
            .collect();
        Self {
            channels,
            look,
            ceiling: 10f64.powf(CEILING_DB / 20.0),
            release: 1.0 - (-1.0 / (RELEASE_S * rate as f64)).exp(),
            delay: vec![0.0; len * channels],
            pos: 0,
            req: vec![1.0; len],
            gain: 1.0,
            taps,
            frames: 0,
            limited_frames: 0,
            min_gain: 1.0,
        }
    }

    /// Frames of delay every output gets from the limiter (for group sync and tests).
    pub fn latency_frames(&self) -> usize {
        self.look + HALF
    }

    fn len(&self) -> usize {
        self.req.len()
    }

    /// Run a block in place. `armed`: something before can exceed full scale, so peaks are
    /// limited; otherwise samples only pass through the delay (unchanged).
    pub fn process(&mut self, buf: &mut [f32], armed: bool) {
        let ch = self.channels;
        let len = self.len();
        for frame in buf.chunks_mut(ch) {
            // slot `w` holds the oldest frame (it leaves now) and then takes the new one
            let w = self.pos;
            let mut out = [0f64; 8];
            for c in 0..ch.min(8) {
                out[c] = self.delay[w * ch + c];
                self.delay[w * ch + c] = frame.get(c).copied().unwrap_or(0.0) as f64;
            }
            // the frame HALF frames older than the new one now has every neighbour its true
            // peak needs
            let at = (w + len - HALF) % len;
            if armed {
                let p = self.true_peak(at);
                self.req[at] = if p > self.ceiling { self.ceiling / p } else { 1.0 };
                // the gain for the frame leaving now: the lowest requirement among it and the
                // next `look` frames to leave, reached with a linear ramp so the gain is at its
                // target exactly when that peak leaves
                let mut target = 1.0f64;
                for k in 0..=self.look {
                    let g = self.req[(w + k) % len];
                    if g < 1.0 {
                        target = target.min(g + (1.0 - g) * (k as f64 / self.look as f64));
                    }
                }
                self.gain = if target < self.gain {
                    target
                } else {
                    let g = self.gain + (target - self.gain) * self.release;
                    if g > 1.0 - 1e-7 { 1.0 } else { g }
                };
                if self.gain < 1.0 {
                    self.limited_frames += 1;
                    self.min_gain = self.min_gain.min(self.gain);
                    for v in out.iter_mut().take(ch.min(8)) {
                        *v *= self.gain;
                    }
                }
            } else {
                self.req[at] = 1.0;
                self.gain = 1.0;
            }
            for (c, s) in frame.iter_mut().enumerate().take(ch.min(8)) {
                *s = out[c] as f32;
            }
            self.pos = (self.pos + 1) % len;
            self.frames += 1;
        }
    }

    /// The true peak around frame `at` (all channels): the sample itself and the oversampled
    /// points between it and the next frame.
    fn true_peak(&self, at: usize) -> f64 {
        let ch = self.channels;
        let len = self.len();
        let mut peak = 0f64;
        for c in 0..ch {
            let s = |off: isize| -> f64 {
                let i = ((at as isize + off).rem_euclid(len as isize)) as usize;
                self.delay[i * ch + c]
            };
            peak = peak.max(s(0).abs());
            for t in &self.taps {
                let mut v = 0.0;
                for (k, tap) in t.iter().enumerate() {
                    v += tap * s(k as isize - (HALF as isize - 1));
                }
                peak = peak.max(v.abs());
            }
        }
        peak
    }

    /// Forget everything (a new stream).
    pub fn reset(&mut self) {
        self.delay.iter_mut().for_each(|v| *v = 0.0);
        self.req.iter_mut().for_each(|v| *v = 1.0);
        self.gain = 1.0;
        self.pos = 0;
    }

    /// (frames, frames limited, deepest gain reduction in dB) since the last call.
    pub fn take_stats(&mut self) -> (u64, u64, f64) {
        let out = (self.frames, self.limited_frames, 20.0 * self.min_gain.max(1e-9).log10());
        self.frames = 0;
        self.limited_frames = 0;
        self.min_gain = 1.0;
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(l: &mut Limiter, input: &[f32], armed: bool) -> Vec<f32> {
        let mut out = input.to_vec();
        for chunk in out.chunks_mut(256 * 2) {
            l.process(chunk, armed);
        }
        out
    }

    #[test]
    fn unarmed_is_a_pure_delay_bit_exact() {
        let mut l = Limiter::new(48_000, 2);
        let d = l.latency_frames();
        let input: Vec<f32> = (0..4800).map(|i| ((i as f32) * 0.37).sin() * 1.4).collect();
        let out = run(&mut l, &input, false);
        assert_eq!(&out[d * 2..], &input[..input.len() - d * 2], "only delayed, nothing changed");
    }

    #[test]
    fn armed_quiet_signal_stays_bit_exact() {
        let mut l = Limiter::new(48_000, 2);
        let d = l.latency_frames();
        let input: Vec<f32> = (0..9600).map(|i| (i as f32 * 0.05).sin() * 0.5).collect();
        let out = run(&mut l, &input, true);
        assert_eq!(&out[d * 2..], &input[..input.len() - d * 2]);
        assert_eq!(l.take_stats().1, 0);
    }

    #[test]
    fn ceiling_holds_on_loud_sines_squares_and_inter_sample_peaks() {
        let ceiling = 10f32.powf(CEILING_DB as f32 / 20.0);
        let rate = 48_000.0f32;
        // a sine at +6 dB, a square burst, and fs/4 sines phased for big inter-sample peaks
        let mut sig: Vec<f32> = Vec::new();
        for i in 0..24_000 {
            let v = (2.0 * std::f32::consts::PI * 997.0 * i as f32 / rate).sin() * 2.0;
            sig.extend([v, v]);
        }
        for i in 0..4800 {
            let v = if (i / 24) % 2 == 0 { 1.5 } else { -1.5 };
            sig.extend([v, -v]);
        }
        for i in 0..4800 {
            let v = (std::f32::consts::FRAC_PI_2 * i as f32 + std::f32::consts::FRAC_PI_4).sin() * 0.999;
            sig.extend([v, v]);
        }
        let mut l = Limiter::new(48_000, 2);
        let out = run(&mut l, &sig, true);
        // sample peaks never over the ceiling
        let max = out.iter().fold(0f32, |m, v| m.max(v.abs()));
        assert!(max <= ceiling + 1e-4, "peak {max} over ceiling {ceiling}");
        // the reconstructed (oversampled) peaks stay close to the ceiling too
        let check = Limiter::new(48_000, 2);
        let mono: Vec<f64> = out.chunks(2).map(|f| f[0] as f64).collect();
        let mut tp = 0f64;
        for i in HALF..mono.len() - HALF {
            for t in &check.taps {
                let v: f64 = t.iter().enumerate().map(|(k, tap)| tap * mono[i + k - (HALF - 1)]).sum();
                tp = tp.max(v.abs());
            }
        }
        assert!(tp <= ceiling as f64 * 1.02, "true peak {tp}");
        let (frames, limited, db) = l.take_stats();
        assert!(limited as f64 / frames as f64 > 0.1 && db < -5.0, "stats {limited}/{frames} {db}");
    }

    #[test]
    fn release_is_smooth() {
        // a loud burst then a quiet tone: no jump in the gain afterwards
        let mut l = Limiter::new(48_000, 1);
        let mut sig: Vec<f32> = (0..4800).map(|i| (i as f32 * 0.2).sin() * 2.0).collect();
        sig.extend((0..9600).map(|i| (i as f32 * 0.2).sin() * 0.8));
        let mut out = sig.clone();
        l.process(&mut out, true);
        let d = l.latency_frames();
        // the gain (out/in) on the quiet part changes by tiny steps only
        let mut last: Option<f32> = None;
        for i in 5200..14_000 {
            let x = sig[i - d];
            if x.abs() > 0.3 {
                let g = out[i] / x;
                if let Some(p) = last {
                    assert!((g - p).abs() < 0.01, "gain jumped {p} → {g} at {i}");
                }
                last = Some(g);
            }
        }
        assert!(last.unwrap() > 0.9, "recovered towards 1: {}", last.unwrap());
    }

    #[test]
    fn latency_is_two_milliseconds_plus_the_interpolator() {
        assert_eq!(Limiter::new(48_000, 2).latency_frames(), 96 + HALF);
        assert_eq!(Limiter::new(44_100, 2).latency_frames(), 88 + HALF);
    }
}
