//! Hearth endpoint protocol (HEP), version 1.
//!
//! TCP, little-endian, one frame per message: `u32 len | u8 type | payload[len-1]`.
//! Endpoints connect to the server (default port 9331) and can find it by broadcasting
//! `HEARTH-DISCOVER 1` to UDP 9332; the server answers `HEARTH 1 <tcp-port> <name>`.
//!
//! | type | dir | payload |
//! |---|---|---|
//! | 1 Hello     | ep→srv  | JSON [`Hello`] |
//! | 2 Welcome   | srv→ep  | JSON `{"server": name}` |
//! | 3 TimeReq   | ep→srv  | `i64 t1` (endpoint clock) |
//! | 4 TimeResp  | srv→ep  | `i64 t1, i64 t2 (srv recv), i64 t3 (srv send)` |
//! | 5 Configure | srv→ep  | `u32 rate, u16 channels` |
//! | 6 Audio     | srv→ep  | `i64 play_at (server ns), f32 samples[] interleaved` |
//! | 7 Flush     | srv→ep  | — drop everything buffered |
//! | 8 Ping      | both    | — keepalive |
//! | 9 CaptureStart | srv→ep | `u32 rate, u16 channels`: start sending the system audio |
//! | 10 CaptureStop | srv→ep | — |
//! | 11 CaptureData | ep→srv | `i16 samples[]` interleaved, at the rate from CaptureStart |
//!
//! | 12 AudioS16 | srv→ep | `i64 play_at, i16 samples[]` (Hello `format: "s16"`) |
//! | 13 AudioS24 | srv→ep | `i64 play_at, packed 24-bit samples[]` (Hello `format: "s24"`) |
//! | 14 AudioFlac | srv→ep | `i64 play_at, FLAC frames` (Hello `format: "flac"`, see `flac.rs`) |
//! | 15 Status    | ep→srv | JSON [`crate::sink::SinkStats`]: latency, buffer, sync error, dropout totals (every ~2 s; optional) |
//!
//! Browsers use the same messages over a WebSocket (`/api/endpoint`): one binary message per
//! frame, without the `u32 len` prefix.
//!
//! Capture messages are only sent to endpoints whose Hello has `capture: true`. The audio
//! format is what the endpoint asks for in its Hello (`f32` by default).

use std::io::{self, Read, Write};

use serde::{Deserialize, Serialize};

pub const VERSION: u32 = 1;
pub const DEFAULT_PORT: u16 = 9331;
pub const DISCOVERY_PORT: u16 = 9332;
pub const DISCOVER_MSG: &[u8] = b"HEARTH-DISCOVER 1";
/// Discovery that answers with JSON including the HTTP port: `{"hearth":1,"endpoint_port":..,"http_port":..,"name":..}`.
pub const DISCOVER_MSG_V2: &[u8] = b"HEARTH-DISCOVER 2";
const MAX_FRAME: usize = 16 << 20;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Hello {
    pub protocol: u32,
    /// Stable identifier (survives reconnects).
    pub id: String,
    pub name: String,
    pub version: String,
    /// Highest sample rate the endpoint's device accepts natively (0 = unknown).
    #[serde(default)]
    pub max_rate: u32,
    /// The endpoint offers its system audio as a live input (started with `--capture`).
    #[serde(default)]
    pub capture: bool,
    /// The endpoint plays audio (appears as an output). `false` for capture-only clients,
    /// e.g. a phone that only shares its audio.
    #[serde(default = "yes")]
    pub playback: bool,
    /// Sample format for audio sent to this endpoint: "f32" (default), "s24" or "s16".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format: Option<String>,
    /// What kind of endpoint this is: `"browser"` for the web app (shown as such), absent for
    /// the Linux daemon and the Android app.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    /// Access key, when the server requires one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
}

fn yes() -> bool {
    true
}

#[derive(Debug, Clone)]
pub enum Msg {
    Hello(Hello),
    Welcome { server: String },
    TimeReq { t1: i64 },
    TimeResp { t1: i64, t2: i64, t3: i64 },
    Configure { rate: u32, channels: u16 },
    Audio { play_at: i64, samples: Vec<f32> },
    Flush,
    Ping,
    CaptureStart { rate: u32, channels: u16 },
    CaptureStop,
    CaptureData { samples: Vec<i16> },
    AudioS16 { play_at: i64, samples: Vec<i16> },
    /// 24-bit samples, little-endian, 3 bytes each.
    AudioS24 { play_at: i64, data: Vec<u8> },
    /// One or more FLAC frames (24-bit, lossless).
    AudioFlac { play_at: i64, data: Vec<u8> },
    /// Playback health reported by the endpoint.
    Status(crate::sink::SinkStats),
}

/// Audio encoding requested by an endpoint.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SampleFormat {
    F32,
    S24,
    S16,
    /// Lossless FLAC frames: about half the bandwidth of PCM (encoded per sink, see `NetSink`).
    Flac,
}

impl SampleFormat {
    pub fn parse(s: Option<&str>) -> Self {
        match s {
            Some("s16") => Self::S16,
            Some("s24") => Self::S24,
            Some("flac") => Self::Flac,
            _ => Self::F32,
        }
    }

    /// Encode interleaved float samples as the matching audio message. FLAC needs the
    /// channel count, rate and running sample number.
    pub fn message(self, play_at: i64, samples: &[f32]) -> Msg {
        self.message_with(play_at, samples, 2, 48_000, 0)
    }

    pub fn message_with(self, play_at: i64, samples: &[f32], channels: u16, rate: u32, sample_number: u64) -> Msg {
        match self {
            Self::Flac => Msg::AudioFlac { play_at, data: crate::flac::encode(samples, channels.max(1) as usize, rate, sample_number) },
            Self::F32 => Msg::Audio { play_at, samples: samples.to_vec() },
            Self::S16 => Msg::AudioS16 { play_at, samples: samples.iter().map(|s| (s.clamp(-1.0, 1.0) * 32767.0).round() as i16).collect() },
            Self::S24 => {
                let mut data = Vec::with_capacity(samples.len() * 3);
                for s in samples {
                    let v = (s.clamp(-1.0, 1.0) * 8_388_607.0).round() as i32;
                    data.extend_from_slice(&v.to_le_bytes()[..3]);
                }
                Msg::AudioS24 { play_at, data }
            }
        }
    }
}

/// Decode an audio message to (play_at, interleaved f32), whatever its encoding.
pub fn audio_f32(m: Msg) -> Option<(i64, Vec<f32>)> {
    match m {
        Msg::Audio { play_at, samples } => Some((play_at, samples)),
        Msg::AudioS16 { play_at, samples } => Some((play_at, samples.iter().map(|s| *s as f32 / 32768.0).collect())),
        Msg::AudioS24 { play_at, data } => Some((
            play_at,
            data.chunks_exact(3).map(|b| (i32::from_le_bytes([0, b[0], b[1], b[2]]) >> 8) as f32 / 8_388_608.0).collect(),
        )),
        Msg::AudioFlac { play_at, data } => crate::flac::decode(&data).ok().map(|(_, s)| (play_at, s)),
        _ => None,
    }
}

impl Msg {
    pub fn encode(&self) -> Vec<u8> {
        let mut p = Vec::new();
        let ty: u8 = match self {
            Msg::Hello(h) => {
                p.extend(serde_json::to_vec(h).unwrap());
                1
            }
            Msg::Welcome { server } => {
                p.extend(serde_json::to_vec(&serde_json::json!({ "server": server })).unwrap());
                2
            }
            Msg::TimeReq { t1 } => {
                p.extend(t1.to_le_bytes());
                3
            }
            Msg::TimeResp { t1, t2, t3 } => {
                for v in [t1, t2, t3] {
                    p.extend(v.to_le_bytes());
                }
                4
            }
            Msg::Configure { rate, channels } => {
                p.extend(rate.to_le_bytes());
                p.extend(channels.to_le_bytes());
                5
            }
            Msg::Audio { play_at, samples } => {
                p.reserve(8 + samples.len() * 4);
                p.extend(play_at.to_le_bytes());
                for s in samples {
                    p.extend(s.to_le_bytes());
                }
                6
            }
            Msg::Flush => 7,
            Msg::Ping => 8,
            Msg::CaptureStart { rate, channels } => {
                p.extend(rate.to_le_bytes());
                p.extend(channels.to_le_bytes());
                9
            }
            Msg::CaptureStop => 10,
            Msg::CaptureData { samples } => {
                p.reserve(samples.len() * 2);
                for s in samples {
                    p.extend(s.to_le_bytes());
                }
                11
            }
            Msg::AudioS16 { play_at, samples } => {
                p.reserve(8 + samples.len() * 2);
                p.extend(play_at.to_le_bytes());
                for s in samples {
                    p.extend(s.to_le_bytes());
                }
                12
            }
            Msg::AudioS24 { play_at, data } => {
                p.reserve(8 + data.len());
                p.extend(play_at.to_le_bytes());
                p.extend(data);
                13
            }
            Msg::AudioFlac { play_at, data } => {
                p.reserve(8 + data.len());
                p.extend(play_at.to_le_bytes());
                p.extend(data);
                14
            }
            Msg::Status(s) => {
                p.extend(serde_json::to_vec(s).unwrap());
                15
            }
        };
        let mut out = Vec::with_capacity(5 + p.len());
        out.extend(((p.len() + 1) as u32).to_le_bytes());
        out.push(ty);
        out.extend(p);
        out
    }

    /// The frame without its length prefix (`u8 type | payload`): one WebSocket message.
    pub fn encode_body(&self) -> Vec<u8> {
        let mut v = self.encode();
        v.drain(..4);
        v
    }
}

fn bad(msg: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg.to_string())
}

fn i64_at(p: &[u8], at: usize) -> io::Result<i64> {
    p.get(at..at + 8).map(|b| i64::from_le_bytes(b.try_into().unwrap())).ok_or_else(|| bad("short frame"))
}

pub fn read_msg(r: &mut impl Read) -> io::Result<Msg> {
    let mut len = [0u8; 4];
    r.read_exact(&mut len)?;
    let len = u32::from_le_bytes(len) as usize;
    if len == 0 || len > MAX_FRAME {
        return Err(bad("bad frame length"));
    }
    let mut buf = vec![0u8; len];
    r.read_exact(&mut buf)?;
    decode_body(&buf)
}

/// Decode a frame without its length prefix (`u8 type | payload`), e.g. a WebSocket message.
pub fn decode_body(buf: &[u8]) -> io::Result<Msg> {
    if buf.is_empty() || buf.len() > MAX_FRAME {
        return Err(bad("bad frame length"));
    }
    let (ty, p) = (buf[0], &buf[1..]);
    Ok(match ty {
        1 => Msg::Hello(serde_json::from_slice(p).map_err(|e| bad(&e.to_string()))?),
        2 => {
            let v: serde_json::Value = serde_json::from_slice(p).map_err(|e| bad(&e.to_string()))?;
            Msg::Welcome { server: v["server"].as_str().unwrap_or_default().to_string() }
        }
        3 => Msg::TimeReq { t1: i64_at(p, 0)? },
        4 => Msg::TimeResp { t1: i64_at(p, 0)?, t2: i64_at(p, 8)?, t3: i64_at(p, 16)? },
        5 => {
            if p.len() < 6 {
                return Err(bad("short configure"));
            }
            Msg::Configure {
                rate: u32::from_le_bytes(p[0..4].try_into().unwrap()),
                channels: u16::from_le_bytes(p[4..6].try_into().unwrap()),
            }
        }
        6 => {
            let play_at = i64_at(p, 0)?;
            let samples =
                p[8..].chunks_exact(4).map(|b| f32::from_le_bytes(b.try_into().unwrap())).collect();
            Msg::Audio { play_at, samples }
        }
        7 => Msg::Flush,
        8 => Msg::Ping,
        9 => {
            if p.len() < 6 {
                return Err(bad("short capture start"));
            }
            Msg::CaptureStart {
                rate: u32::from_le_bytes(p[0..4].try_into().unwrap()),
                channels: u16::from_le_bytes(p[4..6].try_into().unwrap()),
            }
        }
        10 => Msg::CaptureStop,
        11 => Msg::CaptureData { samples: p.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect() },
        12 => Msg::AudioS16 { play_at: i64_at(p, 0)?, samples: p[8..].chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect() },
        13 => Msg::AudioS24 { play_at: i64_at(p, 0)?, data: p[8..].to_vec() },
        14 => Msg::AudioFlac { play_at: i64_at(p, 0)?, data: p[8..].to_vec() },
        15 => Msg::Status(serde_json::from_slice(p).map_err(|_| bad("bad status"))?),
        _ => return Err(bad("unknown message type")),
    })
}

pub fn write_msg(w: &mut impl Write, m: &Msg) -> io::Result<()> {
    w.write_all(&m.encode())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip() {
        let msgs = [
            Msg::TimeResp { t1: 1, t2: -2, t3: 3 },
            Msg::Configure { rate: 96000, channels: 2 },
            Msg::Audio { play_at: 123456789, samples: vec![0.5, -0.25, 1.0] },
            Msg::Flush,
            Msg::CaptureStart { rate: 48000, channels: 2 },
            Msg::CaptureStop,
            Msg::CaptureData { samples: vec![i16::MIN, 0, 12345] },
            Msg::AudioS16 { play_at: 7, samples: vec![-32768, 1, 32767] },
            Msg::AudioS24 { play_at: 8, data: vec![1, 2, 3, 4, 5, 6] },
        ];
        for m in msgs {
            let enc = m.encode();
            let dec = read_msg(&mut &enc[..]).unwrap();
            assert_eq!(format!("{m:?}"), format!("{dec:?}"));
            let body = decode_body(&m.encode_body()).unwrap();
            assert_eq!(format!("{m:?}"), format!("{body:?}"));
        }
        assert!(decode_body(&[]).is_err());
        assert!(decode_body(&[6, 1, 2]).is_err(), "short audio frame");
    }

    #[test]
    fn status_roundtrip() {
        let s = crate::sink::SinkStats { dropouts: 2, dropout_ms: 31.5, latency_ms: Some(23.2), buffered_ms: Some(410.0), ..Default::default() };
        match read_msg(&mut &Msg::Status(s).encode()[..]).unwrap() {
            Msg::Status(back) => assert_eq!(back, s),
            _ => panic!("wrong message"),
        }
        // Older/newer endpoints may send fewer or more fields.
        let mut f = br#"xxxx"#.to_vec();
        f.clear();
        let json = br#"{"dropouts":1,"future_field":true}"#;
        f.extend(((json.len() + 1) as u32).to_le_bytes());
        f.push(15);
        f.extend(json);
        assert!(matches!(read_msg(&mut &f[..]).unwrap(), Msg::Status(crate::sink::SinkStats { dropouts: 1, .. })));
    }

    #[test]
    fn sample_formats() {
        let src = [0.0f32, 0.5, -0.5, 1.0, -1.0, 0.123456];
        for (fmt, tol) in [(SampleFormat::S16, 1.0 / 32000.0), (SampleFormat::S24, 1.0 / 8_000_000.0), (SampleFormat::Flac, 1.0 / 8_000_000.0), (SampleFormat::F32, 0.0)] {
            let m = fmt.message(42, &src);
            let back = read_msg(&mut &m.encode()[..]).unwrap();
            let (at, got) = audio_f32(back).unwrap();
            assert_eq!(at, 42);
            for (a, b) in src.iter().zip(&got) {
                assert!((a - b).abs() <= tol, "{fmt:?}: {a} vs {b}");
            }
        }
        assert_eq!(SampleFormat::parse(Some("s16")), SampleFormat::S16);
        assert_eq!(SampleFormat::parse(None), SampleFormat::F32);
    }

    /// The wire format is shared with the Android app, browsers and older endpoints: these
    /// frames must never change.
    #[test]
    fn golden_frames() {
        let cases: [(Msg, &[u8]); 9] = [
            (Msg::TimeReq { t1: 1 }, &[9, 0, 0, 0, 3, 1, 0, 0, 0, 0, 0, 0, 0]),
            (Msg::TimeResp { t1: 1, t2: 2, t3: -1 }, &[25, 0, 0, 0, 4, 1, 0, 0, 0, 0, 0, 0, 0, 2, 0, 0, 0, 0, 0, 0, 0, 255, 255, 255, 255, 255, 255, 255, 255]),
            (Msg::Configure { rate: 48000, channels: 2 }, &[7, 0, 0, 0, 5, 0x80, 0xbb, 0, 0, 2, 0]),
            (Msg::Audio { play_at: 0, samples: vec![1.0] }, &[13, 0, 0, 0, 6, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x80, 0x3f]),
            (Msg::Flush, &[1, 0, 0, 0, 7]),
            (Msg::Ping, &[1, 0, 0, 0, 8]),
            (Msg::CaptureStop, &[1, 0, 0, 0, 10]),
            (Msg::CaptureData { samples: vec![1, -1] }, &[5, 0, 0, 0, 11, 1, 0, 0xff, 0xff]),
            (Msg::AudioS16 { play_at: 2, samples: vec![3] }, &[11, 0, 0, 0, 12, 2, 0, 0, 0, 0, 0, 0, 0, 3, 0]),
        ];
        for (m, want) in cases {
            assert_eq!(m.encode(), want, "{m:?}");
            assert_eq!(format!("{:?}", read_msg(&mut &want[..]).unwrap()), format!("{m:?}"));
        }
        // A Hello as the Android app and old endpoints send it (no optional fields).
        let json = br#"{"protocol":1,"id":"p","name":"Phone","version":"0.7.0"}"#;
        let mut f = ((json.len() + 1) as u32).to_le_bytes().to_vec();
        f.push(1);
        f.extend(json);
        match read_msg(&mut &f[..]).unwrap() {
            Msg::Hello(h) => assert!(h.playback && !h.capture && h.max_rate == 0 && h.format.is_none() && h.kind.is_none()),
            other => panic!("{other:?}"),
        }
        let h = Hello { protocol: 1, id: "a".into(), name: "A".into(), version: "1".into(), max_rate: 0, capture: false, playback: true, format: None, kind: None, key: None };
        assert_eq!(serde_json::to_string(&h).unwrap(), r#"{"protocol":1,"id":"a","name":"A","version":"1","max_rate":0,"capture":false,"playback":true}"#);
    }
}
