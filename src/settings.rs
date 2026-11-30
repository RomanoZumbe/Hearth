//! Persistent per-device settings (stored next to the library in the same SQLite file).

use std::collections::HashSet;
use std::path::Path;

use anyhow::Result;
use parking_lot::Mutex;
use rusqlite::{Connection, params};

/// One of the user's own EQ presets.
#[derive(Debug, Clone, serde::Serialize)]
pub struct EqPreset {
    pub id: i64,
    pub name: String,
    pub eq: crate::eq::EqSettings,
    pub updated_at: i64,
}

pub struct Settings {
    conn: Mutex<Connection>,
}

impl Settings {
    pub fn open(db: &Path) -> Result<Self> {
        let mut conn = Connection::open(db)?;
        // the library has its own connection to the same file: wait for the other's write
        // instead of failing at once with "database is locked"
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        // transactions take the write lock when they begin: one that started reading could
        // not upgrade after another connection wrote, and would fail at once (the busy
        // timeout doesn't apply to that)
        conn.set_transaction_behavior(rusqlite::TransactionBehavior::Immediate);
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             CREATE TABLE IF NOT EXISTS output_settings (
                 id      TEXT PRIMARY KEY,
                 enabled INTEGER NOT NULL DEFAULT 1
             );
             CREATE TABLE IF NOT EXISTS service_config (
                 service TEXT PRIMARY KEY,
                 data    TEXT NOT NULL      -- JSON credentials
             );
             CREATE TABLE IF NOT EXISTS zone_names (
                 key  TEXT PRIMARY KEY,   -- sorted output ids joined by '+'
                 name TEXT NOT NULL
             );
             CREATE TABLE IF NOT EXISTS output_eq (
                 id   TEXT PRIMARY KEY,
                 data TEXT NOT NULL      -- JSON EqSettings
             );
             CREATE TABLE IF NOT EXISTS output_correction (
                 id   TEXT PRIMARY KEY,
                 data TEXT NOT NULL      -- JSON correction::Correction (room correction, speaker setup)
             );
             CREATE TABLE IF NOT EXISTS output_fir (
                 id      TEXT PRIMARY KEY,
                 samples BLOB NOT NULL   -- the convolution filter: f32 LE, channel after channel
             );
             CREATE TABLE IF NOT EXISTS kv (
                 key   TEXT PRIMARY KEY,
                 value TEXT NOT NULL
             );
             CREATE TABLE IF NOT EXISTS zone_icons (
                 key  TEXT PRIMARY KEY,   -- same keys as zone_names
                 icon TEXT NOT NULL
             );
             CREATE TABLE IF NOT EXISTS appearance_profiles (
                 id         TEXT PRIMARY KEY,
                 name       TEXT NOT NULL,
                 data       TEXT NOT NULL,     -- JSON, see crate::appearance
                 updated_at INTEGER NOT NULL   -- ms since the epoch
             );
             CREATE TABLE IF NOT EXISTS bridges (
                 id   TEXT PRIMARY KEY,
                 data TEXT NOT NULL      -- JSON, see crate::bridge
             );
             CREATE TABLE IF NOT EXISTS eq_assignments (
                 kind       TEXT NOT NULL,      -- 'album' | 'track'
                 key        TEXT NOT NULL,      -- album key / file path
                 output_id  TEXT NOT NULL,
                 preset_id  INTEGER,
                 label      TEXT NOT NULL,
                 data       TEXT NOT NULL,      -- JSON EqSettings (a copy for presets)
                 mode       TEXT NOT NULL,      -- 'add' | 'replace'
                 updated_at INTEGER NOT NULL,
                 PRIMARY KEY (kind, key, output_id)
             );
             CREATE TABLE IF NOT EXISTS eq_assignments_own (  -- a person's own (multi-user phase 9)
                 owner      INTEGER NOT NULL,   -- user id
                 kind       TEXT NOT NULL,
                 key        TEXT NOT NULL,
                 output_id  TEXT NOT NULL,
                 preset_id  INTEGER,
                 label      TEXT NOT NULL,
                 data       TEXT NOT NULL,
                 mode       TEXT NOT NULL,
                 updated_at INTEGER NOT NULL,
                 PRIMARY KEY (owner, kind, key, output_id)
             );
             CREATE TABLE IF NOT EXISTS eq_presets (
                 id         INTEGER PRIMARY KEY,
                 name       TEXT NOT NULL UNIQUE COLLATE NOCASE,
                 data       TEXT NOT NULL,      -- JSON EqSettings
                 updated_at INTEGER NOT NULL
             );",
        )?;
        // Columns added after the first release; "duplicate column" errors are expected.
        for col in ["vol_min INTEGER", "vol_max INTEGER", "latency_ms INTEGER", "sync_offset_ms INTEGER", "device_volume INTEGER", "exclusive INTEGER"] {
            let _ = conn.execute(&format!("ALTER TABLE output_settings ADD COLUMN {col}"), []);
        }
        crate::users::create_tables(&conn)?;
        crate::activity::create_table(&conn)?;
        crate::changelog::create_table(&conn)?;
        Ok(Self { conn: Mutex::new(conn) })
    }

    /// The connection, for modules that keep their own tables here (users, sessions).
    pub(crate) fn conn(&self) -> parking_lot::MutexGuard<'_, Connection> {
        self.conn.lock()
    }

    /// In-memory store (tests, or when no database is wanted).
    pub fn in_memory() -> Self {
        Self::open(Path::new(":memory:")).expect("in-memory sqlite")
    }

    /// Ids of outputs the user has hidden.
    pub fn disabled_outputs(&self) -> HashSet<String> {
        let c = self.conn.lock();
        let Ok(mut st) = c.prepare("SELECT id FROM output_settings WHERE enabled = 0") else { return HashSet::new() };
        st.query_map([], |r| r.get::<_, String>(0)).map(|rows| rows.filter_map(|r| r.ok()).collect()).unwrap_or_default()
    }

    pub fn zone_names(&self) -> std::collections::HashMap<String, String> {
        let c = self.conn.lock();
        let Ok(mut st) = c.prepare("SELECT key, name FROM zone_names") else { return Default::default() };
        st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))).map(|rows| rows.filter_map(|r| r.ok()).collect()).unwrap_or_default()
    }

    /// Set (or with `None`, clear) the custom name for a set of outputs.
    pub fn set_zone_name(&self, key: &str, name: Option<&str>) -> Result<()> {
        let c = self.conn.lock();
        match name {
            Some(n) => c.execute("INSERT INTO zone_names(key, name) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET name = excluded.name", params![key, n])?,
            None => c.execute("DELETE FROM zone_names WHERE key = ?1", [key])?,
        };
        Ok(())
    }

    /// Appearance profiles as stored: (id, name, JSON data, updated_at ms), oldest first.
    pub fn appearance_profiles(&self) -> Vec<(String, String, String, i64)> {
        let c = self.conn.lock();
        let Ok(mut st) = c.prepare("SELECT id, name, data, updated_at FROM appearance_profiles ORDER BY rowid") else { return Vec::new() };
        st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))).map(|rows| rows.filter_map(|r| r.ok()).collect()).unwrap_or_default()
    }

    pub fn put_appearance_profile(&self, id: &str, name: &str, data: &str, updated_at: i64) -> Result<()> {
        self.conn.lock().execute(
            "INSERT INTO appearance_profiles(id, name, data, updated_at) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(id) DO UPDATE SET name = excluded.name, data = excluded.data, updated_at = excluded.updated_at",
            params![id, name, data, updated_at],
        )?;
        Ok(())
    }

    pub fn delete_appearance_profile(&self, id: &str) -> Result<bool> {
        Ok(self.conn.lock().execute("DELETE FROM appearance_profiles WHERE id = ?1", [id])? > 0)
    }

    /// Bridges the server has seen: (id, JSON settings), oldest first.
    pub fn bridges(&self) -> Vec<(String, String)> {
        let c = self.conn.lock();
        let Ok(mut st) = c.prepare("SELECT id, data FROM bridges ORDER BY rowid") else { return Vec::new() };
        st.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).map(|rows| rows.filter_map(|r| r.ok()).collect()).unwrap_or_default()
    }

    pub fn put_bridge(&self, id: &str, data: &str) -> Result<()> {
        self.conn.lock().execute("INSERT INTO bridges(id, data) VALUES (?1, ?2) ON CONFLICT(id) DO UPDATE SET data = excluded.data", params![id, data])?;
        Ok(())
    }

    pub fn delete_bridge(&self, id: &str) -> Result<bool> {
        Ok(self.conn.lock().execute("DELETE FROM bridges WHERE id = ?1", [id])? > 0)
    }

    /// Small key/value store for server state (e.g. saved zones).
    pub fn kv(&self, key: &str) -> Option<String> {
        self.conn.lock().query_row("SELECT value FROM kv WHERE key = ?1", [key], |r| r.get(0)).ok()
    }

    pub fn set_kv(&self, key: &str, value: &str) -> Result<()> {
        self.conn.lock().execute("INSERT INTO kv(key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value", params![key, value])?;
        Ok(())
    }

    pub fn zone_icons(&self) -> std::collections::HashMap<String, String> {
        let c = self.conn.lock();
        let Ok(mut st) = c.prepare("SELECT key, icon FROM zone_icons") else { return Default::default() };
        st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))).map(|rows| rows.filter_map(|r| r.ok()).collect()).unwrap_or_default()
    }

    /// Set (or with `None`, clear) the icon for a set of outputs.
    pub fn set_zone_icon(&self, key: &str, icon: Option<&str>) -> Result<()> {
        let c = self.conn.lock();
        match icon {
            Some(i) => c.execute("INSERT INTO zone_icons(key, icon) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET icon = excluded.icon", params![key, i])?,
            None => c.execute("DELETE FROM zone_icons WHERE key = ?1", [key])?,
        };
        Ok(())
    }

    pub fn service_credentials(&self, service: &str) -> Option<crate::services::Credentials> {
        let c = self.conn.lock();
        let data: Option<String> = c.query_row("SELECT data FROM service_config WHERE service = ?1", [service], |r| r.get(0)).ok();
        data.and_then(|d| serde_json::from_str(&d).ok())
    }

    pub fn set_service_credentials(&self, service: &str, creds: Option<&crate::services::Credentials>) -> Result<()> {
        let c = self.conn.lock();
        match creds {
            Some(cr) => c.execute(
                "INSERT INTO service_config(service, data) VALUES (?1, ?2)
                 ON CONFLICT(service) DO UPDATE SET data = excluded.data",
                params![service, serde_json::to_string(cr)?],
            )?,
            None => c.execute("DELETE FROM service_config WHERE service = ?1", [service])?,
        };
        Ok(())
    }

    pub fn output_eq(&self, id: &str) -> Option<crate::eq::EqSettings> {
        let c = self.conn.lock();
        let data: String = c.query_row("SELECT data FROM output_eq WHERE id = ?1", [id], |r| r.get(0)).ok()?;
        serde_json::from_str(&data).ok()
    }

    pub fn set_output_eq(&self, id: &str, eq: Option<&crate::eq::EqSettings>) -> Result<()> {
        let c = self.conn.lock();
        match eq {
            Some(e) => c.execute("INSERT INTO output_eq(id, data) VALUES (?1, ?2) ON CONFLICT(id) DO UPDATE SET data = excluded.data", params![id, serde_json::to_string(e)?])?,
            None => c.execute("DELETE FROM output_eq WHERE id = ?1", [id])?,
        };
        Ok(())
    }

    pub fn output_correction(&self, id: &str) -> Option<crate::correction::Correction> {
        let c = self.conn.lock();
        let data: String = c.query_row("SELECT data FROM output_correction WHERE id = ?1", [id], |r| r.get(0)).ok()?;
        let mut cfg: crate::correction::Correction = serde_json::from_str(&data).ok()?;
        // the convolution filter's samples
        if let Some(f) = cfg.fir.as_mut() {
            let blob: Option<Vec<u8>> = c.query_row("SELECT samples FROM output_fir WHERE id = ?1", [id], |r| r.get(0)).ok();
            match blob {
                Some(b) if b.len() == f.taps * f.channels as usize * 4 => {
                    let all: Vec<f64> = b.chunks_exact(4).map(|x| f32::from_le_bytes([x[0], x[1], x[2], x[3]]) as f64).collect();
                    let channels = all.chunks(f.taps).map(|c| c.to_vec()).collect();
                    f.data = Some(std::sync::Arc::new(crate::correction::fir::FirData { channels }));
                }
                _ => cfg.fir = None,
            }
        }
        Some(cfg)
    }

    pub fn set_output_correction(&self, id: &str, cfg: Option<&crate::correction::Correction>) -> Result<()> {
        let c = self.conn.lock();
        match cfg {
            Some(e) => {
                c.execute("INSERT INTO output_correction(id, data) VALUES (?1, ?2) ON CONFLICT(id) DO UPDATE SET data = excluded.data", params![id, serde_json::to_string(e)?])?;
                match e.fir.as_ref().and_then(|f| f.data.as_ref()) {
                    Some(d) => {
                        let blob: Vec<u8> = d.channels.iter().flatten().flat_map(|x| (*x as f32).to_le_bytes()).collect();
                        c.execute("INSERT INTO output_fir(id, samples) VALUES (?1, ?2) ON CONFLICT(id) DO UPDATE SET samples = excluded.samples", params![id, blob])?;
                    }
                    None => {
                        c.execute("DELETE FROM output_fir WHERE id = ?1", [id])?;
                    }
                }
            }
            None => {
                c.execute("DELETE FROM output_correction WHERE id = ?1", [id])?;
                c.execute("DELETE FROM output_fir WHERE id = ?1", [id])?;
            }
        };
        Ok(())
    }

    /// The user's own EQ presets, by name.
    pub fn eq_presets(&self) -> Vec<EqPreset> {
        let c = self.conn.lock();
        let Ok(mut st) = c.prepare("SELECT id, name, data, updated_at FROM eq_presets ORDER BY name COLLATE NOCASE") else { return Vec::new() };
        st.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, i64>(3)?)))
            .map(|rows| rows.filter_map(|r| r.ok()).filter_map(|(id, name, data, updated_at)| serde_json::from_str(&data).ok().map(|eq| EqPreset { id, name, eq, updated_at })).collect())
            .unwrap_or_default()
    }

    pub fn eq_preset(&self, id: i64) -> Option<EqPreset> {
        self.eq_presets().into_iter().find(|p| p.id == id)
    }

    fn check_preset_name(c: &Connection, name: &str, except: i64) -> Result<String> {
        let n = name.trim();
        if n.is_empty() || n.chars().count() > 60 {
            anyhow::bail!("a preset needs a name of 1 to 60 characters");
        }
        if crate::eq::BUILTIN_PRESETS.iter().any(|b| b.eq_ignore_ascii_case(n)) {
            anyhow::bail!("“{n}” is a built-in preset; choose another name");
        }
        let taken: bool = c.query_row("SELECT 1 FROM eq_presets WHERE name = ?1 AND id != ?2", params![n, except], |_| Ok(true)).unwrap_or(false);
        if taken {
            anyhow::bail!("there's already a preset called “{n}”");
        }
        Ok(n.to_string())
    }

    pub fn create_eq_preset(&self, name: &str, mut eq: crate::eq::EqSettings) -> Result<EqPreset> {
        eq.validate()?;
        let c = self.conn.lock();
        if c.query_row("SELECT COUNT(*) FROM eq_presets", [], |r| r.get::<_, i64>(0))? >= 200 {
            anyhow::bail!("at most 200 presets");
        }
        let name = Self::check_preset_name(&c, name, -1)?;
        let now = chrono::Utc::now().timestamp_millis();
        c.execute("INSERT INTO eq_presets(name, data, updated_at) VALUES (?1, ?2, ?3)", params![name, serde_json::to_string(&eq)?, now])?;
        Ok(EqPreset { id: c.last_insert_rowid(), name, eq, updated_at: now })
    }

    pub fn update_eq_preset(&self, id: i64, name: Option<&str>, eq: Option<crate::eq::EqSettings>) -> Result<Option<EqPreset>> {
        {
            let c = self.conn.lock();
            if c.query_row("SELECT 1 FROM eq_presets WHERE id = ?1", [id], |_| Ok(())).is_err() {
                return Ok(None);
            }
            let now = chrono::Utc::now().timestamp_millis();
            if let Some(n) = name {
                let n = Self::check_preset_name(&c, n, id)?;
                c.execute("UPDATE eq_presets SET name = ?2, updated_at = ?3 WHERE id = ?1", params![id, n, now])?;
            }
            if let Some(mut e) = eq {
                e.validate()?;
                c.execute("UPDATE eq_presets SET data = ?2, updated_at = ?3 WHERE id = ?1", params![id, serde_json::to_string(&e)?, now])?;
            }
        }
        Ok(self.eq_preset(id))
    }

    /// The household's assignments and everyone's own (multi-user phase 9).
    pub fn eq_assignments(&self) -> Vec<crate::eqassign::Assignment> {
        let c = self.conn.lock();
        let Ok(mut st) = c.prepare(
            "SELECT kind, key, output_id, preset_id, label, data, mode, updated_at, NULL FROM eq_assignments
             UNION ALL SELECT kind, key, output_id, preset_id, label, data, mode, updated_at, owner FROM eq_assignments_own",
        ) else {
            return Vec::new();
        };
        st.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, Option<i64>>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, String>(5)?,
                r.get::<_, String>(6)?,
                r.get::<_, i64>(7)?,
                r.get::<_, Option<i64>>(8)?,
            ))
        })
        .map(|rows| {
            rows.filter_map(|r| r.ok())
                .filter_map(|(kind, key, output_id, preset_id, label, data, mode, updated_at, owner)| {
                    serde_json::from_str(&data).ok().map(|eq| crate::eqassign::Assignment { kind, key, output_id, preset_id, label, eq, mode, updated_at, owner })
                })
                .collect()
        })
        .unwrap_or_default()
    }

    pub fn set_eq_assignment(&self, a: &crate::eqassign::Assignment) -> Result<()> {
        let data = serde_json::to_string(&a.eq)?;
        match a.owner {
            None => self.conn.lock().execute(
                "INSERT OR REPLACE INTO eq_assignments(kind, key, output_id, preset_id, label, data, mode, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![a.kind, a.key, a.output_id, a.preset_id, a.label, data, a.mode, a.updated_at],
            )?,
            Some(o) => self.conn.lock().execute(
                "INSERT OR REPLACE INTO eq_assignments_own(owner, kind, key, output_id, preset_id, label, data, mode, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                params![o, a.kind, a.key, a.output_id, a.preset_id, a.label, data, a.mode, a.updated_at],
            )?,
        };
        Ok(())
    }

    pub fn delete_eq_assignment(&self, kind: &str, key: &str, output_id: &str, owner: Option<i64>) -> Result<bool> {
        let c = self.conn.lock();
        let n = match owner {
            None => c.execute("DELETE FROM eq_assignments WHERE kind = ?1 AND key = ?2 AND output_id = ?3", params![kind, key, output_id])?,
            Some(o) => c.execute("DELETE FROM eq_assignments_own WHERE owner = ?4 AND kind = ?1 AND key = ?2 AND output_id = ?3", params![kind, key, output_id, o])?,
        };
        Ok(n > 0)
    }

    /// An album was renamed: its assignments follow (where the new key has none for that speaker).
    pub fn rekey_eq_assignments(&self, kind: &str, old: &str, new: &str) -> Result<usize> {
        let c = self.conn.lock();
        let mut n = 0;
        for t in ["eq_assignments", "eq_assignments_own"] {
            n += c.execute(&format!("UPDATE OR IGNORE {t} SET key = ?3 WHERE kind = ?1 AND key = ?2"), params![kind, old, new])?;
            c.execute(&format!("DELETE FROM {t} WHERE kind = ?1 AND key = ?2"), params![kind, old])?;
        }
        Ok(n)
    }

    pub fn delete_eq_preset(&self, id: i64) -> Result<bool> {
        Ok(self.conn.lock().execute("DELETE FROM eq_presets WHERE id = ?1", [id])? > 0)
    }

    pub fn output_latency(&self, id: &str) -> Option<i64> {
        self.conn.lock().query_row("SELECT latency_ms FROM output_settings WHERE id = ?1", [id], |r| r.get::<_, Option<i64>>(0)).ok().flatten()
    }

    pub fn output_sync_offset(&self, id: &str) -> Option<i64> {
        self.conn.lock().query_row("SELECT sync_offset_ms FROM output_settings WHERE id = ?1", [id], |r| r.get::<_, Option<i64>>(0)).ok().flatten()
    }

    pub fn set_output_sync_offset(&self, id: &str, ms: Option<i64>) -> Result<()> {
        self.conn.lock().execute("INSERT INTO output_settings(id, sync_offset_ms) VALUES (?1, ?2) ON CONFLICT(id) DO UPDATE SET sync_offset_ms = excluded.sync_offset_ms", params![id, ms])?;
        Ok(())
    }

    /// Whether an output with its own volume control should use it (`None`: not chosen, which
    /// means yes).
    pub fn output_device_volume(&self, id: &str) -> Option<bool> {
        self.conn.lock().query_row("SELECT device_volume FROM output_settings WHERE id = ?1", [id], |r| r.get::<_, Option<bool>>(0)).ok().flatten()
    }

    /// Whether a card that can be opened exclusively should be (`None`: not chosen, no).
    pub fn output_exclusive(&self, id: &str) -> bool {
        self.conn.lock().query_row("SELECT exclusive FROM output_settings WHERE id = ?1", [id], |r| r.get::<_, Option<bool>>(0)).ok().flatten().unwrap_or(false)
    }

    pub fn set_output_exclusive(&self, id: &str, on: bool) -> Result<()> {
        self.conn.lock().execute("INSERT INTO output_settings(id, exclusive) VALUES (?1, ?2) ON CONFLICT(id) DO UPDATE SET exclusive = excluded.exclusive", params![id, on])?;
        Ok(())
    }

    pub fn set_output_device_volume(&self, id: &str, on: bool) -> Result<()> {
        self.conn.lock().execute("INSERT INTO output_settings(id, device_volume) VALUES (?1, ?2) ON CONFLICT(id) DO UPDATE SET device_volume = excluded.device_volume", params![id, on])?;
        Ok(())
    }

    pub fn set_output_latency(&self, id: &str, ms: Option<i64>) -> Result<()> {
        self.conn.lock().execute("INSERT INTO output_settings(id, latency_ms) VALUES (?1, ?2) ON CONFLICT(id) DO UPDATE SET latency_ms = excluded.latency_ms", params![id, ms])?;
        Ok(())
    }

    /// Volume ranges set for outputs: id → (min, max).
    pub fn volume_ranges(&self) -> std::collections::HashMap<String, (u32, u32)> {
        let c = self.conn.lock();
        let Ok(mut st) = c.prepare("SELECT id, vol_min, vol_max FROM output_settings WHERE vol_min IS NOT NULL AND vol_max IS NOT NULL") else {
            return Default::default();
        };
        st.query_map([], |r| Ok((r.get::<_, String>(0)?, (r.get::<_, u32>(1)?, r.get::<_, u32>(2)?)))).map(|rows| rows.filter_map(|r| r.ok()).collect()).unwrap_or_default()
    }

    /// Set (or with `None`, clear) an output's volume range.
    pub fn set_volume_range(&self, id: &str, range: Option<(u32, u32)>) -> Result<()> {
        let (min, max) = range.map(|(a, b)| (Some(a), Some(b))).unwrap_or((None, None));
        self.conn.lock().execute(
            "INSERT INTO output_settings(id, vol_min, vol_max) VALUES (?1, ?2, ?3)
             ON CONFLICT(id) DO UPDATE SET vol_min = excluded.vol_min, vol_max = excluded.vol_max",
            params![id, min, max],
        )?;
        Ok(())
    }

    pub fn set_output_enabled(&self, id: &str, enabled: bool) -> Result<()> {
        self.conn.lock().execute(
            "INSERT INTO output_settings(id, enabled) VALUES (?1, ?2)
             ON CONFLICT(id) DO UPDATE SET enabled = excluded.enabled",
            params![id, enabled],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn correction_and_its_filter_samples_persist() {
        let s = Settings::in_memory();
        let fir = crate::correction::fir::FirConfig::from_samples("room.wav", 48_000, 2, &[0.5, 0.25, -0.125, 0.0, 0.0, 0.0625]).unwrap();
        let cfg = crate::correction::Correction { fir: Some(fir), ..Default::default() };
        s.set_output_correction("out", Some(&cfg)).unwrap();
        let back = s.output_correction("out").unwrap();
        let data = back.fir.as_ref().and_then(|f| f.data.clone()).expect("samples loaded");
        assert_eq!(data.channels, vec![vec![0.5, -0.125, 0.0], vec![0.25, 0.0, 0.0625]]);
        assert_eq!(back, cfg);
        // without the filter: its samples go too
        s.set_output_correction("out", Some(&crate::correction::Correction::default())).unwrap();
        assert!(s.output_correction("out").unwrap().fir.is_none());
        let rows: i64 = s.conn.lock().query_row("SELECT COUNT(*) FROM output_fir", [], |r| r.get(0)).unwrap();
        assert_eq!(rows, 0);
        s.set_output_correction("out", None).unwrap();
        assert!(s.output_correction("out").is_none());
    }

    #[test]
    fn persists_enabled_flag() {
        let s = Settings::in_memory();
        assert!(s.disabled_outputs().is_empty());
        s.set_output_enabled("local:alsa:hw:CARD=2,DEV=7", false).unwrap();
        s.set_output_enabled("upnp:RINCON_X", false).unwrap();
        s.set_output_enabled("upnp:RINCON_X", true).unwrap();
        let d = s.disabled_outputs();
        assert_eq!(d.len(), 1);
        assert!(d.contains("local:alsa:hw:CARD=2,DEV=7"));
    }

    #[test]
    fn volume_ranges_roundtrip() {
        let s = Settings::in_memory();
        s.set_output_enabled("a", false).unwrap();
        s.set_volume_range("a", Some((10, 35))).unwrap();
        s.set_volume_range("b", Some((0, 50))).unwrap();
        s.set_volume_range("b", None).unwrap();
        let r = s.volume_ranges();
        assert_eq!(r.get("a"), Some(&(10, 35)));
        assert!(!r.contains_key("b"));
        assert!(s.disabled_outputs().contains("a"), "range update keeps the enabled flag");
    }

    #[test]
    fn zone_icons_roundtrip() {
        let s = Settings::in_memory();
        s.set_zone_icon("a", Some("sofa")).unwrap();
        s.set_zone_icon("a+b", Some("kitchen")).unwrap();
        s.set_zone_icon("a+b", None).unwrap();
        let m = s.zone_icons();
        assert_eq!(m.get("a").map(String::as_str), Some("sofa"));
        assert!(!m.contains_key("a+b"));
        assert!(crate::zone::valid_icon("bed-double"));
        assert!(!crate::zone::valid_icon("../x") && !crate::zone::valid_icon(""));
    }

    #[test]
    fn zone_names_roundtrip() {
        let s = Settings::in_memory();
        s.set_zone_name("a+b", Some("Downstairs")).unwrap();
        s.set_zone_name("a", Some("Kitchen")).unwrap();
        s.set_zone_name("a", Some("Kitchen 2")).unwrap();
        s.set_zone_name("a+b", None).unwrap();
        let n = s.zone_names();
        assert_eq!(n.len(), 1);
        assert_eq!(n["a"], "Kitchen 2");
    }
}
