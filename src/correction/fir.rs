//! The convolution stage: an impulse response (a FIR filter made by a room correction tool, or
//! later by Hearth) applied by uniform partitioned convolution (overlap-save, the filter split
//! into blocks of `P` frames, each block's spectrum multiplied in a frequency-domain delay
//! line). The cost per frame stays low for long filters and the added latency is one block.
//!
//! - **Files:** WAV or FLAC impulse responses; mono applies to every channel, stereo maps
//!   left/right. The samples are kept in the settings database (`output_fir`), the config only
//!   names them.
//! - **Rates:** a filter made for another rate is resampled (band-limited) with its gain kept.
//! - **Latency:** one block, ~5.3 ms at every rate (256 frames at 48 kHz, 512 at 96 kHz …),
//!   reported to group sync.
//! - **Budget:** a filter whose cost would be too high for the machine is refused at upload.

use std::sync::Arc;

use serde::{Deserialize, Serialize};

use super::{Correction, Stage};

/// The longest filter accepted (frames at its own rate): ~5.5 s at 48 kHz.
pub const MAX_TAPS: usize = 262_144;
/// Partition size at 48 kHz (frames); scaled with the rate so the latency stays the same.
pub const PARTITION_48K: usize = 256;

/// The filter's samples, per channel (1: every channel; 2: left, right).
#[derive(Debug, PartialEq)]
pub struct FirData {
    pub channels: Vec<Vec<f64>>,
}

/// An impulse response applied by convolution.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FirConfig {
    /// The uploaded file's name (shown).
    pub name: String,
    /// The filter's own sample rate.
    pub rate: u32,
    pub channels: u16,
    pub taps: usize,
    /// The filter's largest gain at any frequency (dB), for automatic headroom.
    #[serde(default)]
    pub peak_db: f64,
    /// Off: kept but not applied.
    #[serde(default = "yes")]
    pub enabled: bool,
    /// The samples (loaded from `output_fir`, never in the JSON).
    #[serde(skip)]
    pub data: Option<Arc<FirData>>,
}

fn yes() -> bool {
    true
}

impl PartialEq for FirConfig {
    fn eq(&self, o: &Self) -> bool {
        self.name == o.name && self.rate == o.rate && self.channels == o.channels && self.taps == o.taps && self.peak_db == o.peak_db && self.enabled == o.enabled
    }
}

impl FirConfig {
    pub fn validate(&self) -> anyhow::Result<()> {
        if self.taps == 0 || self.taps > MAX_TAPS {
            anyhow::bail!("the filter has {} taps; at most {MAX_TAPS}", self.taps);
        }
        if !(1..=2).contains(&self.channels) {
            anyhow::bail!("a filter has one channel (all speakers) or two (left, right)");
        }
        if !(8_000..=384_000).contains(&self.rate) {
            anyhow::bail!("unsupported filter sample rate {}", self.rate);
        }
        Ok(())
    }

    /// Build from decoded samples (interleaved) and measure its peak gain.
    pub fn from_samples(name: &str, rate: u32, channels: u16, interleaved: &[f32]) -> anyhow::Result<Self> {
        let ch = channels as usize;
        if ch == 0 || ch > 2 {
            anyhow::bail!("a filter has one channel (all speakers) or two (left, right); this file has {ch}");
        }
        let taps = interleaved.len() / ch;
        let data: Vec<Vec<f64>> = (0..ch).map(|c| interleaved.iter().skip(c).step_by(ch).map(|&x| x as f64).collect()).collect();
        if data.iter().flatten().any(|x| !x.is_finite()) {
            anyhow::bail!("the filter contains invalid samples");
        }
        let peak_db = data.iter().map(|h| peak_gain_db(h)).fold(f64::MIN, f64::max);
        let cfg = Self { name: name.chars().take(120).collect(), rate, channels, taps, peak_db, enabled: true, data: Some(Arc::new(FirData { channels: data })) };
        cfg.validate()?;
        Ok(cfg)
    }
}

// ---------- FFT ----------

/// In-place iterative radix-2 complex FFT; `inverse` scales by 1/n.
fn fft(re: &mut [f64], im: &mut [f64], inverse: bool) {
    let n = re.len();
    let mut j = 0;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j |= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let sign = if inverse { 1.0 } else { -1.0 };
    let mut len = 2;
    while len <= n {
        let ang = sign * 2.0 * std::f64::consts::PI / len as f64;
        let half = len / 2;
        for k in 0..half {
            let (wi, wr) = (ang * k as f64).sin_cos();
            for start in (0..n).step_by(len) {
                let (a, b) = (start + k, start + k + half);
                let (tr, ti) = (re[b] * wr - im[b] * wi, re[b] * wi + im[b] * wr);
                re[b] = re[a] - tr;
                im[b] = im[a] - ti;
                re[a] += tr;
                im[a] += ti;
            }
        }
        len <<= 1;
    }
    if inverse {
        let s = 1.0 / n as f64;
        re.iter_mut().for_each(|x| *x *= s);
        im.iter_mut().for_each(|x| *x *= s);
    }
}

/// The largest magnitude of a filter's response (dB).
pub fn peak_gain_db(h: &[f64]) -> f64 {
    let n = (h.len() * 2).next_power_of_two().max(1024);
    let (mut re, mut im) = (vec![0.0; n], vec![0.0; n]);
    re[..h.len()].copy_from_slice(h);
    fft(&mut re, &mut im, false);
    let peak = re.iter().zip(&im).take(n / 2 + 1).map(|(r, i)| r * r + i * i).fold(0.0f64, f64::max);
    10.0 * peak.max(1e-30).log10()
}

/// The FIR's loudness change on channel `c` (dB, K-weighted, on typical music; see
/// `crate::loudness`), worked out once per loaded filter.
pub fn loudness_db(d: &Arc<FirData>, c: usize, rate: u32) -> f64 {
    static CACHE: std::sync::OnceLock<parking_lot::Mutex<std::collections::HashMap<(usize, usize), f64>>> = std::sync::OnceLock::new();
    let key = (Arc::as_ptr(d) as usize, c);
    let cache = CACHE.get_or_init(Default::default);
    if let Some(v) = cache.lock().get(&key) {
        return *v;
    }
    let Some(h) = d.channels.get(c).or_else(|| d.channels.first()) else { return 0.0 };
    let n = (h.len() * 2).next_power_of_two().max(1024);
    let (mut re, mut im) = (vec![0.0; n], vec![0.0; n]);
    re[..h.len()].copy_from_slice(h);
    fft(&mut re, &mut im, false);
    let v = crate::loudness::delta_db(|f| {
        let bin = ((f / rate as f64) * n as f64).round() as usize;
        let bin = bin.min(n / 2);
        10.0 * (re[bin] * re[bin] + im[bin] * im[bin]).max(1e-30).log10()
    });
    cache.lock().insert(key, v);
    v
}

// ---------- resampling ----------

/// Resample a filter from `from` to `to` Hz, band-limited (windowed sinc), keeping its gain.
pub fn resample(h: &[f64], from: u32, to: u32) -> Vec<f64> {
    if from == to {
        return h.to_vec();
    }
    let ratio = from as f64 / to as f64; // input frames per output frame
    let cutoff = (to as f64 / from as f64).min(1.0);
    let half = 32.0 / cutoff; // filter half-width in input frames
    let out_len = ((h.len() as f64) / ratio).ceil() as usize;
    (0..out_len)
        .map(|n| {
            let t = n as f64 * ratio;
            let lo = (t - half).floor().max(0.0) as usize;
            let hi = ((t + half).ceil() as usize).min(h.len().saturating_sub(1));
            let mut acc = 0.0;
            for (k, hk) in h.iter().enumerate().take(hi + 1).skip(lo) {
                let x = t - k as f64;
                let w = 0.5 + 0.5 * (std::f64::consts::PI * x / half).cos(); // Hann window
                let s = if x.abs() < 1e-12 { cutoff } else { (std::f64::consts::PI * x * cutoff).sin() / (std::f64::consts::PI * x) };
                acc += hk * s * w;
            }
            acc * ratio
        })
        .collect()
}

// ---------- the stage ----------

pub fn partition(rate: u32) -> usize {
    let p = (PARTITION_48K as f64 * rate as f64 / 48_000.0).round() as usize;
    p.next_power_of_two().max(64)
}

struct ChannelConv {
    /// Spectra of the filter's partitions (re, im), each of length 2P.
    parts: Vec<(Vec<f64>, Vec<f64>)>,
    /// Frequency-domain delay line: spectra of the last K input blocks (newest at `head`).
    fdl: Vec<(Vec<f64>, Vec<f64>)>,
    head: usize,
    /// The previous and current input block (2P), and the output block being played.
    input: Vec<f64>,
    output: Vec<f64>,
}

struct Convolver {
    p: usize,
    pos: usize,
    channels: Vec<ChannelConv>,
    acc_re: Vec<f64>,
    acc_im: Vec<f64>,
}

impl Convolver {
    fn new(filters: &[Vec<f64>], p: usize) -> Self {
        let n = 2 * p;
        let channels = filters
            .iter()
            .map(|h| {
                let k = h.len().div_ceil(p).max(1);
                let parts = (0..k)
                    .map(|i| {
                        let (mut re, mut im) = (vec![0.0; n], vec![0.0; n]);
                        for (j, v) in h.iter().skip(i * p).take(p).enumerate() {
                            re[j] = *v;
                        }
                        fft(&mut re, &mut im, false);
                        (re, im)
                    })
                    .collect();
                ChannelConv { parts, fdl: vec![(vec![0.0; n], vec![0.0; n]); k], head: 0, input: vec![0.0; n], output: vec![0.0; p] }
            })
            .collect();
        Self { p, pos: 0, channels, acc_re: vec![0.0; n], acc_im: vec![0.0; n] }
    }

    /// One block of P new frames per channel is in `input[P..]`: compute the next output block.
    fn block(&mut self) {
        let (p, n) = (self.p, 2 * self.p);
        for c in &mut self.channels {
            let k = c.parts.len();
            c.head = (c.head + k - 1) % k;
            let (re, im) = &mut c.fdl[c.head];
            re.copy_from_slice(&c.input);
            im.iter_mut().for_each(|x| *x = 0.0);
            fft(re, im, false);
            self.acc_re.iter_mut().for_each(|x| *x = 0.0);
            self.acc_im.iter_mut().for_each(|x| *x = 0.0);
            // real signals: only bins 0..=P are needed, the rest are their mirror images
            for (i, (hr, hi)) in c.parts.iter().enumerate() {
                let (xr, xi) = &c.fdl[(c.head + i) % k];
                for j in 0..=p {
                    self.acc_re[j] += xr[j] * hr[j] - xi[j] * hi[j];
                    self.acc_im[j] += xr[j] * hi[j] + xi[j] * hr[j];
                }
            }
            for j in 1..p {
                self.acc_re[n - j] = self.acc_re[j];
                self.acc_im[n - j] = -self.acc_im[j];
            }
            fft(&mut self.acc_re, &mut self.acc_im, true);
            c.output.copy_from_slice(&self.acc_re[p..n]);
            // slide: the current block becomes the previous one
            c.input.copy_within(p..n, 0);
        }
    }
}

struct Fir {
    conv: Convolver,
}

impl Stage for Fir {
    fn id(&self) -> &'static str {
        "fir"
    }

    fn latency_frames(&self) -> usize {
        self.conv.p
    }

    fn process(&mut self, buf: &mut [f64], ch: usize) {
        let p = self.conv.p;
        for frame in buf.chunks_exact_mut(ch) {
            let pos = self.conv.pos;
            for (c, x) in frame.iter_mut().enumerate() {
                let Some(cc) = self.conv.channels.get_mut(c) else { continue };
                cc.input[p + pos] = *x;
                *x = cc.output[pos];
            }
            self.conv.pos += 1;
            if self.conv.pos == p {
                self.conv.pos = 0;
                self.conv.block();
            }
        }
    }
}

/// The filter for each of `ch` channels at `rate`.
fn filters_for(f: &FirConfig, rate: u32, ch: usize) -> Option<Vec<Vec<f64>>> {
    let data = f.data.as_ref()?;
    let per: Vec<Vec<f64>> = data.channels.iter().map(|h| resample(h, f.rate, rate)).collect();
    Some((0..ch).map(|c| per[if per.len() == 1 { 0 } else { c.min(per.len() - 1) }].clone()).collect())
}

pub fn build(cfg: &Correction, rate: u32, ch: usize) -> Option<Box<dyn Stage>> {
    let f = cfg.fir.as_ref().filter(|f| f.enabled)?;
    let filters = filters_for(f, rate, ch)?;
    Some(Box::new(Fir { conv: Convolver::new(&filters, partition(rate)) }))
}

pub fn max_boost_db(cfg: &Correction, _: f64) -> f64 {
    cfg.fir.as_ref().filter(|f| f.enabled && f.data.is_some()).map_or(0.0, |f| f.peak_db.max(0.0))
}

/// One block at 48 kHz (the same time at every rate).
pub fn latency_ns(cfg: &Correction) -> i64 {
    if cfg.fir.as_ref().is_some_and(|f| f.enabled && f.data.is_some()) { (PARTITION_48K as i64 * 1_000_000_000) / 48_000 } else { 0 }
}

/// How much of one CPU core the filter takes on this machine, playing stereo at `rate`: it is
/// run on a quarter second of noise and timed (0.1 = 10 % of real time).
pub fn load_on_this_machine(f: &FirConfig, rate: u32) -> f64 {
    let Some(filters) = filters_for(f, rate, 2) else { return 0.0 };
    let mut st = Fir { conv: Convolver::new(&filters, partition(rate)) };
    let frames = rate as usize / 4;
    let mut s = 1u32;
    let mut buf: Vec<f64> = (0..frames * 2)
        .map(|_| {
            s ^= s << 13;
            s ^= s >> 17;
            s ^= s << 5;
            s as f64 / u32::MAX as f64 - 0.5
        })
        .collect();
    let t = std::time::Instant::now();
    st.process(&mut buf, 2);
    t.elapsed().as_secs_f64() / 0.25
}

/// The most of one core a speaker's filter may take (several speakers may each run one).
pub const MAX_LOAD: f64 = 0.25;

/// Decode an uploaded WAV/FLAC impulse response.
/// Install an uploaded impulse response as `output_id`'s convolution filter (the API and
/// plugins with `outputs.correction`): refused when it would take more than a quarter of a CPU
/// core here.
pub fn install(zones: &crate::zone::ZoneManager, output_id: &str, name: &str, bytes: &[u8]) -> anyhow::Result<()> {
    let fir = decode_upload(name, bytes)?;
    // timed on this machine at the highest common rate the speaker may play
    let load = load_on_this_machine(&fir, 96_000);
    if load > MAX_LOAD {
        anyhow::bail!("this filter is too long for this machine ({} taps would take {:.0} % of a CPU core); shorten it", fir.taps, load * 100.0);
    }
    let out = zones.output(output_id).ok_or_else(|| anyhow::anyhow!("no such output: {output_id}"))?;
    let mut c = out.correction().map(|c| (*c).clone()).unwrap_or_default();
    c.fir = Some(fir);
    c.source = super::Source::Imported;
    zones.set_correction(output_id, Some(c))
}

pub fn decode_upload(name: &str, bytes: &[u8]) -> anyhow::Result<FirConfig> {
    let ext = std::path::Path::new(name).extension().and_then(|e| e.to_str()).unwrap_or("wav").to_ascii_lowercase();
    if !["wav", "flac", "wave"].contains(&ext.as_str()) {
        anyhow::bail!("upload a WAV or FLAC impulse response");
    }
    let tmp = std::env::temp_dir().join(format!("hearth-fir-{}-{}.{ext}", std::process::id(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0)));
    std::fs::write(&tmp, bytes)?;
    let res = (|| {
        let mut dec = crate::audio::Decoder::open(&tmp)?;
        let mut samples = Vec::new();
        let mut fmt = None;
        while let Some(chunk) = dec.next_chunk()? {
            fmt = Some(chunk.format);
            samples.extend_from_slice(chunk.samples);
            if samples.len() > MAX_TAPS * 2 + 8 {
                anyhow::bail!("the filter is longer than {MAX_TAPS} taps");
            }
        }
        let fmt = fmt.ok_or_else(|| anyhow::anyhow!("the file has no audio"))?;
        FirConfig::from_samples(name, fmt.rate, fmt.channels, &samples)
    })();
    let _ = std::fs::remove_file(&tmp);
    res
}

#[cfg(test)]
mod tests {
    use super::*;

    fn direct(x: &[f64], h: &[f64]) -> Vec<f64> {
        (0..x.len()).map(|n| (0..h.len()).filter(|k| *k <= n).map(|k| h[k] * x[n - k]).sum()).collect()
    }

    fn noise(n: usize, seed: u32) -> Vec<f64> {
        let mut s = seed.max(1);
        (0..n)
            .map(|_| {
                s ^= s << 13;
                s ^= s >> 17;
                s ^= s << 5;
                s as f64 / u32::MAX as f64 - 0.5
            })
            .collect()
    }

    #[test]
    fn partitioned_matches_direct_convolution() {
        for taps in [1usize, 100, 256, 257, 1500] {
            let h = noise(taps, 3 + taps as u32);
            let x = noise(4000, 99);
            let p = 256;
            let mut st = Fir { conv: Convolver::new(&[h.clone()], p) };
            let mut buf = x.clone();
            // in uneven chunks, as the player writes them
            let mut at = 0;
            for len in [7usize, 300, 1, 1000, 2692] {
                st.process(&mut buf[at..at + len], 1);
                at += len;
            }
            let want = direct(&x, &h);
            for n in p..x.len() {
                assert!((buf[n] - want[n - p]).abs() < 1e-9, "taps {taps}, frame {n}: {} vs {}", buf[n], want[n - p]);
            }
            assert!(buf[..p].iter().all(|v| *v == 0.0), "the first block is the latency");
            assert_eq!(st.latency_frames(), p);
        }
    }

    #[test]
    fn stereo_filters_map_left_and_right() {
        let mut cfg = FirConfig::from_samples("t.wav", 48_000, 2, &[1.0, 0.5, 0.0, 0.0]).unwrap();
        let fs = filters_for(&cfg, 48_000, 2).unwrap();
        assert_eq!((fs[0][0], fs[1][0]), (1.0, 0.5));
        cfg = FirConfig::from_samples("m.wav", 48_000, 1, &[0.25, 0.0]).unwrap();
        let fs = filters_for(&cfg, 48_000, 2).unwrap();
        assert_eq!((fs[0][0], fs[1][0]), (0.25, 0.25), "mono applies to every channel");
        assert!((cfg.peak_db - 20.0 * 0.25f64.log10()).abs() < 1e-6);
    }

    #[test]
    fn resampling_keeps_the_gain() {
        // a low-pass-ish filter made at 96 kHz, used at 48 kHz and 44.1 kHz, and the reverse
        let h96: Vec<f64> = (0..400)
            .map(|n| {
                let x = n as f64 - 200.0;
                if x == 0.0 { 0.1 } else { (std::f64::consts::PI * x * 0.1).sin() / (std::f64::consts::PI * x) }
            })
            .collect();
        let dc = |h: &[f64]| h.iter().sum::<f64>();
        let g96 = dc(&h96);
        for to in [48_000u32, 44_100, 192_000] {
            let r = resample(&h96, 96_000, to);
            assert!((20.0 * (dc(&r) / g96).log10()).abs() < 0.1, "to {to}: {} vs {g96}", dc(&r));
        }
        assert_eq!(resample(&h96, 96_000, 96_000), h96);
    }

    #[test]
    fn long_filters_fit_the_budget() {
        // a 64k-tap stereo filter on four outputs: 1 s of audio in well under a second
        let h = noise(65_536, 5);
        let mut stages: Vec<Fir> = (0..4).map(|_| Fir { conv: Convolver::new(&[h.clone(), h.clone()], partition(48_000)) }).collect();
        let mut buf = noise(96_000, 6);
        let t = std::time::Instant::now();
        for st in &mut stages {
            st.process(&mut buf, 2);
        }
        let took = t.elapsed().as_secs_f64();
        // on its own this takes ~0.45 s here; the margin is for test runs sharing the CPU
        assert!(took < 2.0, "{took} s for 4 outputs");
        let cfg = FirConfig::from_samples("x.wav", 48_000, 1, &h.iter().map(|x| *x as f32).collect::<Vec<_>>()).unwrap();
        let load = (0..3).map(|_| load_on_this_machine(&cfg, 48_000)).fold(f64::MAX, f64::min);
        assert!(load > 0.0 && load < 0.5, "{load}");
    }

    #[test]
    fn latency_is_one_block_at_every_rate() {
        assert_eq!(partition(48_000), 256);
        assert_eq!(partition(96_000), 512);
        assert_eq!(partition(44_100), 256);
        let cfg = Correction { fir: Some(FirConfig::from_samples("x.wav", 48_000, 1, &[1.0]).unwrap()), ..Default::default() };
        assert_eq!(latency_ns(&cfg), 5_333_333);
        assert!(FirConfig::from_samples("x.wav", 48_000, 3, &[1.0, 1.0, 1.0]).is_err());
    }
}
