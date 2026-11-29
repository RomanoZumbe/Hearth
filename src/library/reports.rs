//! Reports over `plays` (the listening history): top lists, time patterns, places, and totals.
//! Every report takes a period and filters (zone, kind of source, medium) and counts either
//! plays (counted ones, by the Last.fm rule) or listening time (everything heard, skips too).
//! Times are bucketed in the server's local time zone.

use anyhow::{Result, bail};
use rusqlite::types::Value as Sql;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::Library;

/// What every report is about.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct Scope {
    /// Start and end of the period (ms); absent: everything.
    pub from: Option<i64>,
    pub to: Option<i64>,
    pub zone: Option<String>,
    /// Plays on any of these speakers (alone or in a group); used instead of `zone` when set.
    pub outputs: Option<Vec<String>>,
    /// 'library', 'radio', 'input', 'stream'.
    pub kind: Option<String>,
    pub medium: Option<String>,
    /// One person's plays (multi-user): those they started and those they listened along to.
    pub user: Option<i64>,
    /// With `user`: only "started" or only "along" (listened along in a shared session).
    pub how: Option<String>,
}

impl Scope {
    /// The WHERE clause (on table alias `p`) and its parameters.
    fn sql(&self) -> (String, Vec<Sql>) {
        let mut w = vec!["p.started >= ?".to_string(), "p.started < ?".to_string()];
        let mut a = vec![Sql::Integer(self.from.unwrap_or(0)), Sql::Integer(self.to.unwrap_or(i64::MAX))];
        match (&self.outputs, &self.zone) {
            (Some(o), _) => w.push(super::plays::outputs_clause(o)),
            (None, Some(z)) => {
                w.push("p.zone_id = ?".into());
                a.push(Sql::Text(z.clone()));
            }
            _ => {}
        }
        if let Some(k) = &self.kind {
            w.push("p.kind = ?".into());
            a.push(Sql::Text(k.clone()));
        }
        if let Some(m) = &self.medium {
            w.push("p.medium = ?".into());
            a.push(Sql::Text(m.clone()));
        }
        if let Some(u) = self.user {
            let along = format!("%,{u},%");
            match self.how.as_deref() {
                Some("started") => {
                    w.push("p.user_id = ?".into());
                    a.push(Sql::Integer(u));
                }
                Some("along") => {
                    w.push("p.along LIKE ?".into());
                    a.push(Sql::Text(along));
                }
                _ => {
                    w.push("(p.user_id = ? OR p.along LIKE ?)".into());
                    a.push(Sql::Integer(u));
                    a.push(Sql::Text(along));
                }
            }
        }
        (w.join(" AND "), a)
    }
}

/// One row of a ranked or grouped report.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Row {
    pub key: String,
    pub label: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub sub: String,
    /// Counted plays.
    pub plays: i64,
    /// Everything heard (ms), skips included.
    pub time_ms: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub album_id: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub track_id: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub artist_id: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub art_url: Option<String>,
}

fn order(measure: &str) -> &'static str {
    if measure == "time" { "time_ms DESC, plays DESC" } else { "plays DESC, time_ms DESC" }
}

const SUMS: &str = "SUM(p.counted) AS plays, SUM(p.played_ms) AS time_ms";

/// The local-time expression of a play's start, for strftime.
const LOCAL: &str = "p.started / 1000, 'unixepoch', 'localtime'";

impl Library {
    /// Top artists, albums, tracks, genres or a tag category's tags.
    pub fn report_top(&self, scope: &Scope, by: &str, measure: &str, limit: usize) -> Result<Vec<Row>> {
        let (w, args) = scope.sql();
        let limit = limit.clamp(1, 500);
        let ord = order(measure);
        let sql = match by {
            "artist" => format!(
                "SELECT lower(trim(p.artist)) AS k, MIN(p.artist), '', {SUMS}, NULL, NULL,
                        (SELECT a.id FROM artists a WHERE lower(trim(a.name)) = lower(trim(p.artist)) LIMIT 1) FROM plays p
                  WHERE {w} AND trim(p.artist) != '' GROUP BY k HAVING plays > 0 OR time_ms > 0 ORDER BY {ord} LIMIT {limit}"
            ),
            "album" => format!(
                "SELECT lower(trim(p.album)) || char(31) || lower(trim(COALESCE(NULLIF(p.album_artist, ''), p.artist))) AS k, MIN(p.album),
                        MIN(COALESCE(NULLIF(p.album_artist, ''), p.artist)), {SUMS}, MAX(p.album_id), NULL, NULL FROM plays p
                  WHERE {w} AND trim(p.album) != '' AND p.kind != 'radio' GROUP BY k ORDER BY {ord} LIMIT {limit}"
            ),
            "track" => format!(
                "SELECT COALESCE(CAST(p.track_id AS TEXT), lower(trim(p.title)) || char(31) || lower(trim(p.artist))) AS k, MIN(p.title), MIN(p.artist),
                        {SUMS}, MAX(p.album_id), MAX(p.track_id), NULL FROM plays p
                  WHERE {w} GROUP BY k ORDER BY {ord} LIMIT {limit}"
            ),
            "genre" => self.tag_report_sql(&w, ord, limit, "(SELECT id FROM tag_categories WHERE kind = 'genre')"),
            other => match other.strip_prefix("tag:").and_then(|c| c.parse::<i64>().ok()) {
                Some(cat) => self.tag_report_sql(&w, ord, limit, &cat.to_string()),
                None => bail!("top: by artist, album, track, genre or tag:<category id>"),
            },
        };
        let c = self.conn.lock();
        let mut st = c.prepare(&sql)?;
        let rows = st.query_map(rusqlite::params_from_iter(args.iter()), |r| {
            let album_id: Option<i64> = r.get(5)?;
            let artist_id: Option<i64> = r.get(7)?;
            Ok(Row {
                key: r.get(0)?,
                label: r.get(1)?,
                sub: r.get::<_, Option<String>>(2)?.unwrap_or_default(),
                plays: r.get::<_, Option<i64>>(3)?.unwrap_or(0),
                time_ms: r.get::<_, Option<i64>>(4)?.unwrap_or(0),
                album_id,
                track_id: r.get(6)?,
                artist_id,
                art_url: album_id.filter(|a| *a > 0).map(|a| format!("/api/albums/{a}/art")).or_else(|| artist_id.map(|a| format!("/api/artists/{a}/image"))),
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Plays by tag: a track's own tags and its album's, once each (library plays only).
    fn tag_report_sql(&self, w: &str, ord: &str, limit: usize, category: &str) -> String {
        format!(
            "WITH pt AS (
                 SELECT DISTINCT p.id AS pid, x.tag_id FROM plays p
                   JOIN (SELECT e.track_id AS tid, e.tag_id FROM track_tags_eff e
                         UNION SELECT t.id, a.tag_id FROM tracks t JOIN album_tags_eff a ON a.album_id = t.album_id) x ON x.tid = p.track_id
                  WHERE {w} AND p.kind = 'library')
             SELECT CAST(g.id AS TEXT), g.name, '', SUM(p.counted) AS plays, SUM(p.played_ms) AS time_ms, NULL, NULL, NULL
               FROM pt JOIN plays p ON p.id = pt.pid JOIN tags g ON g.id = pt.tag_id
              WHERE g.category_id = {category} GROUP BY g.id ORDER BY {ord} LIMIT {limit}"
        )
    }

    /// Time patterns: `hour_weekday` (7 × 24), or a series per `day`, `week` or `month`.
    pub fn report_time(&self, scope: &Scope, by: &str) -> Result<Value> {
        let (w, args) = scope.sql();
        let c = self.conn.lock();
        match by {
            "hour_weekday" => {
                // weekday 0 = Monday … 6 = Sunday
                let sql = format!(
                    "SELECT (CAST(strftime('%w', {LOCAL}) AS INTEGER) + 6) % 7, CAST(strftime('%H', {LOCAL}) AS INTEGER), {SUMS}
                       FROM plays p WHERE {w} GROUP BY 1, 2"
                );
                let mut plays = vec![vec![0i64; 24]; 7];
                let mut time = vec![vec![0i64; 24]; 7];
                let mut st = c.prepare(&sql)?;
                let mut rows = st.query(rusqlite::params_from_iter(args.iter()))?;
                while let Some(r) = rows.next()? {
                    let (d, h): (i64, i64) = (r.get(0)?, r.get(1)?);
                    plays[d as usize][h as usize] = r.get::<_, Option<i64>>(2)?.unwrap_or(0);
                    time[d as usize][h as usize] = r.get::<_, Option<i64>>(3)?.unwrap_or(0);
                }
                Ok(json!({ "by": "hour_weekday", "plays": plays, "time_ms": time }))
            }
            "day" | "week" | "month" => {
                let bucket = match by {
                    "day" => format!("strftime('%Y-%m-%d', {LOCAL})"),
                    // ISO-like week: the Monday it starts on
                    "week" => format!("date({LOCAL}, '-' || ((CAST(strftime('%w', {LOCAL}) AS INTEGER) + 6) % 7) || ' days')"),
                    _ => format!("strftime('%Y-%m', {LOCAL})"),
                };
                let sql = format!("SELECT {bucket} AS b, {SUMS} FROM plays p WHERE {w} GROUP BY b ORDER BY b");
                let mut st = c.prepare(&sql)?;
                let rows: Vec<Value> = st
                    .query_map(rusqlite::params_from_iter(args.iter()), |r| {
                        Ok(json!({ "key": r.get::<_, String>(0)?, "plays": r.get::<_, Option<i64>>(1)?.unwrap_or(0), "time_ms": r.get::<_, Option<i64>>(2)?.unwrap_or(0) }))
                    })?
                    .collect::<rusqlite::Result<_>>()?;
                Ok(json!({ "by": by, "series": rows }))
            }
            _ => bail!("time: by hour_weekday, day, week or month"),
        }
    }

    /// Places: by `zone`, `speaker`, `source` (kind), `medium` or `quality`.
    pub fn report_places(&self, scope: &Scope, by: &str, measure: &str) -> Result<Vec<Row>> {
        let (w, args) = scope.sql();
        let ord = order(measure);
        let sql = match by {
            // each combination of speakers is a place of its own (a group isn't its first speaker's zone)
            "zone" => format!(
                "SELECT CASE WHEN p.outputs IN ('', '[]') THEN COALESCE(p.input_id, p.zone_id, '')
                             ELSE (SELECT group_concat(id, '+') FROM (SELECT json_extract(o.value, '$.id') AS id FROM json_each(p.outputs) o ORDER BY id)) END AS k,
                        MAX(p.zone_name), '', {SUMS} FROM plays p WHERE {w} GROUP BY k ORDER BY {ord}"
            ),
            "speaker" => format!(
                "SELECT json_extract(o.value, '$.id'), MIN(json_extract(o.value, '$.name')), MIN(json_extract(o.value, '$.kind')), {SUMS}
                   FROM plays p, json_each(p.outputs) o WHERE {w} GROUP BY 1 ORDER BY {ord}"
            ),
            "source" => format!("SELECT p.kind, p.kind, '', {SUMS} FROM plays p WHERE {w} GROUP BY 1 ORDER BY {ord}"),
            "medium" => format!("SELECT COALESCE(p.medium, ''), COALESCE(p.medium, ''), '', {SUMS} FROM plays p WHERE {w} AND p.kind = 'input' GROUP BY 1 ORDER BY {ord}"),
            "quality" => format!(
                "SELECT CASE WHEN p.lossless = 1 AND (COALESCE(p.rate, 0) > 48000 OR COALESCE(p.bits, 0) > 16) THEN 'hires'
                             WHEN p.lossless = 1 THEN 'lossless' WHEN p.lossless = 0 THEN 'lossy' ELSE 'unknown' END AS q,
                        '', '', {SUMS} FROM plays p WHERE {w} GROUP BY q ORDER BY {ord}"
            ),
            _ => bail!("places: by zone, speaker, source, medium or quality"),
        };
        let c = self.conn.lock();
        let mut st = c.prepare(&sql)?;
        let rows = st.query_map(rusqlite::params_from_iter(args.iter()), |r| {
            let key: String = r.get::<_, Option<String>>(0)?.unwrap_or_default();
            let label: String = r.get::<_, Option<String>>(1)?.filter(|l| !l.is_empty()).unwrap_or_else(|| key.clone());
            Ok(Row {
                label: match by {
                    "quality" => match key.as_str() {
                        "hires" => "Hi-res",
                        "lossless" => "Lossless",
                        "lossy" => "Lossy",
                        _ => "Unknown",
                    }
                    .to_string(),
                    "source" => match key.as_str() {
                        "library" => "Library",
                        "radio" => "Radio",
                        "input" => "Live inputs",
                        "stream" => "Streaming",
                        k => k,
                    }
                    .to_string(),
                    "medium" if key.is_empty() => "No medium".into(),
                    _ => label,
                },
                key,
                sub: r.get::<_, Option<String>>(2)?.unwrap_or_default(),
                plays: r.get::<_, Option<i64>>(3)?.unwrap_or(0),
                time_ms: r.get::<_, Option<i64>>(4)?.unwrap_or(0),
                album_id: None,
                track_id: None,
                artist_id: None,
                art_url: None,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Totals: plays, time, skips, how many artists/albums/tracks, sessions (a pause of more
    /// than 30 minutes starts a new one), the longest session, day streaks.
    pub fn report_summary(&self, scope: &Scope) -> Result<Value> {
        let (w, args) = scope.sql();
        let c = self.conn.lock();
        let (plays, time, skips, artists, albums, tracks, first, last): (i64, i64, i64, i64, i64, i64, Option<i64>, Option<i64>) = c.query_row(
            &format!(
                "SELECT COALESCE(SUM(p.counted), 0), COALESCE(SUM(p.played_ms), 0), COALESCE(SUM(p.skipped), 0),
                        COUNT(DISTINCT CASE WHEN p.counted = 1 AND trim(p.artist) != '' THEN lower(trim(p.artist)) END),
                        COUNT(DISTINCT CASE WHEN p.counted = 1 AND trim(p.album) != '' AND p.kind != 'radio' THEN lower(trim(p.album)) || char(31) || lower(trim(COALESCE(NULLIF(p.album_artist, ''), p.artist))) END),
                        COUNT(DISTINCT CASE WHEN p.counted = 1 THEN COALESCE(CAST(p.track_id AS TEXT), lower(p.title) || char(31) || lower(p.artist)) END),
                        MIN(p.started), MAX(p.started)
                   FROM plays p WHERE {w}"
            ),
            rusqlite::params_from_iter(args.iter()),
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?)),
        )?;
        // sessions: plays in time order, a gap over 30 minutes starts a new one
        let spans: Vec<(i64, i64)> = {
            let mut st = c.prepare(&format!("SELECT p.started, COALESCE(p.ended, p.started + p.played_ms) FROM plays p WHERE {w} ORDER BY p.started"))?;
            let r = st.query_map(rusqlite::params_from_iter(args.iter()), |r| Ok((r.get(0)?, r.get(1)?)))?;
            r.collect::<rusqlite::Result<_>>()?
        };
        let mut sessions = 0;
        let mut longest = (0i64, 0i64, 0i64); // (length ms, start, end)
        let mut cur: Option<(i64, i64)> = None;
        for (s, e) in spans {
            match cur {
                Some((cs, ce)) if s - ce <= 30 * 60_000 => cur = Some((cs, ce.max(e))),
                _ => {
                    if let Some((cs, ce)) = cur {
                        if ce - cs > longest.0 {
                            longest = (ce - cs, cs, ce);
                        }
                    }
                    sessions += 1;
                    cur = Some((s, e));
                }
            }
        }
        if let Some((cs, ce)) = cur {
            if ce - cs > longest.0 {
                longest = (ce - cs, cs, ce);
            }
        }
        // day streaks (local days with a counted play)
        let days: Vec<String> = {
            let mut st = c.prepare(&format!("SELECT DISTINCT strftime('%Y-%m-%d', {LOCAL}) FROM plays p WHERE {w} AND p.counted = 1 ORDER BY 1"))?;
            let r = st.query_map(rusqlite::params_from_iter(args.iter()), |r| r.get(0))?;
            r.collect::<rusqlite::Result<_>>()?
        };
        let parsed: Vec<chrono::NaiveDate> = days.iter().filter_map(|d| chrono::NaiveDate::parse_from_str(d, "%Y-%m-%d").ok()).collect();
        let (mut best, mut run) = (0, 0);
        for (i, d) in parsed.iter().enumerate() {
            run = if i > 0 && (*d - parsed[i - 1]).num_days() == 1 { run + 1 } else { 1 };
            best = best.max(run);
        }
        let today = chrono::Local::now().date_naive();
        let current = match parsed.last() {
            Some(l) if (today - *l).num_days() <= 1 => run,
            _ => 0,
        };
        Ok(json!({
            "plays": plays, "time_ms": time, "skips": skips,
            "artists": artists, "albums": albums, "tracks": tracks,
            "days": days.len(), "sessions": sessions,
            "longest_session": { "ms": longest.0, "start": longest.1, "end": longest.2 },
            "streak": { "longest": best, "current": current },
            "first": first, "last": last,
        }))
    }
}

impl Library {
    /// The years with plays (local time), newest first.
    /// Multi-user: the people side by side, in the scope's period (its `user` is ignored):
    /// - `people`: each person's plays, time, artists, days (`user_id` null: guests and plays
    ///   from before accounts);
    /// - `top`: each person's five most played artists;
    /// - `shared`: artists two or more people played, by how many people, then plays;
    /// - `overlap` (with `a` and `b`): how alike two people's taste is (cosine similarity of
    ///   their artist play counts, 0–100) and the artists they share;
    /// - `added`: who started what in which zone (plays per person and zone).
    pub fn report_people(&self, scope: &Scope, a: Option<i64>, b: Option<i64>) -> Result<Value> {
        let scope = Scope { user: None, ..scope.clone() };
        let (w, args) = scope.sql();
        let c = self.conn.lock();
        let people: Vec<Value> = {
            let mut st = c.prepare(&format!(
                "SELECT p.user_id, MAX(p.user_name), COALESCE(SUM(p.counted), 0), COALESCE(SUM(p.played_ms), 0),
                        COUNT(DISTINCT CASE WHEN p.counted = 1 AND trim(p.artist) != '' THEN lower(trim(p.artist)) END),
                        COUNT(DISTINCT date(p.started / 1000, 'unixepoch', 'localtime'))
                   FROM plays p WHERE {w} GROUP BY p.user_id ORDER BY 4 DESC, 3 DESC"
            ))?;
            let r = st.query_map(rusqlite::params_from_iter(args.iter()), |r| {
                Ok(json!({ "user_id": r.get::<_, Option<i64>>(0)?, "name": r.get::<_, Option<String>>(1)?, "plays": r.get::<_, i64>(2)?, "time_ms": r.get::<_, i64>(3)?,
                           "artists": r.get::<_, i64>(4)?, "days": r.get::<_, i64>(5)? }))
            })?;
            r.collect::<rusqlite::Result<Vec<Value>>>()?
        };
        // multi-user phase 10: plays each person listened along to (in someone's shared session)
        let mut people = people;
        for p in people.iter_mut() {
            let Some(uid) = p["user_id"].as_i64() else { continue };
            let mut a2 = args.clone();
            a2.push(Sql::Text(format!("%,{uid},%")));
            let n: i64 = c.query_row(&format!("SELECT COALESCE(SUM(p.counted), 0) FROM plays p WHERE {w} AND p.along LIKE ?"), rusqlite::params_from_iter(a2.iter()), |r| r.get(0))?;
            p["along"] = json!(n);
        }
        // each person's artists with counted plays
        let artist_counts = |uid: Option<i64>| -> Result<Vec<(String, String, i64)>> {
            let mut a2 = args.clone();
            a2.push(match uid {
                Some(u) => Sql::Integer(u),
                None => Sql::Null,
            });
            let mut st = c.prepare(&format!(
                "SELECT lower(trim(p.artist)) AS k, MIN(p.artist), SUM(p.counted) AS n FROM plays p
                  WHERE {w} AND p.user_id IS ? AND p.counted = 1 AND trim(p.artist) != '' GROUP BY k ORDER BY n DESC, k"
            ))?;
            let r = st.query_map(rusqlite::params_from_iter(a2.iter()), |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
            Ok(r.collect::<rusqlite::Result<_>>()?)
        };
        let mut top = serde_json::Map::new();
        for p in &people {
            let uid = p["user_id"].as_i64();
            let rows: Vec<Value> = artist_counts(uid)?.into_iter().take(5).map(|(_, name, n)| json!({ "name": name, "plays": n })).collect();
            top.insert(uid.map_or("none".to_string(), |u| u.to_string()), json!(rows));
        }
        let shared: Vec<Value> = {
            let mut st = c.prepare(&format!(
                "SELECT lower(trim(p.artist)) AS k, MIN(p.artist), COUNT(DISTINCT p.user_id) AS people, SUM(p.counted) AS n, GROUP_CONCAT(DISTINCT p.user_name)
                   FROM plays p WHERE {w} AND p.counted = 1 AND p.user_id IS NOT NULL AND trim(p.artist) != ''
                  GROUP BY k HAVING people >= 2 ORDER BY people DESC, n DESC, k LIMIT 10"
            ))?;
            let r = st.query_map(rusqlite::params_from_iter(args.iter()), |r| {
                let names: String = r.get::<_, Option<String>>(4)?.unwrap_or_default();
                let mut names: Vec<&str> = names.split(',').filter(|n| !n.is_empty()).collect();
                names.sort_unstable();
                Ok(json!({ "name": r.get::<_, String>(1)?, "people": r.get::<_, i64>(2)?, "plays": r.get::<_, i64>(3)?, "names": names }))
            })?;
            r.collect::<rusqlite::Result<_>>()?
        };
        let overlap = match (a, b) {
            (Some(a), Some(b)) => {
                let (ca, cb) = (artist_counts(Some(a))?, artist_counts(Some(b))?);
                let mb: std::collections::HashMap<&str, (&str, i64)> = cb.iter().map(|(k, n, c)| (k.as_str(), (n.as_str(), *c))).collect();
                let (mut dot, na, nb) = (0f64, ca.iter().map(|x| (x.2 * x.2) as f64).sum::<f64>(), cb.iter().map(|x| (x.2 * x.2) as f64).sum::<f64>());
                let mut common: Vec<(String, i64, i64)> = Vec::new();
                for (k, name, n) in &ca {
                    if let Some((_, m)) = mb.get(k.as_str()) {
                        dot += (*n * *m) as f64;
                        common.push((name.clone(), *n, *m));
                    }
                }
                common.sort_by(|x, y| y.1.min(y.2).cmp(&x.1.min(x.2)).then_with(|| x.0.cmp(&y.0)));
                let score = if na > 0.0 && nb > 0.0 { (dot / (na.sqrt() * nb.sqrt()) * 100.0).round() as i64 } else { 0 };
                json!({ "a": a, "b": b, "score": score, "common": common.iter().take(10).map(|(n, x, y)| json!({ "name": n, "a": x, "b": y })).collect::<Vec<_>>() })
            }
            _ => Value::Null,
        };
        let added: Vec<Value> = {
            let mut st = c.prepare(&format!(
                "SELECT p.user_id, MAX(p.user_name), p.zone_name, COUNT(*) AS n, COALESCE(SUM(p.counted), 0)
                   FROM plays p WHERE {w} AND p.zone_name != '' GROUP BY p.user_id, p.zone_name ORDER BY n DESC"
            ))?;
            let r = st.query_map(rusqlite::params_from_iter(args.iter()), |r| {
                Ok(json!({ "user_id": r.get::<_, Option<i64>>(0)?, "name": r.get::<_, Option<String>>(1)?, "zone": r.get::<_, String>(2)?, "plays": r.get::<_, i64>(3)?, "counted": r.get::<_, i64>(4)? }))
            })?;
            r.collect::<rusqlite::Result<_>>()?
        };
        Ok(json!({ "people": people, "top": top, "shared": shared, "overlap": overlap, "added": added }))
    }

    pub fn report_years(&self, user: Option<i64>) -> Result<Vec<i32>> {
        let c = self.conn.lock();
        let mut st = c.prepare(&format!("SELECT DISTINCT CAST(strftime('%Y', {LOCAL}) AS INTEGER) FROM plays p WHERE (?1 IS NULL OR p.user_id = ?1) ORDER BY 1 DESC"))?;
        let r = st.query_map([user], |r| r.get(0))?;
        Ok(r.collect::<rusqlite::Result<_>>()?)
    }

    /// Year in review: everything the story page shows, for one local calendar year (with the
    /// usual filters in `scope`; its period is replaced by the year).
    pub fn report_year(&self, scope: &Scope, year: i32) -> Result<Value> {
        use chrono::{Local, NaiveDate, TimeZone};
        let start = |y: i32| -> Result<i64> {
            let d = NaiveDate::from_ymd_opt(y, 1, 1).ok_or_else(|| anyhow::anyhow!("year: out of range"))?;
            Local.from_local_datetime(&d.and_hms_opt(0, 0, 0).unwrap()).earliest().map(|t| t.timestamp_millis()).ok_or_else(|| anyhow::anyhow!("year: no local midnight"))
        };
        let (from, to) = (start(year)?, start(year + 1)?);
        let sc = Scope { from: Some(from), to: Some(to), ..scope.clone() };
        let prev_sc = Scope { from: Some(start(year - 1)?), to: Some(from), ..scope.clone() };
        let summary = self.report_summary(&sc)?;
        let prev = self.report_summary(&prev_sc)?;
        let top = |by: &str, n| self.report_top(&sc, by, "plays", n);
        let (artists, albums, tracks, genres) = (top("artist", 10)?, top("album", 10)?, top("track", 10)?, top("genre", 6)?);
        // months, all twelve (empty ones too), and the busiest one
        let mut months: Vec<Value> = (1..=12).map(|m| json!({ "key": format!("{year}-{m:02}"), "plays": 0, "time_ms": 0 })).collect();
        if let Some(series) = self.report_time(&sc, "month")?["series"].as_array() {
            for v in series {
                if let Some(m) = v["key"].as_str().and_then(|k| k.get(5..7)).and_then(|m| m.parse::<usize>().ok()).filter(|m| (1..=12).contains(m)) {
                    months[m - 1] = v.clone();
                }
            }
        }
        let best = |vals: &[Value]| vals.iter().filter(|v| v["plays"].as_i64().unwrap_or(0) > 0).max_by_key(|v| (v["plays"].as_i64().unwrap_or(0), v["time_ms"].as_i64().unwrap_or(0))).cloned();
        let top_month = best(&months);
        let days = self.report_time(&sc, "day")?;
        let top_day = best(days["series"].as_array().map(|a| a.as_slice()).unwrap_or(&[]));
        // hours of the day (summed over weekdays), the busiest hour and weekday
        let hw = self.report_time(&sc, "hour_weekday")?;
        let grid = |k: &str| -> Vec<Vec<i64>> { serde_json::from_value(hw[k].clone()).unwrap_or_default() };
        let (gp, gt) = (grid("plays"), grid("time_ms"));
        let hours: Vec<Value> = (0..24).map(|h| json!({ "hour": h, "plays": gp.iter().map(|d| d[h]).sum::<i64>(), "time_ms": gt.iter().map(|d| d[h]).sum::<i64>() })).collect();
        let weekdays: Vec<Value> =
            (0..7).map(|d| json!({ "weekday": d, "plays": gp.get(d).map(|r| r.iter().sum::<i64>()).unwrap_or(0), "time_ms": gt.get(d).map(|r| r.iter().sum::<i64>()).unwrap_or(0) })).collect();
        let top_hour = best(&hours);
        let top_weekday = best(&weekdays);
        let zones = self.report_places(&sc, "zone", "plays")?;
        // new to you: artists whose first counted play ever (with the same filters) is this year
        let new_artists: Vec<Value> = {
            let (w, args) = Scope { from: None, to: None, ..scope.clone() }.sql();
            let c = self.conn.lock();
            let sql = format!(
                "SELECT g.name, g.first, g.n, (SELECT a.id FROM artists a WHERE lower(trim(a.name)) = g.k LIMIT 1) FROM (
                   SELECT lower(trim(p.artist)) AS k, MIN(p.artist) AS name, MIN(p.started) AS first,
                          SUM(CASE WHEN p.started >= ? AND p.started < ? THEN p.counted ELSE 0 END) AS n
                     FROM plays p WHERE {w} AND p.counted = 1 AND trim(p.artist) != ''
                    GROUP BY k HAVING first >= ? AND first < ?) g ORDER BY g.n DESC, g.first"
            );
            let mut all = vec![Sql::Integer(from), Sql::Integer(to)];
            all.extend(args);
            all.extend([Sql::Integer(from), Sql::Integer(to)]);
            let mut st = c.prepare(&sql)?;
            let r = st.query_map(rusqlite::params_from_iter(all.iter()), |r| {
                let id: Option<i64> = r.get(3)?;
                Ok(json!({ "label": r.get::<_, String>(0)?, "first": r.get::<_, i64>(1)?, "plays": r.get::<_, i64>(2)?, "artist_id": id,
                           "art_url": id.map(|a| format!("/api/artists/{a}/image")) }))
            })?;
            r.collect::<rusqlite::Result<_>>()?
        };
        // the longest session: how many plays and who was on most
        let ls = summary["longest_session"].clone();
        let session = if ls["ms"].as_i64().unwrap_or(0) > 0 {
            let s2 = Scope { from: ls["start"].as_i64(), to: ls["end"].as_i64().map(|e| e + 1), ..scope.clone() };
            let n = self.report_summary(&s2)?["plays"].clone();
            let who = self.report_top(&s2, "artist", "time", 1)?.into_iter().next().map(|r| r.label);
            json!({ "ms": ls["ms"], "start": ls["start"], "end": ls["end"], "plays": n, "artist": who })
        } else {
            Value::Null
        };
        Ok(json!({
            "year": year, "from": from, "to": to,
            "summary": summary, "previous": { "plays": prev["plays"], "time_ms": prev["time_ms"] },
            "artists": artists, "albums": albums, "tracks": tracks, "genres": genres,
            "new_artists": { "count": new_artists.len(), "rows": new_artists.into_iter().take(12).collect::<Vec<_>>() },
            "months": months, "top_month": top_month, "top_day": top_day,
            "hours": hours, "top_hour": top_hour, "weekdays": weekdays, "top_weekday": top_weekday,
            "zones": zones.iter().take(6).collect::<Vec<_>>(), "top_zone": zones.first(),
            "longest_session": session,
        }))
    }
}

/// A named period ("week", "month", "year", "all") ending now, in local time: (from, to) in ms.
pub fn period(name: &str) -> Result<(Option<i64>, Option<i64>)> {
    use chrono::{Datelike, Local, TimeZone};
    let now = Local::now();
    let start = |d: chrono::NaiveDate| Local.from_local_datetime(&d.and_hms_opt(0, 0, 0).unwrap()).earliest().map(|t| t.timestamp_millis());
    let today = now.date_naive();
    Ok(match name {
        "all" => (None, None),
        "today" => (start(today), None),
        "week" => (start(today - chrono::Duration::days(today.weekday().num_days_from_monday() as i64)), None),
        "month" => (start(today.with_day(1).unwrap()), None),
        "year" => (start(chrono::NaiveDate::from_ymd_opt(today.year(), 1, 1).unwrap()), None),
        "7d" => (Some(now.timestamp_millis() - 7 * 86_400_000), None),
        "30d" => (Some(now.timestamp_millis() - 30 * 86_400_000), None),
        "365d" => (Some(now.timestamp_millis() - 365 * 86_400_000), None),
        _ => bail!("period: today, week, month, year, 7d, 30d, 365d or all"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn named_periods() {
        let now = chrono::Utc::now().timestamp_millis();
        assert_eq!(period("all").unwrap(), (None, None));
        for p in ["today", "week", "month", "year", "7d", "30d", "365d"] {
            let (from, to) = period(p).unwrap();
            assert!(from.is_some_and(|f| f <= now) && to.is_none(), "{p}");
        }
        assert!(period("7d").unwrap().0.unwrap() < period("today").unwrap().0.unwrap() + 1, "7 days reach back further than today's start");
        assert!(period("decade").is_err());
    }
}
