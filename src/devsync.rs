//! Where a self-buffering device (MPD, UPnP/Sonos) really is in Hearth's stream.
//!
//! Such devices start whenever they have buffered enough and then play on their own crystal,
//! so a fixed calibrated latency can't keep them in sync (group sync plan, `plan/groupsync.md`).
//! This module measures them while they play Hearth's stream:
//!
//! * **Position** (MPD `status` → `elapsed`, milliseconds): each reading says which stream
//!   position the device had at the middle of the request, which gives one delay sample:
//!   *when it played* minus *when Hearth meant it to play*.
//! * **Ticks** (UPnP `GetPositionInfo` → `RelTime`, whole seconds): a reading only says the
//!   position was somewhere within a second. Each reading bounds the moment position 0 was
//!   heard (`T0`); polls aimed at the predicted next tick halve that interval, so a few seconds
//!   of polling pin it down to about the request's round trip.
//!
//! The samples of the last two minutes are fitted with a line: delay now, and drift in ppm
//! (the device's clock against Hearth's). Phase 3 only measures and reports; later phases use it
//! to line outputs up.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, OnceLock};

use serde::Serialize;

use crate::clock;

const SEC: i64 = 1_000_000_000;
/// Samples used for the fit.
const FIT_WINDOW: i64 = 120 * SEC;
/// Tick constraints kept (short, so drift doesn't make them contradict each other).
const TICK_WINDOW: i64 = 20 * SEC;
/// A tick interval narrower than this gives a delay sample.
const TICK_GOOD: i64 = 200_000_000;
/// Readings whose request took longer than this say too little.
const MAX_RTT: i64 = 250_000_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Method {
    /// The device reports its position in milliseconds (MPD).
    Position,
    /// The device reports whole seconds (UPnP `RelTime`, Sonos).
    Ticks,
}

#[derive(Debug, Clone, Copy)]
struct Sample {
    t: i64,
    delay: f64,
    err: f64,
}

#[derive(Default)]
struct Inner {
    /// Hearth's play-at time (ns) of the stream's first frame; `None` while nothing plays.
    frame0: Option<i64>,
    samples: VecDeque<Sample>,
    /// Tick constraints: (time, lowest T0, highest T0).
    ticks: VecDeque<(i64, i64, i64)>,
    last_tick_sample: Option<i64>,
    /// Round trip of recent requests (ns), to aim polls.
    rtt: i64,
    /// Corrections Hearth made in the device's stream: (stream position ns, ns added; negative:
    /// removed). Audio after such a point plays that much later (earlier) than planned.
    corrections: Vec<(i64, i64)>,
    /// Latest known device position: (time, stream position ns).
    last_pos: Option<(i64, i64)>,
    /// Samples that disagree with the fit; three in a row mean the device jumped.
    suspect: Vec<Sample>,
    /// Jumps seen (rebuffering, a skipped stretch).
    jumps: u64,
}

/// Net correction (ns) at stream position `pos`.
fn cum(corr: &[(i64, i64)], pos: i64) -> i64 {
    corr.iter().filter(|(q, _)| *q <= pos).map(|(_, d)| d).sum()
}

/// Least-squares line through samples: (delay at time `at`, slope).
fn fit(s: &VecDeque<Sample>, at: i64) -> Option<(f64, Option<f64>)> {
    let first = s.front()?;
    let last = s.back()?;
    let span = (last.t - first.t) as f64;
    let n = s.len() as f64;
    let tbar = s.iter().map(|x| x.t as f64).sum::<f64>() / n;
    let dbar = s.iter().map(|x| x.delay).sum::<f64>() / n;
    if s.len() >= 3 && span >= 5.0 * SEC as f64 {
        let sxx: f64 = s.iter().map(|x| (x.t as f64 - tbar).powi(2)).sum();
        let sxy: f64 = s.iter().map(|x| (x.t as f64 - tbar) * (x.delay - dbar)).sum();
        let b = sxy / sxx;
        Some((dbar + b * (at as f64 - tbar), Some(b)))
    } else {
        Some((dbar, None))
    }
}

/// Measurements for one output.
pub struct DevSync {
    pub method: Method,
    inner: parking_lot::Mutex<Inner>,
    /// The estimate when the last stream ended, and when.
    last: parking_lot::Mutex<Option<(std::time::Instant, Estimate)>>,
}

/// What the measurements say now.
#[derive(Debug, Clone, Serialize)]
pub struct Estimate {
    pub method: Method,
    /// How much later than planned the device plays (ms): positive = behind Hearth's clock.
    pub delay_ms: f64,
    /// The device's clock against Hearth's: positive = it runs fast. Needs 20 s of samples.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub drift_ppm: Option<f64>,
    /// Rough uncertainty of `delay_ms` (ms).
    pub accuracy_ms: f64,
    pub samples: usize,
    /// Time covered by the samples (s).
    pub span_s: f64,
    /// When Hearth meant the stream's first frame to play (Unix ms), for comparisons.
    pub stream_start_unix_ms: f64,
    /// Audio Hearth added to the device's stream to keep it in step (ms; negative: removed).
    pub corrections_ms: f64,
    /// Times the device jumped (rebuffered) during this stream.
    pub jumps: u64,
}

fn registry() -> &'static parking_lot::Mutex<HashMap<String, Arc<DevSync>>> {
    static R: OnceLock<parking_lot::Mutex<HashMap<String, Arc<DevSync>>>> = OnceLock::new();
    R.get_or_init(Default::default)
}

/// The measurements of an output, created on first use.
pub fn for_output(output_id: &str, method: Method) -> Arc<DevSync> {
    registry().lock().entry(output_id.to_string()).or_insert_with(|| Arc::new(DevSync::new(method))).clone()
}

pub fn get(output_id: &str) -> Option<Arc<DevSync>> {
    registry().lock().get(output_id).cloned()
}

/// Server time (ns) as Unix milliseconds.
pub fn unix_ms(t: i64) -> f64 {
    let now_unix = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64() * 1000.0).unwrap_or(0.0);
    now_unix - (clock::now_ns() - t) as f64 / 1e6
}

impl DevSync {
    pub fn new(method: Method) -> Self {
        Self { method, inner: parking_lot::Mutex::new(Inner { rtt: 20_000_000, ..Default::default() }), last: Default::default() }
    }

    /// A new stream starts on the device; `frame0` is Hearth's play-at time of its first frame.
    pub fn start(&self, frame0: i64) {
        let mut i = self.inner.lock();
        let rtt = i.rtt;
        *i = Inner { frame0: Some(frame0), rtt, ..Default::default() };
    }

    /// The current estimate, or the one from a stream that ended at most `max_age` ago.
    pub fn recent(&self, max_age: std::time::Duration) -> Option<Estimate> {
        self.estimate().or_else(|| self.last.lock().as_ref().filter(|(t, _)| t.elapsed() <= max_age).map(|(_, e)| e.clone()))
    }

    /// The stream ended: nothing to measure until the next one.
    pub fn stop(&self) {
        if let Some(e) = self.estimate() {
            *self.last.lock() = Some((std::time::Instant::now(), e));
        }
        let mut i = self.inner.lock();
        let rtt = i.rtt;
        *i = Inner { rtt, ..Default::default() };
    }

    pub fn active(&self) -> bool {
        self.inner.lock().frame0.is_some()
    }

    fn note_rtt(i: &mut Inner, rtt: i64) {
        i.rtt = (i.rtt * 7 + rtt) / 8;
    }

    /// A position reading (ns into the stream), requested at `sent` and answered at `recv`.
    pub fn add_position(&self, sent: i64, recv: i64, pos_ns: i64) {
        let mut i = self.inner.lock();
        let Some(frame0) = i.frame0 else { return };
        let rtt = recv - sent;
        if !(0..=MAX_RTT).contains(&rtt) || pos_ns <= 0 {
            return;
        }
        Self::note_rtt(&mut i, rtt);
        let mid = sent + rtt / 2;
        i.last_pos = Some((mid, pos_ns));
        // the device's own delay: corrections Hearth made in its stream are added when reported
        let delay = (mid - (frame0 + pos_ns)) as f64;
        Self::push(&mut i, Sample { t: mid, delay, err: rtt as f64 / 2.0 + 500_000.0 }, 30e6);
    }

    /// Add a sample, unless it disagrees with the fit: then it waits as a suspect, and three
    /// disagreeing samples in a row replace the fit (the device jumped).
    fn push(i: &mut Inner, x: Sample, jump: f64) {
        let pred = if i.samples.len() >= 5 { fit(&i.samples, x.t).map(|f| f.0) } else { None };
        if pred.is_some_and(|p| (x.delay - p).abs() > jump) {
            i.suspect.push(x);
            if i.suspect.len() >= 3 {
                i.samples = std::mem::take(&mut i.suspect).into();
                i.jumps += 1;
            }
            return;
        }
        i.suspect.clear();
        i.samples.push_back(x);
        Self::trim(i, x.t);
    }

    /// A whole-second reading: the device said `secs` somewhere between `sent` and `recv`.
    pub fn add_ticks(&self, sent: i64, recv: i64, secs: i64) {
        let mut i = self.inner.lock();
        let Some(frame0) = i.frame0 else { return };
        let rtt = recv - sent;
        // Position 0 also means "still buffering": only later seconds say something.
        if !(0..=MAX_RTT).contains(&rtt) || secs < 1 {
            return;
        }
        Self::note_rtt(&mut i, rtt);
        // secs = floor((t − T0) / 1 s) for some t in [sent, recv].
        let (lo, hi) = (sent - (secs + 1) * SEC, recv - secs * SEC);
        i.ticks.push_back((sent, lo, hi));
        while i.ticks.front().is_some_and(|(t, _, _)| sent - t > TICK_WINDOW) {
            i.ticks.pop_front();
        }
        // Contradictions (a jump, or drift over the window): keep the newer readings.
        let (l, h) = loop {
            let l = i.ticks.iter().map(|x| x.1).max().unwrap();
            let h = i.ticks.iter().map(|x| x.2).min().unwrap();
            if l <= h || i.ticks.len() == 1 {
                break (l, h);
            }
            i.ticks.pop_front();
        };
        if h - l < TICK_GOOD {
            let err = (h - l) as f64 / 2.0;
            let t0 = (l + h) / 2;
            // One sample per second; a sharper reading within that second replaces it.
            if i.last_tick_sample.is_some_and(|t| sent - t < SEC) {
                if i.samples.back().is_some_and(|s| err < s.err) {
                    i.samples.pop_back();
                } else {
                    return;
                }
            } else {
                i.last_tick_sample = Some(sent);
            }
            // Coarse early samples say much less than this one: let them go.
            i.samples.retain(|s| s.err <= (err * 3.0).max(5_000_000.0));
            let pos = sent - t0;
            i.last_pos = Some((sent, pos));
            let delay = (t0 - frame0) as f64;
            Self::push(&mut i, Sample { t: sent, delay, err }, 60e6);
        }
    }

    /// Hearth added `ns` of audio (silence, repeated frames; negative: removed frames) at
    /// stream position `pos_ns`: what follows plays that much later. Readings of positions
    /// after it are mapped back onto Hearth's timeline.
    pub fn correct(&self, pos_ns: i64, ns: i64) {
        if ns != 0 {
            self.inner.lock().corrections.push((pos_ns, ns));
        }
    }

    /// Corrections made but not yet heard (ns): they are in the device's buffer.
    pub fn pending(&self, now: i64) -> i64 {
        let i = self.inner.lock();
        let Some((t, pos)) = i.last_pos else { return i.corrections.iter().map(|c| c.1).sum() };
        let here = pos + (now - t);
        i.corrections.iter().filter(|(q, _)| *q > here).map(|(_, d)| d).sum()
    }

    /// Whether the measurement is good enough to start a group on.
    pub fn ready(&self) -> bool {
        self.estimate().is_some_and(|e| match e.method {
            Method::Position => e.samples >= 3,
            Method::Ticks => e.accuracy_ms <= 30.0,
        })
    }

    fn trim(i: &mut Inner, now: i64) {
        while i.samples.front().is_some_and(|s| now - s.t > FIT_WINDOW) {
            i.samples.pop_front();
        }
    }

    /// When to read the next whole-second position (the time to send the request). Quick polls
    /// until the first tick is seen. While the tick's moment is still uncertain, readings step
    /// through the window where the next tick can happen: each one moves the window's start
    /// up until the tick shows, so one second narrows it to the step. Once it is narrow, one
    /// reading per tick, aimed at its middle, keeps it there.
    pub fn next_tick_poll(&self, now: i64) -> i64 {
        let i = self.inner.lock();
        if i.ticks.is_empty() {
            return now + 250_000_000;
        }
        let l = i.ticks.iter().map(|x| x.1).max().unwrap();
        let h = i.ticks.iter().map(|x| x.2).min().unwrap();
        let (w, half_rtt) = (h - l, i.rtt / 2);
        if w > 60_000_000 {
            // the next window [l + k s, h + k s] that hasn't passed yet
            let k = ((now + half_rtt - h) as f64 / SEC as f64).ceil() as i64;
            let step = (w / 8).max(2 * i.rtt).max(20_000_000);
            return (l + k * SEC + step / 2 - half_rtt).max(now + 20_000_000);
        }
        let mid = (l + h) / 2;
        // the next tick at least 300 ms away, reached when the request is half-way there
        let k = ((now + 300_000_000 - mid) as f64 / SEC as f64).ceil() as i64;
        mid + k * SEC - half_rtt
    }

    pub fn estimate(&self) -> Option<Estimate> {
        let i = self.inner.lock();
        let frame0 = i.frame0?;
        let corrections_ms = i.corrections.iter().map(|c| c.1).sum::<i64>() as f64 / 1e6;
        let jumps = i.jumps;
        let s: Vec<Sample> = i.samples.iter().copied().collect();
        let first = s.first()?;
        let last = s.last()?;
        let span = (last.t - first.t) as f64;
        let now = clock::now_ns();
        let n = s.len() as f64;
        let tbar = s.iter().map(|x| x.t as f64).sum::<f64>() / n;
        let dbar = s.iter().map(|x| x.delay).sum::<f64>() / n;
        let (delay, slope) = if s.len() >= 3 && span >= 5.0 * SEC as f64 {
            let sxx: f64 = s.iter().map(|x| (x.t as f64 - tbar).powi(2)).sum();
            let sxy: f64 = s.iter().map(|x| (x.t as f64 - tbar) * (x.delay - dbar)).sum();
            let b = sxy / sxx;
            (dbar + b * (now as f64 - tbar), Some(b))
        } else {
            (dbar, None)
        };
        let resid = match slope {
            Some(b) => (s.iter().map(|x| (x.delay - (dbar + b * (x.t as f64 - tbar))).powi(2)).sum::<f64>() / n).sqrt(),
            None => (s.iter().map(|x| (x.delay - dbar).powi(2)).sum::<f64>() / n).sqrt(),
        };
        let err = match self.method {
            Method::Position => s.iter().map(|x| x.err).sum::<f64>() / n,
            Method::Ticks => last.err,
        };
        // Audio Hearth added (or removed) up to where the device is now plays that much later.
        let played = i.last_pos.map_or(0, |(t, pos)| cum(&i.corrections, pos + (now - t)));
        let delay = delay + played as f64;
        Some(Estimate {
            method: self.method,
            delay_ms: (delay / 1e5).round() / 10.0,
            // the delay grows when the device runs slow: drift is the opposite of the slope
            drift_ppm: slope.filter(|_| span >= 20.0 * SEC as f64).map(|b| (-b * 1e7).round() / 10.0),
            accuracy_ms: ((resid.max(err)) / 1e5).round() / 10.0,
            samples: s.len(),
            span_s: (span / 1e8).round() / 10.0,
            stream_start_unix_ms: unix_ms(frame0),
            corrections_ms: (corrections_ms * 10.0).round() / 10.0,
            jumps,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: i64 = 1_000_000;

    /// A device that started 700 ms late and runs 300 ppm fast, read every second with a
    /// 2–8 ms round trip: the fit finds both.
    #[test]
    fn position_readings() {
        let d = DevSync::new(Method::Position);
        let base = clock::now_ns() - 60 * SEC;
        d.start(base);
        for k in 0..60 {
            let sent = base + 700 * MS + k * SEC + (k % 5) * 3 * MS;
            let rtt = (2 + (k * 7) % 7) * MS;
            let mid = sent + rtt / 2;
            // device position at `mid`: started at base + 700 ms, running 300 ppm fast
            let pos = ((mid - base - 700 * MS) as f64 * 1.0003) as i64;
            d.add_position(sent, sent + rtt, pos);
        }
        let e = d.estimate().unwrap();
        let elapsed = (clock::now_ns() - base - 700 * MS) as f64;
        let truth = 700.0 - elapsed * 0.0003 / 1e6; // delay now (ms)
        assert!((e.delay_ms - truth).abs() < 1.0, "{e:?} vs {truth}");
        let ppm = e.drift_ppm.unwrap();
        assert!((ppm - 300.0).abs() < 10.0, "{ppm}");
        assert_eq!(e.method, Method::Position);
    }

    /// Whole seconds only, read at the times `next_tick_poll` asks for: within ~10 ms after a
    /// few seconds, with a 10 ms round trip.
    #[test]
    fn tick_readings_converge() {
        let d = DevSync::new(Method::Ticks);
        let base = clock::now_ns() - 40 * SEC;
        d.start(base);
        let t0 = base + 2_345 * MS; // position 0 heard 2.345 s after Hearth planned it
        let rtt = 10 * MS;
        let mut now = base + 2 * SEC;
        let mut polls = 0;
        while now < base + 38 * SEC {
            now = d.next_tick_poll(now).max(now + 50 * MS);
            let dev = now + rtt / 2;
            let secs = ((dev - t0) as f64 / SEC as f64).floor() as i64;
            d.add_ticks(now, now + rtt, secs);
            now += rtt;
            polls += 1;
        }
        let e = d.estimate().unwrap();
        assert!((e.delay_ms - 2345.0).abs() < 10.0, "{e:?}");
        assert!(e.accuracy_ms < 15.0, "{e:?}");
        assert!(polls < 80, "{polls} polls");
        // nothing before position 1, nothing after stop
        d.stop();
        assert!(d.estimate().is_none());
        d.start(base);
        d.add_ticks(base + SEC, base + SEC + rtt, 0);
        assert!(d.estimate().is_none());
    }

    /// Stepping through the window: within 30 ms about 3 s after the first tick is seen.
    #[test]
    fn ticks_ready_quickly() {
        let d = DevSync::new(Method::Ticks);
        let base = clock::now_ns() - 30 * SEC;
        d.start(base);
        let t0 = base + 2_345 * MS;
        let rtt = 8 * MS;
        let mut now = base;
        let mut ready_at = None;
        while now < base + 20 * SEC && ready_at.is_none() {
            now = d.next_tick_poll(now).max(now + 10 * MS);
            let secs = ((now + rtt / 2 - t0) as f64 / SEC as f64).floor() as i64;
            d.add_ticks(now, now + rtt, secs);
            now += rtt;
            if d.ready() {
                ready_at = Some(now);
            }
        }
        let ready_at = ready_at.expect("never ready");
        // first tick (position 1) is heard at t0 + 1 s
        let after = (ready_at - (t0 + SEC)) as f64 / 1e9;
        assert!(after < 3.5, "ready {after:.2} s after the first tick");
        let e = d.estimate().unwrap();
        assert!((e.delay_ms - 2345.0).abs() < 30.0, "{e:?}");
    }

    /// Corrections in the stream are mapped back; a lasting jump replaces the fit.
    #[test]
    fn corrections_and_jumps() {
        let d = DevSync::new(Method::Position);
        let base = clock::now_ns() - 40 * SEC;
        d.start(base);
        // 500 ms late; Hearth adds 200 ms at stream position 10 s
        d.correct(10 * SEC, 200 * MS);
        for k in 1..30 {
            let mid = base + 500 * MS + k * SEC;
            let heard = k * SEC; // stream position playing now
            d.add_position(mid - MS, mid + MS, heard);
        }
        // positions past 10 s include the 200 ms: the delay grows by it from there
        let e = d.estimate().unwrap();
        assert!((e.delay_ms - 700.0).abs() < 60.0 || e.jumps == 1, "{e:?}");
        assert_eq!(e.corrections_ms, 200.0);
        // a device that suddenly plays 300 ms later (rebuffered) for three readings: a jump
        let d = DevSync::new(Method::Position);
        d.start(base);
        for k in 1..20 {
            let mid = base + 500 * MS + k * SEC;
            d.add_position(mid - MS, mid + MS, k * SEC);
        }
        for k in 20..23 {
            let mid = base + 800 * MS + k * SEC;
            d.add_position(mid - MS, mid + MS, k * SEC);
        }
        let e = d.estimate().unwrap();
        assert_eq!(e.jumps, 1);
        assert!((e.delay_ms - 800.0).abs() < 2.0, "{e:?}");
        assert!(d.pending(base + 30 * SEC) == 0);
    }

    #[test]
    fn slow_or_bad_readings_ignored() {
        let d = DevSync::new(Method::Position);
        d.add_position(0, 1, 5); // no stream
        let base = clock::now_ns();
        d.start(base);
        d.add_position(base + SEC, base + SEC + 400 * MS, SEC); // 400 ms round trip
        d.add_position(base + SEC, base + SEC + MS, 0); // position 0
        assert!(d.estimate().is_none());
        d.add_position(base + 2 * SEC, base + 2 * SEC + 2 * MS, SEC);
        let e = d.estimate().unwrap();
        assert!((e.delay_ms - 1001.0).abs() < 0.2, "{e:?}");
        assert!(e.drift_ppm.is_none());
    }
}
