//! How much audio each speaker buffers (playback fine-tuning plan, phases 1–2).
//!
//! Every output has a setting: `fast`, `balanced`, `stable`, `auto` or a custom number of
//! milliseconds. What the milliseconds mean depends on the kind of speaker:
//!
//! - **Hearth outputs** (local cards, bridges, endpoints, Android, Snapcast clients): the
//!   *lead*, the time from decoding to playback. A zone uses the largest lead among its Hearth
//!   outputs; it takes effect when the zone's stream (re)starts.
//! - **Network speakers** (Sonos/UPnP, MPD, Cast, HA players): how far ahead of its play time
//!   the speaker gets audio, so its own buffer rides out Wi-Fi stalls.
//! - **Browsers** ("This Browser"): the same, for background tabs.
//!
//! "Balanced" is what `lead_ms`, `network_buffer_ms` and `browser_buffer_ms` in hearth.toml say,
//! so nothing changes until a speaker gets another setting. Volume and EQ changes are heard after
//! the buffer: the reaction time shown with the setting.
//!
//! "Auto" starts at the low end of the kind's range, grows by about ×1.5 when the speaker drops
//! out (a stream restart, a bridge's underrun, a watchdog restart; at most once a minute), and
//! shrinks by one step (÷1.25) after 30 minutes of playback without one. Its current value
//! survives restarts.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::output::{Output, OutputKind};
use crate::settings::Settings;

/// The kind of buffer a speaker has.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Class {
    Hearth,
    Network,
    Browser,
}

pub fn class_of(o: &Output) -> Class {
    if !o.synced {
        Class::Network
    } else if o.kind == OutputKind::Browser {
        Class::Browser
    } else {
        Class::Hearth
    }
}

/// (fast, stable, auto low, auto high) in ms per class; "balanced" comes from the config.
fn table(c: Class) -> (u64, u64, u64, u64) {
    match c {
        Class::Hearth => (150, 1000, 150, 2000),
        Class::Network => (2000, 15_000, 2000, 20_000),
        Class::Browser => (1000, 6000, 1000, 8000),
    }
}

/// Limits for custom values per class (ms).
fn custom_range(c: Class) -> (u64, u64) {
    match c {
        Class::Hearth => (50, 5000),
        Class::Network => (500, 60_000),
        Class::Browser => (500, 30_000),
    }
}

static BALANCED: [AtomicU64; 3] = [AtomicU64::new(400), AtomicU64::new(8000), AtomicU64::new(3000)];

fn idx(c: Class) -> usize {
    match c {
        Class::Hearth => 0,
        Class::Network => 1,
        Class::Browser => 2,
    }
}

/// The config's values ("balanced"): `lead_ms`, `network_buffer_ms`, `browser_buffer_ms`.
pub fn set_balanced(lead_ms: u64, network_ms: u64, browser_ms: u64) {
    BALANCED[0].store(lead_ms, Ordering::Relaxed);
    BALANCED[1].store(network_ms, Ordering::Relaxed);
    BALANCED[2].store(browser_ms, Ordering::Relaxed);
}

pub fn balanced_ms(c: Class) -> u64 {
    BALANCED[idx(c)].load(Ordering::Relaxed)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    Fast,
    #[default]
    Balanced,
    Stable,
    Auto,
    Custom,
}

/// One speaker's setting, as stored.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Setting {
    #[serde(default)]
    pub mode: Mode,
    /// For `custom`.
    #[serde(default)]
    pub ms: u64,
    /// For `auto`: where it stands now (0: not started yet).
    #[serde(default)]
    pub auto_ms: u64,
    /// For `auto`: recent changes, newest last (at most 10).
    #[serde(default)]
    pub history: Vec<AutoChange>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AutoChange {
    /// Unix ms.
    pub at: i64,
    pub ms: u64,
    /// "raised" or "lowered".
    pub what: String,
    /// Why, in words ("2 dropouts").
    pub why: String,
}

/// The milliseconds a setting means for this class.
pub fn effective_ms(s: &Setting, c: Class) -> u64 {
    let (fast, stable, lo, hi) = table(c);
    match s.mode {
        Mode::Fast => fast,
        Mode::Balanced => balanced_ms(c),
        Mode::Stable => stable,
        Mode::Custom => {
            let (a, b) = custom_range(c);
            s.ms.clamp(a, b)
        }
        Mode::Auto => {
            if s.auto_ms == 0 {
                lo
            } else {
                s.auto_ms.clamp(lo, hi)
            }
        }
    }
}

// ---------- the registry (settings table: `buffers`) ----------

struct Registry {
    settings: Option<Arc<Settings>>,
    map: HashMap<String, Setting>,
    /// Auto bookkeeping that isn't stored: per output (last raise, playing since, dropouts seen).
    auto: HashMap<String, AutoState>,
}

#[derive(Default, Clone)]
struct AutoState {
    last_raise: Option<std::time::Instant>,
    /// Playback time without a dropout so far (s).
    stable_s: f64,
    /// Dropouts not yet acted on (within the minute after a raise).
    pending: u32,
}

fn reg() -> &'static Mutex<Registry> {
    static R: OnceLock<Mutex<Registry>> = OnceLock::new();
    R.get_or_init(|| Mutex::new(Registry { settings: None, map: HashMap::new(), auto: HashMap::new() }))
}

/// Bumped on every change, so players notice cheaply.
static GENERATION: AtomicU64 = AtomicU64::new(1);

pub fn generation() -> u64 {
    GENERATION.load(Ordering::Relaxed)
}

/// Load the stored settings (at start).
pub fn init(settings: Arc<Settings>) {
    let map: HashMap<String, Setting> = settings.kv("buffers").and_then(|j| serde_json::from_str(&j).ok()).unwrap_or_default();
    let mut r = reg().lock();
    r.settings = Some(settings);
    r.map = map;
    GENERATION.fetch_add(1, Ordering::Relaxed);
}

fn save(r: &Registry) {
    if let Some(s) = &r.settings {
        if let Err(e) = s.set_kv("buffers", &serde_json::to_string(&r.map).unwrap_or_default()) {
            tracing::warn!("saving the buffer settings: {e:#}");
        }
    }
}

pub fn setting(output_id: &str) -> Setting {
    reg().lock().map.get(output_id).cloned().unwrap_or_default()
}

/// A speaker's buffer now (ms).
pub fn buffer_ms(o: &Output) -> u64 {
    effective_ms(&setting(&o.id), class_of(o))
}

/// Change a speaker's setting (`ms` only for `custom`). Auto keeps its learnt value when it's
/// switched off and on again.
pub fn set(output_id: &str, mode: Mode, ms: Option<u64>) -> Setting {
    let mut r = reg().lock();
    let entry = r.map.entry(output_id.to_string()).or_default();
    entry.mode = mode;
    if mode == Mode::Custom {
        entry.ms = ms.unwrap_or(entry.ms);
    }
    let out = entry.clone();
    save(&r);
    GENERATION.fetch_add(1, Ordering::Relaxed);
    out
}

/// What the API and the signal path show for a speaker.
pub fn describe(o: &Output) -> Value {
    let s = setting(&o.id);
    let c = class_of(o);
    let ms = effective_ms(&s, c);
    let (fast, stable, lo, hi) = table(c);
    let (cmin, cmax) = custom_range(c);
    json!({
        "mode": s.mode,
        "ms": ms,
        "custom_ms": if s.mode == Mode::Custom { Some(effective_ms(&s, c)) } else { None },
        "class": c,
        "presets": { "fast": fast, "balanced": balanced_ms(c), "stable": stable },
        "auto_range": [lo, hi],
        "custom_range": [cmin, cmax],
        "reaction_ms": reaction_ms(c, ms),
        "applies": match c { Class::Hearth => "next_start", _ => "now" },
        "auto": (s.mode == Mode::Auto).then(|| json!({ "ms": ms, "history": s.history })),
    })
}

/// About how long until a volume or EQ change is heard (ms): Hearth outputs get audio ~0.5 s
/// beyond their lead, network speakers and browsers their whole buffer.
pub fn reaction_ms(c: Class, ms: u64) -> u64 {
    match c {
        Class::Hearth => ms + 500,
        _ => ms,
    }
}

/// The signal path's words for a speaker's buffer.
pub fn path_detail(o: &Output) -> String {
    let s = setting(&o.id);
    let c = class_of(o);
    let ms = effective_ms(&s, c);
    let mode = match s.mode {
        Mode::Fast => "Fast",
        Mode::Balanced => "Balanced",
        Mode::Stable => "Stable",
        Mode::Auto => "Auto",
        Mode::Custom => "Custom",
    };
    let secs = reaction_ms(c, ms) as f64 / 1000.0;
    let mut t = format!("{mode}: {} · volume and EQ changes are heard after about {}", fmt_ms(ms), fmt_s(secs));
    if s.mode == Mode::Auto {
        if let Some(h) = s.history.last() {
            t.push_str(&format!(" · {} after {}", h.what, h.why));
        }
    }
    t
}

fn fmt_ms(ms: u64) -> String {
    if ms >= 1000 { format!("{} s", trim(ms as f64 / 1000.0)) } else { format!("{ms} ms") }
}

fn fmt_s(s: f64) -> String {
    format!("{} s", trim(s))
}

fn trim(v: f64) -> String {
    let t = format!("{v:.1}");
    t.trim_end_matches(".0").to_string()
}

// ---------- auto ----------

/// How often Auto may raise a speaker's buffer.
pub const AUTO_RAISE_EVERY_S: u64 = 60;
/// Playback without dropouts before Auto lowers by a step.
pub const AUTO_STABLE_S: f64 = 30.0 * 60.0;

/// Test hook: scale Auto's stable time (HEARTH_TEST_AUTO_SPEED=60 makes 30 min take 30 s).
fn speed() -> f64 {
    static S: OnceLock<f64> = OnceLock::new();
    *S.get_or_init(|| std::env::var("HEARTH_TEST_AUTO_SPEED").ok().and_then(|v| v.parse().ok()).filter(|v: &f64| *v > 0.0).unwrap_or(1.0))
}

fn now_unix_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

/// A speaker dropped out `n` times (stream restarts, underruns, watchdog restarts): an Auto
/// speaker grows its buffer, at most once a minute.
pub fn note_dropouts(o: &Output, n: u32) {
    if n == 0 {
        return;
    }
    let c = class_of(o);
    let mut r = reg().lock();
    let Some(s) = r.map.get(&o.id).cloned() else { return };
    if s.mode != Mode::Auto {
        return;
    }
    let st = r.auto.entry(o.id.clone()).or_default();
    st.stable_s = 0.0;
    st.pending += n;
    let may = st.last_raise.is_none_or(|t| t.elapsed().as_secs() >= AUTO_RAISE_EVERY_S);
    if !may {
        return;
    }
    let pending = std::mem::take(&mut st.pending);
    st.last_raise = Some(std::time::Instant::now());
    let (_, _, lo, hi) = table(c);
    let cur = effective_ms(&s, c);
    let next = ((cur as f64 * 1.5).round() as u64).clamp(lo, hi);
    if next == cur {
        return;
    }
    let why = if pending == 1 { "1 dropout".to_string() } else { format!("{pending} dropouts") };
    let entry = r.map.get_mut(&o.id).expect("present");
    entry.auto_ms = next;
    entry.history.push(AutoChange { at: now_unix_ms(), ms: next, what: "raised".into(), why: why.clone() });
    let n = entry.history.len();
    if n > 10 {
        entry.history.drain(..n - 10);
    }
    save(&r);
    GENERATION.fetch_add(1, Ordering::Relaxed);
    tracing::info!("buffer of {}: auto raised to {next} ms after {why}", o.id);
}

/// A speaker played `secs` seconds (wall clock) without a dropout: after 30 minutes an Auto
/// speaker lowers its buffer by a step.
pub fn note_stable(o: &Output, secs: f64) {
    let c = class_of(o);
    let mut r = reg().lock();
    let Some(s) = r.map.get(&o.id).cloned() else { return };
    if s.mode != Mode::Auto {
        return;
    }
    let st = r.auto.entry(o.id.clone()).or_default();
    st.stable_s += secs * speed();
    if st.stable_s < AUTO_STABLE_S {
        return;
    }
    st.stable_s = 0.0;
    let (_, _, lo, hi) = table(c);
    let cur = effective_ms(&s, c);
    let next = ((cur as f64 / 1.25).round() as u64).clamp(lo, hi);
    if next == cur {
        return;
    }
    let entry = r.map.get_mut(&o.id).expect("present");
    entry.auto_ms = next;
    entry.history.push(AutoChange { at: now_unix_ms(), ms: next, what: "lowered".into(), why: "30 minutes without dropouts".into() });
    let n = entry.history.len();
    if n > 10 {
        entry.history.drain(..n - 10);
    }
    save(&r);
    GENERATION.fetch_add(1, Ordering::Relaxed);
    tracing::info!("buffer of {}: auto lowered to {next} ms", o.id);
}

/// Test hook: forget when Auto last raised (so tests don't wait a minute).
pub fn test_reset_auto_timers() {
    reg().lock().auto.clear();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_per_class_and_balanced_from_the_config() {
        set_balanced(400, 8000, 3000);
        let s = |mode| Setting { mode, ..Default::default() };
        assert_eq!(effective_ms(&s(Mode::Balanced), Class::Hearth), 400);
        assert_eq!(effective_ms(&s(Mode::Balanced), Class::Network), 8000);
        assert_eq!(effective_ms(&s(Mode::Fast), Class::Hearth), 150);
        assert_eq!(effective_ms(&s(Mode::Stable), Class::Network), 15_000);
        assert_eq!(effective_ms(&s(Mode::Fast), Class::Browser), 1000);
        // auto starts low; custom is kept within limits
        assert_eq!(effective_ms(&s(Mode::Auto), Class::Network), 2000);
        assert_eq!(effective_ms(&Setting { mode: Mode::Custom, ms: 10, ..Default::default() }, Class::Hearth), 50);
        assert_eq!(effective_ms(&Setting { mode: Mode::Custom, ms: 750, ..Default::default() }, Class::Hearth), 750);
        assert_eq!(reaction_ms(Class::Hearth, 400), 900);
        assert_eq!(reaction_ms(Class::Network, 8000), 8000);
    }

    #[test]
    fn words_for_the_signal_path() {
        assert_eq!(fmt_ms(8000), "8 s");
        assert_eq!(fmt_ms(1500), "1.5 s");
        assert_eq!(fmt_ms(400), "400 ms");
        assert_eq!(fmt_s(0.9), "0.9 s");
    }
}
