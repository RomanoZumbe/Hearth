//! Physical media on live inputs: what is playing on an input (vinyl, reel-to-reel, cassette,
//! CD, …). Each input has a default medium and the media it may have (one line in behind a
//! switch box can be a tape deck or a reel-to-reel); the medium is chosen when the input is
//! played and can be changed while it plays. It shows on zones playing the input and is recorded
//! with each play, so the reports can tell vinyl from digital.

use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};

use crate::library::Library;

/// One medium.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Medium {
    pub id: String,
    pub name: String,
    /// An icon of the web app's set ("album", "reel", "cassette", "radio", …).
    pub icon: String,
    /// One of yours (can be deleted), not a built-in one.
    #[serde(default)]
    pub own: bool,
}

/// Built-in media: (id, name, icon).
pub const BUILT_IN: [(&str, &str, &str); 9] = [
    ("vinyl", "Vinyl", "album"),
    ("reel", "Reel-to-reel", "reel"),
    ("cassette", "Cassette", "cassette"),
    ("cd", "CD", "album"),
    ("minidisc", "MiniDisc", "album"),
    ("dat", "DAT", "cassette"),
    ("8track", "8-track", "cassette"),
    ("shellac", "Shellac (78s)", "album"),
    ("tuner", "Tuner", "radio"),
];
/// Icons an own medium can have.
pub const ICONS: [&str; 6] = ["album", "reel", "cassette", "radio", "mic", "wave"];

/// What an input has: its default medium and the media it may have (empty: all).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct InputMedia {
    #[serde(default)]
    pub default: Option<String>,
    #[serde(default)]
    pub allowed: Vec<String>,
}

type Notify = Box<dyn Fn(&str) + Send + Sync>;
struct Store {
    lib: Arc<Library>,
    /// What plays on an input now (chosen at play time or changed while playing).
    current: parking_lot::Mutex<HashMap<String, String>>,
    notify: Notify,
}
static STORE: OnceLock<Store> = OnceLock::new();

/// Start (call once): `notify` is told when what an input shows changes.
pub fn init(lib: Arc<Library>, notify: Notify) {
    let _ = STORE.set(Store { lib, current: parking_lot::Mutex::new(HashMap::new()), notify });
}

fn own_media(lib: &Library) -> Vec<Medium> {
    lib.meta_value("media_own").and_then(|v| serde_json::from_str(&v).ok()).unwrap_or_default()
}

fn input_config(lib: &Library) -> HashMap<String, InputMedia> {
    lib.meta_value("input_media").and_then(|v| serde_json::from_str(&v).ok()).unwrap_or_default()
}

/// Every medium: built-in ones, then yours.
pub fn all() -> Vec<Medium> {
    let mut v: Vec<Medium> = BUILT_IN.iter().map(|(id, name, icon)| Medium { id: id.to_string(), name: name.to_string(), icon: icon.to_string(), own: false }).collect();
    if let Some(s) = STORE.get() {
        v.extend(own_media(&s.lib));
    }
    v
}

pub fn get(id: &str) -> Option<Medium> {
    all().into_iter().find(|m| m.id == id)
}

/// The inputs' media settings.
pub fn inputs() -> HashMap<String, InputMedia> {
    STORE.get().map(|s| input_config(&s.lib)).unwrap_or_default()
}

/// Add one of your own media. Returns it.
pub fn add(name: &str, icon: &str) -> Result<Medium> {
    let s = STORE.get().ok_or_else(|| anyhow::anyhow!("not ready"))?;
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 40 {
        bail!("a medium needs a name of 1 to 40 characters");
    }
    if !ICONS.contains(&icon) {
        bail!("icon: one of {}", ICONS.join(", "));
    }
    if all().iter().any(|m| m.name.eq_ignore_ascii_case(name)) {
        bail!("there's already a medium called “{name}”");
    }
    let mut own = own_media(&s.lib);
    let mut id: String = name.to_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
    id = format!("own-{}", id.trim_matches('-'));
    while all().iter().any(|m| m.id == id) {
        id.push('x');
    }
    let m = Medium { id, name: name.to_string(), icon: icon.to_string(), own: true };
    own.push(m.clone());
    s.lib.set_meta_value("media_own", Some(&serde_json::to_string(&own)?))?;
    Ok(m)
}

/// Delete one of your own media (inputs using it forget it).
pub fn remove(id: &str) -> Result<bool> {
    let s = STORE.get().ok_or_else(|| anyhow::anyhow!("not ready"))?;
    let mut own = own_media(&s.lib);
    let n = own.len();
    own.retain(|m| m.id != id);
    if own.len() == n {
        return Ok(false);
    }
    s.lib.set_meta_value("media_own", Some(&serde_json::to_string(&own)?))?;
    let mut cfg = input_config(&s.lib);
    for c in cfg.values_mut() {
        c.allowed.retain(|x| x != id);
        if c.default.as_deref() == Some(id) {
            c.default = None;
        }
    }
    s.lib.set_meta_value("input_media", Some(&serde_json::to_string(&cfg)?))?;
    let changed: Vec<String> = {
        let mut cur = s.current.lock();
        let ids: Vec<String> = cur.iter().filter(|(_, m)| m.as_str() == id).map(|(k, _)| k.clone()).collect();
        for k in &ids {
            cur.remove(k);
        }
        ids
    };
    for k in changed {
        (s.notify)(&k);
    }
    Ok(true)
}

/// An input's default medium and the media it may have.
pub fn set_input(input_id: &str, m: InputMedia) -> Result<()> {
    let s = STORE.get().ok_or_else(|| anyhow::anyhow!("not ready"))?;
    let known = all();
    for id in m.allowed.iter().chain(m.default.iter()) {
        if !known.iter().any(|k| &k.id == id) {
            bail!("no such medium: {id}");
        }
    }
    if let Some(d) = &m.default {
        if !m.allowed.is_empty() && !m.allowed.contains(d) {
            bail!("the default must be one of the input's media");
        }
    }
    let mut cfg = input_config(&s.lib);
    if m == InputMedia::default() {
        cfg.remove(input_id);
    } else {
        cfg.insert(input_id.to_string(), m);
    }
    s.lib.set_meta_value("input_media", Some(&serde_json::to_string(&cfg)?))?;
    (s.notify)(input_id);
    Ok(())
}

/// What plays on an input now: the one chosen, else its default.
pub fn current(input_id: &str) -> Option<Medium> {
    let s = STORE.get()?;
    let chosen = s.current.lock().get(input_id).cloned();
    chosen.or_else(|| input_config(&s.lib).get(input_id).and_then(|c| c.default.clone())).and_then(|id| get(&id))
}

/// Choose what plays on an input (None: back to its default).
pub fn set_current(input_id: &str, medium: Option<&str>) -> Result<()> {
    let s = STORE.get().ok_or_else(|| anyhow::anyhow!("not ready"))?;
    match medium {
        Some(id) => {
            if get(id).is_none() {
                bail!("no such medium: {id}");
            }
            let cfg = input_config(&s.lib);
            if cfg.get(input_id).is_some_and(|c| !c.allowed.is_empty() && !c.allowed.iter().any(|a| a == id)) {
                bail!("that isn't one of this input's media");
            }
            s.current.lock().insert(input_id.to_string(), id.to_string());
        }
        None => {
            s.current.lock().remove(input_id);
        }
    }
    (s.notify)(input_id);
    Ok(())
}

/// Vinyl, tape and their kind: a long pause is a side being turned (AcoustID).
pub fn has_sides(m: &Medium) -> bool {
    matches!(m.id.as_str(), "vinyl" | "reel" | "cassette" | "8track" | "shellac") || (m.own && matches!(m.icon.as_str(), "album" | "reel" | "cassette"))
}

/// The MusicBrainz medium format word to prefer for a medium (AcoustID release choice).
pub fn format_hint(m: &Medium) -> Option<&'static str> {
    match m.id.as_str() {
        "vinyl" => Some("vinyl"),
        "cassette" => Some("cassette"),
        "reel" => Some("reel"),
        "cd" => Some("cd"),
        "minidisc" => Some("minidisc"),
        "dat" => Some("dat"),
        "8track" => Some("8-track"),
        "shellac" => Some("shellac"),
        _ => None,
    }
}
