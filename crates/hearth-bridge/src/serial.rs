//! USB serial devices passed through to the server (knob plan, phase 3). Generic: the bridge
//! knows nothing about any particular device.
//!
//! - The server says which USB ids its plugins declared ([`proto::SerialOffer`]); the bridge
//!   reports the matching `ttyACM*`/`ttyUSB*` devices plugged in ([`proto::SerialDevices`]),
//!   whenever that changes.
//! - The server opens and closes ports, sets their speed and DTR/RTS lines
//!   ([`proto::SerialCtl`]); bytes go both ways unchanged ([`Msg::SerialData`]). The bridge
//!   doesn't look at them.
//! - It flashes ESP32-based devices through their boot ROM ([`proto::SerialFlash`], with
//!   espflash): the image comes from the server, checked by size and SHA-256.
//!
//! The ports come from the platform ([`hearth_core::platform::SerialPorts`], the `serialport`
//! crate on every system). Tests: `HEARTH_SERIAL_DEVICES=<file>` replaces them with fake
//! devices (see [`hearth_core::platform::fake::serial`]); with it set, real devices are never
//! touched.

use std::collections::HashMap;
use std::fs::File;
use std::io::Write;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use hearth_core::platform::{self, SerialLink, SerialPortInfo};
use hearth_core::proto::{self, Msg, SerialCtl, SerialDevice, SerialDevices, SerialEvent, SerialFlash};
use hearth_core::sha256::Sha256;
use parking_lot::Mutex;

/// Sends a message to the server; false when the connection is gone.
pub type Sender = Arc<dyn Fn(&Msg) -> bool + Send + Sync>;

/// The largest flash image accepted (an ESP32's whole flash is at most 16 MB here).
const MAX_IMAGE: u64 = 32 << 20;
/// How often the device list is looked at.
const SCAN_EVERY: Duration = Duration::from_millis(700);

/// A device found on this machine, offered or not.
#[derive(Debug, Clone, PartialEq)]
struct Found {
    info: SerialDevice,
    path: PathBuf,
    port: SerialPortInfo,
    flash_out: Option<PathBuf>,
}

/// A device id that is safe in JSON, logs and URLs: `vvvv:pppp:<serial or port>`.
fn device_id(vid: &str, pid: &str, serial: &str, port: &str) -> String {
    let tail = if serial.is_empty() { port } else { serial };
    let tail: String = tail.chars().filter(|c| c.is_ascii_alphanumeric() || "-_.".contains(*c)).take(64).collect();
    format!("{vid}:{pid}:{tail}")
}

fn scan() -> Vec<Found> {
    platform::current()
        .serial
        .list()
        .into_iter()
        .map(|p| Found {
            info: SerialDevice {
                id: device_id(&p.vid, &p.pid, &p.serial, &p.port),
                vid: p.vid.clone(),
                pid: p.pid.clone(),
                serial: p.serial.clone(),
                manufacturer: p.manufacturer.clone(),
                product: p.product.clone(),
                port: p.port.clone(),
            },
            path: p.path.clone(),
            flash_out: p.flash_out.clone(),
            port: p,
        })
        .collect()
}

/// Whether this machine can pass serial devices through.
pub fn available() -> bool {
    platform::current().serial.available()
}

struct Port {
    dev: String,
    link: Arc<dyn SerialLink>,
    stop: Arc<AtomicBool>,
    writes: mpsc::Sender<Vec<u8>>,
}

impl Drop for Port {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// One session's serial state.
pub struct Serial {
    send: Sender,
    alive: Arc<dyn Fn() -> bool + Send + Sync>,
    server: SocketAddr,
    offer: Mutex<Vec<String>>,
    /// The devices found at the last look (offered or not).
    found: Mutex<Vec<Found>>,
    /// What was last reported to the server.
    reported: Mutex<Option<Vec<SerialDevice>>>,
    ports: Mutex<HashMap<u32, Port>>,
    flashing: Mutex<Vec<String>>,
    rescan: AtomicBool,
}

impl Serial {
    pub fn new(send: Sender, alive: Arc<dyn Fn() -> bool + Send + Sync>, server: SocketAddr) -> Arc<Self> {
        Arc::new(Serial {
            send,
            alive,
            server,
            offer: Mutex::new(vec![]),
            found: Mutex::new(vec![]),
            reported: Mutex::new(None),
            ports: Mutex::new(HashMap::new()),
            flashing: Mutex::new(vec![]),
            rescan: AtomicBool::new(false),
        })
    }

    fn event(&self, e: SerialEvent) {
        (self.send)(&Msg::SerialEvent(e));
    }

    /// The offered devices among those found.
    fn offered(&self, found: &[Found]) -> Vec<Found> {
        let offer = self.offer.lock().clone();
        found.iter().filter(|f| offer.iter().any(|p| proto::usb_id_matches(p, &f.info.vid, &f.info.pid))).cloned().collect()
    }

    fn device(&self, id: &str) -> Option<Found> {
        let found = self.found.lock().clone();
        self.offered(&found).into_iter().find(|f| f.info.id == id)
    }

    /// Look at the devices now: report changes, close ports of devices that went.
    fn look(&self) {
        let found = scan();
        *self.found.lock() = found.clone();
        let now: Vec<SerialDevice> = self.offered(&found).into_iter().map(|f| f.info).collect();
        let changed = self.reported.lock().as_ref() != Some(&now);
        if changed {
            // don't report "nothing" before anything was offered or seen
            if self.reported.lock().is_some() || !now.is_empty() {
                if !(self.send)(&Msg::SerialDevices(SerialDevices { devices: now.clone() })) {
                    return;
                }
            }
            *self.reported.lock() = Some(now.clone());
            let gone: Vec<(u32, String)> = self.ports.lock().iter().filter(|(_, p)| !now.iter().any(|d| d.id == p.dev)).map(|(h, p)| (*h, p.dev.clone())).collect();
            for (h, dev) in gone {
                self.ports.lock().remove(&h);
                tracing::info!("serial {dev}: unplugged, port closed");
                self.event(SerialEvent { handle: h, dev, kind: "closed".into(), message: "unplugged".into(), ..Default::default() });
            }
        }
    }

    /// Look at the devices about once a second while the session lasts.
    pub fn watch(self: &Arc<Self>) {
        let me = self.clone();
        let _ = std::thread::Builder::new().name("serial-watch".into()).spawn(move || {
            while (me.alive)() {
                me.look();
                let until = Instant::now() + SCAN_EVERY;
                while Instant::now() < until && !me.rescan.swap(false, Ordering::Relaxed) {
                    std::thread::sleep(Duration::from_millis(50));
                }
            }
            me.ports.lock().clear();
        });
    }

    /// The server's offer changed.
    pub fn set_offer(&self, ids: Vec<String>) {
        let ids: Vec<String> = ids.into_iter().filter(|p| proto::valid_usb_pattern(p)).take(64).collect();
        tracing::info!("serial: offering devices {}", if ids.is_empty() { "none".to_string() } else { ids.join(", ") });
        *self.offer.lock() = ids;
        self.rescan.store(true, Ordering::Relaxed);
    }

    pub fn control(self: &Arc<Self>, c: SerialCtl) {
        let h = c.handle;
        let err = |dev: &str, msg: String| SerialEvent { handle: h, dev: dev.into(), kind: "error".into(), message: msg, ..Default::default() };
        match c.action.as_str() {
            "open" => {
                if h == 0 || self.ports.lock().contains_key(&h) {
                    return self.event(err(&c.dev, "bad handle".into()));
                }
                let Some(dev) = self.device(&c.dev) else { return self.event(err(&c.dev, format!("no offered device {}", c.dev))) };
                if self.flashing.lock().contains(&dev.info.id) {
                    return self.event(err(&c.dev, "it is being flashed".into()));
                }
                if self.ports.lock().values().any(|p| p.dev == dev.info.id) {
                    return self.event(err(&c.dev, "it is open already".into()));
                }
                let baud = if c.baud == 0 { 115_200 } else { c.baud };
                match platform::current().serial.open(&dev.port, baud) {
                    Ok(link) => self.start_port(h, dev, Arc::from(link)),
                    Err(e) => self.event(err(&c.dev, format!("{e:#}"))),
                }
            }
            "close" => {
                if let Some(p) = self.ports.lock().remove(&h) {
                    tracing::info!("serial {}: closed", p.dev);
                    self.event(SerialEvent { handle: h, dev: p.dev.clone(), kind: "closed".into(), ..Default::default() });
                }
            }
            "baud" => {
                let ports = self.ports.lock();
                let Some(p) = ports.get(&h) else { return };
                if let Err(e) = p.link.set_baud(c.baud) {
                    let dev = p.dev.clone();
                    drop(ports);
                    self.event(err(&dev, format!("{e:#}")));
                }
            }
            "lines" => {
                let ports = self.ports.lock();
                let Some(p) = ports.get(&h) else { return };
                if let Err(e) = p.link.set_lines(c.dtr, c.rts) {
                    let dev = p.dev.clone();
                    drop(ports);
                    self.event(err(&dev, format!("setting DTR/RTS: {e}")));
                }
            }
            other => self.event(err(&c.dev, format!("unknown action {other:?}"))),
        }
    }

    fn start_port(self: &Arc<Self>, h: u32, dev: Found, link: Arc<dyn SerialLink>) {
        let (mut reader, mut writer) = match (link.reader(), link.writer()) {
            (Ok(r), Ok(w)) => (r, w),
            (Err(e), _) | (_, Err(e)) => {
                return self.event(SerialEvent { handle: h, dev: dev.info.id.clone(), kind: "error".into(), message: format!("{e:#}"), ..Default::default() });
            }
        };
        let stop = Arc::new(AtomicBool::new(false));
        let (tx, rx) = mpsc::channel::<Vec<u8>>();
        // reader: everything the device sends goes to the server as it is
        {
            let (stop, me, id) = (stop.clone(), self.clone(), dev.info.id.clone());
            let _ = std::thread::Builder::new().name("serial-read".into()).spawn(move || {
                let mut buf = vec![0u8; 16 * 1024];
                while !stop.load(Ordering::Relaxed) {
                    match reader.read(&mut buf) {
                        Ok(0) => {}
                        Ok(n) => {
                            if !(me.send)(&Msg::SerialData { handle: h, data: buf[..n].to_vec() }) {
                                break;
                            }
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                        Err(e) => {
                            if !stop.load(Ordering::Relaxed) && me.ports.lock().remove(&h).is_some() {
                                tracing::info!("serial {id}: {e}; port closed");
                                me.event(SerialEvent { handle: h, dev: id.clone(), kind: "closed".into(), message: e.to_string(), ..Default::default() });
                            }
                            break;
                        }
                    }
                }
            });
        }
        // writer: the server's bytes, in order, without holding up the control connection
        {
            let stop = stop.clone();
            let _ = std::thread::Builder::new().name("serial-write".into()).spawn(move || {
                while let Ok(data) = rx.recv() {
                    if stop.load(Ordering::Relaxed) || writer.write_all(&data).is_err() {
                        break;
                    }
                }
            });
        }
        tracing::info!("serial {}: opened ({})", dev.info.id, dev.path.display());
        self.ports.lock().insert(h, Port { dev: dev.info.id.clone(), link, stop, writes: tx });
        self.event(SerialEvent { handle: h, dev: dev.info.id, kind: "opened".into(), ..Default::default() });
    }

    pub fn data(&self, h: u32, data: Vec<u8>) {
        if let Some(p) = self.ports.lock().get(&h) {
            let _ = p.writes.send(data);
        }
    }

    /// Flash an image (in the background).
    pub fn flash(self: &Arc<Self>, f: SerialFlash) {
        let me = self.clone();
        let _ = std::thread::Builder::new().name("serial-flash".into()).spawn(move || {
            let dev = f.dev.clone();
            let report = |state: &str, done: u64, total: u64, message: String| {
                me.event(SerialEvent { dev: dev.clone(), kind: "flash".into(), state: state.into(), done, total, message, ..Default::default() });
            };
            let Some(found) = me.device(&f.dev) else {
                return report("failed", 0, 0, format!("no offered device {}", f.dev));
            };
            {
                let mut fl = me.flashing.lock();
                if fl.contains(&f.dev) {
                    return report("failed", 0, 0, "it is being flashed already".into());
                }
                fl.push(f.dev.clone());
            }
            // an open port on that device is closed first
            let open: Vec<u32> = me.ports.lock().iter().filter(|(_, p)| p.dev == f.dev).map(|(h, _)| *h).collect();
            for h in open {
                me.ports.lock().remove(&h);
                me.event(SerialEvent { handle: h, dev: f.dev.clone(), kind: "closed".into(), message: "flashing".into(), ..Default::default() });
            }
            let result = (|| -> Result<()> {
                report("downloading", 0, f.size, String::new());
                let image = download(me.server, &f)?;
                let total = image.len() as u64;
                let progress = |state: &str, done: u64| report(state, done, total, String::new());
                match &found.flash_out {
                    Some(out) => fake_flash(out, &image, &progress),
                    None => esp_flash(&found, f.offset, &image, &progress),
                }?;
                report("done", total, total, String::new());
                Ok(())
            })();
            if let Err(e) = result {
                tracing::warn!("serial {}: flashing failed: {e:#}", f.dev);
                report("failed", 0, 0, format!("{e:#}"));
            } else {
                tracing::info!("serial {}: flashed", f.dev);
            }
            me.flashing.lock().retain(|d| d != &f.dev);
        });
    }
}

/// The image from the server, checked by size and SHA-256.
fn download(server: SocketAddr, f: &SerialFlash) -> Result<Vec<u8>> {
    if f.size == 0 || f.size > MAX_IMAGE {
        bail!("image size {} out of range", f.size);
    }
    if !f.path.starts_with('/') || f.path.contains(['\r', '\n', ' ']) {
        bail!("bad image path");
    }
    let addr = SocketAddr::new(server.ip(), f.http_port);
    let data = crate::update::http_get(addr, &f.path, f.size).context("downloading the image")?;
    check(&data, f)?;
    Ok(data)
}

pub fn check(data: &[u8], f: &SerialFlash) -> Result<()> {
    if data.len() as u64 != f.size {
        bail!("got {} bytes, expected {}", data.len(), f.size);
    }
    let mut h = Sha256::new();
    h.update(data);
    let sum = h.hex();
    if !sum.eq_ignore_ascii_case(&f.sha256) {
        bail!("checksum mismatch (got {sum})");
    }
    Ok(())
}

/// A test's fake flash: the image written to a file, in steps, with progress.
fn fake_flash(out: &Path, image: &[u8], progress: &dyn Fn(&str, u64)) -> Result<()> {
    progress("connecting", 0);
    let mut f = File::create(out).with_context(|| format!("writing {}", out.display()))?;
    for (i, chunk) in image.chunks(64 * 1024).enumerate() {
        f.write_all(chunk)?;
        progress("writing", ((i * 64 * 1024) + chunk.len()) as u64);
        std::thread::sleep(Duration::from_millis(30));
    }
    progress("verifying", image.len() as u64);
    Ok(())
}

/// Progress from espflash, passed on at most every 0.2 s.
struct Progress<'a> {
    report: &'a dyn Fn(&str, u64),
    base: u64,
    last: Instant,
    total: usize,
}

impl espflash::target::ProgressCallbacks for Progress<'_> {
    fn init(&mut self, _addr: u32, total: usize) {
        self.total = total;
        (self.report)("writing", self.base);
    }
    fn update(&mut self, current: usize) {
        if self.last.elapsed() >= Duration::from_millis(200) {
            self.last = Instant::now();
            // espflash counts in its own (compressed) blocks: scale to the image's bytes
            (self.report)("writing", self.base * current as u64 / self.total.max(1) as u64);
        }
    }
    fn verifying(&mut self) {
        (self.report)("verifying", self.base);
    }
    fn finish(&mut self, _skipped: bool) {}
}

/// Flash through the ESP32 boot ROM: reset into the bootloader (DTR/RTS or the USB-JTAG
/// sequence, as espflash picks by the device), write, verify, reset into the new firmware.
fn esp_flash(dev: &Found, offset: u32, image: &[u8], progress: &dyn Fn(&str, u64)) -> Result<()> {
    use espflash::connection::{Connection, ResetAfterOperation, ResetBeforeOperation};
    use espflash::flasher::Flasher;
    progress("connecting", 0);
    let port = serialport::new(dev.path.to_string_lossy(), 115_200).timeout(Duration::from_secs(3)).open_native().with_context(|| format!("opening {}", dev.path.display()))?;
    let info = serialport::UsbPortInfo {
        vid: u16::from_str_radix(&dev.info.vid, 16).unwrap_or(0),
        pid: u16::from_str_radix(&dev.info.pid, 16).unwrap_or(0),
        serial_number: (!dev.info.serial.is_empty()).then(|| dev.info.serial.clone()),
        manufacturer: (!dev.info.manufacturer.is_empty()).then(|| dev.info.manufacturer.clone()),
        product: (!dev.info.product.is_empty()).then(|| dev.info.product.clone()),
    };
    let conn = Connection::new(port, info, ResetAfterOperation::HardReset, ResetBeforeOperation::DefaultReset, 115_200);
    let mut flasher = Flasher::connect(conn, true, true, false, None, None).map_err(|e| anyhow!("connecting to the boot ROM: {e}"))?;
    let mut p = Progress { report: progress, base: image.len() as u64, last: Instant::now(), total: 1 };
    flasher.write_bin_to_flash(offset, image, &mut p).map_err(|e| anyhow!("writing: {e}"))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids() {
        assert_eq!(device_id("303a", "1001", "44:BD:8D:71:D0:78", "ttyACM0"), "303a:1001:44BD8D71D078");
        assert_eq!(device_id("1a86", "7523", "", "ttyUSB0"), "1a86:7523:ttyUSB0");
    }

    #[test]
    fn checks_flash_images() {
        let mut h = Sha256::new();
        h.update(b"image");
        let f = SerialFlash { dev: "x".into(), http_port: 1, path: "/x".into(), sha256: h.hex(), size: 5, offset: 0 };
        assert!(check(b"image", &f).is_ok());
        assert!(check(b"imag", &f).is_err());
        assert!(check(b"imagE", &f).is_err());
    }
}
