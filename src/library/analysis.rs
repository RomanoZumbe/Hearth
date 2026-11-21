//! Stored audio analysis (see `crate::analysis`): per track by path + mtime (survives
//! rescans), and the combined loudness per album for measured album gain.

use std::path::PathBuf;

use anyhow::Result;
use rusqlite::{params, OptionalExtension};
use serde::Serialize;

use super::{art_key, now_secs, Library};
use crate::analysis::{combined_lufs, Analysis, VERSION};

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
);
CREATE TABLE IF NOT EXISTS album_loudness (
    album_key TEXT PRIMARY KEY,
    lufs      REAL NOT NULL,
    peak      REAL NOT NULL
);
"#;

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
              ORDER BY t.album_id, t.disc_no, t.track_no LIMIT ?2",
        )?;
        let r = st.query_map(params![VERSION, limit as i64], |r| {
            Ok(AnalysisTask { track_id: r.get(0)?, path: PathBuf::from(r.get::<_, String>(1)?), mtime: r.get(2)? })
        })?;
        Ok(r.collect::<rusqlite::Result<_>>()?)
    }

    /// Store a result (or a failure, so the file isn't retried until it changes) and update the
    /// album's combined loudness once all its tracks are analysed.
    pub fn store_analysis(&self, task: &AnalysisTask, result: &Result<Analysis>) -> Result<()> {
        let c = self.conn.lock();
        let path = task.path.to_string_lossy().to_string();
        match result {
            Ok(a) => c.execute(
                "INSERT OR REPLACE INTO track_analysis(path, mtime, version, status, waveform, lufs, lra, peak, true_peak,
                    silence_start_ms, silence_end_ms, duration_ms, analyzed_at)
                 VALUES (?1, ?2, ?3, 'ok', ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
                params![path, task.mtime, VERSION, a.waveform, a.lufs, a.lra, a.peak, a.true_peak, a.silence_start_ms, a.silence_end_ms, a.duration_ms, now_secs()],
            )?,
            Err(_) => c.execute(
                "INSERT OR REPLACE INTO track_analysis(path, mtime, version, status, analyzed_at) VALUES (?1, ?2, ?3, 'error', ?4)",
                params![path, task.mtime, VERSION, now_secs()],
            )?,
        };
        // Album loudness from all its tracks (only once every track has a result).
        let album: Option<(i64, String, String)> = c
            .query_row(
                "SELECT al.id, ar.name, al.title FROM tracks t JOIN albums al ON al.id = t.album_id JOIN artists ar ON ar.id = al.artist_id WHERE t.id = ?1",
                [task.track_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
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
            "SELECT a.lufs, a.lra, a.peak, a.true_peak, a.silence_start_ms, a.silence_end_ms, alo.lufs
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
                })
            },
        )
        .optional()?)
    }
}
