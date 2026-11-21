//! Live HTTP audio streams for devices that pull audio (UPnP/DLNA renderers, Sonos).
//!
//! A sink creates a [`Session`] and pushes PCM bytes into it; the device fetches
//! `/stream/<id>.wav` and receives a WAV header followed by the live data. The stream has no
//! defined length: the header declares the maximum size, and the body ends when the session
//! closes.

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use axum::body::{Body, Bytes};
use axum::extract::{Path, State};
use axum::http::{header, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use parking_lot::Mutex;
use tokio::sync::Notify;

/// Keep at most this much audio buffered per session (for slow or not-yet-connected readers).
const MAX_BUFFER_SECS: u64 = 60;
const CHUNK: usize = 32 * 1024;

pub struct Session {
    pub id: String,
    pub rate: u32,
    pub channels: u16,
    pub bits: u16,
    buf: Mutex<Buf>,
    notify: Notify,
    /// The device requested the stream again after it had played a while (ran dry,
    /// reconnected): a playback interruption on the device.
    pub restarts: AtomicU64,
}

struct Buf {
    data: VecDeque<u8>,
    /// Stream offset of `data[0]`.
    base: u64,
    /// Furthest offset handed to any reader; a reconnecting reader resumes here.
    served: u64,
    closed: bool,
}

impl Session {
    fn bytes_per_sec(&self) -> u64 {
        self.rate as u64 * self.channels as u64 * (self.bits as u64 / 8)
    }

    pub fn push(&self, bytes: &[u8]) {
        let mut b = self.buf.lock();
        b.data.extend(bytes);
        let cap = (self.bytes_per_sec() * MAX_BUFFER_SECS) as usize;
        if b.data.len() > cap {
            let drop = b.data.len() - cap;
            b.data.drain(..drop);
            b.base += drop as u64;
        }
        drop(b);
        self.notify.notify_waiters();
    }

    pub fn close(&self) {
        self.buf.lock().closed = true;
        self.notify.notify_waiters();
    }

    fn wav_header(&self) -> Vec<u8> {
        Self::header_for(self.rate, self.channels, self.bits)
    }

    pub fn header_for(rate: u32, channels: u16, bits: u16) -> Vec<u8> {
        let block = channels as u32 * (bits as u32 / 8);
        let data_len: u32 = u32::MAX - 36;
        let mut h = Vec::with_capacity(44);
        h.extend(b"RIFF");
        h.extend((data_len + 36).to_le_bytes());
        h.extend(b"WAVEfmt ");
        h.extend(16u32.to_le_bytes());
        h.extend(1u16.to_le_bytes()); // PCM
        h.extend(channels.to_le_bytes());
        h.extend(rate.to_le_bytes());
        h.extend((rate * block).to_le_bytes());
        h.extend((block as u16).to_le_bytes());
        h.extend(bits.to_le_bytes());
        h.extend(b"data");
        h.extend(data_len.to_le_bytes());
        h
    }

    /// Next chunk at or after `offset`, waiting for data. `None` when closed and drained.
    async fn next_chunk(&self, offset: &mut u64) -> Option<Bytes> {
        loop {
            let notified = self.notify.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            {
                let mut b = self.buf.lock();
                if *offset < b.base {
                    *offset = b.base; // fell too far behind; skip ahead
                }
                let start = (*offset - b.base) as usize;
                if start < b.data.len() {
                    let end = (start + CHUNK).min(b.data.len());
                    let chunk: Vec<u8> = b.data.range(start..end).copied().collect();
                    *offset += chunk.len() as u64;
                    b.served = b.served.max(*offset);
                    return Some(Bytes::from(chunk));
                }
                if b.closed {
                    return None;
                }
            }
            notified.await;
        }
    }
}

#[derive(Default)]
pub struct StreamHub {
    sessions: Mutex<HashMap<String, Arc<Session>>>,
    next: AtomicU64,
}

impl StreamHub {
    pub fn create(&self, rate: u32, channels: u16, bits: u16) -> Arc<Session> {
        let n = self.next.fetch_add(1, Ordering::Relaxed);
        // Unguessable: stream URLs stay open (renderers can't log in) even with an access key.
        let id = format!("{n}-{}", crate::auth::random_token());
        let s = Arc::new(Session {
            id: id.clone(),
            rate,
            channels,
            bits,
            buf: Mutex::new(Buf { data: VecDeque::new(), base: 0, served: 0, closed: false }),
            notify: Notify::new(),
            restarts: AtomicU64::new(0),
        });
        self.sessions.lock().insert(id, s.clone());
        s
    }

    /// Close and forget a session. Readers already connected get the rest of the data.
    pub fn remove(&self, id: &str) {
        if let Some(s) = self.sessions.lock().remove(id) {
            s.close();
        }
    }

    fn get(&self, id: &str) -> Option<Arc<Session>> {
        self.sessions.lock().get(id).cloned()
    }
}

/// Size advertised for live streams. Sonos treats HTTP URLs as files, so the stream poses as a
/// 4 GiB file with byte-range support rather than an endless chunked response.
const FAKE_LEN: u64 = u32::MAX as u64;

fn parse_range_start(v: &str) -> Option<u64> {
    let spec = v.trim().strip_prefix("bytes=")?;
    let (start, _) = spec.split_once('-')?;
    start.trim().parse().ok()
}

fn wav_response(status: StatusCode, len: u64, body: Body) -> Response {
    let mut res = (status, body).into_response();
    let h = res.headers_mut();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static("audio/wav"));
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    h.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    h.insert(header::CONTENT_LENGTH, HeaderValue::from(len));
    h.insert("transferMode.dlna.org", HeaderValue::from_static("Streaming"));
    h.insert(
        "contentFeatures.dlna.org",
        HeaderValue::from_static("DLNA.ORG_OP=01;DLNA.ORG_CI=0;DLNA.ORG_FLAGS=01700000000000000000000000000000"),
    );
    res
}

pub async fn handler(
    State(hub): State<Arc<StreamHub>>,
    Path(file): Path<String>,
    headers: axum::http::HeaderMap,
) -> Response {
    let id = file.strip_suffix(".wav").unwrap_or(&file);
    let range = headers.get(header::RANGE).and_then(|v| v.to_str().ok()).and_then(parse_range_start);
    let Some(session) = hub.get(id) else {
        // Stale or probe request: answer with a bare header (harmless silence) instead of an error.
        let hdr = Session::header_for(44_100, 2, 16);
        return wav_response(StatusCode::OK, hdr.len() as u64, Body::from(hdr));
    };
    let (base, end, served) = {
        let b = session.buf.lock();
        (b.base, b.base + b.data.len() as u64, b.served)
    };
    if served > session.bytes_per_sec() * 5 {
        session.restarts.fetch_add(1, Ordering::Relaxed);
        tracing::info!("stream {id}: the device requested it again after {:.0} s (range {range:?})", served as f64 / session.bytes_per_sec() as f64);
    }
    let header_bytes = session.wav_header();
    let hlen = header_bytes.len() as u64;

    // Work out where in the "file" to start: header prefix (if any) and data offset.
    let (status, file_pos, prefix, data_start) = match range {
        Some(pos) if pos < hlen => (StatusCode::PARTIAL_CONTENT, pos, header_bytes[pos as usize..].to_vec(), base),
        Some(pos) => {
            let want = pos - hlen;
            // Far beyond what exists (e.g. probing the "end of file"): header only, like a stale request.
            if want > end + session.bytes_per_sec() * 10 {
                return wav_response(StatusCode::OK, hlen, Body::from(header_bytes));
            }
            (StatusCode::PARTIAL_CONTENT, pos, Vec::new(), want.max(base))
        }
        // Plain GET: full header, then data from where the last reader got to (reconnects resume).
        None => (StatusCode::OK, 0, header_bytes, base.max(served)),
    };
    tracing::debug!("stream {id}: client range={range:?} -> data offset {data_start}");

    let first = (!prefix.is_empty()).then(|| Bytes::from(prefix));
    let body = futures::stream::unfold((session, data_start, first), |(session, mut offset, first)| async move {
        if let Some(h) = first {
            return Some((Ok::<_, std::convert::Infallible>(h), (session, offset, None)));
        }
        let chunk = session.next_chunk(&mut offset).await?;
        Some((Ok(chunk), (session, offset, None)))
    });
    let mut res = wav_response(status, FAKE_LEN - file_pos, Body::from_stream(body));
    if status == StatusCode::PARTIAL_CONTENT {
        let cr = format!("bytes {file_pos}-{}/{FAKE_LEN}", FAKE_LEN - 1);
        res.headers_mut().insert(header::CONTENT_RANGE, HeaderValue::from_str(&cr).unwrap());
    }
    res
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn range_parsing() {
        assert_eq!(parse_range_start("bytes=0-"), Some(0));
        assert_eq!(parse_range_start("bytes=1234-5678"), Some(1234));
        assert_eq!(parse_range_start("items=1-"), None);
    }

    #[test]
    fn wav_header_fields() {
        let h = Session::header_for(48_000, 2, 24);
        assert_eq!(&h[0..4], b"RIFF");
        assert_eq!(u32::from_le_bytes(h[24..28].try_into().unwrap()), 48_000);
        assert_eq!(u16::from_le_bytes(h[34..36].try_into().unwrap()), 24);
        assert_eq!(u16::from_le_bytes(h[32..34].try_into().unwrap()), 6); // block align
    }
}
