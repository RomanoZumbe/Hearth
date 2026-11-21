//! Google Cast outputs (Chromecast, Nest speakers, Cast-enabled TVs and receivers).
//!
//! Hearth speaks the Cast v2 control protocol itself: a TLS connection to the device (port
//! 8009; devices use self-signed certificates, so none is verified), length-prefixed protobuf
//! `CastMessage` frames carrying JSON. It starts Google's Default Media Receiver and tells it
//! to play a live WAV stream from Hearth's HTTP server, like the UPnP outputs. Cast devices
//! buffer on their own, so they aren't sample-synced with Hearth's outputs (see calibration).

use std::collections::{HashMap, HashSet};
use std::io::{ErrorKind, Read, Write};
use std::net::{IpAddr, SocketAddr, TcpStream, ToSocketAddrs};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Context, Result};
use crossbeam_channel::{Receiver, Sender};
use serde_json::{json, Value};

use crate::audio::Format;
use crate::clock::{self, RefClock};
use crate::dsp::{map_channels, to_s16le, Linear};
use crate::output::{Output, OutputKind, Sink};
use crate::stream::{Session, StreamHub};
use crate::zone::ZoneManager;

const DEFAULT_PORT: u16 = 8009;
const MEDIA_RECEIVER: &str = "CC1AD845";
const NS_CONN: &str = "urn:x-cast:com.google.cast.tp.connection";
const NS_HEARTBEAT: &str = "urn:x-cast:com.google.cast.tp.heartbeat";
const NS_RECEIVER: &str = "urn:x-cast:com.google.cast.receiver";
const NS_MEDIA: &str = "urn:x-cast:com.google.cast.media";
const SENDER: &str = "sender-hearth";
const MAX_RATE: u32 = 48_000;
const OUT_CHANNELS: u16 = 2;
const DEVICE_LATENCY_NS: i64 = 2_500_000_000;

// ---------- wire format ----------

/// A Cast v2 message (protobuf `CastMessage`, string payloads only).
#[derive(Debug, Clone, PartialEq)]
pub struct Message {
    pub source: String,
    pub destination: String,
    pub namespace: String,
    pub payload: String,
}

fn put_varint(out: &mut Vec<u8>, mut v: u64) {
    while v >= 0x80 {
        out.push((v as u8) | 0x80);
        v >>= 7;
    }
    out.push(v as u8);
}

fn put_str(out: &mut Vec<u8>, field: u8, s: &str) {
    out.push(field << 3 | 2);
    put_varint(out, s.len() as u64);
    out.extend_from_slice(s.as_bytes());
}

impl Message {
    pub fn encode(&self) -> Vec<u8> {
        let mut body = vec![1 << 3, 0]; // protocol_version = CASTV2_1_0
        put_str(&mut body, 2, &self.source);
        put_str(&mut body, 3, &self.destination);
        put_str(&mut body, 4, &self.namespace);
        body.extend([5 << 3, 0]); // payload_type = STRING
        put_str(&mut body, 6, &self.payload);
        let mut frame = (body.len() as u32).to_be_bytes().to_vec();
        frame.extend(body);
        frame
    }

    /// Decode one frame body (without the length prefix).
    pub fn decode(mut b: &[u8]) -> Result<Self> {
        fn varint(b: &mut &[u8]) -> Result<u64> {
            let mut v = 0u64;
            for shift in (0..64).step_by(7) {
                let (&byte, rest) = b.split_first().ok_or_else(|| anyhow!("truncated varint"))?;
                *b = rest;
                v |= ((byte & 0x7f) as u64) << shift;
                if byte & 0x80 == 0 {
                    return Ok(v);
                }
            }
            bail!("varint too long")
        }
        let mut m = Message { source: String::new(), destination: String::new(), namespace: String::new(), payload: String::new() };
        while !b.is_empty() {
            let key = varint(&mut b)?;
            match key & 7 {
                0 => {
                    varint(&mut b)?;
                }
                2 => {
                    let len = varint(&mut b)? as usize;
                    if len > b.len() {
                        bail!("truncated field");
                    }
                    let (v, rest) = b.split_at(len);
                    b = rest;
                    let s = || String::from_utf8_lossy(v).into_owned();
                    match key >> 3 {
                        2 => m.source = s(),
                        3 => m.destination = s(),
                        4 => m.namespace = s(),
                        6 => m.payload = s(),
                        _ => {}
                    }
                }
                w => bail!("unsupported wire type {w}"),
            }
        }
        Ok(m)
    }
}

// ---------- connection ----------

#[derive(Debug)]
struct AnyCert(Arc<rustls::crypto::CryptoProvider>);

impl rustls::client::danger::ServerCertVerifier for AnyCert {
    fn verify_server_cert(
        &self,
        _: &rustls::pki_types::CertificateDer<'_>,
        _: &[rustls::pki_types::CertificateDer<'_>],
        _: &rustls::pki_types::ServerName<'_>,
        _: &[u8],
        _: rustls::pki_types::UnixTime,
    ) -> Result<rustls::client::danger::ServerCertVerified, rustls::Error> {
        Ok(rustls::client::danger::ServerCertVerified::assertion())
    }
    fn verify_tls12_signature(
        &self,
        msg: &[u8],
        cert: &rustls::pki_types::CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(msg, cert, dss, &self.0.signature_verification_algorithms)
    }
    fn verify_tls13_signature(
        &self,
        msg: &[u8],
        cert: &rustls::pki_types::CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> Result<rustls::client::danger::HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(msg, cert, dss, &self.0.signature_verification_algorithms)
    }
    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        self.0.signature_verification_algorithms.supported_schemes()
    }
}

fn tls_config() -> Arc<rustls::ClientConfig> {
    static CFG: std::sync::OnceLock<Arc<rustls::ClientConfig>> = std::sync::OnceLock::new();
    CFG.get_or_init(|| {
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let cfg = rustls::ClientConfig::builder_with_provider(provider.clone())
            .with_safe_default_protocol_versions()
            .expect("TLS versions")
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(AnyCert(provider)))
            .with_no_client_auth();
        Arc::new(cfg)
    })
    .clone()
}

pub struct Conn {
    tls: rustls::StreamOwned<rustls::ClientConnection, TcpStream>,
    buf: Vec<u8>,
    request_id: u64,
}

impl Conn {
    pub fn open(addr: SocketAddr) -> Result<Self> {
        let tcp = TcpStream::connect_timeout(&addr, Duration::from_secs(4)).with_context(|| format!("connecting to {addr}"))?;
        tcp.set_nodelay(true).ok();
        tcp.set_read_timeout(Some(Duration::from_millis(250)))?;
        tcp.set_write_timeout(Some(Duration::from_secs(4)))?;
        let name = rustls::pki_types::ServerName::IpAddress(addr.ip().into());
        let conn = rustls::ClientConnection::new(tls_config(), name)?;
        let mut c = Conn { tls: rustls::StreamOwned::new(conn, tcp), buf: Vec::new(), request_id: 0 };
        c.send("receiver-0", NS_CONN, json!({"type": "CONNECT"}))?;
        Ok(c)
    }

    pub fn send(&mut self, dest: &str, ns: &str, payload: Value) -> Result<()> {
        let m = Message { source: SENDER.into(), destination: dest.into(), namespace: ns.into(), payload: payload.to_string() };
        self.tls.write_all(&m.encode())?;
        self.tls.flush()?;
        Ok(())
    }

    /// Send a request with a fresh requestId; returns the id.
    pub fn request(&mut self, dest: &str, ns: &str, mut payload: Value) -> Result<u64> {
        self.request_id += 1;
        payload["requestId"] = json!(self.request_id);
        self.send(dest, ns, payload)?;
        Ok(self.request_id)
    }

    /// The next message, or `None` after the read timeout. Answers heartbeats itself.
    pub fn poll(&mut self) -> Result<Option<(String, Value)>> {
        loop {
            if self.buf.len() >= 4 {
                let len = u32::from_be_bytes(self.buf[..4].try_into().unwrap()) as usize;
                if len > 1 << 20 {
                    bail!("oversized Cast frame");
                }
                if self.buf.len() >= 4 + len {
                    let m = Message::decode(&self.buf[4..4 + len])?;
                    self.buf.drain(..4 + len);
                    let v: Value = serde_json::from_str(&m.payload).unwrap_or(Value::Null);
                    if m.namespace == NS_HEARTBEAT && v["type"] == "PING" {
                        self.send(&m.source, NS_HEARTBEAT, json!({"type": "PONG"}))?;
                        continue;
                    }
                    if m.namespace == NS_CONN && v["type"] == "CLOSE" && m.source == "receiver-0" {
                        bail!("device closed the connection");
                    }
                    return Ok(Some((m.namespace, v)));
                }
            }
            let mut chunk = [0u8; 4096];
            match self.tls.read(&mut chunk) {
                Ok(0) => bail!("connection closed"),
                Ok(n) => self.buf.extend_from_slice(&chunk[..n]),
                Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => return Ok(None),
                Err(e) => return Err(e.into()),
            }
        }
    }

    /// Wait for a message matching `pred` (other messages are passed to `other`).
    fn wait_for(&mut self, timeout: Duration, mut pred: impl FnMut(&str, &Value) -> bool, other: &mut dyn FnMut(&str, &Value)) -> Result<Value> {
        let end = Instant::now() + timeout;
        while Instant::now() < end {
            if let Some((ns, v)) = self.poll()? {
                if pred(&ns, &v) {
                    return Ok(v);
                }
                other(&ns, &v);
            }
        }
        bail!("no answer from the Cast device")
    }
}

/// Device volume (0–100) and mute from a RECEIVER_STATUS.
fn volume_of(status: &Value) -> Option<(u32, bool)> {
    let v = &status["status"]["volume"];
    Some(((v["level"].as_f64()? * 100.0).round() as u32, v["muted"].as_bool().unwrap_or(false)))
}

/// Volume of a device, read once at discovery.
fn read_volume(addr: SocketAddr) -> Result<(u32, bool)> {
    let mut c = Conn::open(addr)?;
    let id = c.request("receiver-0", NS_RECEIVER, json!({"type": "GET_STATUS"}))?;
    let st = c.wait_for(Duration::from_secs(4), |ns, v| ns == NS_RECEIVER && v["requestId"] == id, &mut |_, _| {})?;
    volume_of(&st).ok_or_else(|| anyhow!("no volume in status"))
}

// ---------- controller ----------

#[derive(Debug)]
pub enum Ctl {
    Play { url: String, title: String },
    Stop,
    Volume { volume: u32, muted: bool },
}

pub struct Controller {
    pub name: String,
    pub addr: SocketAddr,
    pub base_url: String,
    pub hub: Arc<StreamHub>,
    tx: Sender<Ctl>,
}

impl Controller {
    pub fn send(&self, c: Ctl) {
        let _ = self.tx.send(c);
    }

    fn spawn(name: String, addr: SocketAddr, base_url: String, hub: Arc<StreamHub>) -> Arc<Self> {
        let (tx, rx) = crossbeam_channel::unbounded();
        let thread_name = name.clone();
        std::thread::Builder::new()
            .name(format!("cast-{thread_name}"))
            .spawn(move || Worker { name: thread_name, addr, conn: None, app: None, media: None, idle_since: None }.run(rx))
            .expect("spawn cast controller");
        Arc::new(Self { name, addr, base_url, hub, tx })
    }
}

struct Worker {
    name: String,
    addr: SocketAddr,
    conn: Option<Conn>,
    /// (transportId, sessionId) of the running media receiver.
    app: Option<(String, String)>,
    media: Option<i64>,
    idle_since: Option<Instant>,
}

impl Worker {
    fn run(mut self, rx: Receiver<Ctl>) {
        let mut last_ping = Instant::now();
        loop {
            let first = if self.conn.is_some() {
                match rx.try_recv() {
                    Ok(c) => Some(c),
                    Err(crossbeam_channel::TryRecvError::Empty) => None,
                    Err(crossbeam_channel::TryRecvError::Disconnected) => return,
                }
            } else {
                match rx.recv() {
                    Ok(c) => Some(c),
                    Err(_) => return,
                }
            };
            let Some(first) = first else {
                // Connected and nothing to do: keep the connection alive (poll waits ≤250 ms).
                if let Err(e) = self.idle(&mut last_ping) {
                    tracing::debug!("cast {}: {e:#}", self.name);
                    self.reset();
                }
                continue;
            };
            let mut cmds = vec![first];
            cmds.extend(rx.try_iter());
            for c in cmds {
                if let Err(e) = self.handle(&c) {
                    tracing::warn!("cast {}: {e:#}", self.name);
                    self.reset();
                    // One retry on a fresh connection (the device may have dropped an idle one).
                    if matches!(c, Ctl::Play { .. }) {
                        if let Err(e) = self.handle(&c) {
                            tracing::warn!("cast {}: retry failed: {e:#}", self.name);
                            self.reset();
                        }
                    }
                }
            }
        }
    }

    fn reset(&mut self) {
        self.conn = None;
        self.app = None;
        self.media = None;
    }

    fn conn(&mut self) -> Result<&mut Conn> {
        if self.conn.is_none() {
            self.conn = Some(Conn::open(self.addr)?);
        }
        Ok(self.conn.as_mut().unwrap())
    }

    fn idle(&mut self, last_ping: &mut Instant) -> Result<()> {
        if last_ping.elapsed() > Duration::from_secs(5) {
            self.conn()?.send("receiver-0", NS_HEARTBEAT, json!({"type": "PING"}))?;
            *last_ping = Instant::now();
        }
        if let Some((ns, v)) = self.conn()?.poll()? {
            self.observe(&ns, &v);
        }
        // Drop the connection a while after playback ended; the device stays free for others.
        if self.app.is_none() && self.idle_since.is_some_and(|t| t.elapsed() > Duration::from_secs(60)) {
            self.conn = None;
            self.idle_since = None;
        }
        Ok(())
    }

    /// Track state changes reported by the device (another sender took over, app closed).
    fn observe(&mut self, ns: &str, v: &Value) {
        if ns == NS_RECEIVER && v["type"] == "RECEIVER_STATUS" {
            let running = v["status"]["applications"].as_array().and_then(|apps| apps.iter().find(|a| a["appId"] == MEDIA_RECEIVER)).is_some();
            if !running && self.app.is_some() {
                tracing::info!("cast {}: media receiver closed on the device", self.name);
                self.app = None;
                self.media = None;
            }
        }
    }

    fn handle(&mut self, c: &Ctl) -> Result<()> {
        match c {
            Ctl::Play { url, title } => self.play(url, title),
            Ctl::Stop => {
                if let (Some((transport, session)), Some(media)) = (self.app.clone(), self.media.take()) {
                    let conn = self.conn()?;
                    conn.request(&transport, NS_MEDIA, json!({"type": "STOP", "mediaSessionId": media, "sessionId": session}))?;
                }
                self.idle_since = Some(Instant::now());
                Ok(())
            }
            Ctl::Volume { volume, muted } => {
                let conn = self.conn()?;
                conn.request("receiver-0", NS_RECEIVER, json!({"type": "SET_VOLUME", "volume": {"level": (*volume).min(100) as f64 / 100.0}}))?;
                conn.request("receiver-0", NS_RECEIVER, json!({"type": "SET_VOLUME", "volume": {"muted": muted}}))?;
                self.idle_since.get_or_insert(Instant::now());
                Ok(())
            }
        }
    }

    fn launch(&mut self) -> Result<(String, String)> {
        if let Some(app) = self.app.clone() {
            return Ok(app);
        }
        let conn = self.conn()?;
        let id = conn.request("receiver-0", NS_RECEIVER, json!({"type": "LAUNCH", "appId": MEDIA_RECEIVER}))?;
        // The answer to LAUNCH is a RECEIVER_STATUS (with our requestId) once the app runs.
        let end = Instant::now() + Duration::from_secs(15);
        let app = loop {
            if Instant::now() > end {
                bail!("the media receiver didn't start");
            }
            let Some((ns, v)) = conn.poll()? else { continue };
            if ns == NS_RECEIVER && v["type"] == "LAUNCH_ERROR" {
                bail!("launch failed: {}", v["reason"]);
            }
            if ns == NS_RECEIVER && v["type"] == "RECEIVER_STATUS" && (v["requestId"] == id || v["requestId"] == 0) {
                if let Some(a) = v["status"]["applications"].as_array().and_then(|apps| apps.iter().find(|a| a["appId"] == MEDIA_RECEIVER)) {
                    let t = a["transportId"].as_str().unwrap_or_default().to_string();
                    let s = a["sessionId"].as_str().unwrap_or_default().to_string();
                    if !t.is_empty() {
                        break (t, s);
                    }
                }
            }
        };
        conn.send(&app.0, NS_CONN, json!({"type": "CONNECT"}))?;
        self.app = Some(app.clone());
        Ok(app)
    }

    fn play(&mut self, url: &str, title: &str) -> Result<()> {
        let (transport, session) = self.launch()?;
        let conn = self.conn()?;
        let id = conn.request(
            &transport,
            NS_MEDIA,
            json!({
                "type": "LOAD",
                "sessionId": session,
                "autoplay": true,
                "media": {
                    "contentId": url,
                    "contentType": "audio/wav",
                    "streamType": "LIVE",
                    "metadata": {"metadataType": 3, "title": title, "artist": "Hearth"}
                }
            }),
        )?;
        let st = conn.wait_for(
            Duration::from_secs(15),
            |ns, v| ns == NS_MEDIA && v["requestId"] == id && v["type"] != "MEDIA_STATUS" || ns == NS_MEDIA && v["requestId"] == id && v["status"].as_array().is_some_and(|s| !s.is_empty()),
            &mut |_, _| {},
        )?;
        match st["type"].as_str() {
            Some("MEDIA_STATUS") => {
                self.media = st["status"][0]["mediaSessionId"].as_i64();
                self.idle_since = None;
                tracing::info!("cast {}: playing {url}", self.name);
                Ok(())
            }
            other => bail!("LOAD failed: {} {}", other.unwrap_or("?"), st.get("reason").cloned().unwrap_or_default()),
        }
    }
}

// ---------- sink ----------

fn controller(o: &Output) -> Option<Arc<Controller>> {
    o.device.clone()?.downcast::<Controller>().ok()
}

pub fn is_cast(o: &Output) -> bool {
    controller(o).is_some()
}

pub struct CastSink {
    ctl: Arc<Controller>,
    clock: RefClock,
    src: Option<Format>,
    session: Option<Arc<Session>>,
    out_rate: u32,
    resampler: Option<Linear>,
    mapped: Vec<f32>,
    resampled: Vec<f32>,
    bytes: Vec<u8>,
    end_at: i64,
    /// Stream restarts by the device in earlier sessions of this sink.
    restarts_done: u64,
}

impl CastSink {
    fn new(ctl: Arc<Controller>) -> Self {
        Self { ctl, clock: clock::local(), src: None, session: None, out_rate: 0, resampler: None, mapped: Vec::new(), resampled: Vec::new(), bytes: Vec::new(), end_at: 0, restarts_done: 0 }
    }

    fn end_session(&mut self) {
        if let Some(s) = self.session.take() {
            self.restarts_done += s.restarts.load(std::sync::atomic::Ordering::Relaxed);
            self.ctl.hub.remove(&s.id);
        }
    }
}

impl Sink for CastSink {
    fn configure(&mut self, fmt: Format) -> Result<()> {
        if self.src != Some(fmt) {
            self.drain();
            self.src = Some(fmt);
        }
        Ok(())
    }

    fn write(&mut self, play_at: i64, samples: &[f32]) -> Result<()> {
        let src = self.src.expect("configured");
        if self.session.is_none() {
            self.out_rate = src.rate.min(MAX_RATE);
            self.resampler = (self.out_rate != src.rate).then(|| Linear::new(src.rate, self.out_rate, OUT_CHANNELS as usize));
            let session = self.ctl.hub.create(self.out_rate, OUT_CHANNELS, 16);
            self.ctl.send(Ctl::Play { url: format!("{}/stream/{}.wav", self.ctl.base_url, session.id), title: "Hearth".into() });
            self.session = Some(session);
        }
        let mut data = samples;
        if src.channels != OUT_CHANNELS {
            map_channels(data, src.channels as usize, OUT_CHANNELS as usize, &mut self.mapped);
            data = &self.mapped;
        }
        if let Some(rs) = &mut self.resampler {
            self.resampled.clear();
            rs.process(data, OUT_CHANNELS as usize, &mut self.resampled);
            data = &self.resampled;
        }
        self.bytes.clear();
        to_s16le(data, &mut self.bytes);
        if let Some(s) = &self.session {
            s.push(&self.bytes);
        }
        self.end_at = play_at + clock::frames_to_ns((samples.len() / src.channels as usize) as u64, src.rate);
        Ok(())
    }

    fn flush(&mut self) {
        if self.session.is_some() {
            self.end_session();
            self.ctl.send(Ctl::Stop);
        }
        self.end_at = 0;
    }

    fn drain(&mut self) {
        if self.session.is_some() {
            self.end_session();
            if self.end_at != 0 {
                clock::sleep_until(&self.clock, self.end_at + DEVICE_LATENCY_NS);
            }
        }
        self.end_at = 0;
    }

    fn bit_perfect(&self) -> bool {
        self.resampler.is_none() && self.src.is_some_and(|s| s.channels == OUT_CHANNELS)
    }

    fn signal_steps(&self) -> Vec<crate::signalpath::Step> {
        use crate::signalpath::{channels_step, resample_step, Step};
        let mut v = Vec::new();
        if let Some(src) = self.src {
            if src.channels != OUT_CHANNELS {
                v.push(channels_step(src.channels, OUT_CHANNELS));
            }
            if self.resampler.is_some() {
                v.push(resample_step(src.rate, self.out_rate));
            }
        }
        v.push(Step::new("transport", None, "Google Cast stream · WAV 16-bit").detail("the device buffers the stream and plays it on its own clock"));
        v
    }

    fn output_bits(&self) -> Option<u16> {
        Some(16)
    }

    fn stats(&self) -> crate::output::SinkStats {
        let current = self.session.as_ref().map_or(0, |s| s.restarts.load(std::sync::atomic::Ordering::Relaxed));
        crate::output::SinkStats { interruptions: self.restarts_done + current, ..Default::default() }
    }
}

impl Drop for CastSink {
    fn drop(&mut self) {
        self.flush();
    }
}

// ---------- discovery ----------

/// Stable output id from the device's Cast id (or address for configured devices).
fn output_id_for(id: &str) -> String {
    format!("cast-{}", id.chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>().to_lowercase())
}

fn register(zones: &Arc<ZoneManager>, hub: &Arc<StreamHub>, http_port: u16, id: &str, name: &str, model: Option<String>, addr: SocketAddr) -> Result<()> {
    let (volume, _muted) = read_volume(addr).context("reading status")?;
    let host = crate::upnp::local_ip_for(addr.ip()).ok_or_else(|| anyhow!("no route to {}", addr.ip()))?;
    let base_url = match host {
        IpAddr::V4(v4) => format!("http://{v4}:{http_port}"),
        IpAddr::V6(v6) => format!("http://[{v6}]:{http_port}"),
    };
    let ctl = Controller::spawn(name.to_string(), addr, base_url, hub.clone());
    let (vol_ctl, sink_ctl) = (ctl.clone(), ctl.clone());
    tracing::info!("Cast device found: {name} ({}) at {addr}", model.as_deref().unwrap_or("?"));
    zones.add_output(Output::new_device(
        output_id_for(id),
        name.to_string(),
        OutputKind::Cast,
        model,
        volume,
        Box::new(move |volume, muted| vol_ctl.send(Ctl::Volume { volume, muted })),
        Box::new(move || Ok(Box::new(CastSink::new(sink_ctl.clone())) as Box<dyn Sink>)),
        Some(ctl as Arc<dyn std::any::Any + Send + Sync>),
    ));
    Ok(())
}

fn parse_addr(s: &str) -> Option<SocketAddr> {
    let with_port = if s.rsplit_once(':').is_some_and(|(h, p)| !h.ends_with(':') && p.parse::<u16>().is_ok() && !h.contains(':')) || s.starts_with('[') {
        s.to_string()
    } else {
        format!("{s}:{DEFAULT_PORT}")
    };
    with_port.to_socket_addrs().ok()?.next()
}

/// Find Cast devices via mDNS (when `discover`) plus the configured `devices` ("host[:port]").
pub fn start(zones: Arc<ZoneManager>, hub: Arc<StreamHub>, http_port: u16, devices: Vec<String>, discover: bool) {
    let events = if discover {
        match mdns_sd::ServiceDaemon::new().and_then(|d| Ok((d.clone(), d.browse("_googlecast._tcp.local.")?))) {
            Ok(x) => Some(x),
            Err(e) => {
                tracing::warn!("mDNS unavailable, Cast devices must be listed in cast_devices: {e}");
                None
            }
        }
    } else {
        None
    };
    std::thread::Builder::new()
        .name("cast-discovery".into())
        .spawn(move || {
            let _daemon = events.as_ref().map(|(d, _)| d.clone());
            let mut known: HashSet<String> = HashSet::new();
            let mut failures: HashMap<String, (u32, Instant)> = HashMap::new();
            let mut try_register = |id: &str, name: &str, model: Option<String>, addr: SocketAddr, known: &mut HashSet<String>| {
                if known.contains(id) || failures.get(id).is_some_and(|(_, retry)| Instant::now() < *retry) {
                    return;
                }
                match register(&zones, &hub, http_port, id, name, model, addr) {
                    Ok(()) => {
                        known.insert(id.to_string());
                        failures.remove(id);
                    }
                    Err(e) => {
                        let n = failures.get(id).map_or(0, |(n, _)| *n) + 1;
                        tracing::debug!("Cast device {name} at {addr}: {e:#}");
                        failures.insert(id.to_string(), (n, Instant::now() + Duration::from_secs(30 * n.min(10) as u64)));
                    }
                }
            };
            loop {
                for d in &devices {
                    match parse_addr(d) {
                        Some(addr) => try_register(&addr.to_string(), d, Some("Google Cast".into()), addr, &mut known),
                        None => tracing::warn!("cast_devices: can't resolve {d:?}"),
                    }
                }
                let Some((_, rx)) = &events else {
                    std::thread::sleep(Duration::from_secs(30));
                    continue;
                };
                let end = Instant::now() + Duration::from_secs(30);
                while let Ok(ev) = rx.recv_timeout(end.saturating_duration_since(Instant::now())) {
                    if let mdns_sd::ServiceEvent::ServiceResolved(info) = ev {
                        let id = info.get_property_val_str("id").unwrap_or(info.get_fullname()).to_string();
                        let name = info.get_property_val_str("fn").unwrap_or("Cast device").to_string();
                        let model = info.get_property_val_str("md").map(str::to_string);
                        let mut ips: Vec<IpAddr> = info.get_addresses().iter().map(|a| a.to_ip_addr()).collect();
                        ips.sort_by_key(|ip| !ip.is_ipv4());
                        if let Some(ip) = ips.first() {
                            try_register(&id, &name, model, SocketAddr::new(*ip, info.get_port()), &mut known);
                        }
                    }
                    if Instant::now() >= end {
                        break;
                    }
                }
            }
        })
        .expect("spawn cast discovery");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn message_roundtrip() {
        let m = Message { source: "sender-0".into(), destination: "receiver-0".into(), namespace: NS_RECEIVER.into(), payload: r#"{"type":"GET_STATUS","requestId":1}"#.into() };
        let frame = m.encode();
        assert_eq!(u32::from_be_bytes(frame[..4].try_into().unwrap()) as usize, frame.len() - 4);
        assert_eq!(Message::decode(&frame[4..]).unwrap(), m);
        // A frame as sent by a device, with a long payload (multi-byte varint length).
        let long = Message { payload: "x".repeat(300), ..m };
        assert_eq!(Message::decode(&long.encode()[4..]).unwrap(), long);
    }

    #[test]
    fn addresses() {
        assert_eq!(parse_addr("127.0.0.1"), Some("127.0.0.1:8009".parse().unwrap()));
        assert_eq!(parse_addr("127.0.0.1:18009"), Some("127.0.0.1:18009".parse().unwrap()));
        assert_eq!(output_id_for("a1b2-C3"), "cast-a1b2c3");
    }
}
