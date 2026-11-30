//! USB serial ports through the `serialport` crate (MPL-2.0, without libudev), the same on
//! Linux and Windows: listing with USB ids, opening raw 8N1, speed and DTR/RTS.

use std::io::{Read, Write};
use std::path::PathBuf;
use std::time::Duration;

use anyhow::{Context, Result, anyhow};
use parking_lot::Mutex;

use super::{SerialLink, SerialPortInfo, SerialPorts};

/// Lowercase 4-digit hex, or nothing.
pub fn hex4(s: &str) -> Option<String> {
    let s = s.trim().to_ascii_lowercase();
    (s.len() == 4 && s.bytes().all(|b| b.is_ascii_hexdigit())).then_some(s)
}

fn trim(s: Option<String>) -> String {
    s.map(|s| s.trim().chars().take(128).collect()).unwrap_or_default()
}

/// The system's USB serial ports.
pub struct UsbSerial {
    /// Only ports whose name starts so (Linux: `ttyACM`, `ttyUSB`); empty: all.
    pub prefixes: &'static [&'static str],
    /// Whether the system can list ports at all (Linux: `/sys/class/tty` is there).
    pub can_list: fn() -> bool,
}

impl SerialPorts for UsbSerial {
    fn available(&self) -> bool {
        (self.can_list)()
    }

    fn list(&self) -> Vec<SerialPortInfo> {
        if !(self.can_list)() {
            return Vec::new();
        }
        let ports = serialport::available_ports().unwrap_or_default();
        let mut out: Vec<SerialPortInfo> = ports
            .into_iter()
            .filter_map(|p| {
                let serialport::SerialPortType::UsbPort(u) = p.port_type else { return None };
                let path = PathBuf::from(&p.port_name);
                let port = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| p.port_name.clone());
                if !self.prefixes.is_empty() && !self.prefixes.iter().any(|x| port.starts_with(x)) {
                    return None;
                }
                Some(SerialPortInfo {
                    vid: format!("{:04x}", u.vid),
                    pid: format!("{:04x}", u.pid),
                    serial: trim(u.serial_number),
                    manufacturer: trim(u.manufacturer),
                    product: trim(u.product),
                    port,
                    path,
                    lines_log: None,
                    flash_out: None,
                })
            })
            .collect();
        out.sort_by(|a, b| a.port.cmp(&b.port));
        out.dedup_by(|a, b| a.port == b.port);
        out
    }

    fn open(&self, p: &SerialPortInfo, baud: u32) -> Result<Box<dyn SerialLink>> {
        open(p, baud)
    }
}

/// The speeds offered (the common ones; others are refused the same way on every system).
pub const SPEEDS: [u32; 17] = [1200, 2400, 4800, 9600, 19200, 38400, 57600, 115200, 230400, 460800, 500000, 576000, 921600, 1000000, 1500000, 2000000, 3000000];

fn check_speed(baud: u32) -> Result<()> {
    anyhow::ensure!(SPEEDS.contains(&baud), "unsupported speed {baud}");
    Ok(())
}

/// Open a port raw 8N1 (fake ports too: a pty).
pub fn open(p: &SerialPortInfo, baud: u32) -> Result<Box<dyn SerialLink>> {
    check_speed(baud)?;
    let port = serialport::new(p.path.to_string_lossy(), baud)
        .data_bits(serialport::DataBits::Eight)
        .parity(serialport::Parity::None)
        .stop_bits(serialport::StopBits::One)
        .flow_control(serialport::FlowControl::None)
        .timeout(Duration::from_millis(100))
        .open()
        .with_context(|| format!("opening {}", p.path.display()))?;
    Ok(Box::new(Port { port: Mutex::new(port), lines_log: p.lines_log.clone() }))
}

struct Port {
    port: Mutex<Box<dyn serialport::SerialPort>>,
    lines_log: Option<PathBuf>,
}

/// Reads that time out are "nothing yet" (so the reader notices a close).
struct Reader(Box<dyn serialport::SerialPort>);

impl Read for Reader {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        match self.0.read(buf) {
            Err(e) if e.kind() == std::io::ErrorKind::TimedOut => Ok(0),
            r => r,
        }
    }
}

struct Writer(Box<dyn serialport::SerialPort>);

impl Write for Writer {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.write(buf)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.0.flush()
    }
}

impl SerialLink for Port {
    fn reader(&self) -> Result<Box<dyn Read + Send>> {
        Ok(Box::new(Reader(self.port.lock().try_clone()?)))
    }

    fn writer(&self) -> Result<Box<dyn Write + Send>> {
        let mut w = self.port.lock().try_clone()?;
        w.set_timeout(Duration::from_secs(5))?;
        Ok(Box::new(Writer(w)))
    }

    fn set_baud(&self, baud: u32) -> Result<()> {
        check_speed(baud)?;
        self.port.lock().set_baud_rate(baud).map_err(|e| anyhow!("unsupported speed {baud}: {e}"))
    }

    fn set_lines(&self, dtr: Option<bool>, rts: Option<bool>) -> Result<()> {
        if let Some(log) = &self.lines_log {
            // a test's fake device: a pty has no modem lines, so say what was asked
            let line = format!("dtr={} rts={}\n", dtr.map_or("-", |v| if v { "1" } else { "0" }), rts.map_or("-", |v| if v { "1" } else { "0" }));
            std::fs::OpenOptions::new().create(true).append(true).open(log).and_then(|mut f| f.write_all(line.as_bytes()))?;
            return Ok(());
        }
        let mut p = self.port.lock();
        if let Some(v) = dtr {
            p.write_data_terminal_ready(v)?;
        }
        if let Some(v) = rts {
            p.write_request_to_send(v)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_ids() {
        assert_eq!(hex4(" 303A\n").as_deref(), Some("303a"));
        assert_eq!(hex4("30"), None);
        assert_eq!(hex4("zzzz"), None);
        assert!(check_speed(115_200).is_ok() && check_speed(921_600).is_ok() && check_speed(12_345).is_err());
    }
}
