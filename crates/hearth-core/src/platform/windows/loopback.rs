//! System sound on Windows: WASAPI loopback of the default output (cpal opens an input stream
//! on an output device as loopback). The mix format (often 48 kHz float) becomes s16le 48 kHz
//! stereo, as on Linux. No extra program needed.

use std::io::Write;

use anyhow::{Result, anyhow};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use crossbeam_channel::bounded;

use crate::dsp::{Linear, map_channels};
use crate::platform::{Capture, SystemSound};
use crate::system_sound::{CHANNELS, RATE};

pub struct Loopback;

impl SystemSound for Loopback {
    fn available(&self) -> bool {
        cpal::default_host().default_output_device().is_some()
    }

    fn needs(&self) -> &str {
        "WASAPI loopback"
    }

    fn open(&self) -> Result<Capture> {
        let (reader, mut writer) = std::io::pipe()?;
        let (stop_tx, stop_rx) = bounded::<()>(1);
        let (ready_tx, ready_rx) = bounded::<Result<()>>(1);
        std::thread::Builder::new().name("loopback".into()).spawn(move || {
            let built = (|| -> Result<cpal::Stream> {
                let dev = cpal::default_host().default_output_device().ok_or_else(|| anyhow!("no default output"))?;
                let cfg = dev.default_output_config()?;
                let (rate, ch) = (cfg.sample_rate(), cfg.channels() as usize);
                let mut resampler = (rate != RATE).then(|| Linear::new(rate, RATE, CHANNELS as usize));
                let (mut mapped, mut resampled, mut bytes) = (Vec::new(), Vec::new(), Vec::new());
                let stream = dev.build_input_stream(
                    cfg.config(),
                    move |data: &[f32], _: &cpal::InputCallbackInfo| {
                        let mut s: &[f32] = data;
                        if ch != CHANNELS as usize {
                            map_channels(s, ch, CHANNELS as usize, &mut mapped);
                            s = &mapped;
                        }
                        if let Some(r) = &mut resampler {
                            resampled.clear();
                            r.process(s, CHANNELS as usize, &mut resampled);
                            s = &resampled;
                        }
                        bytes.clear();
                        bytes.extend(s.iter().flat_map(|x| ((x.clamp(-1.0, 1.0) * 32767.0).round() as i16).to_le_bytes()));
                        let _ = writer.write_all(&bytes);
                    },
                    |e| tracing::warn!("loopback capture: {e}"),
                    None,
                )?;
                stream.play()?;
                Ok(stream)
            })();
            match built {
                Ok(stream) => {
                    let _ = ready_tx.send(Ok(()));
                    let _ = stop_rx.recv();
                    drop(stream);
                }
                Err(e) => {
                    let _ = ready_tx.send(Err(e));
                }
            }
        })?;
        ready_rx.recv().map_err(|_| anyhow!("loopback thread died"))??;
        Ok(Capture::new(Box::new(reader), move || {
            let _ = stop_tx.send(());
        }))
    }
}
