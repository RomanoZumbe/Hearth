//! Client side of the endpoint protocol: finding the server and connecting to it. Used by
//! `hearth-bridge`.

use std::net::{SocketAddr, TcpStream, ToSocketAddrs, UdpSocket};
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};

use crate::proto;

/// Find a Hearth server on the local network by broadcast (three tries, a second each).
pub fn discover() -> Result<SocketAddr> {
    let sock = UdpSocket::bind(("0.0.0.0", 0))?;
    sock.set_broadcast(true)?;
    sock.set_read_timeout(Some(Duration::from_secs(1)))?;
    for _ in 0..3 {
        sock.send_to(proto::DISCOVER_MSG, ("255.255.255.255", proto::DISCOVERY_PORT))?;
        let mut buf = [0u8; 256];
        if let Ok((n, from)) = sock.recv_from(&mut buf) {
            if let Some((port, name)) = parse_reply(&buf[..n]) {
                tracing::info!("found server \"{name}\" at {}:{port}", from.ip());
                return Ok(SocketAddr::new(from.ip(), port));
            }
        }
    }
    bail!("no Hearth server answered on the local network")
}

/// `HEARTH <version> <tcp-port> <name>` → (port, name).
fn parse_reply(b: &[u8]) -> Option<(u16, String)> {
    let text = String::from_utf8_lossy(b);
    let mut parts = text.splitn(4, ' ');
    (parts.next()? == "HEARTH").then_some(())?;
    let _version = parts.next()?;
    let port = parts.next()?.parse().ok()?;
    Some((port, parts.next().unwrap_or("?").to_string()))
}

/// The server's endpoint address: `host[:port]` (default port 9331), or found by broadcast.
pub fn resolve(server: Option<&str>) -> Result<SocketAddr> {
    match server {
        None => discover(),
        Some(s) => {
            let with_port = if s.rsplit_once(':').is_some_and(|(_, p)| p.parse::<u16>().is_ok()) { s.to_string() } else { format!("{s}:{}", proto::DEFAULT_PORT) };
            with_port.to_socket_addrs()?.next().ok_or_else(|| anyhow!("cannot resolve {s}"))
        }
    }
}

/// Open a connection to the server's endpoint port.
pub fn connect(addr: SocketAddr) -> Result<TcpStream> {
    let stream = TcpStream::connect_timeout(&addr, Duration::from_secs(5)).with_context(|| format!("connect {addr}"))?;
    stream.set_nodelay(true)?;
    stream.set_read_timeout(Some(Duration::from_secs(15)))?;
    Ok(stream)
}

/// This machine's id (systemd's /etc/machine-id), so the server can tell a bridge on its own
/// machine.
pub fn machine_id() -> Option<String> {
    std::fs::read_to_string("/etc/machine-id").ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discovery_reply_and_addresses() {
        assert_eq!(parse_reply(b"HEARTH 1 9331 My Server"), Some((9331, "My Server".into())));
        assert_eq!(parse_reply(b"OTHER 1 9331 x"), None);
        assert_eq!(parse_reply(b"HEARTH 1 notaport x"), None);
        assert_eq!(resolve(Some("127.0.0.1")).unwrap().port(), proto::DEFAULT_PORT);
        assert_eq!(resolve(Some("127.0.0.1:19000")).unwrap().port(), 19000);
    }
}
