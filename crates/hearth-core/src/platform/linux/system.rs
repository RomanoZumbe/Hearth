//! The system on Linux: names and ids from `/proc` and systemd, folders, file modes, and
//! SIGTERM.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use anyhow::{Context, Result};

use crate::platform::{Display, Service, System};

pub struct LinuxSystem;

impl System for LinuxSystem {
    fn hostname(&self) -> Option<String> {
        std::fs::read_to_string("/proc/sys/kernel/hostname").ok().or_else(|| std::env::var("HOSTNAME").ok()).map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
    }

    /// systemd's /etc/machine-id.
    fn machine_id(&self) -> Option<String> {
        std::fs::read_to_string("/etc/machine-id").ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
    }

    fn state_dir(&self) -> Option<PathBuf> {
        std::env::var_os("XDG_STATE_HOME").map(PathBuf::from).or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/state")))
    }

    fn default_data_dir(&self) -> Option<PathBuf> {
        None
    }

    fn browse_roots(&self) -> Vec<PathBuf> {
        vec![PathBuf::from("/")]
    }

    fn hidden_folders(&self) -> Vec<PathBuf> {
        ["/proc", "/sys", "/dev", "/run"].iter().map(PathBuf::from).collect()
    }

    fn write_private(&self, path: &Path, data: &[u8]) -> Result<()> {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        let mut f = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(path).with_context(|| format!("writing {}", path.display()))?;
        f.write_all(data)?;
        Ok(())
    }

    fn is_private(&self, path: &Path) -> bool {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(path).is_ok_and(|m| m.permissions().mode() & 0o077 == 0)
    }

    fn free_bytes(&self, path: &Path) -> Option<u64> {
        use std::os::unix::ffi::OsStrExt;
        let c = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
        let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
        if unsafe { libc::statvfs(c.as_ptr(), &mut st) } != 0 {
            return None;
        }
        Some(st.f_bavail as u64 * st.f_frsize as u64)
    }

    fn writable(&self, dir: &Path) -> bool {
        use std::os::unix::ffi::OsStrExt;
        std::ffi::CString::new(dir.as_os_str().as_bytes()).is_ok_and(|c| unsafe { libc::access(c.as_ptr(), libc::W_OK) } == 0)
    }

    fn make_executable(&self, path: &Path) -> Result<()> {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755))?;
        Ok(())
    }

    fn shell(&self, cmd: &str) -> std::process::Command {
        let mut c = std::process::Command::new("sh");
        c.arg("-c").arg(cmd);
        c
    }

    fn shell_exec(&self, cmd: &str) -> std::process::Command {
        self.shell(&format!("exec {cmd}"))
    }

    fn end_with_parent(&self, cmd: &mut std::process::Command) {
        use std::os::unix::process::CommandExt;
        unsafe {
            cmd.pre_exec(|| {
                libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM);
                Ok(())
            });
        }
    }

    fn browsers(&self) -> Vec<String> {
        ["chromium", "chromium-browser", "google-chrome-stable", "google-chrome"].iter().map(|s| s.to_string()).collect()
    }
}

/// The screen backlight (`/sys/class/backlight`).
pub struct Backlight;

impl Display for Backlight {
    fn has_backlight(&self) -> bool {
        std::fs::read_dir("/sys/class/backlight").is_ok_and(|mut d| d.next().is_some())
    }
}

/// SIGTERM (systemd, docker) as a stop request.
pub struct Signals;

type StopFn = Box<dyn Fn() + Send + Sync>;
static STOP: OnceLock<std::sync::Mutex<Vec<StopFn>>> = OnceLock::new();
static PIPE: OnceLock<i32> = OnceLock::new();

extern "C" fn on_term(_: libc::c_int) {
    // only async-signal-safe calls here: tell the watcher thread through the pipe
    if let Some(fd) = PIPE.get() {
        unsafe {
            libc::write(*fd, [1u8].as_ptr().cast(), 1);
        }
    }
}

impl Service for Signals {
    fn on_stop(&self, f: Box<dyn Fn() + Send + Sync>) {
        STOP.get_or_init(Default::default).lock().unwrap().push(f);
        PIPE.get_or_init(|| {
            let mut fds = [0i32; 2];
            if unsafe { libc::pipe(fds.as_mut_ptr()) } != 0 {
                return -1;
            }
            let read = fds[0];
            let _ = std::thread::Builder::new().name("signals".into()).spawn(move || {
                let mut b = [0u8; 1];
                while unsafe { libc::read(read, b.as_mut_ptr().cast(), 1) } == 1 {
                    if let Some(fs) = STOP.get() {
                        for f in fs.lock().unwrap().iter() {
                            f();
                        }
                    }
                }
            });
            unsafe {
                libc::signal(libc::SIGTERM, on_term as *const () as libc::sighandler_t);
            }
            fds[1]
        });
    }
}
