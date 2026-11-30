//! Fake USB serial devices from `HEARTH_SERIAL_DEVICES=<file.json>` (read again on every look,
//! so a test can plug and unplug them): `[{"port": "/dev/pts/7", "vid": "303a", "pid": "1001",
//! "serial", "product", "manufacturer", "lines_log", "flash_out"}]`. A port is a pty;
//! `lines_log` gets DTR/RTS changes (a pty has no modem lines), `flash_out` a flash image.

use std::path::PathBuf;

use anyhow::Result;

use crate::platform::serial::hex4;
use crate::platform::{SerialLink, SerialPortInfo, SerialPorts};

pub struct FakeSerial(pub PathBuf);

#[derive(serde::Deserialize)]
struct FakeDevice {
    port: PathBuf,
    vid: String,
    pid: String,
    #[serde(default)]
    serial: String,
    #[serde(default)]
    product: String,
    #[serde(default)]
    manufacturer: String,
    lines_log: Option<PathBuf>,
    flash_out: Option<PathBuf>,
}

impl SerialPorts for FakeSerial {
    fn available(&self) -> bool {
        true
    }

    fn list(&self) -> Vec<SerialPortInfo> {
        let list: Vec<FakeDevice> = std::fs::read(&self.0).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        list.into_iter()
            .filter_map(|d| {
                let (vid, pid) = (hex4(&d.vid)?, hex4(&d.pid)?);
                let port = d.port.file_name()?.to_string_lossy().into_owned();
                Some(SerialPortInfo { vid, pid, serial: d.serial, manufacturer: d.manufacturer, product: d.product, port, path: d.port, lines_log: d.lines_log, flash_out: d.flash_out })
            })
            .collect()
    }

    fn open(&self, p: &SerialPortInfo, baud: u32) -> Result<Box<dyn SerialLink>> {
        crate::platform::serial::open(p, baud)
    }
}
