//! Time base for synchronized playback.
//!
//! All audio carries a "play at" timestamp in *reference time*: nanoseconds on the server's
//! monotonic clock. On the server the reference clock is the local clock; an endpoint's
//! reference clock is its local clock plus the offset estimated by time sync.

use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Instant;

static EPOCH: OnceLock<Instant> = OnceLock::new();

/// Monotonic nanoseconds since process start.
pub fn now_ns() -> i64 {
    EPOCH.get_or_init(Instant::now).elapsed().as_nanos() as i64
}

pub type RefClock = Arc<dyn Fn() -> i64 + Send + Sync>;

/// The server's own clock.
pub fn local() -> RefClock {
    Arc::new(now_ns)
}

/// Local clock shifted by a continuously updated offset (endpoint side).
pub fn with_offset(offset: Arc<AtomicI64>) -> RefClock {
    Arc::new(move || now_ns() + offset.load(Ordering::Relaxed))
}

pub fn frames_to_ns(frames: u64, rate: u32) -> i64 {
    (frames as i128 * 1_000_000_000 / rate as i128) as i64
}

pub fn ns_to_frames(ns: i64, rate: u32) -> i64 {
    (ns as i128 * rate as i128 / 1_000_000_000) as i64
}

pub fn sleep_until(clock: &RefClock, t: i64) {
    let d = t - clock();
    if d > 0 {
        std::thread::sleep(std::time::Duration::from_nanos(d as u64));
    }
}
