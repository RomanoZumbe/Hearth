//! Snapcast-compatible server: Snapcast clients (`snapclient` on Raspberry Pi audio systems,
//! phones, desktops) connect over TCP and each becomes a Hearth output that follows Hearth's
//! reference clock, like a bridge card.
//!
//! Written from the Snapcast project's protocol description (`doc/binary_protocol.md`) only;
//! no code from the Snapcast project is used.
//!
//! Wire format, little endian. Every message starts with a 26-byte base header:
//! `type` u16, `id` u16, `refersTo` u16, `sent` (sec i32, usec i32), `received` (sec i32,
//! usec i32), `size` u32 (payload bytes). Messages used here:
//!
//! | type | name            | direction | payload                                        |
//! |------|-----------------|-----------|------------------------------------------------|
//! | 1    | Codec Header    | S→C       | u32 len + codec name, u32 len + codec header   |
//! | 2    | Wire Chunk      | S→C       | timestamp (sec i32, usec i32), u32 len + data  |
//! | 3    | Server Settings | S→C       | u32 len + JSON (bufferMs, latency, volume, …)  |
//! | 4    | Time            | both      | latency (sec i32, usec i32)                    |
//! | 5    | Hello           | C→S       | u32 len + JSON (ID, HostName, Version, …)      |
//! | 7    | Client Info     | C→S       | u32 len + JSON (volume, muted)                 |
//!
//! Timing: a client plays a chunk at its timestamp plus `bufferMs`, in server time (it learns
//! the offset to the server's clock from Time messages). Hearth stamps each chunk with its
//! play-at time minus `bufferMs`, so the client plays it exactly when Hearth's own outputs
//! play the same audio. Timestamps use Hearth's reference clock ([`crate::clock::now_ns`]).

use std::collections::HashMap;
use std::io::{BufReader, BufWriter, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use anyhow::{anyhow, bail, Result};
use crossbeam_channel::{bounded, Receiver, Sender};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::audio::Format;
use crate::clock::{self, RefClock};
use crate::dsp::{map_channels, to_s16le};
use crate::output::{Output, OutputKind, Sink};
use crate::zone::ZoneManager;

pub const DEFAULT_PORT: u16 = 1704;

pub const CODEC_HEADER: u16 = 1;
pub const WIRE_CHUNK: u16 = 2;
pub const SERVER_SETTINGS: u16 = 3;
pub const TIME: u16 = 4;
pub const HELLO: u16 = 5;
pub const CLIENT_INFO: u16 = 7;
pub const ERROR: u16 = 8;

pub const HEADER_LEN: usize = 26;
/// Largest payload accepted from a client (Hello and Client Info are small JSON objects).
const MAX_IN: u32 = 1 << 20;
/// Channels and bits sent (phase 1: 16-bit stereo PCM).
const OUT_CHANNELS: u16 = 2;
const BITS: u16 = 16;
/// Largest Wire Chunk (frames); Hearth's decoder chunks are split into pieces of this size.
const CHUNK_FRAMES: usize = 1024;

// ---------- wire format ----------

/// A time value as sent on the wire (seconds and microseconds). `usec` is kept in 0..1e6, so
/// `sec * 1e6 + usec` is the value in microseconds, negative values included.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Tv {
    pub sec: i32,
    pub usec: i32,
}

impl Tv {
    pub fn from_ns(ns: i64) -> Self {
        let us = ns.div_euclid(1000);
        Tv { sec: us.div_euclid(1_000_000) as i32, usec: us.rem_euclid(1_000_000) as i32 }
    }
    pub fn to_ns(self) -> i64 {
        (self.sec as i64 * 1_000_000 + self.usec as i64) * 1000
    }
    fn put(self, out: &mut Vec<u8>) {
        out.extend(self.sec.to_le_bytes());
        out.extend(self.usec.to_le_bytes());
    }
    fn get(b: &[u8]) -> Self {
        Tv { sec: i32::from_le_bytes(b[0..4].try_into().unwrap()), usec: i32::from_le_bytes(b[4..8].try_into().unwrap()) }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Header {
    pub typ: u16,
    pub id: u16,
    pub refers_to: u16,
    pub sent: Tv,
    pub received: Tv,
    pub size: u32,
}

impl Header {
    pub fn encode(&self) -> [u8; HEADER_LEN] {
        let mut v = Vec::with_capacity(HEADER_LEN);
        v.extend(self.typ.to_le_bytes());
        v.extend(self.id.to_le_bytes());
        v.extend(self.refers_to.to_le_bytes());
        self.sent.put(&mut v);
        self.received.put(&mut v);
        v.extend(self.size.to_le_bytes());
        v.try_into().unwrap()
    }
    pub fn decode(b: &[u8; HEADER_LEN]) -> Self {
        let u16_at = |i: usize| u16::from_le_bytes([b[i], b[i + 1]]);
        Header {
            typ: u16_at(0),
            id: u16_at(2),
            refers_to: u16_at(4),
            sent: Tv::get(&b[6..14]),
            received: Tv::get(&b[14..22]),
            size: u32::from_le_bytes(b[22..26].try_into().unwrap()),
        }
    }
}

fn put_str(out: &mut Vec<u8>, s: &[u8]) {
    out.extend((s.len() as u32).to_le_bytes());
    out.extend(s);
}

/// Codec Header payload: codec name and the codec's own header (PCM: a RIFF WAVE header).
pub fn codec_header(codec: &str, header: &[u8]) -> Vec<u8> {
    let mut v = Vec::with_capacity(8 + codec.len() + header.len());
    put_str(&mut v, codec.as_bytes());
    put_str(&mut v, header);
    v
}

/// The Codec Header payload for 16-bit stereo PCM at `rate`.
pub fn pcm_header(rate: u32) -> Vec<u8> {
    codec_header("pcm", &crate::stream::Session::header_for(rate, OUT_CHANNELS, BITS))
}

/// Wire Chunk payload.
pub fn wire_chunk(timestamp_ns: i64, data: &[u8]) -> Vec<u8> {
    let mut v = Vec::with_capacity(12 + data.len());
    Tv::from_ns(timestamp_ns).put(&mut v);
    put_str(&mut v, data);
    v
}

/// A payload that is just a length-prefixed JSON document (Server Settings, Hello, Client Info).
pub fn json_payload(v: &Value) -> Vec<u8> {
    let mut out = Vec::new();
    put_str(&mut out, v.to_string().as_bytes());
    out
}

pub fn parse_json_payload(p: &[u8]) -> Result<Value> {
    if p.len() < 4 {
        bail!("payload too short");
    }
    let n = u32::from_le_bytes(p[0..4].try_into().unwrap()) as usize;
    let body = p.get(4..4 + n).ok_or_else(|| anyhow!("payload length mismatch"))?;
    Ok(serde_json::from_slice(body)?)
}

/// Error payload: code, message, details.
pub fn error_payload(code: u32, msg: &str, details: &str) -> Vec<u8> {
    let mut v = Vec::new();
    v.extend(code.to_le_bytes());
    put_str(&mut v, msg.as_bytes());
    put_str(&mut v, details.as_bytes());
    v
}

/// Read one message: header (with `received` set to now, Hearth's clock) and payload.
pub fn read_msg(r: &mut impl Read) -> Result<(Header, Vec<u8>)> {
    let mut hb = [0u8; HEADER_LEN];
    r.read_exact(&mut hb)?;
    let mut h = Header::decode(&hb);
    h.received = Tv::from_ns(clock::now_ns());
    if h.size > MAX_IN {
        bail!("message of {} bytes is too large", h.size);
    }
    let mut p = vec![0u8; h.size as usize];
    r.read_exact(&mut p)?;
    Ok((h, p))
}

// ---------- server ----------

/// A message waiting for a client's writer thread, which stamps `sent` when it goes out.
pub struct Out {
    pub typ: u16,
    pub refers_to: u16,
    pub received: Tv,
    pub payload: Vec<u8>,
}

/// What a client said about itself in its Hello.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Hello {
    #[serde(rename = "ID")]
    pub id: String,
    #[serde(rename = "HostName")]
    pub host_name: String,
    #[serde(rename = "ClientName")]
    pub client_name: String,
    #[serde(rename = "MAC")]
    pub mac: String,
    #[serde(rename = "Instance")]
    pub instance: u32,
    #[serde(rename = "Version")]
    pub version: String,
    #[serde(rename = "OS")]
    pub os: String,
    #[serde(rename = "Arch")]
    pub arch: String,
    #[serde(rename = "SnapStreamProtocolVersion")]
    pub protocol: u32,
}

impl Hello {
    /// Output id: the client's ID (usually its MAC), plus the instance when several clients
    /// run on one machine.
    pub fn output_id(&self) -> String {
        let base = if self.id.is_empty() { &self.mac } else { &self.id };
        let base = crate::endpoint::url_safe(base);
        if self.instance > 1 {
            format!("snap:{base}-{}", self.instance)
        } else {
            format!("snap:{base}")
        }
    }

    pub fn display_name(&self) -> String {
        let host = self.host_name.trim();
        let name = if host.is_empty() { "Snapcast client" } else { host };
        if self.instance > 1 {
            format!("{name} ({})", self.instance)
        } else {
            name.to_string()
        }
    }
}

/// A connected client.
pub struct Client {
    pub hello: Hello,
    pub output_id: String,
    pub peer: SocketAddr,
    pub connected_at: i64,
    /// Server Settings `bufferMs`: chunk timestamps are this much earlier than play-at.
    pub buffer_ms: i64,
    tx: Sender<Out>,
    alive: AtomicBool,
    socket: TcpStream,
}

impl Client {
    pub fn send(&self, typ: u16, payload: Vec<u8>) -> Result<()> {
        if !self.alive.load(Ordering::Relaxed) {
            bail!("Snapcast client {} disconnected", self.hello.display_name());
        }
        self.tx
            .send_timeout(Out { typ, refers_to: 0, received: Tv::default(), payload }, Duration::from_secs(3))
            .map_err(|_| anyhow!("Snapcast client {} is not reading", self.hello.display_name()))
    }

    fn close(&self) {
        self.alive.store(false, Ordering::Relaxed);
        let _ = self.socket.shutdown(std::net::Shutdown::Both);
    }
}

/// Settings → Devices: whether the Snapcast server runs and on which port.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub struct Config {
    pub enabled: bool,
    pub port: u16,
}

struct State {
    cfg: Config,
    /// Bumped whenever the listener is restarted or stopped; a listener thread ends once its
    /// generation is outdated.
    generation: u64,
    running: bool,
    error: Option<String>,
    clients: HashMap<String, Arc<Client>>,
}

struct Ctx {
    zones: Arc<ZoneManager>,
    buffer_ms: i64,
}

static CTX: OnceLock<Ctx> = OnceLock::new();
static GEN: AtomicU64 = AtomicU64::new(0);

fn state() -> &'static parking_lot::Mutex<State> {
    static S: OnceLock<parking_lot::Mutex<State>> = OnceLock::new();
    S.get_or_init(|| {
        parking_lot::Mutex::new(State {
            cfg: Config { enabled: false, port: DEFAULT_PORT },
            generation: 0,
            running: false,
            error: None,
            clients: HashMap::new(),
        })
    })
}

const KV: &str = "snapcast";

/// Start the Snapcast server as configured: the setting saved in Settings → Devices wins over
/// hearth.toml (`snapcast`, `snapcast_port`). `lead_ms` is the zones' lead time; chunks are
/// sent up to lead + 0.5 s ahead, so `bufferMs` covers that.
pub fn init(zones: Arc<ZoneManager>, enabled: bool, port: u16, lead_ms: u64) {
    let saved: Option<Config> = zones.settings().kv(KV).and_then(|j| serde_json::from_str(&j).ok());
    let cfg = saved.unwrap_or(Config { enabled, port });
    let buffer_ms = (lead_ms as i64 + 600).max(1000);
    let _ = CTX.set(Ctx { zones, buffer_ms });
    apply(cfg);
}

/// Change and save the configuration (Settings → Devices).
pub fn set(cfg: Config) -> Result<()> {
    if cfg.port == 0 {
        bail!("port must be between 1 and 65535");
    }
    let ctx = CTX.get().ok_or_else(|| anyhow!("Snapcast server not initialised"))?;
    ctx.zones.settings().set_kv(KV, &serde_json::to_string(&cfg)?)?;
    apply(cfg);
    Ok(())
}

fn apply(cfg: Config) {
    let Some(ctx) = CTX.get() else { return };
    let (old_clients, generation) = {
        let mut st = state().lock();
        if st.cfg == cfg && (st.running || !cfg.enabled) {
            return;
        }
        st.cfg = cfg;
        st.generation = GEN.fetch_add(1, Ordering::SeqCst) + 1;
        st.running = false;
        st.error = None;
        let old: Vec<Arc<Client>> = st.clients.drain().map(|(_, c)| c).collect();
        (old, st.generation)
    };
    for c in old_clients {
        c.close();
    }
    if !cfg.enabled {
        tracing::info!("Snapcast server off");
        return;
    }
    match TcpListener::bind(("0.0.0.0", cfg.port)) {
        Ok(listener) => {
            tracing::info!("Snapcast server on tcp/{}", cfg.port);
            state().lock().running = true;
            let zones = ctx.zones.clone();
            let buffer_ms = ctx.buffer_ms;
            let _ = std::thread::Builder::new().name("snap-accept".into()).spawn(move || accept_loop(listener, generation, zones, buffer_ms));
        }
        Err(e) => {
            tracing::warn!("Snapcast server: can't listen on tcp/{}: {e}", cfg.port);
            state().lock().error = Some(format!("can't listen on port {}: {e}", cfg.port));
        }
    }
}

fn current(generation: u64) -> bool {
    state().lock().generation == generation
}

fn accept_loop(listener: TcpListener, generation: u64, zones: Arc<ZoneManager>, buffer_ms: i64) {
    let _ = listener.set_nonblocking(true);
    while current(generation) {
        match listener.accept() {
            Ok((stream, peer)) => {
                let _ = stream.set_nonblocking(false);
                let zones = zones.clone();
                let _ = std::thread::Builder::new().name("snap-conn".into()).spawn(move || {
                    if let Err(e) = connection(stream, peer, generation, zones, buffer_ms) {
                        // A client going away mid-message is an ordinary disconnect.
                        let eof = e.downcast_ref::<std::io::Error>().is_some_and(|e| e.kind() == std::io::ErrorKind::UnexpectedEof);
                        if !eof {
                            tracing::info!("Snapcast client {peer}: {e:#}");
                        }
                    }
                });
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => std::thread::sleep(Duration::from_millis(100)),
            Err(e) => {
                tracing::debug!("Snapcast accept: {e}");
                std::thread::sleep(Duration::from_millis(100));
            }
        }
    }
}

fn connection(stream: TcpStream, peer: SocketAddr, generation: u64, zones: Arc<ZoneManager>, buffer_ms: i64) -> Result<()> {
    stream.set_nodelay(true)?;
    stream.set_read_timeout(Some(Duration::from_secs(10)))?;
    let mut reader = BufReader::new(stream.try_clone()?);
    let (h, p) = read_msg(&mut reader)?;
    if h.typ != HELLO {
        bail!("expected Hello, got message type {}", h.typ);
    }
    let hello: Hello = serde_json::from_value(parse_json_payload(&p)?)?;
    // Time requests come about once a second; a long silence means the client is gone.
    stream.set_read_timeout(Some(Duration::from_secs(15)))?;

    let (tx, rx) = bounded::<Out>(512);
    let client = Arc::new(Client {
        output_id: hello.output_id(),
        hello,
        peer,
        connected_at: chrono_ms(),
        buffer_ms,
        tx,
        alive: AtomicBool::new(true),
        socket: stream.try_clone()?,
    });
    let writer = {
        let w = stream.try_clone()?;
        let c = client.clone();
        std::thread::Builder::new().name("snap-w".into()).spawn(move || writer_loop(w, rx, &c))?
    };

    {
        let mut st = state().lock();
        if st.generation != generation {
            client.close();
            bail!("server restarted");
        }
        if let Some(old) = st.clients.insert(client.output_id.clone(), client.clone()) {
            tracing::info!("Snapcast client {} reconnected; closing its old connection", old.hello.display_name());
            old.close();
        }
    }

    // Settings first, then a codec header so the client is ready; the sink sends the real
    // format once something plays.
    client.send(SERVER_SETTINGS, json_payload(&server_settings(buffer_ms, 100, false)))?;
    client.send(CODEC_HEADER, pcm_header(48_000))?;

    let sink_client = client.clone();
    let output = Output::new(
        client.output_id.clone(),
        client.hello.display_name(),
        OutputKind::Snapcast,
        Box::new(move || Ok(Box::new(SnapSink::new(sink_client.clone())) as Box<dyn Sink>)),
    );
    tracing::info!(
        "Snapcast client connected: {} ({}, {} {}) from {peer}",
        client.hello.display_name(),
        client.output_id,
        if client.hello.client_name.is_empty() { "client" } else { &client.hello.client_name },
        client.hello.version
    );
    zones.add_output(output.clone());

    let result = (|| -> Result<()> {
        loop {
            let (h, p) = read_msg(&mut reader)?;
            if !client.alive.load(Ordering::Relaxed) {
                return Ok(());
            }
            match h.typ {
                TIME => {
                    // How long the request took to get here, in server minus client time; the
                    // client combines it with the reply's own trip to find the clock offset.
                    let latency = h.received.to_ns() - h.sent.to_ns();
                    let mut payload = Vec::with_capacity(8);
                    Tv::from_ns(latency).put(&mut payload);
                    let _ = client.tx.try_send(Out { typ: TIME, refers_to: h.id, received: h.received, payload });
                }
                CLIENT_INFO => {
                    if let Ok(v) = parse_json_payload(&p) {
                        tracing::debug!("Snapcast client {}: client info {v}", client.hello.display_name());
                    }
                }
                HELLO => {}
                other => tracing::debug!("Snapcast client {}: unexpected message type {other}", client.hello.display_name()),
            }
        }
    })();

    client.close();
    let (replaced, stopped) = {
        let mut st = state().lock();
        let ours = st.clients.get(&client.output_id).is_some_and(|c| Arc::ptr_eq(c, &client));
        if ours {
            st.clients.remove(&client.output_id);
        }
        let stopped = st.generation != generation;
        (!ours && !stopped, stopped)
    };
    zones.remove_output_if(&output);
    let _ = client.tx.try_send(Out { typ: 0, refers_to: 0, received: Tv::default(), payload: Vec::new() });
    let _ = writer.join();
    let why = if replaced { " (replaced)" } else if stopped { " (server switched off or moved)" } else { "" };
    tracing::info!("Snapcast client disconnected: {}{why}", client.hello.display_name());
    result
}

fn writer_loop(stream: TcpStream, rx: Receiver<Out>, client: &Client) {
    let mut w = BufWriter::new(stream);
    let mut id: u16 = 0;
    let res = (|| -> std::io::Result<()> {
        while let Ok(m) = rx.recv() {
            if !client.alive.load(Ordering::Relaxed) {
                break;
            }
            id = id.wrapping_add(1);
            let h = Header {
                typ: m.typ,
                id,
                refers_to: m.refers_to,
                sent: Tv::from_ns(clock::now_ns()),
                received: m.received,
                size: m.payload.len() as u32,
            };
            w.write_all(&h.encode())?;
            w.write_all(&m.payload)?;
            if rx.is_empty() {
                w.flush()?;
            }
        }
        Ok(())
    })();
    if let Err(e) = res {
        tracing::debug!("Snapcast writer: {e}");
    }
    client.close();
}

pub fn server_settings(buffer_ms: i64, volume: u32, muted: bool) -> Value {
    json!({ "bufferMs": buffer_ms, "latency": 0, "volume": volume.min(100), "muted": muted })
}

fn chrono_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

/// For the API: configuration, whether it runs, and the connected clients.
pub fn status() -> Value {
    let st = state().lock();
    let mut clients: Vec<&Arc<Client>> = st.clients.values().collect();
    clients.sort_by(|a, b| a.hello.display_name().cmp(&b.hello.display_name()));
    json!({
        "enabled": st.cfg.enabled,
        "port": st.cfg.port,
        "running": st.running,
        "error": st.error,
        "clients": clients.iter().map(|c| json!({
            "output_id": c.output_id,
            "name": c.hello.display_name(),
            "host": c.hello.host_name,
            "address": c.peer.ip().to_string(),
            "client": c.hello.client_name,
            "version": c.hello.version,
            "os": c.hello.os,
            "connected_at": c.connected_at,
        })).collect::<Vec<_>>(),
    })
}

// ---------- sink ----------

/// Sends a zone's audio to one client as timestamped 16-bit PCM Wire Chunks.
pub struct SnapSink {
    client: Arc<Client>,
    fmt: Option<Format>,
    /// The client's decoder must be (re)initialised before the next chunk: after a format
    /// change, and after a flush (a new Codec Header also drops what the client buffered).
    need_header: bool,
    mapped: Vec<f32>,
    bytes: Vec<u8>,
    end_at: i64,
    clock: RefClock,
}

impl SnapSink {
    pub fn new(client: Arc<Client>) -> Self {
        Self { client, fmt: None, need_header: true, mapped: Vec::new(), bytes: Vec::new(), end_at: 0, clock: clock::local() }
    }
}

impl Sink for SnapSink {
    fn configure(&mut self, fmt: Format) -> Result<()> {
        if self.fmt == Some(fmt) {
            return Ok(());
        }
        self.drain();
        if self.fmt.map(|f| f.rate) != Some(fmt.rate) {
            self.need_header = true;
        }
        self.fmt = Some(fmt);
        Ok(())
    }

    fn write(&mut self, play_at: i64, samples: &[f32]) -> Result<()> {
        let fmt = self.fmt.ok_or_else(|| anyhow!("not configured"))?;
        if self.need_header {
            self.client.send(CODEC_HEADER, pcm_header(fmt.rate))?;
            self.need_header = false;
        }
        let mut data = samples;
        if fmt.channels != OUT_CHANNELS {
            map_channels(data, fmt.channels as usize, OUT_CHANNELS as usize, &mut self.mapped);
            data = &self.mapped;
        }
        let ch = OUT_CHANNELS as usize;
        let frames = data.len() / ch;
        let buffer_ns = self.client.buffer_ms * 1_000_000;
        let mut at = 0;
        while at < frames {
            let n = (frames - at).min(CHUNK_FRAMES);
            self.bytes.clear();
            to_s16le(&data[at * ch..(at + n) * ch], &mut self.bytes);
            let ts = play_at + clock::frames_to_ns(at as u64, fmt.rate) - buffer_ns;
            self.client.send(WIRE_CHUNK, wire_chunk(ts, &self.bytes))?;
            at += n;
        }
        self.end_at = play_at + clock::frames_to_ns(frames as u64, fmt.rate);
        Ok(())
    }

    fn flush(&mut self) {
        // Snapcast has no flush message; a fresh Codec Header resets the client's stream.
        if self.end_at != 0 {
            self.need_header = true;
        }
        self.end_at = 0;
    }

    fn drain(&mut self) {
        if self.end_at != 0 {
            clock::sleep_until(&self.clock, self.end_at + 50_000_000);
            self.end_at = 0;
        }
    }

    fn bit_perfect(&self) -> bool {
        false
    }

    fn signal_steps(&self) -> Vec<crate::signalpath::Step> {
        use crate::signalpath::{channels_step, Step};
        let mut v = Vec::new();
        if let Some(f) = self.fmt {
            if f.channels != OUT_CHANNELS {
                v.push(channels_step(f.channels, OUT_CHANNELS));
            }
        }
        v.push(Step::new("transport", None, format!("Snapcast stream · PCM {BITS}-bit")).detail("timestamped audio, played in sync by the Snapcast client"));
        v
    }

    fn output_bits(&self) -> Option<u16> {
        Some(BITS)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn header_round_trip() {
        let h = Header { typ: TIME, id: 7, refers_to: 3, sent: Tv { sec: 12, usec: 345_678 }, received: Tv { sec: -2, usec: 5 }, size: 8 };
        let b = h.encode();
        assert_eq!(b.len(), HEADER_LEN);
        assert_eq!(&b[0..2], &[4, 0]);
        assert_eq!(&b[22..26], &[8, 0, 0, 0]);
        assert_eq!(Header::decode(&b), h);
    }

    #[test]
    fn time_values() {
        for ns in [0i64, 1_000, 999_999_000, 1_500_000_000, -1_000, -1_500_000_000, 86_400_123_456_000] {
            let tv = Tv::from_ns(ns);
            assert!((0..1_000_000).contains(&tv.usec), "{tv:?}");
            assert_eq!(tv.to_ns(), ns);
        }
        assert_eq!(Tv::from_ns(-1_500_000_000), Tv { sec: -2, usec: 500_000 });
    }

    #[test]
    fn payloads() {
        let c = pcm_header(44_100);
        assert_eq!(&c[0..4], &3u32.to_le_bytes());
        assert_eq!(&c[4..7], b"pcm");
        assert_eq!(&c[7..11], &44u32.to_le_bytes());
        assert_eq!(&c[11..15], b"RIFF");
        // channels, rate and bits in the WAVE header
        assert_eq!(u16::from_le_bytes([c[33], c[34]]), 2);
        assert_eq!(u32::from_le_bytes(c[35..39].try_into().unwrap()), 44_100);
        assert_eq!(u16::from_le_bytes([c[45], c[46]]), 16);

        let w = wire_chunk(1_000_002_000, &[1, 2, 3, 4]);
        assert_eq!(Tv::get(&w[0..8]), Tv { sec: 1, usec: 2 });
        assert_eq!(&w[8..12], &4u32.to_le_bytes());
        assert_eq!(&w[12..], &[1, 2, 3, 4]);

        let s = parse_json_payload(&json_payload(&server_settings(1000, 120, true))).unwrap();
        assert_eq!(s, json!({ "bufferMs": 1000, "latency": 0, "volume": 100, "muted": true }));
        assert!(parse_json_payload(&[9, 0, 0, 0, b'{']).is_err());
    }

    #[test]
    fn hello_ids() {
        let h: Hello = serde_json::from_str(r#"{"Arch":"aarch64","ClientName":"Snapclient","HostName":"kitchen-pi","ID":"00:11:22:33:44:55","Instance":1,"MAC":"00:11:22:33:44:55","OS":"Raspbian","SnapStreamProtocolVersion":2,"Version":"0.28.0"}"#).unwrap();
        assert_eq!(h.output_id(), "snap:00:11:22:33:44:55");
        assert_eq!(h.display_name(), "kitchen-pi");
        let h2 = Hello { instance: 2, ..h.clone() };
        assert_eq!(h2.output_id(), "snap:00:11:22:33:44:55-2");
        assert_eq!(h2.display_name(), "kitchen-pi (2)");
        let anon: Hello = serde_json::from_str(r#"{"MAC":"aa bb"}"#).unwrap();
        assert_eq!(anon.output_id(), "snap:aa-bb");
        assert_eq!(anon.display_name(), "Snapcast client");
    }
}
