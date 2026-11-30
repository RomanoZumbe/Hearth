//! The system on Windows: the computer's name, `MachineGuid`, folders, drive letters, file
//! permissions (an ACL for Hearth and administrators only), and child processes that end with
//! Hearth (a job object).

use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use anyhow::{Result, anyhow};
use windows::Win32::Foundation::{HANDLE, HLOCAL, LocalFree};
use windows::Win32::Security::Authorization::{ConvertSecurityDescriptorToStringSecurityDescriptorW, ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1};
use windows::Win32::Security::{DACL_SECURITY_INFORMATION, GetFileSecurityW, PROTECTED_DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, SetFileSecurityW};
use windows::Win32::Storage::FileSystem::{GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives};
use windows::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation, SetInformationJobObject,
};
use windows::Win32::System::Registry::{HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW};
use windows::Win32::System::SystemInformation::{ComputerNameDnsHostname, GetComputerNameExW};
use windows::Win32::System::Threading::GetCurrentProcess;
use windows::core::{HSTRING, PCWSTR, PWSTR};

use crate::platform::System;

/// DRIVE_REMOTE from GetDriveTypeW.
const DRIVE_REMOTE: u32 = 4;
/// Owner, SYSTEM and administrators may do anything; nobody else; not inherited.
const PRIVATE_SDDL: &str = "D:P(A;;FA;;;OW)(A;;FA;;;SY)(A;;FA;;;BA)";

fn wide(p: &Path) -> Vec<u16> {
    p.as_os_str().encode_wide().chain(Some(0)).collect()
}

pub struct WindowsSystem;

impl System for WindowsSystem {
    fn hostname(&self) -> Option<String> {
        unsafe {
            let mut len = 0u32;
            let _ = GetComputerNameExW(ComputerNameDnsHostname, None, &mut len);
            let mut buf = vec![0u16; len as usize + 1];
            if GetComputerNameExW(ComputerNameDnsHostname, Some(PWSTR(buf.as_mut_ptr())), &mut len).is_ok() {
                let s = String::from_utf16_lossy(&buf[..len as usize]);
                if !s.is_empty() {
                    return Some(s);
                }
            }
        }
        std::env::var("COMPUTERNAME").ok().filter(|s| !s.is_empty())
    }

    /// The registry's `MachineGuid` (set when Windows was installed).
    fn machine_id(&self) -> Option<String> {
        let mut buf = [0u16; 128];
        let mut size = (buf.len() * 2) as u32;
        let r = unsafe {
            RegGetValueW(HKEY_LOCAL_MACHINE, &HSTRING::from("SOFTWARE\\Microsoft\\Cryptography"), &HSTRING::from("MachineGuid"), RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr().cast()), Some(&mut size))
        };
        if r.is_err() {
            return None;
        }
        let n = (size as usize / 2).saturating_sub(1);
        let s = String::from_utf16_lossy(&buf[..n.min(buf.len())]).replace('-', "").to_ascii_lowercase();
        (!s.is_empty()).then_some(s)
    }

    fn state_dir(&self) -> Option<PathBuf> {
        std::env::var_os("LOCALAPPDATA").map(PathBuf::from)
    }

    fn default_data_dir(&self) -> Option<PathBuf> {
        None
    }

    /// The drives (letters), mapped network drives included.
    fn browse_roots(&self) -> Vec<PathBuf> {
        let mask = unsafe { GetLogicalDrives() };
        (0..26u8).filter(|i| mask & (1 << i) != 0).map(|i| PathBuf::from(format!("{}:\\", (b'A' + i) as char))).collect()
    }

    fn hidden_folders(&self) -> Vec<PathBuf> {
        let mut v: Vec<PathBuf> = std::env::var_os("SystemRoot").map(PathBuf::from).into_iter().collect();
        for root in self.browse_roots() {
            v.push(root.join("$Recycle.Bin"));
            v.push(root.join("System Volume Information"));
        }
        v
    }

    fn write_private(&self, path: &Path, data: &[u8]) -> Result<()> {
        std::fs::write(path, data).map_err(|e| anyhow!("writing {}: {e}", path.display()))?;
        unsafe {
            let mut sd = PSECURITY_DESCRIPTOR::default();
            ConvertStringSecurityDescriptorToSecurityDescriptorW(&HSTRING::from(PRIVATE_SDDL), SDDL_REVISION_1, &mut sd, None)?;
            let r = SetFileSecurityW(PCWSTR(wide(path).as_ptr()), DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION, sd);
            let _ = LocalFree(Some(HLOCAL(sd.0)));
            r.ok().map_err(|e| anyhow!("limiting access to {}: {e}", path.display()))?;
        }
        Ok(())
    }

    /// Nobody but the owner, SYSTEM and administrators in the file's ACL.
    fn is_private(&self, path: &Path) -> bool {
        unsafe {
            let w = wide(path);
            let mut need = 0u32;
            let _ = GetFileSecurityW(PCWSTR(w.as_ptr()), DACL_SECURITY_INFORMATION.0, None, 0, &mut need);
            let mut buf = vec![0u8; need as usize];
            if !GetFileSecurityW(PCWSTR(w.as_ptr()), DACL_SECURITY_INFORMATION.0, Some(PSECURITY_DESCRIPTOR(buf.as_mut_ptr().cast())), need, &mut need).as_bool() {
                return false;
            }
            let mut s = PWSTR::null();
            if ConvertSecurityDescriptorToStringSecurityDescriptorW(PSECURITY_DESCRIPTOR(buf.as_mut_ptr().cast()), SDDL_REVISION_1, DACL_SECURITY_INFORMATION, &mut s, None).is_err() {
                return false;
            }
            let sddl = s.to_string().unwrap_or_default();
            let _ = LocalFree(Some(HLOCAL(s.0.cast())));
            sddl.starts_with("D:P") && ![";;;WD)", ";;;BU)", ";;;AU)", ";;;IU)"].iter().any(|x| sddl.contains(x))
        }
    }

    fn free_bytes(&self, path: &Path) -> Option<u64> {
        let mut free = 0u64;
        unsafe { GetDiskFreeSpaceExW(PCWSTR(wide(path).as_ptr()), Some(&mut free), None, None).ok()? };
        Some(free)
    }

    fn writable(&self, dir: &Path) -> bool {
        let probe = dir.join(format!(".hearth-write-{}", std::process::id()));
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&probe) {
            Ok(f) => {
                drop(f);
                let _ = std::fs::remove_file(&probe);
                true
            }
            Err(_) => false,
        }
    }

    fn make_executable(&self, _path: &Path) -> Result<()> {
        Ok(())
    }

    fn shell(&self, cmd: &str) -> std::process::Command {
        use std::os::windows::process::CommandExt;
        let mut c = std::process::Command::new("cmd");
        c.arg("/C").raw_arg(cmd);
        c
    }

    /// Children are in Hearth's job, which ends them when Hearth ends.
    fn end_with_parent(&self, _cmd: &mut std::process::Command) {
        static JOB: OnceLock<isize> = OnceLock::new();
        JOB.get_or_init(|| unsafe {
            let Ok(job) = CreateJobObjectW(None, PCWSTR::null()) else { return 0 };
            let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            let _ = SetInformationJobObject(
                job,
                JobObjectExtendedLimitInformation,
                (&info as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            );
            let _ = AssignProcessToJobObject(job, GetCurrentProcess());
            job.0 as isize
        });
    }

    /// Chrome and Edge have Widevine built in.
    fn browsers(&self) -> Vec<String> {
        let mut v = Vec::new();
        for var in ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"] {
            if let Some(base) = std::env::var_os(var).map(PathBuf::from) {
                v.push(base.join("Google\\Chrome\\Application\\chrome.exe").to_string_lossy().into_owned());
                v.push(base.join("Microsoft\\Edge\\Application\\msedge.exe").to_string_lossy().into_owned());
            }
        }
        v.extend(["chrome".to_string(), "msedge".to_string()]);
        v
    }

    fn build_arch(&self) -> String {
        format!("{}_windows", std::env::consts::ARCH)
    }

    /// `%ProgramData%\<name>`.
    fn service_data_dir(&self, name: &str) -> Option<PathBuf> {
        std::env::var_os("ProgramData").map(|d| PathBuf::from(d).join(name))
    }

    fn case_insensitive_paths(&self) -> bool {
        true
    }

    /// Network shares (`\\server\share`, mapped drives): their change notices can't be trusted.
    fn unreliable_watch(&self, dir: &Path) -> bool {
        let s = dir.to_string_lossy();
        let s = s.strip_prefix(r"\\?\").unwrap_or(&s);
        if s.starts_with(r"\\") || s.starts_with("UNC\\") {
            return true;
        }
        let Some(root) = s.get(..3).filter(|r| r.ends_with(":\\")) else { return false };
        let w: Vec<u16> = std::ffi::OsString::from_wide(&root.encode_utf16().collect::<Vec<_>>()).encode_wide().chain(Some(0)).collect();
        unsafe { GetDriveTypeW(PCWSTR(w.as_ptr())) == DRIVE_REMOTE }
    }
}

#[allow(dead_code)]
fn _handle(_: HANDLE) {}
