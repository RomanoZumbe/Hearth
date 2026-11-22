//! The server's own sound cards. Playback itself (`LocalSink`, device listing) is in
//! `hearth-core`, shared with `hearth-bridge`.

use std::sync::Arc;

pub use hearth_core::playback::*;

use super::{Output, OutputKind, Sink};
use crate::clock;

pub fn discover(all: bool) -> Vec<Arc<Output>> {
    list_devices(all)
        .into_iter()
        .map(|d| {
            let dev_id = d.id.clone();
            Output::new(
                format!("local:{}", d.id),
                d.name,
                OutputKind::Local,
                Box::new(move || Ok(Box::new(LocalSink::new(dev_id.clone(), clock::local())) as Box<dyn Sink>)),
            )
        })
        .collect()
}
