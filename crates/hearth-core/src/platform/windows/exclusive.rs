//! WASAPI exclusive mode, event-driven: the card for Hearth alone, the stream's rate and bit
//! depth unchanged where the card supports them (else the nearest format it does; the sink
//! then converts). It runs the same callback code as every other card
//! ([`crate::playback::Pull`]), so players, sync and the clock don't change.

use anyhow::{Result, anyhow};
use crossbeam_channel::{Receiver, Sender};
use windows::Win32::Foundation::{CloseHandle, WAIT_OBJECT_0};
use windows::Win32::Media::Audio::{AUDCLNT_E_BUFFER_SIZE_NOT_ALIGNED, AUDCLNT_SHAREMODE_EXCLUSIVE, AUDCLNT_STREAMFLAGS_EVENTCALLBACK, IAudioClient, IAudioRenderClient, WAVEFORMATEX};
use windows::Win32::System::Com::CLSCTX_ALL;
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
use windows::core::GUID;

use super::com;
use crate::format::Format;
use crate::playback::{Negotiated, Pull, PullDevice};
use crate::signal::Step;

const WAVE_FORMAT_EXTENSIBLE: u16 = 0xFFFE;
const SUBTYPE_PCM: GUID = GUID::from_u128(0x00000001_0000_0010_8000_00aa00389b71);
const SUBTYPE_FLOAT: GUID = GUID::from_u128(0x00000003_0000_0010_8000_00aa00389b71);

/// WAVEFORMATEXTENSIBLE.
#[repr(C, packed(1))]
#[derive(Clone, Copy)]
struct WaveFormatExtensible {
    format: WAVEFORMATEX,
    valid_bits: u16,
    channel_mask: u32,
    sub_format: GUID,
}

/// A sample layout the card may take.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Layout {
    container: u16,
    valid: u16,
    float: bool,
}

/// Best first: the widest integer layouts carry every source bit unchanged.
const LAYOUTS: [Layout; 5] = [
    Layout { container: 32, valid: 32, float: false },
    Layout { container: 32, valid: 24, float: false },
    Layout { container: 24, valid: 24, float: false },
    Layout { container: 16, valid: 16, float: false },
    Layout { container: 32, valid: 32, float: true },
];

const RATES: [u32; 8] = [44_100, 48_000, 88_200, 96_000, 176_400, 192_000, 352_800, 384_000];

fn wave(rate: u32, channels: u16, l: Layout) -> WaveFormatExtensible {
    let block = channels * l.container / 8;
    WaveFormatExtensible {
        format: WAVEFORMATEX {
            wFormatTag: WAVE_FORMAT_EXTENSIBLE,
            nChannels: channels,
            nSamplesPerSec: rate,
            nAvgBytesPerSec: rate * block as u32,
            nBlockAlign: block,
            wBitsPerSample: l.container,
            cbSize: 22,
        },
        valid_bits: l.valid,
        channel_mask: match channels {
            1 => 0x4,
            2 => 0x3,
            _ => 0,
        },
        sub_format: if l.float { SUBTYPE_FLOAT } else { SUBTYPE_PCM },
    }
}

fn client(dev_id: &str) -> Result<IAudioClient> {
    let dev = com::render_device(dev_id)?;
    unsafe { dev.Activate::<IAudioClient>(CLSCTX_ALL, None).map_err(|e| anyhow!("opening {dev_id}: {e}")) }
}

fn supported(c: &IAudioClient, rate: u32, channels: u16, l: Layout) -> bool {
    let w = wave(rate, channels, l);
    unsafe { c.IsFormatSupported(AUDCLNT_SHAREMODE_EXCLUSIVE, (&w as *const WaveFormatExtensible).cast(), None).is_ok() }
}

/// Rates to try for `want`: itself, then higher ones (lowest first), then lower ones.
fn rate_order(want: u32) -> Vec<u32> {
    let mut v = vec![want];
    v.extend(RATES.iter().copied().filter(|&r| r > want));
    v.extend(RATES.iter().rev().copied().filter(|&r| r < want));
    v
}

/// Writes f32 samples in the card's layout. Scaled by powers of two, so a 16- or 24-bit source
/// (decoded as n / 2^15 or n / 2^23) arrives with its bits unchanged.
fn convert(src: &[f32], l: Layout, out: &mut [u8]) {
    match (l.container, l.float) {
        (32, true) => {
            for (s, o) in src.iter().zip(out.chunks_exact_mut(4)) {
                o.copy_from_slice(&s.to_le_bytes());
            }
        }
        (32, false) => {
            for (s, o) in src.iter().zip(out.chunks_exact_mut(4)) {
                let v = (*s as f64 * 2_147_483_648.0).round().clamp(i32::MIN as f64, i32::MAX as f64) as i32;
                // valid 24 of 32: the low byte is padding
                let v = if l.valid == 24 { v & !0xFF } else { v };
                o.copy_from_slice(&v.to_le_bytes());
            }
        }
        (24, _) => {
            for (s, o) in src.iter().zip(out.chunks_exact_mut(3)) {
                let v = (*s as f64 * 8_388_608.0).round().clamp(-8_388_608.0, 8_388_607.0) as i32;
                o.copy_from_slice(&v.to_le_bytes()[..3]);
            }
        }
        _ => {
            for (s, o) in src.iter().zip(out.chunks_exact_mut(2)) {
                let v = (*s as f64 * 32_768.0).round().clamp(-32_768.0, 32_767.0) as i16;
                o.copy_from_slice(&v.to_le_bytes());
            }
        }
    }
}

pub struct Exclusive;

impl PullDevice for Exclusive {
    fn negotiate(&self, id: &str, want: Format) -> Result<Negotiated> {
        com::init();
        let c = client(id)?;
        let mut found = None;
        'search: for rate in rate_order(want.rate) {
            for ch in [want.channels, 2] {
                for l in LAYOUTS {
                    if supported(&c, rate, ch, l) {
                        found = Some((rate, ch, l));
                        break 'search;
                    }
                }
            }
        }
        let (rate, channels, layout) = found.ok_or_else(|| anyhow!("{id} takes none of the usual formats in exclusive mode"))?;
        let id = id.to_string();
        Ok(Negotiated { format: Format { rate, channels }, bits: (!layout.float).then_some(layout.valid), run: Box::new(move |pull, stop, ready| run(&id, rate, channels, layout, pull, stop, ready)) })
    }

    fn route_step(&self, bit_perfect: bool) -> Step {
        if bit_perfect {
            Step::new("mixer", None, "bit-perfect (exclusive)").detail("WASAPI exclusive mode: the card for Hearth alone, no Windows mixer in between")
        } else {
            Step::new("mixer", None, "Exclusive").detail("WASAPI exclusive mode: no Windows mixer, but the card needed another format")
        }
    }
}

fn run(id: &str, rate: u32, channels: u16, layout: Layout, mut pull: Pull, stop: Receiver<()>, ready: Sender<Result<()>>) {
    com::init();
    let start = || -> Result<(IAudioClient, IAudioRenderClient, windows::Win32::Foundation::HANDLE, u32, i64)> {
        let w = wave(rate, channels, layout);
        let mut c = client(id)?;
        let (mut default, mut min) = (0i64, 0i64);
        unsafe { c.GetDevicePeriod(Some(&mut default), Some(&mut min))? };
        let mut period = default.max(min);
        let init =
            |c: &IAudioClient, period: i64| unsafe { c.Initialize(AUDCLNT_SHAREMODE_EXCLUSIVE, AUDCLNT_STREAMFLAGS_EVENTCALLBACK, period, period, (&w as *const WaveFormatExtensible).cast(), None) };
        if let Err(e) = init(&c, period) {
            if e.code() != AUDCLNT_E_BUFFER_SIZE_NOT_ALIGNED {
                return Err(anyhow!("exclusive mode on {id}: {e} (another app may be using it)"));
            }
            // the period must match the card's buffer alignment
            let frames = unsafe { c.GetBufferSize()? };
            period = (10_000_000.0 * frames as f64 / rate as f64 + 0.5) as i64;
            c = client(id)?;
            init(&c, period).map_err(|e| anyhow!("exclusive mode on {id}: {e}"))?;
        }
        let event = unsafe { CreateEventW(None, false, false, None)? };
        unsafe { c.SetEventHandle(event)? };
        let frames = unsafe { c.GetBufferSize()? };
        let render: IAudioRenderClient = unsafe { c.GetService()? };
        let latency = unsafe { c.GetStreamLatency().unwrap_or(0) } * 100;
        Ok((c, render, event, frames, latency))
    };
    let (c, render, event, frames, stream_latency) = match start() {
        Ok(v) => v,
        Err(e) => {
            let _ = ready.send(Err(e));
            return;
        }
    };
    let block = channels as usize * layout.container as usize / 8;
    let mut samples = vec![0f32; frames as usize * channels as usize];
    // one buffer ahead, so the card's own buffer is never what Hearth fills next
    let latency_ns = stream_latency + frames as i64 * 1_000_000_000 / rate as i64;
    let mut write = |pull: &mut Pull| -> Result<()> {
        unsafe {
            let p = render.GetBuffer(frames)?;
            pull.fill(&mut samples, latency_ns);
            let out = std::slice::from_raw_parts_mut(p, frames as usize * block);
            convert(&samples, layout, out);
            render.ReleaseBuffer(frames, 0)?;
        }
        Ok(())
    };
    if let Err(e) = write(&mut pull).and_then(|_| unsafe { c.Start().map_err(Into::into) }) {
        let _ = ready.send(Err(e));
        unsafe {
            let _ = CloseHandle(event);
        }
        return;
    }
    let _ = ready.send(Ok(()));
    while stop.try_recv().is_err() {
        if unsafe { WaitForSingleObject(event, 200) } != WAIT_OBJECT_0 {
            continue;
        }
        if let Err(e) = write(&mut pull) {
            tracing::warn!("exclusive output {id}: {e:#}");
            break;
        }
    }
    unsafe {
        let _ = c.Stop();
        let _ = CloseHandle(event);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rates_and_conversion() {
        assert_eq!(rate_order(96_000)[..3], [96_000, 176_400, 192_000]);
        assert_eq!(*rate_order(384_000).last().unwrap(), 44_100);
        let mut out = [0u8; 8];
        convert(&[0.5, -1.0], Layout { container: 32, valid: 24, float: false }, &mut out);
        assert_eq!(i32::from_le_bytes(out[..4].try_into().unwrap()) & 0xFF, 0);
        let mut out = [0u8; 6];
        convert(&[1.0, 0.0], Layout { container: 24, valid: 24, float: false }, &mut out);
        assert_eq!(&out[..3], &[0xFF, 0xFF, 0x7F]);
        // a 16-bit sample reaches a 32-bit container shifted, bit for bit
        let mut out = [0u8; 4];
        convert(&[-12345.0 / 32768.0], Layout { container: 32, valid: 32, float: false }, &mut out);
        assert_eq!(i32::from_le_bytes(out), -12345 << 16);
    }
}
