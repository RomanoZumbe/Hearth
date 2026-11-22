//! PCM stream format.

/// Sample rate and channel count of an interleaved f32 stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Format {
    pub rate: u32,
    pub channels: u16,
}
