//! The server's version: the same one SemVer as the bridge (release plan, phase 1), stamped at
//! build time ([`hearth_core::version`]): `0.9.0` for release builds, `0.9.0-dev+<build>`
//! otherwise. Shown in `/api/status`, Settings → About and updates, the start-up log and `hearth --version`.
//!
//! Kept separate (see `docs/releases.md`): the bridge protocol version
//! ([`hearth_core::proto::VERSION`]), the plugin API version ([`crate::plugins::API_VERSION`])
//! and the database schema (its migrations).

pub use hearth_core::version::{BASE, Version, full, is_release, offer_update};
