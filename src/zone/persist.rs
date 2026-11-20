//! Zones survive restarts: groups, queues, positions and repeat/shuffle are saved (every 15 s
//! when something changed, and on shutdown) and restored when their outputs are present again.
//! Network speakers register a few seconds after start, so restoring happens incrementally.
//! Restored queues are paused; nothing starts playing by itself.

use std::path::PathBuf;
use std::sync::{Arc, Weak};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use super::{Cmd, QueueItem, Repeat, ZoneManager};

const KEY: &str = "zones";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SavedItem {
    pub item: QueueItem,
    /// Not part of the item's JSON (the API hides them), so stored alongside.
    #[serde(default)]
    pub path: PathBuf,
    #[serde(default)]
    pub stream_url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SavedZone {
    /// Output ids, in zone order (the first is the leader).
    pub outputs: Vec<String>,
    pub queue: Vec<SavedItem>,
    pub index: Option<usize>,
    pub position_ms: u64,
    pub repeat: Repeat,
    pub shuffle: bool,
}

impl ZoneManager {
    /// Load the saved layout; restore what is already possible.
    pub(super) fn load_saved(self: &Arc<Self>) {
        let saved: Vec<SavedZone> = self
            .settings
            .kv(KEY)
            .and_then(|s| serde_json::from_str(&s).map_err(|e| tracing::warn!("saved zones unreadable: {e}")).ok())
            .unwrap_or_default();
        if !saved.is_empty() {
            tracing::info!("restoring {} saved zone(s) as their outputs appear", saved.len());
        }
        *self.pending.lock() = saved;
        self.restore_pending();
        // Periodic save; holds only a weak reference so the manager can go away.
        let weak: Weak<Self> = Arc::downgrade(self);
        std::thread::Builder::new()
            .name("zone-timers".into())
            .spawn(move || {
                let mut n = 0u64;
                loop {
                    std::thread::sleep(Duration::from_secs(1));
                    let Some(m) = weak.upgrade() else { return };
                    m.tick_sleep();
                    n += 1;
                    if n % 15 == 0 {
                        m.save();
                    }
                }
            })
            .expect("spawn zone-timers");
    }

    /// Current layout and queues, as saved.
    fn snapshot_saved(&self) -> Vec<SavedZone> {
        let zones = self.zones.lock();
        let mut out: Vec<SavedZone> = zones
            .values()
            .filter_map(|z| {
                let st = z.state.lock();
                // Speaker-side streaming (TIDAL/Spotify on Sonos) can't be resumed from here.
                if st.external.is_some() {
                    return None;
                }
                let outputs: Vec<String> = st.outputs.iter().map(|o| o.id.clone()).collect();
                if st.queue.is_empty() && outputs.len() < 2 {
                    return None; // nothing worth remembering
                }
                Some(SavedZone {
                    outputs,
                    queue: st
                        .queue
                        .iter()
                        .map(|q| SavedItem { item: q.clone(), path: q.path.clone(), stream_url: q.stream_url.clone() })
                        .collect(),
                    index: st.index,
                    position_ms: st.position_ms,
                    repeat: st.repeat,
                    shuffle: st.shuffle,
                })
            })
            .collect();
        // Zones still waiting for their outputs stay saved.
        for p in self.pending.lock().iter() {
            if !out.iter().any(|z| z.outputs.iter().any(|o| p.outputs.contains(o))) {
                out.push(p.clone());
            }
        }
        out.sort_by(|a, b| a.outputs.cmp(&b.outputs));
        out
    }

    /// Save the layout if it changed since the last save.
    pub fn save(&self) {
        let json = match serde_json::to_string(&self.snapshot_saved()) {
            Ok(j) => j,
            Err(e) => return tracing::warn!("saving zones: {e}"),
        };
        let mut last = self.last_saved.lock();
        if *last == json {
            return;
        }
        if let Err(e) = self.settings.set_kv(KEY, &json) {
            tracing::warn!("saving zones: {e:#}");
            return;
        }
        *last = json;
    }

    /// Restore saved zones whose outputs are all present (called at start and whenever an output
    /// registers). Only touches idle zones, so it never interrupts something the user started.
    pub(super) fn restore_pending(&self) {
        let pending = std::mem::take(&mut *self.pending.lock());
        let mut keep = Vec::new();
        // Larger groups first, so a speaker isn't claimed by a smaller saved zone.
        let mut pending = pending;
        pending.sort_by_key(|z| std::cmp::Reverse(z.outputs.len()));
        for saved in pending {
            if !self.try_restore(&saved) {
                keep.push(saved);
            }
        }
        self.pending.lock().extend(keep);
    }

    fn try_restore(&self, saved: &SavedZone) -> bool {
        let present = saved.outputs.iter().all(|id| self.output(id).is_some() && self.is_enabled(id));
        if !present {
            return false;
        }
        let zone_ids: Vec<String> = saved.outputs.iter().filter_map(|o| self.zone_of_output(o)).collect();
        if zone_ids.len() != saved.outputs.len() {
            return false;
        }
        // Every involved zone must be idle and contain only outputs of this saved zone.
        {
            let zones = self.zones.lock();
            for zid in &zone_ids {
                let Some(z) = zones.get(zid) else { return false };
                let st = z.state.lock();
                if !st.queue.is_empty() || st.external.is_some() || st.outputs.iter().any(|o| !saved.outputs.contains(&o.id)) {
                    tracing::debug!("not restoring {:?}: zone {zid} is in use", saved.outputs);
                    return true; // give up on this one; the user has moved on
                }
            }
        }
        let mut unique = zone_ids.clone();
        unique.dedup();
        let leader = unique[0].clone();
        if unique.len() > 1 && self.group(&leader, &unique[1..]).is_err() {
            return false;
        }
        if !saved.queue.is_empty() {
            let items: Vec<QueueItem> = saved
                .queue
                .iter()
                .map(|s| {
                    let mut q = s.item.clone();
                    q.path = s.path.clone();
                    q.stream_url = s.stream_url.clone();
                    q
                })
                .collect();
            let start = saved.index.unwrap_or(0).min(items.len() - 1);
            // Live items restart from the live edge.
            let position_ms = if items[start].is_live() { 0 } else { saved.position_ms };
            let _ = self.send(&leader, Cmd::SetQueue { items, start, position_ms, play: false });
            if let Some(z) = self.zones.lock().get(&leader) {
                let mut st = z.state.lock();
                st.repeat = saved.repeat;
                st.shuffle = saved.shuffle; // set directly: SetShuffle would reshuffle the queue
            }
            let _ = self.send(&leader, Cmd::Refresh);
        }
        tracing::info!("restored zone {:?} ({} queued)", saved.outputs, saved.queue.len());
        true
    }
}
