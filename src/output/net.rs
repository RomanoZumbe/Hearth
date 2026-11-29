//! Sink that streams timestamped PCM to a connected `hearth-endpoint`.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::{Result, anyhow};
use crossbeam_channel::Sender;

use super::Sink;
use crate::audio::Format;
use crate::clock::{self, RefClock};
use crate::proto::Msg;

/// Items queued for an endpoint connection's writer thread.
pub enum Outgoing {
    Msg(Msg),
    /// Time response; `t3` is stamped by the writer at send time.
    TimeResp {
        t1: i64,
        t2: i64,
    },
}

pub struct EndpointConn {
    pub id: String,
    pub name: String,
    /// Highest sample rate the endpoint wants (0 = any); higher sources are resampled.
    pub max_rate: u32,
    /// Sample encoding (what the endpoint asked for; a bridge card's can change while it
    /// plays, since endpoints decode every audio message type).
    pub format: parking_lot::Mutex<crate::proto::SampleFormat>,
    /// The web app playing in a browser (Hello `kind: "browser"`).
    pub browser: bool,
    pub tx: Sender<Outgoing>,
    pub alive: AtomicBool,
    /// Latest playback health reported by the endpoint (HEP Status), if it sends any.
    pub status: parking_lot::Mutex<Option<super::SinkStats>>,
}

impl EndpointConn {
    pub fn format(&self) -> crate::proto::SampleFormat {
        *self.format.lock()
    }

    pub fn send(&self, m: Msg) -> Result<()> {
        if !self.alive.load(Ordering::Relaxed) {
            return Err(anyhow!("endpoint {} disconnected", self.name));
        }
        self.tx.send(Outgoing::Msg(m)).map_err(|_| anyhow!("endpoint {} disconnected", self.name))
    }
}

pub struct NetSink {
    conn: Arc<EndpointConn>,
    fmt: Option<Format>,
    /// Rate actually sent (differs from `fmt.rate` when resampling for `max_rate`).
    out_rate: u32,
    resampler: Option<crate::dsp::Linear>,
    resampled: Vec<f32>,
    end_at: i64,
    clock: RefClock,
    /// Frames sent since configure (FLAC frame numbering).
    sent: u64,
}

impl NetSink {
    pub fn new(conn: Arc<EndpointConn>) -> Self {
        Self { conn, fmt: None, out_rate: 0, resampler: None, resampled: Vec::new(), end_at: 0, clock: clock::local(), sent: 0 }
    }
}

impl Sink for NetSink {
    fn configure(&mut self, fmt: Format) -> Result<()> {
        if self.fmt == Some(fmt) {
            return Ok(());
        }
        self.drain();
        let max = self.conn.max_rate;
        self.out_rate = if max > 0 && fmt.rate > max { max } else { fmt.rate };
        self.resampler = (self.out_rate != fmt.rate).then(|| crate::dsp::Linear::new(fmt.rate, self.out_rate, fmt.channels as usize));
        self.conn.send(Msg::Configure { rate: self.out_rate, channels: fmt.channels })?;
        self.fmt = Some(fmt);
        Ok(())
    }

    fn write(&mut self, play_at: i64, samples: &[f32]) -> Result<()> {
        let fmt = self.fmt.ok_or_else(|| anyhow!("not configured"))?;
        self.end_at = play_at + clock::frames_to_ns((samples.len() / fmt.channels as usize) as u64, fmt.rate);
        let data: &[f32] = match &mut self.resampler {
            Some(rs) => {
                self.resampled.clear();
                rs.process(samples, fmt.channels as usize, &mut self.resampled);
                &self.resampled
            }
            None => samples,
        };
        let ch = fmt.channels;
        let msg = self.conn.format().message_with(play_at, data, ch, self.out_rate, self.sent);
        self.sent += (data.len() / ch.max(1) as usize) as u64;
        self.conn.send(msg)
    }

    fn bit_perfect(&self) -> bool {
        // The endpoint reports whether its card took the stream as is (bridges do).
        self.resampler.is_none() && self.conn.status.lock().and_then(|s| s.bit_perfect) != Some(false)
    }

    fn signal_steps(&self) -> Vec<crate::signalpath::Step> {
        use crate::proto::SampleFormat;
        use crate::signalpath::{Step, resample_step};
        let mut v = Vec::new();
        if let (Some(f), true) = (self.fmt, self.resampler.is_some()) {
            v.push(resample_step(f.rate, self.out_rate));
        }
        let fmt = match self.conn.format() {
            SampleFormat::F32 => "32-bit float",
            SampleFormat::S24 => "24-bit PCM",
            SampleFormat::S16 => "16-bit PCM",
            SampleFormat::Flac => "FLAC, lossless 24-bit",
        };
        if self.conn.browser {
            v.push(Step::new("transport", None, format!("Hearth web stream · {fmt}")).detail("timestamped audio over a WebSocket, played in sync by the browser"));
        } else {
            v.push(Step::new("transport", None, format!("Hearth network stream · {fmt}")).detail("timestamped audio, played in sync by the endpoint"));
        }
        // What the remote card does with it, when the endpoint says (bridges report this).
        if let Some(st) = *self.conn.status.lock() {
            if let Some(r) = st.device_rate.filter(|r| *r != self.out_rate && st.bit_perfect == Some(false)) {
                v.push(resample_step(self.out_rate, r).detail("on the endpoint: its sound card doesn't accept the stream's rate"));
            }
        }
        v
    }

    fn stats(&self) -> super::SinkStats {
        self.conn.status.lock().unwrap_or_default()
    }

    fn output_bits(&self) -> Option<u16> {
        use crate::proto::SampleFormat;
        match self.conn.format() {
            SampleFormat::F32 => None,
            SampleFormat::S24 | SampleFormat::Flac => Some(24),
            SampleFormat::S16 => Some(16),
        }
    }

    fn flush(&mut self) {
        self.end_at = 0;
        let _ = self.conn.send(Msg::Flush);
    }

    fn drain(&mut self) {
        if self.end_at != 0 {
            clock::sleep_until(&self.clock, self.end_at + 50_000_000);
            self.end_at = 0;
        }
    }
}
