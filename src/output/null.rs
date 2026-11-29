//! Simulated output: "plays" audio against the reference clock and discards it.
//!
//! For the tests (`HEARTH_TEST_LEVELS=1`): each output keeps the peak level of what it got per
//! 20 ms of play time, the last minute of it, readable at `GET /api/test/levels/{output}`, and
//! its K-weighted power (`crate::loudness::KMeter`) for loudness comparisons.

use std::sync::Arc;

use anyhow::Result;

use super::{Output, OutputKind, Sink};
use crate::audio::Format;
use crate::clock::{self, RefClock};

pub fn output(n: u32) -> Arc<Output> {
    let id = format!("null-{n}");
    let sink_id = id.clone();
    Output::new(id, format!("Virtual Output {n}"), OutputKind::Null, Box::new(move || Ok(Box::new(NullSink { id: sink_id.clone(), fmt: None, end_at: 0, clock: clock::local() }) as Box<dyn Sink>)))
}

struct NullSink {
    id: String,
    fmt: Option<Format>,
    end_at: i64,
    clock: RefClock,
}

/// Peak levels and K-weighted power per 20 ms of play time (reference clock ns, peak, power),
/// per output, with its meter; tests only.
type Levels = std::collections::HashMap<String, (std::collections::VecDeque<(i64, f32, f32)>, Option<(u32, usize, crate::loudness::KMeter)>)>;

fn levels() -> Option<&'static parking_lot::Mutex<Levels>> {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    static L: std::sync::OnceLock<parking_lot::Mutex<Levels>> = std::sync::OnceLock::new();
    ON.get_or_init(|| std::env::var("HEARTH_TEST_LEVELS").as_deref() == Ok("1")).then(|| L.get_or_init(Default::default))
}

fn record(id: &str, play_at: i64, rate: u32, ch: usize, samples: &[f32]) {
    let Some(l) = levels() else { return };
    let step = (rate as usize / 50).max(1);
    let mut l = l.lock();
    let (q, meter) = l.entry(id.to_string()).or_insert_with(|| (Default::default(), None));
    if meter.as_ref().is_none_or(|(r, c, _)| *r != rate || *c != ch) {
        *meter = Some((rate, ch, crate::loudness::KMeter::new(rate, ch)));
    }
    let m = &mut meter.as_mut().expect("set above").2;
    for (i, block) in samples.chunks(step * ch.max(1)).enumerate() {
        let peak = block.iter().fold(0f32, |m, x| m.max(x.abs()));
        q.push_back((play_at + clock::frames_to_ns((i * step) as u64, rate), peak, m.power(block) as f32));
    }
    while q.len() > 3000 {
        q.pop_front();
    }
}

/// A flush drops what was written for later: it's never heard.
fn forget_after(id: &str, t: i64) {
    let Some(l) = levels() else { return };
    if let Some((q, _)) = l.lock().get_mut(id) {
        while q.back().is_some_and(|(at, _, _)| *at > t) {
            q.pop_back();
        }
    }
}

/// The recorded levels of an output as (ms relative to now: negative is past, peak); tests only.
pub fn recorded_levels(id: &str) -> Option<Vec<(i64, f32)>> {
    let now = clock::now_ns();
    levels().map(|l| l.lock().get(id).map(|(q, _)| q.iter().map(|(t, p, _)| ((t - now) / 1_000_000, *p)).collect()).unwrap_or_default())
}

/// The recorded K-weighted power of an output as (ms relative to now, mean power); tests only.
pub fn recorded_power(id: &str) -> Option<Vec<(i64, f32)>> {
    let now = clock::now_ns();
    levels().map(|l| l.lock().get(id).map(|(q, _)| q.iter().map(|(t, _, w)| ((t - now) / 1_000_000, *w)).collect()).unwrap_or_default())
}

impl Sink for NullSink {
    fn configure(&mut self, fmt: Format) -> Result<()> {
        if self.fmt != Some(fmt) {
            self.drain();
            self.fmt = Some(fmt);
        }
        Ok(())
    }

    fn write(&mut self, play_at: i64, samples: &[f32]) -> Result<()> {
        let fmt = self.fmt.expect("configure before write");
        let frames = (samples.len() / fmt.channels as usize) as u64;
        record(&self.id, play_at, fmt.rate, fmt.channels as usize, samples);
        self.end_at = play_at + clock::frames_to_ns(frames, fmt.rate);
        Ok(())
    }

    fn flush(&mut self) {
        forget_after(&self.id, clock::now_ns());
        self.end_at = 0;
    }

    fn drain(&mut self) {
        clock::sleep_until(&self.clock, self.end_at);
        self.end_at = 0;
    }
}
