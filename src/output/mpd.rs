//! Sink for MPD players: PCM goes out as a live 24-bit WAV stream that MPD fetches over HTTP.

use std::sync::Arc;

use anyhow::Result;

use super::Sink;
use crate::audio::Format;
use crate::clock::{self, RefClock};
use crate::dsp::{map_channels, to_s24le};
use crate::mpd::{MpdCtl, MpdPlayer};
use crate::stream::Session;

/// MPD's decoder/output buffering plus the ALSA buffer, played out after the stream ends.
const PLAYER_LATENCY_NS: i64 = 1_500_000_000;
const OUT_CHANNELS: u16 = 2;
const BITS: u16 = 24;

pub struct MpdSink {
    player: Arc<MpdPlayer>,
    clock: RefClock,
    src: Option<Format>,
    session: Option<Arc<Session>>,
    mapped: Vec<f32>,
    bytes: Vec<u8>,
    end_at: i64,
    /// Stream restarts by the device in earlier sessions of this sink.
    restarts_done: u64,
    /// Where the player really is (group sync), and the flag that ends its position poller.
    sync: Arc<crate::devsync::DevSync>,
    poll_stop: Option<Arc<std::sync::atomic::AtomicBool>>,
    /// Audio in the current stream so far (ns), inserted silence included.
    pushed_ns: i64,
}

impl MpdSink {
    pub fn new(player: Arc<MpdPlayer>) -> Self {
        let sync = crate::devsync::for_output(&crate::mpd::output_id_for(&player.addr), crate::devsync::Method::Position);
        Self { player, clock: clock::local(), src: None, session: None, mapped: Vec::new(), bytes: Vec::new(), end_at: 0, restarts_done: 0, sync, poll_stop: None, pushed_ns: 0 }
    }

    fn end_session(&mut self) {
        if let Some(stop) = self.poll_stop.take() {
            stop.store(true, std::sync::atomic::Ordering::Relaxed);
            self.sync.stop();
        }
        if let Some(s) = self.session.take() {
            self.restarts_done += s.restarts.load(std::sync::atomic::Ordering::Relaxed);
            self.player.hub.remove(&s.id);
        }
    }
}

impl Sink for MpdSink {
    fn configure(&mut self, fmt: Format) -> Result<()> {
        if self.src != Some(fmt) {
            self.drain();
            self.src = Some(fmt);
        }
        Ok(())
    }

    fn write(&mut self, play_at: i64, samples: &[f32]) -> Result<()> {
        let src = self.src.expect("configured");
        if self.session.is_none() {
            // MPD and the DAC negotiate the rate themselves; send the source rate unchanged.
            let session = self.player.hub.create(src.rate, OUT_CHANNELS, BITS);
            self.player.send(MpdCtl::Play { url: format!("{}/stream/{}.wav", self.player.base_url, session.id) });
            self.session = Some(session);
            // measure where the player really is in this stream
            self.pushed_ns = 0;
            self.sync.start(play_at);
            let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
            crate::mpd::poll_position(self.player.clone(), self.sync.clone(), stop.clone());
            self.poll_stop = Some(stop);
        }
        let mut data = samples;
        if src.channels != OUT_CHANNELS {
            map_channels(data, src.channels as usize, OUT_CHANNELS as usize, &mut self.mapped);
            data = &self.mapped;
        }
        self.bytes.clear();
        to_s24le(data, &mut self.bytes);
        if let Some(s) = &self.session {
            s.push(&self.bytes);
        }
        self.end_at = play_at + clock::frames_to_ns((samples.len() / src.channels as usize) as u64, src.rate);
        self.pushed_ns += clock::frames_to_ns((samples.len() / src.channels as usize) as u64, src.rate);
        Ok(())
    }

    fn flush(&mut self) {
        if self.session.is_some() {
            self.end_session();
            self.player.send(MpdCtl::Stop);
        }
        self.end_at = 0;
    }

    fn drain(&mut self) {
        if self.session.is_some() {
            self.end_session();
            if self.end_at != 0 {
                clock::sleep_until(&self.clock, self.end_at + PLAYER_LATENCY_NS);
            }
        }
        self.end_at = 0;
    }

    fn bit_perfect(&self) -> bool {
        self.src.is_some_and(|s| s.channels == OUT_CHANNELS)
    }

    fn insert_silence(&mut self, ns: i64) {
        let (Some(src), Some(s)) = (self.src, &self.session) else { return };
        let frames = clock::ns_to_frames(ns.max(0), src.rate) as usize;
        s.push(&vec![0u8; frames * OUT_CHANNELS as usize * (BITS as usize / 8)]);
        self.end_at += clock::frames_to_ns(frames as u64, src.rate);
        self.sync.correct(self.pushed_ns, ns);
        self.pushed_ns += clock::frames_to_ns(frames as u64, src.rate);
    }

    fn stream_pos_ns(&self) -> Option<i64> {
        self.session.as_ref().map(|_| self.pushed_ns)
    }

    fn signal_steps(&self) -> Vec<crate::signalpath::Step> {
        use crate::signalpath::{Step, channels_step};
        let mut v = Vec::new();
        if let Some(src) = self.src {
            if src.channels != OUT_CHANNELS {
                v.push(channels_step(src.channels, OUT_CHANNELS));
            }
        }
        v.push(Step::new("transport", None, format!("MPD stream · WAV {BITS}-bit")).detail("the player buffers the stream; its DAC settles the rate"));
        v
    }

    fn output_bits(&self) -> Option<u16> {
        Some(BITS)
    }

    fn stats(&self) -> crate::output::SinkStats {
        let current = self.session.as_ref().map_or(0, |s| s.restarts.load(std::sync::atomic::Ordering::Relaxed));
        crate::output::SinkStats { interruptions: self.restarts_done + current, ..Default::default() }
    }
}

impl Drop for MpdSink {
    fn drop(&mut self) {
        self.flush();
    }
}
