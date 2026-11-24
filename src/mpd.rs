//! MPD (Music Player Daemon) players as network outputs: HiFiBerry OS, Volumio, moOde,
//! piCorePlayer with MPD, and any other box running MPD.
//!
//! Hearth serves the zone's audio as a live WAV stream (see [`crate::stream`]) and tells MPD to
//! play that URL with `addid` + `playid`; volume goes through MPD's mixer (`setvol`). Players
//! are found via mDNS (`_mpd._tcp`) and from `mpd_hosts` in the config. Like UPnP renderers,
//! MPD buffers on its own, so it isn't sample-synced with Hearth's own outputs.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::net::{IpAddr, SocketAddr, TcpStream, ToSocketAddrs};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Context, Result};
use crossbeam_channel::{unbounded, Receiver, Sender};

use crate::output::mpd::MpdSink;
use crate::output::{Output, OutputKind, Sink};
use crate::stream::StreamHub;
use crate::zone::ZoneManager;

pub const DEFAULT_PORT: u16 = 6600;
const PROBE_EVERY: Duration = Duration::from_secs(30);
/// Consecutive failed probes before a player's zone is removed.
const MAX_FAILURES: u32 = 2;
const IO_TIMEOUT: Duration = Duration::from_secs(4);

/// Quote an argument for the MPD protocol.
pub fn quote(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

/// One connection speaking the MPD text protocol.
pub struct Conn {
    reader: BufReader<TcpStream>,
    stream: TcpStream,
    pub version: String,
}

impl Conn {
    pub fn open(addr: SocketAddr, password: Option<&str>) -> Result<Self> {
        let stream = TcpStream::connect_timeout(&addr, Duration::from_secs(2)).with_context(|| format!("connecting to {addr}"))?;
        stream.set_read_timeout(Some(IO_TIMEOUT))?;
        stream.set_write_timeout(Some(IO_TIMEOUT))?;
        stream.set_nodelay(true)?;
        let mut reader = BufReader::new(stream.try_clone()?);
        let mut banner = String::new();
        reader.read_line(&mut banner)?;
        let version = banner.trim().strip_prefix("OK MPD ").ok_or_else(|| anyhow!("not an MPD server ({:?})", banner.trim()))?.to_string();
        let mut c = Self { reader, stream, version };
        if let Some(pw) = password.filter(|p| !p.is_empty()) {
            c.cmd(&format!("password {}", quote(pw)))?;
        }
        Ok(c)
    }

    /// Run one command; returns its `key: value` lines.
    pub fn cmd(&mut self, line: &str) -> Result<Vec<(String, String)>> {
        self.stream.write_all(format!("{line}\n").as_bytes())?;
        let mut out = Vec::new();
        loop {
            let mut l = String::new();
            if self.reader.read_line(&mut l)? == 0 {
                bail!("MPD closed the connection");
            }
            let l = l.trim_end_matches(['\r', '\n']);
            if l == "OK" {
                return Ok(out);
            }
            if let Some(err) = l.strip_prefix("ACK ") {
                bail!("MPD: {}", err.split_once("} ").map(|(_, m)| m).unwrap_or(err));
            }
            if let Some((k, v)) = l.split_once(": ") {
                out.push((k.to_string(), v.to_string()));
            }
        }
    }
}

fn field<'a>(kv: &'a [(String, String)], key: &str) -> Option<&'a str> {
    kv.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
}

/// What a probe learns about a player.
#[derive(Debug, Clone)]
pub struct Probe {
    pub version: String,
    /// `None` when MPD has no mixer (volume -1).
    pub volume: Option<u32>,
    /// Name of the first enabled audio output, e.g. "HiFiBerry".
    pub output_name: Option<String>,
}

pub fn probe(addr: SocketAddr, password: Option<&str>) -> Result<Probe> {
    let mut c = Conn::open(addr, password)?;
    let status = c.cmd("status")?;
    let outputs = c.cmd("outputs")?;
    let _ = c.cmd("close");
    let volume = field(&status, "volume").and_then(|v| v.parse::<i64>().ok()).filter(|v| *v >= 0).map(|v| v.min(100) as u32);
    // outputs: blocks starting with outputid; take the first enabled one's name.
    let mut output_name = None;
    let mut name = None;
    for (k, v) in &outputs {
        match k.as_str() {
            "outputid" => name = None,
            "outputname" => name = Some(v.clone()),
            "outputenabled" if v == "1" && output_name.is_none() => output_name = name.clone(),
            _ => {}
        }
    }
    Ok(Probe { version: c.version, volume, output_name })
}

// ---------- controller: one thread per player, owns the connection ----------

pub enum MpdCtl {
    Play { url: String },
    Stop,
    Volume { volume: u32, muted: bool },
}

pub struct MpdPlayer {
    pub name: String,
    pub addr: SocketAddr,
    pub password: Option<String>,
    /// Id of Hearth's entry in the player's queue while it plays Hearth's stream.
    pub current: Arc<parking_lot::Mutex<Option<String>>>,
    pub hub: Arc<StreamHub>,
    /// Hearth's HTTP base URL as reachable from this player.
    pub base_url: String,
    tx: Sender<MpdCtl>,
}

impl MpdPlayer {
    pub fn spawn(name: String, addr: SocketAddr, password: Option<String>, hub: Arc<StreamHub>, base_url: String) -> Arc<Self> {
        let (tx, rx) = unbounded();
        let thread_name = format!("mpd-{addr}");
        let label = name.clone();
        let current: Arc<parking_lot::Mutex<Option<String>>> = Default::default();
        let (pw, cur) = (password.clone(), current.clone());
        std::thread::Builder::new()
            .name(thread_name)
            .spawn(move || control_loop(&label, addr, pw.as_deref(), rx, cur))
            .expect("spawn mpd controller");
        Arc::new(Self { name, addr, password, current, hub, base_url, tx })
    }

    pub fn send(&self, c: MpdCtl) {
        let _ = self.tx.send(c);
    }
}

fn control_loop(name: &str, addr: SocketAddr, password: Option<&str>, rx: Receiver<MpdCtl>, current: Arc<parking_lot::Mutex<Option<String>>>) {
    let mut conn: Option<Conn> = None;
    // Queue entry Hearth added, so only that one is removed again.
    let mut our_id: Option<String> = None;
    while let Ok(first) = rx.recv() {
        // Coalesce slider bursts: only the last volume of a batch matters.
        let mut batch = vec![first];
        while let Ok(c) = rx.try_recv() {
            batch.push(c);
        }
        let last_vol = batch.iter().rposition(|c| matches!(c, MpdCtl::Volume { .. }));
        for (i, c) in batch.into_iter().enumerate() {
            if matches!(c, MpdCtl::Volume { .. }) && Some(i) != last_vol {
                continue;
            }
            let mut run = |conn: &mut Conn| -> Result<()> {
                match &c {
                    MpdCtl::Play { url } => {
                        if let Some(id) = our_id.take() {
                            let _ = conn.cmd(&format!("deleteid {id}"));
                        }
                        let res = conn.cmd(&format!("addid {}", quote(url)))?;
                        let id = field(&res, "Id").ok_or_else(|| anyhow!("addid returned no Id"))?.to_string();
                        conn.cmd(&format!("playid {id}"))?;
                        tracing::info!("{name}: playing {url}");
                        *current.lock() = Some(id.clone());
                        our_id = Some(id);
                    }
                    MpdCtl::Stop => {
                        *current.lock() = None;
                        if let Some(id) = our_id.take() {
                            // Only stop if our entry is still what's playing.
                            let st = conn.cmd("status")?;
                            if field(&st, "songid") == Some(id.as_str()) {
                                conn.cmd("stop")?;
                            }
                            let _ = conn.cmd(&format!("deleteid {id}"));
                        }
                    }
                    MpdCtl::Volume { volume, muted } => {
                        conn.cmd(&format!("setvol {}", if *muted { 0 } else { (*volume).min(100) }))?;
                    }
                }
                Ok(())
            };
            // One retry on a fresh connection: MPD drops idle clients after connection_timeout.
            for attempt in 0..2 {
                if conn.is_none() {
                    match Conn::open(addr, password) {
                        Ok(c) => conn = Some(c),
                        Err(e) => {
                            tracing::warn!("{name}: {e:#}");
                            break;
                        }
                    }
                }
                match run(conn.as_mut().unwrap()) {
                    Ok(()) => break,
                    Err(e) => {
                        conn = None;
                        if attempt == 1 {
                            tracing::warn!("{name}: {e:#}");
                        }
                    }
                }
            }
        }
    }
}

/// Reads the player's position about once a second while it plays Hearth's stream (group
/// sync: where the device really is). Ends when `stop` is set.
pub fn poll_position(player: Arc<MpdPlayer>, sync: Arc<crate::devsync::DevSync>, stop: Arc<std::sync::atomic::AtomicBool>) {
    use std::sync::atomic::Ordering;
    let name = format!("mpd-pos-{}", player.addr);
    let _ = std::thread::Builder::new().name(name).spawn(move || {
        let mut conn: Option<Conn> = None;
        let started = std::time::Instant::now();
        while !stop.load(Ordering::Relaxed) {
            // quicker at first, so the first numbers come soon
            let pause = if started.elapsed() < std::time::Duration::from_secs(5) { 250 } else { 1000 };
            std::thread::sleep(std::time::Duration::from_millis(pause));
            if stop.load(Ordering::Relaxed) {
                break;
            }
            if conn.is_none() {
                conn = Conn::open(player.addr, player.password.as_deref()).ok();
            }
            let Some(c) = conn.as_mut() else { continue };
            let sent = crate::clock::now_ns();
            let st = match c.cmd("status") {
                Ok(st) => st,
                Err(_) => {
                    conn = None;
                    continue;
                }
            };
            let recv = crate::clock::now_ns();
            let ours = player.current.lock().clone();
            let playing = field(&st, "state") == Some("play") && ours.is_some() && field(&st, "songid") == ours.as_deref();
            if let (true, Some(e)) = (playing, field(&st, "elapsed").and_then(|e| e.parse::<f64>().ok())) {
                sync.add_position(sent, recv, (e * 1e9) as i64);
            }
        }
        if let Some(mut c) = conn {
            let _ = c.cmd("close");
        }
    });
}

// ---------- discovery ----------

struct Candidate {
    /// Addresses to try, in order.
    addrs: Vec<SocketAddr>,
    /// Name from mDNS (or the configured host).
    name: String,
    password: Option<String>,
    registered: Option<(SocketAddr, String)>,
    failures: u32,
}

/// Player name from an mDNS instance like "Music Player @ hifiberrykeller" → "hifiberrykeller".
pub fn display_name(instance: &str) -> String {
    let n = instance.trim();
    match n.rsplit_once(" @ ") {
        Some((_, host)) if !host.trim().is_empty() => host.trim().to_string(),
        _ => n.to_string(),
    }
}

pub fn output_id_for(addr: &SocketAddr) -> String {
    let s = addr.to_string();
    format!("mpd:{}", s.chars().map(|c| if c.is_ascii_alphanumeric() || "-_.".contains(c) { c } else { '-' }).collect::<String>())
}

/// Parse a configured entry: "host", "host:port", or "password@host:port".
pub fn parse_host(entry: &str) -> Option<(String, u16, Option<String>)> {
    let (password, hostport) = match entry.trim().rsplit_once('@') {
        Some((pw, hp)) => (Some(pw.to_string()), hp),
        None => (None, entry.trim()),
    };
    if hostport.is_empty() {
        return None;
    }
    // [v6]:port, v6 without port, host:port, host
    if let Some(rest) = hostport.strip_prefix('[') {
        let (h, after) = rest.split_once(']')?;
        let port = after.strip_prefix(':').map(|p| p.parse().ok()).unwrap_or(Some(DEFAULT_PORT))?;
        return Some((h.to_string(), port, password));
    }
    match hostport.rsplit_once(':') {
        Some((h, p)) if !h.contains(':') => Some((h.to_string(), p.parse().ok()?, password)),
        _ => Some((hostport.to_string(), DEFAULT_PORT, password)),
    }
}

pub fn start(zones: Arc<ZoneManager>, hub: Arc<StreamHub>, http_port: u16, hosts: Vec<String>, mdns: bool) {
    let events = if mdns {
        match mdns_sd::ServiceDaemon::new().and_then(|d| {
            let rx = d.browse("_mpd._tcp.local.")?;
            Ok((d, rx))
        }) {
            Ok(x) => Some(x),
            Err(e) => {
                tracing::warn!("mDNS unavailable, MPD players must be listed in mpd_hosts: {e}");
                None
            }
        }
    } else {
        None
    };
    std::thread::Builder::new()
        .name("mpd-discovery".into())
        .spawn(move || {
            let _daemon = events.as_ref().map(|(d, _)| d.clone());
            let mut cands: HashMap<String, Candidate> = HashMap::new();
            for h in &hosts {
                let Some((host, port, password)) = parse_host(h) else {
                    tracing::warn!("mpd_hosts: can't parse {h:?}");
                    continue;
                };
                cands.insert(format!("cfg:{host}:{port}"), Candidate { addrs: Vec::new(), name: host.clone(), password, registered: None, failures: 0 });
            }
            let mut next_probe = Instant::now();
            loop {
                if Instant::now() >= next_probe {
                    // Re-resolve configured hosts each round (DHCP, DNS changes).
                    for h in &hosts {
                        if let Some((host, port, _)) = parse_host(h) {
                            if let Some(c) = cands.get_mut(&format!("cfg:{host}:{port}")) {
                                c.addrs = (host.as_str(), port).to_socket_addrs().map(|a| a.collect()).unwrap_or_default();
                            }
                        }
                    }
                    probe_all(&mut cands, &zones, &hub, http_port);
                    next_probe = Instant::now() + PROBE_EVERY;
                }
                let wait = next_probe.saturating_duration_since(Instant::now());
                let Some((_, rx)) = &events else {
                    std::thread::sleep(wait);
                    continue;
                };
                match rx.recv_timeout(wait) {
                    Ok(mdns_sd::ServiceEvent::ServiceResolved(info)) => {
                        let fullname = info.get_fullname().to_string();
                        let port = info.get_port();
                        // IPv4 first; skip container bridges announced by the device itself.
                        let mut ips: Vec<IpAddr> = info.get_addresses().iter().map(|a| a.to_ip_addr()).collect();
                        ips.sort_by_key(|ip| (!ip.is_ipv4(), is_bridge(ip), ip.to_string()));
                        let addrs: Vec<SocketAddr> = ips.into_iter().filter(|ip| !is_bridge(ip)).map(|ip| SocketAddr::new(ip, port)).collect();
                        let name = display_name(&mdns_sd::instance_name_unescaped(&fullname));
                        tracing::debug!("mDNS: MPD {name} at {addrs:?}");
                        // Same player also listed in mpd_hosts: keep the configured entry.
                        if cands.iter().any(|(k, c)| k.starts_with("cfg:") && c.addrs.iter().any(|a| addrs.contains(a))) {
                            continue;
                        }
                        let c = cands.entry(fullname).or_insert(Candidate { addrs: Vec::new(), name: name.clone(), password: None, registered: None, failures: 0 });
                        c.addrs = addrs;
                        c.name = name;
                        if c.registered.is_none() {
                            next_probe = Instant::now(); // register right away
                        }
                    }
                    Ok(mdns_sd::ServiceEvent::ServiceRemoved(_, fullname)) => {
                        // The next probe confirms; a missed mDNS packet shouldn't drop a zone.
                        tracing::debug!("mDNS: MPD {fullname} announced removal");
                        next_probe = Instant::now();
                    }
                    Ok(_) | Err(mdns_sd::RecvTimeoutError::Timeout) => {}
                    Err(mdns_sd::RecvTimeoutError::Disconnected) => {
                        tracing::warn!("mDNS browser stopped");
                        std::thread::sleep(wait);
                    }
                }
            }
        })
        .expect("spawn mpd discovery");
}

/// Docker/libvirt bridge addresses some devices announce alongside their LAN address.
fn is_bridge(ip: &IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let o = v4.octets();
            (o[0] == 172 && (17..=31).contains(&o[1]) && o[3] == 1) || (o[0] == 192 && o[1] == 168 && o[2] == 122)
        }
        IpAddr::V6(v6) => v6.is_loopback(),
    }
}

fn probe_all(cands: &mut HashMap<String, Candidate>, zones: &Arc<ZoneManager>, hub: &Arc<StreamHub>, http_port: u16) {
    let mut registered: Vec<SocketAddr> = cands.values().filter_map(|c| c.registered.as_ref().map(|(a, _)| *a)).collect();
    for c in cands.values_mut() {
        let mut ok = None;
        // A registered player is probed at its known address first.
        let order: Vec<SocketAddr> = c.registered.iter().map(|(a, _)| *a).chain(c.addrs.iter().copied()).collect();
        for addr in order {
            match probe(addr, c.password.as_deref()) {
                Ok(p) => {
                    ok = Some((addr, p));
                    break;
                }
                Err(e) => tracing::debug!("MPD probe {addr}: {e:#}"),
            }
        }
        match (ok, &c.registered) {
            (Some((addr, _)), Some((reg, _))) if addr == *reg => c.failures = 0,
            (Some((addr, p)), _) => {
                if let Some((_, id)) = c.registered.take() {
                    zones.remove_output(&id);
                }
                if registered.contains(&addr) {
                    continue; // already registered via another entry
                }
                match register(&c.name, addr, c.password.clone(), &p, zones, hub, http_port) {
                    Ok(id) => {
                        c.registered = Some((addr, id));
                        c.failures = 0;
                        registered.push(addr);
                    }
                    Err(e) => tracing::warn!("MPD player {} at {addr}: {e:#}", c.name),
                }
            }
            (None, Some(_)) => {
                c.failures += 1;
                if c.failures >= MAX_FAILURES {
                    let (addr, id) = c.registered.take().unwrap();
                    tracing::info!("MPD player gone: {} at {addr}", c.name);
                    zones.remove_output(&id);
                    registered.retain(|a| *a != addr);
                }
            }
            (None, None) => {}
        }
    }
    // mDNS entries that are gone and not registered can be forgotten.
    cands.retain(|k, c| k.starts_with("cfg:") || c.registered.is_some() || !c.addrs.is_empty());
}

fn register(
    name: &str,
    addr: SocketAddr,
    password: Option<String>,
    p: &Probe,
    zones: &Arc<ZoneManager>,
    hub: &Arc<StreamHub>,
    http_port: u16,
) -> Result<String> {
    let host = crate::upnp::local_ip_for(addr.ip()).ok_or_else(|| anyhow!("no route to {}", addr.ip()))?;
    let base_url = match host {
        IpAddr::V4(v4) => format!("http://{v4}:{http_port}"),
        IpAddr::V6(v6) => format!("http://[{v6}]:{http_port}"),
    };
    let model = Some(match &p.output_name {
        Some(o) => format!("{o} · MPD {}", p.version),
        None => format!("MPD {}", p.version),
    });
    tracing::info!("MPD player found: {name} ({}) at {addr}{}", model.as_deref().unwrap_or(""), if p.volume.is_none() { ", no mixer" } else { "" });
    let id = output_id_for(&addr);
    let player = MpdPlayer::spawn(name.to_string(), addr, password, hub.clone(), base_url);
    let has_mixer = p.volume.is_some();
    let vol_player = player.clone();
    let sink_player = player.clone();
    let output = Output::new_device(
        id.clone(),
        name.to_string(),
        OutputKind::Mpd,
        model,
        p.volume.unwrap_or(100),
        Box::new(move |volume, muted| {
            if has_mixer {
                vol_player.send(MpdCtl::Volume { volume, muted });
            }
        }),
        Box::new(move || Ok(Box::new(MpdSink::new(sink_player.clone())) as Box<dyn Sink>)),
        Some(player as Arc<dyn std::any::Any + Send + Sync>),
    );
    zones.add_output(output);
    Ok(id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_hosts() {
        assert_eq!(display_name("Music Player @ hifiberrykeller"), "hifiberrykeller");
        assert_eq!(display_name("Living Room"), "Living Room");
        assert_eq!(parse_host("10.0.0.5"), Some(("10.0.0.5".into(), 6600, None)));
        assert_eq!(parse_host("box.local:6601"), Some(("box.local".into(), 6601, None)));
        assert_eq!(parse_host("pw@box:6600"), Some(("box".into(), 6600, Some("pw".into()))));
        assert_eq!(parse_host("[fe80::1]:6600"), Some(("fe80::1".into(), 6600, None)));
        assert_eq!(parse_host("fe80::1"), Some(("fe80::1".into(), 6600, None)));
        assert_eq!(quote(r#"a "b" \c"#), r#""a \"b\" \\c""#);
        assert!(is_bridge(&"172.17.0.1".parse().unwrap()));
        assert!(!is_bridge(&"192.168.43.47".parse().unwrap()));
        assert_eq!(output_id_for(&"192.168.43.47:6600".parse().unwrap()), "mpd:192.168.43.47-6600");
    }
}
