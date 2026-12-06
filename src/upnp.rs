//! UPnP/DLNA media renderers (including Sonos): SSDP discovery, device descriptions, SOAP
//! control. Each renderer found becomes an output; audio reaches it as a live HTTP stream
//! (see [`crate::stream`] and [`crate::output::upnp`]).

use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr, UdpSocket};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use crossbeam_channel::{Receiver, Sender, unbounded};

use crate::output::upnp::UpnpSink;
use crate::output::{Output, OutputKind, Sink};
use crate::stream::StreamHub;
use crate::zone::ZoneManager;

const SSDP_ADDR: &str = "239.255.255.250:1900";
const SEARCH_TARGETS: &[&str] = &["urn:schemas-upnp-org:device:MediaRenderer:1"];
const SCAN_EVERY: Duration = Duration::from_secs(30);
/// Forget a renderer that hasn't answered for this long.
const EXPIRE_AFTER: Duration = Duration::from_secs(100);

#[derive(Debug, Clone)]
pub struct Service {
    pub service_type: String,
    pub control_url: String,
}

#[derive(Debug, Clone)]
pub struct Renderer {
    /// Root device UDN without the `uuid:` prefix.
    pub udn: String,
    pub name: String,
    pub manufacturer: String,
    pub model: String,
    pub ip: IpAddr,
    pub av_transport: Service,
    pub rendering: Option<Service>,
    pub is_sonos: bool,
    /// Sonos ZoneGroupTopology service (root device).
    pub topology: Option<Service>,
    /// Sonos S2 platform (`SWGen="2"`): accepts 24-bit streams.
    pub supports_24bit: bool,
    /// RINCON id of this player's group coordinator at discovery time.
    pub coordinator: Option<String>,
    /// Model reported as a soundbar (poor choice as group coordinator).
    pub is_soundbar: bool,
    /// Sonos DeviceProperties service (stereo pairing).
    pub device_props: Option<Service>,
}

impl Renderer {
    /// Highest sample rate we send. Sonos plays WAV up to 48 kHz.
    pub fn max_rate(&self) -> u32 {
        if self.is_sonos { 48_000 } else { 192_000 }
    }
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(5))).http_status_as_error(false).build().into()
}

// ---------- SSDP ----------

fn ssdp_search() -> Result<Vec<String>> {
    let sock = UdpSocket::bind("0.0.0.0:0")?;
    sock.set_multicast_ttl_v4(2)?;
    sock.set_read_timeout(Some(Duration::from_millis(300)))?;
    for st in SEARCH_TARGETS {
        let msg = format!("M-SEARCH * HTTP/1.1\r\nHOST: {SSDP_ADDR}\r\nMAN: \"ssdp:discover\"\r\nMX: 2\r\nST: {st}\r\n\r\n");
        for _ in 0..2 {
            sock.send_to(msg.as_bytes(), SSDP_ADDR)?;
        }
    }
    let mut locations = Vec::new();
    let deadline = Instant::now() + Duration::from_millis(3000);
    let mut buf = [0u8; 4096];
    while Instant::now() < deadline {
        let Ok((n, _)) = sock.recv_from(&mut buf) else { continue };
        let text = String::from_utf8_lossy(&buf[..n]);
        for line in text.lines() {
            if let Some((k, v)) = line.split_once(':') {
                if k.trim().eq_ignore_ascii_case("location") {
                    let loc = v.trim().to_string();
                    if !locations.contains(&loc) {
                        locations.push(loc);
                    }
                }
            }
        }
    }
    Ok(locations)
}

// ---------- device description ----------

fn child_text<'a>(node: roxmltree::Node<'a, 'a>, name: &str) -> Option<&'a str> {
    node.children().find(|c| c.has_tag_name(name)).and_then(|c| c.text()).map(str::trim)
}

fn join_url(base: &str, url: &str) -> String {
    if url.starts_with("http://") || url.starts_with("https://") {
        url.to_string()
    } else if let Some(stripped) = url.strip_prefix('/') {
        format!("{}/{stripped}", base.trim_end_matches('/'))
    } else {
        format!("{}/{url}", base.trim_end_matches('/'))
    }
}

/// `scheme://host:port` of a URL.
fn origin(url: &str) -> Option<&str> {
    let after = url.find("://")? + 3;
    let end = url[after..].find('/').map(|i| after + i).unwrap_or(url.len());
    Some(&url[..end])
}

fn host_ip(url: &str) -> Option<IpAddr> {
    let o = origin(url)?;
    let hostport = o.split("://").nth(1)?;
    let host = hostport.rsplit_once(':').map(|(h, _)| h).unwrap_or(hostport);
    host.trim_matches(|c| c == '[' || c == ']').parse().ok()
}

pub fn parse_description(location: &str, xml: &str) -> Result<Renderer> {
    let doc = roxmltree::Document::parse(xml).context("bad device description XML")?;
    let root = doc.root_element();
    let base = child_text(root, "URLBase").map(str::to_string).or_else(|| origin(location).map(str::to_string)).ok_or_else(|| anyhow!("no base URL"))?;
    let root_dev = root.children().find(|c| c.has_tag_name("device")).ok_or_else(|| anyhow!("no device"))?;
    let renderer =
        root.descendants().find(|d| d.has_tag_name("device") && child_text(*d, "deviceType").is_some_and(|t| t.contains(":MediaRenderer:"))).ok_or_else(|| anyhow!("not a media renderer"))?;

    let services: Vec<Service> = renderer
        .children()
        .filter(|c| c.has_tag_name("serviceList"))
        .flat_map(|l| l.children().filter(|s| s.has_tag_name("service")))
        .filter_map(|s| Some(Service { service_type: child_text(s, "serviceType")?.to_string(), control_url: join_url(&base, child_text(s, "controlURL")?) }))
        .collect();
    let find = |kind: &str| services.iter().find(|s| s.service_type.contains(kind)).cloned();
    let root_services: Vec<Service> = root_dev
        .children()
        .filter(|c| c.has_tag_name("serviceList"))
        .flat_map(|l| l.children().filter(|s| s.has_tag_name("service")))
        .filter_map(|s| Some(Service { service_type: child_text(s, "serviceType")?.to_string(), control_url: join_url(&base, child_text(s, "controlURL")?) }))
        .collect();
    let topology = root_services.iter().find(|s| s.service_type.contains(":ZoneGroupTopology:")).cloned();
    let device_props = root_services.iter().find(|s| s.service_type.contains(":DeviceProperties:")).cloned();
    let av_transport = find(":AVTransport:").ok_or_else(|| anyhow!("no AVTransport service"))?;

    let pick = |name: &str| child_text(renderer, name).or_else(|| child_text(root_dev, name)).unwrap_or("").to_string();
    let manufacturer = pick("manufacturer");
    let model = pick("modelName");
    let is_soundbar = ["playbar", "playbase", "beam", "arc", "ray"].iter().any(|m| model.to_lowercase().contains(m));
    let is_sonos = manufacturer.to_lowercase().contains("sonos");
    let friendly = pick("friendlyName");
    // Sonos names its root device "<ip> - <model>"; the room name is what people know.
    let name = child_text(root_dev, "roomName").filter(|s| !s.is_empty()).map(str::to_string).unwrap_or_else(|| friendly.clone());
    let udn = child_text(root_dev, "UDN").unwrap_or("").trim_start_matches("uuid:").to_string();
    if udn.is_empty() {
        bail!("device has no UDN");
    }
    Ok(Renderer {
        udn,
        name: if name.is_empty() { model.clone() } else { name },
        manufacturer,
        model,
        ip: host_ip(&av_transport.control_url).or_else(|| host_ip(location)).ok_or_else(|| anyhow!("no device IP"))?,
        rendering: find(":RenderingControl:"),
        av_transport,
        is_soundbar,
        topology: if is_sonos { topology } else { None },
        device_props: if is_sonos { device_props } else { None },
        supports_24bit: false,
        coordinator: None,
        is_sonos,
    })
}

// ---------- SOAP ----------

pub fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&apos;")
}

pub fn soap(svc: &Service, action: &str, args: &[(&str, &str)]) -> Result<String> {
    let mut body = String::new();
    for (k, v) in args {
        body.push_str(&format!("<{k}>{}</{k}>", xml_escape(v)));
    }
    let envelope = format!(
        r#"<?xml version="1.0" encoding="utf-8"?><s:Envelope xmlns:s="http://schemas.xmlsoap.org/soap/envelope/" s:encodingStyle="http://schemas.xmlsoap.org/soap/encoding/"><s:Body><u:{action} xmlns:u="{st}">{body}</u:{action}></s:Body></s:Envelope>"#,
        st = svc.service_type
    );
    let mut res = agent()
        .post(&svc.control_url)
        .header("Content-Type", "text/xml; charset=\"utf-8\"")
        .header("SOAPACTION", format!("\"{}#{action}\"", svc.service_type))
        .send(envelope)
        .with_context(|| format!("{action} request"))?;
    let status = res.status();
    let text = res.body_mut().read_to_string().unwrap_or_default();
    if !status.is_success() {
        let detail = roxmltree::Document::parse(&text)
            .ok()
            .and_then(|d| {
                let code = d.descendants().find(|n| n.has_tag_name("errorCode")).and_then(|n| n.text()).map(str::to_string);
                let desc = d.descendants().find(|n| n.has_tag_name("errorDescription")).and_then(|n| n.text()).map(str::to_string);
                code.map(|c| format!("UPnP error {c}{}", desc.map(|d| format!(": {d}")).unwrap_or_default()))
            })
            .unwrap_or_else(|| format!("HTTP {status}"));
        bail!("{action} failed: {detail}");
    }
    Ok(text)
}

fn response_value(xml: &str, name: &str) -> Option<String> {
    roxmltree::Document::parse(xml).ok()?.descendants().find(|n| n.has_tag_name(name)).and_then(|n| n.text()).map(str::to_string)
}

/// One player in a Sonos household, from `GetZoneGroupState`.
#[derive(Debug, Clone)]
pub struct Member {
    pub uuid: String,
    pub zone_name: String,
    pub location: String,
    /// Bonded satellite, sub, or second speaker of a stereo pair: not separately addressable.
    pub invisible: bool,
    pub swgen2: bool,
    pub coordinator: String,
    /// Stereo pair / home-theatre channel assignment, e.g. `RINCON_A:LF,LF;RINCON_B:RF,RF`.
    pub channel_map: Option<String>,
}

/// Players of a stereo pair from a `ChannelMapSet`: `(left uuid, right uuid)`.
pub fn stereo_pair(channel_map: &str) -> Option<(String, String)> {
    let mut left = None;
    let mut right = None;
    for entry in channel_map.split(';') {
        let (uuid, ch) = entry.split_once(':')?;
        match ch {
            "LF,LF" => left = Some(uuid.to_string()),
            "RF,RF" => right = Some(uuid.to_string()),
            _ => return None, // home theatre / sub layouts aren't stereo pairs
        }
    }
    Some((left?, right?))
}

pub fn parse_zone_state(xml: &str) -> Vec<Member> {
    let Ok(doc) = roxmltree::Document::parse(xml) else { return Vec::new() };
    doc.descendants()
        .filter(|n| n.has_tag_name("ZoneGroupMember") || n.has_tag_name("Satellite"))
        .filter_map(|n| {
            let coordinator = n.ancestors().find(|a| a.has_tag_name("ZoneGroup"))?.attribute("Coordinator")?.to_string();
            Some(Member {
                uuid: n.attribute("UUID")?.to_string(),
                zone_name: n.attribute("ZoneName").unwrap_or("").to_string(),
                location: n.attribute("Location").unwrap_or("").to_string(),
                invisible: n.has_tag_name("Satellite") || n.attribute("Invisible") == Some("1"),
                swgen2: n.attribute("SWGen") == Some("2"),
                channel_map: n.attribute("ChannelMapSet").filter(|s| !s.is_empty()).map(str::to_string),
                coordinator,
            })
        })
        .collect()
}

pub fn zone_state(topology: &Service) -> Result<Vec<Member>> {
    let xml = soap(topology, "GetZoneGroupState", &[("InstanceID", "0")])?;
    let state = response_value(&xml, "ZoneGroupState").ok_or_else(|| anyhow!("no ZoneGroupState"))?;
    Ok(parse_zone_state(&state))
}

/// Zone state across all Sonos households on the network. Each player only reports its own
/// household, so query one player per household (skipping players already covered).
pub fn merged_zone_state(players: &[(String, Service)]) -> Vec<Member> {
    let mut all: Vec<Member> = Vec::new();
    for (udn, topo) in players {
        if all.iter().any(|m| &m.uuid == udn) {
            continue;
        }
        match zone_state(topo) {
            Ok(members) => all.extend(members.into_iter().filter(|m| !all.iter().any(|a| a.uuid == m.uuid)).collect::<Vec<_>>()),
            Err(e) => tracing::debug!("zone state from {udn}: {e:#}"),
        }
    }
    all
}

/// AVTransport of a Sonos player known only by its description `Location` (Sonos convention).
fn sonos_av_transport(location: &str) -> Option<Service> {
    Some(Service { service_type: "urn:schemas-upnp-org:service:AVTransport:1".into(), control_url: format!("{}/MediaRenderer/AVTransport/Control", origin(location)?) })
}

fn didl(title: &str, url: &str) -> String {
    format!(
        r#"<DIDL-Lite xmlns="urn:schemas-upnp-org:metadata-1-0/DIDL-Lite/" xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:upnp="urn:schemas-upnp-org:metadata-1-0/upnp/"><item id="hearth" parentID="0" restricted="1"><dc:title>{}</dc:title><upnp:class>object.item.audioItem.musicTrack</upnp:class><res protocolInfo="http-get:*:audio/wav:DLNA.ORG_OP=00;DLNA.ORG_CI=0;DLNA.ORG_FLAGS=01700000000000000000000000000000">{}</res></item></DIDL-Lite>"#,
        xml_escape(title),
        xml_escape(url)
    )
}

// ---------- per-device control thread ----------

pub enum Ctl {
    Play {
        url: String,
        title: String,
    },
    /// Sonos: play `url` on this player as group coordinator, join `followers` to it with
    /// `x-rincon:`, and first release any other speakers grouped with it.
    PlayGroup {
        url: String,
        title: String,
        followers: Vec<Renderer>,
    },
    /// Sonos: leave whatever group this player is in.
    Standalone,
    /// Sonos: play a music-service item (TIDAL) from the speaker's own queue, using the
    /// account linked in the Sonos app. `metadata` holds alternatives tried in order.
    PlayQueue {
        enqueue_uri: String,
        metadata: Vec<String>,
        start_track: u32,
        followers: Vec<Renderer>,
    },
    /// Transport action on the speaker's own playback: "Play", "Pause", "Next", "Previous".
    Transport(&'static str),
    /// Seek within the current track of the speaker's own playback.
    SeekTo {
        secs: u64,
    },
    /// Jump to a track of the speaker's queue (1-based) and play.
    JumpTo {
        track: u32,
    },
    Stop,
    Volume {
        volume: u32,
        muted: bool,
    },
}

/// Serializes SOAP commands to one renderer so they arrive in order without blocking the
/// player or the API.
pub struct Controller {
    pub renderer: Renderer,
    /// Where this renderer's streams are published, and the URL base it reaches us on.
    pub hub: Arc<StreamHub>,
    pub base_url: String,
    tx: Sender<Ctl>,
}

impl Controller {
    pub fn spawn(renderer: Renderer, hub: Arc<StreamHub>, base_url: String) -> Arc<Self> {
        let (tx, rx) = unbounded();
        let r = renderer.clone();
        std::thread::Builder::new().name(format!("upnp-{}", renderer.name)).spawn(move || control_loop(r, rx)).expect("spawn upnp control thread");
        Arc::new(Self { renderer, hub, base_url, tx })
    }

    pub fn send(&self, c: Ctl) {
        let _ = self.tx.send(c);
    }
}

fn control_loop(r: Renderer, rx: Receiver<Ctl>) {
    while let Ok(mut cmd) = rx.recv() {
        // Collapse a burst of volume changes (slider drags) into the latest one.
        if matches!(cmd, Ctl::Volume { .. }) {
            while let Ok(next) = rx.try_recv() {
                if matches!(next, Ctl::Volume { .. }) {
                    cmd = next;
                } else {
                    run(&r, cmd);
                    cmd = next;
                    break;
                }
            }
        }
        run(&r, cmd);
    }
}

fn run(r: &Renderer, cmd: Ctl) {
    let res = match cmd {
        Ctl::Play { url, title } => {
            let meta = didl(&title, &url);
            soap(&r.av_transport, "SetAVTransportURI", &[("InstanceID", "0"), ("CurrentURI", &url), ("CurrentURIMetaData", &meta)])
                .and_then(|_| soap(&r.av_transport, "Play", &[("InstanceID", "0"), ("Speed", "1")]))
                .map(|_| tracing::info!("{}: playing {url}", r.name))
        }
        Ctl::PlayGroup { url, title, followers } => play_group(r, &url, &title, &followers),
        Ctl::PlayQueue { enqueue_uri, metadata, start_track, followers } => play_queue(r, &enqueue_uri, &metadata, start_track, &followers),
        Ctl::Transport(action) => {
            let args: &[(&str, &str)] = if action == "Play" { &[("InstanceID", "0"), ("Speed", "1")] } else { &[("InstanceID", "0")] };
            soap(&r.av_transport, action, args).map(|_| ())
        }
        Ctl::SeekTo { secs } => {
            let t = format!("{}:{:02}:{:02}", secs / 3600, secs / 60 % 60, secs % 60);
            soap(&r.av_transport, "Seek", &[("InstanceID", "0"), ("Unit", "REL_TIME"), ("Target", &t)]).map(|_| ())
        }
        Ctl::JumpTo { track } => soap(&r.av_transport, "Seek", &[("InstanceID", "0"), ("Unit", "TRACK_NR"), ("Target", &track.to_string())])
            .and_then(|_| soap(&r.av_transport, "Play", &[("InstanceID", "0"), ("Speed", "1")]))
            .map(|_| ()),
        Ctl::Standalone => soap(&r.av_transport, "BecomeCoordinatorOfStandaloneGroup", &[("InstanceID", "0")]).map(|_| tracing::info!("{}: now standalone", r.name)),
        Ctl::Stop => soap(&r.av_transport, "Stop", &[("InstanceID", "0")]).map(|_| ()),
        Ctl::Volume { volume, muted } => match &r.rendering {
            Some(rc) => soap(rc, "SetVolume", &[("InstanceID", "0"), ("Channel", "Master"), ("DesiredVolume", &volume.to_string())])
                .and_then(|_| soap(rc, "SetMute", &[("InstanceID", "0"), ("Channel", "Master"), ("DesiredMute", if muted { "1" } else { "0" })]))
                .map(|_| ()),
            None => Ok(()),
        },
    };
    if let Err(e) = res {
        // Stop on an already stopped Sonos returns error 701; not worth a warning.
        let msg = format!("{e:#}");
        if msg.contains("Stop failed") {
            tracing::debug!("{}: {msg}", r.name);
        } else {
            tracing::warn!("{}: {msg}", r.name);
        }
    }
}

/// Release speakers grouped with this one (in the Sonos app) that aren't part of the zone;
/// otherwise they'd play along.
fn release_strays(r: &Renderer, followers: &[Renderer]) {
    if let Some(topo) = &r.topology {
        match zone_state(topo) {
            Ok(members) => {
                for m in members.iter().filter(|m| m.coordinator == r.udn && m.uuid != r.udn && !m.invisible && !followers.iter().any(|f| f.udn == m.uuid)) {
                    if let Some(av) = sonos_av_transport(&m.location) {
                        match soap(&av, "BecomeCoordinatorOfStandaloneGroup", &[("InstanceID", "0")]) {
                            Ok(_) => tracing::info!("{}: released {} from its group", r.name, m.zone_name),
                            Err(e) => tracing::warn!("{}: releasing {}: {e:#}", r.name, m.zone_name),
                        }
                    }
                }
            }
            Err(e) => tracing::debug!("{}: zone state unavailable: {e:#}", r.name),
        }
    }
}

fn join_followers(r: &Renderer, followers: &[Renderer]) {
    let join = format!("x-rincon:{}", r.udn);
    for f in followers {
        match soap(&f.av_transport, "SetAVTransportURI", &[("InstanceID", "0"), ("CurrentURI", &join), ("CurrentURIMetaData", "")]) {
            Ok(_) => tracing::info!("{}: joined {}'s group", f.name, r.name),
            Err(e) => tracing::warn!("{}: joining {}: {e:#}", f.name, r.name),
        }
    }
}

fn play_queue(r: &Renderer, enqueue_uri: &str, metadata: &[String], start_track: u32, followers: &[Renderer]) -> Result<()> {
    release_strays(r, followers);
    soap(&r.av_transport, "RemoveAllTracksFromQueue", &[("InstanceID", "0")])?;
    let mut last_err = None;
    let mut added = false;
    for meta in metadata {
        match soap(
            &r.av_transport,
            "AddURIToQueue",
            &[("InstanceID", "0"), ("EnqueuedURI", enqueue_uri), ("EnqueuedURIMetaData", meta), ("DesiredFirstTrackNumberEnqueued", "0"), ("EnqueueAsNext", "0")],
        ) {
            Ok(_) => {
                added = true;
                break;
            }
            Err(e) => last_err = Some(e),
        }
    }
    if !added {
        let e = last_err.unwrap_or_else(|| anyhow!("nothing to enqueue"));
        bail!("the speaker couldn't add this item (is the service linked in the Sonos app?): {e:#}");
    }
    let queue = format!("x-rincon-queue:{}#0", r.udn);
    soap(&r.av_transport, "SetAVTransportURI", &[("InstanceID", "0"), ("CurrentURI", &queue), ("CurrentURIMetaData", "")])?;
    join_followers(r, followers);
    if start_track > 1 {
        soap(&r.av_transport, "Seek", &[("InstanceID", "0"), ("Unit", "TRACK_NR"), ("Target", &start_track.to_string())])?;
    }
    soap(&r.av_transport, "Play", &[("InstanceID", "0"), ("Speed", "1")])?;
    tracing::info!("{}: playing {enqueue_uri} from its own queue ({} speaker(s))", r.name, followers.len() + 1);
    Ok(())
}

/// What the speaker reports about its own playback.
#[derive(Debug, Clone, Default)]
pub struct PositionInfo {
    pub track: u32,
    pub duration_ms: u64,
    pub position_ms: u64,
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub art: Option<String>,
    /// PLAYING, PAUSED_PLAYBACK, STOPPED, TRANSITIONING
    pub transport: String,
    /// Current transport URI (the speaker's queue while it plays a service item).
    pub media_uri: String,
}

fn hms_ms(s: &str) -> u64 {
    let parts: Vec<u64> = s.split(':').map(|p| p.split('.').next().unwrap_or("0").parse().unwrap_or(0)).collect();
    match parts.as_slice() {
        [h, m, s] => (h * 3600 + m * 60 + s) * 1000,
        [m, s] => (m * 60 + s) * 1000,
        _ => 0,
    }
}

pub fn parse_track_meta(didl: &str, origin_url: &str) -> (Option<String>, Option<String>, Option<String>, Option<String>) {
    let Ok(doc) = roxmltree::Document::parse(didl) else { return (None, None, None, None) };
    let text = |name: &str| doc.descendants().find(|n| n.has_tag_name(name)).and_then(|n| n.text()).map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
    let art = text("albumArtURI").map(|a| if a.starts_with('/') { format!("{origin_url}{a}") } else { a });
    (text("title"), text("creator"), text("album"), art)
}

/// `RelTime` as milliseconds, and whether it had a fraction ("0:01:02.345") or whole seconds.
pub fn rel_time_ms(s: &str) -> Option<(u64, bool)> {
    let (whole, frac) = s.trim().split_once('.').map_or((s.trim(), None), |(a, b)| (a, Some(b)));
    let parts: Vec<u64> = whole.split(':').map(|p| p.parse().ok()).collect::<Option<_>>()?;
    let secs = match parts.as_slice() {
        [h, m, s] => h * 3600 + m * 60 + s,
        [m, s] => m * 60 + s,
        _ => return None,
    };
    let ms = frac.filter(|f| !f.is_empty() && f.chars().all(|c| c.is_ascii_digit())).map(|f| {
        let f = &f[..f.len().min(3)];
        f.parse::<u64>().unwrap_or(0) * 10u64.pow(3 - f.len() as u32)
    });
    Some((secs * 1000 + ms.unwrap_or(0), ms.is_some()))
}

impl Controller {
    /// Only the playback position (one SOAP request, for timing): ms and whether it had a
    /// fraction of a second.
    pub fn rel_time(&self) -> Result<(u64, bool)> {
        let pos = soap(&self.renderer.av_transport, "GetPositionInfo", &[("InstanceID", "0")])?;
        response_value(&pos, "RelTime").as_deref().and_then(rel_time_ms).ok_or_else(|| anyhow::anyhow!("no RelTime"))
    }

    /// The speaker's transport state and the URI it is set to (two short SOAP requests), for
    /// noticing that it stopped playing Hearth's stream on its own.
    pub fn transport_and_uri(&self) -> Result<(String, String)> {
        let av = &self.renderer.av_transport;
        let tr = soap(av, "GetTransportInfo", &[("InstanceID", "0")])?;
        let media = soap(av, "GetMediaInfo", &[("InstanceID", "0")])?;
        Ok((response_value(&tr, "CurrentTransportState").unwrap_or_default(), response_value(&media, "CurrentURI").unwrap_or_default()))
    }

    /// Poll the speaker's own playback state (blocking SOAP; a few ms on a LAN).
    pub fn position(&self) -> Result<PositionInfo> {
        let av = &self.renderer.av_transport;
        let pos = soap(av, "GetPositionInfo", &[("InstanceID", "0")])?;
        let tr = soap(av, "GetTransportInfo", &[("InstanceID", "0")])?;
        let media = soap(av, "GetMediaInfo", &[("InstanceID", "0")])?;
        let origin = origin(&av.control_url).unwrap_or("").to_string();
        let meta = response_value(&pos, "TrackMetaData").unwrap_or_default();
        let (title, artist, album, art) = parse_track_meta(&meta, &origin);
        Ok(PositionInfo {
            track: response_value(&pos, "Track").and_then(|t| t.parse().ok()).unwrap_or(0),
            duration_ms: response_value(&pos, "TrackDuration").map(|d| hms_ms(&d)).unwrap_or(0),
            position_ms: response_value(&pos, "RelTime").map(|d| hms_ms(&d)).unwrap_or(0),
            title,
            artist,
            album,
            art,
            transport: response_value(&tr, "CurrentTransportState").unwrap_or_default(),
            media_uri: response_value(&media, "CurrentURI").unwrap_or_default(),
        })
    }
}

/// Sonos music-service enqueue spec for a TIDAL album or track (see SoCo's "share link"
/// plugin for the URI conventions). Returns (enqueue URI, metadata variants). Spotify plays
/// through Hearth's own Spotify Connect devices instead (`crate::spotify`).
pub fn service_enqueue(service: &str, kind: &str, id: &str, title: &str) -> Option<(String, Vec<String>)> {
    // (item id prefix, enqueue prefix, upnp class)
    let (key, prefix, class) = match kind {
        "album" => ("00040000", "x-rincon-cpcontainer:1004206c", "object.container.album.musicAlbum"),
        "track" => ("00032020", "", "object.item.audioItem.musicTrack"),
        _ => return None,
    };
    let (encoded, service_numbers): (String, &[u32]) = match service {
        "tidal" => (format!("{kind}%2f{id}"), &[44551]),
        _ => return None,
    };
    let metas = service_numbers
        .iter()
        .map(|sn| {
            format!(
                r#"<DIDL-Lite xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:upnp="urn:schemas-upnp-org:metadata-1-0/upnp/" xmlns:r="urn:schemas-rinconnetworks-com:metadata-1-0/" xmlns="urn:schemas-upnp-org:metadata-1-0/DIDL-Lite/"><item id="{key}{encoded}" parentID="-1" restricted="true"><dc:title>{}</dc:title><upnp:class>{class}</upnp:class><desc id="cdudn" nameSpace="urn:schemas-rinconnetworks-com:metadata-1-0/">SA_RINCON{sn}_X_#Svc{sn}-0-Token</desc></item></DIDL-Lite>"#,
                xml_escape(title)
            )
        })
        .collect();
    Some((format!("{prefix}{encoded}"), metas))
}

fn play_group(r: &Renderer, url: &str, title: &str, followers: &[Renderer]) -> Result<()> {
    release_strays(r, followers);
    let meta = didl(title, url);
    soap(&r.av_transport, "SetAVTransportURI", &[("InstanceID", "0"), ("CurrentURI", url), ("CurrentURIMetaData", &meta)])?;
    join_followers(r, followers);
    soap(&r.av_transport, "Play", &[("InstanceID", "0"), ("Speed", "1")])?;
    tracing::info!("{}: playing {url} as coordinator of {} speaker(s)", r.name, followers.len() + 1);
    Ok(())
}

fn get_volume(r: &Renderer) -> Option<u32> {
    let rc = r.rendering.as_ref()?;
    let xml = soap(rc, "GetVolume", &[("InstanceID", "0"), ("Channel", "Master")]).ok()?;
    response_value(&xml, "CurrentVolume")?.parse().ok()
}

/// Local address this host uses to reach `ip` (what we put in stream URLs).
pub(crate) fn local_ip_for(ip: IpAddr) -> Option<IpAddr> {
    let sock = UdpSocket::bind(if ip.is_ipv4() { "0.0.0.0:0" } else { "[::]:0" }).ok()?;
    sock.connect(SocketAddr::new(ip, 1900)).ok()?;
    sock.local_addr().ok().map(|a| a.ip())
}

// ---------- discovery loop ----------

struct Known {
    location: String,
    output_id: String,
    last_seen: Instant,
    topology: Option<Service>,
}

/// Running discovery: lets the API trigger an immediate rescan and manage Sonos pairs.
pub struct Handle {
    zones: Arc<ZoneManager>,
    poke: Sender<()>,
}

/// `allow`: if not empty, only renderers at these addresses are used (tests, or to keep
/// Hearth away from some devices).
/// `fixed`: description URLs to use without SSDP (devices on other subnets, tests).
/// The running discovery's handle (for the plugin host: a Sonos pair's levels).
static HANDLE: std::sync::OnceLock<Arc<Handle>> = std::sync::OnceLock::new();

/// The handle of the running discovery, if `upnp` is on.
pub fn handle() -> Option<Arc<Handle>> {
    HANDLE.get().cloned()
}

pub fn start(zones: Arc<ZoneManager>, hub: Arc<StreamHub>, http_port: u16, allow: Vec<IpAddr>, fixed: Vec<String>) -> Arc<Handle> {
    let (poke, poked) = unbounded::<()>();
    let handle = Arc::new(Handle { zones: zones.clone(), poke });
    let _ = HANDLE.set(handle.clone());
    std::thread::Builder::new()
        .name("upnp-discovery".into())
        .spawn(move || {
            let mut known: HashMap<String, Known> = HashMap::new();
            let mut failed: HashMap<String, Instant> = HashMap::new();
            let mut probe: Vec<String> = Vec::new();
            loop {
                match ssdp_search() {
                    Ok(mut locations) => {
                        for f in &fixed {
                            if !locations.contains(f) {
                                locations.push(f.clone());
                            }
                        }
                        for p in probe.drain(..) {
                            if !locations.contains(&p) {
                                locations.push(p);
                            }
                        }
                        let mut i = 0;
                        while i < locations.len() {
                            let loc = locations[i].clone();
                            i += 1;
                            if let Some(k) = known.values_mut().find(|k| k.location == loc) {
                                k.last_seen = Instant::now();
                                continue;
                            }
                            // Don't hammer devices that aren't usable renderers.
                            if failed.get(&loc).is_some_and(|t| t.elapsed() < Duration::from_secs(600)) {
                                continue;
                            }
                            match register(&loc, &zones, &hub, http_port, &allow) {
                                Ok((udn, output_id, extra, topology)) => {
                                    for e in extra {
                                        if !locations.contains(&e) {
                                            tracing::debug!("probing {e} (from Sonos topology)");
                                            locations.push(e);
                                        }
                                    }
                                    if let Some(old) = known.insert(udn, Known { location: loc, output_id, last_seen: Instant::now(), topology }) {
                                        tracing::debug!("renderer moved from {}", old.location);
                                    }
                                }
                                Err(e) => {
                                    tracing::debug!("ignoring {loc}: {e:#}");
                                    failed.insert(loc, Instant::now());
                                }
                            }
                        }
                    }
                    Err(e) => tracing::warn!("SSDP search failed: {e:#}"),
                }
                known.retain(|udn, k| {
                    let alive = k.last_seen.elapsed() < EXPIRE_AFTER;
                    if !alive {
                        tracing::info!("renderer gone: {udn}");
                        zones.remove_output(&k.output_id);
                    }
                    alive
                });
                refresh_sonos(&zones, &mut known, &mut failed, &mut probe);
                if !probe.is_empty() {
                    continue; // players just became available again: register them right away
                }
                // Sleep until the next scan, or until the API asks for one (e.g. after pairing).
                let _ = poked.recv_timeout(SCAN_EVERY);
                while poked.try_recv().is_ok() {}
            }
        })
        .expect("spawn upnp discovery");
    handle
}

/// Re-read the Sonos layout: players that became bonded (stereo pair, surround) are removed,
/// players that became visible again are probed so they come back.
fn refresh_sonos(zones: &ZoneManager, known: &mut HashMap<String, Known>, failed: &mut HashMap<String, Instant>, probe: &mut Vec<String>) {
    let sources: Vec<(String, Service)> = known.iter().filter_map(|(udn, k)| Some((udn.clone(), k.topology.clone()?))).collect();
    let members = merged_zone_state(&sources);
    if members.is_empty() {
        return;
    }
    known.retain(|udn, k| {
        let bonded = members.iter().any(|m| &m.uuid == udn && m.invisible);
        if bonded {
            tracing::info!("Sonos player {udn} is now bonded (pair/surround); removing its zone");
            zones.remove_output(&k.output_id);
            failed.insert(k.location.clone(), Instant::now());
        }
        !bonded
    });
    for m in members.iter().filter(|m| !m.invisible && !m.location.is_empty()) {
        if !known.contains_key(&m.uuid) && failed.remove(&m.location).is_some() {
            tracing::info!("Sonos player {} ({}) is available again", m.zone_name, m.uuid);
            probe.push(m.location.clone());
        }
    }
}

// ---------- Sonos stereo pairs ----------

#[derive(Debug, Clone, serde::Serialize)]
pub struct SonosPlayer {
    pub uuid: String,
    pub name: String,
    pub model: Option<String>,
    /// Hearth output for this player (absent for bonded secondaries).
    pub output_id: Option<String>,
    pub visible: bool,
    pub s2: bool,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct SonosPair {
    pub name: String,
    pub left: String,
    pub right: String,
    /// Output that represents the pair in Hearth (the left speaker).
    pub output_id: Option<String>,
    /// Each side's level (0–100, Sonos' channel volumes LF and RF under the pair's volume);
    /// `None` when the speaker didn't say.
    pub levels: Option<PairLevels>,
}

/// The two sides of a stereo pair: how loud each plays under the pair's volume (100 = fully).
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct PairLevels {
    pub left: u8,
    pub right: u8,
}

fn channel_volume(rc: &Service, channel: &str) -> Option<u8> {
    let xml = soap(rc, "GetVolume", &[("InstanceID", "0"), ("Channel", channel)]).ok()?;
    response_value(&xml, "CurrentVolume")?.trim().parse::<u32>().ok().map(|v| v.min(100) as u8)
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct Household {
    pub players: Vec<SonosPlayer>,
    pub pairs: Vec<SonosPair>,
}

pub fn output_id_for(udn: &str) -> String {
    format!("upnp:{}", udn.chars().map(|c| if c.is_ascii_alphanumeric() || "-_.".contains(c) { c } else { '-' }).collect::<String>())
}

impl Handle {
    pub fn rescan(&self) {
        let _ = self.poke.send(());
    }

    fn sonos_controllers(&self) -> Vec<Arc<Controller>> {
        self.zones.output_entries().iter().filter_map(|e| self.zones.output(&e.info.id)).filter_map(|o| o.device.clone()?.downcast::<Controller>().ok()).filter(|c| c.renderer.is_sonos).collect()
    }

    fn controller_for(&self, output_id: &str) -> Result<Arc<Controller>> {
        let o = self.zones.output(output_id).ok_or_else(|| anyhow!("no such output: {output_id}"))?;
        o.device.clone().and_then(|d| d.downcast::<Controller>().ok()).filter(|c| c.renderer.is_sonos).ok_or_else(|| anyhow!("{} is not a Sonos speaker", o.name()))
    }

    /// Current Sonos layout: players and stereo pairs (blocking SOAP).
    pub fn household(&self) -> Result<Household> {
        let ctls = self.sonos_controllers();
        let sources: Vec<(String, Service)> = ctls.iter().filter_map(|c| Some((c.renderer.udn.clone(), c.renderer.topology.clone()?))).collect();
        if sources.is_empty() {
            bail!("no Sonos speakers found");
        }
        let members = merged_zone_state(&sources);
        let model_of = |uuid: &str| ctls.iter().find(|c| c.renderer.udn == uuid).map(|c| c.renderer.model.clone());
        let players = members
            .iter()
            .filter(|m| m.location.contains(':')) // real players (satellites included)
            .map(|m| SonosPlayer {
                uuid: m.uuid.clone(),
                name: m.zone_name.clone(),
                model: model_of(&m.uuid),
                output_id: self.zones.output(&output_id_for(&m.uuid)).map(|o| o.id.clone()),
                visible: !m.invisible,
                s2: m.swgen2,
            })
            .collect();
        let mut pairs: Vec<SonosPair> = Vec::new();
        for m in &members {
            if let Some((left, right)) = m.channel_map.as_deref().and_then(stereo_pair) {
                if !pairs.iter().any(|p| p.left == left) {
                    let levels = ctls.iter().find(|c| c.renderer.udn == left).and_then(|c| {
                        let rc = c.renderer.rendering.as_ref()?;
                        Some(PairLevels { left: channel_volume(rc, "LF")?, right: channel_volume(rc, "RF")? })
                    });
                    pairs.push(SonosPair { name: m.zone_name.clone(), output_id: self.zones.output(&output_id_for(&left)).map(|o| o.id.clone()), left, right, levels });
                }
            }
        }
        Ok(Household { players, pairs })
    }

    /// Bond two identical Sonos speakers into a stereo pair (left plays LF, right RF).
    pub fn create_pair(&self, left_output: &str, right_output: &str) -> Result<()> {
        if left_output == right_output {
            bail!("pick two different speakers");
        }
        let (l, r) = (self.controller_for(left_output)?, self.controller_for(right_output)?);
        if l.renderer.model != r.renderer.model {
            bail!("Sonos only pairs identical models ({} vs {})", l.renderer.model, r.renderer.model);
        }
        let hh = self.household()?;
        for c in [&l, &r] {
            if hh.pairs.iter().any(|p| p.left == c.renderer.udn || p.right == c.renderer.udn) {
                bail!("{} is already part of a stereo pair", c.renderer.name);
            }
        }
        let props = l.renderer.device_props.clone().ok_or_else(|| anyhow!("{} has no DeviceProperties service", l.renderer.name))?;
        let map = format!("{}:LF,LF;{}:RF,RF", l.renderer.udn, r.renderer.udn);
        soap(&props, "CreateStereoPair", &[("ChannelMapSet", &map)])?;
        tracing::info!("created stereo pair: {} (left) + {} (right)", l.renderer.name, r.renderer.name);
        self.rescan();
        Ok(())
    }

    /// The stereo pair `output_id` belongs to (with its levels), or None for a speaker that
    /// isn't in one (or isn't a Sonos speaker at all).
    pub fn pair_of(&self, output_id: &str) -> Result<Option<SonosPair>> {
        let Ok(c) = self.controller_for(output_id) else { return Ok(None) };
        let hh = self.household()?;
        Ok(hh.pairs.into_iter().find(|p| p.left == c.renderer.udn || p.right == c.renderer.udn))
    }

    /// Set how loud each side of the stereo pair that `output_id` belongs to plays, under the
    /// pair's volume (Sonos' channel volumes LF and RF, set on the left speaker, which leads
    /// the pair; the Sonos app's balance does the same).
    pub fn set_pair_levels(&self, output_id: &str, levels: PairLevels) -> Result<PairLevels> {
        if levels.left > 100 || levels.right > 100 {
            bail!("levels go from 0 to 100");
        }
        let c = self.controller_for(output_id)?;
        let hh = self.household()?;
        let pair = hh.pairs.iter().find(|p| p.left == c.renderer.udn || p.right == c.renderer.udn).ok_or_else(|| anyhow!("{} is not part of a stereo pair", c.renderer.name))?;
        let lead = self.sonos_controllers().into_iter().find(|x| x.renderer.udn == pair.left).ok_or_else(|| anyhow!("the left speaker of {} isn't reachable", pair.name))?;
        let rc = lead.renderer.rendering.clone().ok_or_else(|| anyhow!("{} has no RenderingControl service", lead.renderer.name))?;
        soap(&rc, "SetVolume", &[("InstanceID", "0"), ("Channel", "LF"), ("DesiredVolume", &levels.left.to_string())])?;
        soap(&rc, "SetVolume", &[("InstanceID", "0"), ("Channel", "RF"), ("DesiredVolume", &levels.right.to_string())])?;
        tracing::info!("stereo pair {}: left {} %, right {} %", pair.name, levels.left, levels.right);
        Ok(PairLevels { left: channel_volume(&rc, "LF").unwrap_or(levels.left), right: channel_volume(&rc, "RF").unwrap_or(levels.right) })
    }

    /// Split the stereo pair represented by `output_id` back into two speakers.
    pub fn separate_pair(&self, output_id: &str) -> Result<()> {
        let c = self.controller_for(output_id)?;
        let hh = self.household()?;
        let pair = hh.pairs.iter().find(|p| p.left == c.renderer.udn || p.right == c.renderer.udn).ok_or_else(|| anyhow!("{} is not part of a stereo pair", c.renderer.name))?;
        let props = c.renderer.device_props.clone().ok_or_else(|| anyhow!("{} has no DeviceProperties service", c.renderer.name))?;
        let map = format!("{}:LF,LF;{}:RF,RF", pair.left, pair.right);
        soap(&props, "SeparateStereoPair", &[("ChannelMapSet", &map)])?;
        tracing::info!("separated stereo pair {}", pair.name);
        self.rescan();
        Ok(())
    }
}

/// Register the renderer at `location`. Returns its UDN, output id, and further player
/// locations learned from the Sonos topology (players that may have missed our multicast).
fn register(location: &str, zones: &Arc<ZoneManager>, hub: &Arc<StreamHub>, http_port: u16, allow: &[IpAddr]) -> Result<(String, String, Vec<String>, Option<Service>)> {
    if !allow.is_empty() {
        let host = location.split("://").nth(1).and_then(|r| r.split(['/', ':']).next()).unwrap_or("");
        if !host.parse::<IpAddr>().is_ok_and(|ip| allow.contains(&ip)) {
            bail!("not in upnp_allow");
        }
    }
    let mut res = agent().get(location).call().context("fetching description")?;
    if !res.status().is_success() {
        bail!("HTTP {}", res.status());
    }
    let xml = res.body_mut().read_to_string()?;
    let mut r = parse_description(location, &xml)?;
    let mut extra = Vec::new();
    if let Some(topo) = r.topology.clone() {
        match zone_state(&topo) {
            Ok(members) => {
                if let Some(me) = members.iter().find(|m| m.uuid == r.udn) {
                    if me.invisible {
                        bail!("bonded Sonos speaker (part of a pair/surround set)");
                    }
                    if !me.zone_name.is_empty() {
                        r.name = me.zone_name.clone();
                    }
                    r.supports_24bit = me.swgen2;
                    r.coordinator = Some(me.coordinator.clone());
                }
                extra = members.iter().filter(|m| !m.invisible && !m.location.is_empty()).map(|m| m.location.clone()).collect();
            }
            Err(e) => tracing::debug!("{}: zone state unavailable: {e:#}", r.name),
        }
    }
    let host = local_ip_for(r.ip).ok_or_else(|| anyhow!("no route to {}", r.ip))?;
    let base_url = match host {
        IpAddr::V4(v4) => format!("http://{v4}:{http_port}"),
        IpAddr::V6(v6) => format!("http://[{v6}]:{http_port}"),
    };
    let volume = get_volume(&r).unwrap_or(30);
    let output_id = output_id_for(&r.udn);
    let model = Some(if r.model.to_lowercase().starts_with(&r.manufacturer.to_lowercase()) { r.model.clone() } else { format!("{} {}", r.manufacturer, r.model).trim().to_string() });
    tracing::info!(
        "renderer found: {} ({}) at {}{}",
        r.name,
        model.as_deref().unwrap_or("?"),
        r.ip,
        if r.is_sonos { if r.supports_24bit { ", Sonos S2 (24-bit)" } else { ", Sonos S1 (16-bit)" } } else { "" }
    );

    let ctl = Controller::spawn(r.clone(), hub.clone(), base_url);
    let vol_ctl = ctl.clone();
    let sink_ctl = ctl.clone();
    let output = Output::new_device(
        output_id.clone(),
        r.name.clone(),
        OutputKind::Upnp,
        model,
        volume,
        Box::new(move |volume, muted| vol_ctl.send(Ctl::Volume { volume, muted })),
        Box::new(move || Ok(Box::new(UpnpSink::new(sink_ctl.clone(), Vec::new())) as Box<dyn Sink>)),
        Some(ctl.clone() as Arc<dyn std::any::Any + Send + Sync>),
    );
    zones.add_output(output);
    Ok((r.udn, output_id, extra, r.topology.clone()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SONOS: &str = r#"<?xml version="1.0" encoding="utf-8" ?>
<root xmlns="urn:schemas-upnp-org:device-1-0"><specVersion><major>1</major><minor>0</minor></specVersion>
<device><deviceType>urn:schemas-upnp-org:device:ZonePlayer:1</deviceType>
<friendlyName>192.168.1.20 - Sonos Play:5</friendlyName><manufacturer>Sonos, Inc.</manufacturer>
<modelName>Sonos Play:5</modelName><UDN>uuid:RINCON_000E58AAAAAA01400</UDN><roomName>Living Room</roomName>
<deviceList>
 <device><deviceType>urn:schemas-upnp-org:device:MediaServer:1</deviceType><UDN>uuid:RINCON_000E58AAAAAA01400_MS</UDN></device>
 <device><deviceType>urn:schemas-upnp-org:device:MediaRenderer:1</deviceType>
  <friendlyName>Living Room - Sonos Play:5 Media Renderer</friendlyName><manufacturer>Sonos, Inc.</manufacturer>
  <modelName>Sonos Play:5</modelName><UDN>uuid:RINCON_000E58AAAAAA01400_MR</UDN>
  <serviceList>
   <service><serviceType>urn:schemas-upnp-org:service:RenderingControl:1</serviceType><controlURL>/MediaRenderer/RenderingControl/Control</controlURL></service>
   <service><serviceType>urn:schemas-upnp-org:service:AVTransport:1</serviceType><controlURL>/MediaRenderer/AVTransport/Control</controlURL></service>
  </serviceList></device>
</deviceList></device></root>"#;

    #[test]
    fn parses_sonos() {
        let r = parse_description("http://192.168.1.20:1400/xml/device_description.xml", SONOS).unwrap();
        assert_eq!(r.name, "Living Room");
        assert_eq!(r.udn, "RINCON_000E58AAAAAA01400");
        assert!(r.is_sonos);
        assert_eq!(r.av_transport.control_url, "http://192.168.1.20:1400/MediaRenderer/AVTransport/Control");
        assert_eq!(r.rendering.as_ref().unwrap().service_type, "urn:schemas-upnp-org:service:RenderingControl:1");
        assert_eq!(r.ip.to_string(), "192.168.1.20");
        assert_eq!(r.max_rate(), 48_000);
    }

    #[test]
    fn parses_zone_state() {
        let xml = r#"<ZoneGroupState><ZoneGroups>
<ZoneGroup Coordinator="RINCON_A" ID="RINCON_A:1">
 <ZoneGroupMember UUID="RINCON_A" Location="http://10.0.0.2:1400/xml/device_description.xml" ZoneName="Living" SWGen="2">
  <Satellite UUID="RINCON_SUB" Location="http://10.0.0.5:1400/xml/device_description.xml" ZoneName="Living" Invisible="1"/>
 </ZoneGroupMember>
 <ZoneGroupMember UUID="RINCON_B" Location="http://10.0.0.3:1400/xml/device_description.xml" ZoneName="Kitchen" SWGen="1"/>
 <ZoneGroupMember UUID="RINCON_R" Location="http://10.0.0.4:1400/xml/device_description.xml" ZoneName="Living" Invisible="1" SWGen="2"/>
</ZoneGroup></ZoneGroups></ZoneGroupState>"#;
        let m = parse_zone_state(xml);
        assert_eq!(m.len(), 4);
        let a = m.iter().find(|x| x.uuid == "RINCON_A").unwrap();
        assert!(a.swgen2 && !a.invisible && a.coordinator == "RINCON_A" && a.zone_name == "Living");
        let b = m.iter().find(|x| x.uuid == "RINCON_B").unwrap();
        assert!(!b.swgen2 && b.coordinator == "RINCON_A");
        assert!(m.iter().find(|x| x.uuid == "RINCON_SUB").unwrap().invisible);
        assert!(m.iter().find(|x| x.uuid == "RINCON_R").unwrap().invisible);
        assert_eq!(sonos_av_transport(&b.location).unwrap().control_url, "http://10.0.0.3:1400/MediaRenderer/AVTransport/Control");
    }

    #[test]
    fn service_enqueue_specs() {
        let (uri, metas) = service_enqueue("tidal", "album", "123", "Abraxas").unwrap();
        assert_eq!(uri, "x-rincon-cpcontainer:1004206calbum%2f123");
        assert_eq!(metas.len(), 1);
        assert!(metas[0].contains(r#"item id="00040000album%2f123""#) && metas[0].contains("SA_RINCON44551_X_#Svc44551-0-Token"));
        let (_, metas) = service_enqueue("tidal", "track", "9", "A & B").unwrap();
        assert!(metas[0].contains("A &amp; B"));
        // Spotify no longer plays through the Sonos app's account
        assert!(service_enqueue("spotify", "track", "abc", "x").is_none());
        assert!(service_enqueue("deezer", "album", "1", "x").is_none());
    }

    #[test]
    fn parses_track_metadata() {
        let didl = r#"<DIDL-Lite xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:upnp="urn:schemas-upnp-org:metadata-1-0/upnp/" xmlns="urn:schemas-upnp-org:metadata-1-0/DIDL-Lite/"><item><dc:title>New Born</dc:title><dc:creator>Muse</dc:creator><upnp:album>Origin of Symmetry</upnp:album><upnp:albumArtURI>/getaa?s=1&amp;u=x</upnp:albumArtURI></item></DIDL-Lite>"#;
        let (t, a, al, art) = parse_track_meta(didl, "http://10.0.0.2:1400");
        assert_eq!((t.as_deref(), a.as_deref(), al.as_deref()), (Some("New Born"), Some("Muse"), Some("Origin of Symmetry")));
        assert_eq!(art.as_deref(), Some("http://10.0.0.2:1400/getaa?s=1&u=x"));
        assert_eq!(hms_ms("0:03:20"), 200_000);
    }

    #[test]
    fn parses_stereo_pair_map() {
        assert_eq!(stereo_pair("RINCON_A:LF,LF;RINCON_B:RF,RF"), Some(("RINCON_A".into(), "RINCON_B".into())));
        assert_eq!(stereo_pair("RINCON_B:RF,RF;RINCON_A:LF,LF"), Some(("RINCON_A".into(), "RINCON_B".into())));
        assert_eq!(stereo_pair("RINCON_A:LF,RF;RINCON_S:SW,SW"), None);
    }

    #[test]
    fn rejects_non_renderer() {
        let xml = SONOS.replace(":MediaRenderer:", ":Other:");
        assert!(parse_description("http://10.0.0.1:1400/x.xml", &xml).is_err());
    }
}
