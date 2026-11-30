//! CD drives on Windows, read natively through `DeviceIoControl`: the drive letters of CD
//! drives, disc status, the table of contents, raw audio sectors and eject. The re-reading and
//! the offset are the shared reader's ([`crate::platform::cdread`]).

use std::path::PathBuf;
use std::sync::Mutex;

use anyhow::{Result, anyhow, bail};
use windows::Win32::Foundation::{CloseHandle, GENERIC_READ, HANDLE};
use windows::Win32::Storage::FileSystem::{CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_READ, FILE_SHARE_WRITE, GetDriveTypeW, GetLogicalDrives, GetVolumeInformationW, OPEN_EXISTING};
use windows::Win32::System::IO::DeviceIoControl;
use windows::core::HSTRING;

use crate::platform::cdread::{self, SECTOR, SectorSource, TocEntry, TrackReader};
use crate::platform::{CdDrive, CdDrives, TrackRead};

const DRIVE_CDROM: u32 = 5;
// CTL_CODE(device, function, method, access)
const IOCTL_CDROM_READ_TOC: u32 = 0x0002_4000; // (2, 0x0000, BUFFERED, READ)
const IOCTL_CDROM_RAW_READ: u32 = 0x0002_403E; // (2, 0x000F, OUT_DIRECT, READ)
const IOCTL_STORAGE_CHECK_VERIFY: u32 = 0x002D_4800; // (0x2D, 0x0200, BUFFERED, READ)
const IOCTL_STORAGE_EJECT_MEDIA: u32 = 0x002D_4808; // (0x2D, 0x0202, BUFFERED, READ)
/// RAW_READ_INFO.TrackMode for audio.
const CDDA: u32 = 2;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct TrackData {
    reserved: u8,
    control_adr: u8,
    number: u8,
    reserved1: u8,
    address: [u8; 4],
}

#[repr(C)]
struct CdromToc {
    length: [u8; 2],
    first: u8,
    last: u8,
    tracks: [TrackData; 100],
}

#[repr(C)]
struct RawReadInfo {
    disk_offset: i64,
    sector_count: u32,
    track_mode: u32,
}

/// An open drive (closed when dropped).
struct Handle(HANDLE);

// SAFETY: a file handle may be used from any thread.
unsafe impl Send for Handle {}

impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

fn open(d: &CdDrive) -> Result<Handle> {
    let h = unsafe { CreateFileW(&HSTRING::from(d.path.as_os_str()), GENERIC_READ.0, FILE_SHARE_READ | FILE_SHARE_WRITE, None, OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL, None) }
        .map_err(|e| anyhow!("opening drive {}: {e}", d.id))?;
    Ok(Handle(h))
}

fn ioctl(h: &Handle, code: u32, input: Option<(*const std::ffi::c_void, u32)>, out: Option<(*mut std::ffi::c_void, u32)>) -> std::io::Result<u32> {
    let mut got = 0u32;
    unsafe {
        DeviceIoControl(h.0, code, input.map(|i| i.0), input.map_or(0, |i| i.1), out.map(|o| o.0), out.map_or(0, |o| o.1), Some(&mut got), None).map_err(|e| std::io::Error::other(e.to_string()))?;
    }
    Ok(got)
}

fn read_toc(d: &CdDrive) -> Result<(Vec<TocEntry>, u32)> {
    let h = open(d)?;
    let mut toc = CdromToc { length: [0; 2], first: 0, last: 0, tracks: [TrackData::default(); 100] };
    ioctl(&h, IOCTL_CDROM_READ_TOC, None, Some(((&mut toc as *mut CdromToc).cast(), std::mem::size_of::<CdromToc>() as u32))).map_err(|e| anyhow!("reading the table of contents: {e}"))?;
    if toc.last < toc.first || toc.first == 0 {
        bail!("no table of contents (no disc?)");
    }
    // addresses come as MSF: [_, M, S, F]
    let lsn = |t: &TrackData| ((t.address[1] as u32 * 60 + t.address[2] as u32) * 75 + t.address[3] as u32).saturating_sub(150);
    let n = (toc.last - toc.first + 1) as usize;
    let tracks = toc.tracks[..n].iter().map(|t| TocEntry { number: t.number as u32, lsn: lsn(t), audio: t.control_adr & 0x04 == 0 }).collect();
    Ok((tracks, lsn(&toc.tracks[n])))
}

/// Raw sectors through `IOCTL_CDROM_RAW_READ`.
struct Sectors {
    h: Handle,
    leadout: u32,
}

impl SectorSource for Sectors {
    fn read(&mut self, lba: u32, count: u32) -> std::io::Result<Vec<u8>> {
        let mut out = vec![0u8; count as usize * SECTOR];
        let info = RawReadInfo { disk_offset: lba as i64 * 2048, sector_count: count, track_mode: CDDA };
        let got = ioctl(&self.h, IOCTL_CDROM_RAW_READ, Some(((&info as *const RawReadInfo).cast(), std::mem::size_of::<RawReadInfo>() as u32)), Some((out.as_mut_ptr().cast(), out.len() as u32)))?;
        out.truncate(got as usize);
        if out.len() < count as usize * SECTOR {
            return Err(std::io::Error::other(format!("short read at sector {lba}")));
        }
        Ok(out)
    }

    fn bust_cache(&mut self, lba: u32) {
        // a read far away (the drive's cache holds a few MB at most)
        let away = if lba > self.leadout / 2 { 0 } else { self.leadout.saturating_sub(64) };
        let _ = self.read(away, 1);
    }
}

struct NativeRead {
    r: Mutex<TrackReader<Sectors>>,
}

impl std::io::Read for NativeRead {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.r.get_mut().unwrap().read(buf)
    }
}

impl TrackRead for NativeRead {
    fn problems(&self) -> u32 {
        self.r.lock().unwrap().problems()
    }

    fn finish(self: Box<Self>) -> Result<u32> {
        Ok(self.r.lock().unwrap().problems())
    }
}

pub struct NativeCd;

impl CdDrives for NativeCd {
    fn available(&self) -> bool {
        true
    }

    fn drives(&self) -> Vec<CdDrive> {
        let mask = unsafe { GetLogicalDrives() };
        (0..26u8)
            .filter(|i| mask & (1 << i) != 0)
            .map(|i| (b'A' + i) as char)
            .filter(|l| unsafe { GetDriveTypeW(&HSTRING::from(format!("{l}:\\"))) } == DRIVE_CDROM)
            .map(|l| CdDrive { id: l.to_string(), path: PathBuf::from(format!("\\\\.\\{l}:")) })
            .collect()
    }

    fn name(&self, d: &CdDrive) -> String {
        let mut label = [0u16; 64];
        let ok = unsafe { GetVolumeInformationW(&HSTRING::from(format!("{}:\\", d.id)), Some(&mut label), None, None, None, None) }.is_ok();
        let label = String::from_utf16_lossy(&label).trim_end_matches('\0').to_string();
        if ok && !label.is_empty() { format!("CD drive {}: ({label})", d.id) } else { format!("CD drive {}:", d.id) }
    }

    fn disc_present(&self, d: &CdDrive) -> bool {
        open(d).is_ok_and(|h| ioctl(&h, IOCTL_STORAGE_CHECK_VERIFY, None, None).is_ok())
    }

    fn eject(&self, d: &CdDrive) -> bool {
        open(d).is_ok_and(|h| ioctl(&h, IOCTL_STORAGE_EJECT_MEDIA, None, None).is_ok())
    }

    fn toc(&self, d: &CdDrive) -> Result<String> {
        let (tracks, leadout) = read_toc(d)?;
        Ok(cdread::cd_info_text(&tracks, leadout))
    }

    fn read_track(&self, d: &CdDrive, track: u32, secure: bool, offset: Option<i32>) -> Result<Box<dyn TrackRead>> {
        let (tracks, leadout) = read_toc(d)?;
        let i = tracks.iter().position(|t| t.number == track).ok_or_else(|| anyhow!("no track {track}"))?;
        let t = tracks[i];
        anyhow::ensure!(t.audio, "track {track} isn't audio");
        // to the next track (the last audio track before a data session ends 11400 sectors
        // early: the gap the second session needs), else the lead-out
        let end = match tracks.get(i + 1) {
            Some(n) if !n.audio => n.lsn.saturating_sub(11_400),
            Some(n) => n.lsn,
            None => leadout,
        };
        let src = Sectors { h: open(d)?, leadout };
        Ok(Box::new(NativeRead { r: Mutex::new(TrackReader::new(src, t.lsn, end, leadout, offset.unwrap_or(0), secure)) }))
    }
}
