//! Hardware and system volume for sound cards: Hearth's volume slider moves the card's own
//! mixer or the system output volume (found by the platform's
//! [`crate::platform::VolumeControl`]: on Linux the ALSA mixer of direct `hw:` cards, or
//! PipeWire/PulseAudio for the `default` device), instead of scaling the samples. The audio
//! then reaches the DAC unchanged, quiet listening keeps the full resolution, and the
//! machine's own volume keys and Hearth stay in step.
//!
//! Levels are 0–100 on a loudness-like scale. Cards without a usable control (HDMI, many USB
//! DACs) keep Hearth's software volume. Tests: see [`crate::platform::fake::devices`].

use std::sync::Arc;

use anyhow::Result;

/// A mixer level: 0–100 and mute.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Level {
    pub volume: u32,
    #[serde(default)]
    pub muted: bool,
}

/// A card's volume control.
pub type Mixer = Arc<dyn crate::platform::Mixer>;

/// The volume control for a sound card id, if it has a usable one.
pub fn find(dev_id: &str) -> Option<Mixer> {
    crate::platform::current().volume.find(dev_id)
}

/// A card's mixer in use: one thread applies levels (only the latest of quick slider moves)
/// and polls for changes made on the machine (volume keys, desktop mixer), so the mixer is
/// never touched from two threads. Stops when dropped.
pub struct Control {
    mixer: Mixer,
    tx: crossbeam_channel::Sender<Option<Level>>,
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl Control {
    /// Start controlling `mixer`. `on_change` gets levels changed on the machine itself (not
    /// the ones set through [`Control::set`]); it runs on the control's thread.
    pub fn start(mixer: Mixer, poll: std::time::Duration, mut on_change: impl FnMut(Level) + Send + 'static) -> Result<(Self, Level)> {
        let first = mixer.get()?;
        let (tx, rx) = crossbeam_channel::bounded::<Option<Level>>(16);
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (m, st) = (mixer.clone(), stop.clone());
        std::thread::Builder::new().name("mixer".into()).spawn(move || {
            use crossbeam_channel::RecvTimeoutError;
            use std::sync::atomic::Ordering;
            let mut last = first;
            loop {
                match rx.recv_timeout(poll) {
                    Ok(Some(mut want)) => {
                        // Only the newest of queued levels matters.
                        while let Ok(Some(newer)) = rx.try_recv() {
                            want = newer;
                        }
                        match m.set(want) {
                            // Remember what the mixer reports now (its steps may round).
                            Ok(()) => last = m.get().unwrap_or(want),
                            Err(e) => tracing::warn!("{}: {e:#}", m.describe()),
                        }
                    }
                    Ok(None) | Err(RecvTimeoutError::Disconnected) => return,
                    Err(RecvTimeoutError::Timeout) => {}
                }
                if st.load(Ordering::Relaxed) {
                    return;
                }
                if let Ok(now) = m.get() {
                    if now != last {
                        last = now;
                        on_change(now);
                    }
                }
            }
        })?;
        Ok((Self { mixer, tx, stop }, first))
    }

    /// Ask for a level (applied on the control's thread; returns at once).
    pub fn set(&self, l: Level) {
        let _ = self.tx.try_send(Some(l));
    }

    pub fn mixer(&self) -> &Mixer {
        &self.mixer
    }
}

impl Drop for Control {
    fn drop(&mut self) {
        self.stop.store(true, std::sync::atomic::Ordering::Relaxed);
        let _ = self.tx.try_send(None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::Mixer as _;
    use crate::platform::fake::devices::FileMixer;

    #[test]
    fn control_applies_latest_and_reports_outside_changes() {
        let p = std::env::temp_dir().join(format!("hearth-mixer-ctl-{}.json", std::process::id()));
        std::fs::write(&p, r#"{"volume": 30}"#).unwrap();
        let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let s2 = seen.clone();
        let (c, first) = Control::start(Arc::new(FileMixer(p.clone())), std::time::Duration::from_millis(20), move |l| s2.lock().unwrap().push(l)).unwrap();
        assert_eq!(first.volume, 30);
        for v in [40, 50, 60] {
            c.set(Level { volume: v, muted: false });
        }
        std::thread::sleep(std::time::Duration::from_millis(150));
        assert_eq!(FileMixer(p.clone()).get().unwrap().volume, 60);
        assert!(seen.lock().unwrap().is_empty(), "own changes aren't reported back");
        std::fs::write(&p, r#"{"volume": 22, "muted": true}"#).unwrap(); // someone turns the knob
        std::thread::sleep(std::time::Duration::from_millis(150));
        assert_eq!(seen.lock().unwrap().as_slice(), &[Level { volume: 22, muted: true }]);
        drop(c);
        let _ = std::fs::remove_file(p);
    }
}
