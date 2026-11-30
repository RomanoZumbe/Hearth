//! Linux input event records (`struct input_event`), read from a folder of `event*` devices:
//! `/dev/input` on Linux, or a test's folder (`HEARTH_INPUT_DIR`) on any system.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use super::{InputEvent, InputEvents};

/// `struct input_event`: a timeval (two longs), then u16 type, u16 code, i32 value.
pub const EVENT_SIZE: usize = 2 * std::mem::size_of::<usize>() + 8;

pub fn parse(ev: &[u8]) -> Option<InputEvent> {
    if ev.len() < EVENT_SIZE {
        return None;
    }
    let t = EVENT_SIZE - 8;
    Some(InputEvent { kind: u16::from_ne_bytes([ev[t], ev[t + 1]]), code: u16::from_ne_bytes([ev[t + 2], ev[t + 3]]), value: i32::from_ne_bytes([ev[t + 4], ev[t + 5], ev[t + 6], ev[t + 7]]) })
}

/// The `event*` devices in a folder.
pub struct EventDir(pub PathBuf);

impl InputEvents for EventDir {
    fn available(&self) -> bool {
        self.0.is_dir()
    }

    fn start(&self, f: Arc<dyn Fn(&InputEvent) + Send + Sync>) {
        let dir = self.0.clone();
        let _ = std::thread::Builder::new().name("input-watch".into()).spawn(move || watch(&dir, f));
    }
}

/// Read every `event*` device in `dir`, and new ones as they appear.
fn watch(dir: &Path, f: Arc<dyn Fn(&InputEvent) + Send + Sync>) {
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
                    Ok(file) => {
                        reading.insert(name.clone());
                        let (n, f) = (name.clone(), f.clone());
                        let _ = std::thread::Builder::new().name(format!("input-{name}")).spawn(move || read(file, &n, &*f));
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

fn read(mut file: std::fs::File, name: &str, f: &(dyn Fn(&InputEvent) + Send + Sync)) {
    use std::io::Read;
    let mut buf = [0u8; EVENT_SIZE * 16];
    loop {
        match file.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                for e in buf[..n].chunks(EVENT_SIZE).filter_map(parse) {
                    f(&e);
                }
            }
        }
    }
    tracing::debug!("input {name} closed");
}

#[cfg(test)]
mod tests {
    use super::*;

    pub fn raw(kind: u16, code: u16, value: i32) -> Vec<u8> {
        let mut e = vec![0u8; EVENT_SIZE];
        let t = EVENT_SIZE - 8;
        e[t..t + 2].copy_from_slice(&kind.to_ne_bytes());
        e[t + 2..t + 4].copy_from_slice(&code.to_ne_bytes());
        e[t + 4..].copy_from_slice(&value.to_ne_bytes());
        e
    }

    #[test]
    fn parses_records() {
        assert_eq!(parse(&raw(1, 164, 1)), Some(InputEvent { kind: 1, code: 164, value: 1 }));
        assert_eq!(parse(&raw(2, 7, -3)), Some(InputEvent { kind: 2, code: 7, value: -3 }));
        assert!(parse(&[1, 2, 3]).is_none());
    }

    #[test]
    fn reads_a_folder() {
        let dir = std::env::temp_dir().join(format!("hearth-evdev-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut data = raw(1, 164, 1);
        data.extend(raw(0, 0, 0));
        std::fs::write(dir.join("event0"), &data).unwrap();
        std::fs::write(dir.join("mouse0"), raw(1, 1, 1)).unwrap();
        let seen = Arc::new(std::sync::Mutex::new(Vec::new()));
        let s2 = seen.clone();
        EventDir(dir.clone()).start(Arc::new(move |e: &InputEvent| s2.lock().unwrap().push(*e)));
        for _ in 0..50 {
            if seen.lock().unwrap().len() >= 2 {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(seen.lock().unwrap().as_slice(), &[InputEvent { kind: 1, code: 164, value: 1 }, InputEvent { kind: 0, code: 0, value: 0 }]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
