//! CD drives on Linux: `/dev/sr*`, their names from sysfs, and whether a disc is in (the
//! CD-ROM drive-status ioctl). Reading goes through libcdio's programs
//! ([`crate::platform::cdtools`]).

use std::path::{Path, PathBuf};

use crate::platform::CdDrive;
use crate::platform::cdtools::{DriveList, drive_id};

pub struct SrDrives;

impl DriveList for SrDrives {
    fn drives(&self) -> Vec<CdDrive> {
        let mut v: Vec<PathBuf> = std::fs::read_dir("/dev")
            .map(|r| {
                r.filter_map(|e| e.ok())
                    .map(|e| e.path())
                    .filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("sr") && n.len() > 2 && n[2..].chars().all(|c| c.is_ascii_digit())))
                    .collect()
            })
            .unwrap_or_default();
        v.sort();
        v.into_iter().map(|p| CdDrive { id: drive_id(&p), path: p }).collect()
    }

    /// The drive's vendor and model (sysfs).
    fn name(&self, d: &CdDrive) -> String {
        let read = |f: &str| std::fs::read_to_string(format!("/sys/block/{}/device/{f}", d.id)).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
        match (read("vendor"), read("model")) {
            (Some(v), Some(m)) => format!("{v} {m}"),
            (None, Some(m)) => m,
            _ => format!("CD drive {}", d.id),
        }
    }

    fn disc_present(&self, d: &CdDrive) -> bool {
        disc_ok(&d.path)
    }
}

fn disc_ok(dev: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let Ok(c) = std::ffi::CString::new(dev.as_os_str().as_bytes()) else { return false };
    unsafe {
        let fd = libc::open(c.as_ptr(), libc::O_RDONLY | libc::O_NONBLOCK);
        if fd < 0 {
            return false;
        }
        // CDROM_DRIVE_STATUS, CDSL_CURRENT → CDS_DISC_OK (4)
        let st = libc::ioctl(fd, 0x5326, i32::MAX);
        libc::close(fd);
        st == 4
    }
}
