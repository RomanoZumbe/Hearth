//! FLAC files (ripping and recording plan, phase 1): the frame encoder of [`crate::flac`] with
//! fixed 4096-sample blocks, written as a complete file:
//!
//! - **STREAMINFO** with the length, frame sizes and the MD5 of the audio;
//! - a **seek table** (a point every 10 s; space is reserved up front, so the file is written in
//!   one pass and patched at the end);
//! - **Vorbis comments** (tags) and an optional embedded **picture**;
//! - padding, so tags written later (lofty) fit without rewriting the audio.
//!
//! Samples come in as integers at the file's bit depth (16 for CDs, 24 for recordings), or as
//! floats that are scaled to it.

use std::fs::File;
use std::io::{BufWriter, Seek, SeekFrom, Write};
use std::path::Path;

use anyhow::{ensure, Context, Result};

use crate::flac::{encode_frame, BitWriter, Number};
use crate::md5::Md5;

pub const BLOCK: usize = 4096;
const SEEK_SECS: u64 = 10;
/// Seek points reserved when the length isn't known (4 hours).
const SEEK_SLOTS_UNKNOWN: u64 = 4 * 3600 / SEEK_SECS + 1;
const PADDING: usize = 8192;

#[derive(Debug, Clone, Default)]
pub struct Meta {
    /// Vorbis comments, e.g. ("TITLE", "…").
    pub tags: Vec<(String, String)>,
    /// Front cover: bytes and MIME type.
    pub picture: Option<(Vec<u8>, String)>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Info {
    /// Samples per channel.
    pub samples: u64,
    pub md5: [u8; 16],
    pub bytes: u64,
}

pub struct Writer {
    out: BufWriter<File>,
    rate: u32,
    channels: usize,
    bits: u32,
    pending: Vec<Vec<i64>>,
    md5: Md5,
    samples: u64,
    frames: u64,
    streaminfo_at: u64,
    seek_at: u64,
    seek_slots: u64,
    seek: Vec<(u64, u64, u16)>,
    audio_bytes: u64,
    min_frame: u32,
    max_frame: u32,
    scratch: Vec<i64>,
    sample_bytes: Vec<u8>,
}

fn block_header(out: &mut Vec<u8>, last: bool, ty: u8, len: usize) {
    out.push(if last { 0x80 | ty } else { ty });
    out.extend(&(len as u32).to_be_bytes()[1..]);
}

fn streaminfo(rate: u32, channels: usize, bits: u32, samples: u64, min_frame: u32, max_frame: u32, md5: &[u8; 16]) -> Vec<u8> {
    let mut w = BitWriter::new(Vec::new());
    let block = if samples > 0 && samples < BLOCK as u64 { samples } else { BLOCK as u64 };
    w.put(16, block);
    w.put(16, block);
    w.put(24, min_frame as u64);
    w.put(24, max_frame as u64);
    w.put(20, rate as u64);
    w.put(3, channels as u64 - 1);
    w.put(5, bits as u64 - 1);
    w.put(4, samples >> 32);
    w.put(32, samples & 0xFFFF_FFFF);
    let mut v = w.finish();
    v.extend(md5);
    v
}

fn picture_block(data: &[u8], mime: &str) -> Vec<u8> {
    let mut b = Vec::new();
    b.extend(3u32.to_be_bytes()); // front cover
    b.extend((mime.len() as u32).to_be_bytes());
    b.extend(mime.as_bytes());
    b.extend(0u32.to_be_bytes()); // description
    b.extend([0u8; 16]); // width, height, depth, colours: unknown
    b.extend((data.len() as u32).to_be_bytes());
    b.extend(data);
    b
}

impl Writer {
    /// Start a file. `expected` (samples per channel), when known, sizes the seek table.
    pub fn create(path: &Path, rate: u32, channels: usize, bits: u32, meta: &Meta, expected: Option<u64>) -> Result<Self> {
        ensure!((1..=8).contains(&channels), "FLAC files have 1 to 8 channels");
        ensure!(matches!(bits, 8 | 12 | 16 | 20 | 24), "unsupported bit depth {bits}");
        ensure!((1..=655_350).contains(&rate), "unsupported sample rate {rate}");
        let file = File::create(path).with_context(|| format!("can't create {}", path.display()))?;
        let mut head = b"fLaC".to_vec();
        block_header(&mut head, false, 0, 34);
        let streaminfo_at = head.len() as u64;
        head.extend(streaminfo(rate, channels, bits, 0, 0, 0, &[0; 16]));
        let seek_slots = match expected {
            Some(n) => n / (rate as u64 * SEEK_SECS) + 1,
            None => SEEK_SLOTS_UNKNOWN,
        };
        block_header(&mut head, false, 3, seek_slots as usize * 18);
        let seek_at = head.len() as u64;
        for _ in 0..seek_slots {
            head.extend(u64::MAX.to_be_bytes());
            head.extend([0u8; 10]);
        }
        let mut vc = Vec::new();
        let vendor = b"Hearth";
        vc.extend((vendor.len() as u32).to_le_bytes());
        vc.extend(vendor);
        vc.extend((meta.tags.len() as u32).to_le_bytes());
        for (k, v) in &meta.tags {
            let c = format!("{}={v}", k.to_uppercase());
            vc.extend((c.len() as u32).to_le_bytes());
            vc.extend(c.as_bytes());
        }
        block_header(&mut head, false, 4, vc.len());
        head.extend(vc);
        if let Some((data, mime)) = &meta.picture {
            let p = picture_block(data, mime);
            ensure!(p.len() < 1 << 24, "the picture is too big for a FLAC file");
            block_header(&mut head, false, 6, p.len());
            head.extend(p);
        }
        block_header(&mut head, true, 1, PADDING);
        head.extend(vec![0u8; PADDING]);
        let mut out = BufWriter::with_capacity(1 << 20, file);
        out.write_all(&head)?;
        Ok(Self {
            out,
            rate,
            channels,
            bits,
            pending: vec![Vec::with_capacity(BLOCK); channels],
            md5: Md5::new(),
            samples: 0,
            frames: 0,
            streaminfo_at,
            seek_at,
            seek_slots,
            seek: Vec::new(),
            audio_bytes: 0,
            min_frame: u32::MAX,
            max_frame: 0,
            scratch: Vec::new(),
            sample_bytes: Vec::new(),
        })
    }

    pub fn samples(&self) -> u64 {
        self.samples + self.pending[0].len() as u64
    }

    /// Interleaved samples at the file's bit depth.
    pub fn push(&mut self, interleaved: &[i32]) -> Result<()> {
        let bytes = self.bits.div_ceil(8) as usize;
        self.sample_bytes.clear();
        for s in interleaved {
            self.sample_bytes.extend(&s.to_le_bytes()[..bytes]);
        }
        self.md5.update(&self.sample_bytes);
        for frame in interleaved.chunks_exact(self.channels) {
            for (c, v) in frame.iter().enumerate() {
                self.pending[c].push(*v as i64);
            }
            if self.pending[0].len() == BLOCK {
                self.flush_block()?;
            }
        }
        Ok(())
    }

    /// Interleaved floats (−1..1), scaled to the file's bit depth.
    pub fn push_f32(&mut self, interleaved: &[f32]) -> Result<()> {
        let full = (1i64 << (self.bits - 1)) as f32;
        let v: Vec<i32> = interleaved.iter().map(|s| (s.clamp(-1.0, 1.0) * full).round().clamp(-full, full - 1.0) as i32).collect();
        self.push(&v)
    }

    fn flush_block(&mut self) -> Result<()> {
        let n = self.pending[0].len();
        if n == 0 {
            return Ok(());
        }
        if self.samples / (self.rate as u64 * SEEK_SECS) >= self.seek.len() as u64 {
            self.seek.push((self.samples, self.audio_bytes, n as u16));
        }
        let frame = encode_frame(Vec::new(), &self.pending, self.rate, self.bits, Number::Frame(self.frames, BLOCK), &mut self.scratch);
        self.out.write_all(&frame)?;
        self.audio_bytes += frame.len() as u64;
        self.min_frame = self.min_frame.min(frame.len() as u32);
        self.max_frame = self.max_frame.max(frame.len() as u32);
        self.samples += n as u64;
        self.frames += 1;
        for c in &mut self.pending {
            c.clear();
        }
        Ok(())
    }

    /// Write the last frame and fill in STREAMINFO and the seek table.
    pub fn finish(mut self) -> Result<Info> {
        self.flush_block()?;
        let md5 = self.md5.finish();
        let (min, max) = if self.frames == 0 { (0, 0) } else { (self.min_frame, self.max_frame) };
        let si = streaminfo(self.rate, self.channels, self.bits, self.samples, min, max, &md5);
        // the seek points that fit, evenly spread
        let slots = self.seek_slots as usize;
        let points: Vec<(u64, u64, u16)> = if self.seek.len() <= slots {
            self.seek.clone()
        } else {
            (0..slots).map(|i| self.seek[i * self.seek.len() / slots]).collect()
        };
        let mut table = Vec::with_capacity(slots * 18);
        for (s, o, n) in &points {
            table.extend(s.to_be_bytes());
            table.extend(o.to_be_bytes());
            table.extend(n.to_be_bytes());
        }
        for _ in points.len()..slots {
            table.extend(u64::MAX.to_be_bytes());
            table.extend([0u8; 10]);
        }
        let mut f = self.out.into_inner().map_err(|e| e.into_error())?;
        let bytes = f.stream_position()?;
        f.seek(SeekFrom::Start(self.streaminfo_at))?;
        f.write_all(&si)?;
        f.seek(SeekFrom::Start(self.seek_at))?;
        f.write_all(&table)?;
        f.sync_all()?;
        Ok(Info { samples: self.samples, md5, bytes })
    }
}

/// STREAMINFO of a FLAC file: (rate, channels, bits, samples, md5).
pub fn read_streaminfo(path: &Path) -> Result<(u32, usize, u32, u64, [u8; 16])> {
    use std::io::Read;
    let mut b = [0u8; 42];
    File::open(path)?.read_exact(&mut b)?;
    ensure!(&b[..4] == b"fLaC" && b[4] & 0x7F == 0, "not a FLAC file");
    let s = &b[8..42];
    let v = u64::from_be_bytes(s[10..18].try_into().unwrap());
    let rate = (v >> 44) as u32;
    let channels = ((v >> 41) & 7) as usize + 1;
    let bits = ((v >> 36) & 31) as u32 + 1;
    let samples = v & 0xF_FFFF_FFFF;
    Ok((rate, channels, bits, samples, s[18..34].try_into().unwrap()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(n: usize, channels: usize, bits: u32) -> Vec<i32> {
        let full = (1i64 << (bits - 1)) as f64 * 0.5;
        (0..n).flat_map(|i| (0..channels).map(move |c| ((i as f64 * (0.01 + c as f64 * 0.003)).sin() * full) as i32 + (i % 7) as i32 - 3)).collect()
    }

    fn decode_all(path: &Path) -> (u32, usize, Vec<f32>) {
        use symphonia::core::codecs::audio::AudioDecoderOptions;
        use symphonia::core::formats::probe::Hint;
        use symphonia::core::formats::FormatOptions;
        use symphonia::core::io::MediaSourceStream;
        use symphonia::core::meta::MetadataOptions;
        let mss = MediaSourceStream::new(Box::new(File::open(path).unwrap()), Default::default());
        let mut hint = Hint::new();
        hint.with_extension("flac");
        let mut format = symphonia::default::get_probe().probe(&hint, mss, FormatOptions::default(), MetadataOptions::default()).unwrap();
        let track = format.default_track(symphonia::core::formats::TrackType::Audio).unwrap().clone();
        let params = track.codec_params.as_ref().unwrap().audio().unwrap().clone();
        let mut dec = symphonia::default::get_codecs().make_audio_decoder(&params, &AudioDecoderOptions::default()).unwrap();
        let mut got = Vec::new();
        while let Ok(Some(p)) = format.next_packet() {
            let buf = dec.decode(&p).unwrap();
            let mut v = vec![0f32; buf.samples_interleaved()];
            buf.copy_to_slice_interleaved(&mut v);
            got.extend(v);
        }
        (params.sample_rate.unwrap(), params.channels.as_ref().unwrap().count(), got)
    }

    #[test]
    fn writes_a_file_symphonia_reads_back_exactly() {
        let dir = std::env::temp_dir().join(format!("hearth-flacfile-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for (bits, channels, rate, n, expected) in [(16, 2, 44_100, 44_100 * 25 + 123, true), (24, 2, 48_000, 10_000, false), (16, 1, 22_050, 1000, true)] {
            let path = dir.join(format!("t{bits}-{channels}.flac"));
            let src = tone(n, channels, bits);
            let meta = Meta { tags: vec![("title".into(), "Täst".into())], picture: Some((vec![1, 2, 3], "image/png".into())) };
            let mut w = Writer::create(&path, rate, channels, bits, &meta, expected.then_some(n as u64)).unwrap();
            for c in src.chunks(3333 * channels) {
                w.push(c).unwrap();
            }
            let info = w.finish().unwrap();
            assert_eq!(info.samples, n as u64);
            let (r, ch, b, samples, md5) = read_streaminfo(&path).unwrap();
            assert_eq!((r, ch, b, samples, md5), (rate, channels, bits, n as u64, info.md5));
            // MD5 of the source as FLAC defines it
            let mut m = Md5::new();
            for s in &src {
                m.update(&s.to_le_bytes()[..bits.div_ceil(8) as usize]);
            }
            assert_eq!(m.finish(), info.md5);
            let (dr, dch, got) = decode_all(&path);
            assert_eq!((dr, dch), (rate, channels));
            let scale = 1.0 / (1i64 << (bits - 1)) as f32;
            assert_eq!(got.len(), src.len());
            assert!(got.iter().zip(&src).all(|(a, b)| (a - *b as f32 * scale).abs() < scale * 0.5));
        }
    }
}
