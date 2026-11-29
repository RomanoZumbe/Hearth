//! Filters made with other tools.
//!
//! - **Parametric EQ as text:** Equalizer APO's `Filter N: ON PK Fc … Hz Gain … dB Q …` lines
//!   and `Preamp`, which REW's filter export and AutoEQ's `ParametricEQ.txt` also use, with
//!   `Channel:` lines for left/right.
//! - **Impulse responses:** a WAV (16/24/32-bit integer or 32-bit float; mono or stereo), a zip
//!   with one WAV per sample rate (the 48 kHz one is taken, else the closest), or a zip with a
//!   convolver `.cfg` matrix and the files it names (straight left→left / right→right only).

use crate::peq::{Band, Kind};

/// Parsed parametric EQ.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ParametricEq {
    pub preamp_db: f64,
    pub bands: Vec<Band>,
    /// Lines that weren't understood (shown, not fatal).
    pub skipped: Vec<String>,
}

/// Parse Equalizer APO / REW / AutoEQ text.
pub fn parse_eq_text(text: &str) -> Result<ParametricEq, String> {
    let mut out = ParametricEq::default();
    let mut channel = "both".to_string();
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') || line.starts_with("//") {
            continue;
        }
        let lower = line.to_ascii_lowercase();
        if let Some(rest) = lower.strip_prefix("channel:") {
            let c = rest.trim();
            channel = match c {
                "l" | "left" | "1" => "left".into(),
                "r" | "right" | "2" => "right".into(),
                "all" | "l r" | "lr" | "l,r" | "" => "both".into(),
                _ => {
                    out.skipped.push(line.to_string());
                    "both".into()
                }
            };
            continue;
        }
        if let Some(rest) = lower.strip_prefix("preamp:") {
            if let Some(v) = number_before(rest, "db").or_else(|| rest.split_whitespace().next().and_then(|t| t.parse().ok())) {
                out.preamp_db = v;
            }
            continue;
        }
        if !lower.starts_with("filter") {
            out.skipped.push(line.to_string());
            continue;
        }
        // "Filter 1: ON PK Fc 63 Hz Gain -5.0 dB Q 4.00"
        let after = lower.splitn(2, ':').nth(1).unwrap_or("").trim().to_string();
        let tokens: Vec<&str> = after.split_whitespace().collect();
        if tokens.first() != Some(&"on") {
            continue; // OFF filters are left out
        }
        let ty = tokens.get(1).copied().unwrap_or("");
        let fc = value_after(&tokens, "fc");
        let gain = value_after(&tokens, "gain").unwrap_or(0.0);
        let q = value_after(&tokens, "q");
        let kind = match ty {
            "pk" | "peq" | "modal" => Kind::Peak,
            "ls" | "lsc" | "lsq" => Kind::LowShelf,
            "hs" | "hsc" | "hsq" => Kind::HighShelf,
            "lp" | "lpq" => Kind::LowPass,
            "hp" | "hpq" => Kind::HighPass,
            _ => {
                out.skipped.push(line.to_string());
                continue;
            }
        };
        let Some(freq) = fc.filter(|f| *f > 0.0 && *f < 24_000.0) else {
            out.skipped.push(line.to_string());
            continue;
        };
        let q = q.filter(|q| *q > 0.0).unwrap_or(if kind == Kind::Peak { 1.0 } else { 0.707 });
        out.bands.push(Band { kind, freq, gain_db: gain.clamp(-30.0, 15.0), q: q.clamp(0.1, 30.0), channel: channel.clone() });
    }
    if out.bands.is_empty() {
        return Err("no filters found (lines like \"Filter 1: ON PK Fc 63 Hz Gain -5 dB Q 4\")".into());
    }
    Ok(out)
}

fn value_after(tokens: &[&str], key: &str) -> Option<f64> {
    let i = tokens.iter().position(|t| *t == key)?;
    tokens.get(i + 1)?.trim_end_matches("hz").trim_end_matches("db").parse().ok()
}

fn number_before(s: &str, unit: &str) -> Option<f64> {
    let i = s.find(unit)?;
    s[..i].trim().split_whitespace().last()?.parse().ok()
}

// ---------- WAV ----------

/// Audio from a WAV file: per channel, at its rate.
#[derive(Debug, Clone, PartialEq)]
pub struct Wav {
    pub rate: u32,
    pub channels: Vec<Vec<f32>>,
}

pub fn read_wav(b: &[u8]) -> Result<Wav, String> {
    if b.len() < 12 || &b[0..4] != b"RIFF" || &b[8..12] != b"WAVE" {
        return Err("not a WAV file".into());
    }
    let (mut fmt, mut data): (Option<(u16, u16, u32, u16)>, Option<&[u8]>) = (None, None);
    let mut i = 12;
    while i + 8 <= b.len() {
        let id = &b[i..i + 4];
        let len = u32::from_le_bytes([b[i + 4], b[i + 5], b[i + 6], b[i + 7]]) as usize;
        let body = &b[i + 8..(i + 8 + len).min(b.len())];
        if id == b"fmt " && body.len() >= 16 {
            let mut tag = u16::from_le_bytes([body[0], body[1]]);
            if tag == 0xFFFE && body.len() >= 26 {
                tag = u16::from_le_bytes([body[24], body[25]]); // WAVE_FORMAT_EXTENSIBLE
            }
            fmt = Some((tag, u16::from_le_bytes([body[2], body[3]]), u32::from_le_bytes([body[4], body[5], body[6], body[7]]), u16::from_le_bytes([body[14], body[15]])));
        } else if id == b"data" {
            data = Some(body);
        }
        i += 8 + len + (len & 1);
    }
    let (tag, ch, rate, bits) = fmt.ok_or("the WAV has no format")?;
    let data = data.ok_or("the WAV has no data")?;
    if ch == 0 || ch > 8 {
        return Err("unsupported channel count".into());
    }
    let step = (bits / 8) as usize;
    let frames = data.len() / (step * ch as usize);
    let mut chans = vec![Vec::with_capacity(frames); ch as usize];
    for f in 0..frames {
        for c in 0..ch as usize {
            let o = (f * ch as usize + c) * step;
            let s = &data[o..o + step];
            let v = match (tag, bits) {
                (1, 16) => i16::from_le_bytes([s[0], s[1]]) as f32 / 32768.0,
                (1, 24) => (i32::from_le_bytes([0, s[0], s[1], s[2]]) >> 8) as f32 / 8_388_608.0,
                (1, 32) => i32::from_le_bytes([s[0], s[1], s[2], s[3]]) as f32 / 2_147_483_648.0,
                (3, 32) => f32::from_le_bytes([s[0], s[1], s[2], s[3]]),
                _ => return Err(format!("unsupported WAV sample format ({bits}-bit, format {tag})")),
            };
            chans[c].push(v);
        }
    }
    Ok(Wav { rate, channels: chans })
}

/// A 32-bit float WAV (what Hearth's correction accepts as a FIR upload).
pub fn write_wav_f32(rate: u32, channels: &[Vec<f32>]) -> Vec<u8> {
    let ch = channels.len().max(1);
    let frames = channels.iter().map(|c| c.len()).max().unwrap_or(0);
    let data_len = (frames * ch * 4) as u32;
    let mut w = Vec::with_capacity(44 + data_len as usize);
    w.extend(b"RIFF");
    w.extend((36 + data_len).to_le_bytes());
    w.extend(b"WAVEfmt ");
    w.extend(16u32.to_le_bytes());
    w.extend(3u16.to_le_bytes());
    w.extend((ch as u16).to_le_bytes());
    w.extend(rate.to_le_bytes());
    w.extend((rate * ch as u32 * 4).to_le_bytes());
    w.extend(((ch * 4) as u16).to_le_bytes());
    w.extend(32u16.to_le_bytes());
    w.extend(b"data");
    w.extend(data_len.to_le_bytes());
    for f in 0..frames {
        for c in channels {
            w.extend(c.get(f).copied().unwrap_or(0.0).to_le_bytes());
        }
    }
    w
}

// ---------- zip ----------

/// The files of a zip (stored or deflated), by name.
pub fn read_zip(b: &[u8]) -> Result<Vec<(String, Vec<u8>)>, String> {
    // the end of central directory record
    let eocd = (0..b.len().saturating_sub(21)).rev().find(|&i| b[i..].starts_with(&[0x50, 0x4b, 0x05, 0x06])).ok_or("not a zip file")?;
    let rd16 = |o: usize| u16::from_le_bytes([b[o], b[o + 1]]) as usize;
    let rd32 = |o: usize| u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]]) as usize;
    let count = rd16(eocd + 10);
    let mut p = rd32(eocd + 16);
    let mut out = Vec::new();
    for _ in 0..count.min(200) {
        if p + 46 > b.len() || rd32(p) != 0x0201_4b50 {
            return Err("broken zip directory".into());
        }
        let method = rd16(p + 10);
        let csize = rd32(p + 20);
        let usize_ = rd32(p + 24);
        let (nlen, xlen, clen) = (rd16(p + 28), rd16(p + 30), rd16(p + 32));
        let local = rd32(p + 42);
        let name = String::from_utf8_lossy(&b[p + 46..p + 46 + nlen]).to_string();
        p += 46 + nlen + xlen + clen;
        if name.ends_with('/') || name.contains("__MACOSX") {
            continue;
        }
        if usize_ > 64 << 20 {
            return Err(format!("{name} is too big"));
        }
        if local + 30 > b.len() {
            return Err("broken zip entry".into());
        }
        let start = local + 30 + rd16(local + 26) + rd16(local + 28);
        let raw = b.get(start..start + csize).ok_or("broken zip entry")?;
        let data = match method {
            0 => raw.to_vec(),
            8 => miniz_oxide::inflate::decompress_to_vec_with_limit(raw, 64 << 20).map_err(|_| format!("{name} can't be unpacked"))?,
            m => return Err(format!("{name}: unsupported zip method {m}")),
        };
        out.push((name, data));
    }
    Ok(out)
}

// ---------- impulse responses from a file ----------

/// A filter ready for Hearth: a name and a WAV (mono or stereo).
#[derive(Debug, Clone, PartialEq)]
pub struct Fir {
    pub name: String,
    pub rate: u32,
    pub channels: usize,
    pub wav: Vec<u8>,
    /// What was taken from a set (shown).
    pub note: String,
}

fn base(name: &str) -> &str {
    name.rsplit('/').next().unwrap_or(name)
}

/// A WAV, a zip of WAVs (one per rate) or a zip with a `.cfg` matrix.
pub fn fir_from_upload(name: &str, bytes: &[u8]) -> Result<Fir, String> {
    let lower = name.to_ascii_lowercase();
    if lower.ends_with(".wav") || lower.ends_with(".wave") {
        let w = read_wav(bytes)?;
        if w.channels.len() > 2 {
            return Err("more than two channels: use a .cfg matrix".into());
        }
        return Ok(Fir { name: base(name).to_string(), rate: w.rate, channels: w.channels.len(), wav: bytes.to_vec(), note: String::new() });
    }
    if !lower.ends_with(".zip") {
        return Err("upload a WAV, or a zip of WAVs (one per sample rate) or with a .cfg".into());
    }
    let files = read_zip(bytes)?;
    if let Some((cfg_name, cfg)) = files.iter().find(|(n, _)| n.to_ascii_lowercase().ends_with(".cfg")) {
        return from_cfg(cfg_name, &String::from_utf8_lossy(cfg), &files);
    }
    // one WAV per rate: 48 kHz, else the closest
    let mut wavs: Vec<(String, Wav, Vec<u8>)> =
        files.iter().filter(|(n, _)| n.to_ascii_lowercase().ends_with(".wav")).filter_map(|(n, d)| read_wav(d).ok().map(|w| (n.clone(), w, d.clone()))).collect();
    if wavs.is_empty() {
        return Err("the zip holds no WAV files".into());
    }
    wavs.sort_by_key(|(_, w, _)| (w.rate as i64 - 48_000).abs());
    let (n, w, d) = wavs.remove(0);
    if w.channels.len() > 2 {
        return Err(format!("{n}: more than two channels"));
    }
    Ok(Fir { name: base(&n).to_string(), rate: w.rate, channels: w.channels.len(), wav: d, note: format!("took {} ({} Hz) of {} rates", base(&n), w.rate, wavs.len() + 1) })
}

/// A convolver `.cfg`: line 1 "rate inputs outputs 0", line 2 the output delays, then per
/// filter: file name, channel in the file, input weights (`0.0 1.0`: input 1 at gain 1.0 …),
/// output weights. Straight matrices (input N → output N only, N ≤ 2) become a filter here.
fn from_cfg(cfg_name: &str, text: &str, files: &[(String, Vec<u8>)]) -> Result<Fir, String> {
    let lines: Vec<&str> = text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')).collect();
    let head: Vec<f64> = lines.first().ok_or("empty .cfg")?.split_whitespace().filter_map(|t| t.parse().ok()).collect();
    if head.len() < 3 {
        return Err(".cfg: the first line should be \"rate inputs outputs …\"".into());
    }
    let (rate, ins, outs) = (head[0] as u32, head[1] as usize, head[2] as usize);
    if ins == 0 || ins > 2 || outs != ins {
        return Err(format!(".cfg: {ins} inputs to {outs} outputs; only mono or stereo, straight through, can be used"));
    }
    let mut chans: Vec<Option<Vec<f32>>> = vec![None; outs];
    let mut rest = &lines[2.min(lines.len())..];
    while rest.len() >= 4 {
        let (file, idx, inw, outw) = (rest[0], rest[1], rest[2], rest[3]);
        rest = &rest[4..];
        let fidx: usize = idx.split_whitespace().next().and_then(|t| t.parse().ok()).unwrap_or(0);
        let pairs = |s: &str| -> Vec<(usize, f64)> {
            s.split_whitespace()
                .filter_map(|t| {
                    let v: f64 = t.parse().ok()?;
                    let ch = v.trunc() as usize;
                    let g = v.fract();
                    Some((ch, if g == 0.0 { 1.0 } else { g * 10.0 }))
                })
                .collect()
        };
        let (i, o) = (pairs(inw), pairs(outw));
        if i.len() != 1 || o.len() != 1 || i[0].0 != o[0].0 || i[0].0 >= outs {
            return Err(".cfg: a filter feeds across channels (a matrix); only straight left/right filters can be used".into());
        }
        let want = base(file).to_ascii_lowercase();
        let (_, data) = files.iter().find(|(n, _)| base(n).to_ascii_lowercase() == want).ok_or_else(|| format!(".cfg names {file}, which isn't in the zip"))?;
        let w = read_wav(data)?;
        if w.rate != rate {
            return Err(format!("{file} is {} Hz, the .cfg says {rate}", w.rate));
        }
        let samples = w.channels.get(fidx).ok_or_else(|| format!("{file} has no channel {fidx}"))?;
        let g = (i[0].1 * o[0].1) as f32;
        chans[o[0].0] = Some(samples.iter().map(|v| v * g).collect());
    }
    let chans: Vec<Vec<f32>> = chans.into_iter().enumerate().map(|(i, c)| c.ok_or(format!(".cfg has no filter for output {i}"))).collect::<Result<_, _>>()?;
    let wav = write_wav_f32(rate, &chans);
    Ok(Fir { name: format!("{}.wav", base(cfg_name).trim_end_matches(".cfg")), rate, channels: chans.len(), wav, note: format!("from {}", base(cfg_name)) })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn equalizer_apo_and_autoeq_text() {
        let t = "Preamp: -6.2 dB\nFilter 1: ON PK Fc 63 Hz Gain -5.0 dB Q 4.00\nFilter 2: OFF PK Fc 100 Hz Gain 3 dB Q 1\nFilter 3: ON LSC Fc 105 Hz Gain 4.5 dB Q 0.70\nChannel: R\nFilter 4: ON HS Fc 10000 Hz Gain -2 dB\nFilter 5: ON XX Fc 1 Hz\n";
        let p = parse_eq_text(t).unwrap();
        assert_eq!(p.preamp_db, -6.2);
        assert_eq!(p.bands.len(), 3, "{:?}", p.bands);
        assert_eq!(p.bands[0], Band { kind: Kind::Peak, freq: 63.0, gain_db: -5.0, q: 4.0, channel: "both".into() });
        assert_eq!(p.bands[1].kind, Kind::LowShelf);
        assert_eq!(p.bands[2].channel, "right");
        assert_eq!(p.bands[2].q, 0.707);
        assert_eq!(p.skipped.len(), 1);
        // REW's export: extra spaces, "Fc" etc.
        let rew = "Filter  1: ON  PK       Fc   44.00 Hz  Gain  -7.30 dB  Q  5.000\n";
        assert_eq!(parse_eq_text(rew).unwrap().bands[0].freq, 44.0);
        assert!(parse_eq_text("hello\nworld").is_err());
    }

    fn zip_stored(files: &[(&str, &[u8])]) -> Vec<u8> {
        let (mut out, mut dir) = (Vec::new(), Vec::new());
        for (name, data) in files {
            let off = out.len() as u32;
            out.extend(0x0403_4b50u32.to_le_bytes());
            out.extend([20, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
            out.extend(0u32.to_le_bytes());
            out.extend((data.len() as u32).to_le_bytes());
            out.extend((data.len() as u32).to_le_bytes());
            out.extend((name.len() as u16).to_le_bytes());
            out.extend(0u16.to_le_bytes());
            out.extend(name.as_bytes());
            out.extend(*data);
            dir.extend(0x0201_4b50u32.to_le_bytes());
            dir.extend([20, 0, 20, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
            dir.extend(0u32.to_le_bytes());
            dir.extend((data.len() as u32).to_le_bytes());
            dir.extend((data.len() as u32).to_le_bytes());
            dir.extend((name.len() as u16).to_le_bytes());
            dir.extend([0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
            dir.extend(off.to_le_bytes());
            dir.extend(name.as_bytes());
        }
        let dir_off = out.len() as u32;
        out.extend(&dir);
        out.extend(0x0605_4b50u32.to_le_bytes());
        out.extend([0, 0, 0, 0]);
        out.extend((files.len() as u16).to_le_bytes());
        out.extend((files.len() as u16).to_le_bytes());
        out.extend((dir.len() as u32).to_le_bytes());
        out.extend(dir_off.to_le_bytes());
        out.extend([0, 0]);
        out
    }

    #[test]
    fn wav_round_trip_and_a_zip_per_rate() {
        let w = write_wav_f32(48_000, &[vec![1.0, 0.5, 0.0], vec![0.0, -0.5, 0.25]]);
        let r = read_wav(&w).unwrap();
        assert_eq!(r.rate, 48_000);
        assert_eq!(r.channels, vec![vec![1.0, 0.5, 0.0], vec![0.0, -0.5, 0.25]]);
        let w44 = write_wav_f32(44_100, &[vec![1.0]]);
        let w96 = write_wav_f32(96_000, &[vec![1.0]]);
        let z = zip_stored(&[("set/44100.wav", &w44), ("set/48000.wav", &w), ("set/96000.wav", &w96)]);
        let f = fir_from_upload("set.zip", &z).unwrap();
        assert_eq!((f.rate, f.channels, f.name.as_str()), (48_000, 2, "48000.wav"));
        assert!(f.note.contains("of 3 rates"), "{}", f.note);
        let only = zip_stored(&[("a.wav", &w44), ("b.wav", &w96)]);
        assert_eq!(fir_from_upload("x.zip", &only).unwrap().rate, 44_100);
        assert!(fir_from_upload("x.mp3", b"nope").is_err());
    }

    #[test]
    fn a_straight_cfg_matrix_becomes_a_stereo_filter() {
        let l = write_wav_f32(48_000, &[vec![1.0, 0.25]]);
        let r = write_wav_f32(48_000, &[vec![0.5, 0.125]]);
        let cfg = "48000 2 2 0\n0 0\nleft.wav\n0\n0.0\n0.0\nright.wav\n0\n1.0\n1.0\n";
        let z = zip_stored(&[("room.cfg", cfg.as_bytes()), ("left.wav", &l), ("right.wav", &r)]);
        let f = fir_from_upload("room.zip", &z).unwrap();
        assert_eq!((f.rate, f.channels), (48_000, 2));
        let back = read_wav(&f.wav).unwrap();
        assert_eq!(back.channels, vec![vec![1.0, 0.25], vec![0.5, 0.125]]);
        let cross = "48000 2 2 0\n0 0\nleft.wav\n0\n0.0\n1.0\n";
        let z2 = zip_stored(&[("x.cfg", cross.as_bytes()), ("left.wav", &l)]);
        assert!(fir_from_upload("x.zip", &z2).unwrap_err().contains("across"));
    }
}
