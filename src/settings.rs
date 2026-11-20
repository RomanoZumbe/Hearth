//! Persistent per-device settings (stored next to the library in the same SQLite file).

use std::collections::HashSet;
use std::path::Path;

use anyhow::Result;
use parking_lot::Mutex;
use rusqlite::{params, Connection};

pub struct Settings {
    conn: Mutex<Connection>,
}

impl Settings {
    pub fn open(db: &Path) -> Result<Self> {
        let conn = Connection::open(db)?;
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
             CREATE TABLE IF NOT EXISTS zone_icons (
                 key  TEXT PRIMARY KEY,   -- same keys as zone_names
                 icon TEXT NOT NULL
             );",
        )?;
        Ok(Self { conn: Mutex::new(conn) })
    }

    /// In-memory store (tests, or when no database is wanted).
    pub fn in_memory() -> Self {
        Self::open(Path::new(":memory:")).expect("in-memory sqlite")
    }

    /// Ids of outputs the user has hidden.
    pub fn disabled_outputs(&self) -> HashSet<String> {
        let c = self.conn.lock();
        let Ok(mut st) = c.prepare("SELECT id FROM output_settings WHERE enabled = 0") else { return HashSet::new() };
        st.query_map([], |r| r.get::<_, String>(0))
            .map(|rows| rows.filter_map(|r| r.ok()).collect())
            .unwrap_or_default()
    }

    pub fn zone_names(&self) -> std::collections::HashMap<String, String> {
        let c = self.conn.lock();
        let Ok(mut st) = c.prepare("SELECT key, name FROM zone_names") else { return Default::default() };
        st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
            .map(|rows| rows.filter_map(|r| r.ok()).collect())
            .unwrap_or_default()
    }

    /// Set (or with `None`, clear) the custom name for a set of outputs.
    pub fn set_zone_name(&self, key: &str, name: Option<&str>) -> Result<()> {
        let c = self.conn.lock();
        match name {
            Some(n) => c.execute(
                "INSERT INTO zone_names(key, name) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET name = excluded.name",
                params![key, n],
            )?,
            None => c.execute("DELETE FROM zone_names WHERE key = ?1", [key])?,
        };
        Ok(())
    }

    pub fn zone_icons(&self) -> std::collections::HashMap<String, String> {
        let c = self.conn.lock();
        let Ok(mut st) = c.prepare("SELECT key, icon FROM zone_icons") else { return Default::default() };
        st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))
            .map(|rows| rows.filter_map(|r| r.ok()).collect())
            .unwrap_or_default()
    }

    /// Set (or with `None`, clear) the icon for a set of outputs.
    pub fn set_zone_icon(&self, key: &str, icon: Option<&str>) -> Result<()> {
        let c = self.conn.lock();
        match icon {
            Some(i) => c.execute(
                "INSERT INTO zone_icons(key, icon) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET icon = excluded.icon",
                params![key, i],
            )?,
            None => c.execute("DELETE FROM zone_icons WHERE key = ?1", [key])?,
        };
        Ok(())
    }

    pub fn service_credentials(&self, service: &str) -> Option<crate::services::Credentials> {
        let c = self.conn.lock();
        let data: Option<String> =
            c.query_row("SELECT data FROM service_config WHERE service = ?1", [service], |r| r.get(0)).ok();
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
