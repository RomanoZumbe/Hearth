//! The Hearth knob protocol's framing (`../firmware/PROTOCOL.md`), the same as the firmware's
//! `frame.c` and `tools/knob/knobctl.py`:
//!
//! ```text
//! packet  = version (1) | type | payload | crc16 (little-endian)
//! on wire = COBS(packet) 0x00
//! ```
//!
//! CRC-16/CCITT-FALSE over version, type and payload. A receiver collects bytes up to each 0x00,
//! decodes them and drops whatever fails, so boot noise or a damaged frame costs one frame.

pub const VERSION: u8 = 1;
pub const MSG: u8 = 0x01;
pub const BLOB: u8 = 0x02;
pub const LOG: u8 = 0x03;
pub const BLOB_COVER: u8 = 1;
pub const BLOB_SNAPSHOT: u8 = 2;
/// The knob takes packets up to this size.
pub const MAX_PACKET: usize = 8192;

pub fn crc16(data: &[u8]) -> u16 {
    let mut crc: u16 = 0xFFFF;
    for &b in data {
        crc ^= (b as u16) << 8;
        for _ in 0..8 {
            crc = if crc & 0x8000 != 0 { (crc << 1) ^ 0x1021 } else { crc << 1 };
        }
    }
    crc
}

fn cobs_encode(input: &[u8], out: &mut Vec<u8>) {
    let mut code_at = out.len();
    out.push(0);
    let mut code: u8 = 1;
    for &b in input {
        if b == 0 {
            out[code_at] = code;
            code_at = out.len();
            out.push(0);
            code = 1;
        } else {
            out.push(b);
            code += 1;
            if code == 0xFF {
                out[code_at] = code;
                code_at = out.len();
                out.push(0);
                code = 1;
            }
        }
    }
    out[code_at] = code;
}

fn cobs_decode(input: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(input.len());
    let mut i = 0;
    while i < input.len() {
        let code = input[i];
        i += 1;
        if code == 0 {
            return None;
        }
        for _ in 1..code {
            out.push(*input.get(i)?);
            i += 1;
        }
        if code != 0xFF && i < input.len() {
            out.push(0);
        }
    }
    Some(out)
}

/// One frame on the wire, the trailing 0x00 included.
pub fn encode(kind: u8, payload: &[u8]) -> Vec<u8> {
    let mut raw = Vec::with_capacity(payload.len() + 4);
    raw.push(VERSION);
    raw.push(kind);
    raw.extend_from_slice(payload);
    let crc = crc16(&raw);
    raw.extend_from_slice(&crc.to_le_bytes());
    let mut out = Vec::with_capacity(raw.len() + raw.len() / 254 + 2);
    cobs_encode(&raw, &mut out);
    out.push(0);
    out
}

/// A frame's bytes (without the 0x00) back to (type, payload); None when damaged.
pub fn decode(frame: &[u8]) -> Option<(u8, Vec<u8>)> {
    let d = cobs_decode(frame)?;
    if d.len() < 4 || d[0] != VERSION {
        return None;
    }
    let n = d.len();
    let crc = u16::from_le_bytes([d[n - 2], d[n - 1]]);
    if crc16(&d[..n - 2]) != crc {
        return None;
    }
    Some((d[1], d[2..n - 2].to_vec()))
}

/// A BLOB payload: kind, id, offset, total (little-endian), then the data.
pub fn blob(kind: u8, id: u16, offset: u32, total: u32, data: &[u8]) -> Vec<u8> {
    let mut p = Vec::with_capacity(11 + data.len());
    p.push(kind);
    p.extend_from_slice(&id.to_le_bytes());
    p.extend_from_slice(&offset.to_le_bytes());
    p.extend_from_slice(&total.to_le_bytes());
    p.extend_from_slice(data);
    p
}

/// Collects frames from a byte stream that arrives in pieces.
#[derive(Default)]
pub struct Receiver {
    buf: Vec<u8>,
    overflow: bool,
    /// Frames dropped as damaged (or too long).
    pub bad: u64,
}

impl Receiver {
    pub fn feed(&mut self, data: &[u8]) -> Vec<(u8, Vec<u8>)> {
        let mut out = Vec::new();
        for &c in data {
            if c != 0 {
                if self.buf.len() < MAX_PACKET * 2 {
                    self.buf.push(c);
                } else {
                    self.overflow = true;
                }
                continue;
            }
            if !self.buf.is_empty() {
                match (!self.overflow).then(|| decode(&self.buf)).flatten() {
                    Some(f) => out.push(f),
                    None => self.bad += 1,
                }
            }
            self.buf.clear();
            self.overflow = false;
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(b: &[u8]) -> String {
        b.iter().map(|x| format!("{x:02x}")).collect()
    }

    #[test]
    fn crc_check_value() {
        assert_eq!(crc16(b"123456789"), 0x29B1);
    }

    #[test]
    fn same_bytes_as_knobctl_and_the_firmware() {
        // vectors from tools/knob/knobctl.py (which test_proto.py checks against frame.c)
        assert_eq!(hex(&encode(MSG, br#"{"t":"ping","n":7}"#)), "1701017b2274223a2270696e67222c226e223a377dc63500");
        assert_eq!(hex(&encode(MSG, &[0u8; 10])), "03010101010101010101010103c55f00");
        assert_eq!(hex(&encode(MSG, b"")), "0501011f3e00");
        assert_eq!(hex(&blob(BLOB_COVER, 0x1234, 70000, 45000, b"abc")), "01341270110100c8af0000616263");
    }

    #[test]
    fn round_trip_without_zeros_inside() {
        let long: Vec<u8> = (0..600).map(|i| (i * 37) as u8).collect();
        let runs: Vec<u8> = (0..300).map(|i| (i % 255 + 1) as u8).collect();
        for v in [&b""[..], &[0u8; 10][..], &long[..], &runs[..]] {
            let e = encode(MSG, v);
            assert_eq!(*e.last().unwrap(), 0);
            assert!(!e[..e.len() - 1].contains(&0));
            assert_eq!(decode(&e[..e.len() - 1]), Some((MSG, v.to_vec())));
        }
    }

    #[test]
    fn resyncs_after_noise_and_damage() {
        let mut rx = Receiver::default();
        let good = encode(MSG, br#"{"t":"hello"}"#);
        let mut bad = encode(MSG, br#"{"t":"x"}"#);
        bad[3] ^= 1;
        let mut stream = b"ESP-ROM:esp32s3\r\nload:0x3fce\r\n\x00".to_vec();
        stream.extend_from_slice(&bad);
        stream.extend_from_slice(&good);
        assert_eq!(rx.feed(&stream), vec![(MSG, br#"{"t":"hello"}"#.to_vec())]);
        assert_eq!(rx.bad, 2);
    }

    #[test]
    fn split_across_reads() {
        let mut rx = Receiver::default();
        let e = encode(LOG, b"hello log");
        let mut got = Vec::new();
        for i in 0..e.len() {
            got.extend(rx.feed(&e[i..i + 1]));
        }
        assert_eq!(got, vec![(LOG, b"hello log".to_vec())]);
    }
}
