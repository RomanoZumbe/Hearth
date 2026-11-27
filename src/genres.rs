//! Genres from MusicBrainz for albums whose files carry none. Runs in the background (shares
//! the MusicBrainz pacing with artwork lookups): finds the album's release group by exact
//! artist + title, takes its genres (most votes first), else the artist's. Results become tags
//! in the Genre category (see `library::tags`); misses are retried after 30 days, errors daily.

use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use serde_json::Value;

use crate::events::{Event, EventTx};
use crate::library::tags::genre_title;
use crate::library::Library;
use crate::metadata;

const MAX_GENRES: usize = 4;
const IDLE: Duration = Duration::from_secs(600);

/// Genre names of a MusicBrainz entity with `inc=genres`, most votes first; minor ones (under a
/// quarter of the top vote count) are left out.
pub fn top_genres(v: &Value, max: usize) -> Vec<String> {
    let mut g: Vec<(i64, String)> = v["genres"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|x| Some((x["count"].as_i64().unwrap_or(0), x["name"].as_str()?.to_string())))
        .collect();
    g.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    let top = g.first().map(|x| x.0).unwrap_or(0);
    g.into_iter().filter(|(c, _)| *c * 4 >= top && *c > 0).take(max).map(|(_, n)| genre_title(&n)).collect()
}

fn lookup(client: &mut metadata::Client, artist: &str, title: &str) -> Result<Option<Vec<String>>> {
    let Some(rg) = client.find_release_groups(artist, title)?.into_iter().next() else { return Ok(None) };
    let g = client.mb(&format!("release-group/{rg}?inc=genres+artist-credits&fmt=json"))?;
    let genres = top_genres(&g, MAX_GENRES);
    if !genres.is_empty() {
        return Ok(Some(genres));
    }
    // Lesser-known albums often have no genres of their own; the artist usually does.
    if let Some(aid) = g["artist-credit"][0]["artist"]["id"].as_str() {
        let a = client.mb(&format!("artist/{aid}?inc=genres&fmt=json"))?;
        let genres = top_genres(&a, 3);
        if !genres.is_empty() {
            return Ok(Some(genres));
        }
    }
    Ok(Some(Vec::new()))
}

/// An album's year (its first release) and genres, from its release group at MusicBrainz:
/// found through a release (`release`: its id) or by exact artist + title. Genres fall back to
/// the artist's. `None`: not found.
pub fn album_facts(release: Option<&str>, artist: &str, title: &str) -> Result<Option<(Option<i64>, Vec<String>)>> {
    let mut client = metadata::client();
    let rg = match release.filter(|r| !r.is_empty() && r.len() <= 64 && r.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')) {
        Some(r) => client.mb(&format!("release/{r}?inc=release-groups&fmt=json"))?["release-group"]["id"].as_str().map(str::to_string),
        None if !title.trim().is_empty() => client.find_release_groups(artist, title)?.into_iter().next(),
        None => None,
    };
    let Some(rg) = rg else { return Ok(None) };
    let g = client.mb(&format!("release-group/{rg}?inc=genres+artist-credits&fmt=json"))?;
    let year = g["first-release-date"].as_str().and_then(|d| d.get(..4)).and_then(|y| y.parse::<i64>().ok()).filter(|y| (1000..=9999).contains(y));
    let mut genres = top_genres(&g, MAX_GENRES);
    if genres.is_empty() {
        if let Some(aid) = g["artist-credit"][0]["artist"]["id"].as_str() {
            genres = top_genres(&client.mb(&format!("artist/{aid}?inc=genres&fmt=json"))?, 3);
        }
    }
    Ok(Some((year, genres)))
}

/// Fill a draft's year and genre where they're empty (a recording or rip that has an album name).
pub fn fill_draft(lib: &Library, id: i64) {
    let Ok(Some(d)) = lib.draft(id) else { return };
    if d.year.is_some() && !d.genre.trim().is_empty() {
        return;
    }
    let (artist, _) = crate::drafts::album_artist_of(&d);
    match album_facts(d.mb_release.as_deref(), &artist, &d.album) {
        Ok(Some((year, genres))) => {
            let edit = crate::library::drafts::DraftEdit {
                year: if d.year.is_none() { year.map(Some) } else { None },
                genre: if d.genre.trim().is_empty() && !genres.is_empty() { Some(genres.join("; ")) } else { None },
                ..Default::default()
            };
            if let Err(e) = lib.edit_draft(id, &edit) {
                tracing::debug!("draft {id}: year/genre: {e:#}");
            }
        }
        Ok(None) => tracing::debug!("draft {id}: no release group for {artist:?} – {:?}", d.album),
        Err(e) => tracing::debug!("draft {id}: year/genre lookup: {e:#}"),
    }
}

pub fn start(lib: Arc<Library>, events: EventTx) {
    std::thread::Builder::new()
        .name("genres".into())
        .spawn(move || {
            // Let the initial scan and artwork lookups get going first.
            std::thread::sleep(Duration::from_secs(8));
            let mut client = metadata::client();
            loop {
                let tasks = lib.albums_needing_genres(20).unwrap_or_default();
                if tasks.is_empty() {
                    std::thread::sleep(IDLE);
                    continue;
                }
                for t in tasks {
                    let (status, genres) = match lookup(&mut client, &t.artist, &t.title) {
                        Ok(Some(g)) if !g.is_empty() => ("ok", g),
                        Ok(_) => ("missing", Vec::new()),
                        Err(e) => {
                            tracing::debug!("genres: lookup for {} – {} failed: {e:#}", t.artist, t.title);
                            ("error", Vec::new())
                        }
                    };
                    if status == "ok" {
                        tracing::info!("genres: {} – {}: {}", t.artist, t.title, genres.join(", "));
                    }
                    match lib.store_album_genres(&t.key, status, &genres) {
                        Ok(()) if status == "ok" => {
                            let _ = events.send(Event::TagsChanged);
                        }
                        Ok(()) => {}
                        Err(e) => tracing::warn!("genres: storing failed: {e:#}"),
                    }
                }
            }
        })
        .expect("spawn genres thread");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_main_genres() {
        let v = serde_json::json!({"genres": [
            {"name": "alternative rock", "count": 12}, {"name": "art rock", "count": 3},
            {"name": "space rock", "count": 2}, {"name": "progressive rock", "count": 5}]});
        assert_eq!(top_genres(&v, 4), ["Alternative Rock", "Progressive Rock", "Art Rock"]);
        assert!(top_genres(&serde_json::json!({}), 4).is_empty());
    }
}
