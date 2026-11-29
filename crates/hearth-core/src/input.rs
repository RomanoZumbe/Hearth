//! Audio in: capture from a line input, microphone or USB ADC at the device's native rate,
//! in 20 ms chunks of interleaved f32. Used by the server for its own inputs and by the
//! bridge. A device is only opened while a [`Capture`] is alive.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SizedSample, StreamConfig};
use crossbeam_channel::{Receiver, RecvTimeoutError, Sender, bounded};

use crate::devices::{self, InputDevice};

/// Period of the virtual inputs' test pattern, in samples (prime, so a lost or repeated
/// frame is always visible).
pub const PATTERN_PERIOD: u64 = 251;

/// The test pattern of virtual inputs: sample `n` (interleaved index) is a small integer in
/// 24-bit steps, ±125 LSB (about −96 dBFS), so it survives f32, s24 and FLAC transport
/// bit-exactly and tests can check every sample.
pub fn pattern(n: u64) -> f32 {
    ((n % PATTERN_PERIOD) as i32 - 125) as f32 / 8_388_608.0
}

/// Samples per 20 ms chunk.
pub fn chunk_samples(dev: &InputDevice) -> usize {
    (dev.rate as usize / 50).max(1) * dev.channels as usize
}

/// A running capture. Dropping it stops the capture and closes the device.
pub struct Capture {
    stopping: Arc<AtomicBool>,
    stop: Sender<()>,
    threads: Vec<JoinHandle<()>>,
}

impl Drop for Capture {
    fn drop(&mut self) {
        self.stopping.store(true, Ordering::SeqCst);
        let _ = self.stop.try_send(());
        for t in self.threads.drain(..) {
            let _ = t.join();
        }
    }
}

/// Start capturing `dev`. `on_chunk` gets every 20 ms chunk (interleaved f32 at `dev.rate`
/// with `dev.channels`) on a capture thread and returns `false` to stop. `on_end` runs if the
/// capture ends by itself (the device went away or failed), not when the [`Capture`] is
/// dropped.
pub fn open(dev: &InputDevice, on_chunk: impl FnMut(&[f32]) -> bool + Send + 'static, on_end: impl FnOnce() + Send + 'static) -> Result<Capture> {
    let stopping = Arc::new(AtomicBool::new(false));
    let (stop_tx, stop_rx) = bounded::<()>(1);
    if dev.fake {
        // A virtual input never ends by itself.
        drop(on_end);
        let t = virtual_capture(dev.clone(), stopping.clone(), stop_rx, on_chunk)?;
        return Ok(Capture { stopping, stop: stop_tx, threads: vec![t] });
    }
    let (chunk_tx, chunk_rx) = bounded::<Vec<f32>>(64);
    let stream_thread = real_capture(dev, chunk_tx, stop_rx)?;
    let worker = {
        let stopping = stopping.clone();
        std::thread::Builder::new().name("input".into()).spawn(move || {
            let mut on_chunk = on_chunk;
            // Ends when the stream thread drops its sender (stopped, or the device failed).
            while let Ok(chunk) = chunk_rx.recv() {
                if stopping.load(Ordering::SeqCst) || !on_chunk(&chunk) {
                    break;
                }
            }
            if !stopping.load(Ordering::SeqCst) {
                on_end();
            }
        })?
    };
    Ok(Capture { stopping, stop: stop_tx, threads: vec![stream_thread, worker] })
}

/// The pattern generator, paced like a device whose clock runs `drift_ppm` fast.
fn virtual_capture(dev: InputDevice, stopping: Arc<AtomicBool>, stop_rx: Receiver<()>, mut on_chunk: impl FnMut(&[f32]) -> bool + Send + 'static) -> Result<JoinHandle<()>> {
    Ok(std::thread::Builder::new().name("input-virtual".into()).spawn(move || {
        let len = chunk_samples(&dev);
        let chunk_secs = len as f64 / dev.channels as f64 / dev.rate as f64 / (1.0 + dev.drift_ppm as f64 / 1e6);
        let start = Instant::now();
        let mut buf = vec![0f32; len];
        let mut n = 0u64;
        for k in 1u64.. {
            let due = start + Duration::from_secs_f64(chunk_secs * k as f64);
            let wait = due.saturating_duration_since(Instant::now());
            match stop_rx.recv_timeout(wait) {
                Err(RecvTimeoutError::Timeout) => {}
                _ => return,
            }
            for s in buf.iter_mut() {
                *s = pattern(n);
                n += 1;
            }
            if stopping.load(Ordering::SeqCst) || !on_chunk(&buf) {
                return;
            }
        }
    })?)
}

fn real_capture(dev: &InputDevice, chunk_tx: Sender<Vec<f32>>, stop_rx: Receiver<()>) -> Result<JoinHandle<()>> {
    let host = cpal::default_host();
    let device = host.input_devices()?.find(|d| d.id().map(|i| i.to_string() == dev.id).unwrap_or(false)).ok_or_else(|| anyhow!("audio input {} not found", dev.id))?;
    let (rate, channels, format) = devices::pick_input_config(&device, &dev.id).ok_or_else(|| anyhow!("{}: no usable input format", dev.id))?;
    if rate != dev.rate || channels != dev.channels {
        // The listing is out of date (device changed); the caller expects the listed format.
        return Err(anyhow!("{}: format changed to {rate} Hz/{channels} ch", dev.id));
    }
    let config = StreamConfig { channels, sample_rate: rate, buffer_size: cpal::BufferSize::Default };
    let len = chunk_samples(dev);
    let (ready_tx, ready_rx) = bounded::<Result<()>>(1);
    let name = dev.id.clone();
    let thread = std::thread::Builder::new().name(format!("in-{name}")).spawn(move || {
        use cpal::SampleFormat as F;
        let (err_tx, err_rx) = bounded::<()>(1);
        let built = match format {
            F::F32 => build::<f32>(&device, config, chunk_tx, len, err_tx),
            F::I32 => build::<i32>(&device, config, chunk_tx, len, err_tx),
            F::I24 => build::<cpal::I24>(&device, config, chunk_tx, len, err_tx),
            F::I16 => build::<i16>(&device, config, chunk_tx, len, err_tx),
            F::U16 => build::<u16>(&device, config, chunk_tx, len, err_tx),
            other => Err(anyhow!("unsupported input sample format {other:?}")),
        };
        let stream = match built {
            Ok(s) => {
                let _ = ready_tx.send(Ok(()));
                s
            }
            Err(e) => {
                let _ = ready_tx.send(Err(e));
                return;
            }
        };
        // Run until stopped or the device reports an error (e.g. unplugged).
        crossbeam_channel::select! {
            recv(stop_rx) -> _ => {},
            recv(err_rx) -> _ => tracing::warn!("audio input {name} stopped with an error"),
        }
        drop(stream);
    })?;
    ready_rx.recv_timeout(Duration::from_secs(5)).context("audio input didn't start")??;
    Ok(thread)
}

fn build<T>(device: &cpal::Device, config: StreamConfig, tx: Sender<Vec<f32>>, len: usize, err_tx: Sender<()>) -> Result<cpal::Stream>
where
    T: SizedSample,
    f32: FromSample<T>,
{
    let mut buf: Vec<f32> = Vec::with_capacity(len);
    let stream = device.build_input_stream(
        config,
        move |data: &[T], _: &cpal::InputCallbackInfo| {
            for s in data {
                buf.push(s.to_sample::<f32>());
                if buf.len() == len {
                    let full = std::mem::replace(&mut buf, Vec::with_capacity(len));
                    // A stalled consumer loses audio rather than blocking the device.
                    let _ = tx.try_send(full);
                }
            }
        },
        move |e| {
            tracing::warn!("audio input error: {e}");
            let _ = err_tx.try_send(());
        },
        None,
    )?;
    stream.play()?;
    Ok(stream)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    #[test]
    fn pattern_is_exact_in_24_bits() {
        for n in 0..PATTERN_PERIOD * 2 {
            let v = pattern(n) * 8_388_608.0;
            assert_eq!(v, v.round());
            assert!(v.abs() <= 125.0);
        }
        assert_ne!(pattern(0), pattern(1));
    }

    #[test]
    fn virtual_input_delivers_paced_pattern_and_stops() {
        let dev = InputDevice { id: "virtual-in-t".into(), name: "T".into(), rate: 96_000, channels: 2, bits: Some(24), drift_ppm: 0, fake: true };
        let got = Arc::new(Mutex::new(Vec::new()));
        let g = got.clone();
        let ended = Arc::new(AtomicBool::new(false));
        let e = ended.clone();
        let t0 = Instant::now();
        let cap = open(
            &dev,
            move |c| {
                g.lock().unwrap().extend_from_slice(c);
                true
            },
            move || e.store(true, Ordering::SeqCst),
        )
        .unwrap();
        std::thread::sleep(Duration::from_millis(210));
        drop(cap);
        let got = got.lock().unwrap();
        let chunks = got.len() / chunk_samples(&dev);
        assert!((8..=12).contains(&chunks), "{chunks} chunks in {:?}", t0.elapsed());
        assert!(got.iter().enumerate().all(|(i, s)| *s == pattern(i as u64)));
        assert!(!ended.load(Ordering::SeqCst), "dropping isn't an unexpected end");
    }
}
