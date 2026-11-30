//! An audio CD's table of contents and what is worked out from it (ripping plan, phase 4):
//!
//! - **The TOC** as `cd-info` (libcdio) prints it: each track's start (LSN), audio or data, the
//!   lead-out; CD-Text for the disc and its tracks.
//! - **The MusicBrainz disc ID** (SHA-1 of first, last, lead-out and 99 offsets, base64 with
//!   MusicBrainz's alphabet).
//! - **AccurateRip:** the disc IDs naming its database file, the CRCs (v1 and v2) of a track's
//!   audio, and the database file's entries.

use anyhow::{Result, bail};
use serde::Serialize;

/// Sectors before LSN 0 (the two-second pregap of track 1).
pub const PREGAP: u32 = 150;
pub const SAMPLES_PER_SECTOR: u32 = 588;
pub const BYTES_PER_SECTOR: u32 = 2352;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TocTrack {
    pub number: u32,
    /// Start (logical sector number; LSN 0 is 2 s into the disc).
    pub lsn: u32,
    pub audio: bool,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize)]
pub struct CdText {
    pub title: String,
    pub performer: String,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize)]
pub struct Toc {
    pub tracks: Vec<TocTrack>,
    pub leadout: u32,
    pub disc_text: Option<CdText>,
    /// CD-Text per track number.
    pub track_text: Vec<(u32, CdText)>,
}

impl Toc {
    pub fn audio(&self) -> impl Iterator<Item = &TocTrack> {
        self.tracks.iter().filter(|t| t.audio)
    }

    /// Sectors of a track (to the next track, or the lead-out; a data track after the audio
    /// ones starts 11400 sectors after the audio ends: the gap of an enhanced CD).
    pub fn sectors(&self, number: u32) -> Option<u32> {
        let i = self.tracks.iter().position(|t| t.number == number)?;
        let start = self.tracks[i].lsn;
        let end = match self.tracks.get(i + 1) {
            Some(n) if self.tracks[i].audio && !n.audio => n.lsn.saturating_sub(11_400),
            Some(n) => n.lsn,
            None => self.leadout,
        };
        Some(end.saturating_sub(start))
    }

    /// Where the audio ends (the lead-out, or before a trailing data track).
    pub fn audio_leadout(&self) -> u32 {
        match self.tracks.iter().find(|t| !t.audio && self.tracks.iter().any(|a| a.audio && a.number < t.number)) {
            Some(d) => d.lsn.saturating_sub(11_400),
            None => self.leadout,
        }
    }

    pub fn text_for(&self, number: u32) -> Option<&CdText> {
        self.track_text.iter().find(|(n, _)| *n == number).map(|(_, t)| t)
    }
}

/// `cd-info`'s output: the track list and CD-Text.
pub fn parse_cd_info(out: &str) -> Result<Toc> {
    let mut toc = Toc::default();
    let mut text_target: Option<Option<u32>> = None; // Some(None): disc, Some(Some(n)): track n
    let mut in_list = false;
    for line in out.lines() {
        let l = line.trim();
        if l.starts_with("CD-ROM Track List") {
            in_list = true;
            continue;
        }
        if in_list {
            if let Some((num, rest)) = l.split_once(':') {
                if let Ok(n) = num.trim().parse::<u32>() {
                    let f: Vec<&str> = rest.split_whitespace().collect();
                    // MSF  LSN  type …
                    if f.len() >= 3 {
                        let lsn: u32 = f[1].parse().unwrap_or(0);
                        if n == 170 || f[2].starts_with("leadout") {
                            toc.leadout = lsn;
                            in_list = false;
                        } else {
                            toc.tracks.push(TocTrack { number: n, lsn, audio: f[2] == "audio" });
                        }
                    }
                    continue;
                }
            }
            if !l.starts_with('#') && !l.is_empty() {
                in_list = false;
            }
        }
        if let Some(rest) = l.strip_prefix("CD-TEXT for ") {
            text_target = if rest.starts_with("Disc") { Some(None) } else { rest.trim_start_matches("Track").trim().trim_end_matches(':').trim().parse().ok().map(Some) };
            continue;
        }
        if let Some(target) = text_target {
            if let Some((k, v)) = l.split_once(':') {
                let (k, v) = (k.trim(), v.trim().to_string());
                if k != "TITLE" && k != "PERFORMER" {
                    continue;
                }
                let entry: &mut CdText = match target {
                    None => toc.disc_text.get_or_insert_with(Default::default),
                    Some(n) => {
                        if let Some(i) = toc.track_text.iter().position(|(x, _)| *x == n) {
                            &mut toc.track_text[i].1
                        } else {
                            toc.track_text.push((n, CdText::default()));
                            &mut toc.track_text.last_mut().unwrap().1
                        }
                    }
                };
                if k == "TITLE" {
                    entry.title = v;
                } else {
                    entry.performer = v;
                }
            } else if !l.is_empty() {
                text_target = None;
            }
        }
    }
    if toc.tracks.is_empty() || toc.leadout == 0 {
        bail!("no table of contents in cd-info's output");
    }
    if !toc.tracks.iter().any(|t| t.audio) {
        bail!("not an audio CD");
    }
    Ok(toc)
}

// ---------- MusicBrainz ----------

/// The MusicBrainz disc ID: over all tracks (data tracks too), offsets with the 150-sector pregap.
pub fn musicbrainz_id(toc: &Toc) -> String {
    let first = toc.tracks.first().map(|t| t.number).unwrap_or(1);
    let last = toc.tracks.last().map(|t| t.number).unwrap_or(1);
    let mut s = format!("{first:02X}{last:02X}{:08X}", toc.leadout + PREGAP);
    for i in 1..=99u32 {
        let off = toc.tracks.iter().find(|t| t.number == i).map(|t| t.lsn + PREGAP).unwrap_or(0);
        s.push_str(&format!("{off:08X}"));
    }
    let digest = ring::digest::digest(&ring::digest::SHA1_FOR_LEGACY_USE_ONLY, s.as_bytes());
    hearth_core::b64::encode(digest.as_ref()).replace('+', ".").replace('/', "_").replace('=', "-")
}

/// The TOC as MusicBrainz's `toc` parameter (first, last, lead-out, offsets).
pub fn musicbrainz_toc(toc: &Toc) -> String {
    let mut v = vec![toc.tracks.first().map(|t| t.number).unwrap_or(1), toc.tracks.last().map(|t| t.number).unwrap_or(1), toc.leadout + PREGAP];
    v.extend(toc.tracks.iter().map(|t| t.lsn + PREGAP));
    v.iter().map(|x| x.to_string()).collect::<Vec<_>>().join("+")
}

// ---------- AccurateRip ----------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct ArIds {
    pub tracks: u32,
    pub id1: u32,
    pub id2: u32,
    pub cddb: u32,
}

fn digit_sum(mut n: u32) -> u32 {
    let mut s = 0;
    while n > 0 {
        s += n % 10;
        n /= 10;
    }
    s
}

/// AccurateRip's disc IDs (audio tracks only; an enhanced CD's audio ends before its data).
pub fn accuraterip_ids(toc: &Toc) -> ArIds {
    let audio: Vec<&TocTrack> = toc.audio().collect();
    let leadout = toc.audio_leadout();
    let mut id1 = 0u32;
    let mut id2 = 0u32;
    for (i, t) in audio.iter().enumerate() {
        id1 = id1.wrapping_add(t.lsn);
        id2 = id2.wrapping_add(t.lsn.max(1).wrapping_mul(i as u32 + 1));
    }
    id1 = id1.wrapping_add(leadout);
    id2 = id2.wrapping_add(leadout.wrapping_mul(audio.len() as u32 + 1));
    // the CDDB id over all tracks, as the disc's TOC has them
    let n: u32 = toc.tracks.iter().map(|t| digit_sum((t.lsn + PREGAP) / 75)).sum();
    let first = toc.tracks.first().map(|t| t.lsn + PREGAP).unwrap_or(PREGAP);
    let secs = (toc.leadout + PREGAP) / 75 - first / 75;
    let cddb = ((n % 255) << 24) | (secs << 8) | toc.tracks.len() as u32;
    ArIds { tracks: audio.len() as u32, id1, id2, cddb }
}

/// Where AccurateRip keeps a disc's results (under `base`).
pub fn accuraterip_url(base: &str, ids: &ArIds) -> String {
    format!(
        "{}/accuraterip/{:x}/{:x}/{:x}/dBAR-{:03}-{:08x}-{:08x}-{:08x}.bin",
        base.trim_end_matches('/'),
        ids.id1 & 0xF,
        (ids.id1 >> 4) & 0xF,
        (ids.id1 >> 8) & 0xF,
        ids.tracks,
        ids.id1,
        ids.id2,
        ids.cddb
    )
}

/// One pressing's results in the database: per track (confidence, CRC).
#[derive(Debug, Clone, PartialEq)]
pub struct ArEntry {
    pub tracks: Vec<(u8, u32)>,
}

/// The database file: entries for this disc (those with other IDs are dropped).
pub fn parse_accuraterip(data: &[u8], ids: &ArIds) -> Vec<ArEntry> {
    let mut out = Vec::new();
    let mut at = 0;
    let u32le = |b: &[u8]| u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
    while at + 13 <= data.len() {
        let n = data[at] as usize;
        let (id1, id2, cddb) = (u32le(&data[at + 1..]), u32le(&data[at + 5..]), u32le(&data[at + 9..]));
        at += 13;
        if at + n * 9 > data.len() {
            break;
        }
        let tracks: Vec<(u8, u32)> = (0..n).map(|i| (data[at + i * 9], u32le(&data[at + i * 9 + 1..]))).collect();
        at += n * 9;
        if n as u32 == ids.tracks && id1 == ids.id1 && id2 == ids.id2 && cddb == ids.cddb {
            out.push(ArEntry { tracks });
        }
    }
    out
}

/// AccurateRip CRCs (v1, v2) of a track's audio (16-bit stereo frames as little-endian u32:
/// left in the low half). The first track leaves out its first five sectors less one sample,
/// the last track its last five sectors.
#[derive(Debug, Clone, Default)]
pub struct ArCrc {
    pub first: bool,
    pub last: bool,
    pub frames: u64,
    pos: u64,
    v1: u32,
    v2: u32,
}

impl ArCrc {
    pub fn new(first: bool, last: bool, frames: u64) -> Self {
        Self { first, last, frames, ..Default::default() }
    }

    /// Interleaved 16-bit stereo samples, in order.
    pub fn feed(&mut self, samples: &[i32]) {
        let start = if self.first { 5 * SAMPLES_PER_SECTOR as u64 - 1 } else { 0 };
        let end = if self.last { self.frames.saturating_sub(5 * SAMPLES_PER_SECTOR as u64) } else { self.frames };
        for f in samples.chunks_exact(2) {
            let word = (f[0] as u16 as u32) | ((f[1] as u16 as u32) << 16);
            if self.pos >= start && self.pos < end {
                let mult = self.pos + 1;
                let p = word as u64 * mult;
                self.v1 = self.v1.wrapping_add((p & 0xFFFF_FFFF) as u32);
                self.v2 = self.v2.wrapping_add((p & 0xFFFF_FFFF) as u32).wrapping_add((p >> 32) as u32);
            }
            self.pos += 1;
        }
    }

    pub fn result(&self) -> (u32, u32) {
        (self.v1, self.v2)
    }
}

/// A track's result against the database: the highest confidence of a pressing whose CRC (v1
/// or v2) matches; `None` when no pressing matches.
pub fn ar_confidence(entries: &[ArEntry], index: usize, crc: (u32, u32)) -> Option<u8> {
    entries.iter().filter_map(|e| e.tracks.get(index)).filter(|(_, c)| *c == crc.0 || *c == crc.1).map(|(n, _)| *n).max()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The native reader (Windows) writes the TOC the way cd-info does; it parses the same.
    #[test]
    fn native_reader_toc() {
        use hearth_core::platform::cdread::{TocEntry, cd_info_text};
        let t = [TocEntry { number: 1, lsn: 0, audio: true }, TocEntry { number: 2, lsn: 16737, audio: true }, TocEntry { number: 3, lsn: 224850, audio: false }];
        let toc = parse_cd_info(&cd_info_text(&t, 285012)).unwrap();
        assert_eq!(toc.tracks, vec![TocTrack { number: 1, lsn: 0, audio: true }, TocTrack { number: 2, lsn: 16737, audio: true }, TocTrack { number: 3, lsn: 224850, audio: false }]);
        assert_eq!(toc.leadout, 285012);
        assert_eq!(toc.sectors(2), Some(224850 - 11_400 - 16737), "the last audio track before the data session");
    }

    fn toc(offsets_with_pregap: &[u32], leadout_with_pregap: u32) -> Toc {
        Toc {
            tracks: offsets_with_pregap.iter().enumerate().map(|(i, o)| TocTrack { number: i as u32 + 1, lsn: o - PREGAP, audio: true }).collect(),
            leadout: leadout_with_pregap - PREGAP,
            ..Default::default()
        }
    }

    /// The example from MusicBrainz's documentation of the disc ID.
    #[test]
    fn musicbrainz_disc_id() {
        let t = toc(&[150, 15363, 32314, 46592, 63414, 80489], 95462);
        assert_eq!(musicbrainz_id(&t), "49HHV7Eb8UKF3aQiNmu1GR8vKTY-");
        assert_eq!(musicbrainz_toc(&t), "1+6+95462+150+15363+32314+46592+63414+80489");
    }

    #[test]
    fn cd_info_output() {
        let out = "cd-info version 2.1.0\nCD-ROM Track List (1 - 3)\n  #: MSF       LSN    Type   Green? Copy? Channels Premphasis?\n  1: 00:02:00  000000 audio  false  no    2        no\n  2: 03:45:12  016737 audio  false  no    2        no\n  3: 50:00:00  224850 data   false  no\n170: 63:22:12  285012 leadout (636 MB raw, 636 MB formatted)\nMedia Catalog Number (MCN): none\nCD-TEXT for Disc:\n\tTITLE: An Album\n\tPERFORMER: A Band\nCD-TEXT for Track  1:\n\tTITLE: First\n\tPERFORMER: A Band\nCD-TEXT for Track  2:\n\tTITLE: Second\n";
        let t = parse_cd_info(out).unwrap();
        assert_eq!(t.tracks.len(), 3);
        assert_eq!((t.tracks[1].lsn, t.tracks[2].audio, t.leadout), (16737, false, 285012));
        assert_eq!(t.disc_text.as_ref().unwrap().title, "An Album");
        assert_eq!(t.text_for(2).unwrap().title, "Second");
        // the audio ends 11400 sectors before the data track
        assert_eq!(t.audio_leadout(), 224850 - 11400);
        assert_eq!(t.sectors(2), Some(224850 - 11400 - 16737));
        assert!(parse_cd_info("no disc").is_err());
    }

    #[test]
    fn accuraterip_ids_and_file() {
        let t = toc(&[150, 15363, 32314], 46592);
        let ids = accuraterip_ids(&t);
        assert_eq!(ids.tracks, 3);
        assert_eq!(ids.id1, 0 + 15213 + 32164 + 46442);
        assert_eq!(ids.id2, 1 + 15213 * 2 + 32164 * 3 + 46442 * 4);
        // CDDB: digit sums of 2, 204, 430 s; 619 s long; 3 tracks
        assert_eq!(ids.cddb, (((2 + 6 + 7) % 255) << 24) | ((621 - 2) << 8) | 3);
        assert!(accuraterip_url("http://x", &ids).ends_with(&format!("/dBAR-003-{:08x}-{:08x}-{:08x}.bin", ids.id1, ids.id2, ids.cddb)));
        // two pressings, one of another disc
        let mut f = Vec::new();
        for (id1, conf) in [(ids.id1, 7u8), (ids.id1 + 1, 9u8)] {
            f.push(3u8);
            f.extend(id1.to_le_bytes());
            f.extend(ids.id2.to_le_bytes());
            f.extend(ids.cddb.to_le_bytes());
            for k in 0..3u32 {
                f.push(conf);
                f.extend((0xAB00 + k).to_le_bytes());
                f.extend(0u32.to_le_bytes());
            }
        }
        let e = parse_accuraterip(&f, &ids);
        assert_eq!(e.len(), 1);
        assert_eq!(ar_confidence(&e, 1, (0xAB01, 0)), Some(7));
        assert_eq!(ar_confidence(&e, 1, (5, 0xAB01)), Some(7));
        assert_eq!(ar_confidence(&e, 1, (5, 6)), None);
    }

    #[test]
    fn accuraterip_crc_skips_the_edges() {
        // one sector of a middle track: every frame counts, v1 = Σ word·(i+1)
        let s: Vec<i32> = (0..588).flat_map(|i| [i as i32, -(i as i32)]).collect();
        let mut c = ArCrc::new(false, false, 588);
        c.feed(&s[..300]);
        c.feed(&s[300..]);
        let want: u32 = (0..588u64).fold(0u32, |a, i| a.wrapping_add((((i as u16 as u32) | (((-(i as i32)) as u16 as u32) << 16)) as u64 * (i + 1)) as u32));
        assert_eq!(c.result().0, want);
        // a single-track disc of 10 sectors: only frames 2939 .. 5880-2940 count
        let n = 5880u64;
        let ones: Vec<i32> = (0..n).flat_map(|_| [1, 0]).collect();
        let mut c = ArCrc::new(true, true, n);
        c.feed(&ones);
        let want: u32 = (2939..2940).map(|i| (i + 1) as u32).sum();
        assert_eq!(c.result().0, want);
    }
}
