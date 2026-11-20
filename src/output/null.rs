//! Simulated output: "plays" audio against the reference clock and discards it.

use std::sync::Arc;

use anyhow::Result;

use super::{Output, OutputKind, Sink};
use crate::audio::Format;
use crate::clock::{self, RefClock};

pub fn output(n: u32) -> Arc<Output> {
    Output::new(
        format!("null-{n}"),
        format!("Virtual Output {n}"),
        OutputKind::Null,
        Box::new(|| Ok(Box::new(NullSink { fmt: None, end_at: 0, clock: clock::local() }) as Box<dyn Sink>)),
    )
}

struct NullSink {
    fmt: Option<Format>,
    end_at: i64,
    clock: RefClock,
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
        self.end_at = play_at + clock::frames_to_ns(frames, fmt.rate);
        Ok(())
    }

    fn flush(&mut self) {
        self.end_at = 0;
    }

    fn drain(&mut self) {
        clock::sleep_until(&self.clock, self.end_at);
        self.end_at = 0;
    }
}
