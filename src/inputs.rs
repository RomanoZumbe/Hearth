//! The server's own audio inputs (line in, microphone, USB ADC) as live inputs.
//!
//! Every input the machine has is listed in Settings → Speakers, but it only becomes a live
//! input once switched on there (a microphone could otherwise be recorded from anywhere on the
//! network). Even then it's recorded only while a zone plays it. The choice and custom names
//! are kept in the settings table (`inputs` key). Inputs come and go with the device watcher.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, OnceLock};

use anyhow::{Result, anyhow, bail};
use hearth_core::devices::InputDevice;
use hearth_core::input;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};

use crate::capture::{self, Backend, LoopRule, Source, SourceKind};
use crate::settings::Settings;

/// What the user chose, persisted as JSON.
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
struct Choices {
    /// Source ids that are switched on.
    #[serde(default)]
    enabled: HashSet<String>,
    /// Custom names by source id.
    #[serde(default)]
    names: HashMap<String, String>,
}

struct State {
    settings: Arc<Settings>,
    /// Shown as the device the audio comes from ("Live from <host>").
    host: String,
    present: Vec<InputDevice>,
    choices: Choices,
}

fn state() -> &'static Mutex<Option<State>> {
    static S: OnceLock<Mutex<Option<State>>> = OnceLock::new();
    S.get_or_init(|| Mutex::new(None))
}

/// Live-input id of a device ("in:" + its id made URL-safe).
pub fn source_id(dev_id: &str) -> String {
    format!("in:{}", crate::endpoint::url_safe(dev_id))
}

/// One input for the settings page.
#[derive(Debug, Clone, Serialize)]
pub struct InputEntry {
    /// Live-input id.
    pub id: String,
    /// Device id (ALSA name).
    pub device_id: String,
    /// Name shown everywhere (custom or the device's).
    pub name: String,
    /// The device's own name.
    pub device_name: String,
    pub rate: u32,
    pub channels: u16,
    pub bits: Option<u16>,
    pub enabled: bool,
    /// Being recorded right now.
    pub active: bool,
}

/// Start with the inputs found at startup; registers the ones that are switched on.
pub fn start(settings: Arc<Settings>, present: Vec<InputDevice>) {
    let choices: Choices = settings.kv("inputs").and_then(|j| serde_json::from_str(&j).ok()).unwrap_or_default();
    let host = hearth_core::hostname("Hearth").split('.').next().unwrap_or("Hearth").to_string();
    for d in &present {
        tracing::info!("audio input: {} ({}, {} Hz, {} ch){}", d.name, d.id, d.rate, d.channels, if choices.enabled.contains(&source_id(&d.id)) { "" } else { ", off" });
    }
    *state().lock() = Some(State { settings, host, present, choices });
    sync();
}

/// Register exactly the inputs that are present and switched on (with their current names).
fn sync() {
    let wanted: Vec<Arc<Source>> = {
        let st = state().lock();
        let Some(st) = st.as_ref() else { return };
        st.present
            .iter()
            .filter(|d| st.choices.enabled.contains(&source_id(&d.id)))
            .map(|d| {
                let id = source_id(&d.id);
                let name = st.choices.names.get(&id).cloned().unwrap_or_else(|| d.name.clone());
                Source::with_format(
                    id,
                    name,
                    st.host.clone(),
                    SourceKind::Input,
                    crate::audio::Format { rate: d.rate, channels: d.channels },
                    d.bits,
                    LoopRule::None,
                    Box::new(InputBackend::new(d.clone())),
                )
            })
            .collect()
    };
    let ours = |id: &str| id.starts_with("in:");
    for old in capture::list().into_iter().filter(|s| ours(&s.id)) {
        let keep = wanted.iter().any(|w| w.id == old.id && w.name == old.name && w.format.rate == old.rate && w.format.channels == old.channels);
        if !keep {
            capture::unregister(&old.id);
        }
    }
    for w in wanted {
        if capture::get(&w.id).is_none() {
            capture::register(w);
        }
    }
}

/// All inputs present on this machine, switched on or not.
pub fn entries() -> Vec<InputEntry> {
    let st = state().lock();
    let Some(st) = st.as_ref() else { return Vec::new() };
    st.present
        .iter()
        .map(|d| {
            let id = source_id(&d.id);
            InputEntry {
                name: st.choices.names.get(&id).cloned().unwrap_or_else(|| d.name.clone()),
                device_id: d.id.clone(),
                device_name: d.name.clone(),
                rate: d.rate,
                channels: d.channels,
                bits: d.bits,
                enabled: st.choices.enabled.contains(&id),
                active: capture::get(&id).is_some_and(|s| s.info().active),
                id,
            }
        })
        .collect()
}

/// Whether `id` is one of this server's inputs (present or remembered).
pub fn is_ours(id: &str) -> bool {
    id.starts_with("in:")
}

fn update(id: &str, f: impl FnOnce(&mut Choices)) -> Result<()> {
    {
        let mut guard = state().lock();
        let st = guard.as_mut().ok_or_else(|| anyhow!("audio inputs are turned off (inputs = false)"))?;
        if !st.present.iter().any(|d| source_id(&d.id) == id) {
            bail!("no such audio input: {id}");
        }
        f(&mut st.choices);
        st.settings.set_kv("inputs", &serde_json::to_string(&st.choices)?)?;
    }
    sync();
    if let Some(tx) = crate::capture::events_tx() {
        let _ = tx.send(crate::events::Event::InputsChanged);
    }
    Ok(())
}

/// Switch an input on (it becomes a live input) or off (stops any recording at once).
pub fn set_enabled(id: &str, enabled: bool) -> Result<()> {
    update(id, |c| {
        if enabled {
            c.enabled.insert(id.to_string());
        } else {
            c.enabled.remove(id);
        }
    })
}

/// Give an input a name of its own (`None` or empty: the device's name).
pub fn set_name(id: &str, name: Option<&str>) -> Result<()> {
    let name = name.map(str::trim).filter(|n| !n.is_empty()).map(|n| n.chars().take(60).collect::<String>());
    update(id, |c| match name {
        Some(n) => {
            c.names.insert(id.to_string(), n);
        }
        None => {
            c.names.remove(id);
        }
    })
}

/// Inputs plugged in or removed (from the device watcher).
pub fn devices_changed(added: &[InputDevice], removed: &[String]) {
    {
        let mut guard = state().lock();
        let Some(st) = guard.as_mut() else { return };
        st.present.retain(|d| !removed.contains(&d.id));
        for a in added {
            st.present.retain(|d| d.id != a.id);
            st.present.push(a.clone());
        }
    }
    sync();
    if let Some(tx) = crate::capture::events_tx() {
        let _ = tx.send(crate::events::Event::InputsChanged);
    }
}

/// Records one input while a zone plays it.
struct InputBackend {
    dev: InputDevice,
    capture: Arc<Mutex<Option<input::Capture>>>,
}

impl InputBackend {
    fn new(dev: InputDevice) -> Self {
        Self { dev, capture: Arc::new(Mutex::new(None)) }
    }
}

/// Stop a capture without blocking the thread that asks: `stop` can be called from the
/// capture's own thread (the last listener left while publishing), which can't join itself.
fn drop_later(c: Option<input::Capture>) {
    if let Some(c) = c {
        let _ = std::thread::Builder::new().name("input-stop".into()).spawn(move || drop(c));
    }
}

impl Backend for InputBackend {
    fn start(&self, src: Arc<Source>) -> Result<()> {
        let publish = src.clone();
        let slot = self.capture.clone();
        let cap = input::open(
            &self.dev,
            move |chunk| {
                publish.publish(chunk);
                true
            },
            move || {
                src.ended();
                drop_later(slot.lock().take());
            },
        )?;
        drop_later(self.capture.lock().replace(cap));
        Ok(())
    }

    fn stop(&self) {
        drop_later(self.capture.lock().take());
    }
}

impl Drop for InputBackend {
    fn drop(&mut self) {
        drop_later(self.capture.lock().take());
    }
}
