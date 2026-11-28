//! Sinks for UPnP/DLNA renderers (Sonos etc.). PCM is served as a live WAV stream from
//! Hearth's HTTP server and the renderer is told to play that URL.
//!
//! Renderers buffer audio themselves and don't follow Hearth's clock, so they aren't
//! sample-synced with Hearth's own outputs. Several Sonos speakers in one zone are grouped
//! natively instead: one coordinator receives the stream and the others join it with
//! `x-rincon:`, so Sonos keeps them in sync itself.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use anyhow::Result;

use super::{Output, Sink};
use crate::audio::Format;
use crate::clock::{self, RefClock};
use crate::dsp::{map_channels, to_s16le, to_s24le, Linear};
use crate::stream::Session;
use crate::upnp::{Controller, Ctl, Renderer};

/// Rough allowance for the renderer's own buffer when a stream ends.
const RENDERER_LATENCY_NS: i64 = 2_500_000_000;
const OUT_CHANNELS: u16 = 2;

fn controller(o: &Output) -> Option<Arc<Controller>> {
    o.device.clone()?.downcast::<Controller>().ok()
}

/// If every output is a Sonos speaker: the coordinator to play on and the followers that
/// join it (same choice as [`open_zone`]).
pub fn sonos_group(outputs: &[Arc<Output>]) -> Option<(Arc<Controller>, Vec<Arc<Controller>>)> {
    let ctls: Vec<Arc<Controller>> = outputs.iter().filter_map(|o| controller(o).filter(|c| c.renderer.is_sonos)).collect();
    if ctls.is_empty() || ctls.len() != outputs.len() {
        return None;
    }
    let coord = ctls
        .iter()
        .find(|c| ctls.iter().any(|o| o.renderer.udn != c.renderer.udn && o.renderer.coordinator.as_deref() == Some(&c.renderer.udn)))
        .or_else(|| ctls.iter().find(|c| !c.renderer.is_soundbar))
        .unwrap_or(&ctls[0])
        .clone();
    let followers = ctls.into_iter().filter(|c| c.renderer.udn != coord.renderer.udn).collect();
    Some((coord, followers))
}

pub fn is_sonos(o: &Output) -> bool {
    controller(o).is_some_and(|c| c.renderer.is_sonos)
}

/// Plan sinks for a zone: independent streams, except that two or more Sonos speakers share
/// one stream through a coordinator.
pub fn open_zone(outputs: &[Arc<Output>]) -> Vec<(Arc<Output>, Result<Box<dyn Sink>>)> {
    let sonos: Vec<(usize, Arc<Controller>)> = outputs
        .iter()
        .enumerate()
        .filter_map(|(i, o)| controller(o).filter(|c| c.renderer.is_sonos).map(|c| (i, c)))
        .collect();
    if sonos.len() < 2 {
        return outputs.iter().map(|o| (o.clone(), o.open())).collect();
    }

    // Coordinator: a speaker that already coordinates another member, else the first that
    // isn't a soundbar, else the first.
    let ids: Vec<&str> = sonos.iter().map(|(_, c)| c.renderer.udn.as_str()).collect();
    let coord = sonos
        .iter()
        .find(|(_, c)| sonos.iter().any(|(_, o)| o.renderer.udn != c.renderer.udn && o.renderer.coordinator.as_deref() == Some(&c.renderer.udn)))
        .or_else(|| sonos.iter().find(|(_, c)| !c.renderer.is_soundbar))
        .unwrap_or(&sonos[0])
        .clone();
    let followers: Vec<Arc<Controller>> = sonos.iter().filter(|(i, _)| *i != coord.0).map(|(_, c)| c.clone()).collect();
    tracing::info!("Sonos group of {}: coordinator {} ({})", ids.len(), coord.1.renderer.name, coord.1.renderer.udn);

    let group_active = Arc::new(AtomicBool::new(false));
    outputs
        .iter()
        .enumerate()
        .map(|(i, o)| {
            let sink: Result<Box<dyn Sink>> = if i == coord.0 {
                let mut s = UpnpSink::new(coord.1.clone(), followers.clone());
                s.group_active = group_active.clone();
                Ok(Box::new(s))
            } else if let Some((_, c)) = sonos.iter().find(|(j, _)| *j == i) {
                Ok(Box::new(FollowerSink { ctl: c.clone(), group_active: group_active.clone() }))
            } else {
                o.open()
            };
            (o.clone(), sink)
        })
        .collect()
}

/// The watchdog's timing: first look after the stream started (and after a restart), how
/// often it looks, and how many restarts within the window before it gives up.
const WATCH_GRACE_SECS: u64 = 8;
const WATCH_EVERY_SECS: u64 = 3;
const WATCH_MAX_RESTARTS: usize = 3;
const WATCH_WINDOW_SECS: u64 = 300;

fn stop_flag_clone(f: &Option<Arc<AtomicBool>>) -> Arc<AtomicBool> {
    f.clone().unwrap_or_else(|| Arc::new(AtomicBool::new(true)))
}

pub struct UpnpSink {
    ctl: Arc<Controller>,
    followers: Vec<Arc<Controller>>,
    /// Set once a grouped stream has started, so followers know they were joined by us.
    group_active: Arc<AtomicBool>,
    clock: RefClock,
    src: Option<Format>,
    session: Option<Arc<Session>>,
    out_rate: u32,
    bits: u16,
    resampler: Option<Linear>,
    mapped: Vec<f32>,
    resampled: Vec<f32>,
    bytes: Vec<u8>,
    /// Stream restarts by the device in earlier sessions of this sink.
    restarts_done: u64,
    end_at: i64,
    /// Where the speaker really is (group sync), and the flag that ends its position poller.
    sync: Arc<crate::devsync::DevSync>,
    poll_stop: Option<Arc<AtomicBool>>,
    /// Audio in the current stream so far (ns), inserted silence included.
    pushed_ns: i64,
    /// Set by the watchdog when the speaker left Hearth's stream for good (another source
    /// took it over, or restarting it failed): the next write fails, so the zone sees it.
    lost: Arc<std::sync::Mutex<Option<String>>>,
    /// Restarts of a speaker that had stopped on its own, in this sink.
    recoveries: Arc<std::sync::atomic::AtomicU64>,
}

impl UpnpSink {
    pub fn new(ctl: Arc<Controller>, followers: Vec<Arc<Controller>>) -> Self {
        // A group can only go as high as its least capable member.
        let all_24 = ctl.renderer.supports_24bit && followers.iter().all(|f| f.renderer.supports_24bit);
        let sync = crate::devsync::for_output(&crate::upnp::output_id_for(&ctl.renderer.udn), crate::devsync::Method::Ticks);
        Self {
            ctl,
            followers,
            group_active: Arc::new(AtomicBool::new(false)),
            clock: clock::local(),
            src: None,
            session: None,
            out_rate: 0,
            bits: if all_24 { 24 } else { 16 },
            resampler: None,
            mapped: Vec::new(),
            resampled: Vec::new(),
            bytes: Vec::new(),
            end_at: 0, restarts_done: 0,
            sync,
            poll_stop: None,
            pushed_ns: 0,
            lost: Arc::new(std::sync::Mutex::new(None)),
            recoveries: Arc::new(std::sync::atomic::AtomicU64::new(0)),
        }
    }

    /// Read the speaker's position while it plays this stream (aimed at its second ticks).
    fn start_polling(&mut self, frame0: i64) {
        self.pushed_ns = 0;
        self.sync.start(frame0);
        let stop = Arc::new(AtomicBool::new(false));
        self.poll_stop = Some(stop.clone());
        let (ctl, sync) = (self.ctl.clone(), self.sync.clone());
        let _ = std::thread::Builder::new().name("upnp-pos".into()).spawn(move || {
            while !stop.load(Ordering::Relaxed) {
                let at = sync.next_tick_poll(clock::now_ns());
                // sleep in short steps so a stop ends the thread soon
                while !stop.load(Ordering::Relaxed) && clock::now_ns() < at {
                    std::thread::sleep(std::time::Duration::from_nanos(((at - clock::now_ns()).clamp(0, 50_000_000)) as u64));
                }
                if stop.load(Ordering::Relaxed) {
                    break;
                }
                let sent = clock::now_ns();
                let Ok((ms, fraction)) = ctl.rel_time() else {
                    // no position from this renderer: ask again in a second, not at full rate
                    for _ in 0..20 {
                        if stop.load(Ordering::Relaxed) {
                            break;
                        }
                        std::thread::sleep(std::time::Duration::from_millis(50));
                    }
                    continue;
                };
                let recv = clock::now_ns();
                if fraction {
                    sync.add_position(sent, recv, ms as i64 * 1_000_000);
                } else {
                    sync.add_ticks(sent, recv, (ms / 1000) as i64);
                }
            }
        });
        self.start_watchdog(stop_flag_clone(&self.poll_stop));
    }

    /// Watch that the speaker keeps playing this stream. A speaker that runs dry (a Wi-Fi
    /// hiccup, a slow network) may simply stop and never ask for the stream again, while
    /// Hearth goes on "playing" into the void. Every few seconds the watchdog asks for the
    /// transport state; a speaker that stopped while still set to this stream is told to play
    /// again (it fetches the stream anew and resumes where it left off), a few times at most.
    /// A speaker now set to something else was taken over by another app: the output is
    /// reported lost instead of fighting over it.
    fn start_watchdog(&self, stop: Arc<AtomicBool>) {
        let Some(session) = self.session.clone() else { return };
        let (ctl, lost, recoveries) = (self.ctl.clone(), self.lost.clone(), self.recoveries.clone());
        let _ = std::thread::Builder::new().name("upnp-watch".into()).spawn(move || {
            let sleep = |secs: u64| {
                for _ in 0..secs * 10 {
                    if stop.load(Ordering::Relaxed) {
                        return false;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(100));
                }
                !stop.load(Ordering::Relaxed)
            };
            // let the speaker start (and a group form) before judging it
            if !sleep(WATCH_GRACE_SECS) {
                return;
            }
            let mut recent: std::collections::VecDeque<std::time::Instant> = std::collections::VecDeque::new();
            let mut stopped_seen = 0u32;
            while sleep(WATCH_EVERY_SECS) {
                let Ok((transport, uri)) = ctl.transport_and_uri() else { continue };
                if transport.is_empty() {
                    continue; // a renderer that doesn't say: nothing to watch
                }
                let ours = uri.contains(&session.id);
                if !uri.is_empty() && !ours {
                    tracing::warn!("{}: now playing something else ({uri}); leaving it alone", ctl.renderer.name);
                    *lost.lock().unwrap() = Some(format!("{} was switched to another source", ctl.renderer.name));
                    return;
                }
                if transport != "STOPPED" {
                    stopped_seen = 0;
                    continue;
                }
                // two looks in a row, so a track change or a momentary state isn't mistaken
                stopped_seen += 1;
                if stopped_seen < 2 {
                    continue;
                }
                stopped_seen = 0;
                let now = std::time::Instant::now();
                while recent.front().is_some_and(|t| now.duration_since(*t) > std::time::Duration::from_secs(WATCH_WINDOW_SECS)) {
                    recent.pop_front();
                }
                if recent.len() >= WATCH_MAX_RESTARTS {
                    tracing::warn!("{}: keeps stopping on its own ({} restarts in {} min); giving up", ctl.renderer.name, recent.len(), WATCH_WINDOW_SECS / 60);
                    *lost.lock().unwrap() = Some(format!("{} keeps stopping (network too slow or unstable?)", ctl.renderer.name));
                    return;
                }
                recent.push_back(now);
                recoveries.fetch_add(1, Ordering::Relaxed);
                tracing::warn!("{}: stopped playing Hearth's stream on its own; starting it again", ctl.renderer.name);
                ctl.send(Ctl::Transport("Play"));
                if !sleep(WATCH_GRACE_SECS) {
                    return;
                }
            }
        });
    }

    fn start_session(&mut self, src: Format) {
        let max = self.ctl.renderer.max_rate();
        self.out_rate = src.rate.min(max);
        self.resampler = (self.out_rate != src.rate).then(|| Linear::new(src.rate, self.out_rate, OUT_CHANNELS as usize));
        let session = self.ctl.hub.create(self.out_rate, OUT_CHANNELS, self.bits);
        let url = format!("{}/stream/{}.wav", self.ctl.base_url, session.id);
        let title = "Hearth".to_string();
        if self.ctl.renderer.is_sonos {
            let followers: Vec<Renderer> = self.followers.iter().map(|f| f.renderer.clone()).collect();
            if !followers.is_empty() {
                self.group_active.store(true, Ordering::Relaxed);
            }
            self.ctl.send(Ctl::PlayGroup { url, title, followers });
        } else {
            self.ctl.send(Ctl::Play { url, title });
        }
        self.session = Some(session);
    }

    /// End the current stream: the device gets EOF and plays out what it has buffered.
    fn end_session(&mut self) {
        if let Some(stop) = self.poll_stop.take() {
            stop.store(true, Ordering::Relaxed);
            self.sync.stop();
        }
        if let Some(s) = self.session.take() {
            self.restarts_done += s.restarts.load(std::sync::atomic::Ordering::Relaxed);
            self.ctl.hub.remove(&s.id);
        }
    }
}

impl Sink for UpnpSink {
    fn configure(&mut self, fmt: Format) -> Result<()> {
        if self.src != Some(fmt) {
            self.drain();
            self.src = Some(fmt);
        }
        Ok(())
    }

    fn write(&mut self, play_at: i64, samples: &[f32]) -> Result<()> {
        let lost = self.lost.lock().unwrap().take();
        if let Some(why) = lost {
            self.end_session();
            anyhow::bail!("{why}");
        }
        let src = self.src.expect("configured");
        if self.session.is_none() {
            self.start_session(src);
            self.start_polling(play_at);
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
        if self.bits == 24 {
            to_s24le(data, &mut self.bytes);
        } else {
            to_s16le(data, &mut self.bytes);
        }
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
            self.ctl.send(Ctl::Stop); // stopping the coordinator stops the whole Sonos group
        }
        self.end_at = 0;
    }

    fn insert_silence(&mut self, ns: i64) {
        let Some(s) = &self.session else { return };
        let frames = clock::ns_to_frames(ns.max(0), self.out_rate) as usize;
        s.push(&vec![0u8; frames * OUT_CHANNELS as usize * (self.bits as usize / 8)]);
        self.end_at += clock::frames_to_ns(frames as u64, self.out_rate);
        self.sync.correct(self.pushed_ns, ns);
        self.pushed_ns += clock::frames_to_ns(frames as u64, self.out_rate);
    }

    fn stream_pos_ns(&self) -> Option<i64> {
        self.session.as_ref().map(|_| self.pushed_ns)
    }

    fn drain(&mut self) {
        if self.session.is_some() {
            self.end_session();
            if self.end_at != 0 {
                clock::sleep_until(&self.clock, self.end_at + RENDERER_LATENCY_NS);
            }
        }
        self.end_at = 0;
    }

    fn bit_perfect(&self) -> bool {
        self.resampler.is_none() && self.src.is_some_and(|s| s.channels == OUT_CHANNELS)
    }

    fn signal_steps(&self) -> Vec<crate::signalpath::Step> {
        use crate::signalpath::{channels_step, resample_step, Step};
        let mut v = Vec::new();
        if let Some(src) = self.src {
            if src.channels != OUT_CHANNELS {
                v.push(channels_step(src.channels, OUT_CHANNELS));
            }
            if self.resampler.is_some() {
                v.push(resample_step(src.rate, self.out_rate));
            }
        }
        let kind = if self.ctl.renderer.is_sonos { "Sonos stream" } else { "UPnP/DLNA stream" };
        let mut t = Step::new("transport", None, format!("{kind} · WAV {}-bit", self.bits)).detail("the speaker buffers the stream and plays it on its own clock");
        if !self.followers.is_empty() {
            t = t.detail(format!("the speaker buffers the stream and plays it on its own clock; {} more speaker(s) join it", self.followers.len()));
        }
        v.push(t);
        v
    }

    fn output_bits(&self) -> Option<u16> {
        Some(self.bits)
    }

    fn stats(&self) -> crate::output::SinkStats {
        let current = self.session.as_ref().map_or(0, |s| s.restarts.load(std::sync::atomic::Ordering::Relaxed));
        crate::output::SinkStats { interruptions: self.restarts_done + current + self.recoveries.load(Ordering::Relaxed), ..Default::default() }
    }
}

impl Drop for UpnpSink {
    fn drop(&mut self) {
        self.flush();
    }
}

/// A Sonos speaker that plays through its group coordinator: it receives no audio of its own.
struct FollowerSink {
    ctl: Arc<Controller>,
    group_active: Arc<AtomicBool>,
}

impl Sink for FollowerSink {
    fn signal_steps(&self) -> Vec<crate::signalpath::Step> {
        vec![crate::signalpath::Step::new("transport", None, "Joined to the group coordinator").detail("receives the coordinator's stream; Sonos keeps grouped speakers in sync")]
    }
    fn configure(&mut self, _fmt: Format) -> Result<()> {
        Ok(())
    }
    fn write(&mut self, _play_at: i64, _samples: &[f32]) -> Result<()> {
        Ok(())
    }
    fn flush(&mut self) {}
    fn drain(&mut self) {}
}

impl Drop for FollowerSink {
    fn drop(&mut self) {
        // Leaving the Hearth zone: undo the Sonos grouping, but only if Hearth created it.
        if self.group_active.load(Ordering::Relaxed) {
            self.ctl.send(Ctl::Standalone);
        }
    }
}
