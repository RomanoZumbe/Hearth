//! Moods from the sound features, relative to this library: thresholds are percentiles of the
//! library's own energy and danceability, so a library of quiet jazz still has an "energetic"
//! end. Simple, explainable rules (see `plan/autoplaylists.md`):
//!
//! | Mood | Rule |
//! |---|---|
//! | calm | energy below the 35th percentile, and slow (< 100 BPM) or without a clear beat |
//! | focus | energy between the 25th and 55th percentile, steady dynamics (LRA < 8 LU), a steady tempo |
//! | energetic | energy above the 65th percentile and faster than 115 BPM |
//! | party | danceability above the 65th percentile and energy above the 55th |
//! | melancholic | a minor key and energy below the 50th percentile |
//!
//! Genres nudge ambiguous tracks: ambient, classical, acoustic, chill and the like count as a
//! bit calmer. A track can have several moods, or none. Recomputed after analysis batches
//! (cheap: one pass over the analysed tracks).

use anyhow::Result;
use rusqlite::params;

use super::Library;

/// Genre words that make a track count as somewhat calmer.
const CALM_GENRES: &[&str] = &["ambient", "classical", "acoustic", "chill", "new age", "lounge", "downtempo", "meditation", "piano"];

/// One analysed track's inputs.
struct Row {
    path: String,
    energy: f64,
    dance: f64,
    bpm: Option<f64>,
    bpm_conf: f64,
    minor: bool,
    lra: Option<f64>,
    calm_genre: bool,
}

/// Percentile rank (0–1) of each value among `values` (ties share the lower rank).
fn ranks(values: &[f64]) -> Vec<f64> {
    let n = values.len();
    if n <= 1 {
        return vec![0.5; n];
    }
    let mut idx: Vec<usize> = (0..n).collect();
    idx.sort_by(|&a, &b| values[a].total_cmp(&values[b]));
    let mut out = vec![0.0; n];
    let mut i = 0;
    while i < n {
        let mut j = i;
        while j + 1 < n && values[idx[j + 1]] == values[idx[i]] {
            j += 1;
        }
        for &k in &idx[i..=j] {
            out[k] = i as f64 / (n - 1) as f64;
        }
        i = j + 1;
    }
    out
}

/// The moods of one track, given its percentiles.
fn moods_of(r: &Row, energy_pct: f64, dance_pct: f64) -> Vec<&'static str> {
    let mut m = Vec::new();
    // a calm genre counts as 10 percentile points calmer for the calm/focus rules
    let e = if r.calm_genre { (energy_pct - 0.1).max(0.0) } else { energy_pct };
    let slow_or_beatless = r.bpm.is_none_or(|b| b < 100.0) || r.bpm_conf < 0.3;
    if e < 0.35 && slow_or_beatless {
        m.push("calm");
    }
    if (0.25..=0.55).contains(&e) && r.lra.is_some_and(|l| l < 8.0) && r.bpm_conf >= 0.3 {
        m.push("focus");
    }
    if energy_pct > 0.65 && r.bpm.is_some_and(|b| b > 115.0) {
        m.push("energetic");
    }
    if dance_pct > 0.65 && energy_pct > 0.55 {
        m.push("party");
    }
    if r.minor && energy_pct < 0.5 {
        m.push("melancholic");
    }
    m
}

/// The mood names search understands (`mood:calm`).
pub const MOODS: &[&str] = &["calm", "focus", "energetic", "party", "melancholic"];

impl Library {
    /// Recompute percentiles and moods for every track with sound features. Returns how many
    /// tracks have features.
    pub fn recompute_moods(&self) -> Result<usize> {
        let mut c = self.conn.lock();
        let rows: Vec<Row> = {
            let mut st = c.prepare(
                "SELECT a.path, a.energy, a.danceability, a.bpm, a.bpm_confidence, a.key_name, a.lra,
                        (SELECT lower(COALESCE(t.genre, '')) FROM tracks t WHERE t.path = a.path)
                   FROM track_analysis a WHERE a.status = 'ok' AND a.energy IS NOT NULL",
            )?;
            let r = st.query_map([], |r| {
                let genre: Option<String> = r.get(7)?;
                let genre = genre.unwrap_or_default();
                Ok(Row {
                    path: r.get(0)?,
                    energy: r.get(1)?,
                    dance: r.get::<_, Option<f64>>(2)?.unwrap_or(0.0),
                    bpm: r.get(3)?,
                    bpm_conf: r.get::<_, Option<f64>>(4)?.unwrap_or(0.0),
                    minor: r.get::<_, Option<String>>(5)?.is_some_and(|k| k.ends_with("minor")),
                    lra: r.get(6)?,
                    calm_genre: CALM_GENRES.iter().any(|g| genre.contains(g)),
                })
            })?;
            r.collect::<rusqlite::Result<_>>()?
        };
        let e = ranks(&rows.iter().map(|r| r.energy).collect::<Vec<_>>());
        let d = ranks(&rows.iter().map(|r| r.dance).collect::<Vec<_>>());
        let tx = c.transaction()?;
        {
            let mut up = tx.prepare("UPDATE track_analysis SET energy_pct = ?1, dance_pct = ?2, moods = ?3 WHERE path = ?4")?;
            for (i, r) in rows.iter().enumerate() {
                let m = moods_of(r, e[i], d[i]);
                // stored as ",calm,focus," so a LIKE on ",calm," matches exactly
                let stored = if m.is_empty() { String::new() } else { format!(",{},", m.join(",")) };
                up.execute(params![(e[i] * 1000.0).round() / 1000.0, (d[i] * 1000.0).round() / 1000.0, stored, r.path])?;
            }
        }
        tx.commit()?;
        Ok(rows.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(energy: f64, dance: f64, bpm: Option<f64>, minor: bool) -> Row {
        Row { path: String::new(), energy, dance, bpm, bpm_conf: if bpm.is_some() { 0.8 } else { 0.0 }, minor, lra: Some(5.0), calm_genre: false }
    }

    #[test]
    fn percentile_ranks() {
        assert_eq!(ranks(&[0.3, 0.1, 0.2]), vec![1.0, 0.0, 0.5]);
        assert_eq!(ranks(&[0.5, 0.5, 0.9]), vec![0.0, 0.0, 1.0]);
        assert_eq!(ranks(&[0.4]), vec![0.5]);
    }

    #[test]
    fn moods_are_relative_to_the_library() {
        // a quiet library: energies 0.05–0.25 still spread over calm … energetic
        let lib: Vec<Row> = (0..20).map(|i| row(0.05 + i as f64 * 0.01, 0.1 + i as f64 * 0.02, Some(80.0 + i as f64 * 5.0), i % 4 == 0)).collect();
        let e = ranks(&lib.iter().map(|r| r.energy).collect::<Vec<_>>());
        let d = ranks(&lib.iter().map(|r| r.dance).collect::<Vec<_>>());
        let first = moods_of(&lib[0], e[0], d[0]);
        let last = moods_of(&lib[19], e[19], d[19]);
        assert!(first.contains(&"calm") && first.contains(&"melancholic"), "{first:?}");
        assert!(last.contains(&"energetic") && last.contains(&"party"), "{last:?}");
        assert!(!last.contains(&"calm"));
    }

    #[test]
    fn calm_genres_and_beatless_tracks() {
        let mut r = row(0.3, 0.1, None, false);
        assert!(moods_of(&r, 0.3, 0.1).contains(&"calm"), "no beat, low energy");
        r.bpm = Some(130.0);
        r.bpm_conf = 0.9;
        assert!(!moods_of(&r, 0.3, 0.1).contains(&"calm"), "a clear fast beat isn't calm");
        r.calm_genre = true;
        assert!(!moods_of(&r, 0.3, 0.1).contains(&"calm"), "genre nudges, but the beat still rules");
        let ambient = Row { calm_genre: true, ..row(0.4, 0.1, Some(90.0), false) };
        assert!(moods_of(&ambient, 0.42, 0.1).contains(&"calm"), "ambient at the 42nd percentile counts as calm");
    }
}
