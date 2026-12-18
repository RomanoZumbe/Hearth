//! What each role may do (multi-user plan, phase 2).
//!
//! - **Abilities** are named actions ("replace what's playing", "edit metadata"). Admins have
//!   all of them; what users and listeners have is a matrix admins can adjust (Settings →
//!   Users → Permissions), kept in the settings table (`permissions`).
//! - **Who counts as what:** guests are listeners; devices (bridges, kiosk screens, endpoints,
//!   the app's speaker) act as users, never as admins; before there are users everyone may do
//!   everything, as before.
//! - **Routes:** every write route (`POST`, `PUT`, `PATCH`, `DELETE`) needs an ability, checked
//!   in one place (`crate::auth::guard`). A write route missing from the table needs admin, so
//!   a new route is never open by mistake. Reading is open to everyone let in, except what
//!   only admins may see (people, devices, access). Some routes depend on what they do
//!   (replace or add, pause or skip): their handlers check with [`require`].

use std::collections::BTreeSet;
use std::sync::OnceLock;

use parking_lot::RwLock;
use serde::{Deserialize, Serialize};

use crate::auth::Who;
use crate::settings::Settings;
use crate::users::Role;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Cap {
    /// Start playing in a zone that isn't playing anything.
    Play,
    /// Replace what a zone plays (play something else now, clear the queue).
    Replace,
    /// Add to a zone's queue (at the end or next).
    Add,
    /// Reorder and remove queue items.
    Reorder,
    /// Pause, resume, stop.
    Pause,
    /// Skip, seek, jump, shuffle, repeat, volume, sleep timer.
    Control,
    /// Group and ungroup zones, move playback to another zone.
    Zones,
    /// Make and edit playlists, save the queue as one.
    Playlists,
    /// Mark favourites.
    Favorites,
    /// Add streaming albums, artists and radio stations to the library; records on inputs.
    Library,
    /// Alarms.
    Alarms,
    /// Appearance profiles, themes and wave designs.
    Appearance,
    /// Metadata, covers, tags, artist pictures, writing to files.
    Metadata,
    /// Delete from the history; history and play settings.
    History,
    /// Record live inputs (the record button).
    Record,
    /// Review recordings and rips, import them into the music folder or discard them.
    Import,
    /// Settings, EQ, speakers, devices, bridges, inputs, services, rescans.
    Settings,
    /// Your own EQ for an album or a track on a speaker (multi-user phase 9).
    OwnEq,
    /// People, device tokens and access (always admins only; not in the matrix).
    Users,
}

/// The abilities in the matrix, in the order Settings shows them, with their names and the
/// words for "your role may not …".
pub const CAPS: [(Cap, &str, &str); 18] = [
    (Cap::Play, "Play in a zone that's idle", "start playing here"),
    (Cap::Replace, "Replace what's playing", "replace what's playing; add it to the queue instead"),
    (Cap::Add, "Add to the queue", "add to the queue"),
    (Cap::Reorder, "Reorder and remove queue items", "reorder or remove queue items"),
    (Cap::Pause, "Pause and resume", "pause or resume"),
    (Cap::Control, "Skip, seek, volume, sleep timer", "skip, seek or change the volume"),
    (Cap::Zones, "Group zones, move playback", "group zones or move playback"),
    (Cap::Playlists, "Make and edit playlists", "make or edit playlists"),
    (Cap::Favorites, "Favourites", "change favourites"),
    (Cap::Library, "Add streaming music and stations to the library", "add to the library"),
    (Cap::Alarms, "Alarms", "change alarms"),
    (Cap::Appearance, "Appearance profiles, themes, wave designs", "change the appearance profiles"),
    (Cap::Metadata, "Edit metadata, covers, tags, pictures", "edit metadata, covers or tags"),
    (Cap::History, "Delete from the history, history settings", "change the history"),
    (Cap::Record, "Record live inputs", "record"),
    (Cap::Import, "Review and import recordings and rips", "review, import or discard recordings and rips"),
    (Cap::Settings, "Settings, EQ, speakers, devices, rescans", "change settings"),
    (Cap::OwnEq, "Own EQ for albums and tracks", "set your own EQ for albums and tracks"),
];

/// What users and listeners may do (admins: everything).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Matrix {
    pub user: BTreeSet<Cap>,
    pub listener: BTreeSet<Cap>,
    /// The abilities there were when it was saved: ones added since get their defaults.
    #[serde(default)]
    pub known: BTreeSet<Cap>,
}

fn all_caps() -> BTreeSet<Cap> {
    CAPS.iter().map(|c| c.0).collect()
}

/// A matrix saved before some abilities existed: those get their defaults (a matrix without
/// `known` is from before "record" and "import").
fn upgrade(mut m: Matrix) -> Matrix {
    if m.known.is_empty() {
        m.known = all_caps();
        m.known.remove(&Cap::Record);
        m.known.remove(&Cap::Import);
    }
    let d = Matrix::default();
    for c in all_caps().difference(&m.known.clone()) {
        if d.user.contains(c) {
            m.user.insert(*c);
        }
        if d.listener.contains(c) {
            m.listener.insert(*c);
        }
    }
    m.known = all_caps();
    m
}

impl Default for Matrix {
    fn default() -> Self {
        use Cap::*;
        Matrix {
            user: [Play, Add, Reorder, Pause, Control, Zones, Playlists, Favorites, Library, Alarms, Appearance, Record, OwnEq].into_iter().collect(),
            listener: [Play, Add, Pause, Favorites].into_iter().collect(),
            known: all_caps(),
        }
    }
}

fn store() -> &'static RwLock<Option<Matrix>> {
    static M: OnceLock<RwLock<Option<Matrix>>> = OnceLock::new();
    M.get_or_init(|| RwLock::new(None))
}

pub fn matrix(settings: &Settings) -> Matrix {
    if let Some(m) = store().read().clone() {
        return m;
    }
    let m: Matrix = settings.kv("permissions").and_then(|j| serde_json::from_str(&j).ok()).map(upgrade).unwrap_or_default();
    *store().write() = Some(m.clone());
    m
}

pub fn set_matrix(settings: &Settings, mut m: Matrix) -> anyhow::Result<Matrix> {
    m.user.remove(&Cap::Users);
    m.listener.remove(&Cap::Users);
    m.known = all_caps();
    settings.set_kv("permissions", &serde_json::to_string(&m)?)?;
    *store().write() = Some(m.clone());
    Ok(m)
}

/// Whether `who` may do `cap`.
pub fn allowed(settings: &Settings, who: &Who, cap: Cap) -> bool {
    let role = match who {
        Who::Open | Who::Key => return true,
        Who::Nobody => return false,
        Who::User { user, .. } => user.role,
        Who::Guest => Role::Listener,
        Who::Device { .. } => Role::User,
    };
    if role == Role::Admin {
        return true;
    }
    if cap == Cap::Users {
        return false;
    }
    let m = matrix(settings);
    match role {
        Role::User => m.user.contains(&cap),
        _ => m.listener.contains(&cap),
    }
}

/// Everything `who` may do (for the web app, which hides or disables the rest).
pub fn abilities(settings: &Settings, who: &Who) -> Vec<Cap> {
    CAPS.iter().map(|c| c.0).chain([Cap::Users]).filter(|c| allowed(settings, who, *c)).collect()
}

/// "Your role may not …" for a refusal.
pub fn refusal(cap: Cap) -> String {
    let what = CAPS.iter().find(|c| c.0 == cap).map(|c| c.2).unwrap_or("manage people and devices");
    format!("your role may not {what}")
}

/// The ability a handler needs: `Err(403 response)` if `who` lacks it.
pub fn require(settings: &Settings, who: &Who, cap: Cap) -> Result<(), crate::api::ApiError> {
    if allowed(settings, who, cap) { Ok(()) } else { Err(crate::api::ApiError(axum::http::StatusCode::FORBIDDEN, refusal(cap))) }
}

/// What a route needs, by its method and matched path. `None`: open to everyone let in (most
/// reads), or checked by its handler (`Dynamic`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Need {
    Open,
    Cap(Cap),
    /// The handler decides (replace or add, pause or skip, people and devices).
    Dynamic,
}

pub fn route_need(method: &axum::http::Method, path: &str) -> Need {
    use Cap::*;
    use Need::{Dynamic, Open};
    let read = method == axum::http::Method::GET || method == axum::http::Method::HEAD;
    // the login page, your own account, people and devices: their handlers check
    if matches!(path, "/api/login" | "/api/login/sso" | "/api/logout" | "/api/setup" | "/api/status")
        // your own account: /api/me and below (not /api/media, which needs the library ability)
        || path == "/api/me"
        || path.starts_with("/api/me/")
        || path.starts_with("/api/users")
        || path.starts_with("/api/devices")
        || path == "/api/settings/access"
        || path == "/api/permissions"
        || path == "/api/zone-limits"
        || path == "/api/people"
        || path == "/api/activity"
        || path == "/api/eq/assignments"
        || path.starts_with("/api/changelog")
        || path.starts_with("/api/plugins/{id}/storage")
        || path.starts_with("/api/plugins/{id}/r")
        // plugins' rows on "For you": the plugin's route rules, then playing as the caller
        || path.starts_with("/api/foryou/plugins")
        || path.starts_with("/api/serial")
        || path.starts_with("/api/links")
        || path.starts_with("/api/linked")
        // Home Assistant's address and token: reading them too needs the Settings ability
        || path.starts_with("/api/homeassistant")
        // first-run setup, music folders and the folder browser: admins (the handlers check)
        || path.starts_with("/api/setup/")
        || path == "/api/library/folders"
        || path == "/api/library/browse"
        // the update notice: admins (the handlers check)
        || path.starts_with("/api/updates")
        // Spotify's Check access (it tries saving and following): admins (the handler checks)
        || path == "/api/spotify/check"
        // what the phone keeps offline: people (the handler checks)
        || path == "/api/offline/resolve"
    {
        return Dynamic;
    }
    // suggestions (AI plan): filing them is open to anyone logged in, reading and deciding
    // needs the metadata ability (the handlers check)
    if path.starts_with("/api/suggestions") {
        return Dynamic;
    }
    // the review inbox: reading too (recordings may be private)
    if path.starts_with("/api/drafts") {
        return Need::Cap(Import);
    }
    if path == "/api/inputs/{id}/record" && !read {
        return Need::Cap(Record);
    }
    // ripping: starting, cancelling, ejecting (the settings are for admins, below)
    if path.starts_with("/api/rips/") && !read {
        return Need::Cap(Import);
    }
    if read {
        return Open;
    }
    let p = path;
    let cap = match p {
        // playback: handlers decide between playing, replacing and adding, or pausing and skipping
        "/api/zones/{id}/queue"
        | "/api/zones/{id}/radio"
        | "/api/zones/{id}/input"
        | "/api/zones/{id}/play_service"
        | "/api/zones/{id}/control"
        | "/api/zones/{id}/url"
        | "/api/zones/{id}/restore" => return Dynamic,
        // saving a zone's state for later changes nothing
        "/api/zones/{id}/snapshot" => Pause,
        // by item id: whoever queued it, or those who may reorder (the handler checks)
        "/api/zones/{id}/queue/item/{uid}" | "/api/zones/{id}/queue/move_item" => return Dynamic,
        // shared listening: anyone logged in joins and leaves (the handlers check)
        "/api/zones/{id}/listen" => return Dynamic,
        // party mode: settings for those who may replace; requests, votes, approvals (the handlers check)
        _ if p.starts_with("/api/zones/{id}/party") => return Dynamic,
        "/api/zones/{id}/queue/{index}" | "/api/zones/{id}/queue/move" => Reorder,
        "/api/zones/{id}/sleep" | "/api/outputs/{id}/volume" | "/api/zones/{id}/announce" => Control,
        "/api/zones/{id}/group" | "/api/zones/{id}/ungroup" | "/api/zones/{id}/split" | "/api/zones/{id}/transfer" => Zones,
        // playlists: owners, visibility and collaboration decide (the handlers check)
        _ if p.starts_with("/api/playlists") => return Dynamic,
        _ if p.starts_with("/api/favorites") => Favorites,
        _ if p.starts_with("/api/library/linked") || p.starts_with("/api/radio/stations") => Library,
        "/api/media" | "/api/media/{id}" | "/api/inputs/{id}/media" | "/api/inputs/{id}/medium" => Library,
        _ if p.starts_with("/api/alarms") => Alarms,
        _ if p.starts_with("/api/appearance") || p.starts_with("/api/themes") || p.starts_with("/api/waves") => Appearance,
        _ if p.starts_with("/api/tags") => Metadata,
        "/api/artists/{id}/image" | "/api/albums/{id}/cover" | "/api/albums/{id}/cover/pick" | "/api/albums/{id}/meta" => Metadata,
        _ if p.starts_with("/api/tracks/") => Metadata,
        _ if p.starts_with("/api/plays") || p.starts_with("/api/history") => History,
        // everything else that writes: settings (admins by default)
        _ => Settings,
    };
    Need::Cap(cap)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::Method;

    #[test]
    fn older_matrices_get_new_abilities_by_their_defaults() {
        // saved before "record" and "import": users get record (default), not import
        let old: Matrix = serde_json::from_str(r#"{"user": ["play", "add"], "listener": ["play"]}"#).unwrap();
        let m = upgrade(old);
        assert!(m.user.contains(&Cap::Record) && !m.user.contains(&Cap::Import) && !m.listener.contains(&Cap::Record));
        // saved knowing record, which an admin took away: stays away
        let mut set = Matrix::default();
        set.user.remove(&Cap::Record);
        let again = upgrade(serde_json::from_str(&serde_json::to_string(&set).unwrap()).unwrap());
        assert!(!again.user.contains(&Cap::Record));
    }

    #[test]
    fn routes_and_roles() {
        assert_eq!(route_need(&Method::GET, "/api/albums"), Need::Open);
        assert_eq!(route_need(&Method::DELETE, "/api/zones/{id}/queue/{index}"), Need::Cap(Cap::Reorder));
        assert_eq!(route_need(&Method::POST, "/api/zones/{id}/queue"), Need::Dynamic);
        assert_eq!(route_need(&Method::PUT, "/api/albums/{id}/cover"), Need::Cap(Cap::Metadata));
        assert_eq!(route_need(&Method::POST, "/api/library/scan"), Need::Cap(Cap::Settings));
        assert_eq!(route_need(&Method::POST, "/api/something/new"), Need::Cap(Cap::Settings), "unknown writes need admin");
        assert_eq!(route_need(&Method::GET, "/api/users"), Need::Dynamic);
        // /api/media isn't one's own account (/api/me…): a listener may not add media
        assert_eq!(route_need(&Method::POST, "/api/media"), Need::Cap(Cap::Library));
        assert_eq!(route_need(&Method::DELETE, "/api/media/{id}"), Need::Cap(Cap::Library));
        assert_eq!(route_need(&Method::PATCH, "/api/me"), Need::Dynamic);
        assert_eq!(route_need(&Method::DELETE, "/api/me/sessions/{id}"), Need::Dynamic);
        let s = Settings::in_memory();
        *store().write() = None;
        let guest = Who::Guest;
        assert!(allowed(&s, &guest, Cap::Pause) && allowed(&s, &guest, Cap::Add) && !allowed(&s, &guest, Cap::Control) && !allowed(&s, &guest, Cap::Replace));
        assert!(allowed(&s, &Who::Open, Cap::Users));
        let dev = Who::Device { id: None, label: "x".into() };
        assert!(allowed(&s, &dev, Cap::Control) && !allowed(&s, &dev, Cap::Settings) && !allowed(&s, &dev, Cap::Users));
        let mut m = Matrix::default();
        m.listener.insert(Cap::Control);
        m.listener.insert(Cap::Users);
        let m = set_matrix(&s, m).unwrap();
        assert!(!m.listener.contains(&Cap::Users), "people stay with admins");
        assert!(allowed(&s, &guest, Cap::Control));
        *store().write() = None;
    }
}
