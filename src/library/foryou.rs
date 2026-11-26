//! "For you" (multi-user phase 6): suggestions on the start page, per person.
//!
//! - **Recently played:** the albums you played last.
//! - **Played a lot, not lately:** albums with at least three plays of yours, none in 30 days.
//! - **More like your favourites:** albums of artists you don't know yet that share genres and
//!   tags with your favourites and your most played artists ("seed" artists), with the seed
//!   artist they're most like.
//! - **New from artists you like:** albums that came into the library in the last 30 days (after
//!   the library's first scan) by your seed artists.
//!
//! `user` None: the household's (guests, before accounts).

use std::collections::{HashMap, HashSet};

use anyhow::Result;
use rusqlite::params;
use serde::Serialize;

use super::{Album, Library};

#[derive(Debug, Clone, Serialize)]
pub struct Suggestion {
    #[serde(flatten)]
    pub album: Album,
    /// Why (an artist it's like).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub like: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ForYou {
    pub recent: Vec<Album>,
    pub lately: Vec<Album>,
    pub like: Vec<Suggestion>,
    pub new: Vec<Album>,
}

const DAY_MS: i64 = 86_400_000;

fn genres(g: &str) -> impl Iterator<Item = String> + '_ {
    g.split([';', ',', '/']).map(|x| x.trim().to_lowercase()).filter(|x| !x.is_empty())
}

impl Library {
    /// When the library's first scan ended (albums before it aren't "new").
    pub fn library_born(&self) -> Option<i64> {
        self.meta_value("library_born").and_then(|v| v.parse().ok())
    }

    pub fn note_library_born(&self) {
        if self.library_born().is_none() {
            let _ = self.set_meta_value("library_born", Some(&(chrono::Utc::now().timestamp()).to_string()));
        }
    }

    pub fn for_you(&self, user: Option<i64>) -> Result<ForYou> {
        let now = chrono::Utc::now().timestamp_millis();
        let fav_user = user.unwrap_or(0);
        let (recent_ids, lately_ids, played, fav_keys) = {
            let c = self.conn.lock();
            let ids = |sql: &str, p: &[&dyn rusqlite::ToSql]| -> Result<Vec<i64>> {
                let mut st = c.prepare(sql)?;
                let r = st.query_map(p, |r| r.get(0))?;
                Ok(r.collect::<rusqlite::Result<_>>()?)
            };
            let recent = ids(
                "SELECT album_id FROM plays WHERE album_id > 0 AND (?1 IS NULL OR user_id = ?1) GROUP BY album_id ORDER BY MAX(started) DESC LIMIT 10",
                &[&user],
            )?;
            let lately = ids(
                "SELECT album_id FROM plays WHERE album_id > 0 AND (?1 IS NULL OR user_id = ?1)
                  GROUP BY album_id HAVING SUM(counted) >= 3 AND MAX(started) < ?2 ORDER BY SUM(counted) DESC, MAX(started) DESC LIMIT 10",
                &[&user, &(now - 30 * DAY_MS)],
            )?;
            // artists you play (counted plays), by name
            let played: HashMap<String, i64> = {
                let mut st = c.prepare("SELECT lower(trim(artist)), SUM(counted) FROM plays WHERE (?1 IS NULL OR user_id = ?1) AND trim(artist) != '' GROUP BY 1")?;
                let r = st.query_map([user], |r| Ok((r.get(0)?, r.get(1)?)))?;
                r.collect::<rusqlite::Result<_>>()?
            };
            // favourite artists (by name), also those of favourite albums and tracks
            let fav: HashSet<String> = {
                let mut st = c.prepare(
                    "SELECT key FROM favorites WHERE kind = 'artist' AND user_id = ?1
                     UNION SELECT lower(trim(ar.name)) FROM favorites f JOIN albums al JOIN artists ar ON ar.id = al.artist_id
                       WHERE f.kind = 'album' AND f.user_id = ?1 AND f.key = lower(trim(ar.name)) || char(31) || lower(trim(al.title))
                     UNION SELECT lower(trim(t.artist)) FROM favorites f JOIN tracks t ON f.kind = 'track' AND f.user_id = ?1 AND f.key = t.path",
                )?;
                let r = st.query_map([fav_user], |r| r.get(0))?;
                r.collect::<rusqlite::Result<_>>()?
            };
            (recent, lately, played, fav)
        };
        // seed artists: favourites, and the five most played (at least two plays)
        let mut top: Vec<(&String, &i64)> = played.iter().filter(|(_, n)| **n >= 2).collect();
        top.sort_by(|a, b| b.1.cmp(a.1).then(a.0.cmp(b.0)));
        let mut seeds: HashSet<String> = fav_keys.clone();
        seeds.extend(top.iter().take(5).map(|(k, _)| (*k).clone()));
        let albums = |ids: &[i64]| -> Result<Vec<Album>> { Ok(ids.iter().filter_map(|id| self.album(*id).ok().flatten()).collect()) };
        let recent = albums(&recent_ids)?;
        let lately = albums(&lately_ids)?;
        // each album's genres and tags; each artist's (album artist) albums
        let (by_album, artist_of): (HashMap<i64, HashSet<String>>, HashMap<i64, String>) = {
            let c = self.conn.lock();
            let mut by_album: HashMap<i64, HashSet<String>> = HashMap::new();
            let mut artist_of = HashMap::new();
            let mut st = c.prepare("SELECT al.id, lower(trim(ar.name)), COALESCE(t.genre, '') FROM albums al JOIN artists ar ON ar.id = al.artist_id JOIN tracks t ON t.album_id = al.id")?;
            let rows = st.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?)))?;
            for row in rows {
                let (id, artist, g) = row?;
                artist_of.insert(id, artist);
                by_album.entry(id).or_default().extend(genres(&g).map(|x| format!("g:{x}")));
            }
            let mut st = c.prepare("SELECT album_id, tag_id FROM album_tags_eff")?;
            let rows = st.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)))?;
            for row in rows {
                let (id, tag) = row?;
                by_album.entry(id).or_default().insert(format!("t:{tag}"));
            }
            (by_album, artist_of)
        };
        // what the seed artists sound like: genre/tag → weight; and each seed artist's set
        let mut weight: HashMap<&str, f64> = HashMap::new();
        let mut seed_sets: HashMap<&str, HashSet<&str>> = HashMap::new();
        for (id, set) in &by_album {
            let artist = artist_of.get(id).map(String::as_str).unwrap_or("");
            if seeds.contains(artist) {
                for x in set {
                    *weight.entry(x.as_str()).or_insert(0.0) += 1.0;
                    seed_sets.entry(artist).or_default().insert(x.as_str());
                }
            }
        }
        let mut scored: Vec<(f64, i64, String)> = Vec::new();
        for (id, set) in &by_album {
            let artist = artist_of.get(id).map(String::as_str).unwrap_or("");
            if artist.is_empty() || seeds.contains(artist) || played.get(artist).copied().unwrap_or(0) >= 3 || super::is_placeholder_artist(artist) {
                continue;
            }
            let score: f64 = set.iter().filter_map(|x| weight.get(x.as_str())).sum();
            if score <= 0.0 {
                continue;
            }
            let like = seed_sets.iter().map(|(a, s)| (set.iter().filter(|x| s.contains(x.as_str())).count(), *a)).max_by(|x, y| x.0.cmp(&y.0).then(y.1.cmp(x.1))).map(|x| x.1.to_string()).unwrap_or_default();
            scored.push((score, *id, like));
        }
        scored.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal).then(a.1.cmp(&b.1)));
        let mut per_artist: HashMap<String, usize> = HashMap::new();
        let mut like = Vec::new();
        for (_, id, seed) in scored {
            let artist = artist_of.get(&id).cloned().unwrap_or_default();
            let n = per_artist.entry(artist).or_insert(0);
            if *n >= 2 {
                continue;
            }
            *n += 1;
            if let Some(album) = self.album(id)? {
                // the seed artist's name as written in the library
                let shown = self.artists(None)?.into_iter().find(|a| a.name.trim().to_lowercase() == seed).map(|a| a.name).unwrap_or(seed);
                like.push(Suggestion { album, like: Some(shown) });
            }
            if like.len() >= 10 {
                break;
            }
        }
        // new albums by seed artists (after the first scan, within 30 days)
        let new_ids: Vec<i64> = {
            let born = self.library_born().unwrap_or(i64::MAX);
            let since = born.max(now / 1000 - 30 * 86_400);
            let c = self.conn.lock();
            let mut st = c.prepare("SELECT al.id, lower(trim(ar.name)) FROM albums al JOIN artists ar ON ar.id = al.artist_id WHERE al.added_at > ?1 ORDER BY al.added_at DESC, al.id DESC")?;
            let rows = st.query_map(params![since], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))?;
            rows.filter_map(|r| r.ok()).filter(|(_, a)| seeds.contains(a)).map(|(id, _)| id).take(10).collect()
        };
        let new = albums(&new_ids)?;
        Ok(ForYou { recent, lately, like, new })
    }
}
