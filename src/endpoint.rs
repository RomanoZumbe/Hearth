//! Server side of the Hearth endpoint protocol: accepts endpoint connections, answers
//! discovery broadcasts and time-sync requests, and exposes each endpoint as an output.

use std::collections::HashMap;
use std::io::{BufReader, BufWriter, Write};
use std::net::{TcpListener, TcpStream, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use anyhow::Result;
use crossbeam_channel::{Receiver, RecvTimeoutError, bounded};

use crate::capture::{self, Backend, LoopRule, Source};
use crate::clock;
use crate::output::net::{EndpointConn, NetSink, Outgoing};
use crate::output::{Output, OutputKind, Sink};
use crate::proto::{self, Msg};
use crate::zone::ZoneManager;

/// Hello `kind` of the Hearth browser extension: a capture-only endpoint that sends a tab's sound.
pub const BROWSER_TAB: &str = "browser-tab";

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
    let _ = access_key; // see crate::auth::device_ok (the key, a device token, or the home network)
    if !crate::auth::device_ok(zones.settings(), hello.key.as_deref(), peer.ip()) {
        tracing::warn!("endpoint {} ({peer}) rejected: wrong or missing access key or device token", hello.name);
        anyhow::bail!("wrong or missing access key or device token");
    }
    // Keepalives arrive at least every few seconds; 15 s of silence means the endpoint is gone.
    stream.set_read_timeout(Some(Duration::from_secs(15)))?;

    let is_bridge = hello.kind.as_deref() == Some("bridge");
    // A bridge's sound card: the server decides its id, name and format.
    let mut hello = hello;
    let card = if !is_bridge && hello.parent.is_some() {
        let c = crate::bridge::admit_card(&hello)?;
        hello.id = format!("{}/{}", c.key, c.dev);
        hello.name = c.name.clone();
        hello.format = c.format.clone();
        hello.capture = false;
        hello.playback = true;
        hello.kind = None;
        Some(c)
    } else {
        None
    };

    let (conn, rx) = new_conn(&hello);

    // Writer thread: serializes queued messages; stamps time responses at send time.
    let wstream = stream.try_clone()?;
    let wconn = conn.clone();
    let writer = std::thread::Builder::new().name(format!("ep-w-{}", hello.id)).spawn(move || {
        let mut w = BufWriter::new(wstream);
        let ok = (|| -> std::io::Result<()> {
            while let Some(msg) = next_outgoing(&rx, &wconn) {
                proto::write_msg(&mut w, &msg)?;
                if rx.is_empty() {
                    w.flush()?;
                }
            }
            Ok(())
        })();
        if let Err(e) = ok {
            tracing::debug!("endpoint writer: {e}");
        }
        wconn.alive.store(false, Ordering::Relaxed);
        // Closed by the server (replaced, switched off): end the reader at once too.
        let _ = w.get_ref().shutdown(std::net::Shutdown::Both);
    })?;

    let next = || Ok(proto::read_msg(&mut reader)?);
    let result = if is_bridge {
        crate::bridge::serve(hello, conn.clone(), &zones, server_name, &peer.to_string(), next)
    } else {
        serve_with(hello, conn.clone(), &zones, server_name, &peer.to_string(), next, card.as_ref())
    };
    let _ = stream.shutdown(std::net::Shutdown::Both);
    let _ = conn.tx.try_send(Outgoing::Msg(Msg::Ping)); // wake the writer so it notices
    let _ = writer.join();
    result
}

/// Connection state for an endpoint and the queue its transport sends from.
pub fn new_conn(hello: &proto::Hello) -> (Arc<EndpointConn>, Receiver<Outgoing>) {
    let (tx, rx) = bounded::<Outgoing>(1024);
    let conn = Arc::new(EndpointConn {
        id: hello.id.clone(),
        name: hello.name.clone(),
        max_rate: hello.max_rate,
        format: parking_lot::Mutex::new(proto::SampleFormat::parse(hello.format.as_deref())),
        browser: hello.kind.as_deref() == Some("browser"),
        tx,
        alive: AtomicBool::new(true),
        status: parking_lot::Mutex::new(None),
    });
    (conn, rx)
}

/// The next message for a transport to send: queued messages (time responses stamped now),
/// a Ping after 5 s of nothing, `None` once the connection is closed.
pub fn next_outgoing(rx: &Receiver<Outgoing>, conn: &EndpointConn) -> Option<Msg> {
    if !conn.alive.load(Ordering::Relaxed) {
        return None;
    }
    let item = match rx.recv_timeout(Duration::from_secs(5)) {
        Ok(i) => i,
        Err(RecvTimeoutError::Timeout) => Outgoing::Msg(Msg::Ping),
        Err(RecvTimeoutError::Disconnected) => return None,
    };
    if !conn.alive.load(Ordering::Relaxed) {
        return None;
    }
    Some(match item {
        Outgoing::Msg(m) => m,
        Outgoing::TimeResp { t1, t2 } => Msg::TimeResp { t1, t2, t3: clock::now_ns() },
    })
}

/// Live connections by endpoint id: a reconnect with the same id replaces the old one.
fn live() -> &'static parking_lot::Mutex<HashMap<String, Arc<EndpointConn>>> {
    static L: OnceLock<parking_lot::Mutex<HashMap<String, Arc<EndpointConn>>>> = OnceLock::new();
    L.get_or_init(Default::default)
}

/// Run an endpoint after its Hello, whatever the transport: registers its output (and system
/// audio source), answers time requests and status, and cleans up when `next` fails (the
/// transport closed) or the connection was replaced.
pub fn serve(hello: proto::Hello, conn: Arc<EndpointConn>, zones: &ZoneManager, server_name: &str, peer: &str, next: impl FnMut() -> Result<Msg>) -> Result<()> {
    serve_with(hello, conn, zones, server_name, peer, next, None)
}

/// [`serve`], for a bridge's sound card when `card` is given (its output id comes from there).
fn serve_with(
    hello: proto::Hello,
    conn: Arc<EndpointConn>,
    zones: &ZoneManager,
    server_name: &str,
    peer: &str,
    mut next: impl FnMut() -> Result<Msg>,
    card: Option<&crate::bridge::Card>,
) -> Result<()> {
    if let Some(old) = live().lock().insert(hello.id.clone(), conn.clone()) {
        tracing::info!("endpoint {} reconnected; closing its old connection", hello.name);
        old.alive.store(false, Ordering::Relaxed);
        let _ = old.tx.try_send(Outgoing::Msg(Msg::Ping));
    }
    conn.send(Msg::Welcome { server: server_name.to_string() })?;

    let output_id = card.map(|c| c.output_id.clone()).unwrap_or_else(|| format!("ep:{}", url_safe(&hello.id)));
    let sink_conn = conn.clone();
    let kind = if conn.browser { OutputKind::Browser } else { OutputKind::Endpoint };
    // Browsers name themselves after browser and OS ("Firefox on Linux"); two of those would
    // look the same everywhere, so later ones get a number.
    let name = if conn.browser { unique_name(zones, &output_id, &hello.name) } else { hello.name.clone() };
    let output = Output::new(output_id.clone(), name, kind, Box::new(move || Ok(Box::new(NetSink::new(sink_conn.clone())) as Box<dyn Sink>)));
    if let Some(c) = card {
        c.setup_output(&output);
    }
    tracing::info!(
        "{} connected: {} ({}) from {peer}{}{}",
        if conn.browser { "browser endpoint" } else { "endpoint" },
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
        zones.add_output(output.clone());
    }
    if let Some(c) = card {
        crate::bridge::card_connected(c, &conn, &output);
    }
    let capture_id = output_id.clone();
    let capture = hello.capture.then(|| {
        let backend = Box::new(EndpointCapture { conn: conn.clone() });
        // The browser extension sends a tab: the input is the browser ("Firefox (Laptop)").
        let src = if hello.kind.as_deref() == Some(BROWSER_TAB) {
            Source::with_format(
                capture_id.clone(),
                hello.name.clone(),
                hello.name.clone(),
                capture::SourceKind::Browser,
                crate::audio::Format { rate: capture::RATE, channels: capture::CHANNELS },
                Some(16),
                LoopRule::None,
                backend,
            )
        } else {
            Source::new(capture_id.clone(), format!("{} system audio", hello.name), hello.name.clone(), LoopRule::Output(output_id.clone()), backend)
        };
        capture::register(src.clone());
        src
    });

    let result = (|| -> Result<()> {
        loop {
            let msg = next()?;
            if !conn.alive.load(Ordering::Relaxed) {
                return Ok(());
            }
            match msg {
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
                // what the phone plays (its media session), for its shared audio
                Msg::InputMeta(m) if capture.is_some() => crate::recognize::set(&capture_id, m),
                other => tracing::debug!("endpoint {}: unexpected {other:?}", hello.id),
            }
        }
    })();

    conn.alive.store(false, Ordering::Relaxed);
    let replaced = {
        let mut l = live().lock();
        let ours = l.get(&hello.id).is_some_and(|c| Arc::ptr_eq(c, &conn));
        if ours {
            l.remove(&hello.id);
        }
        !ours
    };
    if capture.is_some() && !replaced {
        capture::unregister(&capture_id);
        crate::recognize::set(&capture_id, hearth_core::proto::InputMeta::default()); // an empty report clears exactly this one
    }
    // A newer connection with the same id already registered its own output; leave it.
    zones.remove_output_if(&output);
    if let Some(c) = card {
        crate::bridge::card_gone(c, &conn);
    }
    tracing::info!("endpoint disconnected: {}{}", hello.name, if replaced { " (replaced)" } else { "" });
    result
}

/// Asks the endpoint to start/stop sending its system audio.
struct EndpointCapture {
    conn: Arc<EndpointConn>,
}

impl Backend for EndpointCapture {
    fn start(&self, _src: Arc<Source>) -> Result<()> {
        self.conn.send(Msg::CaptureStart { rate: capture::RATE, channels: capture::CHANNELS }).map_err(|e| anyhow::anyhow!("endpoint {} unreachable: {e}", self.conn.name))
    }
    fn stop(&self) {
        let _ = self.conn.send(Msg::CaptureStop);
    }
}

/// `name`, or `name 2`, `name 3`, … if another output already has it.
fn unique_name(zones: &ZoneManager, own_id: &str, name: &str) -> String {
    let taken: std::collections::HashSet<String> = zones.output_entries().into_iter().filter(|e| e.info.id != own_id).map(|e| e.info.name).collect();
    if !taken.contains(name) {
        return name.to_string();
    }
    (2..).map(|n| format!("{name} {n}")).find(|n| !taken.contains(n)).unwrap_or_else(|| name.to_string())
}

/// Output ids appear in URL paths; keep them to a safe character set.
pub fn url_safe(id: &str) -> String {
    id.chars().map(|c| if c.is_ascii_alphanumeric() || "-_.:".contains(c) { c } else { '-' }).collect()
}
