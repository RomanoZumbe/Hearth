//! WASAPI devices through cpal: every playback endpoint is an output, its endpoint id the
//! stable id. Shared mode goes through Windows' mixer (which may resample to its mix format).

use crate::platform::cpal_audio::Naming;
use crate::signal::{Quality, Step};
use std::collections::HashSet;

pub struct WasapiNaming;

impl Naming for WasapiNaming {
    fn wanted(&self, _id: &str, _all: bool) -> bool {
        true
    }

    fn output_name(&self, _id: &str, described: &str) -> String {
        described.to_string()
    }

    fn input_name(&self, _id: &str, described: &str) -> String {
        described.to_string()
    }

    fn duplicates(&self, _ids: &[&str]) -> HashSet<String> {
        HashSet::new()
    }

    fn direct(&self, _id: &str) -> bool {
        false
    }

    fn route_step(&self, _id: &str) -> Step {
        Step::new("mixer", Some(Quality::High), "Windows mixer").detail("shared mode: Windows mixes and resamples to the device's mix format")
    }
}
