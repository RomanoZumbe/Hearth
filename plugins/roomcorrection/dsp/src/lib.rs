//! Signal processing of Hearth's room correction plugin (room correction plan, part B):
//!
//! - [`measure`]: the exponential sine sweep, its inverse filter, deconvolving a recording into
//!   an impulse response, the frequency response with a frequency-dependent window, fractional
//!   octave smoothing, microphone calibration files, and averaging several positions;
//! - [`peq`]: the response of the correction's parametric bands (the same RBJ biquads as
//!   Hearth's EQ and correction chain);
//! - [`fit`]: target curves and fitting parametric bands towards a target, cuts free, boosts
//!   limited and never into deep nulls;
//! - [`levels`]: matching the two sides of a stereo pair by measuring (their perceptual levels,
//!   the next speaker level to try);
//! - [`import`]: filters made with other tools: REW / Equalizer APO / AutoEQ text, impulse
//!   responses as WAV, a zip with one per sample rate, or a convolver `.cfg` matrix.
//!
//! Plain Rust: tested natively (`cargo test` in this folder), compiled into the plugin's WASM.

pub mod fit;
pub mod import;
pub mod levels;
pub mod measure;
pub mod peq;

/// The rate everything is measured at.
pub const RATE: u32 = 48_000;
