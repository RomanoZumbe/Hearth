//! The server's own sound cards. Playback itself (the platform's output opener, device
//! listing) is in `hearth-core`, shared with `hearth-bridge`.

use std::sync::Arc;

pub use hearth_core::playback::*;

use super::{Output, OutputKind};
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
        Box::new(move || Ok(hearth_core::platform::current().outputs.open(&dev_id, clock::local(), hearth_core::platform::OutputMode::Shared))),
    )
}

/// Sound cards present now (virtual ones with `HEARTH_FAKE_DEVICES`).
pub fn discover(all: bool) -> Vec<Arc<Output>> {
    hearth_core::devices::outputs(all).iter().map(output).collect()
}

/// Look for the card's own volume control and, unless `use_it` is false, let Hearth's volume
/// move it (instead of scaling the samples). Called at startup, for cards plugged in later,
/// and when the choice changes. The card's level stays as it is; the slider follows it.
pub fn setup_volume(o: &Arc<Output>, use_it: bool) {
    use hearth_core::mixer::{self, Control, Level};
    let Some(dev) = o.id.strip_prefix("local:") else { return };
    o.detach_volume();
    let Some(mixer) = mixer::find(dev) else {
        o.set_volume_control(None);
        return;
    };
    o.set_volume_control(Some(mixer.describe()));
    if !use_it {
        return;
    }
    let (weak, id) = (Arc::downgrade(o), o.id.clone());
    let desc = mixer.describe();
    match Control::start(mixer, std::time::Duration::from_secs(1), move |l: Level| {
        if let Some(o) = weak.upgrade() {
            o.note_device_level(l.volume, l.muted);
            super::volume_changed(&id);
        }
    }) {
        Ok((ctl, first)) => {
            tracing::info!("{}: volume through its {desc} (now {}%{})", o.name(), first.volume, if first.muted { ", muted" } else { "" });
            let ctl = Arc::new(ctl);
            o.attach_volume(Box::new(move |v, m| ctl.set(Level { volume: v, muted: m })), first.volume, first.muted);
        }
        Err(e) => tracing::warn!("{}: can't use its {desc}: {e:#}", o.name()),
    }
}
