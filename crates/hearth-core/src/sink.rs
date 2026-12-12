//! The sink interface: an open audio stream that a player writes timestamped PCM into. Used by
//! the server's outputs and by the bridge's sound cards.

use anyhow::Result;

use crate::format::Format;

/// An open audio stream. Every chunk carries the reference time (see [`crate::clock`]) at which
/// its first frame must reach the listener; the sink is responsible for hitting that time.
/// The player paces writes, so `write` normally doesn't block for long.
pub trait Sink: Send {
    /// Prepare for `fmt`. Called before the first write and whenever the source format changes;
    /// lets already-written audio finish first.
    fn configure(&mut self, fmt: Format) -> Result<()>;
    /// Queue interleaved samples. Consecutive writes after a configure/flush are contiguous.
    fn write(&mut self, play_at: i64, samples: &[f32]) -> Result<()>;
    /// Discard buffered audio (pause, seek, skip, stop).
    fn flush(&mut self);
    /// Block until everything written has been played.
    fn drain(&mut self);
    /// Whether the last `configure` could be honoured without resampling.
    fn bit_perfect(&self) -> bool {
        true
    }
    /// What this sink does to the audio (resampling, channel layout, mixer, transport), for
    /// the signal path. Volume and EQ are added by the player.
    fn signal_steps(&self) -> Vec<crate::signal::Step> {
        Vec::new()
    }
    /// Bit depth delivered to the device; `None` for float or unknown.
    fn output_bits(&self) -> Option<u16> {
        None
    }
    /// Add this much silence (ns) to what is already queued, so everything after it plays that
    /// much later. Only self-buffering network devices do something with it: lining a group
    /// up while it starts on silence. Others ignore it.
    fn insert_silence(&mut self, _ns: i64) {}
    /// How much audio (ns) the current stream holds so far, for sinks whose device reports
    /// its position in that stream (group sync maps it back onto play times).
    fn stream_pos_ns(&self) -> Option<i64> {
        None
    }
    /// Running playback statistics (counters only grow while the sink lives).
    fn stats(&self) -> SinkStats {
        SinkStats::default()
    }
}

/// Playback health of a sink, for the signal path.
#[derive(Debug, Clone, Copy, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct SinkStats {
    /// Audio that didn't play as it should: gaps (underruns) and skips/silence from resyncs.
    #[serde(default)]
    pub dropouts: u64,
    #[serde(default)]
    pub dropout_ms: f64,
    /// Of those, the times the sound card itself ran dry (ALSA xrun: the audio thread came too
    /// late, e.g. a busy CPU), which a larger network buffer can't help.
    #[serde(default)]
    pub card_dropouts: u64,
    /// Network speakers: the device restarted the stream (it had run dry or reconnected).
    #[serde(default)]
    pub interruptions: u64,
    /// Delay from writing to the DAC to sound (driver-reported), already compensated.
    #[serde(default)]
    pub latency_ms: Option<f64>,
    /// Averaged timing error against the reference clock.
    #[serde(default)]
    pub sync_error_ms: Option<f64>,
    /// Audio waiting in the device buffer.
    #[serde(default)]
    pub buffered_ms: Option<f64>,
    /// Browser endpoints: audio is blocked until someone clicks or presses a key there.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub needs_gesture: bool,
    /// Bridges: the rate and bit depth the card is actually opened with, and whether that is
    /// the stream unchanged (for the signal path of a remote card).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_rate: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_bits: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bit_perfect: Option<bool>,
}
