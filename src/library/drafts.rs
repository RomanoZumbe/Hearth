//! Drafts (ripping and recording plan, phase 1): albums-to-be waiting for review, kept in the
//! library database. Their audio is FLAC files in the staging folder (see `crate::drafts`).

use anyhow::{Result, bail};
use rusqlite::{OptionalExtension, Row, params};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::Library;

pub const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS drafts (
    id           INTEGER PRIMARY KEY,
    kind         TEXT NOT NULL,                  -- recording | rip | test
    source       TEXT NOT NULL DEFAULT '',       -- "Turntable, 26 Nov 20:14", "CD in Living room Pi"
    state        TEXT NOT NULL DEFAULT 'ready',  -- recording | ripping | ready | problem
    problem      TEXT,
    created      INTEGER NOT NULL,               -- ms
    owner        INTEGER,                        -- who started it (NULL: nobody in particular)
    album        TEXT NOT NULL DEFAULT '',
    album_artist TEXT NOT NULL DEFAULT '',
    year         INTEGER,
    genre        TEXT NOT NULL DEFAULT '',
    compilation  INTEGER NOT NULL DEFAULT 0,
    mb_release   TEXT,
    cover_mime   TEXT,
    cover_v      INTEGER NOT NULL DEFAULT 0,
    extra        TEXT NOT NULL DEFAULT '{}'      -- by kind (disc id, releases to choose from)
);
CREATE TABLE IF NOT EXISTS draft_tracks (
    id           INTEGER PRIMARY KEY,
    draft_id     INTEGER NOT NULL REFERENCES drafts(id) ON DELETE CASCADE,
    pos          INTEGER NOT NULL,
    number       INTEGER,
    disc_no      INTEGER,
    title        TEXT NOT NULL DEFAULT '',
    artist       TEXT NOT NULL DEFAULT '',
    file         TEXT NOT NULL,                  -- in the draft's staging folder
    rate         INTEGER NOT NULL,
    channels     INTEGER NOT NULL,
    bits         INTEGER NOT NULL,
    samples      INTEGER NOT NULL,
    keep         INTEGER NOT NULL DEFAULT 1,
    incomplete   INTEGER NOT NULL DEFAULT 0,
    note         TEXT,
    mb_recording TEXT,
    start_sample INTEGER,                        -- recordings: the part of the session file
    end_sample   INTEGER
);
CREATE INDEX IF NOT EXISTS draft_tracks_draft ON draft_tracks(draft_id, pos);
"#;

#[derive(Debug, Clone, Serialize)]
pub struct DraftTrack {
    pub id: i64,
    pub pos: i64,
    pub number: Option<i64>,
    pub disc_no: Option<i64>,
    pub title: String,
    pub artist: String,
    pub file: String,
    pub rate: i64,
    pub channels: i64,
    pub bits: i64,
    pub samples: i64,
    pub duration_ms: i64,
    pub keep: bool,
    pub incomplete: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mb_recording: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start_sample: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub end_sample: Option<i64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Draft {
    pub id: i64,
    pub kind: String,
    pub source: String,
    pub state: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
    pub created: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub owner: Option<i64>,
    pub album: String,
    pub album_artist: String,
    pub year: Option<i64>,
    pub genre: String,
    pub compilation: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mb_release: Option<String>,
    pub cover: bool,
    pub cover_v: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cover_mime: Option<String>,
    pub extra: Value,
    pub tracks: Vec<DraftTrack>,
}

/// A new draft's tracks (files already in its staging folder).
#[derive(Debug, Clone, Default)]
pub struct NewTrack {
    pub start_sample: Option<i64>,
    pub end_sample: Option<i64>,
    pub keep: Option<bool>,
    pub number: Option<i64>,
    pub disc_no: Option<i64>,
    pub title: String,
    pub artist: String,
    pub file: String,
    pub rate: i64,
    pub channels: i64,
    pub bits: i64,
    pub samples: i64,
    pub incomplete: bool,
    pub note: Option<String>,
    pub mb_recording: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct NewDraft {
    pub kind: String,
    pub source: String,
    pub state: String,
    pub owner: Option<i64>,
    pub album: String,
    pub album_artist: String,
    pub year: Option<i64>,
    pub genre: String,
    pub mb_release: Option<String>,
}

/// Changes from the review (absent fields stay).
#[derive(Debug, Clone, Default, Deserialize)]
pub struct DraftEdit {
    pub album: Option<String>,
    pub album_artist: Option<String>,
    #[serde(default, deserialize_with = "super::drafts::double_option")]
    pub year: Option<Option<i64>>,
    pub genre: Option<String>,
    pub compilation: Option<bool>,
    #[serde(default, deserialize_with = "super::drafts::double_option")]
    pub mb_release: Option<Option<String>>,
    pub tracks: Option<Vec<TrackEdit>>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct TrackEdit {
    pub id: i64,
    #[serde(default, deserialize_with = "super::drafts::double_option")]
    pub number: Option<Option<i64>>,
    #[serde(default, deserialize_with = "super::drafts::double_option")]
    pub disc_no: Option<Option<i64>>,
    pub title: Option<String>,
    pub artist: Option<String>,
    pub keep: Option<bool>,
    #[serde(default, deserialize_with = "super::drafts::double_option")]
    pub mb_recording: Option<Option<String>>,
}

/// One part of a recording after editing (see `set_draft_parts`).
#[derive(Debug, Clone)]
pub struct PartRow {
    pub id: Option<i64>,
    pub start: i64,
    pub end: i64,
    pub file: String,
    pub samples: i64,
    pub rate: i64,
    pub channels: i64,
    pub bits: i64,
    pub title: Option<String>,
    pub artist: Option<String>,
    pub keep: Option<bool>,
}

/// `null` (clear) vs. absent (keep).
pub fn double_option<'de, D: serde::Deserializer<'de>, T: Deserialize<'de>>(d: D) -> Result<Option<Option<T>>, D::Error> {
    Option::<T>::deserialize(d).map(Some)
}

fn clean(s: &str, max: usize) -> String {
    s.trim().chars().filter(|c| !c.is_control()).take(max).collect()
}

fn track_row(r: &Row) -> rusqlite::Result<DraftTrack> {
    let rate: i64 = r.get("rate")?;
    let samples: i64 = r.get("samples")?;
    Ok(DraftTrack {
        id: r.get("id")?,
        pos: r.get("pos")?,
        number: r.get("number")?,
        disc_no: r.get("disc_no")?,
        title: r.get("title")?,
        artist: r.get("artist")?,
        file: r.get("file")?,
        rate,
        channels: r.get("channels")?,
        bits: r.get("bits")?,
        samples,
        duration_ms: if rate > 0 { samples * 1000 / rate } else { 0 },
        keep: r.get("keep")?,
        incomplete: r.get("incomplete")?,
        note: r.get("note")?,
        mb_recording: r.get("mb_recording")?,
        start_sample: r.get("start_sample")?,
        end_sample: r.get("end_sample")?,
    })
}

impl Library {
    pub fn create_draft(&self, d: &NewDraft) -> Result<i64> {
        let c = self.conn.lock();
        c.execute(
            "INSERT INTO drafts(kind, source, state, created, owner, album, album_artist, year, genre, mb_release) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![d.kind, d.source, if d.state.is_empty() { "ready" } else { &d.state }, chrono::Utc::now().timestamp_millis(), d.owner, d.album, d.album_artist, d.year, d.genre, d.mb_release],
        )?;
        Ok(c.last_insert_rowid())
    }

    pub fn add_draft_track(&self, draft: i64, t: &NewTrack) -> Result<i64> {
        let c = self.conn.lock();
        let pos: i64 = c.query_row("SELECT COALESCE(MAX(pos), -1) + 1 FROM draft_tracks WHERE draft_id = ?1", [draft], |r| r.get(0))?;
        c.execute(
            "INSERT INTO draft_tracks(draft_id, pos, number, disc_no, title, artist, file, rate, channels, bits, samples, incomplete, note, mb_recording, start_sample, end_sample, keep)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17)",
            params![
                draft,
                pos,
                t.number,
                t.disc_no,
                t.title,
                t.artist,
                t.file,
                t.rate,
                t.channels,
                t.bits,
                t.samples,
                t.incomplete,
                t.note,
                t.mb_recording,
                t.start_sample,
                t.end_sample,
                t.keep.unwrap_or(true)
            ],
        )?;
        Ok(c.last_insert_rowid())
    }

    pub fn set_draft_state(&self, id: i64, state: &str, problem: Option<&str>) -> Result<()> {
        self.conn.lock().execute("UPDATE drafts SET state = ?2, problem = ?3 WHERE id = ?1", params![id, state, problem])?;
        Ok(())
    }

    /// Album fields set by Hearth (a recording's names), not the review.
    pub fn set_draft_album(&self, id: i64, album: &str, album_artist: &str, mb_release: Option<&str>) -> Result<()> {
        self.conn.lock().execute("UPDATE drafts SET album = ?2, album_artist = ?3, mb_release = ?4 WHERE id = ?1", params![id, album, album_artist, mb_release])?;
        Ok(())
    }

    pub fn set_draft_owner(&self, id: i64, owner: Option<i64>) -> Result<()> {
        self.conn.lock().execute("UPDATE drafts SET owner = ?2 WHERE id = ?1", params![id, owner])?;
        Ok(())
    }

    pub fn set_draft_extra(&self, id: i64, extra: &Value) -> Result<()> {
        self.conn.lock().execute("UPDATE drafts SET extra = ?2 WHERE id = ?1", params![id, extra.to_string()])?;
        Ok(())
    }

    pub fn set_draft_cover(&self, id: i64, mime: Option<&str>) -> Result<i64> {
        let c = self.conn.lock();
        c.execute("UPDATE drafts SET cover_mime = ?2, cover_v = cover_v + 1 WHERE id = ?1", params![id, mime])?;
        Ok(c.query_row("SELECT cover_v FROM drafts WHERE id = ?1", [id], |r| r.get(0))?)
    }

    pub fn drafts(&self) -> Result<Vec<Draft>> {
        let ids: Vec<i64> = {
            let c = self.conn.lock();
            let mut st = c.prepare("SELECT id FROM drafts ORDER BY created DESC, id DESC")?;
            let r = st.query_map([], |r| r.get(0))?;
            r.collect::<rusqlite::Result<_>>()?
        };
        Ok(ids.into_iter().filter_map(|id| self.draft(id).ok().flatten()).collect())
    }

    pub fn draft_count(&self) -> i64 {
        self.conn.lock().query_row("SELECT COUNT(*) FROM drafts", [], |r| r.get(0)).unwrap_or(0)
    }

    pub fn draft(&self, id: i64) -> Result<Option<Draft>> {
        let c = self.conn.lock();
        let d = c
            .query_row("SELECT * FROM drafts WHERE id = ?1", [id], |r| {
                let extra: String = r.get("extra")?;
                let mime: Option<String> = r.get("cover_mime")?;
                Ok(Draft {
                    id: r.get("id")?,
                    kind: r.get("kind")?,
                    source: r.get("source")?,
                    state: r.get("state")?,
                    problem: r.get("problem")?,
                    created: r.get("created")?,
                    owner: r.get("owner")?,
                    album: r.get("album")?,
                    album_artist: r.get("album_artist")?,
                    year: r.get("year")?,
                    genre: r.get("genre")?,
                    compilation: r.get("compilation")?,
                    mb_release: r.get("mb_release")?,
                    cover: mime.is_some(),
                    cover_v: r.get("cover_v")?,
                    cover_mime: mime,
                    extra: serde_json::from_str(&extra).unwrap_or(Value::Null),
                    tracks: Vec::new(),
                })
            })
            .optional()?;
        let Some(mut d) = d else { return Ok(None) };
        let mut st = c.prepare("SELECT * FROM draft_tracks WHERE draft_id = ?1 ORDER BY pos, id")?;
        d.tracks = st.query_map([id], track_row)?.collect::<rusqlite::Result<_>>()?;
        Ok(Some(d))
    }

    pub fn edit_draft(&self, id: i64, e: &DraftEdit) -> Result<()> {
        let mut c = self.conn.lock();
        let tx = c.transaction()?;
        if tx.query_row("SELECT 1 FROM drafts WHERE id = ?1", [id], |_| Ok(())).optional()?.is_none() {
            bail!("no such draft");
        }
        if let Some(v) = &e.album {
            tx.execute("UPDATE drafts SET album = ?2 WHERE id = ?1", params![id, clean(v, 500)])?;
        }
        if let Some(v) = &e.album_artist {
            tx.execute("UPDATE drafts SET album_artist = ?2 WHERE id = ?1", params![id, clean(v, 500)])?;
        }
        if let Some(v) = &e.year {
            if let Some(y) = v {
                if !(1000..=9999).contains(y) {
                    bail!("the year should have four digits");
                }
            }
            tx.execute("UPDATE drafts SET year = ?2 WHERE id = ?1", params![id, v])?;
        }
        if let Some(v) = &e.genre {
            tx.execute("UPDATE drafts SET genre = ?2 WHERE id = ?1", params![id, clean(v, 200)])?;
        }
        if let Some(v) = e.compilation {
            tx.execute("UPDATE drafts SET compilation = ?2 WHERE id = ?1", params![id, v])?;
        }
        if let Some(v) = &e.mb_release {
            tx.execute("UPDATE drafts SET mb_release = ?2 WHERE id = ?1", params![id, v.as_deref().map(|s| clean(s, 64))])?;
        }
        for t in e.tracks.iter().flatten() {
            if tx.query_row("SELECT 1 FROM draft_tracks WHERE id = ?1 AND draft_id = ?2", [t.id, id], |_| Ok(())).optional()?.is_none() {
                bail!("no such track in this draft");
            }
            for (col, v) in [("number", &t.number), ("disc_no", &t.disc_no)] {
                if let Some(v) = v {
                    if v.is_some_and(|n| !(1..=999).contains(&n)) {
                        bail!("track and disc numbers go from 1 to 999");
                    }
                    tx.execute(&format!("UPDATE draft_tracks SET {col} = ?2 WHERE id = ?1"), params![t.id, v])?;
                }
            }
            if let Some(v) = &t.title {
                tx.execute("UPDATE draft_tracks SET title = ?2 WHERE id = ?1", params![t.id, clean(v, 500)])?;
            }
            if let Some(v) = &t.artist {
                tx.execute("UPDATE draft_tracks SET artist = ?2 WHERE id = ?1", params![t.id, clean(v, 500)])?;
            }
            if let Some(v) = t.keep {
                tx.execute("UPDATE draft_tracks SET keep = ?2 WHERE id = ?1", params![t.id, v])?;
            }
            if let Some(v) = &t.mb_recording {
                tx.execute("UPDATE draft_tracks SET mb_recording = ?2 WHERE id = ?1", params![t.id, v.as_deref().map(|s| clean(s, 64))])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// A recording's tracks after its parts were edited: `keep_ids` stay (with new ranges, files
    /// and numbers), the other tracks go, `new` ones are added. All at once.
    pub fn set_draft_parts(&self, draft: i64, rows: &[PartRow]) -> Result<()> {
        let mut c = self.conn.lock();
        let tx = c.transaction()?;
        let ids: Vec<i64> = rows.iter().filter_map(|r| r.id).collect();
        {
            let mut st = tx.prepare("SELECT id FROM draft_tracks WHERE draft_id = ?1")?;
            let have: Vec<i64> = st.query_map([draft], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
            for id in have.iter().filter(|h| !ids.contains(h)) {
                tx.execute("DELETE FROM draft_tracks WHERE id = ?1", [id])?;
            }
            for id in &ids {
                if !have.contains(id) {
                    bail!("no such track in this draft");
                }
            }
        }
        for (i, r) in rows.iter().enumerate() {
            match r.id {
                Some(id) => {
                    tx.execute(
                        "UPDATE draft_tracks SET pos = ?2, number = ?3, file = ?4, samples = ?5, start_sample = ?6, end_sample = ?7 WHERE id = ?1",
                        params![id, i as i64, i as i64 + 1, r.file, r.samples, r.start, r.end],
                    )?;
                    if let Some(t) = &r.title {
                        tx.execute("UPDATE draft_tracks SET title = ?2 WHERE id = ?1", params![id, clean(t, 500)])?;
                    }
                    if let Some(a) = &r.artist {
                        tx.execute("UPDATE draft_tracks SET artist = ?2 WHERE id = ?1", params![id, clean(a, 500)])?;
                    }
                    if let Some(k) = r.keep {
                        tx.execute("UPDATE draft_tracks SET keep = ?2 WHERE id = ?1", params![id, k])?;
                    }
                }
                None => {
                    tx.execute(
                        "INSERT INTO draft_tracks(draft_id, pos, number, title, artist, file, rate, channels, bits, samples, keep, start_sample, end_sample)
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
                        params![
                            draft,
                            i as i64,
                            i as i64 + 1,
                            clean(r.title.as_deref().unwrap_or(""), 500),
                            clean(r.artist.as_deref().unwrap_or(""), 500),
                            r.file,
                            r.rate,
                            r.channels,
                            r.bits,
                            r.samples,
                            r.keep.unwrap_or(true),
                            r.start,
                            r.end
                        ],
                    )?;
                }
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn delete_draft(&self, id: i64) -> Result<bool> {
        let c = self.conn.lock();
        c.execute("DELETE FROM draft_tracks WHERE draft_id = ?1", [id])?;
        Ok(c.execute("DELETE FROM drafts WHERE id = ?1", [id])? > 0)
    }
}
