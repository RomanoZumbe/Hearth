//! Per-zone player thread: decodes the queue gaplessly and fans timestamped PCM out to every
//! output in the zone. All outputs play against the same reference clock, which keeps grouped
//! outputs in sync.

use std::collections::VecDeque;
use std::sync::Arc;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, RecvTimeoutError};
use parking_lot::Mutex;

use super::{Cmd, External, PlayState, QueueItem, Repeat, StreamInfo, ZoneState};
use crate::audio::{Decoder, Format};
use crate::clock;
use crate::events::{Event, EventTx};
use crate::output::{Output, Sink};

/// How far ahead of its play time audio may be sent to sinks, beyond the lead time.
const AHEAD_NS: i64 = 500_000_000;

/// How far ahead of play time an output takes audio: network speakers and browsers as much as
/// their buffer setting says (`crate::buffering`; "balanced" is `network_buffer_ms` /
/// `browser_buffer_ms`), Hearth's own outputs 0.5 s beyond the zone's lead.
fn output_ahead_ns(o: &Output) -> i64 {
    match crate::buffering::class_of(o) {
        crate::buffering::Class::Hearth => AHEAD_NS,
        crate::buffering::Class::Network => (crate::buffering::buffer_ms(o).min(60_000) as i64 * 1_000_000).max(AHEAD_NS),
        crate::buffering::Class::Browser => (crate::buffering::buffer_ms(o).min(30_000) as i64 * 1_000_000).max(AHEAD_NS),
    }
}

/// A fade, timed by the audio's play time (not by when it is decoded, which can be well ahead).
#[derive(Clone, Copy)]
struct Fade {
    /// Play time (ns) where the fade starts.
    start: i64,
    dur: i64,
    out: bool,
}

struct OpenSink {
    output: Arc<Output>,
    sink: Box<dyn Sink>,
    failed: bool,
    eq: crate::eq::EqProcessor,
    /// The album/track EQ of what is being written (see `crate::eqassign`).
    item_eq: crate::eq::EqProcessor,
    /// What the filters were set up for last: (speaker EQ version, replaced?, item EQ version).
    eq_key: (u64, bool, u64),
    /// After the album/track EQ changed: the old filters, still mixed in for a few ms.
    xfade: Option<Box<EqFade>>,
    /// Room correction and speaker setup, after the content EQ (`crate::correction`).
    chain: crate::correction::Chain,
    health: HealthState,
    /// Decoded audio waiting for this output (play-at time without its delay, samples, the
    /// track it belongs to). In a zone that runs far ahead for network speakers, Hearth's own
    /// outputs get each chunk only shortly before it plays, with volume and EQ applied then, so
    /// they still react at once.
    held: VecDeque<(i64, Vec<f32>, Arc<TrackInfo>)>,
    /// Following a measured group: the delay this output started the stream with, and the
    /// frames added (negative: dropped) since to keep up with the reference device.
    base_delay: Option<i64>,
    slip: i64,
    /// A buffering network speaker got its head start of silence for a live source in this
    /// stream (see [`live_prefill_ns`]).
    prefilled: bool,
    /// The announcement this output is mixing in: (clip id, its start on this output). A
    /// buffering device that got the request late starts it later than Hearth's own outputs.
    ann: Option<(u64, i64)>,
    /// The peak limiter at the end of the chain (`crate::correction::limiter`) with the rate and
    /// channels it was made for. Its 2 ms lookahead is a delay every output has, so a group's
    /// speakers stay in step.
    limiter: Option<(u32, usize, crate::correction::limiter::Limiter)>,
    /// Whether something before the limiter can exceed full scale (only then it works), and
    /// the EQ/correction versions that was worked out for.
    armed: (bool, (u64, bool, u64, u64)),
    /// What the limiter did since the stream started: (frames, frames limited, deepest dB).
    lim_stats: (f64, f64, f64),
}

/// Can the chain before the limiter make a peak louder than full scale? Its EQs' and the
/// correction's largest gain (preamp or headroom plus the largest boost) above 0 dB.
fn chain_can_exceed(speaker: Option<&crate::eq::EqSettings>, item: Option<&crate::eq::EqSettings>, corr: Option<&crate::correction::Correction>, rate: f64) -> bool {
    let eq = |e: Option<&crate::eq::EqSettings>| e.filter(|e| e.is_active()).map_or(0.0, |e| e.max_gain_db(rate));
    let c = corr.filter(|c| c.is_active()).map_or(0.0, |c| c.max_gain_db(rate));
    eq(speaker) + eq(item) + c > 0.01
}

/// The filters before an album/track EQ change, faded out over `left` frames so it doesn't click.
struct EqFade {
    speaker: Option<crate::eq::EqProcessor>,
    item: Option<crate::eq::EqProcessor>,
    left: usize,
    total: usize,
}

/// Repeat (`n` > 0) or drop (`n` < 0) |n| frames spread evenly over a chunk: one frame in a
/// thousand at most, which can't be heard.
fn slip_frames(pcm: &[f32], ch: usize, n: i64) -> Vec<f32> {
    let frames = pcm.len() / ch;
    let k = n.unsigned_abs() as usize;
    if k == 0 || frames == 0 {
        return pcm.to_vec();
    }
    let at: Vec<usize> = (1..=k).map(|j| (frames * j / (k + 1)).min(frames - 1)).collect();
    let mut out = Vec::with_capacity((frames as i64 + n).max(0) as usize * ch);
    let mut next = at.iter().peekable();
    for f in 0..frames {
        let frame = &pcm[f * ch..(f + 1) * ch];
        let mut hits = 0;
        while next.peek().is_some_and(|&&a| a == f) {
            next.next();
            hits += 1;
        }
        if n > 0 {
            for _ in 0..=hits {
                out.extend_from_slice(frame);
            }
        } else if hits == 0 {
            out.extend_from_slice(frame);
        }
    }
    out
}

#[cfg(test)]
mod follow_tests {
    use super::slip_frames;

    #[test]
    fn slips_spread_over_the_chunk() {
        let pcm: Vec<f32> = (0..2000).flat_map(|i| [i as f32, -(i as f32)]).collect();
        let more = slip_frames(&pcm, 2, 2);
        assert_eq!(more.len(), pcm.len() + 4);
        let less = slip_frames(&pcm, 2, -3);
        assert_eq!(less.len(), pcm.len() - 6);
        // frames stay whole (left = −right) and in order
        assert!(more.chunks(2).all(|f| f[0] == -f[1]) && less.chunks(2).all(|f| f[0] == -f[1]));
        assert!(less.chunks(2).zip(less.chunks(2).skip(1)).all(|(a, b)| b[0] > a[0]));
        assert_eq!(slip_frames(&pcm, 2, 0), pcm);
    }
}

/// Above this, a correction happens at once (silence, or skipped audio) instead of slowly.
const JUMP_NS: i64 = 50_000_000;

/// Keep one of Hearth's outputs at `desired` delay: the first chunk fixes its delay; later
/// differences (the reference device drifts) are made up by repeating or dropping single
/// frames, big ones (the device rebuffered) at once. Returns the chunk to write and the delay
/// its first frame plays at, consistent with what the output already has.
fn follow_delay<'a>(s: &mut OpenSink, desired: i64, pcm: &'a [f32], fmt: Format) -> (std::borrow::Cow<'a, [f32]>, i64) {
    use std::borrow::Cow;
    let ch = fmt.channels.max(1) as usize;
    let Some(base) = s.base_delay else {
        s.base_delay = Some(desired);
        s.slip = 0;
        return (Cow::Borrowed(pcm), desired);
    };
    let eff = base + (s.slip as f64 * 1e9 / fmt.rate as f64) as i64;
    let e = desired - eff;
    let frames = pcm.len() / ch;
    if e.abs() >= JUMP_NS {
        let k = clock::ns_to_frames(e.abs(), fmt.rate) as usize;
        tracing::info!("output {}: {} {} ms to stay with the group", s.output.id, if e > 0 { "waits" } else { "skips" }, e.abs() / 1_000_000);
        if e > 0 {
            let mut out = vec![0.0f32; k * ch];
            out.extend_from_slice(pcm);
            s.slip += k as i64;
            return (Cow::Owned(out), eff);
        }
        let k = k.min(frames);
        s.slip -= k as i64;
        return (Cow::Owned(pcm[k * ch..].to_vec()), eff);
    }
    if e.abs() > 1_000_000 {
        let n = (1 + frames as i64 / 1000).min(clock::ns_to_frames(e.abs(), fmt.rate).max(1));
        let n = if e > 0 { n } else { -n };
        s.slip += n;
        return (Cow::Owned(slip_frames(pcm, ch, n)), eff);
    }
    (Cow::Borrowed(pcm), eff)
}

/// How much silence a buffering network speaker gets ahead of a live source: its buffer
/// setting (Settings → Speakers), at most 4 s, so a live source stays reasonably prompt.
fn live_prefill_ns(o: &Output) -> i64 {
    crate::buffering::buffer_ms(o).min(LIVE_PREFILL_MAX_MS) as i64 * 1_000_000
}

const LIVE_PREFILL_MAX_MS: u64 = 4000;

/// How far past its length a Spotify entry may be heard before the zone goes on by itself.
const SPOTIFY_OVERRUN_MS: i64 = 5000;

/// Keep a device that isn't the reference at the group's delay: corrections go into its
/// stream (it plays them after its buffer) and are recorded, so its readings stay mapped.
fn follow_device<'a>(s: &mut OpenSink, target: i64, sync: &crate::devsync::DevSync, pcm: &'a [f32], fmt: Format) -> std::borrow::Cow<'a, [f32]> {
    use std::borrow::Cow;
    let Some(est) = sync.estimate().filter(|e| e.samples >= 3) else { return Cow::Borrowed(pcm) };
    let now = clock::now_ns();
    let heard = (est.delay_ms * 1e6) as i64 + s.output.sync_offset_ms() * 1_000_000 + s.output.after_position_ns() + sync.pending(now);
    let e = target - heard;
    let ch = fmt.channels.max(1) as usize;
    let frames = pcm.len() / ch;
    let pos = s.sink.stream_pos_ns().unwrap_or(0);
    let deadband = match est.method {
        crate::devsync::Method::Position => 2_000_000,
        crate::devsync::Method::Ticks => 8_000_000,
    };
    if e >= 80_000_000 {
        tracing::info!("output {}: {} ms of silence to stay with the group", s.output.id, e / 1_000_000);
        s.sink.insert_silence(e);
        return Cow::Borrowed(pcm);
    }
    if e <= -80_000_000 {
        let k = (clock::ns_to_frames(-e, fmt.rate) as usize).min(frames);
        tracing::info!("output {}: skips {} ms to stay with the group", s.output.id, clock::frames_to_ns(k as u64, fmt.rate) / 1_000_000);
        sync.correct(pos, -clock::frames_to_ns(k as u64, fmt.rate));
        return Cow::Owned(pcm[k * ch..].to_vec());
    }
    if e.abs() > deadband {
        let n = (1 + frames as i64 / 1000).min(clock::ns_to_frames(e.abs(), fmt.rate).max(1));
        let n = if e > 0 { n } else { -n };
        sync.correct(pos, (n as f64 * 1e9 / fmt.rate as f64) as i64);
        return Cow::Owned(slip_frames(pcm, ch, n));
    }
    Cow::Borrowed(pcm)
}

/// Write one chunk to an output: its delay, volume and EQ applied. Returns (clipped, EQ
/// switched on or off).
fn write_to(s: &mut OpenSink, play_at: i64, delay: i64, pcm: &[f32], fmt: Format, scaled: &mut Vec<f32>, info: &TrackInfo, ann: Option<&crate::announcements::Clip>) -> (bool, bool) {
    if s.health.delay_ns.is_some_and(|d| (d - delay).abs() > 15_000_000) {
        s.health.quiet_until = Some(Instant::now() + Duration::from_secs(3));
    }
    s.health.delay_ns = Some(delay);
    // an announcement: where it starts on this output, and whether this chunk touches it
    let ch_n = fmt.channels.max(1) as usize;
    let ann = ann.and_then(|c| {
        if s.ann.map(|a| a.0) != Some(c.id) {
            s.ann = Some((c.id, c.start_ns.max(play_at)));
        }
        let start = s.ann.map(|a| a.1).unwrap_or(c.start_ns);
        crate::announcements::overlaps(c, start, play_at, pcm.len() / ch_n, fmt.rate).then(|| (c, start, crate::announcements::output_gain(&s.output, c.volume)))
    });
    let ref_at = play_at;
    let play_at = play_at + delay;
    let gain = s.output.gain();
    let was = (s.eq.active(), s.item_eq.active());
    let ie = info.item_eq.get(&s.output.id);
    let replace = ie.is_some_and(|e| e.replace);
    let key = (s.output.eq_version(), replace, ie.map_or(0, |e| e.version));
    let ch = fmt.channels as usize;
    if key != s.eq_key {
        // the album/track EQ changed (a new track, or an assignment): fade the old filters out
        if s.eq_key.0 != u64::MAX && (key.1 != s.eq_key.1 || key.2 != s.eq_key.2) && (s.eq.active() || s.item_eq.active()) {
            let total = (fmt.rate as usize / 100).max(1);
            s.xfade = Some(Box::new(EqFade { speaker: s.eq.active().then(|| s.eq.clone()), item: s.item_eq.active().then(|| s.item_eq.clone()), left: total, total }));
        }
        s.eq_key = key;
    }
    let speaker_eq = if replace { None } else { s.output.eq() };
    // a change between "replaced" and not is a change of the speaker filter's settings too
    s.eq.update(key.0.wrapping_mul(2).wrapping_add(replace as u64), speaker_eq.as_deref(), fmt.rate, ch);
    s.item_eq.update(key.2, ie.map(|e| &e.eq), fmt.rate, ch);
    let corr_version = s.output.correction_version();
    // a changed correction rebuilds the signal path too (its step names the stages)
    let eq_changed = was != (s.eq.active(), s.item_eq.active()) || s.chain.version() != corr_version;
    let corr = s.output.correction();
    s.chain.update(corr_version, corr.as_deref(), fmt.rate, ch);
    // the limiter: armed only while something before it can exceed full scale
    let akey = (key.0, replace, key.2, corr_version);
    if s.armed.1 != akey {
        s.armed = (chain_can_exceed(speaker_eq.as_deref(), ie.map(|e| &e.eq), corr.as_deref(), fmt.rate as f64), akey);
    }
    let armed = s.armed.0 || ann.is_some();
    if s.limiter.as_ref().is_none_or(|(r, c, _)| *r != fmt.rate || *c != ch) {
        s.limiter = Some((fmt.rate, ch, crate::correction::limiter::Limiter::new(fmt.rate, ch)));
    }
    let (clipped, res) = if gain == 1.0 && !s.eq.active() && !s.item_eq.active() && s.xfade.is_none() && !s.chain.active() && ann.is_none() {
        // nothing changes the samples: only the limiter's delay (unarmed, bit-exact)
        scaled.clear();
        scaled.extend_from_slice(pcm);
        if let Some((_, _, l)) = s.limiter.as_mut() {
            l.process(scaled, false);
        }
        (scaled.iter().any(|x| x.abs() > 1.0), s.sink.write(play_at, scaled))
    } else {
        scaled.clear();
        scaled.extend(pcm.iter().map(|x| x * gain));
        let old: Option<Vec<f32>> = s.xfade.as_mut().map(|f| {
            let n = (f.left * ch).min(scaled.len());
            let mut o = scaled[..n].to_vec();
            if let Some(e) = f.speaker.as_mut() {
                e.process(&mut o);
            }
            if let Some(e) = f.item.as_mut() {
                e.process(&mut o);
            }
            o
        });
        s.eq.process(scaled);
        s.item_eq.process(scaled);
        if let (Some(o), Some(f)) = (old, s.xfade.as_mut()) {
            let done = f.total - f.left;
            for i in 0..o.len() / ch {
                let w = (done + i + 1) as f32 / f.total as f32; // the new filters' share
                for k in i * ch..(i + 1) * ch {
                    scaled[k] = o[k] * (1.0 - w) + scaled[k] * w;
                }
            }
            f.left -= o.len() / ch;
            if f.left == 0 {
                s.xfade = None;
            }
        }
        // an announcement goes on top here: after the content EQ, before the room correction
        if let Some((c, start, g)) = ann {
            crate::announcements::mix(c, start, ref_at, fmt.rate, ch, scaled, g);
        }
        // the room correction and speaker setup, then the peak limiter; clipping is judged on
        // what the device gets
        s.chain.process(scaled);
        if let Some((_, _, l)) = s.limiter.as_mut() {
            l.process(scaled, armed);
        }
        (scaled.iter().any(|x| x.abs() > 1.0), s.sink.write(play_at, scaled))
    };
    if clipped {
        s.output.note_clip();
    }
    if let Err(e) = res {
        tracing::error!("output {} failed: {e:#}", s.output.id);
        s.failed = true;
    }
    (clipped, eq_changed)
}

/// Dropout/interruption bookkeeping for one output (signal path health).
#[derive(Default)]
struct HealthState {
    primed: bool,
    /// Last counters read from the sink (they may restart, e.g. an endpoint reconnecting).
    last: crate::output::SinkStats,
    /// Totals since playback started.
    acc: crate::output::SinkStats,
    /// (time, dropouts, interruptions) in the last 30 s.
    window: VecDeque<(Instant, u64, u64)>,
    current: crate::signalpath::Health,
    /// Planned delay last applied to this output (ns), to notice deliberate timing changes.
    delay_ns: Option<i64>,
    /// Resyncs caused by a deliberate timing change (sync fine-tuning) aren't dropouts.
    quiet_until: Option<Instant>,
}

/// Where in the written stream each track starts, so the audible track and position can be
/// derived from the clock even while the next track is already being decoded.
struct Segment {
    index: usize,
    start_frame: u64,
    base_secs: f64,
    /// File of the queue item, to notice queue edits that change what's at `index`.
    path: std::path::PathBuf,
    /// Source and ReplayGain of this item (signal path follows what is heard).
    info: Arc<TrackInfo>,
}

/// What the signal path shows about the decoded item.
#[derive(Debug, Default)]
struct TrackInfo {
    source: Option<crate::audio::SourceInfo>,
    /// ReplayGain applied: (dB, "track" | "album", measured by the analysis).
    replaygain: Option<(f64, &'static str, bool)>,
    /// The file and its album (for its album/track EQ).
    path: String,
    album_id: i64,
    /// Who queued the item (their own album/track EQ comes first, or the session host's;
    /// multi-user phases 9 and 10).
    user: Option<i64>,
    /// Album/track EQ per output id, as of `eq_gen`.
    item_eq: std::collections::HashMap<String, Arc<crate::eqassign::ItemEq>>,
    eq_gen: u64,
}

pub(super) struct Player {
    /// Where an interrupted track picks up (queue item uid → ms), see [`Cmd::PlayNow`].
    resume: std::collections::HashMap<u64, u64>,
    zone_id: String,
    analyzer: Arc<crate::analyzer::ZoneAnalyzer>,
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
    /// Live input chunks (20 ms) lost before the player read them, not yet counted in health.
    source_lost: u64,
    scaled: Vec<f32>,
    /// ReplayGain factor for the decoder's current track (1.0 = unchanged).
    rg_gain: f32,
    fade: Option<Fade>,
    /// After a fade-out: pause at this clock time, once the faded audio has been heard.
    pause_at: Option<i64>,
    /// End of the queue reached far ahead of play time: drain (and stop) once the clock gets
    /// here, handling commands meanwhile.
    drain_at: Option<i64>,
    /// Info about the item the decoder is on, attached to its segment once it's written.
    decode_info: Arc<TrackInfo>,
    /// Play-time window (ns) of the last audio that went over full scale after volume/EQ,
    /// extended by 450 ms so the "clipping" badge is visible while it's heard.
    clip_window: Option<(i64, i64)>,
    /// Last signal path rebuild.
    path_checked: Instant,
    /// Last time a path differing only in measurements was published.
    path_emitted: Instant,
    /// Playback (re)started: reset the outputs' dropout totals.
    health_reset: bool,
    /// When the outputs' counters were last read while playing (Auto buffers count stable time).
    health_tick: Option<Instant>,
    /// The queue changed after later tracks were already decoded: at this clock time (the end
    /// of the last still-valid track, as heard), start a fresh stream at the given index
    /// (`None`: the queue ends there).
    switch_at: Option<(i64, Option<usize>)>,
    last_emit: Instant,
    /// A group with self-buffering devices is starting on silence until they are measured.
    priming: Option<Prime>,
    /// The device everyone follows after a measured start.
    sync_ref: Option<String>,
    /// Last time the measured sync state was published.
    sync_published: Instant,
    /// The measured start: Hearth's outputs play this much (ns) behind Hearth's clock, like
    /// the slowest device; the faster devices got the difference as silence.
    sync_lock: Option<i64>,
    /// The announcement playing (see `crate::announcements`) and the ones waiting.
    announcement: Option<Arc<crate::announcements::Clip>>,
    ann_queue: VecDeque<Arc<crate::announcements::Clip>>,
    /// Playing an announcement alone: the zone plays nothing, or paused for it.
    ann_only: bool,
    /// The music was paused for the announcement: play on afterwards.
    ann_resume: bool,
}

/// Starting a group on silence (group sync phase 5).
struct Prime {
    /// Give up waiting for measurements here (clock ns).
    deadline: i64,
}

/// How long a group waits for its devices to be measured before it starts anyway.
const PRIME_TIMEOUT_NS: i64 = 10_000_000_000;
/// Silence chunks while priming (frames per second / this).
const PRIME_CHUNKS_PER_S: u32 = 20;

impl Player {
    pub(super) fn new(zone_id: String, state: Arc<Mutex<ZoneState>>, rx: Receiver<Cmd>, events: EventTx, lead_ns: i64) -> Self {
        Self {
            resume: Default::default(),
            analyzer: crate::analyzer::for_zone(&zone_id),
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
            source_lost: 0,
            scaled: Vec::new(),
            rg_gain: 1.0,
            fade: None,
            pause_at: None,
            drain_at: None,
            switch_at: None,
            decode_info: Arc::new(TrackInfo::default()),
            clip_window: None,
            path_checked: Instant::now(),
            path_emitted: Instant::now(),
            health_reset: false,
            health_tick: None,
            last_emit: Instant::now(),
            priming: None,
            sync_lock: None,
            sync_ref: None,
            sync_published: Instant::now(),
            announcement: None,
            ann_queue: VecDeque::new(),
            ann_only: false,
            ann_resume: false,
        }
    }

    pub(super) fn run(mut self) {
        let outputs = self.state.lock().outputs.clone();
        self.open_sinks(outputs);
        let mut last_poll = Instant::now();
        loop {
            let (playing, external) = {
                let st = self.state.lock();
                (st.play_state == PlayState::Playing && st.external.is_none(), st.external.is_some())
            };
            if external && last_poll.elapsed() >= Duration::from_millis(1500) {
                last_poll = Instant::now();
                self.poll_external();
            }
            if playing {
                while let Ok(cmd) = self.rx.try_recv() {
                    if !self.handle(cmd) {
                        return self.shutdown();
                    }
                }
                if self.state.lock().play_state == PlayState::Playing {
                    self.check_announcement();
                    self.step();
                }
            } else if self.ann_only {
                while let Ok(cmd) = self.rx.try_recv() {
                    if !self.handle(cmd) {
                        return self.shutdown();
                    }
                }
                if self.ann_only {
                    self.step_announcement();
                }
            } else {
                if self.announcement.is_some() {
                    // paused or stopped during a ducked announcement: it ends with the music
                    self.drop_announcements();
                }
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

    fn pause_now(&mut self) {
        self.fade = None;
        self.pause_at = None;
        if self.state.lock().play_state == PlayState::Playing {
            self.update_position();
            let pos = self.state.lock().position_ms;
            self.stop_keep_index();
            let mut st = self.state.lock();
            st.play_state = PlayState::Paused;
            st.position_ms = pos;
        }
    }

    fn shutdown(&mut self) {
        for s in &mut self.sinks {
            s.held.clear();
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
                Ok(sink) => self.sinks.push(OpenSink {
                    output,
                    sink,
                    failed: false,
                    eq: Default::default(),
                    item_eq: Default::default(),
                    eq_key: (u64::MAX, false, 0),
                    xfade: None,
                    chain: crate::correction::Chain::new(),
                    health: Default::default(),
                    held: VecDeque::new(),
                    limiter: None,
                    armed: (false, (u64::MAX, false, u64::MAX, u64::MAX)),
                    lim_stats: (0.0, 0.0, 0.0),
                    base_delay: None,
                    slip: 0,
                    prefilled: false,
                    ann: None,
                }),
                Err(e) => tracing::error!("zone {}: cannot open output {}: {e:#}", self.zone_id, output.id),
            }
        }
    }

    /// Returns false when the player should exit.
    fn handle(&mut self, cmd: Cmd) -> bool {
        let cmd = match cmd {
            Cmd::Announce(clip) => {
                self.announce(clip);
                return true;
            }
            other => other,
        };
        // anything that changes playback ends an announcement played alone
        if self.ann_only && !matches!(cmd, Cmd::Refresh | Cmd::SetRepeat(_) | Cmd::SetShuffle(_)) {
            self.cut_announcement();
        }
        let ext = self.state.lock().external.clone();
        if let Some(ext) = ext {
            if let Some(cmd) = self.handle_external(cmd, &ext) {
                // Anything else ends speaker-side playback; Hearth takes over.
                self.end_external(false);
                return self.handle(cmd);
            }
            self.emit_zone();
            return true;
        }
        match cmd {
            Cmd::Shutdown => return false,
            Cmd::PlayExternal { label, items, start, coordinator, ctl } => {
                self.stop();
                {
                    let mut st = self.state.lock();
                    st.queue = items;
                    st.index = if st.queue.is_empty() { None } else { Some(start.min(st.queue.len() - 1)) };
                    st.position_ms = 0;
                    st.play_state = PlayState::Playing;
                    st.external = Some(External { label, coordinator: coordinator.clone() });
                }
                coordinator.send(ctl);
            }
            Cmd::SetQueue { mut items, start, position_ms, play } => {
                stamp(&mut items);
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
            Cmd::Append(mut items) => {
                stamp(&mut items);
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
            Cmd::InsertNext(mut items) => {
                stamp(&mut items);
                let mut st = self.state.lock();
                // Right after the track being heard (audio decoded ahead is redone if needed).
                let at = st.index.or(self.decode_index).map(|i| i + 1).unwrap_or(0).min(st.queue.len());
                let n = items.len();
                st.queue.splice(at..at, items);
                drop(st);
                self.shift_indices(at, n as isize);
                self.check_decoded_ahead();
            }
            Cmd::PlayNow(mut items) => {
                stamp(&mut items);
                if items.is_empty() {
                    return true;
                }
                let (index, state) = {
                    let st = self.state.lock();
                    (st.index.filter(|i| *i < st.queue.len()), st.play_state)
                };
                match index {
                    None => {
                        self.state.lock().queue = items;
                        self.start_at(0, 0.0);
                    }
                    Some(i) => {
                        let live = self.state.lock().queue[i].is_live();
                        if live {
                            self.state.lock().queue.splice(i..=i, items);
                        } else {
                            if state == PlayState::Playing {
                                self.update_position();
                            }
                            let (uid, pos) = {
                                let st = self.state.lock();
                                (st.queue[i].uid, st.position_ms)
                            };
                            if pos > 0 {
                                self.resume.insert(uid, pos);
                            }
                            self.state.lock().queue.splice(i..i, items);
                        }
                        self.start_at(i, 0.0);
                    }
                }
            }
            Cmd::ServiceEnded { uid } => {
                let current = self.decode_index.and_then(|i| self.state.lock().queue.get(i).map(|q| q.uid));
                if current == Some(uid) && self.decoder.is_some() && self.state.lock().play_state == PlayState::Playing {
                    self.on_track_end();
                    self.emit_zone();
                }
            }
            Cmd::ServiceAdvanced { from, to } => {
                let next = {
                    let st = self.state.lock();
                    self.decode_index.filter(|i| st.queue.get(*i).map(|q| q.uid) == Some(from) && st.queue.get(i + 1).map(|q| q.uid) == Some(to)).map(|i| i + 1)
                };
                if let Some(n) = next {
                    // the same device's sound goes on: a new segment for the next entry
                    self.decode_index = Some(n);
                    self.pending_segment = Some(0.0);
                }
            }
            Cmd::Remove(i) => self.remove(i),
            Cmd::Move { from, to } => self.move_item(from, to),
            // by item id: the position is looked up now, so edits from several people at once
            // land on the item they meant (one that's gone is left alone)
            Cmd::RemoveItem(uid) => {
                let i = self.state.lock().queue.iter().position(|q| q.uid == uid);
                if let Some(i) = i {
                    self.remove(i);
                }
            }
            Cmd::MoveItem { uid, after } => {
                let (from, at) = {
                    let st = self.state.lock();
                    (st.queue.iter().position(|q| q.uid == uid), after.map(|a| st.queue.iter().position(|q| q.uid == a)))
                };
                match (from, at) {
                    (Some(from), None) => self.move_item(from, 0),
                    (Some(from), Some(Some(a))) if a != from => self.move_item(from, if from < a { a } else { a + 1 }),
                    _ => {}
                }
            }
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
            Cmd::Pause => self.pause_now(),
            Cmd::Fade { out, ms } => {
                // Audio up to the write position is already with the outputs: the fade starts
                // with the next audio decoded (at once for Hearth's outputs, after the device
                // buffer for network speakers).
                let now = clock::now_ns();
                let start = self.play_time(self.written).unwrap_or(now + self.lead_ns).max(now);
                self.fade = Some(Fade { start, dur: ms.max(1) as i64 * 1_000_000, out });
                self.pause_at = None;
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
                let (index, state, live) = {
                    let st = self.state.lock();
                    (st.index, st.play_state, st.index.and_then(|i| st.queue.get(i)).is_some_and(|q| q.is_live()))
                };
                if live {
                    // live streams can't seek
                } else if let Some(i) = index {
                    if state == PlayState::Playing {
                        self.start_at(i, ms as f64 / 1000.0);
                    } else {
                        self.state.lock().position_ms = ms;
                    }
                }
            }
            Cmd::SetRepeat(r) => {
                self.state.lock().repeat = r;
                self.check_decoded_ahead();
            }
            Cmd::SetShuffle(on) => {
                {
                    let mut st = self.state.lock();
                    st.shuffle = on;
                    if on {
                        // Shuffle what comes after the track being heard; it keeps playing.
                        let from = st.index.or(self.decode_index).map(|i| i + 1).unwrap_or(0).min(st.queue.len());
                        shuffle(&mut st.queue[from..]);
                    }
                }
                self.check_decoded_ahead();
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
            // taken care of at the top of `handle`
            Cmd::Announce(clip) => self.announce(clip),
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
        let playing_audible = audible == Some(i) || (audible.is_none() && self.decode_index == Some(i));
        if playing_audible {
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
            self.check_decoded_ahead();
        }
    }

    /// After a queue edit: is audio decoded ahead (later tracks, gapless pre-roll) still what
    /// the queue says comes next? If not, cut it off at the first wrong track and switch to the
    /// right one once the valid part has been heard (the outputs still hold the old audio).
    fn check_decoded_ahead(&mut self) {
        if self.state.lock().play_state != PlayState::Playing || self.segments.is_empty() {
            return;
        }
        let path_at = |st: &ZoneState, i: usize| st.queue.get(i).map(|q| q.path.clone());
        // First segment whose track isn't the one that should follow the previous segment.
        let mut bad: Option<usize> = None;
        for k in 1..self.segments.len() {
            let want = self.next_index(self.segments[k - 1].index);
            let st = self.state.lock();
            let ok = want == Some(self.segments[k].index) && path_at(&st, self.segments[k].index).as_ref() == Some(&self.segments[k].path);
            if !ok {
                bad = Some(k);
                break;
            }
        }
        let Some(k) = bad else {
            // Decoded segments are fine. A next track opened but not written yet: reopen.
            let last = self.segments.back().map(|s| s.index);
            if self.pending_segment.is_some() && self.decode_index != last {
                let want = last.and_then(|l| self.next_index(l));
                if self.decode_index != want {
                    self.decoder = None;
                    self.pending_segment = None;
                    self.decode_index = last;
                    self.on_track_end();
                }
            }
            return;
        };
        let boundary = self.segments[k].start_frame;
        let keep = self.segments[k - 1].index;
        let next = self.next_index(keep);
        self.segments.truncate(k);
        self.written = boundary;
        self.decoder = None;
        self.pending_segment = None;
        self.pcm_format = None;
        self.decode_index = Some(keep);
        self.drain_at = None;
        let heard_at = self.play_time(boundary).unwrap_or_else(clock::now_ns) + self.output_delay_ns();
        tracing::info!("zone {}: queue changed under decoded audio; switching after the current track", self.zone_id);
        self.switch_at = Some((heard_at, next));
    }

    /// Reorder the queue. Whatever plays keeps playing (its index follows it); decoded-ahead
    /// audio that no longer follows is redone.
    fn move_item(&mut self, from: usize, to: usize) {
        {
            let mut st = self.state.lock();
            let len = st.queue.len();
            if from >= len || to >= len || from == to {
                return;
            }
            let item = st.queue.remove(from);
            st.queue.insert(to, item);
        }
        let map = |i: usize| moved_index(i, from, to);
        if let Some(d) = self.decode_index {
            self.decode_index = Some(map(d));
        }
        for seg in &mut self.segments {
            seg.index = map(seg.index);
        }
        {
            let mut st = self.state.lock();
            st.index = st.index.map(map);
        }
        self.check_decoded_ahead();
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
        self.health_tick = None;
        for s in &mut self.sinks {
            s.held.clear();
            s.limiter = None;
            s.lim_stats = (0.0, 0.0, 0.0);
            s.base_delay = None;
            s.slip = 0;
            s.prefilled = false;
            s.sink.flush();
        }
        self.sync_ref = None;
        self.analyzer.reset();
        self.decoder = None;
        self.decode_index = None;
        self.pending_segment = None;
        self.pcm_format = None;
        self.segments.clear();
        self.stream_start = None;
        self.written = 0;
        self.pause_at = None;
        self.drain_at = None;
        self.switch_at = None;
        self.priming = None;
        self.sync_lock = None;
        let mut st = self.state.lock();
        st.live_title = None;
        st.measured_sync = None;
    }

    /// Commands while the speakers play from their own queue. Returns the command back if it
    /// should end external playback and be handled normally.
    fn handle_external(&mut self, cmd: Cmd, ext: &External) -> Option<Cmd> {
        use crate::upnp::Ctl;
        match cmd {
            Cmd::Play => {
                ext.coordinator.send(Ctl::Transport("Play"));
                self.state.lock().play_state = PlayState::Playing;
            }
            Cmd::Pause => {
                ext.coordinator.send(Ctl::Transport("Pause"));
                self.state.lock().play_state = PlayState::Paused;
            }
            // Sleep timer during speaker-side streaming: no fade possible, just pause.
            Cmd::Fade { out: true, .. } => {
                ext.coordinator.send(Ctl::Transport("Pause"));
                self.state.lock().play_state = PlayState::Paused;
            }
            Cmd::Fade { out: false, .. } => {}
            Cmd::PlayPause => {
                let playing = self.state.lock().play_state == PlayState::Playing;
                return self.handle_external(if playing { Cmd::Pause } else { Cmd::Play }, ext);
            }
            Cmd::Next => ext.coordinator.send(Ctl::Transport("Next")),
            Cmd::Previous => ext.coordinator.send(Ctl::Transport("Previous")),
            Cmd::Jump(i) => ext.coordinator.send(Ctl::JumpTo { track: i as u32 + 1 }),
            Cmd::Seek(ms) => {
                ext.coordinator.send(Ctl::SeekTo { secs: ms / 1000 });
                self.state.lock().position_ms = ms;
            }
            Cmd::Stop => self.end_external(true),
            Cmd::Refresh | Cmd::SetRepeat(_) | Cmd::SetShuffle(_) => {}
            // A new service item replaces the current one without a detour through Hearth.
            Cmd::PlayExternal { .. } => {
                self.state.lock().external = None;
                return Some(cmd);
            }
            other => return Some(other),
        }
        None
    }

    fn end_external(&mut self, stop_speaker: bool) {
        let ext = self.state.lock().external.take();
        if let (Some(e), true) = (ext, stop_speaker) {
            e.coordinator.send(crate::upnp::Ctl::Transport("Stop"));
        }
        let mut st = self.state.lock();
        st.play_state = PlayState::Stopped;
        st.position_ms = 0;
        st.queue.clear();
        st.index = None;
    }

    /// Mirror the speaker's own playback into the zone state.
    fn poll_external(&mut self) {
        let Some(ext) = self.state.lock().external.clone() else { return };
        let info = match ext.coordinator.position() {
            Ok(i) => i,
            Err(e) => {
                tracing::debug!("zone {}: polling speaker failed: {e:#}", self.zone_id);
                return;
            }
        };
        if !info.media_uri.is_empty() && !info.media_uri.starts_with("x-rincon-queue:") {
            // Someone started something else on the speaker (Sonos app, TV input, ...).
            tracing::info!("zone {}: speaker switched to other content; leaving {}", self.zone_id, ext.label);
            self.state.lock().external = None;
            self.end_external(false);
            self.emit_zone();
            return;
        }
        let (changed, position_ms) = {
            let mut st = self.state.lock();
            let before = (st.index, st.play_state);
            let mut meta_changed = false;
            st.play_state = match info.transport.as_str() {
                "PLAYING" | "TRANSITIONING" => PlayState::Playing,
                "PAUSED_PLAYBACK" => PlayState::Paused,
                _ => PlayState::Stopped,
            };
            if info.track > 0 {
                let i = info.track as usize - 1;
                // The speaker's queue can be longer than what we know (e.g. a single track
                // expanded by the service): show what the speaker reports.
                if i >= st.queue.len() {
                    let source = st.queue.last().and_then(|q| q.source.clone());
                    st.queue.push(QueueItem {
                        track_id: 0,
                        title: info.title.clone().unwrap_or_default(),
                        artist: info.artist.clone().unwrap_or_default(),
                        album: info.album.clone().unwrap_or_default(),
                        album_id: 0,
                        duration_ms: info.duration_ms as i64,
                        path: Default::default(),
                        art_url: info.art.clone(),
                        source,
                        stream_url: None,
                        replaygain: None,
                        rg_measured: false,
                        uid: super::new_uid(),
                        added_by: None,
                        added_by_name: None,
                        added_at: None,
                        uri: None,
                        no_history: false,
                    });
                }
                st.index = Some(i.min(st.queue.len() - 1));
                if let Some(q) = st.index.and_then(|i| st.queue.get_mut(i)) {
                    if q.duration_ms == 0 {
                        q.duration_ms = info.duration_ms as i64;
                    }
                    // What the speaker says it plays is the truth (a service may play something
                    // else than what was queued: radio, an expanded single, a changed catalogue).
                    let mut set = |field: &mut String, v: &Option<String>| {
                        if let Some(v) = v.as_deref().map(str::trim).filter(|v| !v.is_empty()) {
                            if field != v {
                                *field = v.to_string();
                                meta_changed = true;
                            }
                        }
                    };
                    set(&mut q.title, &info.title);
                    set(&mut q.artist, &info.artist);
                    set(&mut q.album, &info.album);
                    if info.art.is_some() && q.art_url != info.art {
                        q.art_url = info.art.clone();
                        meta_changed = true;
                    }
                }
            }
            st.position_ms = info.position_ms;
            ((st.index, st.play_state) != before || meta_changed, st.position_ms)
        };
        if changed {
            self.emit_zone();
        } else {
            let _ = self.events.send(Event::Position { zone_id: self.zone_id.clone(), position_ms });
        }
    }

    fn stop_keep_index(&mut self) {
        self.reset_stream();
        let mut st = self.state.lock();
        st.play_state = PlayState::Stopped;
        st.stream = None;
        st.signal_path = None;
    }

    /// Read each output's playback counters: totals since playback started, 30 s window.
    fn update_health(&mut self) {
        let now = Instant::now();
        let reset = std::mem::take(&mut self.health_reset);
        // wall-clock playing time since the last look, for Auto buffers (crate::buffering)
        let played_s = self.health_tick.map_or(0.0, |t| now.duration_since(t).as_secs_f64().min(5.0));
        self.health_tick = Some(now);
        // audio a live input dropped before this zone read it: a gap on every output
        let lost = std::mem::take(&mut self.source_lost);
        for s in &mut self.sinks {
            let st = s.sink.stats();
            let h = &mut s.health;
            if reset {
                h.acc = Default::default();
                h.window.clear();
            }
            if !h.primed {
                h.primed = true;
                h.last = st; // what happened before this output joined isn't ours to count
            }
            let delta = |cur: u64, last: u64| if cur >= last { cur - last } else { cur };
            let dd = delta(st.dropouts, h.last.dropouts);
            let di = delta(st.interruptions, h.last.interruptions);
            let dms = if st.dropout_ms >= h.last.dropout_ms { st.dropout_ms - h.last.dropout_ms } else { st.dropout_ms };
            h.last = st;
            let (dd, dms) = if h.quiet_until.is_some_and(|t| now < t) { (0, 0.0) } else { (dd, dms) };
            let (dd, dms) = (dd + lost, dms + lost as f64 * 20.0);
            h.acc.dropouts += dd;
            h.acc.dropout_ms += dms;
            h.acc.interruptions += di;
            if let Some((_, _, l)) = s.limiter.as_mut() {
                let (f, lim, db) = l.take_stats();
                s.lim_stats.0 += f as f64;
                s.lim_stats.1 += lim as f64;
                if lim > 0 {
                    s.lim_stats.2 = s.lim_stats.2.min(db);
                }
            }
            let h = &mut s.health;
            if dd > 0 || di > 0 {
                h.window.push_back((now, dd, di));
                crate::buffering::note_dropouts(&s.output, (dd + di).min(u32::MAX as u64) as u32);
            } else if played_s > 0.0 {
                crate::buffering::note_stable(&s.output, played_s);
            }
            while h.window.front().is_some_and(|(t, _, _)| now.duration_since(*t) > Duration::from_secs(30)) {
                h.window.pop_front();
            }
            let (rd, ri) = h.window.iter().fold((0, 0), |(a, b), (_, d, i)| (a + d, b + i));
            let totals = crate::output::SinkStats { dropouts: h.acc.dropouts, dropout_ms: h.acc.dropout_ms, interruptions: h.acc.interruptions, ..st };
            h.current = crate::signalpath::health(s.output.kind, &totals, &Default::default(), rd, ri);
            if let Some(e) = crate::devsync::get(&s.output.id).and_then(|d| d.estimate()) {
                h.current.measured_delay_ms = Some(e.delay_ms.round());
                h.current.drift_ppm = e.drift_ppm.map(f64::round);
                h.current.measure_accuracy_ms = Some(e.accuracy_ms.round().max(1.0));
            }
        }
    }

    /// Rebuild the signal path; publish changes at once, but changes of measurements only
    /// (latency, sync error, buffer) at most every 2 s.
    fn refresh_signal_path(&mut self) {
        self.update_health();
        let path = self.build_signal_path();
        let publish = {
            let mut st = self.state.lock();
            let publish = match (&st.signal_path, &path) {
                (Some(a), Some(b)) if a.same_except_measurements(b) => a != b && self.path_emitted.elapsed() >= Duration::from_secs(2),
                (a, b) => a != b,
            };
            if publish {
                st.signal_path = path;
            }
            publish
        };
        if publish {
            self.path_emitted = Instant::now();
            self.emit_zone();
        }
    }

    /// Steps from the source being heard to each output.
    fn build_signal_path(&self) -> Option<crate::signalpath::ZonePath> {
        use crate::signalpath::{Quality, Step, ZonePath, channels_label, codec_label, is_lossless_codec, rate_label};
        let seg = self.segments.front()?;
        let fmt = self.format?;
        let info = &seg.info;
        let src = info.source.as_ref();
        let lossless_src = src.is_some_and(|s| is_lossless_codec(&s.codec));
        let mut source = Vec::new();
        let mut parts = vec![rate_label(fmt.rate)];
        if let Some(b) = src.and_then(|s| s.bits).filter(|_| lossless_src) {
            parts.push(format!("{b}-bit"));
        }
        parts.push(channels_label(fmt.channels));
        source.push(match src {
            Some(s) if s.live.as_ref().is_some_and(|l| l.1) => {
                // An audio input, captured untouched at the device's own rate and bit depth.
                let mut d = vec![s.live.as_ref().map(|l| l.0.clone()).unwrap_or_default(), rate_label(fmt.rate)];
                if let Some(b) = s.bits {
                    d.push(format!("{b}-bit"));
                }
                d.push(channels_label(fmt.channels));
                Step::new("source", Some(Quality::Lossless), "Audio input").detail(d.join(" · "))
            }
            Some(s) if s.capture => Step::new("source", Some(Quality::High), "Live input").detail(format!("system audio captured from a device · {} · 16-bit", rate_label(fmt.rate))),
            Some(s) => {
                let label = if s.radio { format!("Internet radio · {}", codec_label(&s.codec)) } else { codec_label(&s.codec) };
                let q = if lossless_src { Quality::Lossless } else { Quality::Low };
                let mut d = parts.join(" · ");
                if !lossless_src {
                    d.push_str(" · lossy compression");
                }
                Step::new("source", Some(q), label).detail(d)
            }
            None => Step::new("source", None, "Audio").detail(parts.join(" · ")),
        });
        if let Some((db, mode, measured)) = info.replaygain {
            let label = if measured { format!("ReplayGain {db:+.1} dB (measured)") } else { format!("ReplayGain {db:+.1} dB") };
            let detail = if measured {
                format!("{mode} gain measured from the audio (−18 LUFS reference; the file has no ReplayGain tags), limited to the true peak")
            } else {
                format!("{mode} gain, limited to the peak")
            };
            source.push(Step::new("replaygain", Some(Quality::Enhanced), label).detail(detail));
        }
        if let Some(f) = self.fade {
            source.push(Step::new("fade", Some(Quality::Enhanced), if f.out { "Fading out" } else { "Fading in" }).detail(format!("over {:.0} s", f.dur as f64 / 1e9)));
        } else if self.pause_at.is_some() {
            source.push(Step::new("fade", Some(Quality::Enhanced), "Faded out").detail("pausing once it has been heard"));
        }
        // the delay actually applied (after a measured start: what the output follows)
        let rate = self.format.map_or(48_000, |f| f.rate) as f64;
        let delays: Vec<i64> = self
            .sinks
            .iter()
            .zip(self.delays())
            .map(|(s, d)| match s.base_delay.filter(|_| s.output.synced && self.sync_lock.is_some()) {
                Some(b) => b + (s.slip as f64 * 1e9 / rate) as i64,
                None => d,
            })
            .collect();
        let ahead = self.ahead_ns();
        let mut outs = Vec::new();
        for (s, delay) in self.sinks.iter().zip(delays).filter(|(s, _)| !s.failed) {
            let o = &s.output;
            let mut steps = Vec::new();
            if o.has_device_volume() {
                let detail = match o.volume_control() {
                    Some(c) => format!("the {c} sets the level; Hearth sends full scale"),
                    None => "the speaker sets the level; Hearth sends full scale".into(),
                };
                steps.push(Step::new("volume", None, format!("Volume {} on the device", o.volume())).detail(detail));
            } else if o.muted() {
                steps.push(Step::new("volume", Some(Quality::High), "Muted"));
            } else {
                let g = o.gain();
                if g < 1.0 {
                    steps.push(Step::new("volume", Some(Quality::High), format!("Volume {:.1} dB", 20.0 * (g as f64).log10())).detail("software volume in Hearth"));
                }
            }
            let heard_eq = seg.info.item_eq.get(&o.id);
            if s.eq.active() && !heard_eq.is_some_and(|e| e.replace) {
                if let Some(eq) = o.eq() {
                    let n = eq.bands.iter().filter(|b| b.enabled).count();
                    let mut st = Step::new("eq", Some(Quality::Enhanced), format!("EQ · {n} band{}", if n == 1 { "" } else { "s" }));
                    if eq.preamp_db != 0.0 {
                        st = st.detail(format!("preamp {:+.1} dB", eq.preamp_db));
                    }
                    steps.push(st);
                }
            }
            if let Some(e) = heard_eq.filter(|e| e.eq.is_active()) {
                let how = if e.replace {
                    "instead of the speaker's EQ"
                } else if o.eq().is_some_and(|x| x.is_active()) {
                    "added to the speaker's EQ"
                } else {
                    "the speaker has no EQ of its own"
                };
                let whose = e.owner_name.as_ref().map(|n| format!("{n}'s ")).unwrap_or_default();
                steps.push(Step::new("eq", Some(Quality::Enhanced), format!("EQ · {} · {whose}{}", e.scope, e.label)).detail(how.to_string()));
            }
            if s.chain.active() {
                if let Some(c) = o.correction() {
                    let ids = s.chain.stage_ids();
                    let corr: Vec<&str> = ids.iter().filter(|i| matches!(**i, "peq" | "fir")).copied().collect();
                    let spk: Vec<&str> = ids.iter().filter(|i| !matches!(**i, "peq" | "fir")).copied().collect();
                    let rate = fmt.rate as f64;
                    if !corr.is_empty() || c.headroom_db(rate) != 0.0 {
                        let mut parts = Vec::new();
                        if corr.contains(&"peq") {
                            let n = c.peq.iter().filter(|b| b.band.enabled).count();
                            parts.push(format!("{n} band{}", if n == 1 { "" } else { "s" }));
                        }
                        if corr.contains(&"fir") {
                            parts.push("convolution".to_string());
                        }
                        let label = if parts.is_empty() { "Room correction".to_string() } else { format!("Room correction · {}", parts.join(" · ")) };
                        let mut st = Step::new("correction", Some(Quality::Enhanced), label);
                        let h = c.headroom_db(rate);
                        if h != 0.0 {
                            st = st.detail(format!("headroom {h:+.1} dB{}", if c.headroom.auto { " (automatic)" } else { "" }));
                        }
                        steps.push(st);
                    }
                    if !spk.is_empty() {
                        let names: Vec<&str> = spk
                            .iter()
                            .map(|i| match *i {
                                "crossover" => "crossover",
                                "routing" => "routing",
                                "level" => "levels",
                                "delay" => "distances",
                                _ => "",
                            })
                            .filter(|n| !n.is_empty())
                            .collect();
                        steps.push(Step::new("speakers", Some(Quality::Enhanced), "Speaker setup").detail(names.join(", ")));
                    }
                }
            }
            let mut sink_steps = s.sink.signal_steps();
            if let (Some(sb), Some(ob)) = (src.and_then(|s| s.bits).filter(|_| lossless_src), s.sink.output_bits()) {
                if (ob as u32) < sb {
                    let at = sink_steps.iter().position(|x| x.kind == "transport" || x.kind == "mixer").unwrap_or(sink_steps.len());
                    sink_steps.insert(at, Step::new("bits", Some(Quality::High), format!("{sb} → {ob}-bit")).detail("the device takes fewer bits; samples are rounded"));
                }
            }
            steps.extend(sink_steps);
            let tune = o.sync_offset_ms();
            if delay.abs() >= 1_000_000 {
                let ms = delay.abs() / 1_000_000;
                let label = if delay > 0 { format!("Delayed {ms} ms") } else { format!("Played {ms} ms early") };
                let mut detail = "lines up with the other speakers (measured delays".to_string();
                if tune != 0 {
                    detail.push_str(&format!(", fine-tuned {tune:+} ms by ear"));
                }
                detail.push(')');
                steps.push(Step::new("delay", None, label).detail(detail));
            } else if tune != 0 {
                steps.push(Step::new("delay", None, format!("Sync fine-tuned {tune:+} ms")).detail("applies when this speaker plays together with others"));
            }
            let browser = o.kind == crate::output::OutputKind::Browser;
            let ahead = output_ahead_ns(o).min(ahead);
            // the peak limiter at the end of the chain, when it is armed
            if s.armed.0 {
                let (frames, limited, db) = s.lim_stats;
                let detail = if limited > 0.0 && frames > 0.0 {
                    format!("caught peaks {:.1} % of the time, at most {db:.1} dB", 100.0 * limited / frames)
                } else {
                    "ready: nothing over −1 dBTP so far".to_string()
                };
                steps.push(Step::new("limiter", None, "Peak limiter").detail(detail));
            }
            // the buffer setting (crate::buffering): its mode and how late volume and EQ changes
            // are heard
            if (!o.synced || browser) && ahead > AHEAD_NS {
                let why = if browser { "so the browser keeps playing when its tab is in the background" } else { "the speaker's buffer rides out Wi-Fi hiccups" };
                steps.push(Step::new("buffer", None, format!("Sent up to {:.0} s ahead", ahead as f64 / 1e9)).detail(format!("{why} · {}", crate::buffering::path_detail(o))));
            } else if o.synced && !browser {
                steps.push(Step::new("buffer", None, "Buffer").detail(crate::buffering::path_detail(o)));
            }
            let kind = match o.kind {
                crate::output::OutputKind::Local => "Sound card",
                crate::output::OutputKind::Endpoint => "Hearth endpoint",
                crate::output::OutputKind::Browser => "Web browser (Hearth web app)",
                crate::output::OutputKind::Upnp => "Network speaker",
                crate::output::OutputKind::Mpd => "MPD player",
                crate::output::OutputKind::Cast => "Google Cast",
                crate::output::OutputKind::Snapcast => "Snapcast client",
                crate::output::OutputKind::Ha => "Home Assistant player",
                crate::output::OutputKind::Null => "Virtual output (discards audio)",
            };
            let detail = match &o.model {
                Some(m) if !m.is_empty() => format!("{kind} · {m}"),
                _ => kind.to_string(),
            };
            steps.push(Step::new("output", None, o.name()).detail(detail));
            outs.push((o.id.clone(), o.name(), steps, s.health.current.clone()));
        }
        let now = clock::now_ns();
        let clipping = self.clip_window.is_some_and(|(a, b)| now >= a && now <= b);
        Some(ZonePath::new(source, outs, clipping))
    }

    fn stop(&mut self) {
        self.stop_keep_index();
        self.state.lock().position_ms = 0;
    }

    /// Begin playing queue item `i` at `secs`.
    fn start_at(&mut self, i: usize, secs: f64) {
        self.reset_stream();
        self.health_reset = true;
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
        // an interrupted track picks up where it was (once), unless asked for a position
        let resume = self.resume.remove(&item.uid);
        let secs = match resume {
            Some(ms) if secs <= 0.0 && item.stream_url.is_none() => {
                self.state.lock().position_ms = ms;
                ms as f64 / 1000.0
            }
            _ => secs,
        };
        if item.spotify_uri().is_some() {
            // a Spotify track: a Spotify device plays it, the zone plays the device's sound
            return match crate::spotify::queue::start(&self.zone_id, &item, secs).and_then(|input| Decoder::open_capture(&input)) {
                Ok(d) => {
                    self.decode_info = Arc::new(TrackInfo { source: Some(d.source.clone()), user: item.added_by, ..Default::default() });
                    self.decoder = Some(d);
                    self.rg_gain = 1.0;
                    self.pending_segment = Some(secs);
                    true
                }
                Err(e) => {
                    tracing::error!("zone {}: can't play {} from Spotify: {e:#}", self.zone_id, item.title);
                    if let Some(tx) = crate::capture::events_tx() {
                        let _ = tx.send(crate::events::Event::PluginNotice { plugin: "spotify".into(), title: "Spotify".into(), body: format!("{} can't play: {e:#}", item.title), user: None });
                    }
                    false
                }
            };
        }
        // anything else: a Spotify device this zone had play for it is free again
        crate::spotify::queue::release(&self.zone_id);
        if let Some(url) = &item.stream_url {
            let opened = match url.strip_prefix("capture:") {
                Some(id) => Decoder::open_capture(id),
                None => Decoder::open_url(url),
            };
            return match opened {
                Ok(d) => {
                    self.decode_info = Arc::new(TrackInfo { source: Some(d.source.clone()), ..Default::default() });
                    self.decoder = Some(d);
                    self.rg_gain = 1.0;
                    self.pending_segment = Some(0.0);
                    true
                }
                Err(e) => {
                    tracing::error!("cannot play stream {url}: {e:#}");
                    false
                }
            };
        }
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
                let source = d.source.clone();
                self.decoder = Some(d);
                self.pending_segment = Some(base);
                let album = {
                    // "Album context": a neighbour in the queue is from the same album and shuffle is off.
                    let st = self.state.lock();
                    let same = |j: Option<usize>| j.and_then(|j| st.queue.get(j)).is_some_and(|q| q.album_id == item.album_id && item.album_id > 0);
                    !st.shuffle && (same(i.checked_sub(1)) || same(Some(i + 1)))
                };
                self.rg_gain = crate::replaygain::gain(item.replaygain.as_ref(), album);
                let replaygain = (self.rg_gain != 1.0).then(|| {
                    use crate::replaygain::Mode;
                    let has_album = item.replaygain.is_some_and(|r| r[2].is_some());
                    let album_used = has_album
                        && match crate::replaygain::config().mode {
                            Mode::Album => true,
                            Mode::Auto => album,
                            _ => false,
                        };
                    (20.0 * (self.rg_gain as f64).log10(), if album_used { "album" } else { "track" }, item.rg_measured)
                });
                let path = item.path.to_string_lossy().into_owned();
                let user = item.added_by;
                let item_eq = self.item_eqs(&path, item.album_id, user);
                self.decode_info = Arc::new(TrackInfo { source: Some(source), replaygain, path, album_id: item.album_id, user, item_eq, eq_gen: crate::eqassign::generation() });
                true
            }
            Err(e) => {
                tracing::error!("cannot play {}: {e:#}", item.path.display());
                false
            }
        }
    }

    /// The album/track EQ of a file for each of this zone's outputs.
    fn item_eqs(&self, path: &str, album_id: i64, added_by: Option<i64>) -> std::collections::HashMap<String, Arc<crate::eqassign::ItemEq>> {
        if path.is_empty() {
            return Default::default();
        }
        let user = self.eq_owner(added_by);
        self.sinks.iter().filter_map(|s| crate::eqassign::resolve(path, album_id, &s.output.id, user).map(|e| (s.output.id.clone(), e))).collect()
    }

    /// Whose album/track EQ applies to an item: the host of a shared listening session here,
    /// else whoever queued or started it.
    fn eq_owner(&self, added_by: Option<i64>) -> Option<i64> {
        crate::sessions::host(&self.zone_id).or(added_by)
    }

    /// Assignments or presets changed (or outputs joined): work out the decoded track's EQ again.
    fn refresh_item_eq(&mut self) {
        let generation = crate::eqassign::generation();
        let stale = self.decode_info.eq_gen != generation
            || self.sinks.iter().any(|s| {
                !self.decode_info.path.is_empty()
                    && !self.decode_info.item_eq.contains_key(&s.output.id)
                    && crate::eqassign::resolve(&self.decode_info.path, self.decode_info.album_id, &s.output.id, self.eq_owner(self.decode_info.user)).is_some()
            });
        if !stale || self.decode_info.path.is_empty() {
            return;
        }
        let item_eq = self.item_eqs(&self.decode_info.path, self.decode_info.album_id, self.decode_info.user);
        let old = &self.decode_info;
        self.decode_info = Arc::new(TrackInfo { source: old.source.clone(), replaygain: old.replaygain, path: old.path.clone(), album_id: old.album_id, user: old.user, item_eq, eq_gen: generation });
        if let Some(seg) = self.segments.back_mut() {
            seg.info = self.decode_info.clone();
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

    /// The zone's lead (decode to playback) for the stream that starts now: the largest buffer
    /// setting among its Hearth outputs (`crate::buffering`), else the config's `lead_ms`. Only
    /// changed when a stream starts, so a playing stream never shifts.
    fn refresh_lead(&mut self) {
        let lead_ms = self
            .sinks
            .iter()
            .filter(|s| !s.failed && crate::buffering::class_of(&s.output) == crate::buffering::Class::Hearth)
            .map(|s| crate::buffering::buffer_ms(&s.output))
            .max()
            .unwrap_or_else(|| crate::buffering::balanced_ms(crate::buffering::Class::Hearth));
        self.lead_ns = lead_ms as i64 * 1_000_000;
        if let Some(st) = self.state.lock().stream.as_mut() {
            st.lead_ms = lead_ms;
        }
    }

    /// How far ahead of play time the zone decodes: as far as its most patient output wants
    /// (network speakers buffer `network_buffer_ms`, browsers `browser_buffer_ms`).
    fn ahead_ns(&self) -> i64 {
        self.sinks.iter().filter(|s| !s.failed).map(|s| output_ahead_ns(&s.output)).max().unwrap_or(AHEAD_NS)
    }

    /// Extra delay (ns) per output. After a measured start Hearth's outputs play as late as
    /// the slowest device (the faster ones were padded with silence); otherwise the calibrated
    /// plan.
    fn delays(&self) -> Vec<i64> {
        let outputs: Vec<Arc<Output>> = self.sinks.iter().map(|s| s.output.clone()).collect();
        match self.target_now() {
            Some(target) => outputs.iter().map(|o| if o.synced { target - o.effective_latency_ms() * 1_000_000 } else { 0 }).collect(),
            None => crate::output::delay_plan(&outputs, self.lead_ns - 50_000_000),
        }
    }

    /// The group's delay now: the reference device's measured delay (it drifts), or the start
    /// value while it can't be measured.
    fn target_now(&self) -> Option<i64> {
        let lock = self.sync_lock?;
        let r = self.sync_ref.as_ref().and_then(|id| {
            let tune = self.sinks.iter().find(|s| &s.output.id == id).map_or(0, |s| s.output.sync_offset_ms() * 1_000_000 + s.output.after_position_ns());
            crate::devsync::get(id).and_then(|d| d.estimate()).filter(|e| e.samples >= 3).map(|e| (e.delay_ms * 1e6) as i64 + tune)
        });
        Some(r.unwrap_or(lock))
    }

    /// Measured sync state for the zone snapshot, about once a second.
    fn publish_sync(&mut self, force: bool) {
        if self.sync_lock.is_none() || (!force && self.sync_published.elapsed() < Duration::from_secs(1)) {
            return;
        }
        self.sync_published = Instant::now();
        let rate = self.format.map_or(48_000, |f| f.rate) as f64;
        let now = clock::now_ns();
        let outputs = self
            .sinks
            .iter()
            .filter(|s| !s.failed)
            .filter_map(|s| {
                let d = if s.output.synced {
                    s.base_delay.map(|b| b as f64 + s.slip as f64 * 1e9 / rate)
                } else {
                    let sync = crate::devsync::get(&s.output.id)?;
                    sync.estimate().map(|e| e.delay_ms * 1e6 + sync.pending(now) as f64)
                }?;
                Some(crate::zone::OutputDelay { output_id: s.output.id.clone(), delay_ms: (d / 1e5).round() / 10.0 })
            })
            .collect();
        let target = self.target_now().unwrap_or(0);
        self.state.lock().measured_sync = Some(crate::zone::MeasuredSync { starting: false, target_ms: (target as f64 / 1e5).round() / 10.0, reference: self.sync_ref.clone(), outputs });
    }

    /// Whether this stream should start on silence: a self-buffering device that can be
    /// measured, together with something to line it up with.
    fn wants_priming(&self) -> bool {
        let live: Vec<&OpenSink> = self.sinks.iter().filter(|s| !s.failed).collect();
        let measurable = live.iter().filter(|s| !s.output.synced && crate::devsync::get(&s.output.id).is_some()).count();
        measurable > 0 && (live.iter().any(|s| s.output.synced) || live.iter().filter(|s| !s.output.synced).count() >= 2)
    }

    /// While priming: once every device is measured (or the wait is over), pad the faster
    /// devices with silence and let the music start.
    fn check_priming(&mut self) {
        let Some(p) = &self.priming else { return };
        let now = clock::now_ns();
        let devices: Vec<(usize, Arc<crate::devsync::DevSync>)> =
            self.sinks.iter().enumerate().filter(|(_, s)| !s.failed && !s.output.synced).filter_map(|(i, s)| crate::devsync::get(&s.output.id).filter(|d| d.active()).map(|d| (i, d))).collect();
        let has_synced = self.sinks.iter().any(|s| !s.failed && s.output.synced);
        if devices.is_empty() || (!has_synced && devices.len() < 2) {
            // nothing to measure after all (e.g. only Sonos followers): start as before
            self.priming = None;
            self.state.lock().measured_sync = None;
            return;
        }
        if !devices.iter().all(|(_, d)| d.ready()) && now < p.deadline {
            return;
        }
        // When each device plays Hearth's stream (its measured delay, or the calibration).
        let mut heard: Vec<(usize, i64, bool)> = Vec::new();
        for (i, s) in self.sinks.iter().enumerate().filter(|(_, s)| !s.failed && !s.output.synced) {
            let tune = s.output.sync_offset_ms() * 1_000_000;
            match devices.iter().find(|(j, _)| *j == i).and_then(|(_, d)| d.estimate()) {
                Some(e) => heard.push((i, (e.delay_ms * 1e6) as i64 + tune + s.output.after_position_ns(), true)),
                None if s.output.effective_latency_ms() > 0 => heard.push((i, s.output.effective_latency_ms() * 1_000_000, false)),
                None => {}
            }
        }
        let synced_max = self.sinks.iter().filter(|s| !s.failed && s.output.synced).map(|s| s.output.effective_latency_ms() * 1_000_000).max().unwrap_or(0);
        let target = heard.iter().map(|h| h.1).max().unwrap_or(0).max(synced_max).max(0);
        let mut report = Vec::new();
        for &(i, d, measured) in &heard {
            let pad = target - d;
            if measured && pad > 1_000_000 {
                self.sinks[i].sink.insert_silence(pad);
            }
            report.push(format!(
                "{} {:.0} ms{}",
                self.sinks[i].output.name(),
                d as f64 / 1e6,
                if measured && pad > 1_000_000 {
                    format!(" (+{:.0} ms silence)", pad as f64 / 1e6)
                } else if measured {
                    String::new()
                } else {
                    " (calibrated)".into()
                }
            ));
        }
        let waited = now - (p.deadline - PRIME_TIMEOUT_NS);
        tracing::info!("zone {}: group starts together after {:.1} s: {} → everyone at {:.0} ms", self.zone_id, waited as f64 / 1e9, report.join(", "), target as f64 / 1e6);
        self.priming = None;
        self.sync_lock = heard.iter().any(|h| h.2).then_some(target);
        // the slowest measured device sets the pace from here on
        self.sync_ref = heard.iter().filter(|h| h.2).max_by_key(|h| h.1).map(|h| self.sinks[h.0].output.id.clone());
        if self.sync_lock.is_none() {
            self.state.lock().measured_sync = None;
        }
        self.publish_sync(true);
        self.emit_zone();
    }

    /// Write one chunk: straight to outputs whose turn it is, into the hold queue of those
    /// with a shorter write-ahead than the zone's.
    fn write_chunk(&mut self, play_at: i64, pcm: &[f32], fmt: Format) {
        if self.decode_info.eq_gen != crate::eqassign::generation() {
            self.refresh_item_eq();
        }
        let info = self.decode_info.clone();
        let ann = self.announcement.clone();
        let mut eq_changed = false;
        let mut clipped = false;
        let delays = self.delays();
        let horizon = self.lead_ns + self.ahead_ns();
        let now = clock::now_ns();
        let priming = self.priming.is_some();
        let target = self.target_now();
        for (s, delay) in self.sinks.iter_mut().zip(delays).filter(|(s, _)| !s.failed) {
            let own = self.lead_ns + output_ahead_ns(&s.output);
            // Hearth's own outputs wait while the devices are measured; afterwards each
            // output gets audio when its turn comes.
            if (priming && s.output.synced) || (own < horizon && (play_at + delay - now > own || !s.held.is_empty())) {
                s.held.push_back((play_at, pcm.to_vec(), info.clone()));
                continue;
            }
            // A live source (an input, Spotify, radio) can't be sent ahead like a file: a
            // network speaker would play right at its edge and drop out at every Wi-Fi hiccup.
            // It gets a head start of silence instead, which its own buffer then holds.
            if !s.output.synced && !s.prefilled && info.source.as_ref().is_some_and(|x| x.capture || x.radio) {
                s.prefilled = true;
                let ns = live_prefill_ns(&s.output);
                if ns > 0 {
                    let frames = clock::ns_to_frames(ns, fmt.rate) as usize;
                    let _ = s.sink.write(play_at, &vec![0.0; frames * fmt.channels.max(1) as usize]);
                    tracing::info!("output {}: {} ms of silence ahead of a live source (its buffer)", s.output.id, ns / 1_000_000);
                }
            }
            let (c, e) = match target {
                Some(_) if s.output.synced => {
                    let (chunk, eff) = follow_delay(s, delay, pcm, fmt);
                    write_to(s, play_at, eff, &chunk, fmt, &mut self.scaled, &info, ann.as_deref())
                }
                Some(t) if Some(&s.output.id) != self.sync_ref.as_ref() => match crate::devsync::get(&s.output.id).filter(|d| d.active()) {
                    Some(sync) => {
                        let chunk = follow_device(s, t, &sync, pcm, fmt);
                        write_to(s, play_at, delay, &chunk, fmt, &mut self.scaled, &info, ann.as_deref())
                    }
                    None => write_to(s, play_at, delay, pcm, fmt, &mut self.scaled, &info, ann.as_deref()),
                },
                _ => write_to(s, play_at, delay, pcm, fmt, &mut self.scaled, &info, ann.as_deref()),
            };
            clipped |= c;
            eq_changed |= e;
        }
        self.publish_sync(false);
        let frames = (pcm.len() / fmt.channels.max(1) as usize) as u64;
        self.written += frames;
        if clipped {
            self.note_clip(play_at, frames, fmt.rate);
        }
        if eq_changed {
            self.eq_switched();
        } else if self.path_checked.elapsed() >= Duration::from_millis(250) {
            self.path_checked = Instant::now();
            self.refresh_signal_path();
        }
    }

    // ---------- announcements (see crate::announcements) ----------

    fn announce(&mut self, clip: Arc<crate::announcements::Clip>) {
        if self.state.lock().external.is_some() {
            // the speakers play their own music service: Hearth isn't in their audio path
            tracing::warn!("zone {}: announcement skipped, the speakers play their own service", self.zone_id);
            return;
        }
        if self.announcement.is_some() {
            self.ann_queue.push_back(clip);
        } else {
            self.begin_announcement(clip);
        }
        self.publish_announcing();
    }

    fn begin_announcement(&mut self, clip: Arc<crate::announcements::Clip>) {
        let playing = self.state.lock().play_state == PlayState::Playing;
        if playing && clip.mode == crate::announcements::Mode::Duck {
            // outputs written to directly already have the music up to the zone's write
            // position: the announcement can only start after that
            let horizon = self.lead_ns + self.ahead_ns();
            let direct = self.sinks.iter().any(|s| !s.failed && self.lead_ns + output_ahead_ns(&s.output) >= horizon);
            let written_to = self.play_time(self.written).unwrap_or(0);
            let clip = if direct && written_to > clip.start_ns { Arc::new(clip.starting_at(written_to)) } else { clip };
            self.announcement = Some(clip);
        } else {
            if playing {
                self.pause_now();
                self.ann_resume = true;
            }
            self.start_announcement_alone(clip);
        }
        self.publish_announcing();
        self.emit_zone();
    }

    /// Play an announcement with nothing else: the outputs get silence with it mixed in.
    fn start_announcement_alone(&mut self, clip: Arc<crate::announcements::Clip>) {
        let fmt = Format { rate: crate::announcements::RATE, channels: 2 };
        if self.format != Some(fmt) {
            for s in &mut self.sinks {
                if let Err(e) = s.sink.configure(fmt) {
                    tracing::error!("output {}: {e:#}", s.output.id);
                    s.failed = true;
                }
            }
            self.format = Some(fmt);
        }
        self.refresh_lead();
        let start = clock::now_ns() + self.lead_ns;
        self.stream_start = Some(start);
        self.written = 0;
        for s in &mut self.sinks {
            s.base_delay = None;
            s.slip = 0;
            s.held.clear();
        }
        let clip = if clip.start_ns < start { Arc::new(clip.starting_at(start)) } else { clip };
        self.announcement = Some(clip);
        self.ann_only = true;
    }

    /// Where the announcement ends (reference time) on the output that started it last.
    fn announcement_end(&self, c: &crate::announcements::Clip) -> i64 {
        let start = self.sinks.iter().filter(|s| !s.failed).filter_map(|s| s.ann.filter(|a| a.0 == c.id).map(|a| a.1)).max().unwrap_or(c.start_ns);
        start + c.len_ns() + crate::announcements::RAMP_NS
    }

    /// While playing: a ducked announcement that has been heard everywhere is done.
    fn check_announcement(&mut self) {
        if self.ann_only {
            return;
        }
        let Some(c) = self.announcement.clone() else { return };
        if clock::now_ns() > self.announcement_end(&c) + self.output_delay_ns() + 300_000_000 {
            self.announcement = None;
            for s in &mut self.sinks {
                s.ann = None;
            }
            self.next_announcement();
        }
    }

    /// An announcement played alone: write silence with it mixed in until it's over and heard.
    fn step_announcement(&mut self) {
        self.release_held();
        let (Some(c), Some(fmt)) = (self.announcement.clone(), self.format) else {
            return self.finish_announcement_alone();
        };
        let now = clock::now_ns();
        let end = self.announcement_end(&c);
        let t = self.play_time(self.written).unwrap_or(now);
        if t >= end {
            let heard = end + self.output_delay_ns() + 200_000_000;
            if now >= heard && self.sinks.iter().all(|s| s.held.is_empty()) {
                self.finish_announcement_alone();
            } else {
                std::thread::sleep(Duration::from_millis(20));
            }
            return;
        }
        if t - now > self.lead_ns + self.ahead_ns() {
            std::thread::sleep(Duration::from_millis(5));
            return;
        }
        let frames = (fmt.rate / 50).max(1) as usize;
        let silence = vec![0.0f32; frames * fmt.channels as usize];
        self.write_chunk(t, &silence, fmt);
    }

    fn finish_announcement_alone(&mut self) {
        for s in &mut self.sinks {
            s.held.clear();
            s.sink.drain();
            s.ann = None;
        }
        self.stream_start = None;
        self.written = 0;
        self.announcement = None;
        self.ann_only = false;
        self.next_announcement();
    }

    /// The next waiting announcement, or back to the music if it was paused for this one.
    fn next_announcement(&mut self) {
        if let Some(n) = self.ann_queue.pop_front() {
            let start = clock::now_ns() + self.lead_ns;
            let clip = if n.start_ns < start { Arc::new(n.starting_at(start)) } else { n };
            return self.begin_announcement(clip);
        }
        let resume = std::mem::take(&mut self.ann_resume);
        self.publish_announcing();
        if resume {
            self.handle(Cmd::Play);
        }
        self.emit_zone();
    }

    /// Something else was asked for while an announcement played alone: stop it at once.
    fn cut_announcement(&mut self) {
        for s in &mut self.sinks {
            s.held.clear();
            s.sink.flush();
            s.ann = None;
        }
        self.stream_start = None;
        self.written = 0;
        self.announcement = None;
        self.ann_queue.clear();
        self.ann_only = false;
        self.ann_resume = false;
        self.publish_announcing();
    }

    fn drop_announcements(&mut self) {
        self.announcement = None;
        self.ann_queue.clear();
        self.ann_resume = false;
        for s in &mut self.sinks {
            s.ann = None;
        }
        self.publish_announcing();
        self.emit_zone();
    }

    fn publish_announcing(&mut self) {
        let info = self.announcement.as_ref().map(|c| {
            let end = self.announcement_end(c);
            let now_ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0);
            let now = clock::now_ns();
            let start = end - c.len_ns() - crate::announcements::RAMP_NS;
            crate::announcements::Info { mode: c.mode, start_ms: now_ms + (start - now) / 1_000_000, until_ms: now_ms + (end - now) / 1_000_000, pending: self.ann_queue.len() }
        });
        self.state.lock().announcing = info;
    }

    /// Hand held-back audio to Hearth's own outputs once it is within their write-ahead.
    fn release_held(&mut self) {
        if self.sinks.iter().all(|s| s.held.is_empty()) {
            return;
        }
        let Some(fmt) = self.format else { return };
        let now = clock::now_ns();
        let delays = self.delays();
        let priming = self.priming.is_some();
        let locked = self.sync_lock.is_some();
        let ann = self.announcement.clone();
        let (mut clipped_at, mut eq_changed) = (None, false);
        for (s, delay) in self.sinks.iter_mut().zip(delays) {
            if s.failed {
                s.held.clear();
                continue;
            }
            if priming && s.output.synced {
                continue;
            }
            let horizon = self.lead_ns + output_ahead_ns(&s.output);
            // Audio whose time has passed (silence held while the devices were measured)
            // is dropped, so the first write starts the output at the right moment.
            while s.held.front().is_some_and(|(t, _, _)| *t + delay < now + 20_000_000) {
                s.held.pop_front();
            }
            while s.held.front().is_some_and(|(t, _, _)| *t + delay - now <= horizon) {
                let (t, pcm, info) = s.held.pop_front().unwrap();
                let (c, e) = if locked && s.output.synced {
                    let (chunk, eff) = follow_delay(s, delay, &pcm, fmt);
                    write_to(s, t, eff, &chunk, fmt, &mut self.scaled, &info, ann.as_deref())
                } else {
                    write_to(s, t, delay, &pcm, fmt, &mut self.scaled, &info, ann.as_deref())
                };
                eq_changed |= e;
                if c {
                    clipped_at = Some((t, (pcm.len() / fmt.channels.max(1) as usize) as u64));
                }
                if s.failed {
                    s.held.clear();
                }
            }
        }
        if let Some((t, frames)) = clipped_at {
            self.note_clip(t, frames, fmt.rate);
        }
        if eq_changed {
            self.eq_switched();
        }
    }

    /// Audio went over full scale after volume/EQ at play time `play_at`.
    fn note_clip(&mut self, play_at: i64, frames: u64, rate: u32) {
        // Consecutive clipped chunks extend one window (audio is written ahead of play time,
        // so a window starting at the newest chunk would always lie in the future).
        let end = play_at + clock::frames_to_ns(frames, rate) + 450_000_000;
        self.clip_window = Some(match self.clip_window {
            Some((start, until)) if play_at <= until => (start, end),
            _ => (play_at, end),
        });
    }

    /// An equalizer was switched on or off: the samples are (no longer) altered.
    fn eq_switched(&mut self) {
        self.path_checked = Instant::now();
        self.refresh_signal_path();
        let bit_perfect = self.sinks.iter().filter(|s| !s.failed).all(|s| s.sink.bit_perfect() && !s.eq.active());
        if let Some(info) = self.state.lock().stream.as_mut() {
            info.bit_perfect = bit_perfect;
        }
        self.emit_zone();
    }

    /// Extra time (ns) until audio with a given play time is heard: the slowest output's delay.
    fn output_delay_ns(&self) -> i64 {
        let planned = self.sinks.iter().filter(|s| !s.failed).map(|s| if s.output.synced { s.output.latency_ms().max(0) } else { s.output.latency_ms().max(2000) }).max().unwrap_or(0) * 1_000_000;
        planned.max(self.sync_lock.unwrap_or(0))
    }

    fn step(&mut self) {
        self.release_held();
        // The queue changed under already decoded audio: switch once the valid part is heard.
        if let Some((t, next)) = self.switch_at {
            if clock::now_ns() >= t {
                self.switch_at = None;
                match next {
                    Some(i) => self.start_at(i, 0.0),
                    None => self.finish_queue(),
                }
                self.emit_zone();
            } else {
                std::thread::sleep(Duration::from_millis(20));
                self.update_position();
            }
            return;
        }
        // The queue ended ahead of play time: wait (commands still work), then drain and stop.
        if let Some(t) = self.drain_at {
            let cur = self.decode_index.unwrap_or(0);
            if self.next_index(cur).is_some() {
                // Tracks were added meanwhile: carry on gaplessly.
                self.drain_at = None;
                self.on_track_end();
            } else if clock::now_ns() >= t {
                self.drain_at = None;
                self.finish_queue();
            } else {
                std::thread::sleep(Duration::from_millis(20));
                self.update_position();
            }
            return;
        }
        // A fade-out has been written completely: wait until it has been heard, then pause.
        if let Some(t) = self.pause_at {
            if clock::now_ns() >= t {
                self.pause_now();
                self.emit_zone();
            } else {
                std::thread::sleep(Duration::from_millis(20));
                self.update_position();
            }
            return;
        }
        // Pace: don't run further ahead than lead + the zone's write-ahead.
        if let Some(t) = self.play_time(self.written) {
            let ahead = if self.priming.is_some() { AHEAD_NS } else { self.ahead_ns() };
            if t - clock::now_ns() > self.lead_ns + ahead {
                std::thread::sleep(Duration::from_millis(5));
                self.update_position();
                return;
            }
        }

        if self.pcm_format.is_none() {
            let fade_at = self.play_time(self.written).unwrap_or_else(|| clock::now_ns() + self.lead_ns);
            let delay = self.output_delay_ns();
            let Some(decoder) = self.decoder.as_mut() else {
                self.stop();
                self.emit_zone();
                return;
            };
            self.source_lost += decoder.take_lost_chunks();
            match decoder.next_chunk() {
                Ok(Some(chunk)) => {
                    self.pcm.clear();
                    self.pcm.extend_from_slice(chunk.samples);
                    if self.rg_gain != 1.0 {
                        let g = self.rg_gain;
                        self.pcm.iter_mut().for_each(|s| *s *= g);
                    }
                    if let Some(f) = self.fade {
                        let at = fade_at;
                        let t = ((at - f.start) as f64 / f.dur as f64).clamp(0.0, 1.0) as f32;
                        // Equal-power-ish curve: quiet parts change slowly.
                        let g = if f.out { (1.0 - t).powi(2) } else { t * t };
                        self.pcm.iter_mut().for_each(|s| *s *= g);
                        if t >= 1.0 {
                            self.fade = None;
                            if f.out {
                                // Silent from here: stop writing and pause once it's been heard.
                                self.pause_at = Some(at + delay);
                                return;
                            }
                        }
                    }
                    self.pcm_format = Some(chunk.format);
                    // Live streams: pick up song changes from ICY metadata.
                    let title = decoder.live_title.as_ref().and_then(|t| t.lock().clone());
                    if title.is_some() && title != self.state.lock().live_title {
                        self.state.lock().live_title = title;
                        self.emit_zone();
                    }
                }
                Ok(None) => return self.on_track_end(),
                Err(e) => {
                    tracing::error!("zone {}: decode failed: {e:#}", self.zone_id);
                    return self.on_track_end();
                }
            }
        }
        let fmt = self.pcm_format.expect("chunk present");
        if self.format.is_some() && self.format != Some(fmt) {
            // A format change drains the outputs (blocking): only do that once the old format
            // is nearly played out, so commands keep working with a deep network buffer.
            if self.play_time(self.written).is_some_and(|t| t - clock::now_ns() > self.lead_ns + AHEAD_NS) {
                std::thread::sleep(Duration::from_millis(10));
                self.update_position();
                return;
            }
        }
        self.pcm_format = None;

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
            for s in &mut self.sinks {
                s.base_delay = None;
                s.slip = 0;
            }
            self.segments.clear();
            let bit_perfect = self.sinks.iter().filter(|s| !s.failed).all(|s| s.sink.bit_perfect() && !s.eq.active());
            self.state.lock().stream = Some(StreamInfo { sample_rate: fmt.rate, channels: fmt.channels, bit_perfect, lead_ms: (self.lead_ns / 1_000_000) as u64 });
            self.emit_zone();
        } else if self.state.lock().stream.is_none() {
            // Playing again after a stop in the same format: the outputs are still set up, but
            // the stop cleared what the zone reports (the player bar's quality chain needs it).
            let bit_perfect = self.sinks.iter().filter(|s| !s.failed).all(|s| s.sink.bit_perfect() && !s.eq.active());
            self.state.lock().stream = Some(StreamInfo { sample_rate: fmt.rate, channels: fmt.channels, bit_perfect, lead_ms: (self.lead_ns / 1_000_000) as u64 });
            self.emit_zone();
        }
        if self.stream_start.is_none() {
            self.refresh_lead();
            self.stream_start = Some(clock::now_ns() + self.lead_ns);
            self.sync_lock = None;
            self.priming = self.wants_priming().then(|| Prime { deadline: clock::now_ns() + PRIME_TIMEOUT_NS });
            let starting = self.priming.as_ref().map(|_| crate::zone::MeasuredSync { starting: true, target_ms: 0.0, reference: None, outputs: Vec::new() });
            self.state.lock().measured_sync = starting;
            if self.priming.is_some() {
                self.emit_zone();
            }
        }
        if self.priming.is_some() {
            // Silence while the devices are measured; the decoded chunk waits.
            let n = (fmt.rate / PRIME_CHUNKS_PER_S).max(1) as usize;
            let silence = vec![0.0f32; n * fmt.channels as usize];
            let play_at = self.play_time(self.written).expect("stream started");
            self.write_chunk(play_at, &silence, fmt);
            self.pcm_format = Some(fmt);
            self.check_priming();
            return;
        }
        if let Some(base) = self.pending_segment.take() {
            let index = self.decode_index.unwrap_or(0);
            let path = self.state.lock().queue.get(index).map(|q| q.path.clone()).unwrap_or_default();
            let info = self.decode_info.clone();
            self.segments.push_back(Segment { index, start_frame: self.written, base_secs: base, path, info });
            self.state.lock().item_started_at = self.play_time(self.written);
        }

        let play_at = self.play_time(self.written).expect("stream started");
        // Analyse while someone watches; zones running far ahead (network speakers) always,
        // or the display would stay empty until audio decoded after opening it is heard.
        if self.analyzer.active() || self.ahead_ns() > AHEAD_NS {
            self.analyzer.feed(&self.pcm, fmt.channels as usize, fmt.rate, play_at);
        }
        let pcm = std::mem::take(&mut self.pcm);
        self.write_chunk(play_at, &pcm, fmt);
        self.pcm = pcm;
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
        // End of queue. Far ahead of play time (network buffer): wait without blocking first.
        if let Some(t) = self.play_time(self.written) {
            let wait_until = t + self.sync_lock.unwrap_or(0) - self.lead_ns - AHEAD_NS;
            if wait_until > clock::now_ns() {
                self.drain_at = Some(wait_until);
                return;
            }
        }
        self.finish_queue();
    }

    /// Let buffered audio finish, then stop.
    fn finish_queue(&mut self) {
        for s in &mut self.sinks {
            s.sink.drain();
        }
        self.update_position();
        self.stop_keep_index();
        self.emit_zone();
    }

    fn update_position(&mut self) {
        let (Some(fmt), Some(start)) = (self.format, self.stream_start) else { return };
        let elapsed = clock::now_ns() - start - self.sync_lock.unwrap_or(0);
        let played = (clock::ns_to_frames(elapsed.max(0), fmt.rate) as u64).min(self.written);
        while self.segments.len() > 1 && self.segments[1].start_frame <= played {
            self.segments.pop_front();
        }
        let Some(seg) = self.segments.front() else { return };
        let pos = seg.base_secs + played.saturating_sub(seg.start_frame) as f64 / fmt.rate as f64;
        // A Spotify entry heard well past its length: its end was missed (the device's report
        // got lost), so go on as if it had come (`crate::spotify::queue`).
        let overrun = {
            let st = self.state.lock();
            self.decoder.is_some()
                && self.segments.len() == 1
                && self.decode_index == Some(seg.index)
                && st.play_state == PlayState::Playing
                && st.queue.get(seg.index).is_some_and(|q| q.spotify_uri().is_some() && q.duration_ms > 0 && pos * 1000.0 > (q.duration_ms + SPOTIFY_OVERRUN_MS) as f64)
        };
        if overrun {
            tracing::info!("zone {}: a Spotify track ran past its end; going on", self.zone_id);
            self.on_track_end();
            return;
        }
        let changed_track = {
            let mut st = self.state.lock();
            st.position_ms = (pos * 1000.0) as u64;
            let changed = st.index != Some(seg.index);
            st.index = Some(seg.index);
            changed
        };
        if changed_track {
            // Sleep timer "end of track": pause when the next track becomes audible.
            let eot = {
                let mut st = self.state.lock();
                let eot = st.sleep.is_some_and(|s| s.end_of_track);
                if eot {
                    st.sleep = None;
                }
                eot
            };
            if eot {
                tracing::info!("zone {}: sleep timer (end of track)", self.zone_id);
                self.pause_now();
            }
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
/// Give queue items that don't have one their id.
fn stamp(items: &mut [QueueItem]) {
    for q in items.iter_mut().filter(|q| q.uid == 0) {
        q.uid = super::new_uid();
    }
}

/// Where the item at `i` ends up when the item at `from` moves to `to`.
fn moved_index(i: usize, from: usize, to: usize) -> usize {
    if i == from {
        to
    } else if from < to && i > from && i <= to {
        i - 1
    } else if to < from && i >= to && i < from {
        i + 1
    } else {
        i
    }
}

fn shuffle(items: &mut [QueueItem]) {
    let mut x = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(0x9e3779b97f4a7c15) | 1;
    for i in (1..items.len()).rev() {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        items.swap(i, (x % (i as u64 + 1)) as usize);
    }
}

#[cfg(test)]
mod move_tests {
    use super::moved_index;

    #[test]
    fn indices_follow_a_move() {
        // [a b c d e]: b (1) to 3 → [a c d b e]
        assert_eq!((0..5).map(|i| moved_index(i, 1, 3)).collect::<Vec<_>>(), vec![0, 3, 1, 2, 4]);
        // d (3) to 0 → [d a b c e]
        assert_eq!((0..5).map(|i| moved_index(i, 3, 0)).collect::<Vec<_>>(), vec![1, 2, 3, 0, 4]);
        assert_eq!(moved_index(2, 2, 2), 2);
    }
}
