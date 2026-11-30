//! What the desktop plays on Windows: the media sessions (Global System Media Transport
//! Controls) that players and browsers publish: title, artist, album, position, the app.

use windows::Media::Control::{GlobalSystemMediaTransportControlsSessionManager as Manager, GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status};

use crate::platform::{NowPlaying, Track};

pub struct MediaSessions;

/// 100 ns units → ms.
fn ms(t: windows::Foundation::TimeSpan) -> u64 {
    (t.Duration.max(0) / 10_000) as u64
}

fn read() -> windows::core::Result<Option<Track>> {
    let manager = Manager::RequestAsync()?.join()?;
    let sessions = manager.GetSessions()?;
    let mut paused = None;
    for s in sessions {
        let props = s.TryGetMediaPropertiesAsync()?.join()?;
        let title = props.Title()?.to_string_lossy();
        if title.trim().is_empty() {
            continue;
        }
        let playing = s.GetPlaybackInfo()?.PlaybackStatus()? == Status::Playing;
        let tl = s.GetTimelineProperties()?;
        let end = ms(tl.EndTime()?);
        let app = s.SourceAppUserModelId()?.to_string_lossy();
        let t = Track {
            player: player_name(&app),
            title: title.trim().to_string(),
            artist: props.Artist()?.to_string_lossy().trim().to_string(),
            album: props.AlbumTitle()?.to_string_lossy().trim().to_string(),
            duration_ms: (end > 0).then_some(end),
            position_ms: Some(ms(tl.Position()?)),
            playing,
            art_url: None,
        };
        if playing {
            return Ok(Some(t));
        }
        paused.get_or_insert(t);
    }
    Ok(paused)
}

/// "Spotify.exe" / "SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify" → "Spotify".
fn player_name(app: &str) -> String {
    let base = app.rsplit('!').next().unwrap_or(app);
    let base = base.trim_end_matches(".exe").trim_end_matches(".EXE");
    let base = base.rsplit('.').next().unwrap_or(base);
    let mut c = base.chars();
    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
}

impl NowPlaying for MediaSessions {
    fn now_playing(&self) -> Option<Track> {
        match read() {
            Ok(t) => t,
            Err(e) => {
                static SAID: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
                if !SAID.swap(true, std::sync::atomic::Ordering::Relaxed) {
                    tracing::info!("can't read Windows' media sessions ({e}): what plays here isn't reported");
                }
                None
            }
        }
    }

    /// The same code as Linux's MPRIS: "the machine's media player".
    fn source(&self) -> &'static str {
        "mpris"
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn player_names() {
        assert_eq!(super::player_name("Spotify.exe"), "Spotify");
        assert_eq!(super::player_name("SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify"), "Spotify");
        assert_eq!(super::player_name("MSEdge"), "MSEdge");
    }
}
