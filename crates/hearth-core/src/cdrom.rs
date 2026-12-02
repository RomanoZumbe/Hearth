//! CD drives on this machine (ripping plan, phases 4–5), for the server and hearth-bridge:
//! which drives there are (`/dev/sr*`, or `HEARTH_CD_DEVICES`), whether a disc is in (the
//! CD-ROM drive-status ioctl; tests: `HEARTH_CD_STATUS_DIR/<id>.inserted`), their names (sysfs),
//! and libcdio's programs (`cd-info`, `cd-paranoia`, `eject`; `HEARTH_CDINFO`,
//! `HEARTH_CDPARANOIA`, `HEARTH_EJECT` replace them, with arguments).

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{Context, Result};

pub fn devices() -> Vec<PathBuf> {
    if let Ok(list) = std::env::var("HEARTH_CD_DEVICES") {
        return list.split(',').map(str::trim).filter(|s| !s.is_empty()).map(PathBuf::from).collect();
    }
    let mut v: Vec<PathBuf> = std::fs::read_dir("/dev")
        .map(|r| {
            r.filter_map(|e| e.ok())
                .map(|e| e.path())
                .filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("sr") && n.len() > 2 && n[2..].chars().all(|c| c.is_ascii_digit())))
                .collect()
        })
        .unwrap_or_default();
    v.sort();
    v
}

pub fn drive_id(dev: &Path) -> String {
    dev.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| dev.to_string_lossy().to_string())
}

/// The drive's vendor and model (sysfs), for showing.
pub fn drive_name(dev: &Path) -> String {
    let id = drive_id(dev);
    let read = |f: &str| std::fs::read_to_string(format!("/sys/block/{id}/device/{f}")).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    match (read("vendor"), read("model")) {
        (Some(v), Some(m)) => format!("{v} {m}"),
        (None, Some(m)) => m,
        _ => format!("CD drive {id}"),
    }
}

/// Is there a disc in the drive?
pub fn disc_present(dev: &Path) -> bool {
    if let Ok(dir) = std::env::var("HEARTH_CD_STATUS_DIR") {
        return Path::new(&dir).join(format!("{}.inserted", drive_id(dev))).exists();
    }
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

pub fn tool(var: &str, default: &str) -> String {
    std::env::var(var).ok().filter(|v| !v.is_empty()).unwrap_or_else(|| default.to_string())
}

/// libcdio's cd-paranoia: `HEARTH_CDPARANOIA`, else `cd-paranoia` (Debian, Arch, Fedora), else
/// `libcdio-paranoia` (Gentoo's name for it).
pub fn paranoia_program() -> String {
    if let Ok(v) = std::env::var("HEARTH_CDPARANOIA")
        && !v.is_empty()
    {
        return v;
    }
    let on_path = |name: &str| std::env::var_os("PATH").is_some_and(|p| std::env::split_paths(&p).any(|d| d.join(name).is_file()));
    if !on_path("cd-paranoia") && on_path("libcdio-paranoia") { "libcdio-paranoia".into() } else { "cd-paranoia".into() }
}

/// A program given with arguments (tests: "python3 fake.py").
pub fn command(spec: &str) -> Command {
    let mut parts = spec.split_whitespace();
    let mut c = Command::new(parts.next().unwrap_or(spec));
    c.args(parts);
    c
}

/// libcdio's programs are there and answer (checked once: a program that's missing can still
/// seem to start, e.g. under an emulator). See [`tools_present`].
pub fn tools_available() -> bool {
    static OK: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *OK.get_or_init(tools_present)
}

/// libcdio's programs are there, checked now. Each must answer `--version` with success or with
/// its version banner: cd-info 2.2 (Debian 13) prints the banner and then exits with 100 when
/// there's no disc in the drive ("No CD-ROM device found").
pub fn tools_present() -> bool {
    answers(&tool("HEARTH_CDINFO", "cd-info"), "cd-info version") && answers(&paranoia_program(), "paranoia III release")
}

fn answers(spec: &str, banner: &str) -> bool {
    let Ok(out) = command(spec).arg("--version").stdin(Stdio::null()).output() else { return false };
    out.status.success() || String::from_utf8_lossy(&out.stdout).contains(banner) || String::from_utf8_lossy(&out.stderr).contains(banner)
}

/// `cd-info`'s output for the disc in a drive (without looking it up online).
pub fn cd_info(dev: &Path) -> Result<String> {
    let run = |extra: &[&str]| command(&tool("HEARTH_CDINFO", "cd-info")).args(extra).arg("--no-header").arg(format!("--cdrom-device={}", dev.display())).output();
    let mut out = run(&["--no-cddb"]).context("cd-info isn't installed (libcdio's tools)")?;
    if !out.status.success() && String::from_utf8_lossy(&out.stderr).contains("no-cddb") {
        out = run(&[])?;
    }
    if !out.status.success() && out.stdout.is_empty() {
        anyhow::bail!("cd-info couldn't read the disc: {}", String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// cd-paranoia's arguments for one track (`out`: a WAV file, or "-" for raw PCM on stdout).
pub fn paranoia(dev: &Path, track: u32, secure: bool, offset: Option<i32>, out: &str) -> Command {
    let mut cmd = command(&paranoia_program());
    cmd.arg("-d").arg(dev).arg("-e");
    if !secure {
        cmd.arg("-Z");
    }
    if let Some(o) = offset.filter(|o| *o != 0) {
        cmd.arg("-O").arg(o.to_string());
    }
    if out == "-" {
        cmd.arg("-r").arg(track.to_string()).arg("-");
    } else {
        cmd.arg("-w").arg(track.to_string()).arg(out);
    }
    cmd
}

/// A cd-paranoia message (with `-e`) that means a read problem.
pub fn is_problem(line: &str) -> bool {
    ["[skip]", "[scratch]", "[drift]", "[read error]", "[dropped]"].iter().any(|k| line.contains(k))
}

pub fn eject(dev: &Path) -> bool {
    command(&tool("HEARTH_EJECT", "eject")).arg(dev).stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn script(dir: &Path, name: &str, body: &str) -> String {
        let p = dir.join(name);
        std::fs::write(&p, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        p.to_string_lossy().to_string()
    }

    #[test]
    fn version_check_reads_the_banner_not_only_the_exit_code() {
        let dir = std::env::temp_dir().join(format!("hearth-cdrom-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // cd-info 2.2.0 without a disc: banner, then exit 100
        let info = script(&dir, "cd-info", "echo 'cd-info version 2.2.0 aarch64-unknown-linux-gnu'; echo 'No CD-ROM device found.'; exit 100");
        assert!(answers(&info, "cd-info version"));
        // cd-paranoia prints its banner on stderr
        let par = script(&dir, "cd-paranoia", "echo 'cdparanoia III release 10.2 libcdio 2.1.0' >&2; exit 0");
        assert!(answers(&par, "paranoia III release"));
        // something else that fails without the banner, and a program that isn't there
        let other = script(&dir, "broken", "echo 'qemu: could not open cd-info' >&2; exit 1");
        assert!(!answers(&other, "cd-info version"));
        assert!(!answers(&dir.join("missing").to_string_lossy(), "cd-info version"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
