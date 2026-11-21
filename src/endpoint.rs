//! Server side of the Hearth endpoint protocol: accepts endpoint connections, answers
//! discovery broadcasts and time-sync requests, and exposes each endpoint as an output.

use std::io::{BufReader, BufWriter, Write};
use std::net::{TcpListener, TcpStream, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use crossbeam_channel::{bounded, RecvTimeoutError};

use crate::capture::{self, Backend, LoopRule, Source};
use crate::clock;
use crate::output::net::{EndpointConn, NetSink, Outgoing};
use crate::output::{Output, OutputKind, Sink};
use crate::proto::{self, Msg};
use crate::zone::ZoneManager;

pub fn start(zones: Arc<ZoneManager>, port: u16, server_name: String, http_port: u16, access_key: Option<Arc<str>>) -> Result<()> {
    let listener = TcpListener::bind(("0.0.0.0", port))?;
    tracing::info!("endpoint protocol on tcp/{port}, discovery on udp/{}", proto::DISCOVERY_PORT);

    let name = server_name.clone();
    std::thread::Builder::new().name("ep-discovery".into()).spawn(move || {
        if let Err(e) = discovery(port, &name, http_port) {
            tracing::warn!("endpoint discovery disabled: {e}");
        }
    })?;

    std::thread::Builder::new().name("ep-accept".into()).spawn(move || {
        for stream in listener.incoming() {
            let Ok(stream) = stream else { continue };
            let zones = zones.clone();
            let name = server_name.clone();
            let key = access_key.clone();
            let _ = std::thread::Builder::new().name("ep-conn".into()).spawn(move || {
                let peer = stream.peer_addr().map(|a| a.to_string()).unwrap_or_default();
                if let Err(e) = connection(stream, zones, &name, key.as_deref()) {
                    tracing::info!("endpoint {peer}: {e}");
                }
            });
        }
    })?;
    Ok(())
}

fn discovery(port: u16, name: &str, http_port: u16) -> Result<()> {
    let sock = UdpSocket::bind(("0.0.0.0", proto::DISCOVERY_PORT))?;
    let mut buf = [0u8; 256];
    loop {
        let (n, from) = sock.recv_from(&mut buf)?;
        if &buf[..n] == proto::DISCOVER_MSG {
            let reply = format!("HEARTH {} {port} {name}", proto::VERSION);
            let _ = sock.send_to(reply.as_bytes(), from);
        } else if &buf[..n] == proto::DISCOVER_MSG_V2 {
            // Clients that also want the web/API port (the Android app) ask with version 2.
            let reply = serde_json::json!({
                "hearth": proto::VERSION, "endpoint_port": port, "http_port": http_port, "name": name,
            });
            let _ = sock.send_to(reply.to_string().as_bytes(), from);
        }
    }
}

fn connection(stream: TcpStream, zones: Arc<ZoneManager>, server_name: &str, access_key: Option<&str>) -> Result<()> {
    stream.set_nodelay(true)?;
    stream.set_read_timeout(Some(Duration::from_secs(10)))?;
    let peer = stream.peer_addr()?;
    let mut reader = BufReader::new(stream.try_clone()?);
    let hello = match proto::read_msg(&mut reader)? {
        Msg::Hello(h) if h.protocol == proto::VERSION => h,
        Msg::Hello(h) => anyhow::bail!("unsupported protocol version {}", h.protocol),
        _ => anyhow::bail!("expected hello"),
    };
    if let Some(key) = access_key {
        if !hello.key.as_deref().is_some_and(|k| crate::auth::same(k, key)) {
            tracing::warn!("endpoint {} ({peer}) rejected: wrong or missing access key", hello.name);
            anyhow::bail!("wrong or missing access key");
        }
    }
    // Keepalives arrive at least every few seconds; 15 s of silence means the endpoint is gone.
    stream.set_read_timeout(Some(Duration::from_secs(15)))?;

    let (tx, rx) = bounded::<Outgoing>(1024);
    let conn = Arc::new(EndpointConn {
        id: hello.id.clone(),
        name: hello.name.clone(),
        max_rate: hello.max_rate,
        format: proto::SampleFormat::parse(hello.format.as_deref()),
        tx,
        alive: AtomicBool::new(true),
        status: parking_lot::Mutex::new(None),
    });

    // Writer thread: serializes queued messages; stamps time responses at send time.
    let wstream = stream.try_clone()?;
    let wconn = conn.clone();
    let writer = std::thread::Builder::new().name(format!("ep-w-{}", hello.id)).spawn(move || {
        let mut w = BufWriter::new(wstream);
        let ok = (|| -> std::io::Result<()> {
            loop {
                let item = match rx.recv_timeout(Duration::from_secs(5)) {
                    Ok(i) => i,
                    Err(RecvTimeoutError::Timeout) => Outgoing::Msg(Msg::Ping),
                    Err(RecvTimeoutError::Disconnected) => return Ok(()),
                };
                let msg = match item {
                    Outgoing::Msg(m) => m,
                    Outgoing::TimeResp { t1, t2 } => Msg::TimeResp { t1, t2, t3: clock::now_ns() },
                };
                proto::write_msg(&mut w, &msg)?;
                if rx.is_empty() {
                    w.flush()?;
                }
                if !wconn.alive.load(Ordering::Relaxed) {
                    return Ok(());
                }
            }
        })();
        if let Err(e) = ok {
            tracing::debug!("endpoint writer: {e}");
        }
        wconn.alive.store(false, Ordering::Relaxed);
    })?;

    conn.send(Msg::Welcome { server: server_name.to_string() })?;

    let output_id = format!("ep:{}", url_safe(&hello.id));
    let sink_conn = conn.clone();
    let output = Output::new(
        output_id.clone(),
        hello.name.clone(),
        OutputKind::Endpoint,
        Box::new(move || Ok(Box::new(NetSink::new(sink_conn.clone())) as Box<dyn Sink>)),
    );
    tracing::info!(
        "endpoint connected: {} ({}) from {peer}{}{}",
        hello.name,
        hello.id,
        if hello.capture { ", offers system audio" } else { "" },
        match (hello.playback, hello.capture) {
            (true, _) => "",
            (false, true) => ", capture only",
            (false, false) => ", time sync only",
        }
    );
    if hello.playback {
        zones.add_output(output);
    }
    let capture_id = format!("ep:{}", url_safe(&hello.id));
    let capture = hello.capture.then(|| {
        let src = Source::new(
            capture_id.clone(),
            format!("{} system audio", hello.name),
            hello.name.clone(),
            LoopRule::Output(output_id.clone()),
            Box::new(EndpointCapture { conn: conn.clone() }),
        );
        capture::register(src.clone());
        src
    });

    let result = (|| -> Result<()> {
        loop {
            if !conn.alive.load(Ordering::Relaxed) {
                return Ok(());
            }
            match proto::read_msg(&mut reader)? {
                Msg::TimeReq { t1 } => {
                    let t2 = clock::now_ns();
                    let _ = conn.tx.try_send(Outgoing::TimeResp { t1, t2 });
                }
                Msg::Ping => {}
                Msg::Status(st) => *conn.status.lock() = Some(st),
                Msg::CaptureData { samples } => {
                    if let Some(src) = &capture {
                        let f: Vec<f32> = samples.iter().map(|s| *s as f32 / 32768.0).collect();
                        src.publish(&f);
                    }
                }
                other => tracing::debug!("endpoint {}: unexpected {other:?}", hello.id),
            }
        }
    })();

    if capture.is_some() {
        capture::unregister(&capture_id);
    }
    conn.alive.store(false, Ordering::Relaxed);
    let _ = stream.shutdown(std::net::Shutdown::Both);
    zones.remove_output(&output_id);
    let _ = conn.tx.try_send(Outgoing::Msg(Msg::Ping)); // wake the writer so it notices
    let _ = writer.join();
    tracing::info!("endpoint disconnected: {}", hello.name);
    result
}

/// Asks the endpoint to start/stop sending its system audio.
struct EndpointCapture {
    conn: Arc<EndpointConn>,
}

impl Backend for EndpointCapture {
    fn start(&self, _src: Arc<Source>) -> Result<()> {
        self.conn
            .send(Msg::CaptureStart { rate: capture::RATE, channels: capture::CHANNELS })
            .map_err(|e| anyhow::anyhow!("endpoint {} unreachable: {e}", self.conn.name))
    }
    fn stop(&self) {
        let _ = self.conn.send(Msg::CaptureStop);
    }
}

/// Output ids appear in URL paths; keep them to a safe character set.
fn url_safe(id: &str) -> String {
    id.chars().map(|c| if c.is_ascii_alphanumeric() || "-_.:".contains(c) { c } else { '-' }).collect()
}
