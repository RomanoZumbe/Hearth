//! Input devices on the bridge machine (`/dev/input/event*`, `HEARTH_INPUT_DIR` for tests),
//! read directly: every event goes to the handlers. The screen ([`crate::screen`]) uses
//! them to notice someone is there; with `--controls`, buttons, a rotary knob and an IR remote
//! (Linux input devices through device-tree overlays: gpio-key, rotary-encoder, gpio-ir) become
//! [`proto::Control`] messages for the server, as do media keys on a USB keyboard.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;

use hearth_core::proto;
use parking_lot::Mutex;

/// One input event: type, code, value (`struct input_event` without its time).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Event {
    pub kind: u16,
    pub code: u16,
    pub value: i32,
}

pub const EV_KEY: u16 = 1;
pub const EV_REL: u16 = 2;
pub const EV_ABS: u16 = 3;
const REL_DIAL: u16 = 7;

// key codes (linux/input-event-codes.h)
const KEY_MUTE: u16 = 113;
const KEY_VOLUMEDOWN: u16 = 114;
const KEY_VOLUMEUP: u16 = 115;
const KEY_PAUSE: u16 = 119;
const KEY_STOP: u16 = 128;
const KEY_NEXTSONG: u16 = 163;
const KEY_PLAYPAUSE: u16 = 164;
const KEY_PREVIOUSSONG: u16 = 165;
const KEY_STOPCD: u16 = 166;
const KEY_PLAY: u16 = 207;
const KEY_PLAYCD: u16 = 200;
const KEY_PAUSECD: u16 = 201;
const KEY_NEXT: u16 = 407;
const KEY_PREVIOUS: u16 = 412;

/// `struct input_event`: a timeval (two longs), then u16 type, u16 code, i32 value.
pub const EVENT_SIZE: usize = 2 * std::mem::size_of::<usize>() + 8;

pub fn parse(ev: &[u8]) -> Option<Event> {
    if ev.len() < EVENT_SIZE {
        return None;
    }
    let t = EVENT_SIZE - 8;
    Some(Event {
        kind: u16::from_ne_bytes([ev[t], ev[t + 1]]),
        code: u16::from_ne_bytes([ev[t + 2], ev[t + 3]]),
        value: i32::from_ne_bytes([ev[t + 4], ev[t + 5], ev[t + 6], ev[t + 7]]),
    })
}

/// Something a person did (keys, buttons, wheels, knobs, touch), not sync or status reports.
pub fn is_activity(e: &Event) -> bool {
    matches!(e.kind, EV_KEY | EV_REL | EV_ABS)
}

/// The control an event means, if any: media and volume keys (pressed; volume keys also
/// while held), and a knob's steps (REL_DIAL, as hearth-setup sets up the rotary encoder).
pub fn control_for(e: &Event) -> Option<proto::Control> {
    let c = |action: &str, steps: i32| Some(proto::Control { action: action.into(), steps });
    match (e.kind, e.code, e.value) {
        (EV_REL, REL_DIAL, v) if v != 0 => c("volume", v),
        (EV_KEY, KEY_VOLUMEUP, 1 | 2) => c("volume", 1),
        (EV_KEY, KEY_VOLUMEDOWN, 1 | 2) => c("volume", -1),
        (EV_KEY, code, 1) => match code {
            KEY_MUTE => c("mute", 0),
            KEY_PLAYPAUSE => c("play_pause", 0),
            KEY_PLAY | KEY_PLAYCD => c("play", 0),
            KEY_PAUSE | KEY_PAUSECD => c("pause", 0),
            KEY_STOP | KEY_STOPCD => c("stop", 0),
            KEY_NEXTSONG | KEY_NEXT => c("next", 0),
            KEY_PREVIOUSSONG | KEY_PREVIOUS => c("previous", 0),
            _ => None,
        },
        _ => None,
    }
}

type Handler = Box<dyn Fn(&Event) + Send + Sync>;

fn handlers() -> &'static Mutex<Vec<Handler>> {
    static H: OnceLock<Mutex<Vec<Handler>>> = OnceLock::new();
    H.get_or_init(|| Mutex::new(Vec::new()))
}

/// Call `f` for every input event (starts reading the devices on first use).
pub fn on_event(f: impl Fn(&Event) + Send + Sync + 'static) {
    handlers().lock().push(Box::new(f));
    static STARTED: OnceLock<()> = OnceLock::new();
    STARTED.get_or_init(|| {
        let dir = std::env::var_os("HEARTH_INPUT_DIR").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/dev/input"));
        let _ = std::thread::Builder::new().name("input-watch".into()).spawn(move || watch(&dir));
    });
}

/// Read every `event*` device in `dir`, and new ones as they appear.
fn watch(dir: &Path) {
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
                        let n = name.clone();
                        let _ = std::thread::Builder::new().name(format!("input-{name}")).spawn(move || read(f, &n));
                    }
                    Err(err) => {
                        // No access (not in the input group): don't retry every round.
                        tracing::debug!("{}: {err}", path.display());
                        reading.insert(name);
                    }
                }
            }
        }
        std::thread::sleep(Duration::from_secs(5));
    }
}

fn read(mut f: std::fs::File, name: &str) {
    use std::io::Read;
    let mut buf = [0u8; EVENT_SIZE * 16];
    loop {
        match f.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                let hs = handlers().lock();
                for e in buf[..n].chunks(EVENT_SIZE).filter_map(parse) {
                    for h in hs.iter() {
                        h(&e);
                    }
                }
            }
        }
    }
    tracing::debug!("input {name} closed");
}

#[cfg(test)]
mod tests {
    use super::*;

    fn raw(kind: u16, code: u16, value: i32) -> Vec<u8> {
        let mut e = vec![0u8; EVENT_SIZE];
        let t = EVENT_SIZE - 8;
        e[t..t + 2].copy_from_slice(&kind.to_ne_bytes());
        e[t + 2..t + 4].copy_from_slice(&code.to_ne_bytes());
        e[t + 4..].copy_from_slice(&value.to_ne_bytes());
        e
    }

    #[test]
    fn parses_and_tells_activity() {
        let e = parse(&raw(EV_KEY, KEY_PLAYPAUSE, 1)).unwrap();
        assert_eq!(e, Event { kind: EV_KEY, code: KEY_PLAYPAUSE, value: 1 });
        assert!(is_activity(&e) && is_activity(&parse(&raw(EV_ABS, 0, 5)).unwrap()));
        assert!(!is_activity(&parse(&raw(0, 0, 0)).unwrap()), "EV_SYN");
        assert!(!is_activity(&parse(&raw(4, 4, 7)).unwrap()), "EV_MSC (an IR scancode report)");
        assert!(parse(&[1, 2, 3]).is_none());
    }

    #[test]
    fn controls() {
        let ctl = |k, c, v| control_for(&Event { kind: k, code: c, value: v }).map(|c| (c.action, c.steps));
        assert_eq!(ctl(EV_KEY, KEY_PLAYPAUSE, 1), Some(("play_pause".into(), 0)));
        assert_eq!(ctl(EV_KEY, KEY_PLAYPAUSE, 0), None, "release");
        assert_eq!(ctl(EV_KEY, KEY_PLAYPAUSE, 2), None, "held: once is enough");
        assert_eq!(ctl(EV_KEY, KEY_VOLUMEUP, 2), Some(("volume".into(), 1)), "held volume keeps going");
        assert_eq!(ctl(EV_KEY, KEY_VOLUMEDOWN, 1), Some(("volume".into(), -1)));
        assert_eq!(ctl(EV_REL, REL_DIAL, -3), Some(("volume".into(), -3)));
        assert_eq!(ctl(EV_REL, 0, 5), None, "a mouse moving");
        assert_eq!(ctl(EV_KEY, KEY_NEXT, 1), Some(("next".into(), 0)));
        assert_eq!(ctl(EV_KEY, 330, 1), None, "a touch");
        assert_eq!(ctl(EV_KEY, 30, 1), None, "the A key");
    }
}
