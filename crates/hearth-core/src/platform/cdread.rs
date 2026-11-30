//! Reading audio CDs sector by sector, for systems without libcdio's programs (Windows'
//! native reader): the drive's read offset, re-reads until two reads agree, and the table of
//! contents written the way `cd-info` prints it (so the server parses one format).
//!
//! The system part is a [`SectorSource`]: read raw 2352-byte audio sectors, and read somewhere
//! far away to empty the drive's cache.

use std::io::Read;

use anyhow::Result;

/// Bytes in one audio sector (588 stereo 16-bit samples).
pub const SECTOR: usize = 2352;
/// Sectors per read.
pub const BLOCK: u32 = 16;
/// How often a block that doesn't agree is read again.
pub const MAX_TRIES: u32 = 8;

/// A drive's audio sectors.
pub trait SectorSource: Send {
    /// `count` raw sectors from `lba` (2352 bytes each).
    fn read(&mut self, lba: u32, count: u32) -> std::io::Result<Vec<u8>>;
    /// Read somewhere far from `lba`, so the next read of `lba` comes from the disc again.
    fn bust_cache(&mut self, lba: u32);
}

/// One track of the TOC: start sector (LSN), audio or data.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TocEntry {
    pub number: u32,
    pub lsn: u32,
    pub audio: bool,
}

/// The TOC as `cd-info` prints it (the lines the server's parser reads: the track list with
/// MSF, LSN and type, and the lead-out as track 170).
pub fn cd_info_text(tracks: &[TocEntry], leadout_lsn: u32) -> String {
    let msf = |lsn: u32| {
        let f = lsn + 150;
        format!("{:02}:{:02}:{:02}", f / (75 * 60), (f / 75) % 60, f % 75)
    };
    let first = tracks.first().map(|t| t.number).unwrap_or(1);
    let last = tracks.last().map(|t| t.number).unwrap_or(1);
    let mut s = format!("CD-ROM Track List ({first} - {last})\n  #: MSF       LSN    Type   Green? Copy? Channels Premphasis?\n");
    for t in tracks {
        if t.audio {
            s += &format!("{:>3}: {}  {:06} audio  false  no    2        no\n", t.number, msf(t.lsn), t.lsn);
        } else {
            s += &format!("{:>3}: {}  {:06} data   false  no\n", t.number, msf(t.lsn), t.lsn);
        }
    }
    s += &format!("170: {}  {:06} leadout\n", msf(leadout_lsn), leadout_lsn);
    s
}

/// Reads one track: sectors `[start, end)` shifted by the drive's read offset (in samples;
/// what lies outside the disc is silence), as raw PCM.
pub struct TrackReader<S: SectorSource> {
    src: S,
    secure: bool,
    /// The first and last (exclusive) byte of the track on the disc, offset applied.
    pos: i64,
    end: i64,
    /// The disc's readable bytes (up to the lead-out).
    disc_end: i64,
    buf: Vec<u8>,
    at: usize,
    problems: u32,
}

impl<S: SectorSource> TrackReader<S> {
    pub fn new(src: S, start: u32, end: u32, leadout: u32, offset: i32, secure: bool) -> Self {
        let shift = offset as i64 * 4;
        Self { src, secure, pos: start as i64 * SECTOR as i64 + shift, end: end as i64 * SECTOR as i64 + shift, disc_end: leadout as i64 * SECTOR as i64, buf: Vec::new(), at: 0, problems: 0 }
    }

    pub fn problems(&self) -> u32 {
        self.problems
    }

    /// A block of whole sectors from `lba`, read until two reads agree (secure), or once.
    fn block(&mut self, lba: u32, count: u32) -> std::io::Result<Vec<u8>> {
        let first = self.src.read(lba, count)?;
        if !self.secure {
            return Ok(first);
        }
        let mut seen = vec![first];
        for _ in 0..MAX_TRIES {
            self.src.bust_cache(lba);
            let again = self.src.read(lba, count)?;
            if seen.iter().any(|s| *s == again) {
                if seen.len() > 1 {
                    // it settled, but only after re-reads
                    self.problems += 1;
                }
                return Ok(again);
            }
            seen.push(again);
        }
        // never settled: the last read, marked for review
        self.problems += 1;
        Ok(seen.pop().unwrap_or_default())
    }

    /// The next piece of the track (empty at the end).
    fn fill(&mut self) -> std::io::Result<()> {
        self.buf.clear();
        self.at = 0;
        if self.pos >= self.end {
            return Ok(());
        }
        let want_end = (self.pos + BLOCK as i64 * SECTOR as i64).min(self.end);
        // bytes before the disc's start or after its end are silence
        let lo = self.pos.max(0);
        let hi = want_end.min(self.disc_end);
        let mut out = vec![0u8; (want_end - self.pos) as usize];
        if hi > lo {
            let first = (lo / SECTOR as i64) as u32;
            let last = ((hi + SECTOR as i64 - 1) / SECTOR as i64) as u32;
            let data = self.block(first, last - first)?;
            let skip = (lo - first as i64 * SECTOR as i64) as usize;
            let n = ((hi - lo) as usize).min(data.len().saturating_sub(skip));
            let dst = (lo - self.pos) as usize;
            out[dst..dst + n].copy_from_slice(&data[skip..skip + n]);
        }
        self.pos = want_end;
        self.buf = out;
        Ok(())
    }
}

impl<S: SectorSource> Read for TrackReader<S> {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        if self.at >= self.buf.len() {
            self.fill()?;
            if self.buf.is_empty() {
                return Ok(0);
            }
        }
        let n = out.len().min(self.buf.len() - self.at);
        out[..n].copy_from_slice(&self.buf[self.at..self.at + n]);
        self.at += n;
        Ok(n)
    }
}

/// Read a whole track into memory (tests).
pub fn read_all<S: SectorSource>(mut r: TrackReader<S>) -> Result<(Vec<u8>, u32)> {
    let mut v = Vec::new();
    r.read_to_end(&mut v)?;
    Ok((v, r.problems()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A recorded disc: sector n holds bytes derived from n; some sectors read wrong a few
    /// times first (`flaky`: lba → wrong reads left), one never reads the same (`bad`).
    struct Disc {
        sectors: u32,
        flaky: std::collections::HashMap<u32, u32>,
        bad: Option<u32>,
        reads: u32,
        noise: u8,
    }

    fn byte(lba: u32, i: usize) -> u8 {
        (lba as usize * 7 + i) as u8
    }

    impl SectorSource for Disc {
        fn read(&mut self, lba: u32, count: u32) -> std::io::Result<Vec<u8>> {
            self.reads += 1;
            let mut v = Vec::new();
            for s in lba..lba + count {
                assert!(s < self.sectors, "read past the disc");
                let mut sec: Vec<u8> = (0..SECTOR).map(|i| byte(s, i)).collect();
                if let Some(left) = self.flaky.get_mut(&s) {
                    if *left > 0 {
                        // a bad read differs from the next one (as scratches read)
                        sec[100] ^= *left as u8;
                        *left -= 1;
                    }
                }
                if self.bad == Some(s) {
                    self.noise = self.noise.wrapping_add(1);
                    sec[5] = self.noise;
                }
                v.extend(sec);
            }
            Ok(v)
        }
        fn bust_cache(&mut self, _lba: u32) {}
    }

    fn disc() -> Disc {
        Disc { sectors: 100, flaky: Default::default(), bad: None, reads: 0, noise: 0 }
    }

    #[test]
    fn plain_read_and_offsets() {
        let (pcm, p) = read_all(TrackReader::new(disc(), 10, 40, 100, 0, false)).unwrap();
        assert_eq!((pcm.len(), p), (30 * SECTOR, 0));
        assert_eq!(pcm[0], byte(10, 0));
        assert_eq!(pcm[SECTOR * 29 + 5], byte(39, 5));
        // a positive offset reads later samples: 6 samples = 24 bytes
        let (pcm, _) = read_all(TrackReader::new(disc(), 10, 40, 100, 6, false)).unwrap();
        assert_eq!(pcm.len(), 30 * SECTOR);
        assert_eq!(pcm[0], byte(10, 24));
        assert_eq!(pcm[SECTOR - 24], byte(11, 0));
        // before the disc's start and after its end: silence
        let (pcm, _) = read_all(TrackReader::new(disc(), 0, 2, 100, -3, false)).unwrap();
        assert_eq!(&pcm[..12], &[0; 12]);
        assert_eq!(pcm[12], byte(0, 0));
        let (pcm, _) = read_all(TrackReader::new(disc(), 98, 100, 100, 5, false)).unwrap();
        assert_eq!(pcm.len(), 2 * SECTOR);
        assert_eq!(&pcm[2 * SECTOR - 20..], &[0; 20]);
    }

    #[test]
    fn secure_reads_until_two_agree() {
        let mut d = disc();
        d.flaky.insert(20, 2);
        let (pcm, p) = read_all(TrackReader::new(d, 16, 32, 100, 0, true)).unwrap();
        assert_eq!(pcm[4 * SECTOR + 100], byte(20, 100), "the agreeing read is kept");
        assert_eq!(p, 1, "a block that needed re-reads is a problem");
        let (_, p) = read_all(TrackReader::new(disc(), 16, 32, 100, 0, true)).unwrap();
        assert_eq!(p, 0, "a clean disc has none");
        let mut d = disc();
        d.bad = Some(50);
        let (pcm, p) = read_all(TrackReader::new(d, 48, 52, 100, 0, true)).unwrap();
        assert_eq!((pcm.len(), p), (4 * SECTOR, 1), "never settles: kept, marked for review");
    }

    #[test]
    fn toc_text_parses_as_cd_info() {
        let t = [TocEntry { number: 1, lsn: 0, audio: true }, TocEntry { number: 2, lsn: 16737, audio: true }, TocEntry { number: 3, lsn: 224850, audio: false }];
        let s = cd_info_text(&t, 285012);
        assert!(s.contains("  1: 00:02:00  000000 audio"), "{s}");
        assert!(s.contains("  2: 03:45:12  016737 audio"), "{s}");
        assert!(s.contains("  3: 50:00:00  224850 data"), "{s}");
        assert!(s.contains("170: 63:22:12  285012 leadout"), "{s}");
    }
}
