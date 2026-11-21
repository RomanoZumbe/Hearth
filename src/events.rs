use serde::Serialize;

use crate::zone::ZoneSnapshot;

/// Events pushed to WebSocket clients.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Event {
    ZoneChanged { zone: ZoneSnapshot },
    ZoneRemoved { zone_id: String },
    Position { zone_id: String, position_ms: u64 },
    OutputsChanged,
    ScanStarted,
    ScanProgress { scanned: u64 },
    ScanFinished { added: u64, updated: u64, removed: u64, total: u64 },
    /// New artwork available: `kind` is "album" or "artist".
    ArtUpdated { kind: String, id: i64 },
    /// Tags changed in the background (genres looked up online).
    TagsChanged,
    /// A track's audio analysis (waveform, loudness) is available.
    AnalysisUpdated { track_id: i64 },
}

pub type EventTx = tokio::sync::broadcast::Sender<Event>;
