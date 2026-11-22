//! Hearth: local-first music server. Code shared with `hearth-bridge` lives in `hearth-core`;
//! its modules are re-exported here so `crate::proto`, `crate::clock`, … keep working.

pub use hearth_core::{clock, devices, dsp, flac, input, proto};

pub mod alarms;
pub mod analysis;
pub mod analyzer;
pub mod api;
pub mod auth;
pub mod bridge;
pub mod calibrate;
pub mod capture;
pub mod cast;
pub mod audio;
pub mod config;
pub mod genres;
pub mod endpoint;
pub mod eq;
pub mod events;
pub mod info;
pub mod inputs;
pub mod library;
pub mod metadata;
pub mod mpd;
pub mod output;
pub mod replaygain;
pub mod services;
pub mod settings;
pub mod signalpath;
pub mod stream;
pub mod appearance;
pub mod themefile;
pub mod themes;
pub mod waves;
pub mod upnp;
pub mod watch;
pub mod zone;
pub mod tls;
