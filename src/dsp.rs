//! Small DSP helpers shared by sinks.

/// Streaming linear-interpolation resampler. Used only as a fallback when a device can't take
/// the source rate; it's not audiophile-grade (a sinc resampler is on the roadmap).
pub struct Linear {
    step: f64,
    t: f64,
    prev: Vec<f32>,
}

impl Linear {
    pub fn new(from: u32, to: u32, channels: usize) -> Self {
        Self { step: from as f64 / to as f64, t: 0.0, prev: vec![0.0; channels] }
    }

    pub fn process(&mut self, input: &[f32], ch: usize, out: &mut Vec<f32>) {
        let n = input.len() / ch;
        if n == 0 {
            return;
        }
        let frame = |i: usize, c: usize, prev: &[f32]| if i == 0 { prev[c] } else { input[(i - 1) * ch + c] };
        while self.t < n as f64 {
            let i = self.t as usize;
            let f = (self.t - i as f64) as f32;
            for c in 0..ch {
                let a = frame(i, c, &self.prev);
                let b = frame(i + 1, c, &self.prev);
                out.push(a + (b - a) * f);
            }
            self.t += self.step;
        }
        self.t -= n as f64;
        self.prev.copy_from_slice(&input[(n - 1) * ch..n * ch]);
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
