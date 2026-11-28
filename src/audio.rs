//! File decoding to interleaved f32 PCM.

use std::fs::File;
use std::io::Read;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use crossbeam_channel::{bounded, Receiver, RecvTimeoutError};
use parking_lot::Mutex;

use anyhow::{anyhow, bail, Context, Result};
use symphonia::core::codecs::audio::{AudioDecoder, AudioDecoderOptions};
use symphonia::core::errors::Error as SymError;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, FormatReader, SeekMode, SeekTo, TrackType};
use symphonia::core::io::{MediaSourceStream, ReadOnlySource};
use symphonia::core::meta::MetadataOptions;
use symphonia::core::units::Time;

pub use hearth_core::format::Format;

pub struct Decoder {
    inner: Inner,
    buf: Vec<f32>,
    /// Live streams: current title from ICY metadata ("Artist - Title").
    pub live_title: Option<Arc<Mutex<Option<String>>>>,
    /// What is being decoded, for the signal path.
    pub source: SourceInfo,
}

/// The source as decoded: codec, bit depth, kind.
#[derive(Debug, Clone, PartialEq)]
pub struct SourceInfo {
    /// Codec short name ("flac", "mp3", "aac", "pcm_s16le", ...), or "capture" for live inputs.
    pub codec: String,
    pub bits: Option<u32>,
    /// Internet radio stream.
    pub radio: bool,
    /// Live input (system audio of a device, or an audio input).
    pub capture: bool,
    /// Live inputs: the input's name and whether it's an audio input (else system audio).
    pub live: Option<(String, bool)>,
}

enum Inner {
    Codec { format: Box<dyn FormatReader>, decoder: Box<dyn AudioDecoder>, track_id: u32 },
    /// Live PCM from a capture source (see [`crate::capture`]).
    Pcm { rx: Receiver<crate::capture::Captured>, format: Format, started: bool, slip: crate::capture::Slip },
}

// ---------- HTTP (internet radio) sources ----------

/// No data from a live stream for this long ends playback with an error.
const STALL_TIMEOUT: Duration = Duration::from_secs(15);
/// How long a live input may take to deliver its first audio (e.g. a capture permission prompt).
const FIRST_AUDIO_TIMEOUT: Duration = Duration::from_secs(60);

/// Reads from a background network thread, so a stalled server can't block the player forever.
struct ChannelReader {
    rx: Receiver<Vec<u8>>,
    buf: Vec<u8>,
    pos: usize,
}

impl Read for ChannelReader {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        while self.pos >= self.buf.len() {
            match self.rx.recv_timeout(STALL_TIMEOUT) {
                Ok(chunk) => {
                    self.buf = chunk;
                    self.pos = 0;
                }
                Err(RecvTimeoutError::Disconnected) => return Ok(0), // stream ended
                Err(RecvTimeoutError::Timeout) => {
                    return Err(std::io::Error::new(std::io::ErrorKind::TimedOut, "radio stream stalled"))
                }
            }
        }
        let n = out.len().min(self.buf.len() - self.pos);
        out[..n].copy_from_slice(&self.buf[self.pos..self.pos + n]);
        self.pos += n;
        Ok(n)
    }
}

/// Strips Shoutcast/Icecast in-band metadata, keeping the latest `StreamTitle`.
struct IcyReader<R: Read> {
    inner: R,
    metaint: usize,
    until_meta: usize,
    title: Arc<Mutex<Option<String>>>,
}

pub fn parse_stream_title(meta: &str) -> Option<String> {
    let start = meta.find("StreamTitle='")? + "StreamTitle='".len();
    let rest = &meta[start..];
    let end = rest.find("';").unwrap_or_else(|| rest.trim_end_matches('\0').trim_end_matches('\'').len());
    let t = rest[..end].trim();
    (!t.is_empty()).then(|| t.to_string())
}

impl<R: Read> Read for IcyReader<R> {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        if self.until_meta == 0 {
            let mut len = [0u8; 1];
            if self.inner.read(&mut len)? == 0 {
                return Ok(0); // stream ended at a metadata boundary
            }
            let n = len[0] as usize * 16;
            if n > 0 {
                let mut meta = vec![0u8; n];
                self.inner.read_exact(&mut meta)?;
                let text = String::from_utf8_lossy(&meta);
                if let Some(t) = parse_stream_title(&text) {
                    *self.title.lock() = Some(t);
                }
            }
            self.until_meta = self.metaint;
        }
        let want = out.len().min(self.until_meta);
        let n = self.inner.read(&mut out[..want])?;
        self.until_meta -= n;
        Ok(n)
    }
}

fn stream_agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(10)))
        .timeout_recv_response(Some(Duration::from_secs(10)))
        .http_status_as_error(false)
        .build()
        .into()
}

/// First stream URL in a .pls or .m3u playlist.
pub fn playlist_target(body: &str) -> Option<String> {
    for line in body.lines().map(str::trim) {
        let candidate = match line.split_once('=') {
            Some((k, v)) if k.to_lowercase().starts_with("file") => v.trim(),
            _ => line,
        };
        if candidate.starts_with("http://") || candidate.starts_with("https://") {
            return Some(candidate.to_string());
        }
    }
    None
}

/// Open a live HTTP audio stream: returns the reader, a format hint and the ICY title slot.
fn open_http(url: &str, depth: u32) -> Result<(Box<dyn Read + Send + Sync>, Option<&'static str>, Arc<Mutex<Option<String>>>)> {
    if url.to_lowercase().split('?').next().unwrap_or("").ends_with(".m3u8") {
        bail!("HLS streams (.m3u8) aren't supported");
    }
    let res = stream_agent()
        .get(url)
        .header("Icy-MetaData", "1")
        .header("User-Agent", crate::services::user_agent())
        .call()
        .with_context(|| format!("connecting to {url}"))?;
    if !res.status().is_success() {
        bail!("radio stream answered HTTP {}", res.status());
    }
    let ctype = res
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_lowercase();
    let metaint: usize = res.headers().get("icy-metaint").and_then(|v| v.to_str().ok()).and_then(|v| v.trim().parse().ok()).unwrap_or(0);
    let lower = url.to_lowercase();
    let is_playlist = ctype.contains("scpls") || ctype.contains("mpegurl") || ctype.contains("pls")
        || lower.ends_with(".pls") || lower.ends_with(".m3u");
    if is_playlist {
        if depth > 2 {
            bail!("too many nested playlists");
        }
        let mut res = res;
        let body = res.body_mut().with_config().limit(64 * 1024).read_to_string()?;
        let target = playlist_target(&body).ok_or_else(|| anyhow!("playlist contains no stream URL"))?;
        return open_http(&target, depth + 1);
    }
    if ctype.contains("mpegurl") || ctype == "application/vnd.apple.mpegurl" {
        bail!("HLS streams aren't supported");
    }
    let hint = match ctype.as_str() {
        "audio/mpeg" | "audio/mp3" | "audio/mpeg3" => Some("mp3"),
        "audio/aac" | "audio/aacp" | "audio/x-aac" | "audio/x-aacp" => Some("aac"),
        "audio/ogg" | "application/ogg" | "audio/opus" => Some("ogg"),
        "audio/flac" | "audio/x-flac" => Some("flac"),
        _ => None,
    };

    // Network thread: reads ahead into a bounded channel (backpressure via TCP).
    let (tx, rx) = bounded::<Vec<u8>>(64);
    let mut body = res.into_body().into_reader();
    std::thread::Builder::new().name("radio-net".into()).spawn(move || {
        let mut buf = vec![0u8; 16 * 1024];
        loop {
            match body.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    if tx.send(buf[..n].to_vec()).is_err() {
                        break; // decoder dropped: stop downloading
                    }
                }
                Err(e) => {
                    tracing::debug!("radio stream read: {e}");
                    break;
                }
            }
        }
    })?;
    let title = Arc::new(Mutex::new(None));
    let reader = ChannelReader { rx, buf: Vec::new(), pos: 0 };
    let src: Box<dyn Read + Send + Sync> = if metaint > 0 {
        Box::new(IcyReader { inner: reader, metaint, until_meta: metaint, title: title.clone() })
    } else {
        Box::new(reader)
    };
    Ok((src, hint, title))
}

/// A chunk of decoded audio.
pub struct Chunk<'a> {
    pub format: Format,
    pub samples: &'a [f32],
}

impl Decoder {
    pub fn open(path: &Path) -> Result<Self> {
        let file = File::open(path).with_context(|| format!("opening {}", path.display()))?;
        let mss = MediaSourceStream::new(Box::new(file), Default::default());
        let mut hint = Hint::new();
        if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
            hint.with_extension(ext);
        }
        let format = symphonia::default::get_probe()
            .probe(&hint, mss, FormatOptions::default(), MetadataOptions::default())
            .context("unsupported container")?;
        let track = format.default_track(TrackType::Audio).ok_or_else(|| anyhow!("no audio track"))?;
        let params = track
            .codec_params
            .as_ref()
            .and_then(|p| p.audio())
            .ok_or_else(|| anyhow!("missing audio codec parameters"))?;
        let decoder = symphonia::default::get_codecs()
            .make_audio_decoder(params, &AudioDecoderOptions::default())
            .context("unsupported codec")?;
        let track_id = track.id;
        let source = SourceInfo { codec: decoder.codec_info().short_name.to_string(), bits: params.bits_per_sample, radio: false, capture: false, live: None };
        Ok(Self { inner: Inner::Codec { format, decoder, track_id }, buf: Vec::new(), live_title: None, source })
    }

    /// Open an internet radio stream.
    pub fn open_url(url: &str) -> Result<Self> {
        let (src, hint_ext, title) = open_http(url, 0)?;
        let mss = MediaSourceStream::new(Box::new(ReadOnlySource::new(src)), Default::default());
        let mut hint = Hint::new();
        if let Some(ext) = hint_ext {
            hint.with_extension(ext);
        }
        let format = symphonia::default::get_probe()
            .probe(&hint, mss, FormatOptions::default(), MetadataOptions::default())
            .context("unsupported stream format")?;
        let track = format.default_track(TrackType::Audio).ok_or_else(|| anyhow!("no audio in stream"))?;
        let params = track
            .codec_params
            .as_ref()
            .and_then(|p| p.audio())
            .ok_or_else(|| anyhow!("missing audio codec parameters"))?;
        let decoder = symphonia::default::get_codecs()
            .make_audio_decoder(params, &AudioDecoderOptions::default())
            .context("unsupported stream codec")?;
        let track_id = track.id;
        let source = SourceInfo { codec: decoder.codec_info().short_name.to_string(), bits: params.bits_per_sample, radio: true, capture: false, live: None };
        Ok(Self { inner: Inner::Codec { format, decoder, track_id }, buf: Vec::new(), live_title: Some(title), source })
    }

    /// Decode audio held in memory (an announcement fetched in full). `ext` is a hint
    /// ("mp3", "wav", …) from the content type or the address.
    pub fn open_bytes(bytes: Vec<u8>, ext: Option<&str>) -> Result<Self> {
        let mss = MediaSourceStream::new(Box::new(std::io::Cursor::new(bytes)), Default::default());
        let mut hint = Hint::new();
        if let Some(e) = ext {
            hint.with_extension(e);
        }
        let format = symphonia::default::get_probe()
            .probe(&hint, mss, FormatOptions::default(), MetadataOptions::default())
            .context("not an audio file Hearth can read")?;
        let track = format.default_track(TrackType::Audio).ok_or_else(|| anyhow!("no audio in the file"))?;
        let params = track
            .codec_params
            .as_ref()
            .and_then(|p| p.audio())
            .ok_or_else(|| anyhow!("missing audio codec parameters"))?;
        let decoder = symphonia::default::get_codecs()
            .make_audio_decoder(params, &AudioDecoderOptions::default())
            .context("unsupported codec")?;
        let track_id = track.id;
        let source = SourceInfo { codec: decoder.codec_info().short_name.to_string(), bits: params.bits_per_sample, radio: false, capture: false, live: None };
        Ok(Self { inner: Inner::Codec { format, decoder, track_id }, buf: Vec::new(), live_title: None, source })
    }

    /// The HTTP agent for audio from the network (radio, announcements).
    pub fn http_agent() -> ureq::Agent {
        stream_agent()
    }

    /// Open a live input (a device's system audio or an audio input).
    pub fn open_capture(id: &str) -> Result<Self> {
        let (rx, src) = crate::capture::open(id)?;
        let input = src.kind == crate::capture::SourceKind::Input;
        let source = SourceInfo {
            codec: "capture".into(),
            bits: src.bits.map(u32::from),
            radio: false,
            capture: true,
            live: Some((src.name.clone(), input)),
        };
        let format = src.format;
        Ok(Self { inner: Inner::Pcm { rx, format, started: false, slip: crate::capture::Slip::new(format) }, buf: Vec::new(), live_title: None, source })
    }

    /// Decode the next chunk. `Ok(None)` at end of stream.
    pub fn next_chunk(&mut self) -> Result<Option<Chunk<'_>>> {
        let (format, decoder, track_id) = match &mut self.inner {
            Inner::Codec { format, decoder, track_id } => (format, decoder, *track_id),
            Inner::Pcm { rx, format, started, slip } => {
                // The first audio can take a while: a phone may need the user to allow capture.
                let wait = if *started { STALL_TIMEOUT } else { FIRST_AUDIO_TIMEOUT };
                return match rx.recv_timeout(wait) {
                    Ok(chunk) => {
                        *started = true;
                        self.buf = chunk.samples;
                        slip.process(chunk.at, &mut self.buf);
                        Ok(Some(Chunk { format: *format, samples: &self.buf }))
                    }
                    Err(RecvTimeoutError::Disconnected) => Ok(None),
                    Err(RecvTimeoutError::Timeout) => bail!("live input stopped delivering audio"),
                };
            }
        };
        loop {
            let packet = match format.next_packet() {
                Ok(Some(p)) => p,
                Ok(None) => return Ok(None),
                Err(SymError::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(None),
                Err(SymError::ResetRequired) => return Ok(None),
                Err(e) => return Err(e.into()),
            };
            if packet.track_id != track_id {
                continue;
            }
            match decoder.decode(&packet) {
                Ok(audio) => {
                    let spec = audio.spec();
                    let format = Format { rate: spec.rate(), channels: spec.channels().count() as u16 };
                    audio.copy_to_vec_interleaved(&mut self.buf);
                    if self.buf.is_empty() {
                        continue;
                    }
                    return Ok(Some(Chunk { format, samples: &self.buf }));
                }
                Err(SymError::DecodeError(e)) => {
                    tracing::debug!("decode error (skipping packet): {e}");
                    continue;
                }
                Err(SymError::IoError(_)) => continue,
                Err(e) => return Err(e.into()),
            }
        }
    }

    /// Seek to `secs`. Returns the actual position in seconds.
    pub fn seek(&mut self, secs: f64) -> Result<f64> {
        let Inner::Codec { format, decoder, track_id } = &mut self.inner else { bail!("live input can't seek") };
        let track_id = *track_id;
        let time = Time::try_from_secs_f64(secs.max(0.0)).unwrap_or(Time::ZERO);
        let seeked = format.seek(SeekMode::Accurate, SeekTo::Time { time, track_id: Some(track_id) })?;
        decoder.reset();
        let tb = format.tracks().iter().find(|t| t.id == track_id).and_then(|t| t.time_base);
        Ok(tb.map(|tb| tb.calc_time_saturating(seeked.actual_ts).as_secs_f64()).unwrap_or(secs))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icy_title_and_playlists() {
        assert_eq!(parse_stream_title("StreamTitle='Muse - New Born';StreamUrl='';").as_deref(), Some("Muse - New Born"));
        assert_eq!(parse_stream_title("StreamTitle='';"), None);
        assert_eq!(playlist_target("[playlist]\nNumberOfEntries=1\nFile1=http://s/stream\n").as_deref(), Some("http://s/stream"));
        assert_eq!(playlist_target("#EXTM3U\n#EXTINF:-1,X\nhttps://s/a.mp3\n").as_deref(), Some("https://s/a.mp3"));
    }

    #[test]
    fn icy_reader_strips_metadata() {
        // 4 audio bytes, metadata block (1*16 bytes), 4 audio bytes
        let mut raw = b"abcd".to_vec();
        raw.push(1);
        let mut meta = b"StreamTitle='X';".to_vec();
        meta.resize(16, 0);
        raw.extend(meta);
        raw.extend(b"efgh");
        let title = Arc::new(Mutex::new(None));
        let mut r = IcyReader { inner: &raw[..], metaint: 4, until_meta: 4, title: title.clone() };
        let mut out = Vec::new();
        r.read_to_end(&mut out).unwrap();
        assert_eq!(out, b"abcdefgh");
        assert_eq!(title.lock().as_deref(), Some("X"));
    }
}
