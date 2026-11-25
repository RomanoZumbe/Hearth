//! A screen on the bridge machine (`--display-file`): whether it is on, its rotation and
//! brightness, as the server sets them ([`proto::DisplayConfig`]), plus going dark after the
//! idle time: nothing touched (any key, button, wheel or touch on `/dev/input`) and the zone
//! it shows not playing ([`proto::Activity`]).
//!
//! The bridge doesn't drive the screen itself: it writes the wanted state to the display file
//! (`screen=on|off`, `rotate=N`, `brightness=N`, one per line, written atomically), which the
//! session showing Hearth applies (on the Pi image: `hearth-kiosk`, with wlr-randr and the
//! backlight). That keeps the bridge free of any compositor or Pi specifics.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use hearth_core::proto;
use parking_lot::Mutex;

/// The screen's wanted state, shared by the sessions (it outlives reconnects).
struct Screen {
    file: PathBuf,
    cfg: proto::DisplayConfig,
    playing: bool,
    /// Last input event (ms, monotonic since start).
    touched: Arc<AtomicI64>,
    written: Option<String>,
}

static SCREEN: OnceLock<Mutex<Screen>> = OnceLock::new();

fn now_ms() -> i64 {
    static START: OnceLock<std::time::Instant> = OnceLock::new();
    START.get_or_init(std::time::Instant::now).elapsed().as_millis() as i64
}

/// Length of a minute for the idle time (`HEARTH_SCREEN_MINUTE_MS` shortens it for tests).
fn minute_ms() -> i64 {
    static M: OnceLock<i64> = OnceLock::new();
    *M.get_or_init(|| std::env::var("HEARTH_SCREEN_MINUTE_MS").ok().and_then(|v| v.parse().ok()).filter(|&m| m > 0).unwrap_or(60_000))
}

/// Whether the screen should be lit: switched on, and either no idle time, its zone playing,
/// or touched within the idle time.
pub fn lit(cfg: &proto::DisplayConfig, playing: bool, idle_ms: i64, minute_ms: i64) -> bool {
    cfg.on && (cfg.sleep_minutes == 0 || playing || idle_ms < cfg.sleep_minutes as i64 * minute_ms)
}

/// The display file's text.
pub fn render(cfg: &proto::DisplayConfig, lit: bool) -> String {
    let mut t = format!("screen={}\n", if lit { "on" } else { "off" });
    if let Some(r) = cfg.rotate {
        t += &format!("rotate={r}\n");
    }
    if let Some(b) = cfg.brightness {
        t += &format!("brightness={}\n", b.min(100));
    }
    t
}

/// Start following the screen: write the initial state (on, as set on the machine) and keep
/// it up to date. Input devices are read from `/dev/input` (`HEARTH_INPUT_DIR` for tests).
pub fn start(file: PathBuf) {
    let touched = Arc::new(AtomicI64::new(now_ms()));
    let screen = Screen { file, cfg: proto::DisplayConfig::default(), playing: false, touched: touched.clone(), written: None };
    if SCREEN.set(Mutex::new(screen)).is_err() {
        return;
    }
    update();
    let dir = std::env::var_os("HEARTH_INPUT_DIR").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/dev/input"));
    let _ = std::thread::Builder::new().name("input-watch".into()).spawn(move || watch_inputs(&dir, touched));
    let _ = std::thread::Builder::new().name("screen".into()).spawn(|| loop {
        std::thread::sleep(Duration::from_millis(500));
        update();
    });
}

/// Whether this bridge controls a screen (`--display-file`).
pub fn active() -> bool {
    SCREEN.get().is_some()
}

/// Whether the machine has a screen backlight it can dim.
pub fn has_backlight() -> bool {
    std::fs::read_dir("/sys/class/backlight").is_ok_and(|mut d| d.next().is_some())
}

/// The server's settings for the screen.
pub fn configure(cfg: proto::DisplayConfig) {
    if let Some(s) = SCREEN.get() {
        let mut s = s.lock();
        if s.cfg != cfg {
            tracing::info!(
                "screen: {}, rotate {}, brightness {}, off after {}",
                if cfg.on { "on" } else { "off" },
                cfg.rotate.map(|r| r.to_string()).unwrap_or_else(|| "as set here".into()),
                cfg.brightness.map(|b| format!("{b}%")).unwrap_or_else(|| "as set here".into()),
                if cfg.sleep_minutes == 0 { "never".to_string() } else { format!("{} min idle", cfg.sleep_minutes) },
            );
            // A new setting counts as activity: the screen shows what changed.
            s.touched.store(now_ms(), Ordering::Relaxed);
            s.cfg = cfg;
        }
    }
    update();
}

/// The zone the screen shows started (wake up) or stopped playing.
pub fn set_playing(playing: bool) {
    if let Some(s) = SCREEN.get() {
        let mut s = s.lock();
        if s.playing && !playing {
            // The idle time starts when playback stops.
            s.touched.store(now_ms(), Ordering::Relaxed);
        }
        s.playing = playing;
    }
    update();
}

/// Write the display file if the wanted state changed.
fn update() {
    let Some(s) = SCREEN.get() else { return };
    let mut s = s.lock();
    let idle = now_ms() - s.touched.load(Ordering::Relaxed);
    let on = lit(&s.cfg, s.playing, idle, minute_ms());
    let text = render(&s.cfg, on);
    if s.written.as_deref() == Some(&text) {
        return;
    }
    match write_atomic(&s.file, &text) {
        Ok(()) => {
            if s.written.as_ref().map(|w| w.starts_with("screen=on")) != Some(on) {
                tracing::info!("screen {}", if on { "on" } else { "off (idle)" });
            }
            s.written = Some(text);
        }
        Err(e) => tracing::warn!("writing {}: {e}", s.file.display()),
    }
}

fn write_atomic(path: &Path, text: &str) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, path)
}

/// Read every `event*` device in `dir` (new ones too) and note when anything is touched.
fn watch_inputs(dir: &Path, touched: Arc<AtomicI64>) {
    let mut reading = std::collections::HashSet::new();
    loop {
        if let Ok(entries) = std::fs::read_dir(dir) {
            for e in entries.flatten() {
                let name = e.file_name().to_string_lossy().into_owned();
                if !name.starts_with("event") || reading.contains(&name) {
                    continue;
                }
                let path = e.path();
                match std::fs::File::open(&path) {
                    Ok(f) => {
                        reading.insert(name.clone());
                        let (touched, n) = (touched.clone(), name.clone());
                        let _ = std::thread::Builder::new().name(format!("input-{name}")).spawn(move || read_events(f, &touched, &n));
                    }
                    Err(e) => {
                        // No access (not in the input group): don't retry every round.
                        tracing::debug!("{}: {e}", path.display());
                        reading.insert(name);
                    }
                }
            }
        }
        std::thread::sleep(Duration::from_secs(5));
    }
}

/// `struct input_event`: a timeval, then u16 type, u16 code, i32 value.
const EVENT_SIZE: usize = 2 * std::mem::size_of::<usize>() + 8;
const EV_KEY: u16 = 1;
const EV_REL: u16 = 2;
const EV_ABS: u16 = 3;

/// Whether an input event is something a person did (keys, buttons, wheels, touch), not
/// sync or status reports.
pub fn is_activity(ev: &[u8]) -> bool {
    if ev.len() < EVENT_SIZE {
        return false;
    }
    let t = EVENT_SIZE - 8;
    let kind = u16::from_ne_bytes([ev[t], ev[t + 1]]);
    matches!(kind, EV_KEY | EV_REL | EV_ABS)
}

fn read_events(mut f: std::fs::File, touched: &AtomicI64, name: &str) {
    use std::io::Read;
    let mut buf = [0u8; EVENT_SIZE * 16];
    loop {
        match f.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                if buf[..n].chunks(EVENT_SIZE).any(is_activity) {
                    touched.store(now_ms(), Ordering::Relaxed);
                }
            }
        }
    }
    tracing::debug!("input {name} closed");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn when_lit() {
        let mut c = proto::DisplayConfig::default();
        assert!(lit(&c, false, i64::MAX, 60_000), "no idle time: always on");
        c.sleep_minutes = 5;
        assert!(lit(&c, false, 4 * 60_000, 60_000));
        assert!(!lit(&c, false, 5 * 60_000, 60_000));
        assert!(lit(&c, true, i64::MAX, 60_000), "playing keeps it on");
        c.on = false;
        assert!(!lit(&c, true, 0, 60_000), "switched off stays off");
    }

    #[test]
    fn file_text() {
        let c = proto::DisplayConfig { on: true, rotate: Some(90), brightness: Some(140), sleep_minutes: 1 };
        assert_eq!(render(&c, false), "screen=off\nrotate=90\nbrightness=100\n");
        assert_eq!(render(&proto::DisplayConfig::default(), true), "screen=on\n");
    }

    #[test]
    fn activity_events() {
        let ev = |kind: u16| {
            let mut e = vec![0u8; EVENT_SIZE];
            e[EVENT_SIZE - 8..EVENT_SIZE - 6].copy_from_slice(&kind.to_ne_bytes());
            e
        };
        assert!(is_activity(&ev(EV_KEY)) && is_activity(&ev(EV_ABS)) && is_activity(&ev(EV_REL)));
        assert!(!is_activity(&ev(0)), "EV_SYN");
        assert!(!is_activity(&ev(4)), "EV_MSC");
        assert!(!is_activity(&[1, 2, 3]));
    }
}
