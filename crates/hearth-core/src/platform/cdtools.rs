//! Ripping with libcdio's programs (`cd-info`, `cd-paranoia`, `eject`; `HEARTH_CDINFO`,
//! `HEARTH_CDPARANOIA`, `HEARTH_EJECT` replace them, with arguments, e.g. "python3 fake.py").
//! Which drives there are and whether a disc is in comes from a [`DriveList`]: the system's
//! (Linux: `/dev/sr*`, sysfs, an ioctl) or the tests' (`HEARTH_CD_DEVICES`).

use std::io::{BufRead, Read};
use std::path::Path;
use std::process::{Child, ChildStdout, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use anyhow::{Context, Result};

use super::{CdDrive, CdDrives, TrackRead};

/// Which drives there are.
pub trait DriveList: Send + Sync {
    fn drives(&self) -> Vec<CdDrive>;
    fn name(&self, d: &CdDrive) -> String;
    fn disc_present(&self, d: &CdDrive) -> bool;
}

/// [`CdDrives`] through libcdio's programs.
pub struct ToolCd<D: DriveList>(pub D);

fn tool(var: &str, default: &str) -> String {
    std::env::var(var).ok().filter(|v| !v.is_empty()).unwrap_or_else(|| default.to_string())
}

/// A program given with arguments.
fn command(spec: &str) -> Command {
    let mut parts = spec.split_whitespace();
    let mut c = Command::new(parts.next().unwrap_or(spec));
    c.args(parts);
    c
}

/// libcdio's programs are there and answer (checked once: a program that's missing can still
/// seem to start, e.g. under an emulator).
fn tools_available() -> bool {
    static OK: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *OK.get_or_init(|| {
        let ok = |spec: String| command(&spec).arg("--version").stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success());
        ok(tool("HEARTH_CDINFO", "cd-info")) && ok(tool("HEARTH_CDPARANOIA", "cd-paranoia"))
    })
}

/// `cd-info`'s output for the disc in a drive (without looking it up online).
fn cd_info(dev: &Path) -> Result<String> {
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

/// cd-paranoia's arguments for one track, raw PCM on its stdout.
fn paranoia(dev: &Path, track: u32, secure: bool, offset: Option<i32>) -> Command {
    let mut cmd = command(&tool("HEARTH_CDPARANOIA", "cd-paranoia"));
    cmd.arg("-d").arg(dev).arg("-e");
    if !secure {
        cmd.arg("-Z");
    }
    if let Some(o) = offset.filter(|o| *o != 0) {
        cmd.arg("-O").arg(o.to_string());
    }
    cmd.arg("-r").arg(track.to_string()).arg("-");
    cmd
}

/// A cd-paranoia message (with `-e`) that means a read problem.
pub fn is_problem(line: &str) -> bool {
    ["[skip]", "[scratch]", "[drift]", "[read error]", "[dropped]"].iter().any(|k| line.contains(k))
}

impl<D: DriveList> CdDrives for ToolCd<D> {
    fn available(&self) -> bool {
        tools_available()
    }

    fn drives(&self) -> Vec<CdDrive> {
        self.0.drives()
    }

    fn name(&self, d: &CdDrive) -> String {
        self.0.name(d)
    }

    fn disc_present(&self, d: &CdDrive) -> bool {
        self.0.disc_present(d)
    }

    fn eject(&self, d: &CdDrive) -> bool {
        command(&tool("HEARTH_EJECT", "eject")).arg(&d.path).stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success())
    }

    fn toc(&self, d: &CdDrive) -> Result<String> {
        cd_info(&d.path)
    }

    fn read_track(&self, d: &CdDrive, track: u32, secure: bool, offset: Option<i32>) -> Result<Box<dyn TrackRead>> {
        let mut child = paranoia(&d.path, track, secure, offset).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().context("cd-paranoia isn't installed (libcdio's tools)")?;
        let out = child.stdout.take().context("no output")?;
        let stderr = child.stderr.take().context("no messages")?;
        let problems = Arc::new(AtomicU32::new(0));
        let p2 = problems.clone();
        let errs = std::thread::spawn(move || {
            for line in std::io::BufReader::new(stderr).lines().map_while(|l| l.ok()) {
                if is_problem(&line) {
                    p2.fetch_add(1, Ordering::Relaxed);
                }
            }
        });
        Ok(Box::new(ParanoiaRead { child, out, problems, errs: Some(errs), track, done: false }))
    }
}

struct ParanoiaRead {
    child: Child,
    out: ChildStdout,
    problems: Arc<AtomicU32>,
    errs: Option<std::thread::JoinHandle<()>>,
    track: u32,
    done: bool,
}

impl Read for ParanoiaRead {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.out.read(buf)
    }
}

impl TrackRead for ParanoiaRead {
    fn problems(&self) -> u32 {
        self.problems.load(Ordering::Relaxed)
    }

    fn finish(mut self: Box<Self>) -> Result<u32> {
        self.done = true;
        let status = self.child.wait()?;
        if let Some(e) = self.errs.take() {
            let _ = e.join();
        }
        anyhow::ensure!(status.success(), "cd-paranoia couldn't read track {}", self.track);
        Ok(self.problems())
    }
}

impl Drop for ParanoiaRead {
    fn drop(&mut self) {
        // dropped before the end (cancelled, the server went away): stop reading
        if !self.done {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

/// The tests' drives (`HEARTH_CD_DEVICES`: paths separated by commas; whether a disc is in:
/// `HEARTH_CD_STATUS_DIR/<id>.inserted`).
pub struct ListedDrives {
    pub paths: Vec<std::path::PathBuf>,
    pub status_dir: Option<std::path::PathBuf>,
}

/// A drive's id: the file name of its device.
pub fn drive_id(dev: &Path) -> String {
    dev.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| dev.to_string_lossy().to_string())
}

impl DriveList for ListedDrives {
    fn drives(&self) -> Vec<CdDrive> {
        self.paths.iter().map(|p| CdDrive { id: drive_id(p), path: p.clone() }).collect()
    }

    fn name(&self, d: &CdDrive) -> String {
        format!("CD drive {}", d.id)
    }

    fn disc_present(&self, d: &CdDrive) -> bool {
        self.status_dir.as_ref().is_some_and(|dir| dir.join(format!("{}.inserted", d.id)).exists())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn listed_drives_and_problems() {
        let dir = std::env::temp_dir().join(format!("hearth-cd-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let l = ListedDrives { paths: vec!["/x/fakesr0".into(), "/x/fakesr1".into()], status_dir: Some(dir.clone()) };
        let ds = l.drives();
        assert_eq!(ds.iter().map(|d| d.id.as_str()).collect::<Vec<_>>(), ["fakesr0", "fakesr1"]);
        assert!(!l.disc_present(&ds[0]));
        std::fs::write(dir.join("fakesr0.inserted"), "").unwrap();
        assert!(l.disc_present(&ds[0]) && !l.disc_present(&ds[1]));
        assert!(is_problem("##: 12 [skip] @ 1000") && !is_problem("Done."));
        let args: Vec<String> = paranoia(Path::new("/x/sr0"), 3, false, Some(6)).get_args().map(|a| a.to_string_lossy().into_owned()).collect();
        assert!(args.join(" ").ends_with("-d /x/sr0 -e -Z -O 6 -r 3 -"), "{args:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
