//! The rotary knob plugin's backend (knob plan, phase 4). It finds CrowPanel knobs plugged into
//! Hearth's bridges (USB id 303a:1001, through the bridges' serial passthrough), speaks their
//! protocol (`firmware/PROTOCOL.md`) and connects each to a zone:
//!
//! - **To the knob:** the zone's name, volume, mute, what plays (with the cover, 150×150
//!   RGB565), the live levels for the VU meter, and the display settings.
//! - **From the knob:** a turn changes the volume (faster turns take bigger steps; the knob's
//!   preview is acknowledged with the turn's `seq`); a press is play/pause, a double press
//!   next, a long press the menu (play/pause, next, previous, zone, favourite albums,
//!   playlists, radio, inputs).
//! - **Firmware updates:** when the plugin carries a firmware build, an admin starts the update
//!   on the plugin's tab in Settings; the bridge flashes it.
//!
//! Everything goes through Hearth's API as the plugin, so zone limits and party mode apply.
//! The knob only shows and reports; all behaviour lives here.

use std::cell::RefCell;
use std::collections::HashMap;

use hearth_plugin::serde_json::{json, Value};
use hearth_plugin::*;
use knob_proto as kp;

/// Keep-alive and device scan: the knob shows "Waiting for Hearth" after 5 s of silence.
const TICK_SECS: u64 = 2;
const COVER: u32 = 150;
const CHUNK: usize = 4000;
const MENU_MAX: usize = 60;

#[cfg(knob_firmware)]
static FIRMWARE: &[u8] = include_bytes!(env!("KNOB_FW_IMAGE"));
#[cfg(not(knob_firmware))]
static FIRMWARE: &[u8] = &[];
const FIRMWARE_VERSION: &str = env!("KNOB_FW_VERSION");

#[derive(Default)]
struct Knob {
    device: String,
    bridge: String,
    rx: kp::Receiver,
    /// From its hello: firmware version and id (MAC).
    fw: String,
    id: String,
    /// The zone it is connected to right now (its id changes with grouping).
    zone_id: String,
    /// The volume it last showed (turns add to this).
    volume: Option<i64>,
    /// What was sent last (only changes go out).
    sent: serde_json::Map<String, Value>,
    cover_album: Option<i64>,
    cover_id: u16,
    /// Menus open, innermost last.
    menus: Vec<String>,
    /// Radio stations of the open radio menu, by uuid (the zone needs the whole station).
    stations: HashMap<String, Value>,
    ping: u64,
    /// Kiosk mode (knob plan, phase 5): the knob drives the web UI on its bridge's screen
    /// instead of the volume (turn: move the focus, press: open, long press: back, double
    /// press: leave).
    kiosk: bool,
}

#[derive(Default)]
struct State {
    knobs: HashMap<u32, Knob>,
    /// Devices that failed to open, so a broken one isn't retried every tick.
    failed: HashMap<String, u32>,
    levels_zone: String,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

fn with_state<R>(f: impl FnOnce(&mut State) -> R) -> R {
    STATE.with(|s| f(&mut s.borrow_mut()))
}

// ---------- talking to a knob ----------

fn send(handle: u32, msg: &Value) {
    if let Err(e) = serial::write(handle, &kp::encode(kp::MSG, msg.to_string().as_bytes())) {
        warn(&format!("knob {handle}: can't send: {e}"));
    }
}

fn send_settings(handle: u32) {
    let s = settings();
    send(
        handle,
        &json!({
            "t": "settings",
            "brightness": s["brightness"].as_f64().unwrap_or(80.0) as i64,
            "idle_s": s["idle_s"].as_f64().unwrap_or(60.0) as i64,
            "rest": s["rest"].as_str().unwrap_or("now"),
            "led": s["led"].as_str().unwrap_or("accent"),
        }),
    );
}

fn send_cover(handle: u32, k: &mut Knob, album: Option<i64>) {
    k.cover_album = album;
    let Some(album) = album else {
        send(handle, &json!({ "t": "cover", "none": true }));
        return;
    };
    match cover_rgb565(album, COVER, COVER) {
        Ok(px) => {
            k.cover_id = k.cover_id.wrapping_add(1).max(1);
            let id = k.cover_id;
            send(handle, &json!({ "t": "cover", "id": id, "w": COVER, "h": COVER, "fmt": "rgb565le" }));
            let total = px.len() as u32;
            for (i, chunk) in px.chunks(CHUNK).enumerate() {
                let frame = kp::encode(kp::BLOB, &kp::blob(kp::BLOB_COVER, id, (i * CHUNK) as u32, total, chunk));
                if serial::write(handle, &frame).is_err() {
                    break;
                }
            }
        }
        Err(_) => send(handle, &json!({ "t": "cover", "none": true })),
    }
}

/// A label the knob takes (at most 63 bytes, cut at a character boundary).
fn label(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if out.len() + c.len_utf8() > 63 {
            break;
        }
        out.push(c);
    }
    out
}

// ---------- zones ----------

/// A storage key for a device (keys: letters, digits, . - _).
fn device_key(device: &str) -> String {
    let k: String = device.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
    format!("zone.{}", &k[..k.len().min(90)])
}

fn outputs_of(z: &Value) -> Vec<String> {
    z["outputs"].as_array().map(|a| a.iter().filter_map(|o| o["id"].as_str().map(str::to_string)).collect()).unwrap_or_default()
}

/// The zone a knob controls: chosen on the knob (kept per device), else the setting's zone
/// name, else the zone of its bridge's own output, else the first zone.
fn zone_for<'a>(k: &Knob, zones: &'a [Value]) -> Option<&'a Value> {
    let chosen = kv::get(Scope::Shared, &device_key(&k.device)).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
    if !chosen.is_empty() {
        if let Some(z) = zones.iter().find(|z| z["home"].as_str() == Some(&chosen) || outputs_of(z).contains(&chosen)) {
            return Some(z);
        }
    }
    let name = setting_str("zone");
    if !name.trim().is_empty() {
        if let Some(z) = zones.iter().find(|z| z["name"].as_str().is_some_and(|n| n.eq_ignore_ascii_case(name.trim()))) {
            return Some(z);
        }
    }
    let mine = format!("br:{}:", k.bridge);
    zones.iter().find(|z| outputs_of(z).iter().any(|o| o.starts_with(&mine))).or(zones.first())
}

fn zone_volume(z: &Value) -> (i64, bool) {
    let outs = z["outputs"].as_array().cloned().unwrap_or_default();
    if outs.is_empty() {
        return (0, false);
    }
    let sum: i64 = outs.iter().map(|o| o["volume"].as_i64().unwrap_or(0)).sum();
    let muted = outs.iter().all(|o| o["muted"].as_bool().unwrap_or(false));
    (sum / outs.len() as i64, muted)
}

/// What the knob shows for a zone.
fn state_of(z: &Value) -> (serde_json::Map<String, Value>, Option<i64>) {
    let np = &z["now_playing"];
    let rec = &z["recognized"];
    let pick = |a: &Value, b: &Value| a.as_str().filter(|s| !s.is_empty()).or(b.as_str()).unwrap_or("").to_string();
    let mut title = pick(&np["title"], &rec["title"]);
    if title.is_empty() {
        title = z["live_title"].as_str().unwrap_or("").to_string();
    }
    let (volume, muted) = zone_volume(z);
    let album = np["album_id"].as_i64().filter(|&a| a > 0);
    let mut m = serde_json::Map::new();
    m.insert("zone".into(), json!(label(z["name"].as_str().unwrap_or(""))));
    m.insert("volume".into(), json!(volume));
    m.insert("muted".into(), json!(muted));
    m.insert("playing".into(), json!(z["state"].as_str() == Some("playing")));
    m.insert("title".into(), json!(label(&title)));
    m.insert("artist".into(), json!(label(&pick(&np["artist"], &rec["artist"]))));
    m.insert("album".into(), json!(label(&pick(&np["album"], &rec["album"]))));
    m.insert("pos_ms".into(), json!(z["position_ms"].as_i64().unwrap_or(0)));
    m.insert("len_ms".into(), json!(np["duration_ms"].as_i64().unwrap_or(0)));
    (m, album)
}

/// Send a knob what changed in its zone (everything when `full`).
fn update(handle: u32, k: &mut Knob, zones: &[Value], full: bool) {
    let Some(z) = zone_for(k, zones) else {
        send(handle, &json!({ "t": "state", "zone": "No zone", "playing": false, "title": "" }));
        return;
    };
    k.zone_id = z["id"].as_str().unwrap_or("").to_string();
    let (mut now, album) = state_of(z);
    now.insert("mode".into(), json!(if k.kiosk { "kiosk" } else { "normal" }));
    let mut out = serde_json::Map::new();
    out.insert("t".into(), json!("state"));
    for (key, v) in &now {
        // the position runs on by itself on the knob; send it with other changes or a seek
        let changed = k.sent.get(key) != Some(v);
        if full || (changed && key != "pos_ms") {
            out.insert(key.clone(), v.clone());
        }
    }
    if !full && out.len() > 1 {
        out.insert("pos_ms".into(), now["pos_ms"].clone());
    }
    if let Some(v) = now["volume"].as_i64() {
        k.volume = Some(v);
    }
    k.sent = now;
    if out.len() > 1 {
        send(handle, &Value::Object(out));
    }
    if full || album != k.cover_album {
        send_cover(handle, k, album);
    }
}

fn zones_now() -> Vec<Value> {
    zones::list().unwrap_or_default()
}

/// The level feed follows the zone of the first knob (one feed per plugin).
fn follow(state: &mut State) {
    let want = state.knobs.values().map(|k| k.zone_id.clone()).find(|z| !z.is_empty()).unwrap_or_default();
    if want != state.levels_zone {
        if follow_levels(&want).is_ok() {
            state.levels_zone = want;
        }
    }
}

// ---------- menus ----------

fn item(id: &str, text: &str, icon: &str) -> Value {
    json!({ "id": id, "label": label(text), "icon": icon })
}

fn open_menu(handle: u32, k: &mut Knob, which: &str) {
    let back = || item("back", "Back", "back");
    let (title, items): (&str, Vec<Value>) = match which {
        "zones" => {
            let mut v = vec![back()];
            for z in zones_now().iter().take(MENU_MAX) {
                let home = z["home"].as_str().unwrap_or("");
                v.push(item(&format!("zone:{home}"), z["name"].as_str().unwrap_or("?"), "speaker"));
            }
            ("Zone", v)
        }
        "favs" => {
            let mut v = vec![back()];
            let f = get("/api/favorites").unwrap_or(Value::Null);
            for a in f["albums"].as_array().into_iter().flatten().take(MENU_MAX) {
                v.push(item(&format!("album:{}", a["id"]), &format!("{} · {}", a["title"].as_str().unwrap_or("?"), a["artist"].as_str().unwrap_or("")), "album"));
            }
            ("Favourites", v)
        }
        "pls" => {
            let mut v = vec![back()];
            for p in get("/api/playlists").unwrap_or(Value::Null).as_array().into_iter().flatten().take(MENU_MAX) {
                v.push(item(&format!("pl:{}", p["id"]), p["name"].as_str().unwrap_or("?"), "playlist"));
            }
            ("Playlists", v)
        }
        "radio" => {
            let mut v = vec![back()];
            k.stations.clear();
            for st in get("/api/radio/stations").unwrap_or(Value::Null).as_array().into_iter().flatten().take(MENU_MAX) {
                let uuid = st["uuid"].as_str().unwrap_or("").to_string();
                v.push(item(&format!("radio:{uuid}"), st["name"].as_str().unwrap_or("?"), "radio"));
                k.stations.insert(uuid, st.clone());
            }
            ("Radio", v)
        }
        "foryou" => {
            // plugins' rows on "For you" (mixes, smart playlists, radio), flattened
            let mut v = vec![back()];
            let rows = get("/api/foryou/plugins").unwrap_or(Value::Null);
            for row in rows["rows"].as_array().into_iter().flatten() {
                let plugin = row["plugin"].as_str().unwrap_or("");
                for it in row["items"].as_array().into_iter().flatten() {
                    if v.len() > MENU_MAX {
                        break;
                    }
                    let icon = if it["kind"] == "radio" { "radio" } else { "playlist" };
                    v.push(item(&format!("fy:{plugin}/{}", it["id"].as_str().unwrap_or("")), it["title"].as_str().unwrap_or("?"), icon));
                }
            }
            ("For you", v)
        }
        "inputs" => {
            let mut v = vec![back()];
            for i in get("/api/inputs").unwrap_or(Value::Null).as_array().into_iter().flatten().take(MENU_MAX) {
                v.push(item(&format!("input:{}", i["id"].as_str().unwrap_or("")), i["name"].as_str().unwrap_or("?"), "input"));
            }
            ("Inputs", v)
        }
        _ => {
            let playing = k.sent.get("playing").and_then(Value::as_bool).unwrap_or(false);
            let mut v = vec![
                item("playpause", if playing { "Pause" } else { "Play" }, if playing { "pause" } else { "play" }),
                item("next", "Next", "next"),
                item("prev", "Previous", "prev"),
                item("zones", "Zone", "speaker"),
                item("favs", "Favourite albums", "star"),
                item("pls", "Playlists", "playlist"),
                item("foryou", "For you", "playlist"),
                item("radio", "Radio", "radio"),
                item("inputs", "Inputs", "input"),
            ];
            // only where there is a screen to drive: the knob's bridge shows Hearth
            if bridge_has_screen(&k.bridge) {
                v.push(item("kiosk", "Drive the screen", "screen"));
            }
            v.push(item("close", "Close", "close"));
            ("Hearth", v)
        }
    };
    if k.menus.last().map(String::as_str) != Some(which) {
        k.menus.push(which.to_string());
    }
    send(handle, &json!({ "t": "menu", "title": title, "items": items, "sel": if items.len() > 1 && which != "main" { 1 } else { 0 } }));
}

// ---------- kiosk mode (knob plan, phase 5) ----------

/// Whether a bridge shows Hearth on a screen (it reports `display`).
fn bridge_has_screen(bridge: &str) -> bool {
    get("/api/bridges")
        .ok()
        .and_then(|v| v.as_array().cloned())
        .unwrap_or_default()
        .iter()
        .any(|b| b["id"].as_str() == Some(bridge) && b["features"].as_array().is_some_and(|f| f.iter().any(|x| x == "display")))
}

/// Tell the plugin's web part on the knob's bridge screen what to do (`hearth.messages.on`).
fn kiosk_say(k: &Knob, data: Value) {
    let mut m = json!({ "kind": "kiosk", "bridge": k.bridge, "device": k.device });
    if let (Some(obj), Value::Object(extra)) = (m.as_object_mut(), data) {
        obj.extend(extra);
    }
    if let Err(e) = message(&m) {
        warn(&format!("knob: kiosk: {e}"));
    }
}

fn kiosk_set(handle: u32, k: &mut Knob, on: bool) {
    k.kiosk = on;
    k.sent.insert("mode".into(), json!(if on { "kiosk" } else { "normal" }));
    send(handle, &json!({ "t": "state", "mode": if on { "kiosk" } else { "normal" } }));
    kiosk_say(k, json!({ "op": if on { "start" } else { "stop" } }));
    info(&format!("knob {}: {} the screen of {}", k.device, if on { "drives" } else { "stops driving" }, k.bridge));
}

/// The knob's input while it drives the screen.
fn kiosk_input(handle: u32, k: &mut Knob, m: &Value) {
    match m["t"].as_str().unwrap_or("") {
        "turn" => {
            let steps = m["steps"].as_i64().unwrap_or(0).clamp(-20, 20);
            if steps != 0 {
                kiosk_say(k, json!({ "op": "move", "steps": steps }));
            }
        }
        "press" => kiosk_say(k, json!({ "op": "activate" })),
        "long_press" => kiosk_say(k, json!({ "op": "back" })),
        "double_press" => kiosk_set(handle, k, false),
        _ => {}
    }
}

fn close_menu(handle: u32, k: &mut Knob) {
    k.menus.clear();
    send(handle, &json!({ "t": "menu", "close": true }));
}

fn control(k: &Knob, action: &str) {
    if k.zone_id.is_empty() {
        return;
    }
    if let Err(e) = zones::control(&k.zone_id, &json!({ "action": action })) {
        warn(&format!("knob: {action}: {e}"));
    }
}

fn choose(handle: u32, k: &mut Knob, id: &str) {
    let zone = k.zone_id.clone();
    let play = |what: &str, body: Value| {
        match zones::post(&zone, what, &body) {
            Ok(_) => {}
            // the knob acts as a device (the users' rules): when they may not replace what
            // plays, it goes next in the queue instead, as Hearth suggests
            Err(e) if what == "queue" && e.to_string().contains("HTTP 403") => {
                let mut next = body.clone();
                next["mode"] = json!("next");
                match zones::post(&zone, "queue", &next) {
                    Ok(_) => info("knob: may not replace what plays here, so it plays next (Users → Permissions)"),
                    Err(e) => warn(&format!("knob: playing failed: {e}")),
                }
            }
            Err(e) => warn(&format!("knob: playing failed: {e}")),
        }
    };
    match id {
        "back" => {
            k.menus.pop();
            let parent = k.menus.pop().unwrap_or_else(|| "main".into());
            open_menu(handle, k, &parent);
            return;
        }
        "close" => {}
        "kiosk" => {
            close_menu(handle, k);
            kiosk_set(handle, k, true);
            return;
        }
        "playpause" => control(k, "play_pause"),
        "next" => control(k, "next"),
        "prev" => control(k, "previous"),
        "zones" | "favs" | "pls" | "foryou" | "radio" | "inputs" => {
            open_menu(handle, k, id);
            return;
        }
        _ => {
            if let Some(home) = id.strip_prefix("zone:") {
                let _ = kv::set(Scope::Shared, &device_key(&k.device), &json!(home));
                close_menu(handle, k);
                let zones = zones_now();
                update(handle, k, &zones, true);
                return;
            } else if let Some(a) = id.strip_prefix("album:").and_then(|s| s.parse::<i64>().ok()) {
                play("queue", json!({ "album_id": a, "mode": "replace" }));
            } else if let Some(p) = id.strip_prefix("pl:").and_then(|s| s.parse::<i64>().ok()) {
                play("queue", json!({ "playlist_id": p, "mode": "replace" }));
            } else if let Some(uuid) = id.strip_prefix("radio:") {
                if let Some(st) = k.stations.get(uuid).cloned() {
                    play("radio", st);
                }
            } else if let Some(fy) = id.strip_prefix("fy:") {
                // a plugin's mix: its tracks, queued as the knob (no radio top-ups from here)
                match get(&format!("/api/foryou/plugins/{fy}/tracks")) {
                    Ok(v) if v["tracks"].as_array().is_some_and(|a| !a.is_empty()) => play("queue", json!({ "track_ids": v["tracks"], "mode": "replace" })),
                    Ok(_) => warn("knob: that mix has nothing to play yet"),
                    Err(e) => warn(&format!("knob: For you: {e}")),
                }
            } else if let Some(input) = id.strip_prefix("input:") {
                play("input", json!({ "id": input }));
            }
        }
    }
    close_menu(handle, k);
}

/// A turn: faster turns take bigger steps, never more than 10 at once.
fn turned(handle: u32, k: &mut Knob, steps: i64, speed: f64, seq: i64, zones: &[Value]) {
    if k.zone_id.is_empty() {
        update(handle, k, zones, false);
    }
    let step = settings()["step"].as_f64().unwrap_or(2.0).clamp(1.0, 10.0) as i64;
    let mult = if speed >= 12.0 {
        3
    } else if speed >= 6.0 {
        2
    } else {
        1
    };
    let delta = (steps * step * mult).clamp(-10, 10);
    // from the zone's volume now (someone else may have changed it since), the last known as
    // a fallback
    let base = zone_for(k, zones).map(|z| zone_volume(z).0).or(k.volume).unwrap_or(0);
    let v = (base + delta).clamp(0, 100);
    if v != base && !k.zone_id.is_empty() {
        if let Err(e) = zones::control(&k.zone_id, &json!({ "action": "volume", "volume": v })) {
            warn(&format!("knob: volume: {e}"));
        }
    }
    // the zone's limit may have held it back: show what the zone has now
    let now = zones_now();
    let actual = zone_for(k, &now).map(|z| zone_volume(z).0).unwrap_or(v);
    k.volume = Some(actual);
    k.sent.insert("volume".into(), json!(actual));
    send(handle, &json!({ "t": "state", "volume": actual, "ack": seq }));
}

fn handle_msg(handle: u32, k: &mut Knob, m: &Value) {
    if k.kiosk && matches!(m["t"].as_str(), Some("turn" | "press" | "long_press" | "double_press")) {
        kiosk_input(handle, k, m);
        return;
    }
    match m["t"].as_str().unwrap_or("") {
        "hello" => {
            k.fw = m["fw"].as_str().unwrap_or("").to_string();
            k.id = m["id"].as_str().unwrap_or("").to_string();
            info(&format!("knob {} (firmware {}) on {}", k.id, k.fw, k.device));
            send_settings(handle);
            let zones = zones_now();
            update(handle, k, &zones, true);
        }
        "turn" => {
            let zones = zones_now();
            turned(handle, k, m["steps"].as_i64().unwrap_or(0), m["speed"].as_f64().unwrap_or(0.0), m["seq"].as_i64().unwrap_or(0), &zones);
        }
        "press" => control(k, "play_pause"),
        "double_press" => control(k, "next"),
        "long_press" => open_menu(handle, k, "main"),
        "touch" if m["g"] == "swipe" => match m["dir"].as_str() {
            Some("left") => control(k, "next"),
            Some("right") => control(k, "previous"),
            _ => {}
        },
        "menu_select" => {
            let id = m["id"].as_str().unwrap_or("").to_string();
            choose(handle, k, &id);
        }
        "menu_back" => {
            k.menus.pop();
            match k.menus.pop() {
                Some(parent) => open_menu(handle, k, &parent),
                None => close_menu(handle, k),
            }
        }
        _ => {}
    }
}

// ---------- devices ----------

/// Open knobs that were plugged in, keep the open ones awake.
fn scan() {
    let devices = serial::devices().unwrap_or_default();
    let new: Vec<(String, String)> = with_state(|s| {
        devices
            .iter()
            .filter(|d| d["open_by"].is_null())
            .filter_map(|d| Some((d["id"].as_str()?.to_string(), d["bridge"].as_str().unwrap_or("").to_string())))
            .filter(|(id, _)| !s.knobs.values().any(|k| &k.device == id) && s.failed.get(id).is_none_or(|n| *n < 3))
            .collect()
    });
    for (device, bridge) in new {
        match serial::open(&device, 115_200) {
            Ok(handle) => {
                info(&format!("knob: opened {device}"));
                with_state(|s| {
                    s.failed.remove(&device);
                    s.knobs.insert(handle, Knob { device: device.clone(), bridge, ..Knob::default() });
                });
                send(handle, &json!({ "t": "hello" }));
            }
            Err(e) => {
                warn(&format!("knob: can't open {device}: {e}"));
                with_state(|s| *s.failed.entry(device).or_insert(0) += 1);
            }
        }
    }
    let handles: Vec<(u32, u64)> = with_state(|s| {
        s.knobs
            .iter_mut()
            .map(|(h, k)| {
                k.ping += 1;
                (*h, k.ping)
            })
            .collect()
    });
    for (h, n) in handles {
        send(h, &json!({ "t": "ping", "n": n }));
    }
}

/// What the plugin's tab in Settings shows (kept in its shared storage).
fn write_status() {
    let knobs: Vec<Value> = with_state(|s| s.knobs.values().map(|k| json!({ "device": k.device, "fw": k.fw, "id": k.id, "zone": k.zone_id })).collect());
    let _ = kv::set(Scope::Shared, "status", &json!({ "knobs": knobs, "firmware": { "version": FIRMWARE_VERSION, "size": FIRMWARE.len(), "available": !FIRMWARE.is_empty() } }));
}

/// Update a knob's firmware with the build this plugin carries. Only reached through the
/// plugin's route, which Hearth lets only admins call (`[backend] routes = "admin"`).
fn flash(device: &str) -> (u16, String) {
    if !with_state(|s| s.knobs.values().any(|k| k.device == device)) {
        return (404, format!("no knob {device} is connected"));
    }
    if FIRMWARE.is_empty() {
        return (409, "This plugin carries no firmware build (see docs/knob.md).".into());
    }
    // the port closes for the flash; the knob is opened again once it's back
    let open: Vec<u32> = with_state(|s| s.knobs.iter().filter(|(_, k)| k.device == device).map(|(h, _)| *h).collect());
    for h in open {
        serial::close(h);
        with_state(|s| s.knobs.remove(&h));
    }
    let (code, note) = match serial::flash(device, FIRMWARE, 0) {
        Ok(()) => (202, format!("Updating {device} to firmware {FIRMWARE_VERSION}…")),
        Err(e) => (502, format!("The update didn't start: {e}")),
    };
    info(&format!("knob: {note}"));
    let _ = kv::set(Scope::Shared, "flash_note", &json!(note));
    (code, note)
}

// ---------- exports ----------

#[plugin_fn]
pub fn init(_: String) -> FnResult<()> {
    every("tick", TICK_SECS)?;
    write_status();
    scan();
    Ok(())
}

#[plugin_fn]
pub fn tick(_: String) -> FnResult<()> {
    scan();
    Ok(())
}

#[plugin_fn]
pub fn on_serial(input: String) -> FnResult<()> {
    let m = serial::message(&input)?;
    if m.closed.is_some() || m.error.is_some() {
        if let Some(why) = m.closed.as_deref().or(m.error.as_deref()) {
            info(&format!("knob {}: closed ({why})", m.handle));
        }
        if m.closed.is_some() {
            // unplugged while driving the screen: the screen lets go too
            if let Some(k) = with_state(|s| s.knobs.remove(&m.handle)) {
                if k.kiosk {
                    kiosk_say(&k, json!({ "op": "stop" }));
                }
            }
            write_status();
        }
        return Ok(());
    }
    let Some(mut k) = with_state(|s| s.knobs.remove(&m.handle)) else { return Ok(()) };
    let mut hello = false;
    for (kind, payload) in k.rx.feed(&m.data) {
        if kind != kp::MSG {
            continue; // logs and snapshots aren't for us
        }
        if let Ok(msg) = serde_json::from_slice::<Value>(&payload) {
            hello |= msg["t"] == "hello";
            handle_msg(m.handle, &mut k, &msg);
        }
    }
    with_state(|s| {
        s.knobs.insert(m.handle, k);
        follow(s);
    });
    if hello {
        write_status();
    }
    Ok(())
}

#[plugin_fn]
pub fn on_event(input: String) -> FnResult<()> {
    let ev = raw(&input)?;
    if !matches!(ev["type"].as_str(), Some("zone_changed") | Some("zone_removed") | Some("outputs_changed")) {
        return Ok(());
    }
    let handles: Vec<u32> = with_state(|s| s.knobs.keys().copied().collect());
    if handles.is_empty() {
        return Ok(());
    }
    let zones = zones_now();
    for h in handles {
        let Some(mut k) = with_state(|s| s.knobs.remove(&h)) else { continue };
        if !k.fw.is_empty() {
            update(h, &mut k, &zones, false);
        }
        with_state(|s| s.knobs.insert(h, k));
    }
    with_state(follow);
    Ok(())
}

#[plugin_fn]
pub fn on_levels(input: String) -> FnResult<()> {
    let lv = levels(&input)?;
    let handles: Vec<u32> = with_state(|s| s.knobs.iter().filter(|(_, k)| k.zone_id == lv.zone && !k.fw.is_empty()).map(|(h, _)| *h).collect());
    for h in handles {
        send(h, &json!({ "t": "levels", "l": lv.l, "r": lv.r }));
    }
    Ok(())
}

/// The plugin's route: `POST /api/plugins/knob/r/flash {"device": …}` starts a firmware update.
/// Hearth only lets admins call this plugin's routes; the role is checked here again.
#[plugin_fn]
pub fn http(input: String) -> FnResult<String> {
    let req = Request::parse(&input)?;
    if req.role != "admin" {
        return Ok(respond(403, &json!({ "error": "only admins update the knob's firmware" })));
    }
    if req.path.trim_end_matches('/') != "/flash" || req.method != "POST" {
        return Ok(respond(404, &json!({ "error": "no such route" })));
    }
    let Some(device) = req.json()["device"].as_str().map(str::to_string) else {
        return Ok(respond(400, &json!({ "error": "device: the knob to update" })));
    };
    let (code, note) = flash(&device);
    Ok(respond(code, &json!({ "note": note })))
}
