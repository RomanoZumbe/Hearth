//! File decoding to interleaved f32 PCM.

use std::fs::File;
use std::path::Path;

use anyhow::{anyhow, Context, Result};
use symphonia::core::codecs::audio::{AudioDecoder, AudioDecoderOptions};
use symphonia::core::errors::Error as SymError;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, FormatReader, SeekMode, SeekTo, TrackType};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::units::Time;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Format {
    pub rate: u32,
    pub channels: u16,
}

pub struct Decoder {
    format: Box<dyn FormatReader>,
    decoder: Box<dyn AudioDecoder>,
    track_id: u32,
    buf: Vec<f32>,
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
        Ok(Self { format, decoder, track_id, buf: Vec::new() })
    }

    /// Decode the next chunk. `Ok(None)` at end of stream.
    pub fn next_chunk(&mut self) -> Result<Option<Chunk<'_>>> {
        loop {
            let packet = match self.format.next_packet() {
                Ok(Some(p)) => p,
                Ok(None) => return Ok(None),
                Err(SymError::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(None),
                Err(SymError::ResetRequired) => return Ok(None),
                Err(e) => return Err(e.into()),
            };
            if packet.track_id != self.track_id {
                continue;
            }
            match self.decoder.decode(&packet) {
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
        let time = Time::try_from_secs_f64(secs.max(0.0)).unwrap_or(Time::ZERO);
        let seeked = self
            .format
            .seek(SeekMode::Accurate, SeekTo::Time { time, track_id: Some(self.track_id) })?;
        self.decoder.reset();
        let tb = self.format.tracks().iter().find(|t| t.id == self.track_id).and_then(|t| t.time_base);
        Ok(tb.map(|tb| tb.calc_time_saturating(seeked.actual_ts).as_secs_f64()).unwrap_or(secs))
    }
}
