//! CD drives on the bridge machine (ripping plan, phase 5). The bridge only reads: it reports
//! its drives (and whether a disc is in), answers the server's commands with `cd-info`'s output
//! and each track's audio from `cd-paranoia` (raw PCM, in pieces with a CRC-32), and ejects.
//! The server works out the disc ID, checks AccurateRip, encodes and files, so a bridge needs no
//! internet access.

use std::collections::HashMap;
use std::io::{BufRead, Read};
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::{Duration, Instant};

use hearth_core::cdrom;
use hearth_core::proto::{self, CdCommand, CdDrive, CdDrives, CdEvent, Msg};
use parking_lot::Mutex;

/// Sends a message to the server; false when the connection is gone.
pub type Sender = Arc<dyn Fn(&Msg) -> bool + Send + Sync>;

/// Whether this machine can rip (libcdio's tools are there).
pub fn available() -> bool {
    cdrom::tools_available()
}

fn list() -> Vec<CdDrive> {
    cdrom::devices().iter().map(|d| CdDrive { id: cdrom::drive_id(d), name: cdrom::drive_name(d), disc: cdrom::disc_present(d) }).collect()
}

/// Report the drives now and whenever they change, while `alive`. Without libcdio's programs
/// the drives are still reported (the server says what's missing), and the programs are looked
/// for again every 30 s, so installing them needs no restart.
pub fn watch(send: Sender, alive: Arc<dyn Fn() -> bool + Send + Sync>) {
    let _ = std::thread::Builder::new().name("cd-watch".into()).spawn(move || {
        let mut last: Option<CdDrives> = None;
        let mut tools = available();
        let mut checked = Instant::now();
        while alive() {
            if !tools && checked.elapsed() >= Duration::from_secs(30) {
                tools = cdrom::tools_present();
                checked = Instant::now();
                if tools {
                    tracing::info!("cd-info and cd-paranoia found: CD drives can rip now");
                }
            }
            let now = CdDrives { drives: list(), tools_missing: !tools };
            // nothing to say about missing programs when there's no drive
            let now = if now.drives.is_empty() { CdDrives::default() } else { now };
            if last.as_ref() != Some(&now) {
                if !send(&Msg::CdDrives(now.clone())) {
                    break;
                }
                last = Some(now);
            }
            std::thread::sleep(Duration::from_secs(2));
        }
    });
}

fn cancels() -> &'static Mutex<HashMap<String, Arc<AtomicBool>>> {
    static C: std::sync::OnceLock<Mutex<HashMap<String, Arc<AtomicBool>>>> = std::sync::OnceLock::new();
    C.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Do what the server asked of a drive (in the background).
pub fn command(send: Sender, cmd: CdCommand) {
    let Some(dev) = cdrom::devices().into_iter().find(|d| cdrom::drive_id(d) == cmd.drive) else {
        send(&Msg::CdEvent(CdEvent { drive: cmd.drive.clone(), kind: "error".into(), track: cmd.track, message: format!("no drive {} on the bridge", cmd.drive), ..Default::default() }));
        return;
    };
    let index = list().iter().position(|d| d.id == cmd.drive).unwrap_or(0) as u8;
    match cmd.action.as_str() {
        "cancel" => {
            if let Some(c) = cancels().lock().get(&cmd.drive) {
                c.store(true, Ordering::SeqCst);
            }
        }
        "eject" => {
            if let Some(c) = cancels().lock().get(&cmd.drive) {
                c.store(true, Ordering::SeqCst);
            }
            let _ = std::thread::spawn(move || {
                if !cdrom::eject(&dev) {
                    tracing::warn!("couldn't eject {}", dev.display());
                }
            });
        }
        "toc" => {
            let _ = std::thread::spawn(move || {
                let ev = match cdrom::cd_info(&dev) {
                    Ok(out) => CdEvent { drive: cmd.drive.clone(), kind: "toc".into(), cdinfo: Some(out), ..Default::default() },
                    Err(e) => CdEvent { drive: cmd.drive.clone(), kind: "error".into(), message: format!("{e:#}"), ..Default::default() },
                };
                send(&Msg::CdEvent(ev));
            });
        }
        "read" => {
            let cancel = Arc::new(AtomicBool::new(false));
            cancels().lock().insert(cmd.drive.clone(), cancel.clone());
            let _ = std::thread::Builder::new().name("cd-read".into()).spawn(move || {
                let ev = match read(&send, &dev, index, &cmd, &cancel) {
                    Ok((bytes, problems)) => CdEvent { drive: cmd.drive.clone(), kind: "done".into(), track: cmd.track, bytes, problems, ..Default::default() },
                    Err(e) => CdEvent { drive: cmd.drive.clone(), kind: "error".into(), track: cmd.track, message: format!("{e:#}"), ..Default::default() },
                };
                send(&Msg::CdEvent(ev));
            });
        }
        other => tracing::debug!("unknown CD command {other:?}"),
    }
}

/// Read one track with cd-paranoia (raw PCM on its stdout) and send it in pieces.
fn read(send: &Sender, dev: &std::path::Path, index: u8, cmd: &CdCommand, cancel: &AtomicBool) -> anyhow::Result<(u64, u32)> {
    let mut child = cdrom::paranoia(dev, cmd.track, cmd.secure, cmd.offset, "-")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| anyhow::anyhow!("cd-paranoia isn't installed on the bridge: {e}"))?;
    let mut out = child.stdout.take().unwrap();
    let stderr = child.stderr.take().unwrap();
    let problems = Arc::new(AtomicU32::new(0));
    let p2 = problems.clone();
    let errs = std::thread::spawn(move || {
        for line in std::io::BufReader::new(stderr).lines().map_while(|l| l.ok()) {
            if cdrom::is_problem(&line) {
                p2.fetch_add(1, Ordering::Relaxed);
            }
        }
    });
    let mut buf = vec![0u8; 64 * 1024];
    let mut sent = 0u64;
    let mut carry: Vec<u8> = Vec::new();
    let mut last = Instant::now();
    let result = (|| -> anyhow::Result<()> {
        loop {
            if cancel.load(Ordering::SeqCst) {
                anyhow::bail!("cancelled");
            }
            let n = out.read(&mut buf)?;
            if n == 0 {
                break;
            }
            carry.extend_from_slice(&buf[..n]);
            // whole stereo frames, in pieces of up to 64 KB
            while carry.len() >= 64 * 1024 {
                let piece: Vec<u8> = carry.drain(..64 * 1024).collect();
                anyhow::ensure!(send(&Msg::CdAudio { drive: index, track: cmd.track as u8, offset: sent, crc: proto::crc32(&piece), data: piece.clone() }), "the server went away");
                sent += piece.len() as u64;
            }
            if last.elapsed() >= Duration::from_millis(500) {
                last = Instant::now();
                send(&Msg::CdEvent(CdEvent { drive: cmd.drive.clone(), kind: "progress".into(), track: cmd.track, bytes: sent, problems: problems.load(Ordering::Relaxed), ..Default::default() }));
            }
        }
        if !carry.is_empty() {
            let piece = std::mem::take(&mut carry);
            anyhow::ensure!(send(&Msg::CdAudio { drive: index, track: cmd.track as u8, offset: sent, crc: proto::crc32(&piece), data: piece.clone() }), "the server went away");
            sent += piece.len() as u64;
        }
        Ok(())
    })();
    if result.is_err() {
        let _ = child.kill();
    }
    let status = child.wait()?;
    let _ = errs.join();
    result?;
    anyhow::ensure!(status.success(), "cd-paranoia couldn't read track {}", cmd.track);
    Ok((sent, problems.load(Ordering::Relaxed)))
}
