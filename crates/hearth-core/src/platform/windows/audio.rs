//! WASAPI devices through cpal: every playback endpoint is an output, its endpoint id the
//! stable id. Shared mode goes through Windows' mixer (which may resample to its mix format);
//! exclusive mode is Hearth's own sink ([`super::exclusive`]).

use std::collections::HashSet;
use std::sync::Arc;

use crate::clock::RefClock;
use crate::platform::cpal_audio::Naming;
use crate::platform::{OutputMode, OutputOpener};
use crate::playback::LocalSink;
use crate::signal::{Quality, Step};
use crate::sink::Sink;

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
        Step::new("mixer", Some(Quality::High), "Windows mixer").detail("shared mode: Windows mixes and resamples to the device's mix format; switch the speaker to exclusive for bit-perfect playback")
    }
}

pub struct WasapiOutputs;

impl OutputOpener for WasapiOutputs {
    fn open(&self, id: &str, clock: RefClock, mode: OutputMode) -> Box<dyn Sink> {
        match mode {
            OutputMode::Shared => Box::new(LocalSink::new(id.to_string(), clock)),
            OutputMode::Exclusive => Box::new(LocalSink::with_device(id.to_string(), clock, Arc::new(super::exclusive::Exclusive))),
        }
    }

    fn exclusive_available(&self, _id: &str) -> bool {
        true
    }
}
