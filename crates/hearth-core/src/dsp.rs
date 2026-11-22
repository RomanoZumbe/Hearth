//! Small DSP helpers shared by sinks.

/// Streaming windowed-sinc resampler (band-limited interpolation), used when a device can't take
/// the source rate. 32 taps with a Kaiser window (β = 8.6), 512 phase steps linearly
/// interpolated; when downsampling, the cutoff follows the target rate so content above its
/// Nyquist is filtered out instead of folding back. Output is time-aligned with the input; it
/// needs 16 frames of lookahead before producing a frame.
pub struct Resampler {
    ch: usize,
    /// Input position step per output frame.
    step: f64,
    /// Position of the next output frame within `buf` (in frames, ≥ HALF).
    t: f64,
    /// Input frames not yet consumed (interleaved), starting with `HALF` frames of history.
    buf: Vec<f32>,
    /// `PHASES + 1` rows of `TAPS` coefficients.
    table: Vec<f32>,
}

const HALF: usize = 16;
const TAPS: usize = 2 * HALF;
const PHASES: usize = 512;

fn bessel_i0(x: f64) -> f64 {
    let (mut sum, mut term, mut k) = (1.0, 1.0, 1.0);
    while term > 1e-12 * sum {
        term *= (x / (2.0 * k)).powi(2);
        sum += term;
        k += 1.0;
    }
    sum
}

impl Resampler {
    pub fn new(from: u32, to: u32, channels: usize) -> Self {
        let ratio = to as f64 / from as f64;
        // Slightly below Nyquist of the lower rate, leaving room for the transition band.
        let cutoff = ratio.min(1.0) * 0.94;
        let beta = 8.6;
        let i0b = bessel_i0(beta);
        let mut table = Vec::with_capacity((PHASES + 1) * TAPS);
        for p in 0..=PHASES {
            let frac = p as f64 / PHASES as f64;
            let row: Vec<f64> = (0..TAPS)
                .map(|j| {
                    let x = j as f64 - (HALF as f64 - 1.0) - frac; // distance from the output point
                    let sinc = if x.abs() < 1e-9 { 1.0 } else { (std::f64::consts::PI * cutoff * x).sin() / (std::f64::consts::PI * cutoff * x) };
                    let r = x / HALF as f64;
                    let w = if r.abs() >= 1.0 { 0.0 } else { bessel_i0(beta * (1.0 - r * r).sqrt()) / i0b };
                    cutoff * sinc * w
                })
                .collect();
            // Normalise each phase to unity DC gain (no level ripple between phases).
            let sum: f64 = row.iter().sum();
            table.extend(row.iter().map(|c| (c / sum) as f32));
        }
        // The buffer starts with HALF frames of (silent) history; the first output is at the first real input frame.
        Self { ch: channels, step: from as f64 / to as f64, t: HALF as f64, buf: vec![0.0; HALF * channels], table }
    }

    pub fn process(&mut self, input: &[f32], ch: usize, out: &mut Vec<f32>) {
        debug_assert_eq!(ch, self.ch);
        self.buf.extend_from_slice(input);
        let frames = self.buf.len() / ch;
        // Output frame at position t needs input frames t-15 ..= t+16 (relative to the history start).
        while (self.t as usize) + HALF < frames {
            let i = self.t as usize;
            let pos = (self.t - i as f64) * PHASES as f64;
            let p = pos as usize;
            let f = (pos - p as f64) as f32;
            let (r0, r1) = (&self.table[p * TAPS..(p + 1) * TAPS], &self.table[(p + 1) * TAPS..(p + 2) * TAPS]);
            let base = i + 1 - HALF; // first input frame of the window (the buffer starts with HALF history frames)
            for c in 0..ch {
                let mut acc = 0.0f32;
                for j in 0..TAPS {
                    let coef = r0[j] + (r1[j] - r0[j]) * f;
                    acc += coef * self.buf[(base + j) * ch + c];
                }
                out.push(acc);
            }
            self.t += self.step;
        }
        // Drop consumed frames, keeping HALF frames of history before the next position.
        let consumed = (self.t as usize).saturating_sub(HALF).min(frames);
        if consumed > 0 {
            self.buf.drain(..consumed * ch);
            self.t -= consumed as f64;
        }
    }
}

/// Former name, kept for existing call sites.
pub type Linear = Resampler;

#[cfg(test)]
mod resampler_tests {
    use super::*;

    fn sine(freq: f64, rate: u32, secs: f64) -> Vec<f32> {
        (0..(rate as f64 * secs) as usize).map(|i| (0.5 * (2.0 * std::f64::consts::PI * freq * i as f64 / rate as f64).sin()) as f32).collect()
    }

    /// Run in odd-sized chunks (like the player does) and return the output.
    fn run(input: &[f32], from: u32, to: u32) -> Vec<f32> {
        let mut r = Resampler::new(from, to, 1);
        let mut out = Vec::new();
        for c in input.chunks(1013) {
            r.process(c, 1, &mut out);
        }
        out
    }

    fn rms(x: &[f32]) -> f64 {
        (x.iter().map(|v| (*v as f64).powi(2)).sum::<f64>() / x.len() as f64).sqrt()
    }

    #[test]
    fn upsampling_is_clean() {
        // 1 kHz at 44.1 → 48 kHz: compare with an ideal 48 kHz sine (allowing for the 16-frame delay).
        let out = run(&sine(1000.0, 44_100, 1.0), 44_100, 48_000);
        let delay = 0.0; // output n is input position n·step
        let ideal: Vec<f32> = (0..out.len())
            .map(|n| (0.5 * (2.0 * std::f64::consts::PI * 1000.0 * (n as f64 * 44_100.0 / 48_000.0 - delay) / 44_100.0).sin()) as f32)
            .collect();
        let (a, b) = (&out[2000..40_000], &ideal[2000..40_000]);
        let err: Vec<f32> = a.iter().zip(b).map(|(x, y)| x - y).collect();
        let snr = 20.0 * (rms(b) / rms(&err)).log10();
        assert!(snr > 80.0, "SNR {snr:.1} dB");
        assert!((out.len() as f64 - 48_000.0).abs() < 40.0, "length {}", out.len());
    }

    #[test]
    fn downsampling_filters_above_nyquist() {
        // 30 kHz in 96 kHz audio can't exist at 44.1 kHz: it must not fold back to 14.1 kHz.
        let out = run(&sine(30_000.0, 96_000, 0.5), 96_000, 44_100);
        let level = 20.0 * (rms(&out[1000..]) / (0.5 / 2f64.sqrt())).log10();
        assert!(level < -60.0, "alias at {level:.1} dB");
        // 10 kHz passes unchanged in level.
        let out = run(&sine(10_000.0, 96_000, 0.5), 96_000, 44_100);
        let level = 20.0 * (rms(&out[1000..]) / (0.5 / 2f64.sqrt())).log10();
        assert!(level.abs() < 0.2, "passband {level:.2} dB");
    }
}

/// Map `src` channels onto `dst` channels: mono is duplicated, extra channels dropped,
/// missing ones silent.
pub fn map_channels(input: &[f32], src: usize, dst: usize, out: &mut Vec<f32>) {
    out.clear();
    for frame in input.chunks_exact(src) {
        for c in 0..dst {
            out.push(if src == 1 { frame[0] } else { frame.get(c).copied().unwrap_or(0.0) });
        }
    }
}

/// f32 → signed 16-bit little-endian PCM.
pub fn to_s16le(input: &[f32], out: &mut Vec<u8>) {
    out.reserve(input.len() * 2);
    for &s in input {
        let v = (s.clamp(-1.0, 1.0) * 32767.0).round() as i16;
        out.extend_from_slice(&v.to_le_bytes());
    }
}

/// f32 → signed 24-bit little-endian PCM (packed, 3 bytes per sample).
pub fn to_s24le(input: &[f32], out: &mut Vec<u8>) {
    out.reserve(input.len() * 3);
    for &s in input {
        let v = (s.clamp(-1.0, 1.0) * 8_388_607.0).round() as i32;
        out.extend_from_slice(&v.to_le_bytes()[..3]);
    }
}
