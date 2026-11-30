//! A playback device's own volume (`IAudioEndpointVolume`): Hearth's slider moves it, and
//! Windows' volume keys stay in step (the mixer control polls it).

use std::sync::Arc;

use anyhow::{Result, anyhow};
use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::System::Com::CLSCTX_ALL;

use super::com;
use crate::mixer::Level;
use crate::platform::{Mixer, VolumeControl};

pub struct EndpointVolume;

impl VolumeControl for EndpointVolume {
    fn find(&self, dev_id: &str) -> Option<Arc<dyn Mixer>> {
        // a device whose volume can be read
        let m = Endpoint(dev_id.to_string());
        m.get().ok()?;
        Some(Arc::new(m))
    }
}

#[derive(Debug)]
struct Endpoint(String);

impl Endpoint {
    fn volume(&self) -> Result<IAudioEndpointVolume> {
        let dev = com::render_device(&self.0)?;
        unsafe { dev.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None).map_err(|e| anyhow!("no volume control: {e}")) }
    }
}

impl Mixer for Endpoint {
    fn describe(&self) -> String {
        "the device's Windows volume".into()
    }

    fn is_system(&self) -> bool {
        // the device's volume is shared with every app playing on it
        true
    }

    fn get(&self) -> Result<Level> {
        let v = self.volume()?;
        unsafe {
            let scalar = v.GetMasterVolumeLevelScalar()?;
            let muted = v.GetMute()?.as_bool();
            Ok(Level { volume: (scalar * 100.0).round().clamp(0.0, 100.0) as u32, muted })
        }
    }

    fn set(&self, l: Level) -> Result<()> {
        let v = self.volume()?;
        unsafe {
            v.SetMasterVolumeLevelScalar(l.volume.min(100) as f32 / 100.0, std::ptr::null())?;
            v.SetMute(l.muted, std::ptr::null())?;
        }
        Ok(())
    }
}
