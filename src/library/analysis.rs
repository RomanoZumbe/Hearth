//! Stored audio analysis (see `crate::analysis`): per track by path + mtime (survives
//! rescans), and the combined loudness per album for measured album gain.

use std::path::PathBuf;

use anyhow::Result;
use rusqlite::{OptionalExtension, params};
use serde::Serialize;

use super::{Library, art_key, now_secs};
use crate::analysis::{Analysis, VERSION, combined_lufs};

pub const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS track_analysis (
    path             TEXT PRIMARY KEY,
    mtime            INTEGER NOT NULL,
    version          INTEGER NOT NULL,
    status           TEXT NOT NULL,          -- 'ok' | 'error'
    waveform         BLOB,
    lufs             REAL,
    lra              REAL,
    peak             REAL,
    true_peak        REAL,
    silence_start_ms INTEGER,
    silence_end_ms   INTEGER,
    duration_ms      INTEGER,
    analyzed_at      INTEGER NOT NULL
    -- sound features (version 3) are added as columns by `migrate`
);
CREATE TABLE IF NOT EXISTS album_loudness (
    album_key TEXT PRIMARY KEY,
    lufs      REAL NOT NULL,
    peak      REAL NOT NULL
);
"#;

/// Sound feature columns of `track_analysis` (analysis version 3), and the moods derived from
/// them relative to the whole library (`crate::library::moods`).
const FEATURE_COLUMNS: &[&str] = &[
    "bpm REAL",
    "bpm_confidence REAL",
    "energy REAL",
    "danceability REAL",
    "brightness REAL",
    "key_name TEXT",
    "camelot TEXT",
    "key_confidence REAL",
    "acousticness REAL",
    "energy_pct REAL",
    "dance_pct REAL",
    "moods TEXT",
];

/// Add the feature columns to databases from before analysis version 3.
pub fn migrate(conn: &rusqlite::Connection) -> Result<()> {
    for col in FEATURE_COLUMNS {
        let _ = conn.execute(&format!("ALTER TABLE track_analysis ADD COLUMN {col}"), []);
    }
    Ok(())
}

/// A track waiting for analysis.
#[derive(Debug, Clone)]
pub struct AnalysisTask {
    pub track_id: i64,
    pub path: PathBuf,
    pub mtime: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct TrackAnalysis {
    pub lufs: Option<f64>,
    pub lra: Option<f64>,
    /// Peaks in dBFS.
    pub peak_db: Option<f64>,
    pub true_peak_db: Option<f64>,
    pub silence_start_ms: Option<i64>,
    pub silence_end_ms: Option<i64>,
    /// Measured ReplayGain (−18 LUFS reference) for tracks without tags.
    pub measured_gain_db: Option<f64>,
    pub album_lufs: Option<f64>,
    /// Sound features (analysis version 3); `None` until the track has been (re)analysed.
    pub bpm: Option<f64>,
    pub energy: Option<f64>,
    pub danceability: Option<f64>,
    pub brightness: Option<f64>,
    pub key: Option<String>,
    pub camelot: Option<String>,
    pub acousticness: Option<f64>,
    /// Moods relative to this library ("calm", "focus", "energetic", "party", "melancholic").
    pub moods: Vec<String>,
}

#[derive(Debug, Clone, Copy, Serialize)]
pub struct AnalysisProgress {
    pub analysed: i64,
    pub total: i64,
}

fn db(lin: Option<f64>) -> Option<f64> {
    lin.filter(|v| *v > 0.0).map(|v| (20.0 * v.log10() * 10.0).round() / 10.0)
}

impl Library {
    /// Tracks without a current analysis (new, changed file, or older analysis version).
    pub fn tracks_needing_analysis(&self, limit: usize) -> Result<Vec<AnalysisTask>> {
        let c = self.conn.lock();
        let mut st = c.prepare(
            "SELECT t.id, t.path, t.mtime FROM tracks t LEFT JOIN track_analysis a ON a.path = t.path
              WHERE a.path IS NULL OR a.mtime != t.mtime OR a.version < ?1
              ORDER BY (a.path IS NULL OR a.mtime != t.mtime) DESC, t.album_id, t.disc_no, t.track_no LIMIT ?2",
        )?;
        let r = st.query_map(params![VERSION, limit as i64], |r| Ok(AnalysisTask { track_id: r.get(0)?, path: PathBuf::from(r.get::<_, String>(1)?), mtime: r.get(2)? }))?;
        Ok(r.collect::<rusqlite::Result<_>>()?)
    }

    /// Store a result (or a failure, so the file isn't retried until it changes) and update the
    /// album's combined loudness once all its tracks are analysed.
    pub fn store_analysis(&self, task: &AnalysisTask, result: &Result<Analysis>) -> Result<()> {
        let c = self.conn.lock();
        let path = task.path.to_string_lossy().to_string();
        match result {
            Ok(a) => {
                let f = a.features.as_ref();
                c.execute(
                    "INSERT OR REPLACE INTO track_analysis(path, mtime, version, status, waveform, lufs, lra, peak, true_peak,
                        silence_start_ms, silence_end_ms, duration_ms, analyzed_at,
                        bpm, bpm_confidence, energy, danceability, brightness, key_name, camelot, key_confidence, acousticness)
                     VALUES (?1, ?2, ?3, 'ok', ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21)",
                    params![
                        path,
                        task.mtime,
                        VERSION,
                        a.waveform,
                        a.lufs,
                        a.lra,
                        a.peak,
                        a.true_peak,
                        a.silence_start_ms,
                        a.silence_end_ms,
                        a.duration_ms,
                        now_secs(),
                        f.and_then(|f| f.bpm),
                        f.map(|f| f.bpm_confidence),
                        f.map(|f| f.energy),
                        f.map(|f| f.danceability),
                        f.map(|f| f.brightness),
                        f.and_then(|f| f.key_name.clone()),
                        f.and_then(|f| f.camelot.clone()),
                        f.map(|f| f.key_confidence),
                        f.map(|f| f.acousticness),
                    ],
                )?
            }
            Err(_) => c.execute("INSERT OR REPLACE INTO track_analysis(path, mtime, version, status, analyzed_at) VALUES (?1, ?2, ?3, 'error', ?4)", params![path, task.mtime, VERSION, now_secs()])?,
        };
        // Album loudness from all its tracks (only once every track has a result).
        let album: Option<(i64, String, String)> = c
            .query_row("SELECT al.id, ar.name, al.title FROM tracks t JOIN albums al ON al.id = t.album_id JOIN artists ar ON ar.id = al.artist_id WHERE t.id = ?1", [task.track_id], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })
            .optional()?;
        if let Some((album_id, artist, title)) = album {
            let rows: Vec<(Option<String>, Option<f64>, Option<i64>, Option<f64>)> = {
                let mut st = c.prepare(
                    "SELECT a.status, a.lufs, a.duration_ms, a.true_peak FROM tracks t LEFT JOIN track_analysis a ON a.path = t.path AND a.mtime = t.mtime
                      WHERE t.album_id = ?1",
                )?;
                let r = st.query_map([album_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?;
                r.collect::<rusqlite::Result<_>>()?
            };
            let key = art_key(&[&artist, &title]);
            if rows.iter().all(|r| r.0.is_some()) {
                let parts: Vec<(f64, i64)> = rows.iter().filter_map(|r| Some((r.1?, r.2?))).collect();
                let peak = rows.iter().filter_map(|r| r.3).fold(0.0, f64::max);
                match combined_lufs(&parts) {
                    Some(l) => c.execute("INSERT OR REPLACE INTO album_loudness(album_key, lufs, peak) VALUES (?1, ?2, ?3)", params![key, l, peak])?,
                    None => c.execute("DELETE FROM album_loudness WHERE album_key = ?1", [&key])?,
                };
            }
        }
        Ok(())
    }

    pub fn analysis_progress(&self) -> Result<AnalysisProgress> {
        let c = self.conn.lock();
        Ok(c.query_row(
            "SELECT (SELECT COUNT(*) FROM tracks t JOIN track_analysis a ON a.path = t.path AND a.mtime = t.mtime AND a.version >= ?1),
                    (SELECT COUNT(*) FROM tracks)",
            [VERSION],
            |r| Ok(AnalysisProgress { analysed: r.get(0)?, total: r.get(1)? }),
        )?)
    }

    /// The waveform of a track (2001 bytes) and a cache tag, if analysed.
    pub fn track_waveform(&self, track_id: i64) -> Result<Option<(Vec<u8>, String)>> {
        let c = self.conn.lock();
        Ok(c.query_row(
            "SELECT a.waveform, a.mtime, a.version FROM tracks t JOIN track_analysis a ON a.path = t.path AND a.mtime = t.mtime
              WHERE t.id = ?1 AND a.status = 'ok' AND a.waveform IS NOT NULL",
            [track_id],
            |r| Ok((r.get::<_, Vec<u8>>(0)?, format!("{}-{}-{}", track_id, r.get::<_, i64>(1)?, r.get::<_, i64>(2)?))),
        )
        .optional()?)
    }

    pub fn track_analysis(&self, track_id: i64) -> Result<Option<TrackAnalysis>> {
        let c = self.conn.lock();
        Ok(c.query_row(
            "SELECT a.lufs, a.lra, a.peak, a.true_peak, a.silence_start_ms, a.silence_end_ms, alo.lufs,
                    a.bpm, a.energy, a.danceability, a.brightness, a.key_name, a.camelot, a.acousticness, a.moods
               FROM tracks t JOIN track_analysis a ON a.path = t.path AND a.mtime = t.mtime AND a.status = 'ok'
               LEFT JOIN album_keys ak ON ak.album_id = t.album_id LEFT JOIN album_loudness alo ON alo.album_key = ak.key
              WHERE t.id = ?1",
            [track_id],
            |r| {
                let lufs: Option<f64> = r.get(0)?;
                let round = |v: Option<f64>| v.map(|x| (x * 10.0).round() / 10.0);
                Ok(TrackAnalysis {
                    lufs: round(lufs),
                    lra: round(r.get(1)?),
                    peak_db: db(r.get(2)?),
                    true_peak_db: db(r.get(3)?),
                    silence_start_ms: r.get(4)?,
                    silence_end_ms: r.get(5)?,
                    measured_gain_db: round(lufs.map(|l| crate::analysis::RG_TARGET_LUFS - l)),
                    album_lufs: round(r.get(6)?),
                    bpm: r.get(7)?,
                    energy: r.get(8)?,
                    danceability: r.get(9)?,
                    brightness: r.get(10)?,
                    key: r.get(11)?,
                    camelot: r.get(12)?,
                    acousticness: r.get(13)?,
                    moods: r.get::<_, Option<String>>(14)?.map(|m| m.split(',').filter(|x| !x.is_empty()).map(str::to_string).collect()).unwrap_or_default(),
                })
            },
        )
        .optional()?)
    }
}
