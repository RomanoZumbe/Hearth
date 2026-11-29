//! Minimal FLAC frame codec for endpoint streaming (HEP message 14).
//!
//! The encoder writes standard FLAC frames (variable block size, sample numbers): CONSTANT,
//! VERBATIM and FIXED-predictor subframes with Rice-coded residuals, wasted-bits detection
//! and stereo decorrelation. That's most of FLAC's gain on music at a fraction of the work of
//! LPC. The decoder reads exactly these subframe types (it rejects LPC). Frames are checked
//! against symphonia's FLAC decoder in the tests.

use anyhow::{Result, bail, ensure};

pub const BITS: u32 = 24;
const MAX_BLOCK: usize = 65535;

// ---------- bit I/O ----------

pub(crate) struct BitWriter {
    out: Vec<u8>,
    acc: u64,
    n: u32,
}

impl BitWriter {
    pub(crate) fn new(out: Vec<u8>) -> Self {
        Self { out, acc: 0, n: 0 }
    }
    pub(crate) fn put(&mut self, bits: u32, v: u64) {
        debug_assert!(bits <= 32);
        if bits == 0 {
            return;
        }
        self.acc = (self.acc << bits) | (v & ((1u64 << bits) - 1));
        self.n += bits;
        while self.n >= 8 {
            self.n -= 8;
            self.out.push((self.acc >> self.n) as u8);
        }
    }
    fn put_signed(&mut self, bits: u32, v: i64) {
        self.put(bits, v as u64);
    }
    fn unary(&mut self, mut zeros: u64) {
        while zeros >= 32 {
            self.put(32, 0);
            zeros -= 32;
        }
        self.put(zeros as u32 + 1, 1);
    }
    fn align(&mut self) {
        if self.n > 0 {
            self.put(8 - self.n, 0);
        }
    }
    pub(crate) fn finish(mut self) -> Vec<u8> {
        self.align();
        self.out
    }
}

struct BitReader<'a> {
    b: &'a [u8],
    pos: usize, // in bits
}

impl<'a> BitReader<'a> {
    fn get(&mut self, bits: u32) -> Result<u64> {
        ensure!(self.pos + bits as usize <= self.b.len() * 8, "truncated FLAC frame");
        let mut v = 0u64;
        for _ in 0..bits {
            let byte = self.b[self.pos >> 3];
            v = (v << 1) | ((byte >> (7 - (self.pos & 7))) & 1) as u64;
            self.pos += 1;
        }
        Ok(v)
    }
    fn signed(&mut self, bits: u32) -> Result<i64> {
        if bits == 0 {
            return Ok(0);
        }
        let v = self.get(bits)?;
        Ok(((v << (64 - bits)) as i64) >> (64 - bits))
    }
    fn unary(&mut self) -> Result<u64> {
        let mut n = 0;
        while self.get(1)? == 0 {
            n += 1;
        }
        Ok(n)
    }
    fn align(&mut self) {
        self.pos = (self.pos + 7) & !7;
    }
}

fn crc8(data: &[u8]) -> u8 {
    let mut c = 0u8;
    for &b in data {
        c ^= b;
        for _ in 0..8 {
            c = if c & 0x80 != 0 { (c << 1) ^ 0x07 } else { c << 1 };
        }
    }
    c
}

fn crc16(data: &[u8]) -> u16 {
    let mut c = 0u16;
    for &b in data {
        c ^= (b as u16) << 8;
        for _ in 0..8 {
            c = if c & 0x8000 != 0 { (c << 1) ^ 0x8005 } else { c << 1 };
        }
    }
    c
}

// ---------- encoder ----------

fn residual(x: &[i64], order: usize, out: &mut Vec<i64>) {
    out.clear();
    for i in order..x.len() {
        out.push(match order {
            0 => x[i],
            1 => x[i] - x[i - 1],
            2 => x[i] - 2 * x[i - 1] + x[i - 2],
            3 => x[i] - 3 * x[i - 1] + 3 * x[i - 2] - x[i - 3],
            _ => x[i] - 4 * x[i - 1] + 6 * x[i - 2] - 4 * x[i - 3] + x[i - 4],
        });
    }
}

fn zigzag(v: i64) -> u64 {
    ((v << 1) ^ (v >> 63)) as u64
}

/// Best Rice parameter and its cost in bits for these residuals.
fn rice_param(res: &[i64]) -> (u32, u64) {
    let n = res.len() as u64;
    if n == 0 {
        return (0, 0);
    }
    let sum: u64 = res.iter().map(|r| zigzag(*r)).sum();
    let guess = if sum > n { (63 - (sum / n).leading_zeros()).min(14) } else { 0 };
    let cost = |k: u32| n * (k as u64 + 1) + res.iter().map(|r| zigzag(*r) >> k).sum::<u64>();
    (guess.saturating_sub(1)..=(guess + 1).min(14)).map(|k| (k, cost(k))).min_by_key(|(_, c)| *c).unwrap()
}

/// Partition order and per-partition Rice parameters for a residual of a `block`-sized
/// subframe with `order` warm-up samples, and the total cost in bits.
fn rice_plan(res: &[i64], block: usize, order: usize) -> (u32, Vec<u32>, u64) {
    let mut best: Option<(u32, Vec<u32>, u64)> = None;
    for p in 0..=6u32 {
        let parts = 1usize << p;
        if block % parts != 0 || block / parts <= order {
            break;
        }
        let len = block / parts;
        let mut params = Vec::with_capacity(parts);
        let mut bits = 0u64;
        let mut at = 0;
        for i in 0..parts {
            let n = if i == 0 { len - order } else { len };
            let (k, c) = rice_param(&res[at..at + n]);
            params.push(k);
            bits += 4 + c;
            at += n;
        }
        if best.as_ref().is_none_or(|b| bits < b.2) {
            best = Some((p, params, bits));
        }
    }
    best.unwrap()
}

/// Rough size of a channel coded with its best fixed order (for choosing a stereo mode).
fn estimate(x: &[i64], scratch: &mut Vec<i64>) -> (usize, u64) {
    (0..=4.min(x.len().saturating_sub(1)))
        .map(|o| {
            residual(x, o, scratch);
            (o, scratch.iter().map(|r| r.unsigned_abs()).sum::<u64>())
        })
        .min_by_key(|(_, s)| *s)
        .unwrap_or((0, 0))
}

fn write_subframe(w: &mut BitWriter, x: &[i64], bps: u32, scratch: &mut Vec<i64>) {
    if x.iter().all(|v| *v == x[0]) {
        w.put(8, 0); // CONSTANT
        w.put_signed(bps, x[0]);
        return;
    }
    let or = x.iter().fold(0u64, |a, v| a | *v as u64);
    let wasted = or.trailing_zeros().min(bps - 1);
    let shifted: Vec<i64>;
    let x = if wasted > 0 {
        shifted = x.iter().map(|v| v >> wasted).collect();
        &shifted[..]
    } else {
        x
    };
    let bps = bps - wasted;
    let header = |w: &mut BitWriter, ty: u64| {
        w.put(1, 0);
        w.put(6, ty);
        if wasted > 0 {
            w.put(1, 1);
            w.unary(wasted as u64 - 1);
        } else {
            w.put(1, 0);
        }
    };
    let (order, _) = estimate(x, scratch);
    residual(x, order, scratch);
    let (p, params, rice_bits) = rice_plan(scratch, x.len(), order);
    let fixed_bits = order as u64 * bps as u64 + 6 + rice_bits;
    if fixed_bits >= x.len() as u64 * bps as u64 {
        header(w, 1); // VERBATIM
        for v in x {
            w.put_signed(bps, *v);
        }
        return;
    }
    header(w, 8 | order as u64);
    for v in &x[..order] {
        w.put_signed(bps, *v);
    }
    w.put(2, 0); // Rice, 4-bit parameters
    w.put(4, p as u64);
    let len = x.len() >> p;
    let mut at = 0;
    for (i, k) in params.iter().enumerate() {
        let n = if i == 0 { len - order } else { len };
        w.put(4, *k as u64);
        for r in &scratch[at..at + n] {
            let u = zigzag(*r);
            w.unary(u >> k);
            w.put(*k, u);
        }
        at += n;
    }
}

fn utf8_number(w: &mut BitWriter, v: u64) {
    if v < 0x80 {
        w.put(8, v);
        return;
    }
    let n = (2..=7u32).find(|n| v < 1u64 << (5 * n + 1)).unwrap_or(7);
    let first_bits = 7 - n;
    let lead = (0xFF00u64 >> n) & 0xFF;
    w.put(8, lead | (v >> (6 * (n - 1))) & ((1 << first_bits) - 1));
    for i in (0..n - 1).rev() {
        w.put(8, 0x80 | ((v >> (6 * i)) & 0x3F));
    }
}

fn block_size_code(block: usize) -> Option<u64> {
    match block {
        192 => Some(1),
        576 | 1152 | 2304 | 4608 => Some(2 + (block / 576).trailing_zeros() as u64),
        256 | 512 | 1024 | 2048 | 4096 | 8192 | 16384 | 32768 => Some(8 + (block / 256).trailing_zeros() as u64),
        _ => None,
    }
}

fn rate_code(rate: u32) -> (u64, Option<(u32, u64)>) {
    match rate {
        88_200 => (1, None),
        176_400 => (2, None),
        192_000 => (3, None),
        8_000 => (4, None),
        16_000 => (5, None),
        22_050 => (6, None),
        24_000 => (7, None),
        32_000 => (8, None),
        44_100 => (9, None),
        48_000 => (10, None),
        96_000 => (11, None),
        r if r <= 65535 => (13, Some((16, r as u64))),
        r if r % 10 == 0 && r / 10 <= 65535 => (14, Some((16, (r / 10) as u64))),
        _ => (0, None),
    }
}

/// The start of a FLAC stream for frames from [`encode`]: the `fLaC` marker and a STREAMINFO
/// block (block sizes 16..65535, frame sizes, length and MD5 unknown).
pub fn stream_header(rate: u32, channels: u16) -> Vec<u8> {
    let mut out = b"fLaC".to_vec();
    out.extend([0x80, 0, 0, 34]); // last metadata block, STREAMINFO, 34 bytes
    let mut si = BitWriter::new(Vec::new());
    si.put(16, 16);
    si.put(16, MAX_BLOCK as u64);
    si.put(24, 0);
    si.put(24, 0);
    si.put(20, rate as u64);
    si.put(3, channels.clamp(1, 8) as u64 - 1);
    si.put(5, BITS as u64 - 1);
    si.put(4, 0);
    si.put(32, 0);
    let mut si = si.finish();
    si.extend([0u8; 16]);
    out.extend(si);
    out
}

/// Encode interleaved float samples as FLAC frames (24-bit) starting at `sample_number`
/// (per channel). Blocks longer than FLAC allows become several frames.
pub fn encode(samples: &[f32], channels: usize, rate: u32, sample_number: u64) -> Vec<u8> {
    let frames = samples.len() / channels;
    let mut out = Vec::with_capacity(samples.len());
    let mut scratch = Vec::new();
    let mut start = 0;
    while start < frames {
        let n = (frames - start).min(MAX_BLOCK);
        let ch: Vec<Vec<i64>> =
            (0..channels).map(|c| (start..start + n).map(|i| (samples[i * channels + c].clamp(-1.0, 1.0) * 8_388_608.0).round().clamp(-8_388_608.0, 8_388_607.0) as i64).collect()).collect();
        out = encode_frame(out, &ch, rate, BITS, Number::Sample(sample_number + start as u64), &mut scratch);
        start += n;
    }
    out
}

/// How a frame says where it is: by sample number (variable block size, the stream frames) or by
/// frame number (fixed block size, files).
#[derive(Clone, Copy)]
pub(crate) enum Number {
    Sample(u64),
    Frame(u64, usize),
}

pub(crate) fn encode_frame(out: Vec<u8>, ch: &[Vec<i64>], rate: u32, bits: u32, number: Number, scratch: &mut Vec<i64>) -> Vec<u8> {
    let bps = bits;
    let block = ch[0].len();
    // Stereo: pick the cheapest of L/R, L/S, S/R, M/S.
    let mut assignment = ch.len() as u64 - 1;
    let mut coded: Vec<(Vec<i64>, u32)> = ch.iter().map(|c| (c.clone(), bps)).collect();
    if ch.len() == 2 {
        let (l, r) = (&ch[0], &ch[1]);
        let side: Vec<i64> = l.iter().zip(r).map(|(a, b)| a - b).collect();
        let mid: Vec<i64> = l.iter().zip(r).map(|(a, b)| (a + b) >> 1).collect();
        let cost = |x: &[i64], s: &mut Vec<i64>| estimate(x, s).1;
        let (cl, cr, cs, cm) = (cost(l, scratch), cost(r, scratch), cost(&side, scratch), cost(&mid, scratch));
        let options = [(cl + cr, 1u64), (cl + cs, 8), (cs + cr, 9), (cm + cs, 10)];
        let (_, mode) = options.iter().min_by_key(|(c, _)| *c).copied().unwrap();
        assignment = mode;
        coded = match mode {
            8 => vec![(l.clone(), bps), (side, bps + 1)],
            9 => vec![(side, bps + 1), (r.clone(), bps)],
            10 => vec![(mid, bps), (side, bps + 1)],
            _ => coded,
        };
    }
    let header_start = out.len();
    let mut w = BitWriter::new(out);
    w.put(15, 0b111111111111100);
    let (variable, n, fixed_block) = match number {
        Number::Sample(n) => (1, n, 0),
        Number::Frame(n, b) => (0, n, b),
    };
    w.put(1, variable); // 1: sample numbers, 0: frame numbers
    let bs_code = if variable == 0 && block == fixed_block { block_size_code(block) } else { None };
    w.put(4, bs_code.unwrap_or(0b0111)); // else block size - 1 follows as 16 bits
    let (rc, rate_extra) = rate_code(rate);
    w.put(4, rc);
    w.put(4, assignment);
    w.put(
        3,
        match bps {
            8 => 0b001,
            12 => 0b010,
            16 => 0b100,
            20 => 0b101,
            _ => 0b110,
        },
    );
    w.put(1, 0);
    utf8_number(&mut w, n);
    if bs_code.is_none() {
        w.put(16, block as u64 - 1);
    }
    if let Some((bits, v)) = rate_extra {
        w.put(bits, v);
    }
    let crc = crc8(&w.out[header_start..]);
    w.put(8, crc as u64);
    for (x, bps) in &coded {
        write_subframe(&mut w, x, *bps, scratch);
    }
    let mut out = w.finish();
    let crc = crc16(&out[header_start..]);
    out.extend(crc.to_be_bytes());
    out
}

// ---------- decoder ----------

/// Decode concatenated FLAC frames (as written by [`encode`]) to interleaved floats.
pub fn decode(data: &[u8]) -> Result<(u16, Vec<f32>)> {
    let mut out = Vec::new();
    let mut channels = 0;
    let mut at = 0;
    while at < data.len() {
        let (ch, used) = decode_frame(&data[at..], &mut out)?;
        channels = ch;
        at += used;
    }
    Ok((channels, out))
}

fn decode_frame(b: &[u8], out: &mut Vec<f32>) -> Result<(u16, usize)> {
    let mut r = BitReader { b, pos: 0 };
    ensure!(r.get(15)? == 0b111111111111100, "no FLAC frame sync");
    r.get(1)?;
    let bs_code = r.get(4)?;
    let rate_code = r.get(4)?;
    let assignment = r.get(4)?;
    let bps = match r.get(3)? {
        1 => 8,
        2 => 12,
        4 => 16,
        5 => 20,
        6 => 24,
        7 => 32,
        _ => bail!("unsupported FLAC sample size"),
    };
    r.get(1)?;
    // UTF-8 coded frame/sample number
    let first = r.get(8)?;
    let extra = (first as u8).leading_ones().saturating_sub(1);
    for _ in 0..extra {
        r.get(8)?;
    }
    let block = match bs_code {
        1 => 192,
        2..=5 => 576 << (bs_code - 2),
        6 => r.get(8)? as usize + 1,
        7 => r.get(16)? as usize + 1,
        8..=15 => 256 << (bs_code - 8),
        _ => bail!("reserved FLAC block size"),
    };
    match rate_code {
        12 => {
            r.get(8)?;
        }
        13 | 14 => {
            r.get(16)?;
        }
        15 => bail!("invalid FLAC sample rate"),
        _ => {}
    }
    let header_len = r.pos / 8;
    ensure!(r.get(8)? as u8 == crc8(&b[..header_len]), "FLAC header CRC mismatch");
    let channels = match assignment {
        0..=7 => assignment as usize + 1,
        8..=10 => 2,
        _ => bail!("reserved FLAC channel assignment"),
    };
    let mut ch: Vec<Vec<i64>> = Vec::with_capacity(channels);
    for c in 0..channels {
        let side = matches!((assignment, c), (8, 1) | (9, 0) | (10, 1));
        ch.push(read_subframe(&mut r, block, bps + side as u32)?);
    }
    r.align();
    let end = r.pos / 8;
    ensure!(end + 2 <= b.len(), "truncated FLAC frame");
    ensure!(u16::from_be_bytes([b[end], b[end + 1]]) == crc16(&b[..end]), "FLAC frame CRC mismatch");
    match assignment {
        8 => {
            for i in 0..block {
                ch[1][i] = ch[0][i] - ch[1][i];
            }
        }
        9 => {
            for i in 0..block {
                ch[0][i] += ch[1][i];
            }
        }
        10 => {
            for i in 0..block {
                let side = ch[1][i];
                let mid = (ch[0][i] << 1) | (side & 1);
                ch[0][i] = (mid + side) >> 1;
                ch[1][i] = (mid - side) >> 1;
            }
        }
        _ => {}
    }
    let scale = 1.0 / (1u64 << (bps - 1)) as f32;
    out.reserve(block * channels);
    for i in 0..block {
        for c in &ch {
            out.push(c[i] as f32 * scale);
        }
    }
    Ok((channels as u16, end + 2))
}

fn read_subframe(r: &mut BitReader, block: usize, bps: u32) -> Result<Vec<i64>> {
    ensure!(r.get(1)? == 0, "bad FLAC subframe padding");
    let ty = r.get(6)?;
    let wasted = if r.get(1)? == 1 { r.unary()? as u32 + 1 } else { 0 };
    let bps = bps - wasted;
    let mut x = match ty {
        0 => vec![r.signed(bps)?; block],
        1 => (0..block).map(|_| r.signed(bps)).collect::<Result<_>>()?,
        8..=12 => {
            let order = (ty - 8) as usize;
            let mut x: Vec<i64> = (0..order).map(|_| r.signed(bps)).collect::<Result<_>>()?;
            let method = r.get(2)?;
            ensure!(method <= 1, "reserved FLAC residual coding");
            let (pbits, escape) = if method == 0 { (4, 15) } else { (5, 31) };
            let p = r.get(4)?;
            let len = block >> p;
            for part in 0..(1usize << p) {
                let n = if part == 0 { len - order } else { len };
                let k = r.get(pbits)?;
                if k == escape {
                    let raw = r.get(5)? as u32;
                    for _ in 0..n {
                        x.push(r.signed(raw)?);
                    }
                } else {
                    for _ in 0..n {
                        let u = (r.unary()? << k) | r.get(k as u32)?;
                        x.push(((u >> 1) as i64) ^ -((u & 1) as i64));
                    }
                }
            }
            for i in order..block {
                let p = match order {
                    0 => 0,
                    1 => x[i - 1],
                    2 => 2 * x[i - 1] - x[i - 2],
                    3 => 3 * x[i - 1] - 3 * x[i - 2] + x[i - 3],
                    _ => 4 * x[i - 1] - 6 * x[i - 2] + 4 * x[i - 3] - x[i - 4],
                };
                x[i] += p;
            }
            x
        }
        _ => bail!("unsupported FLAC subframe type {ty} (LPC isn't used by Hearth)"),
    };
    if wasted > 0 {
        for v in &mut x {
            *v <<= wasted;
        }
    }
    Ok(x)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn music(frames: usize, channels: usize, bits16: bool) -> Vec<f32> {
        let mut seed = 1u32;
        (0..frames * channels)
            .map(|i| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let t = (i / channels) as f32 / 48_000.0;
                let c = (i % channels) as f32;
                let v = 0.3 * (t * 440.0 * std::f32::consts::TAU + c).sin() + 0.1 * (t * 3_100.0 * std::f32::consts::TAU).sin() + ((seed >> 9) as f32 / 8_388_608.0 - 1.0) * 0.001;
                if bits16 { (v * 32768.0).round() / 32768.0 } else { v }
            })
            .collect()
    }

    fn as24(x: &[f32]) -> Vec<f32> {
        x.iter().map(|s| (s.clamp(-1.0, 1.0) * 8_388_608.0).round().clamp(-8_388_608.0, 8_388_607.0) / 8_388_608.0).collect()
    }

    #[test]
    fn roundtrip_is_lossless() {
        for (channels, bits16) in [(2, true), (2, false), (1, false), (6, true)] {
            let src = music(4800, channels, bits16);
            let enc = encode(&src, channels, 48_000, 123_456);
            let (ch, dec) = decode(&enc).unwrap();
            assert_eq!(ch as usize, channels);
            assert_eq!(dec, as24(&src), "{channels} ch, 16-bit={bits16}");
        }
        // silence, full scale, and a block longer than one FLAC frame
        let silence = vec![0.0f32; 2 * 1000];
        assert!(encode(&silence, 2, 44_100, 0).len() < 40);
        let jumps = [0.0f32, 0.5, -0.5, 1.0, -1.0, 0.123456];
        assert_eq!(decode(&encode(&jumps, 2, 48_000, 0)).unwrap().1, as24(&jumps));
        let loud: Vec<f32> = (0..2000).map(|i| if i % 2 == 0 { 1.0 } else { -1.0 }).collect();
        assert_eq!(decode(&encode(&loud, 2, 44_100, 0)).unwrap().1, as24(&loud));
        let long = music(70_000, 2, true);
        assert_eq!(decode(&encode(&long, 2, 96_000, 0)).unwrap().1, as24(&long));
    }

    #[test]
    fn compresses() {
        let cd = music(48_000, 2, true);
        let size = encode(&cd, 2, 44_100, 0).len();
        let s16 = cd.len() * 2;
        assert!(size < s16 * 7 / 10, "16-bit material: {size} vs {s16} bytes as s16");
    }

    /// `HEARTH_FLAC_BENCH=a.f32,b.f32 cargo test --release flac::tests::bench -- --ignored --nocapture`
    /// (raw stereo f32le files at the rate given in HEARTH_FLAC_RATE, default 44100).
    #[test]
    #[ignore]
    fn bench() {
        let rate: u32 = std::env::var("HEARTH_FLAC_RATE").ok().and_then(|r| r.parse().ok()).unwrap_or(44_100);
        for path in std::env::var("HEARTH_FLAC_BENCH").unwrap_or_default().split(',').filter(|p| !p.is_empty()) {
            let raw = std::fs::read(path).unwrap();
            let src: Vec<f32> = raw.chunks_exact(4).map(|b| f32::from_le_bytes(b.try_into().unwrap())).collect();
            let chunk = rate as usize / 10 * 2; // 100 ms messages, like the player
            let t = std::time::Instant::now();
            let size: usize = src.chunks(chunk).enumerate().map(|(i, c)| encode(c, 2, rate, (i * chunk / 2) as u64).len()).sum();
            let secs = src.len() as f64 / 2.0 / rate as f64;
            println!(
                "{path}: {:.0}% of s16, {:.0}% of s24, {:.0}x realtime",
                100.0 * size as f64 / (src.len() * 2) as f64,
                100.0 * size as f64 / (src.len() * 3) as f64,
                secs / t.elapsed().as_secs_f64()
            );
        }
    }

    /// Frames for the Android decoder's unit test (FlacDecoderTest.kt).
    #[test]
    fn android_fixture() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("android/app/src/test/resources");
        if !dir.exists() {
            return;
        }
        let mut src = music(4800, 2, false);
        src.extend(music(2000, 2, true));
        src.extend(vec![0.0; 2 * 500]);
        src.extend([1.0, -1.0, 0.5, -0.5, 0.123456, 0.0]);
        let mut flac = Vec::new();
        let mut at = 0u64;
        for chunk in src.chunks(2 * 1200) {
            flac.extend(encode(chunk, 2, 48_000, at));
            at += chunk.len() as u64 / 2;
        }
        let want: Vec<u8> = as24(&src).iter().flat_map(|s| ((s * 8_388_608.0) as i32).to_le_bytes()).collect();
        std::fs::write(dir.join("frames.flac"), flac).unwrap();
        std::fs::write(dir.join("frames.s32"), want).unwrap();
    }

    #[test]
    fn corrupt_frames_are_rejected() {
        let mut enc = encode(&music(1000, 2, false), 2, 48_000, 0);
        let mid = enc.len() / 2;
        enc[mid] ^= 0x10;
        assert!(decode(&enc).is_err());
    }

    #[test]
    fn stream_header_layout() {
        let h = stream_header(44_100, 2);
        assert_eq!(&h[..8], &[b'f', b'L', b'a', b'C', 0x80, 0, 0, 34]);
        assert_eq!(h.len(), 42);
        // sample rate (20 bits), channels − 1 (3 bits), bits − 1 (5 bits)
        let v = u32::from_be_bytes(h[18..22].try_into().unwrap());
        assert_eq!(v >> 12, 44_100);
        assert_eq!((v >> 9) & 7, 1);
        assert_eq!((v >> 4) & 31, 23);
    }

    /// The frames are standard FLAC: symphonia decodes a stream made of them identically.
    #[test]
    fn symphonia_decodes_our_frames() {
        use symphonia::core::codecs::audio::AudioDecoderOptions;
        use symphonia::core::formats::FormatOptions;
        use symphonia::core::formats::probe::Hint;
        use symphonia::core::io::MediaSourceStream;
        use symphonia::core::meta::MetadataOptions;

        let src = music(10_000, 2, false);
        let mut file = b"fLaC".to_vec();
        // STREAMINFO (last metadata block): sizes 16..65535, rate 48000, 2 ch, 24 bits, 10000 samples
        file.extend([0x80, 0, 0, 34]);
        let mut si = BitWriter::new(Vec::new());
        si.put(16, 16);
        si.put(16, 65535);
        si.put(24, 0);
        si.put(24, 0);
        si.put(20, 48_000);
        si.put(3, 1);
        si.put(5, 23);
        si.put(4, 0);
        si.put(32, 10_000);
        let mut si = si.finish();
        si.extend([0u8; 16]); // MD5 unknown
        file.extend(si);
        for (i, chunk) in src.chunks(2 * 2500).enumerate() {
            file.extend(encode(chunk, 2, 48_000, (i * 2500) as u64));
        }
        let mss = MediaSourceStream::new(Box::new(std::io::Cursor::new(file)), Default::default());
        let mut hint = Hint::new();
        hint.with_extension("flac");
        let mut format = symphonia::default::get_probe().probe(&hint, mss, FormatOptions::default(), MetadataOptions::default()).unwrap();
        let track = format.default_track(symphonia::core::formats::TrackType::Audio).unwrap().clone();
        let mut dec = symphonia::default::get_codecs().make_audio_decoder(track.codec_params.as_ref().unwrap().audio().unwrap(), &AudioDecoderOptions::default()).unwrap();
        let mut got: Vec<f32> = Vec::new();
        while let Ok(Some(packet)) = format.next_packet() {
            let buf = dec.decode(&packet).unwrap();
            let mut v = vec![0f32; buf.samples_interleaved()];
            buf.copy_to_slice_interleaved(&mut v);
            got.extend(v);
        }
        let want = as24(&src);
        assert_eq!(got.len(), want.len());
        let max_err = got.iter().zip(&want).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
        assert!(max_err < 1e-6, "max error {max_err}");
    }
}
