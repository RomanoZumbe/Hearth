//! Short recordings from a live input for measuring (a USB measurement mic on the server or a
//! bridge), for plugins with the `audio.capture` permission.
//!
//! The core keeps the limits, not the plugin: at most [`MAX_SECONDS`] per recording, one at a
//! time per plugin, never from a protected input (Spotify), and the audio is only held until
//! the plugin collects it (or for two minutes). The input captures only while recording.

use std::collections::HashMap;
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow, bail};
use parking_lot::Mutex;

pub const MAX_SECONDS: f64 = 40.0;
const KEEP: Duration = Duration::from_secs(120);

struct Rec {
    owner: String,
    rate: u32,
    samples: Vec<f32>,
    done: bool,
    error: Option<String>,
    finished_at: Option<Instant>,
}

fn registry() -> &'static Mutex<(u32, HashMap<u32, Arc<Mutex<Rec>>>)> {
    static R: OnceLock<Mutex<(u32, HashMap<u32, Arc<Mutex<Rec>>>)>> = OnceLock::new();
    R.get_or_init(|| Mutex::new((0, HashMap::new())))
}

fn prune(map: &mut HashMap<u32, Arc<Mutex<Rec>>>) {
    map.retain(|_, r| r.lock().finished_at.is_none_or(|t| t.elapsed() < KEEP));
}

/// Start recording `seconds` of `input` (mono: the channels are averaged) for `owner`.
pub fn start(owner: &str, input: &str, seconds: f64) -> Result<u32> {
    if !(seconds > 0.0 && seconds <= MAX_SECONDS) {
        bail!("a recording lasts up to {MAX_SECONDS} seconds");
    }
    let src = crate::capture::get(input).ok_or_else(|| anyhow!("no live input {input:?} (switch it on under Inputs)"))?;
    if src.protected {
        bail!("{} may only be listened to, never recorded", src.name);
    }
    let rate = src.format.rate;
    let channels = src.format.channels.max(1) as usize;
    let rec = Arc::new(Mutex::new(Rec { owner: owner.to_string(), rate, samples: Vec::new(), done: false, error: None, finished_at: None }));
    let handle = {
        let mut r = registry().lock();
        prune(&mut r.1);
        if r.1.values().any(|x| {
            let x = x.lock();
            x.owner == owner && !x.done
        }) {
            bail!("a recording is already running");
        }
        r.0 = r.0.wrapping_add(1).max(1);
        let h = r.0;
        r.1.insert(h, rec.clone());
        h
    };
    let rx = match src.subscribe_with(400) {
        Ok(rx) => rx,
        Err(e) => {
            let mut x = rec.lock();
            x.done = true;
            x.error = Some(e.to_string());
            x.finished_at = Some(Instant::now());
            return Err(e);
        }
    };
    let want = (seconds * rate as f64) as usize;
    let _ = std::thread::Builder::new().name("measure-rec".into()).spawn(move || {
        let deadline = Instant::now() + Duration::from_secs_f64(seconds + 10.0);
        let mut got: Vec<f32> = Vec::with_capacity(want);
        let mut error = None;
        while got.len() < want {
            match rx.recv_timeout(Duration::from_millis(500)) {
                Ok(c) => {
                    for f in c.samples.chunks(channels) {
                        got.push(f.iter().sum::<f32>() / f.len() as f32);
                    }
                }
                Err(crossbeam_channel::RecvTimeoutError::Timeout) => {
                    if Instant::now() > deadline {
                        error = Some("the input sent no audio".to_string());
                        break;
                    }
                }
                Err(_) => {
                    error = Some("the input stopped".to_string());
                    break;
                }
            }
        }
        got.truncate(want);
        drop(rx); // the capture stops when nobody else listens
        let mut x = rec.lock();
        x.samples = got;
        x.error = error;
        x.done = true;
        x.finished_at = Some(Instant::now());
    });
    Ok(handle)
}

/// The recording, once done: (rate, mono samples). `None` while it records. Collecting it
/// forgets it.
pub fn take(owner: &str, handle: u32) -> Result<Option<(u32, Vec<f32>)>> {
    let mut r = registry().lock();
    prune(&mut r.1);
    let rec = r.1.get(&handle).cloned().ok_or_else(|| anyhow!("no such recording"))?;
    let mut x = rec.lock();
    if x.owner != owner {
        bail!("no such recording");
    }
    if !x.done {
        return Ok(None);
    }
    if let Some(e) = x.error.take() {
        r.1.remove(&handle);
        bail!("{e}");
    }
    let out = (x.rate, std::mem::take(&mut x.samples));
    drop(x);
    r.1.remove(&handle);
    Ok(Some(out))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limits() {
        assert!(start("p", "nope", 5.0).is_err());
        assert!(start("p", "nope", 0.0).unwrap_err().to_string().contains("up to"));
        assert!(start("p", "nope", 41.0).unwrap_err().to_string().contains("up to"));
        assert!(take("p", 999_999).is_err());
    }
}
