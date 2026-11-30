//! What the desktop's media player is playing (MPRIS on Linux, through the platform's
//! [`crate::platform::NowPlaying`]). Used while system sound is captured: by a bridge, which
//! sends it to the server (InputMeta, message 28), and by the server for its own machine's
//! system audio.

use std::time::Duration;

pub use crate::platform::Track;

/// What plays now (see [`crate::platform::NowPlaying::now_playing`]).
pub fn now_playing() -> Option<Track> {
    crate::platform::current().now_playing.now_playing()
}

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
                    source: Some(crate::platform::current().now_playing.source().into()),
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
    fn file_urls() {
        assert_eq!(percent_decode("/home/a%20b/c%C3%A4.jpg"), "/home/a b/cä.jpg");
        assert!(local_art("https://x/y.jpg").is_none());
    }
}
