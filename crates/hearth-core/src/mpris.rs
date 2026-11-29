//! What the desktop's media player is playing, through MPRIS on the session bus, read with
//! `busctl --user --json=short` (part of systemd; no extra dependency). Used while system sound
//! is captured: by a bridge, which sends it to the server (InputMeta, message 28), and by the
//! server for its own machine's system audio.

use std::process::Command;
use std::time::Duration;

use serde_json::Value;

/// While `keep()` holds: report what the media player plays (as InputMeta for input `dev`)
/// when it changes, on a jump in position (seeking) and every 30 s; polls every 2 s. At the end
/// an empty report clears it again (if anything was reported).
pub fn watch(dev: &str, keep: impl Fn() -> bool, mut report: impl FnMut(crate::proto::InputMeta)) {
    use crate::proto::InputMeta;
    let mut last: Option<InputMeta> = None;
    let mut sent_at = std::time::Instant::now();
    let mut art_cache: Option<(String, Option<String>)> = None;
    while keep() {
        let m = match now_playing() {
            Some(t) => {
                let (art_url, art) = match t.art_url.as_deref() {
                    Some(u) if u.starts_with("http://") || u.starts_with("https://") => (Some(u.to_string()), None),
                    Some(u) if u.starts_with("file://") => {
                        if art_cache.as_ref().is_none_or(|(k, _)| k != u) {
                            art_cache = Some((u.to_string(), local_art(u).map(|d| crate::b64::encode(&d))));
                        }
                        (None, art_cache.as_ref().and_then(|(_, a)| a.clone()))
                    }
                    _ => (None, None),
                };
                InputMeta {
                    dev: dev.into(),
                    title: t.title,
                    artist: t.artist,
                    album: t.album,
                    duration_ms: t.duration_ms,
                    position_ms: t.position_ms,
                    playing: t.playing,
                    art_url,
                    art,
                    source: Some("mpris".into()),
                    player: Some(t.player),
                    mbid: None,
                }
            }
            None => InputMeta { dev: dev.into(), ..Default::default() },
        };
        let same = |a: &InputMeta, b: &InputMeta| {
            a.title == b.title && a.artist == b.artist && a.album == b.album && a.playing == b.playing && a.art_url == b.art_url && a.art.is_some() == b.art.is_some() && a.player == b.player
        };
        // a jump in position (seeking) is a change too
        let jumped = last.as_ref().is_some_and(|l| {
            let expected = l.position_ms.map(|p| p + if l.playing { sent_at.elapsed().as_millis() as u64 } else { 0 });
            matches!((expected, m.position_ms), (Some(e), Some(p)) if e.abs_diff(p) > 3000)
        });
        let refresh = !m.title.is_empty() && sent_at.elapsed() >= Duration::from_secs(30);
        if last.as_ref().is_none_or(|l| !same(l, &m)) || jumped || refresh {
            if last.is_some() || !m.title.is_empty() {
                report(m.clone());
            }
            sent_at = std::time::Instant::now();
            last = Some(m);
        }
        // poll every 2 s, but notice the end within a quarter second
        for _ in 0..8 {
            if !keep() {
                break;
            }
            std::thread::sleep(Duration::from_millis(250));
        }
    }
    if last.is_some_and(|l| !l.title.is_empty()) {
        report(InputMeta { dev: dev.into(), ..Default::default() });
    }
}

/// A player's state as read from MPRIS.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Track {
    pub player: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub duration_ms: Option<u64>,
    pub position_ms: Option<u64>,
    pub playing: bool,
    pub art_url: Option<String>,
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
pub fn parse_names(json: &str) -> Vec<String> {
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
pub fn parse_player(player: &str, out: &str) -> Option<Track> {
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
pub fn now_playing() -> Option<Track> {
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

/// A cover the server can't fetch (`file://`): read it here (at most 512 KB, JPEG/PNG/WebP).
pub fn local_art(url: &str) -> Option<Vec<u8>> {
    let path = url.strip_prefix("file://")?;
    let path = percent_decode(path);
    let meta = std::fs::metadata(&path).ok()?;
    if !meta.is_file() || meta.len() > 512 * 1024 {
        return None;
    }
    let data = std::fs::read(&path).ok()?;
    let ok = data.starts_with(&[0xFF, 0xD8, 0xFF]) || data.starts_with(b"\x89PNG\r\n\x1a\n") || (data.len() > 12 && &data[..4] == b"RIFF" && &data[8..12] == b"WEBP");
    ok.then_some(data)
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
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

    #[test]
    fn file_urls() {
        assert_eq!(percent_decode("/home/a%20b/c%C3%A4.jpg"), "/home/a b/cä.jpg");
        assert!(local_art("https://x/y.jpg").is_none());
    }
}
