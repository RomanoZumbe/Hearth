//! Per-zone player thread: decodes the queue gaplessly and fans timestamped PCM out to every
//! output in the zone. All outputs play against the same reference clock, which keeps grouped
//! outputs in sync.

use std::collections::VecDeque;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, RecvTimeoutError};
use parking_lot::Mutex;

use super::{Cmd, PlayState, QueueItem, Repeat, StreamInfo, ZoneState};
use crate::audio::{Decoder, Format};
use crate::clock;
use crate::events::{Event, EventTx};
use crate::output::{Output, Sink};

/// How far ahead of its play time audio may be sent to sinks, beyond the lead time.
const AHEAD_NS: i64 = 500_000_000;

struct OpenSink {
    output: Arc<Output>,
    sink: Box<dyn Sink>,
    failed: bool,
}

/// Where in the written stream each track starts, so the audible track and position can be
/// derived from the clock even while the next track is already being decoded.
struct Segment {
    index: usize,
    start_frame: u64,
    base_secs: f64,
}

pub(super) struct Player {
    zone_id: String,
    state: Arc<Mutex<ZoneState>>,
    rx: Receiver<Cmd>,
    events: EventTx,
    lead_ns: i64,
    sinks: Vec<OpenSink>,
    decoder: Option<Decoder>,
    decode_index: Option<usize>,
    /// Position (s) for the first chunk of the freshly opened decoder; `None` once placed.
    pending_segment: Option<f64>,
    segments: VecDeque<Segment>,
    format: Option<Format>,
    /// Reference time of frame 0 of the current stream; `None` until the first chunk.
    stream_start: Option<i64>,
    written: u64,
    pcm: Vec<f32>,
    pcm_format: Option<Format>,
    scaled: Vec<f32>,
    last_emit: Instant,
}

impl Player {
    pub(super) fn new(
        zone_id: String,
        state: Arc<Mutex<ZoneState>>,
        rx: Receiver<Cmd>,
        events: EventTx,
        lead_ns: i64,
    ) -> Self {
        Self {
            zone_id,
            state,
            rx,
            events,
            lead_ns,
            sinks: Vec::new(),
            decoder: None,
            decode_index: None,
            pending_segment: None,
            segments: VecDeque::new(),
            format: None,
            stream_start: None,
            written: 0,
            pcm: Vec::new(),
            pcm_format: None,
            scaled: Vec::new(),
            last_emit: Instant::now(),
        }
    }

    pub(super) fn run(mut self) {
        let outputs = self.state.lock().outputs.clone();
        self.open_sinks(outputs);
        loop {
            let playing = self.state.lock().play_state == PlayState::Playing;
            if playing {
                while let Ok(cmd) = self.rx.try_recv() {
                    if !self.handle(cmd) {
                        return self.shutdown();
                    }
                }
                if self.state.lock().play_state == PlayState::Playing {
                    self.step();
                }
            } else {
                match self.rx.recv_timeout(Duration::from_millis(500)) {
                    Ok(cmd) => {
                        if !self.handle(cmd) {
                            return self.shutdown();
                        }
                    }
                    Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => return self.shutdown(),
                }
            }
        }
    }

    fn shutdown(&mut self) {
        for s in &mut self.sinks {
            s.sink.flush();
        }
        self.sinks.clear();
    }

    fn emit_zone(&self) {
        let snap = self.state.lock().snapshot(&self.zone_id);
        let _ = self.events.send(Event::ZoneChanged { zone: snap });
    }

    fn open_sinks(&mut self, outputs: Vec<Arc<Output>>) {
        for s in &mut self.sinks {
            s.sink.flush();
        }
        self.sinks.clear();
        self.format = None;
        for (output, sink) in crate::output::open_zone_sinks(&outputs) {
            match sink {
                Ok(sink) => self.sinks.push(OpenSink { output, sink, failed: false }),
                Err(e) => tracing::error!("zone {}: cannot open output {}: {e:#}", self.zone_id, output.id),
            }
        }
    }

    /// Returns false when the player should exit.
    fn handle(&mut self, cmd: Cmd) -> bool {
        match cmd {
            Cmd::Shutdown => return false,
            Cmd::SetQueue { items, start, position_ms, play } => {
                let start = start.min(items.len().saturating_sub(1));
                self.state.lock().queue = items;
                if self.state.lock().queue.is_empty() {
                    self.stop();
                    self.state.lock().index = None;
                } else if play {
                    self.start_at(start, position_ms as f64 / 1000.0);
                } else {
                    self.stop();
                    let mut st = self.state.lock();
                    st.index = Some(start);
                    st.position_ms = position_ms;
                }
            }
            Cmd::Append(items) => {
                let was_empty = {
                    let mut st = self.state.lock();
                    let e = st.queue.is_empty();
                    st.queue.extend(items);
                    e
                };
                if was_empty {
                    self.start_at(0, 0.0);
                }
            }
            Cmd::InsertNext(items) => {
                let mut st = self.state.lock();
                // Insert after whatever is currently being decoded so gapless pre-roll isn't lost.
                let at = self.decode_index.or(st.index).map(|i| i + 1).unwrap_or(0).min(st.queue.len());
                let n = items.len();
                st.queue.splice(at..at, items);
                drop(st);
                self.shift_indices(at, n as isize);
            }
            Cmd::Remove(i) => self.remove(i),
            Cmd::Clear => {
                self.stop();
                let mut st = self.state.lock();
                st.queue.clear();
                st.index = None;
            }
            Cmd::Play => {
                let (state, index, len, pos) = {
                    let st = self.state.lock();
                    (st.play_state, st.index, st.queue.len(), st.position_ms)
                };
                if state != PlayState::Playing && len > 0 {
                    self.start_at(index.unwrap_or(0).min(len - 1), pos as f64 / 1000.0);
                }
            }
            Cmd::Pause => {
                if self.state.lock().play_state == PlayState::Playing {
                    self.update_position();
                    let pos = self.state.lock().position_ms;
                    self.stop_keep_index();
                    let mut st = self.state.lock();
                    st.play_state = PlayState::Paused;
                    st.position_ms = pos;
                }
            }
            Cmd::PlayPause => {
                let next = if self.state.lock().play_state == PlayState::Playing { Cmd::Pause } else { Cmd::Play };
                return self.handle(next);
            }
            Cmd::Stop => self.stop(),
            Cmd::Next => {
                let (index, len, repeat) = {
                    let st = self.state.lock();
                    (st.index, st.queue.len(), st.repeat)
                };
                if let Some(i) = index {
                    if i + 1 < len {
                        self.jump(i + 1);
                    } else if repeat == Repeat::All && len > 0 {
                        self.jump(0);
                    }
                }
            }
            Cmd::Previous => {
                if self.state.lock().play_state == PlayState::Playing {
                    self.update_position();
                }
                let (index, pos) = {
                    let st = self.state.lock();
                    (st.index, st.position_ms)
                };
                if let Some(i) = index {
                    self.jump(if pos > 3000 || i == 0 { i } else { i - 1 });
                }
            }
            Cmd::Jump(i) => {
                if i < self.state.lock().queue.len() {
                    self.jump(i);
                }
            }
            Cmd::Seek(ms) => {
                let (index, state) = {
                    let st = self.state.lock();
                    (st.index, st.play_state)
                };
                if let Some(i) = index {
                    if state == PlayState::Playing {
                        self.start_at(i, ms as f64 / 1000.0);
                    } else {
                        self.state.lock().position_ms = ms;
                    }
                }
            }
            Cmd::SetRepeat(r) => self.state.lock().repeat = r,
            Cmd::SetShuffle(on) => {
                let mut st = self.state.lock();
                st.shuffle = on;
                if on {
                    // Shuffle what hasn't been decoded yet; the current track keeps playing.
                    let from = self.decode_index.or(st.index).map(|i| i + 1).unwrap_or(0).min(st.queue.len());
                    shuffle(&mut st.queue[from..]);
                }
            }
            Cmd::SetOutputs(outputs) => {
                let state = self.state.lock().play_state;
                if state == PlayState::Playing {
                    self.update_position();
                }
                let (index, pos) = {
                    let mut st = self.state.lock();
                    st.outputs = outputs.clone();
                    (st.index, st.position_ms)
                };
                self.reset_stream();
                self.open_sinks(outputs);
                if let (PlayState::Playing, Some(i)) = (state, index) {
                    self.start_at(i, pos as f64 / 1000.0);
                }
            }
            Cmd::Refresh => {}
        }
        self.emit_zone();
        true
    }

    fn remove(&mut self, i: usize) {
        let (len, audible, state) = {
            let st = self.state.lock();
            (st.queue.len(), st.index, st.play_state)
        };
        if i >= len {
            return;
        }
        if audible == Some(i) || self.decode_index == Some(i) {
            self.state.lock().queue.remove(i);
            let len = len - 1;
            if len == 0 {
                self.stop();
                self.state.lock().index = None;
            } else if i >= len {
                self.stop();
                self.state.lock().index = Some(len - 1);
            } else if state == PlayState::Playing {
                self.start_at(i, 0.0);
            } else {
                let mut st = self.state.lock();
                st.index = Some(i);
                st.position_ms = 0;
            }
        } else {
            self.state.lock().queue.remove(i);
            self.shift_indices(i + 1, -1);
        }
    }

    fn shift_indices(&mut self, from: usize, by: isize) {
        let adj = |i: usize| if i >= from { (i as isize + by).max(0) as usize } else { i };
        if let Some(d) = self.decode_index {
            self.decode_index = Some(adj(d));
        }
        for seg in &mut self.segments {
            seg.index = adj(seg.index);
        }
        let mut st = self.state.lock();
        st.index = st.index.map(adj);
    }

    fn jump(&mut self, i: usize) {
        if self.state.lock().play_state == PlayState::Playing {
            self.start_at(i, 0.0);
        } else {
            let mut st = self.state.lock();
            st.index = Some(i);
            st.position_ms = 0;
        }
    }

    fn reset_stream(&mut self) {
        for s in &mut self.sinks {
            s.sink.flush();
        }
        self.decoder = None;
        self.decode_index = None;
        self.pending_segment = None;
        self.pcm_format = None;
        self.segments.clear();
        self.stream_start = None;
        self.written = 0;
    }

    fn stop_keep_index(&mut self) {
        self.reset_stream();
        let mut st = self.state.lock();
        st.play_state = PlayState::Stopped;
        st.stream = None;
    }

    fn stop(&mut self) {
        self.stop_keep_index();
        self.state.lock().position_ms = 0;
    }

    /// Begin playing queue item `i` at `secs`.
    fn start_at(&mut self, i: usize, secs: f64) {
        self.reset_stream();
        {
            let mut st = self.state.lock();
            st.index = Some(i);
            st.position_ms = (secs * 1000.0) as u64;
            st.play_state = PlayState::Playing;
        }
        self.decode_index = Some(i);
        if !self.open_decoder(i, secs) {
            self.advance_after_failure(i);
        }
    }

    fn open_decoder(&mut self, i: usize, secs: f64) -> bool {
        let Some(item) = self.state.lock().queue.get(i).cloned() else { return false };
        match Decoder::open(&item.path) {
            Ok(mut d) => {
                let base = if secs > 0.0 {
                    d.seek(secs).unwrap_or_else(|e| {
                        tracing::warn!("seek failed in {}: {e}", item.path.display());
                        0.0
                    })
                } else {
                    0.0
                };
                self.decoder = Some(d);
                self.pending_segment = Some(base);
                true
            }
            Err(e) => {
                tracing::error!("cannot play {}: {e:#}", item.path.display());
                false
            }
        }
    }

    fn advance_after_failure(&mut self, failed: usize) {
        let mut i = failed;
        loop {
            if i + 1 >= self.state.lock().queue.len() {
                self.stop();
                return;
            }
            i += 1;
            self.decode_index = Some(i);
            self.state.lock().index = Some(i);
            if self.open_decoder(i, 0.0) {
                return;
            }
        }
    }

    fn next_index(&self, i: usize) -> Option<usize> {
        let st = self.state.lock();
        match st.repeat {
            Repeat::One => Some(i),
            _ if i + 1 < st.queue.len() => Some(i + 1),
            Repeat::All if !st.queue.is_empty() => Some(0),
            _ => None,
        }
    }

    fn play_time(&self, frame: u64) -> Option<i64> {
        Some(self.stream_start? + clock::frames_to_ns(frame, self.format?.rate))
    }

    /// Decode (if needed) and write one chunk to all sinks, pacing against the clock.
    fn step(&mut self) {
        // Pace: don't run further ahead than lead + AHEAD.
        if let Some(t) = self.play_time(self.written) {
            if t - clock::now_ns() > self.lead_ns + AHEAD_NS {
                std::thread::sleep(Duration::from_millis(5));
                self.update_position();
                return;
            }
        }

        if self.pcm_format.is_none() {
            let Some(decoder) = self.decoder.as_mut() else {
                self.stop();
                self.emit_zone();
                return;
            };
            match decoder.next_chunk() {
                Ok(Some(chunk)) => {
                    self.pcm.clear();
                    self.pcm.extend_from_slice(chunk.samples);
                    self.pcm_format = Some(chunk.format);
                }
                Ok(None) => return self.on_track_end(),
                Err(e) => {
                    tracing::error!("zone {}: decode failed: {e:#}", self.zone_id);
                    return self.on_track_end();
                }
            }
        }
        let fmt = self.pcm_format.take().expect("chunk present");

        if self.format != Some(fmt) {
            // Format change: let the old format play out, then reconfigure (not gapless).
            for s in &mut self.sinks {
                if let Err(e) = s.sink.configure(fmt) {
                    tracing::error!("output {}: {e:#}", s.output.id);
                    s.failed = true;
                }
            }
            self.format = Some(fmt);
            self.written = 0;
            self.stream_start = None;
            self.segments.clear();
            let bit_perfect = self.sinks.iter().filter(|s| !s.failed).all(|s| s.sink.bit_perfect());
            self.state.lock().stream =
                Some(StreamInfo { sample_rate: fmt.rate, channels: fmt.channels, bit_perfect });
            self.emit_zone();
        }
        if self.stream_start.is_none() {
            self.stream_start = Some(clock::now_ns() + self.lead_ns);
        }
        if let Some(base) = self.pending_segment.take() {
            let index = self.decode_index.unwrap_or(0);
            self.segments.push_back(Segment { index, start_frame: self.written, base_secs: base });
        }

        let play_at = self.play_time(self.written).expect("stream started");
        for s in self.sinks.iter_mut().filter(|s| !s.failed) {
            let gain = s.output.gain();
            let res = if gain == 1.0 {
                s.sink.write(play_at, &self.pcm)
            } else {
                self.scaled.clear();
                self.scaled.extend(self.pcm.iter().map(|x| x * gain));
                s.sink.write(play_at, &self.scaled)
            };
            if let Err(e) = res {
                tracing::error!("output {} failed: {e:#}", s.output.id);
                s.failed = true;
            }
        }
        self.written += (self.pcm.len() / fmt.channels as usize) as u64;
        if self.sinks.iter().all(|s| s.failed) {
            tracing::error!("zone {}: no working outputs, stopping", self.zone_id);
            self.stop();
            self.emit_zone();
            return;
        }
        self.update_position();
    }

    fn on_track_end(&mut self) {
        self.decoder = None;
        let cur = self.decode_index.unwrap_or(0);
        let mut next = self.next_index(cur);
        while let Some(n) = next {
            self.decode_index = Some(n);
            if self.open_decoder(n, 0.0) {
                return; // gapless: keep writing into the same timeline
            }
            next = if n + 1 < self.state.lock().queue.len() { Some(n + 1) } else { None };
        }
        // End of queue: let buffered audio finish.
        for s in &mut self.sinks {
            s.sink.drain();
        }
        self.update_position();
        self.stop_keep_index();
        self.emit_zone();
    }

    fn update_position(&mut self) {
        let (Some(fmt), Some(start)) = (self.format, self.stream_start) else { return };
        let elapsed = clock::now_ns() - start;
        let played = (clock::ns_to_frames(elapsed.max(0), fmt.rate) as u64).min(self.written);
        while self.segments.len() > 1 && self.segments[1].start_frame <= played {
            self.segments.pop_front();
        }
        let Some(seg) = self.segments.front() else { return };
        let pos = seg.base_secs + played.saturating_sub(seg.start_frame) as f64 / fmt.rate as f64;
        let changed_track = {
            let mut st = self.state.lock();
            st.position_ms = (pos * 1000.0) as u64;
            let changed = st.index != Some(seg.index);
            st.index = Some(seg.index);
            changed
        };
        if changed_track {
            self.emit_zone();
        }
        if self.last_emit.elapsed() >= Duration::from_secs(1) {
            self.last_emit = Instant::now();
            let position_ms = self.state.lock().position_ms;
            let _ = self.events.send(Event::Position { zone_id: self.zone_id.clone(), position_ms });
        }
    }
}

/// Fisher–Yates with a tiny xorshift seeded from the clock (no rand dependency needed).
fn shuffle(items: &mut [QueueItem]) {
    let mut x = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0x9e3779b97f4a7c15)
        | 1;
    for i in (1..items.len()).rev() {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        items.swap(i, (x % (i as u64 + 1)) as usize);
    }
}
