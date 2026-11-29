//! Sink for Home Assistant media players (Home Assistant plan, phase 5): PCM goes out as a
//! live 16-bit WAV stream at up to 48 kHz (what the widest range of players takes), and HA is
//! told `media_player.play_media` with its address. The player buffers on its own, like MPD
//! and UPnP renderers, so it isn't sample-synced; its position reports feed devsync.

use std::sync::Arc;

use anyhow::Result;

use super::Sink;
use crate::audio::Format;
use crate::clock::{self, RefClock};
use crate::dsp::{Linear, map_channels, to_s16le};
use crate::homeassistant::{Cmd, HaPlayer};
use crate::stream::Session;

/// What the player buffers and plays out after the stream ends.
const PLAYER_LATENCY_NS: i64 = 2_000_000_000;
const OUT_CHANNELS: u16 = 2;
const BITS: u16 = 16;
const MAX_RATE: u32 = 48_000;

pub struct HaSink {
    player: Arc<HaPlayer>,
    clock: RefClock,
    src: Option<Format>,
    session: Option<Arc<Session>>,
    out_rate: u32,
    resampler: Option<Linear>,
    mapped: Vec<f32>,
    resampled: Vec<f32>,
    bytes: Vec<u8>,
    end_at: i64,
    restarts_done: u64,
    pushed_ns: i64,
}

impl HaSink {
    pub fn new(player: Arc<HaPlayer>) -> Self {
        Self {
            player,
            clock: clock::local(),
            src: None,
            session: None,
            out_rate: 0,
            resampler: None,
            mapped: Vec::new(),
            resampled: Vec::new(),
            bytes: Vec::new(),
            end_at: 0,
            restarts_done: 0,
            pushed_ns: 0,
        }
    }

    fn end_session(&mut self) {
        if let Some(s) = self.session.take() {
            self.restarts_done += s.restarts.load(std::sync::atomic::Ordering::Relaxed);
            self.player.hub.remove(&s.id);
            self.player.sync.stop();
        }
    }
}

impl Sink for HaSink {
    fn configure(&mut self, fmt: Format) -> Result<()> {
        if self.src != Some(fmt) {
            self.drain();
            self.src = Some(fmt);
        }
        Ok(())
    }

    fn write(&mut self, play_at: i64, samples: &[f32]) -> Result<()> {
        // another app took the player over: let the zone know, don't fight for it
        let lost = self.player.lost.lock().take();
        if let Some(why) = lost {
            self.end_session();
            anyhow::bail!("{why}");
        }
        let src = self.src.expect("configured");
        if self.session.is_none() {
            self.out_rate = src.rate.min(MAX_RATE);
            self.resampler = (self.out_rate != src.rate).then(|| Linear::new(src.rate, self.out_rate, OUT_CHANNELS as usize));
            let session = self.player.hub.create(self.out_rate, OUT_CHANNELS, BITS);
            self.player.send(Cmd::Play { url: format!("{}/stream/{}.wav", self.player.stream_base, session.id) });
            self.session = Some(session);
            self.pushed_ns = 0;
            self.player.sync.start(play_at);
        }
        let mut data = samples;
        if src.channels != OUT_CHANNELS {
            map_channels(data, src.channels as usize, OUT_CHANNELS as usize, &mut self.mapped);
            data = &self.mapped;
        }
        if let Some(rs) = &mut self.resampler {
            self.resampled.clear();
            rs.process(data, OUT_CHANNELS as usize, &mut self.resampled);
            data = &self.resampled;
        }
        self.bytes.clear();
        to_s16le(data, &mut self.bytes);
        if let Some(s) = &self.session {
            s.push(&self.bytes);
        }
        let ns = clock::frames_to_ns((samples.len() / src.channels as usize) as u64, src.rate);
        self.end_at = play_at + ns;
        self.pushed_ns += ns;
        Ok(())
    }

    fn flush(&mut self) {
        if self.session.is_some() {
            self.end_session();
            self.player.send(Cmd::Stop);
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
        false
    }

    fn insert_silence(&mut self, ns: i64) {
        let Some(s) = &self.session else { return };
        let frames = clock::ns_to_frames(ns.max(0), self.out_rate) as usize;
        s.push(&vec![0u8; frames * OUT_CHANNELS as usize * (BITS as usize / 8)]);
        self.end_at += clock::frames_to_ns(frames as u64, self.out_rate);
        self.player.sync.correct(self.pushed_ns, ns);
        self.pushed_ns += clock::frames_to_ns(frames as u64, self.out_rate);
    }

    fn stream_pos_ns(&self) -> Option<i64> {
        self.session.as_ref().map(|_| self.pushed_ns)
    }

    fn signal_steps(&self) -> Vec<crate::signalpath::Step> {
        use crate::signalpath::{Step, channels_step, resample_step};
        let mut v = Vec::new();
        if let Some(src) = self.src {
            if src.channels != OUT_CHANNELS {
                v.push(channels_step(src.channels, OUT_CHANNELS));
            }
            if self.resampler.is_some() {
                v.push(resample_step(src.rate, self.out_rate));
            }
        }
        v.push(Step::new("transport", None, format!("Home Assistant player · WAV {BITS}-bit")).detail("Home Assistant tells the player to fetch the stream; it buffers it and plays on its own clock"));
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

impl Drop for HaSink {
    fn drop(&mut self) {
        self.flush();
    }
}
