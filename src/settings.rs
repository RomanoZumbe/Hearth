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
}
