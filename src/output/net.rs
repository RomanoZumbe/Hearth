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
    end_at: i64,
    clock: RefClock,
}

impl NetSink {
    pub fn new(conn: Arc<EndpointConn>) -> Self {
        Self { conn, fmt: None, end_at: 0, clock: clock::local() }
    }
}

impl Sink for NetSink {
    fn configure(&mut self, fmt: Format) -> Result<()> {
        if self.fmt == Some(fmt) {
            return Ok(());
        }
        self.drain();
        self.conn.send(Msg::Configure { rate: fmt.rate, channels: fmt.channels })?;
        self.fmt = Some(fmt);
        Ok(())
    }

    fn write(&mut self, play_at: i64, samples: &[f32]) -> Result<()> {
        let fmt = self.fmt.ok_or_else(|| anyhow!("not configured"))?;
        self.end_at = play_at + clock::frames_to_ns((samples.len() / fmt.channels as usize) as u64, fmt.rate);
        self.conn.send(Msg::Audio { play_at, samples: samples.to_vec() })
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
