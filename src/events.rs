use serde::Serialize;

use crate::zone::ZoneSnapshot;

/// Events pushed to WebSocket clients.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Event {
    ZoneChanged {
        zone: ZoneSnapshot,
    },
    /// The activity feed has a new entry (clients ask for what they may see).
    ActivityChanged,
    /// Someone's name, colour or picture changed (avatars reload).
    PeopleChanged,
    ZoneRemoved {
        zone_id: String,
    },
    Position {
        zone_id: String,
        position_ms: u64,
    },
    OutputsChanged,
    /// Live inputs were added, removed, switched on or off, or started/stopped recording.
    InputsChanged,
    /// A bridge connected, disconnected, or its devices or settings changed.
    BridgesChanged,
    ScanStarted,
    ScanProgress {
        scanned: u64,
    },
    ScanFinished {
        added: u64,
        updated: u64,
        removed: u64,
        total: u64,
    },
    /// New artwork available: `kind` is "album" or "artist".
    ArtUpdated {
        kind: String,
        id: i64,
    },
    /// An album's cover was changed or restored: clients reload it with the new version.
    CoverChanged {
        album_id: i64,
        v: i64,
    },
    /// The user's EQ presets changed.
    EqPresetsChanged,
    /// An album's or track's EQ on a speaker was set or removed.
    EqAssignmentsChanged,
    /// A play started or ended (the listening history).
    PlaysChanged,
    /// The listening history of an input got an entry, an end or a cover.
    HistoryChanged {
        input_id: String,
    },
    /// Track metadata was edited: these albums changed (before and after; an album may have
    /// been regrouped under a new id).
    MetaChanged {
        albums: Vec<i64>,
        moved: Vec<(i64, i64)>,
    },
    /// Tags changed in the background (genres looked up online).
    TagsChanged,
    /// A playlist was created, changed or deleted (open pages reload it).
    PlaylistChanged {
        id: i64,
    },
    /// A track's audio analysis (waveform, loudness) is available.
    AnalysisUpdated {
        track_id: i64,
    },
    /// An appearance profile was created or changed (devices on it apply it).
    AppearanceChanged {
        profile: crate::appearance::Profile,
    },
    /// A theme was added, changed or removed in the app (theme lists reload).
    ThemesChanged,
    /// A wave theme was added, changed or removed (wave theme lists reload).
    WavesChanged,
    /// An appearance profile was removed (devices on it fall back to "default").
    AppearanceRemoved {
        id: String,
    },
    /// A draft in the review inbox was added, changed, imported or discarded (`count`: how many
    /// are waiting).
    DraftsChanged {
        count: i64,
    },
    /// A CD drive's state changed (disc in or out, a rip's progress): clients read `/api/rips`.
    RipsChanged,
    /// A suggestion was filed, accepted or rejected (Review → Suggestions; `count`: how many wait).
    SuggestionsChanged {
        count: i64,
    },
    /// A USB serial device on a bridge came or went, was opened or closed, or a flash moved on:
    /// Settings → Plugins reads `/api/serial`.
    SerialChanged,
    /// The Spotify account or a Spotify device changed (started, ready, stopped, failed):
    /// clients read `/api/spotify`.
    SpotifyChanged,
    /// The mirror of the Spotify account's library changed or is syncing: the library pages
    /// read `/api/spotify/saved` again.
    SpotifyLibraryChanged,
    /// A plugin was installed, removed, switched on or off, or its settings changed: web apps
    /// load `/api/plugins/active` again.
    PluginsChanged,
    /// An app asked to be linked, or a link was approved, denied or removed (admins reload
    /// Settings → Users and roles → Linked apps).
    LinksChanged,
    /// Home Assistant's connection or players changed (Settings → Home Assistant reloads).
    HomeAssistantChanged,
    /// A play started in the listening history (what, where, whose): for plugins such as
    /// scrobblers. `play` as in `crate::plays::play_info`.
    PlayStarted {
        play: serde_json::Value,
    },
    /// A play ended: as `PlayStarted`, plus `ended`, `heard_ms` and `counted` (the Last.fm rule).
    PlayEnded {
        play: serde_json::Value,
    },
    /// A plugin backend's notification: shown as a toast to `user` (a user id), or to everyone
    /// when None.
    PluginNotice {
        plugin: String,
        title: String,
        body: String,
        user: Option<i64>,
    },
    /// A plugin backend's message to its own web part (`hearth.messages.on` in the browsers that
    /// run the plugin): free JSON from `hearth_message`, at most 16 KB. Every client gets it;
    /// the web app hands it only to that plugin.
    PluginMessage {
        plugin: String,
        data: serde_json::Value,
    },
}

pub type EventTx = tokio::sync::broadcast::Sender<Event>;
