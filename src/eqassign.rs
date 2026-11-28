//! EQ for an album or a track on one speaker. An assignment names a preset (its current curve
//! is used; a copy is kept in case the preset is deleted) or carries its own curve, and says
//! whether it is added after the speaker's own EQ or replaces it. A track's EQ wins over its
//! album's. Keys are the album key (album artist + title) and the track's file path, so they
//! survive rescans; renamed albums take theirs along. The player asks [`resolve`] whenever a
//! track starts (and again when assignments change).
//!
//! **Per person** (multi-user plan, phase 9): people set their own EQ for an album or track on a
//! speaker ("for me"); admins' "for everyone" ones are the household's. What applies to an item
//! is, in order: its owner's own track EQ, their own album EQ, the household's track EQ, the
//! household's album EQ (then the speaker's own EQ, added to or replaced). The owner is whoever
//! queued or started the item (the host of a shared listening session, phase 10).

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};

use anyhow::{anyhow, bail, Result};
use serde::{Deserialize, Serialize};

use crate::eq::EqSettings;
use crate::library::Library;
use crate::settings::Settings;

/// One stored assignment.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Assignment {
    /// "album" or "track".
    pub kind: String,
    #[serde(skip_serializing)]
    pub key: String,
    pub output_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preset_id: Option<i64>,
    /// The preset's (or built-in curve's) name, "Own curve" otherwise.
    pub label: String,
    /// The curve (for a preset: a copy, used if the preset is deleted).
    pub eq: EqSettings,
    /// "add" (after the speaker's own EQ) or "replace".
    pub mode: String,
    pub updated_at: i64,
    /// Whose it is (a user id); `None`: the household's (set "for everyone").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<i64>,
}

/// What applies to one track on one speaker.
#[derive(Debug, Clone, Serialize)]
pub struct ItemEq {
    pub eq: EqSettings,
    pub replace: bool,
    /// "album" or "track".
    pub scope: &'static str,
    pub label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preset_id: Option<i64>,
    /// A person's own EQ: who, and their name (for "EQ · album · Anna's Warm").
    #[serde(skip_serializing_if = "Option::is_none")]
    pub owner: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub owner_name: Option<String>,
    /// Changes whenever what applies changes (for the player's filters).
    #[serde(skip)]
    pub version: u64,
}

struct Store {
    settings: Arc<Settings>,
    lib: Arc<Library>,
    rows: parking_lot::RwLock<Vec<Assignment>>,
}

static STORE: OnceLock<Store> = OnceLock::new();
static GEN: AtomicU64 = AtomicU64::new(1);

/// Load the assignments (call once at startup).
pub fn init(settings: Arc<Settings>, lib: Arc<Library>) {
    let rows = settings.eq_assignments();
    let _ = STORE.set(Store { settings, lib, rows: parking_lot::RwLock::new(rows) });
    crate::library::edits::set_rekey_hook(Box::new(|old, new| {
        if let Some(s) = STORE.get() {
            if s.settings.rekey_eq_assignments("album", old, new).unwrap_or(0) > 0 {
                reload();
            }
        }
    }));
}

/// A counter that moves whenever assignments or presets change.
pub fn generation() -> u64 {
    GEN.load(Ordering::Relaxed)
}

/// Presets changed (their curves are used live): everything is worked out again.
pub fn bump() {
    GEN.fetch_add(1, Ordering::Relaxed);
}

fn reload() {
    if let Some(s) = STORE.get() {
        *s.rows.write() = s.settings.eq_assignments();
    }
    bump();
}

fn version_of(a: &Assignment, eq: &EqSettings) -> u64 {
    let mut h = DefaultHasher::new();
    generation().hash(&mut h);
    a.kind.hash(&mut h);
    a.key.hash(&mut h);
    a.mode.hash(&mut h);
    a.owner.hash(&mut h);
    serde_json::to_string(eq).unwrap_or_default().hash(&mut h);
    h.finish() | 1
}

fn item_eq(s: &Store, a: &Assignment) -> ItemEq {
    let preset = a.preset_id.and_then(|id| s.settings.eq_preset(id));
    let (eq, label) = match &preset {
        Some(p) => (p.eq.clone(), p.name.clone()),
        None => (a.eq.clone(), a.label.clone()),
    };
    ItemEq {
        version: version_of(a, &eq),
        eq: EqSettings { enabled: true, ..eq },
        replace: a.mode == "replace",
        scope: if a.kind == "track" { "track" } else { "album" },
        label,
        preset_id: preset.map(|p| p.id),
        owner: a.owner,
        owner_name: a.owner.and_then(|u| crate::users::get(&s.settings, u).ok().flatten()).map(|u| u.name),
    }
}

/// The album/track EQ for a file on a speaker, if any, for the item of `user` (their own track
/// EQ, their own album EQ, the household's track EQ, the household's album EQ).
pub fn resolve(path: &str, album_id: i64, output_id: &str, user: Option<i64>) -> Option<Arc<ItemEq>> {
    let s = STORE.get()?;
    let rows = s.rows.read();
    if rows.is_empty() {
        return None;
    }
    let mut album_key: Option<Option<String>> = None;
    let owners: Vec<Option<i64>> = match user {
        Some(u) => vec![Some(u), None],
        None => vec![None],
    };
    for owner in owners {
        if let Some(a) = rows.iter().find(|a| a.owner == owner && a.kind == "track" && a.key == path && a.output_id == output_id) {
            return Some(Arc::new(item_eq(s, a)));
        }
        let key = album_key.get_or_insert_with(|| s.lib.album_key(album_id).ok().flatten());
        if let Some(key) = key.as_deref() {
            if let Some(a) = rows.iter().find(|a| a.owner == owner && a.kind == "album" && a.key == key && a.output_id == output_id) {
                return Some(Arc::new(item_eq(s, a)));
            }
        }
    }
    None
}

/// A preset changed: the copies kept in its assignments follow (they're used if it's deleted).
pub fn sync_preset(id: i64, eq: &EqSettings, name: &str) {
    let Some(s) = STORE.get() else { return };
    let rows: Vec<Assignment> = s.rows.read().iter().filter(|a| a.preset_id == Some(id)).cloned().collect();
    if rows.is_empty() {
        return;
    }
    for mut a in rows {
        a.eq = eq.clone();
        a.label = name.to_string();
        let _ = s.settings.set_eq_assignment(&a);
    }
    reload();
}

/// Everything that applies to a track queued by `user`, per speaker (`output id → what`).
pub fn for_track(track_id: i64, user: Option<i64>) -> Result<Vec<(String, ItemEq)>> {
    let s = STORE.get().ok_or_else(|| anyhow!("not ready"))?;
    let t = s.lib.track(track_id)?.ok_or_else(|| anyhow!("no such track"))?;
    let path = t.path.to_string_lossy().into_owned();
    let outputs: Vec<String> = {
        let mut o: Vec<String> = s.rows.read().iter().map(|a| a.output_id.clone()).collect();
        o.sort();
        o.dedup();
        o
    };
    Ok(outputs.into_iter().filter_map(|o| resolve(&path, t.album_id, &o, user).map(|e| (o, (*e).clone()))).collect())
}

fn key_for(s: &Store, kind: &str, id: i64) -> Result<String> {
    match kind {
        "album" => s.lib.album_key(id)?.ok_or_else(|| anyhow!("no such album")),
        "track" => Ok(s.lib.track(id)?.ok_or_else(|| anyhow!("no such track"))?.path.to_string_lossy().into_owned()),
        _ => bail!("EQ goes on an album or a track"),
    }
}

/// The assignments of one album or track (all speakers): the household's and `viewer`'s own.
pub fn list(kind: &str, id: i64, viewer: Option<i64>) -> Result<Vec<Assignment>> {
    let s = STORE.get().ok_or_else(|| anyhow!("not ready"))?;
    let key = key_for(s, kind, id)?;
    let rows = s.rows.read();
    Ok(rows
        .iter()
        .filter(|a| a.kind == kind && a.key == key && (a.owner.is_none() || a.owner == viewer))
        .map(|a| {
            let mut a = a.clone();
            if let Some(p) = a.preset_id.and_then(|pid| s.settings.eq_preset(pid)) {
                a.label = p.name;
                a.eq = p.eq;
            }
            a
        })
        .collect())
}

/// Which tracks of these have their own EQ (any speaker; the household's or `viewer`'s).
pub fn tracks_with_eq(track_paths: &[(i64, String)], viewer: Option<i64>) -> Vec<i64> {
    let Some(s) = STORE.get() else { return Vec::new() };
    let rows = s.rows.read();
    track_paths.iter().filter(|(_, p)| rows.iter().any(|a| a.kind == "track" && &a.key == p && (a.owner.is_none() || a.owner == viewer))).map(|(id, _)| *id).collect()
}

/// What a client sends to set an assignment.
#[derive(Debug, Deserialize)]
pub struct SetBody {
    pub album_id: Option<i64>,
    pub track_id: Option<i64>,
    pub output_id: String,
    pub preset_id: Option<i64>,
    /// An own curve (or a built-in preset's), with `label` naming it.
    pub eq: Option<EqSettings>,
    pub label: Option<String>,
    #[serde(default)]
    pub mode: Option<String>,
}

fn target(b_album: Option<i64>, b_track: Option<i64>) -> Result<(&'static str, i64)> {
    match (b_album, b_track) {
        (Some(a), None) => Ok(("album", a)),
        (None, Some(t)) => Ok(("track", t)),
        _ => bail!("name either an album or a track"),
    }
}

/// Sets an assignment: the household's (`owner` None) or a person's own.
pub fn set(b: SetBody, owner: Option<i64>) -> Result<Assignment> {
    let s = STORE.get().ok_or_else(|| anyhow!("not ready"))?;
    let (kind, id) = target(b.album_id, b.track_id)?;
    let key = key_for(s, kind, id)?;
    if b.output_id.is_empty() || b.output_id.len() > 200 {
        bail!("which speaker?");
    }
    let mode = match b.mode.as_deref().unwrap_or("add") {
        m @ ("add" | "replace") => m.to_string(),
        _ => bail!("mode: add or replace"),
    };
    let (preset_id, mut eq, label) = match (b.preset_id, b.eq) {
        (Some(pid), _) => {
            let p = s.settings.eq_preset(pid).ok_or_else(|| anyhow!("no such preset"))?;
            (Some(pid), p.eq, p.name)
        }
        (None, Some(eq)) => {
            let label = b.label.map(|l| l.trim().chars().take(60).collect::<String>()).filter(|l| !l.is_empty()).unwrap_or_else(|| "Own curve".into());
            (None, eq, label)
        }
        (None, None) => bail!("choose a preset or a curve"),
    };
    eq.validate()?;
    eq.enabled = true;
    let a = Assignment { kind: kind.into(), key, output_id: b.output_id, preset_id, label, eq, mode, updated_at: chrono::Utc::now().timestamp_millis(), owner };
    s.settings.set_eq_assignment(&a)?;
    reload();
    Ok(a)
}

pub fn remove(album_id: Option<i64>, track_id: Option<i64>, output_id: &str, owner: Option<i64>) -> Result<bool> {
    let s = STORE.get().ok_or_else(|| anyhow!("not ready"))?;
    let (kind, id) = target(album_id, track_id)?;
    let key = key_for(s, kind, id)?;
    let n = s.settings.delete_eq_assignment(kind, &key, output_id, owner)?;
    reload();
    Ok(n)
}
