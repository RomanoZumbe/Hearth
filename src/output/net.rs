//! Sink that streams timestamped PCM to a connected `hearth-endpoint`.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use anyhow::{anyhow, Result};
use crossbeam_channel::Sender;

use super::Sink;
use crate::audio::Format;
use crate::clock::{self, RefClock};
use crate::proto::Msg;

/// Items queued for an endpoint connection's writer thread.
pub enum Outgoing {
    Msg(Msg),
    /// Time response; `t3` is stamped by the writer at send time.
    TimeResp { t1: i64, t2: i64 },
}

pub struct EndpointConn {
    pub id: String,
    pub name: String,
    /// Highest sample rate the endpoint wants (0 = any); higher sources are resampled.
    pub max_rate: u32,
    pub tx: Sender<Outgoing>,
    pub alive: AtomicBool,
}

impl EndpointConn {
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
}

impl NetSink {
    pub fn new(conn: Arc<EndpointConn>) -> Self {
        Self { conn, fmt: None, out_rate: 0, resampler: None, resampled: Vec::new(), end_at: 0, clock: clock::local() }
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
        let data = match &mut self.resampler {
            Some(rs) => {
                self.resampled.clear();
                rs.process(samples, fmt.channels as usize, &mut self.resampled);
                self.resampled.clone()
            }
            None => samples.to_vec(),
        };
        self.conn.send(Msg::Audio { play_at, samples: data })
    }

    fn bit_perfect(&self) -> bool {
        self.resampler.is_none()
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
