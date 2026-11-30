//! What the desktop's media player plays, through MPRIS on the session bus, read with
//! `busctl --user --json=short` (part of systemd; no extra dependency). `HEARTH_BUSCTL`
//! replaces the program (tests).

use std::process::Command;
use std::time::Duration;

use serde_json::Value;

use crate::platform::{NowPlaying, Track};

pub struct Mpris;

impl NowPlaying for Mpris {
    fn now_playing(&self) -> Option<Track> {
        now_playing()
    }

    fn source(&self) -> &'static str {
        "mpris"
    }
}

const PLAYER: &str = "/org/mpris/MediaPlayer2";

/// The desktop's session bus when the environment doesn't name it (a bridge started from a
/// shell without the desktop's variables): this user's standard socket, if it is there.
fn session_bus() -> Option<String> {
    if std::env::var_os("DBUS_SESSION_BUS_ADDRESS").is_some() {
        return None;
    }
    let dir = std::env::var_os("XDG_RUNTIME_DIR").map(std::path::PathBuf::from).unwrap_or_else(|| format!("/run/user/{}", unsafe { libc::getuid() }).into());
    let sock = dir.join("bus");
    sock.exists().then(|| format!("unix:path={}", sock.display()))
}

fn busctl(args: &[&str]) -> Option<String> {
    let mut cmd = Command::new(std::env::var("HEARTH_BUSCTL").unwrap_or_else(|_| "busctl".into()));
    if let Some(addr) = session_bus() {
        cmd.env("DBUS_SESSION_BUS_ADDRESS", addr);
    }
    cmd.arg("--user").arg("--json=short").arg("--timeout=2").args(args);
    let out = run_with_timeout(cmd, Duration::from_secs(3))?;
    Some(out)
}

fn run_with_timeout(mut cmd: Command, limit: Duration) -> Option<String> {
    use std::io::Read;
    let mut child = cmd.stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null()).spawn().ok()?;
    let start = std::time::Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(st)) => {
                let mut s = String::new();
                child.stdout.take()?.read_to_string(&mut s).ok()?;
                return st.success().then_some(s);
            }
            Ok(None) if start.elapsed() < limit => std::thread::sleep(Duration::from_millis(20)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
}

/// Bus names of MPRIS players, from `ListNames` output.
fn parse_names(json: &str) -> Vec<String> {
    let v: Value = serde_json::from_str(json.trim()).unwrap_or(Value::Null);
    // {"type":"as","data":[["org.freedesktop.DBus", ...]]}
    let list = v["data"].get(0).and_then(Value::as_array).or_else(|| v["data"].as_array()).cloned().unwrap_or_default();
    let mut names: Vec<String> = list.iter().filter_map(Value::as_str).filter(|n| n.starts_with("org.mpris.MediaPlayer2.")).map(str::to_string).collect();
    names.sort();
    names
}

fn text(v: &Value) -> String {
    match &v["data"] {
        Value::String(s) => s.trim().to_string(),
        Value::Array(a) => a.iter().filter_map(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).collect::<Vec<_>>().join(", "),
        _ => String::new(),
    }
}

fn micros(v: &Value) -> Option<u64> {
    let d = &v["data"];
    d.as_u64().or_else(|| d.as_i64().filter(|n| *n >= 0).map(|n| n as u64)).or_else(|| d.as_f64().filter(|n| *n >= 0.0).map(|n| n as u64))
}

/// One player's `PlaybackStatus Metadata Position` output (one JSON value per line).
fn parse_player(player: &str, out: &str) -> Option<Track> {
    let vals: Vec<Value> = out.lines().filter(|l| !l.trim().is_empty()).filter_map(|l| serde_json::from_str(l).ok()).collect();
    let status = vals.first()?["data"].as_str()?.to_string();
    let meta = vals.get(1)?["data"].clone();
    let position = vals.get(2).and_then(micros);
    let title = text(&meta["xesam:title"]);
    if title.is_empty() {
        return None;
    }
    let art = text(&meta["mpris:artUrl"]);
    Some(Track {
        player: player.to_string(),
        title,
        artist: text(&meta["xesam:artist"]),
        album: text(&meta["xesam:album"]),
        duration_ms: micros(&meta["mpris:length"]).filter(|&us| us > 0).map(|us| us / 1000),
        position_ms: position.map(|us| us / 1000),
        playing: status == "Playing",
        art_url: (!art.is_empty()).then_some(art),
    })
}

/// A friendly player name: its `Identity`, else from the bus name ("spotify" → "Spotify").
fn identity(name: &str) -> String {
    busctl(&["get-property", name, PLAYER, "org.mpris.MediaPlayer2", "Identity"])
        .and_then(|o| serde_json::from_str::<Value>(o.trim()).ok())
        .and_then(|v| v["data"].as_str().map(str::to_string))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| {
            let short = name.trim_start_matches("org.mpris.MediaPlayer2.").split('.').next().unwrap_or(name);
            let mut c = short.chars();
            c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
        })
}

/// What plays now: the first player that is playing, else the first paused one with a track.
fn now_playing() -> Option<Track> {
    let Some(list) = busctl(&["call", "org.freedesktop.DBus", "/org/freedesktop/DBus", "org.freedesktop.DBus", "ListNames"]) else {
        // say once why nothing is reported (no desktop session, or its bus can't be reached)
        static SAID: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        if !SAID.swap(true, std::sync::atomic::Ordering::Relaxed) {
            tracing::info!(
                "can't reach the desktop's session bus (busctl --user; DBUS_SESSION_BUS_ADDRESS {}): what plays here isn't reported",
                if std::env::var_os("DBUS_SESSION_BUS_ADDRESS").is_some() { "set" } else { "not set" }
            );
        }
        return None;
    };
    let names = parse_names(&list);
    let mut paused = None;
    for n in names {
        // the name first: the position read last is the freshest when it's reported
        let player = identity(&n);
        let Some(out) = busctl(&["get-property", &n, PLAYER, "org.mpris.MediaPlayer2.Player", "PlaybackStatus", "Metadata", "Position"]) else { continue };
        let Some(mut t) = parse_player(&n, &out) else { continue };
        t.player = player;
        if t.playing {
            return Some(t);
        }
        paused.get_or_insert(t);
    }
    paused
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        let out = r#"{"type":"as","data":[["org.freedesktop.DBus",":1.5","org.mpris.MediaPlayer2.spotify","org.mpris.MediaPlayer2.firefox.instance_1_23","org.gnome.Shell"]]}"#;
        assert_eq!(parse_names(out), vec!["org.mpris.MediaPlayer2.firefox.instance_1_23", "org.mpris.MediaPlayer2.spotify"]);
        assert!(parse_names("garbage").is_empty());
    }

    #[test]
    fn player() {
        let out = concat!(
            r#"{"type":"s","data":"Playing"}"#,
            "\n",
            r#"{"type":"a{sv}","data":{"mpris:trackid":{"type":"o","data":"/com/spotify/track/1"},"mpris:length":{"type":"t","data":215000000},"mpris:artUrl":{"type":"s","data":"https://i.scdn.co/image/abc"},"xesam:album":{"type":"s","data":"Album Name"},"xesam:artist":{"type":"as","data":["Artist One","Artist Two"]},"xesam:title":{"type":"s","data":"Song Title"}}}"#,
            "\n",
            r#"{"type":"x","data":42500000}"#,
            "\n"
        );
        let t = parse_player("org.mpris.MediaPlayer2.spotify", out).unwrap();
        assert_eq!(t.title, "Song Title");
        assert_eq!(t.artist, "Artist One, Artist Two");
        assert_eq!(t.album, "Album Name");
        assert_eq!(t.duration_ms, Some(215_000));
        assert_eq!(t.position_ms, Some(42_500));
        assert!(t.playing);
        assert_eq!(t.art_url.as_deref(), Some("https://i.scdn.co/image/abc"));
        // paused, no length, no art, a browser tab
        let out = concat!(r#"{"type":"s","data":"Paused"}"#, "\n", r#"{"type":"a{sv}","data":{"xesam:title":{"type":"s","data":"A video"}}}"#, "\n", r#"{"type":"x","data":0}"#);
        let t = parse_player("x", out).unwrap();
        assert!(!t.playing && t.duration_ms.is_none() && t.art_url.is_none() && t.artist.is_empty());
        // stopped player without a title: nothing
        assert!(parse_player("x", concat!(r#"{"type":"s","data":"Stopped"}"#, "\n", r#"{"type":"a{sv}","data":{}}"#)).is_none());
    }
}
