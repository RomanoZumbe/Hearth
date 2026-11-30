//! Input devices on the bridge machine (the platform's [`hearth_core::platform::InputEvents`]:
//! `/dev/input/event*` on Linux, `HEARTH_INPUT_DIR` for tests): every event goes to the
//! handlers. The screen ([`crate::screen`]) uses
//! them to notice someone is there; with `--controls`, buttons, a rotary knob and an IR remote
//! (Linux input devices through device-tree overlays: gpio-key, rotary-encoder, gpio-ir) become
//! [`proto::Control`] messages for the server, as do media keys on a USB keyboard.

use std::sync::OnceLock;

use hearth_core::proto;
use parking_lot::Mutex;

/// One input event: type, code, value (the platform's, with Linux's codes).
pub type Event = hearth_core::platform::InputEvent;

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

pub use hearth_core::platform::evdev::{EVENT_SIZE, parse};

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
        hearth_core::platform::current().input_events.start(std::sync::Arc::new(|e: &Event| {
            for h in handlers().lock().iter() {
                h(e);
            }
        }));
    });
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
