//! The convolution stage (phase 3).

use serde::{Deserialize, Serialize};

use super::{Correction, Stage};

/// An impulse response applied by convolution (filled in by phase 3).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FirConfig {}

impl FirConfig {
    pub fn validate(&self) -> anyhow::Result<()> {
        Ok(())
    }
}

pub fn build(_: &Correction, _: u32, _: usize) -> Option<Box<dyn Stage>> {
    None
}
pub fn max_boost_db(_: &Correction, _: f64) -> f64 {
    0.0
}
pub fn latency_ns(_: &Correction) -> i64 {
    0
}
