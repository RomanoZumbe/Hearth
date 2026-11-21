//! hearth-endpoint: turns a machine's sound card into a Hearth output.
//!
//! Connects to a Hearth server (given, or found by UDP broadcast), keeps its clock aligned to
//! the server's with NTP-style exchanges, and plays the timestamped PCM it receives in sync.

use std::collections::VecDeque;
use std::io::{BufReader, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs, UdpSocket};
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{anyhow, bail, Context, Result};
use clap::Parser;
use parking_lot::Mutex;
use tracing_subscriber::EnvFilter;

use hearth::audio::Format;
use hearth::capture;
use hearth::clock;
use hearth::output::local::{self, LocalSink};
use hearth::output::Sink;
use hearth::proto::{self, Hello, Msg};

#[derive(Parser)]
#[command(name = "hearth-endpoint", version, about = "Hearth network audio endpoint")]
struct Args {
    /// Server address (host or host:port). Found by broadcast if omitted.
    #[arg(short, long)]
    server: Option<String>,
    /// Name shown in Hearth. Defaults to the host name.
    #[arg(short, long)]
    name: Option<String>,
    /// Sound card id (see --list-devices). Defaults to the system default output. `virtual` is
    /// a silent device paced like a sound card (for testing).
    #[arg(short, long, default_value = "default")]
    device: String,
    /// Stable endpoint id. Defaults to <hostname>-<device>.
    #[arg(long)]
    id: Option<String>,
    /// Offer this machine's system audio (what plays on its default output) as a live input
    /// in Hearth. Captures only while a zone plays it. Needs pw-record (PipeWire) or parec.
    #[arg(long)]
    capture: bool,
    /// Sample format to receive: f32 (exact, default), s24, s16 (half the network traffic) or
    /// flac (lossless 24-bit, usually less traffic than s16).
    #[arg(long, default_value = "f32", value_parser = ["f32", "s24", "s16", "flac"])]
    format: String,
    /// Access key, if the server requires one (or HEARTH_KEY in the environment).
    #[arg(long, env = "HEARTH_KEY", hide_env_values = true)]
    key: Option<String>,
    /// List sound cards and exit.
    #[arg(long)]
    list_devices: bool,
}

fn hostname() -> String {
    std::fs::read_to_string("/proc/sys/kernel/hostname")
        .map(|s| s.trim().to_string())
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "endpoint".into())
}

fn discover() -> Result<SocketAddr> {
    let sock = UdpSocket::bind(("0.0.0.0", 0))?;
    sock.set_broadcast(true)?;
    sock.set_read_timeout(Some(Duration::from_secs(1)))?;
    for _ in 0..3 {
        sock.send_to(proto::DISCOVER_MSG, ("255.255.255.255", proto::DISCOVERY_PORT))?;
        let mut buf = [0u8; 256];
        if let Ok((n, from)) = sock.recv_from(&mut buf) {
            let text = String::from_utf8_lossy(&buf[..n]);
            let mut parts = text.splitn(4, ' ');
            if parts.next() == Some("HEARTH") {
                let _version = parts.next();
                let port: u16 = parts.next().and_then(|p| p.parse().ok()).ok_or_else(|| anyhow!("bad reply"))?;
                let name = parts.next().unwrap_or("?");
                tracing::info!("found server \"{name}\" at {}:{port}", from.ip());
                return Ok(SocketAddr::new(from.ip(), port));
            }
        }
    }
    bail!("no Hearth server answered on the local network")
}

fn resolve(server: &Option<String>) -> Result<SocketAddr> {
    match server {
        None => discover(),
        Some(s) => {
            let with_port = if s.contains(':') { s.clone() } else { format!("{s}:{}", proto::DEFAULT_PORT) };
            with_port.to_socket_addrs()?.next().ok_or_else(|| anyhow!("cannot resolve {s}"))
        }
    }
}

/// Clock offset estimator: keeps recent samples and uses the one with the smallest round trip,
/// since it has the least queuing delay and therefore the least asymmetry error.
struct TimeSync {
    samples: VecDeque<(i64, i64)>, // (rtt, offset)
}

impl TimeSync {
    fn add(&mut self, t1: i64, t2: i64, t3: i64, t4: i64) -> Option<(i64, i64)> {
        let rtt = (t4 - t1) - (t3 - t2);
        let offset = ((t2 - t1) + (t3 - t4)) / 2;
        if rtt < 0 {
            return None;
        }
        self.samples.push_back((rtt, offset));
        while self.samples.len() > 30 {
            self.samples.pop_front();
        }
        self.samples.iter().min_by_key(|s| s.0).copied()
    }
}

fn session(addr: SocketAddr, hello: &Hello, device: &str) -> Result<()> {
    let stream = TcpStream::connect_timeout(&addr, Duration::from_secs(5)).context("connect")?;
    stream.set_nodelay(true)?;
    stream.set_read_timeout(Some(Duration::from_secs(15)))?;
    let writer = Arc::new(Mutex::new(stream.try_clone()?));
    proto::write_msg(&mut *writer.lock(), &Msg::Hello(hello.clone()))?;

    let offset = Arc::new(AtomicI64::new(0));
    let synced = Arc::new(AtomicBool::new(false));
    let running = Arc::new(AtomicBool::new(true));

    // Time-sync requests: a fast burst at start, then once a second. Doubles as keepalive.
    {
        let (writer, running) = (writer.clone(), running.clone());
        std::thread::spawn(move || {
            let mut n = 0u32;
            while running.load(Ordering::Relaxed) {
                let msg = Msg::TimeReq { t1: clock::now_ns() };
                if proto::write_msg(&mut *writer.lock(), &msg).is_err() {
                    break;
                }
                n += 1;
                std::thread::sleep(Duration::from_millis(if n < 20 { 50 } else { 1000 }));
            }
        });
    }

    let result = (|| -> Result<()> {
        let mut reader = BufReader::new(stream.try_clone()?);
        let mut ts = TimeSync { samples: VecDeque::new() };
        let mut sink = LocalSink::new(device.to_string(), clock::with_offset(offset.clone()));
        let mut configured = false;
        let mut capture: Option<Capture> = None;
        let mut last_status = std::time::Instant::now();
        loop {
            match proto::read_msg(&mut reader)? {
                Msg::Welcome { server } => tracing::info!("connected to \"{server}\""),
                Msg::TimeResp { t1, t2, t3 } => {
                    // Report playback health every ~2 s (time responses arrive once a second).
                    if last_status.elapsed() >= Duration::from_secs(2) {
                        last_status = std::time::Instant::now();
                        let _ = proto::write_msg(&mut *writer.lock(), &Msg::Status(sink.stats()));
                    }
                    if let Some((rtt, off)) = ts.add(t1, t2, t3, clock::now_ns()) {
                        let prev = offset.swap(off, Ordering::Relaxed);
                        if !synced.swap(true, Ordering::Relaxed) {
                            tracing::info!("clock synced: rtt {:.3} ms", rtt as f64 / 1e6);
                        } else if (off - prev).abs() > 1_000_000 {
                            tracing::debug!("offset moved {:.3} ms", (off - prev) as f64 / 1e6);
                        }
                    }
                }
                Msg::Configure { rate, channels } => {
                    tracing::info!("stream: {rate} Hz, {channels} ch");
                    sink.configure(Format { rate, channels })?;
                    configured = true;
                }
                m @ (Msg::Audio { .. } | Msg::AudioS16 { .. } | Msg::AudioS24 { .. } | Msg::AudioFlac { .. }) => {
                    let Some((play_at, samples)) = proto::audio_f32(m) else {
                        tracing::warn!("undecodable audio message skipped");
                        continue;
                    };
                    if configured && synced.load(Ordering::Relaxed) {
                        sink.write(play_at, &samples)?;
                    }
                }
                Msg::Flush => sink.flush(),
                Msg::Ping => {}
                Msg::CaptureStart { rate, channels } => {
                    if !hello.capture {
                        continue;
                    }
                    if rate != capture::RATE || channels != capture::CHANNELS {
                        tracing::warn!("server asked for {rate} Hz/{channels} ch capture; only {} Hz stereo is supported", capture::RATE);
                        continue;
                    }
                    capture = None; // restart cleanly
                    match Capture::start(writer.clone()) {
                        Ok(c) => {
                            tracing::info!("sending system audio to the server");
                            capture = Some(c);
                        }
                        Err(e) => tracing::warn!("cannot capture system audio: {e:#}"),
                    }
                }
                Msg::CaptureStop => {
                    if capture.take().is_some() {
                        tracing::info!("stopped sending system audio");
                    }
                }
                Msg::Hello(_) | Msg::TimeReq { .. } | Msg::CaptureData { .. } | Msg::Status(_) => {}
            }
        }
    })();
    running.store(false, Ordering::Relaxed);
    let _ = writer.lock().flush();
    let _ = stream.shutdown(std::net::Shutdown::Both);
    result
}

/// Running system-audio capture; stops when dropped.
struct Capture {
    child: std::process::Child,
}

impl Capture {
    fn start(writer: Arc<Mutex<TcpStream>>) -> Result<Self> {
        let mut child = capture::spawn_system_capture()?;
        let stdout = child.stdout.take().ok_or_else(|| anyhow!("capture has no stdout"))?;
        std::thread::Builder::new().name("capture".into()).spawn(move || {
            capture::read_chunks(stdout, |chunk| {
                let samples = chunk.iter().map(|s| (s * 32768.0).clamp(-32768.0, 32767.0) as i16).collect();
                proto::write_msg(&mut *writer.lock(), &Msg::CaptureData { samples }).is_ok()
            });
        })?;
        Ok(Self { child })
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")))
        .init();
    let args = Args::parse();
    if args.list_devices {
        use std::io::Write as _;
        let mut out = std::io::stdout().lock();
        let _ = writeln!(out, "{:<40} default system output", "default");
        for d in local::list_devices(true) {
            if writeln!(out, "{:<40} {}", d.id, d.name).is_err() {
                break;
            }
        }
        return Ok(());
    }
    let host = hostname();
    let hello = Hello {
        protocol: proto::VERSION,
        id: args.id.clone().unwrap_or_else(|| format!("{host}-{}", args.device)),
        name: args.name.clone().unwrap_or_else(|| host.clone()),
        version: env!("CARGO_PKG_VERSION").into(),
        max_rate: local::max_rate(&args.device),
        capture: args.capture,
        playback: true,
        key: args.key.clone(),
        kind: None,
        format: (args.format != "f32").then(|| args.format.clone()),
    };
    loop {
        match resolve(&args.server).and_then(|addr| session(addr, &hello, &args.device)) {
            Ok(()) => {}
            Err(e) => tracing::warn!("{e:#}; retrying in 3 s"),
        }
        std::thread::sleep(Duration::from_secs(3));
    }
}
