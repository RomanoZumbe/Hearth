//! The server's own sound cards. Playback itself (`LocalSink`, device listing) is in
//! `hearth-core`, shared with `hearth-bridge`.

use std::sync::Arc;

pub use hearth_core::playback::*;

use super::{Output, OutputKind, Sink};
use crate::clock;

/// Output id of a sound card.
pub fn output_id(dev_id: &str) -> String {
    format!("local:{dev_id}")
}

/// The output for one sound card.
pub fn output(d: &DeviceEntry) -> Arc<Output> {
    let dev_id = d.id.clone();
    Output::new(
        output_id(&d.id),
        d.name.clone(),
        OutputKind::Local,
        Box::new(move || Ok(Box::new(LocalSink::new(dev_id.clone(), clock::local())) as Box<dyn Sink>)),
    )
}

/// Sound cards present now (virtual ones with `HEARTH_FAKE_DEVICES`).
pub fn discover(all: bool) -> Vec<Arc<Output>> {
    hearth_core::devices::outputs(all).iter().map(output).collect()
}
