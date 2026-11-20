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
//! Capture messages are only sent to endpoints whose Hello has `capture: true`.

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
        };
        let mut out = Vec::with_capacity(5 + p.len());
        out.extend(((p.len() + 1) as u32).to_le_bytes());
        out.push(ty);
        out.extend(p);
        out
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
        ];
        for m in msgs {
            let enc = m.encode();
            let dec = read_msg(&mut &enc[..]).unwrap();
            assert_eq!(format!("{m:?}"), format!("{dec:?}"));
        }
    }
}
