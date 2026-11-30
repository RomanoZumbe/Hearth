//! Updates from the server (`--update-dir DIR`): the server sends [`proto::Update`], the bridge
//! downloads the build over HTTP from the server's web port, checks size and SHA-256, and
//! stages it in DIR:
//!
//! * `hearth-bridge`: the build to run (what ran so far becomes `hearth-bridge.prev`);
//! * `trying`: a new build that hasn't connected yet. The start script counts its starts there
//!   and goes back to the previous build after a few failed ones (on the Pi image:
//!   `hearth-bridge-start`). The new build removes it once it is connected to the server, or
//!   exits after a while without that, so a build that hangs counts as failed too.
//!
//! Then the bridge exits and its supervisor starts it again, now with the new build. Something
//! has to start `DIR/hearth-bridge` when it exists: the bridge doesn't replace its own program
//! file. On the Pi that's `hearth-bridge-start` (with systemd); on Windows the service runs
//! the bridge as `--supervise`, which does the same ([`supervise`]). On Windows the files end in
//! `.exe`.

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use hearth_core::proto;
use hearth_core::sha256::Sha256;

/// This build's version ([`hearth_core::version::full`]: `0.9.0` for releases,
/// `0.9.0-dev+<build id>` otherwise, so every published development build differs).
/// `HEARTH_TEST_VERSION` in the environment overrides it (tests).
pub fn version() -> String {
    if let Ok(v) = std::env::var("HEARTH_TEST_VERSION") {
        if !v.is_empty() {
            return v;
        }
    }
    hearth_core::version::full().to_string()
}

/// At start: a build that is still being tried has this long to connect, else it exits (and
/// counts as a failed start).
pub fn start(dir: &Path) {
    let trying = dir.join("trying");
    if !trying.exists() {
        return;
    }
    let secs = std::env::var("HEARTH_UPDATE_CONFIRM_SECS").ok().and_then(|v| v.parse().ok()).unwrap_or(120u64);
    tracing::info!("new build {}: has {secs} s to connect", version());
    let _ = std::thread::Builder::new().name("update-check".into()).spawn(move || {
        std::thread::sleep(Duration::from_secs(secs));
        if trying.exists() {
            tracing::error!("new build didn't connect to the server within {secs} s; exiting (the previous build takes over after a few tries)");
            std::process::exit(3);
        }
    });
}

/// Connected to the server: a build being tried is good. Returns the version of a build the
/// start script gave up on since (to tell the server), if any.
pub fn confirm(dir: &Path) -> Option<String> {
    let trying = dir.join("trying");
    if trying.exists() {
        match std::fs::remove_file(&trying) {
            Ok(()) => tracing::info!("build {} works; keeping it", version()),
            Err(e) => tracing::warn!("{}: {e}", trying.display()),
        }
        let _ = std::fs::remove_file(dir.join("trying.version"));
    }
    let failed = dir.join("rolled-back");
    let v = std::fs::read_to_string(&failed).ok()?;
    let _ = std::fs::remove_file(&failed);
    let v = v.trim().to_string();
    tracing::warn!("build {v} didn't start; back to {}", version());
    Some(v)
}

/// Download, check and stage the build, then exit so the supervisor restarts into it.
/// `report` sends status messages to the server.
pub fn apply(server: SocketAddr, dir: &Path, u: &proto::Update, report: impl Fn(&str, String)) {
    report("downloading", String::new());
    match stage(server, dir, u) {
        Ok(()) => {
            tracing::info!("update to {} staged in {}; restarting", u.version, dir.display());
            report("restarting", String::new());
            std::thread::sleep(Duration::from_millis(300));
            std::process::exit(0);
        }
        Err(e) => {
            tracing::warn!("update to {} failed: {e:#}", u.version);
            report("failed", format!("{e:#}"));
        }
    }
}

const MAX_SIZE: u64 = 256 << 20;

fn stage(server: SocketAddr, dir: &Path, u: &proto::Update) -> Result<()> {
    if u.size == 0 || u.size > MAX_SIZE {
        bail!("implausible size {}", u.size);
    }
    if !u.path.starts_with('/') || u.path.contains(char::is_whitespace) {
        bail!("bad download path");
    }
    let data = http_get(SocketAddr::new(server.ip(), u.http_port), &u.path, u.size)?;
    check(&data, u)?;
    install(dir, &data, &u.version)
}

/// A build's file name in the update folder ("hearth-bridge", "hearth-bridge.prev"; on
/// Windows with `.exe`).
fn file(dir: &Path, kind: &str) -> PathBuf {
    dir.join(format!("hearth-bridge{kind}{}", std::env::consts::EXE_SUFFIX))
}

/// Put a checked build in place as the one to try next; what ran so far becomes the previous.
fn install(dir: &Path, data: &[u8], version: &str) -> Result<()> {
    std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    let new = file(dir, ".new");
    write_exec(&new, data)?;
    let current = file(dir, "");
    let prev = file(dir, ".prev");
    if current.exists() {
        std::fs::rename(&current, &prev).context("keeping the previous build")?;
    } else if prev.exists() {
        // This machine runs its built-in program: going back means going back to that.
        std::fs::remove_file(&prev).context("removing an old previous build")?;
    }
    std::fs::write(dir.join("trying.version"), format!("{version}\n")).context("marking the new build")?;
    std::fs::write(dir.join("trying"), "0\n").context("marking the new build")?;
    std::fs::rename(&new, &current).context("putting the new build in place")?;
    sync_dir(dir);
    Ok(())
}

/// The download is the announced build: size and SHA-256.
pub fn check(data: &[u8], u: &proto::Update) -> Result<()> {
    if data.len() as u64 != u.size {
        bail!("got {} bytes, expected {}", data.len(), u.size);
    }
    let mut h = Sha256::new();
    h.update(data);
    let sum = h.hex();
    if !sum.eq_ignore_ascii_case(&u.sha256) {
        bail!("checksum mismatch (got {sum})");
    }
    Ok(())
}

fn write_exec(path: &PathBuf, data: &[u8]) -> Result<()> {
    let mut f = std::fs::File::create(path).with_context(|| format!("writing {}", path.display()))?;
    f.write_all(data)?;
    f.sync_all()?;
    hearth_core::platform::current().system.make_executable(path)
}

/// Make the renames survive a power cut right after.
fn sync_dir(dir: &Path) {
    if let Ok(d) = std::fs::File::open(dir) {
        let _ = d.sync_all();
    }
}

/// The program to start next, as the Pi's start script picks it: a new build on trial counts
/// its starts in `trying`; after three failed starts it goes back to the previous build (or the
/// built-in one) and leaves the failed version in `rolled-back` for the bridge to report.
pub fn pick(dir: &Path, builtin: &Path) -> PathBuf {
    let trying = dir.join("trying");
    if trying.exists() {
        let n = std::fs::read_to_string(&trying).ok().and_then(|s| s.trim().parse::<u32>().ok()).unwrap_or(0) + 1;
        if n > 3 {
            tracing::warn!("the new build failed {} times; going back", n - 1);
            let (cur, prev) = (file(dir, ""), file(dir, ".prev"));
            if prev.exists() {
                let _ = std::fs::rename(&prev, &cur);
            } else {
                let _ = std::fs::rename(&cur, file(dir, ".failed"));
            }
            if std::fs::rename(dir.join("trying.version"), dir.join("rolled-back")).is_err() {
                let _ = std::fs::write(dir.join("rolled-back"), "?\n");
            }
            let _ = std::fs::remove_file(&trying);
        } else {
            let _ = std::fs::write(&trying, format!("{n}\n"));
        }
    }
    let cur = file(dir, "");
    if cur.is_file() { cur } else { builtin.to_path_buf() }
}

/// Run the bridge as a child (the built-in program, or an update from `dir`) and start it again
/// whenever it ends, until the service is stopped. For services without a start script
/// (Windows): an update ends the bridge, and the next start picks the new build.
pub fn supervise(dir: &Path, args: Vec<String>) {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};
    let builtin = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("hearth-bridge"));
    let stopping = Arc::new(AtomicBool::new(false));
    let child: Arc<Mutex<Option<std::process::Child>>> = Arc::new(Mutex::new(None));
    {
        let (stopping, child) = (stopping.clone(), child.clone());
        hearth_core::platform::current().service.on_stop(Box::new(move || {
            stopping.store(true, Ordering::SeqCst);
            if let Some(c) = child.lock().unwrap().as_mut() {
                let _ = c.kill();
            }
        }));
    }
    while !stopping.load(Ordering::SeqCst) {
        let program = pick(dir, &builtin);
        tracing::info!("starting {}", program.display());
        match std::process::Command::new(&program).args(&args).spawn() {
            Ok(c) => {
                *child.lock().unwrap() = Some(c);
                loop {
                    let done = child.lock().unwrap().as_mut().map(|c| c.try_wait());
                    match done {
                        Some(Ok(None)) => std::thread::sleep(Duration::from_millis(200)),
                        Some(Ok(Some(st))) => {
                            if !stopping.load(Ordering::SeqCst) {
                                tracing::info!("the bridge ended ({st}); starting it again");
                            }
                            break;
                        }
                        _ => break,
                    }
                }
                *child.lock().unwrap() = None;
            }
            Err(e) => tracing::error!("can't start {}: {e}", program.display()),
        }
        if !stopping.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_secs(1));
        }
    }
}

/// A plain HTTP/1.1 GET of at most `max` bytes (the server's own web port on the LAN).
pub(crate) fn http_get(addr: SocketAddr, path: &str, max: u64) -> Result<Vec<u8>> {
    let mut s = TcpStream::connect_timeout(&addr, Duration::from_secs(10)).with_context(|| format!("connecting to {addr}"))?;
    s.set_read_timeout(Some(Duration::from_secs(30)))?;
    let host = match addr {
        SocketAddr::V6(a) => format!("[{}]:{}", a.ip(), a.port()),
        a => a.to_string(),
    };
    write!(s, "GET {path} HTTP/1.1\r\nHost: {host}\r\nUser-Agent: hearth-bridge/{}\r\nConnection: close\r\n\r\n", version())?;
    let mut raw = Vec::new();
    s.take(max + 64 * 1024).read_to_end(&mut raw).context("downloading")?;
    parse_response(&raw)
}

/// The body of a complete HTTP response (status 200; Content-Length or chunked).
pub fn parse_response(raw: &[u8]) -> Result<Vec<u8>> {
    let end = raw.windows(4).position(|w| w == b"\r\n\r\n").ok_or_else(|| anyhow!("no HTTP response"))?;
    let head = String::from_utf8_lossy(&raw[..end]);
    let body = &raw[end + 4..];
    let mut lines = head.split("\r\n");
    let status = lines.next().unwrap_or("");
    if status.split_whitespace().nth(1) != Some("200") {
        bail!("server answered {status:?}");
    }
    let mut len = None;
    let mut chunked = false;
    for l in lines {
        if let Some((k, v)) = l.split_once(':') {
            match k.trim().to_ascii_lowercase().as_str() {
                "content-length" => len = v.trim().parse::<usize>().ok(),
                "transfer-encoding" => chunked = v.to_ascii_lowercase().contains("chunked"),
                _ => {}
            }
        }
    }
    if chunked {
        let mut out = Vec::new();
        let mut rest = body;
        loop {
            let nl = rest.windows(2).position(|w| w == b"\r\n").ok_or_else(|| anyhow!("bad chunk"))?;
            let size_str = String::from_utf8_lossy(&rest[..nl]);
            let size = usize::from_str_radix(size_str.split(';').next().unwrap_or("").trim(), 16).map_err(|_| anyhow!("bad chunk size"))?;
            rest = &rest[nl + 2..];
            if size == 0 {
                return Ok(out);
            }
            if rest.len() < size + 2 {
                bail!("download cut short");
            }
            out.extend_from_slice(&rest[..size]);
            rest = &rest[size + 2..];
        }
    }
    match len {
        Some(n) if body.len() < n => bail!("download cut short ({} of {n} bytes)", body.len()),
        Some(n) => Ok(body[..n].to_vec()),
        None => Ok(body.to_vec()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn upd(data: &[u8]) -> proto::Update {
        proto::Update { version: "x".into(), http_port: 1, path: "/b".into(), sha256: hearth_core::sha256::hex(data), size: data.len() as u64 }
    }

    #[test]
    fn checks_size_and_sum() {
        let u = upd(b"new build");
        assert!(check(b"new build", &u).is_ok());
        assert!(check(b"new buil", &u).unwrap_err().to_string().contains("bytes"));
        assert!(check(b"new bui!d", &u).unwrap_err().to_string().contains("checksum"));
    }

    #[test]
    fn responses() {
        assert_eq!(parse_response(b"HTTP/1.1 200 OK\r\ncontent-length: 3\r\n\r\nabc").unwrap(), b"abc");
        assert_eq!(parse_response(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n3\r\nabc\r\n2\r\nde\r\n0\r\n\r\n").unwrap(), b"abcde");
        assert!(parse_response(b"HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\n\r\n").is_err());
        assert!(parse_response(b"HTTP/1.1 200 OK\r\ncontent-length: 9\r\n\r\nabc").is_err());
    }

    #[test]
    fn picking_goes_back_after_three_failed_starts() {
        let dir = std::env::temp_dir().join(format!("hearth-pick-test-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let builtin = PathBuf::from("builtin");
        assert_eq!(pick(&dir, &builtin), builtin, "no update: the built-in program");
        install(&dir, b"A", "a").unwrap();
        for n in 1..=3 {
            assert_eq!(pick(&dir, &builtin), file(&dir, ""), "start {n} of the new build");
        }
        assert_eq!(pick(&dir, &builtin), builtin, "three failed starts: back to the built-in one");
        assert_eq!(std::fs::read_to_string(dir.join("rolled-back")).unwrap().trim(), "a");
        assert!(!dir.join("trying").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn staging_keeps_the_previous_build() {
        let dir = std::env::temp_dir().join(format!("hearth-update-test-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        // built-in program → A, then A → B
        std::fs::write(file(&dir, ".prev"), "stale").unwrap();
        install(&dir, b"A", "a").unwrap();
        assert!(!file(&dir, ".prev").exists(), "from the built-in program: nothing to go back to but it");
        assert_eq!(std::fs::read_to_string(dir.join("trying")).unwrap(), "0\n");
        install(&dir, b"B", "b").unwrap();
        assert_eq!(std::fs::read(file(&dir, "")).unwrap(), b"B");
        assert_eq!(std::fs::read(file(&dir, ".prev")).unwrap(), b"A");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
