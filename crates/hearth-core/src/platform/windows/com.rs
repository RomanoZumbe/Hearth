//! COM and audio endpoint helpers shared by the Windows modules.

use anyhow::{Result, anyhow};
use windows::Win32::Media::Audio::{IMMDevice, IMMDeviceEnumerator, MMDeviceEnumerator, eConsole, eRender};
use windows::Win32::System::Com::{CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx};
use windows::core::HSTRING;

/// Make sure COM is set up on this thread (multithreaded; a thread already set up otherwise
/// keeps its own).
pub fn init() {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
}

pub fn enumerator() -> Result<IMMDeviceEnumerator> {
    init();
    unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).map_err(|e| anyhow!("audio devices: {e}")) }
}

/// The endpoint id of a cpal WASAPI device id ("wasapi:{0.0.0.00000000}.{…}").
pub fn endpoint_id(dev_id: &str) -> &str {
    dev_id.strip_prefix("wasapi:").unwrap_or(dev_id)
}

/// A playback endpoint by cpal id ("default" or empty: the default output).
pub fn render_device(dev_id: &str) -> Result<IMMDevice> {
    let e = enumerator()?;
    unsafe {
        if dev_id.is_empty() || dev_id == "default" {
            return e.GetDefaultAudioEndpoint(eRender, eConsole).map_err(|e| anyhow!("no default output: {e}"));
        }
        e.GetDevice(&HSTRING::from(endpoint_id(dev_id))).map_err(|err| anyhow!("sound card {dev_id} not found: {err}"))
    }
}
