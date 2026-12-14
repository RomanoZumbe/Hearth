//! Spotify: Hearth as a Spotify Connect target (`plan/spotify-connect.md`).
//!
//! - [`account`]: your Spotify developer app's client ID and the account login (PKCE), with
//!   the tokens.
//! - [`devices`]: one Spotify Connect device per chosen speaker, each a hidden browser running
//!   Spotify's Web Playback SDK, its sound captured into a protected live input.
//! - [`playback`]: what a device plays, its zone following it, controls and volume.
//! - [`library`]: the account's saved albums, followed artists and playlists, mirrored for the
//!   library pages.
//! - [`queue`]: Spotify tracks in Hearth's queue, played through a device for a zone.
//! - [`webapi`]: Spotify's Web API for starting playback from Hearth, the library, shuffle
//!   and repeat.
//! - [`web`]: the HTTP routes for Settings → Streaming and radio → Spotify, the login and the player
//!   pages' WebSocket.
//!
//! Catalog search and browsing (`crate::services::spotify`) read with this account's token.

pub mod account;
pub mod devices;
pub mod library;
pub mod playback;
pub mod queue;
pub mod web;
pub mod webapi;

use std::sync::Arc;

use crate::settings::Settings;

/// Everything Spotify, shared by the routes.
pub struct Spotify {
    pub account: Arc<account::Account>,
    pub devices: Arc<devices::Devices>,
}

impl Spotify {
    pub fn new(settings: Arc<Settings>, launch: devices::Launch) -> Arc<Self> {
        let account = account::Account::new(settings.clone());
        let devices = devices::Devices::new(settings, account.clone(), launch);
        Arc::new(Self { account, devices })
    }

    /// Start the chosen devices (when the account is connected). Needs the tokio runtime.
    pub fn start(&self) {
        self.devices.reconcile();
    }
}
