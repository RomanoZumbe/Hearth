//! Speaker setup stages: bass management, routing, levels and polarity, distances (phase 2).

use serde::{Deserialize, Serialize};

use super::{Correction, Stage};

/// The output's speaker setup (filled in by phase 2).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Speakers {}

impl Speakers {
    pub fn validate(&mut self) -> anyhow::Result<()> {
        Ok(())
    }
}

pub fn build_crossover(_: &Correction, _: u32, _: usize) -> Option<Box<dyn Stage>> {
    None
}
pub fn build_routing(_: &Correction, _: u32, _: usize) -> Option<Box<dyn Stage>> {
    None
}
pub fn build_level(_: &Correction, _: u32, _: usize) -> Option<Box<dyn Stage>> {
    None
}
pub fn build_delay(_: &Correction, _: u32, _: usize) -> Option<Box<dyn Stage>> {
    None
}
pub fn level_boost_db(_: &Correction, _: f64) -> f64 {
    0.0
}
pub fn acoustic_latency_ns(_: &Correction) -> i64 {
    0
}
