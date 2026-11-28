//! Spotify: Hearth as a Spotify Connect target (`plan/spotify-connect.md`).
//!
//! - [`account`]: your Spotify developer app's client ID and the account login (PKCE), with
//!   the tokens.
//! - [`web`]: the HTTP routes for Settings → Streaming → Spotify and the login.
//!
//! Catalog search and browsing (`crate::services::spotify`) read with this account's token.

pub mod account;
pub mod web;

use std::sync::Arc;

use crate::settings::Settings;

/// Everything Spotify, shared by the routes.
pub struct Spotify {
    pub account: Arc<account::Account>,
}

impl Spotify {
    pub fn new(settings: Arc<Settings>) -> Arc<Self> {
        Arc::new(Self { account: account::Account::new(settings) })
    }
}
