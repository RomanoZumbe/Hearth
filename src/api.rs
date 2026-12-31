//! REST + WebSocket API consumed by the web client.

use std::collections::BTreeMap;
use std::sync::Arc;

use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path, Query, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::broadcast::error::RecvError;

use crate::events::{Event, EventTx};
use crate::library::Library;
use crate::zone::{Cmd, QueueItem, Repeat, ZoneManager};

#[derive(Clone)]
pub struct AppState {
    pub lib: Arc<Library>,
    pub themes_dir: std::path::PathBuf,
    pub services: Arc<crate::services::Services>,
    /// The Spotify account and Hearth's Spotify Connect devices.
    pub spotify: Arc<crate::spotify::Spotify>,
    pub hub: Arc<crate::stream::StreamHub>,
    pub upnp: Option<Arc<crate::upnp::Handle>>,
    pub zones: Arc<ZoneManager>,
    pub events: EventTx,
    pub scanning: Arc<std::sync::atomic::AtomicBool>,
    pub online_info: bool,
    pub artist_news: bool,
    /// Optional access key (see `crate::auth`).
    pub access_key: Option<Arc<str>>,
    /// Where the Android APK lives (see `Config::app_dir`).
    pub app_dir: std::path::PathBuf,
    /// Where phones get their own WireGuard access (see `Config::away_service`).
    pub away_service: Option<String>,
    /// Server name (Welcome message to endpoints).
    pub server_name: String,
    /// Port of the plain HTTP listener (the Android app needs it behind a reverse proxy's name).
    pub http_port: u16,
    /// Port of the HTTPS listener, when it runs (the web app offers a link to it).
    pub https_port: Option<u16>,
    /// Plugins (`plugins_dir`); None when they couldn't be opened.
    pub plugins: Option<Arc<crate::plugins::Plugins>>,
}

/// Start a background library scan. Returns false if one is already running.
pub fn start_scan(s: &AppState) -> bool {
    use std::sync::atomic::Ordering;
    if s.scanning.swap(true, Ordering::SeqCst) {
        return false;
    }
    let s = s.clone();
    tokio::task::spawn_blocking(move || {
        let _ = s.events.send(Event::ScanStarted);
        let ev = s.events.clone();
        let result = s.lib.scan(|n| {
            let _ = ev.send(Event::ScanProgress { scanned: n });
        });
        match result {
            Ok(st) => {
                tracing::info!("scan finished: added {}, updated {}, removed {}, total {}, unavailable {:?}", st.added, st.updated, st.removed, st.total, st.unavailable);
                s.lib.note_library_born(); // albums of the first scan aren't "new" (For you)
                scan_track_hooks(&s, &st.changed);
                let _ = s.events.send(Event::ScanFinished { added: st.added, updated: st.updated, removed: st.removed, total: st.total });
            }
            Err(e) => {
                tracing::error!("scan failed: {e:#}");
                // the scan is over either way: clients (the web app, Home Assistant) would
                // otherwise show "scanning" until the next scan
                let total = s.lib.stats().map(|st| st.tracks as u64).unwrap_or(0);
                let _ = s.events.send(Event::ScanFinished { added: 0, updated: 0, removed: 0, total });
            }
        }
        s.scanning.store(false, Ordering::SeqCst);
    });
    true
}

/// Tracks a scan added or changed, at most this many go to the plugins' `scan_track` hook.
const SCAN_HOOK_MAX: usize = 20_000;

/// Plugins (phase 5) look at each track a scan added or changed and may tag it. Runs after the
/// scan, outside its transaction; a slow plugin is skipped per track (200 ms each).
fn scan_track_hooks(s: &AppState, changed: &[i64]) {
    let plugins = crate::hooks::plugins_with("scan_track");
    if plugins.is_empty() || changed.is_empty() {
        return;
    }
    let mut tagged = 0usize;
    for &id in changed.iter().take(SCAN_HOOK_MAX) {
        let Ok(Some(t)) = s.lib.track(id) else { continue };
        let input = json!({ "track": t, "path": t.path.to_string_lossy() });
        for p in &plugins {
            let Some(answer) = crate::hooks::call(p, "scan_track", &input) else { continue };
            for name in answer["tags"].as_array().into_iter().flatten().filter_map(|v| v.as_str()).take(20) {
                let r = crate::library::tags::TagRef { id: None, name: Some(name.chars().take(100).collect()), category_id: None };
                match s.lib.tag_item("track", id, &r) {
                    Ok(_) => tagged += 1,
                    Err(e) => tracing::info!("plugin {p}: tag \"{name}\" for track {id}: {e:#}"),
                }
            }
        }
    }
    if tagged > 0 {
        let _ = s.events.send(Event::TagsChanged);
    }
}

pub struct ApiError(pub(crate) StatusCode, pub(crate) String);

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.0, Json(json!({ "error": self.1 }))).into_response()
    }
}

impl From<anyhow::Error> for ApiError {
    fn from(e: anyhow::Error) -> Self {
        let msg = format!("{e:#}");
        let code = if msg.starts_with("no such") { StatusCode::NOT_FOUND } else { StatusCode::BAD_REQUEST };
        ApiError(code, msg)
    }
}

pub(crate) type ApiResult<T> = Result<Json<T>, ApiError>;

pub(crate) fn not_found(what: &str) -> ApiError {
    ApiError(StatusCode::NOT_FOUND, format!("no such {what}"))
}

pub fn router(state: AppState) -> Router {
    let r = Router::new()
        .route("/api/status", get(status))
        .route("/api/library/stats", get(lib_stats))
        .route("/api/library/scan", post(lib_scan))
        .route("/api/artists", get(artists))
        .route("/api/artists/{id}/image", get(artist_image).put(artist_image_put).delete(artist_image_reject).layer(axum::extract::DefaultBodyLimit::max(5 << 20)))
        .route("/api/themes", get(themes).post(theme_save))
        .route("/api/themes/import", post(theme_import))
        .route("/api/themes/{id}", axum::routing::delete(theme_delete))
        .route("/api/themes/{id}/export", get(theme_export))
        .route("/api/themes/{id}/wallpaper", axum::routing::put(theme_wallpaper).layer(axum::extract::DefaultBodyLimit::max(9 << 20)))
        .route("/api/themes/{id}/{asset}", get(theme_asset))
        .route("/api/waves", get(waves).post(wave_save))
        .route("/api/waves/import", post(wave_import))
        .route("/api/waves/{id}", axum::routing::delete(wave_delete))
        .route("/api/waves/{id}/export", get(wave_export))
        .route("/api/waves/{id}/{asset}", get(wave_asset))
        .route("/api/appearance/profiles", get(profiles).post(profile_create))
        .route("/api/appearance/profiles/{id}", get(profile_get).put(profile_update).delete(profile_delete))
        .route("/api/albums", get(albums))
        .route("/api/albums/{id}", get(album))
        .route("/api/albums/{id}/art", get(album_art).delete(album_art_reject))
        .route("/api/albums/{id}/cover", axum::routing::put(album_cover_put).delete(album_cover_restore).layer(axum::extract::DefaultBodyLimit::max(11 << 20)))
        .route("/api/albums/{id}/cover/search", get(album_cover_search))
        .route("/api/albums/{id}/cover/pick", post(album_cover_pick))
        .route("/api/covers/versions", get(cover_versions))
        .route("/api/inputs/{id}/art", get(input_art))
        .route("/api/recognition", get(recognition_get).put(recognition_put))
        .route("/api/inputs/{id}/recognition", axum::routing::put(input_recognition_put))
        .route("/api/history", get(history_list).delete(history_clear))
        .route("/api/plays", get(plays_list).delete(plays_delete_range))
        .route("/api/media", get(media_list).post(media_add))
        .route("/api/media/{id}", axum::routing::delete(media_remove))
        .route("/api/inputs/{id}/media", axum::routing::put(input_media_put))
        .route("/api/inputs/{id}/medium", axum::routing::put(input_medium_put))
        .route("/api/plays/settings", get(plays_settings).put(plays_settings_put))
        .route("/api/reports/{kind}", get(report))
        .route("/api/plays/{id}", get(play_get).delete(play_delete))
        .route("/api/plays/{id}/art", get(play_art))
        .route("/api/history/settings", get(history_settings).put(history_settings_put))
        .route("/api/history/{id}", get(history_get).delete(history_delete))
        .route("/api/history/{id}/art", get(history_art))
        .route("/api/covers/sources", get(cover_sources))
        .route("/api/covers/search/{token}/{n}/thumb", get(cover_thumb))
        .route("/api/settings/discogs", axum::routing::put(discogs_token_put))
        .route("/api/tracks/{id}", get(track))
        .route("/api/tracks/{id}/details", get(track_details))
        .route("/api/tracks/{id}/meta", get(track_meta_get).patch(track_meta_patch))
        .route("/api/tracks/meta", axum::routing::patch(tracks_meta_patch))
        .route("/api/tracks/meta/list", post(tracks_meta_list))
        .route("/api/tracks/write/plan", post(tracks_write_plan))
        .route("/api/tracks/write", post(tracks_write))
        .route("/api/musicbrainz/releases", get(mb_releases))
        .route("/api/musicbrainz/releases/{id}", get(mb_release))
        .route("/api/albums/{id}/meta", axum::routing::patch(album_meta_patch))
        .route("/api/tracks/{id}/waveform", get(track_waveform))
        .route("/api/albums/{id}/details", get(album_details))
        .route("/api/albums/{id}/info", get(album_info))
        .route("/api/artists/{id}", get(artist_get))
        .route("/api/artists/{id}/info", get(artist_info))
        .route("/api/artists/{id}/news", get(artist_news))
        .route("/api/search", get(search))
        .route("/api/query", get(query))
        .route("/api/outputs", get(outputs))
        .route("/api/outputs/{id}/volume", post(output_volume))
        .route("/api/outputs/{id}/enabled", post(output_enabled))
        .route("/api/outputs/{id}/range", post(output_range))
        .route("/api/outputs/{id}/name", axum::routing::put(output_rename))
        .route("/api/outputs/{id}/eq", get(output_eq_get).put(output_eq_put).delete(output_eq_delete))
        .route("/api/outputs/{id}/buffer", get(output_buffer_get).put(output_buffer_put))
        .route("/api/outputs/{id}/correction", get(output_correction_get).put(output_correction_put).delete(output_correction_delete))
        .route("/api/outputs/{id}/test-tone", post(output_test_tone).delete(output_test_tone_stop))
        .route("/api/outputs/{id}/correction/fir", axum::routing::put(output_fir_put).delete(output_fir_delete).layer(axum::extract::DefaultBodyLimit::max(16 << 20)))
        .route("/api/eq/presets", get(eq_presets).post(eq_preset_create))
        .route("/api/eq/assignments", get(eq_assignments).put(eq_assignment_set).delete(eq_assignment_delete))
        .route("/api/eq/assignments/track/{id}", get(eq_for_track))
        .route("/api/eq/presets/{id}", get(eq_preset_get).patch(eq_preset_update).delete(eq_preset_delete))
        .route("/api/zones/{id}/spectrum", get(zone_spectrum))
        .route("/api/sonos/household", get(sonos_household))
        .route("/api/sonos/pair", post(sonos_pair))
        .route("/api/sonos/pair/levels", axum::routing::put(sonos_pair_levels))
        .route("/api/sonos/separate", post(sonos_separate))
        .route("/api/spotify", get(crate::spotify::web::status).put(crate::spotify::web::set_client))
        .route("/api/spotify/login", get(crate::spotify::web::login))
        .route("/api/spotify/callback", get(crate::spotify::web::callback))
        .route("/api/spotify/account", axum::routing::delete(crate::spotify::web::disconnect))
        .route("/api/spotify/devices", axum::routing::put(crate::spotify::web::set_devices))
        .route("/api/spotify/devices/{id}/socket", get(crate::spotify::web::socket))
        .route("/api/spotify/options", axum::routing::put(crate::spotify::web::set_options))
        .route("/api/spotify/library", get(crate::spotify::web::library))
        .route("/api/spotify/check", get(crate::spotify::web::check))
        .route("/api/spotify/saved", get(crate::spotify::web::saved))
        .route("/api/spotify/sync", post(crate::spotify::web::sync))
        .route("/api/spotify/playlists/{id}", get(crate::spotify::web::playlist))
        .route("/api/zones/{id}/spotify/play", post(crate::spotify::web::zone_play))
        .route("/api/zones/{id}/spotify/transfer", post(crate::spotify::web::zone_transfer))
        .route("/api/services", get(services_status))
        .route("/api/services/{svc}", post(service_configure).delete(service_remove))
        .route("/api/services/{svc}/search", get(service_search))
        .route("/api/services/{svc}/albums/{id}", get(service_album))
        .route("/api/services/{svc}/artists/{id}", get(service_artist))
        .route("/api/library/linked", get(linked_list))
        .route("/api/library/linked/albums", post(link_album))
        .route("/api/library/linked/albums/{svc}/{id}", axum::routing::delete(unlink_album))
        .route("/api/library/linked/artists", post(link_artist))
        .route("/api/library/linked/artists/{svc}/{id}", axum::routing::delete(unlink_artist))
        .route("/api/radio/search", get(radio_search))
        .route("/api/radio/stations", get(radio_stations).post(radio_save))
        .route("/api/radio/stations/{uuid}", axum::routing::delete(radio_remove))
        .route("/api/zones/{id}/play_service", post(zone_play_service))
        .route("/api/zones/{id}/radio", post(zone_radio))
        .route("/api/zones/{id}/url", post(zone_url))
        .route("/api/zones/{id}/announce", post(zone_announce))
        .route("/api/test/levels/{output}", get(test_levels))
        .route("/api/zones/{id}/announce/settings", get(zone_announce_settings).put(zone_announce_settings_put))
        .route("/api/zones/{id}/snapshot", post(zone_snapshot_save))
        .route("/api/zones/{id}/restore", post(zone_snapshot_restore))
        .route("/api/links", get(crate::links::list).post(crate::links::ask))
        .route("/api/links/{id}", get(crate::links::poll).delete(crate::links::deny))
        .route("/api/links/{id}/approve", post(crate::links::approve))
        .route("/api/linked/{id}", axum::routing::delete(crate::links::unlink))
        // Home Assistant's media players as outputs (Home Assistant plan, phase 5)
        .route("/api/homeassistant", get(crate::homeassistant::api::get).put(crate::homeassistant::api::put))
        .route("/api/homeassistant/test", post(crate::homeassistant::api::test))
        .route("/api/homeassistant/outputs", axum::routing::put(crate::homeassistant::api::outputs))
        .route("/api/inputs", get(inputs))
        .route("/api/bridges", get(bridges))
        .route("/api/bridges/{id}", axum::routing::put(bridge_rename).delete(bridge_forget))
        .route("/api/bridges/{id}/devices/{dev}", axum::routing::put(bridge_device))
        .route("/api/bridges/{id}/display", axum::routing::put(bridge_display))
        .route("/api/bridges/{id}/power", post(bridge_power))
        .route("/api/bridges/{id}/update", post(bridge_update))
        .route("/api/bridges/{id}/controls", axum::routing::put(bridge_controls))
        .route("/api/bridge-builds", get(bridge_builds))
        .route("/api/inputs/{id}/enabled", post(input_enabled))
        .route("/api/inputs/{id}/name", post(input_name))
        .route("/api/zones/{id}/input", post(zone_input))
        .route("/api/zones", get(zones))
        .route("/api/zones/{id}", get(zone))
        .route("/api/zones/{id}/queue", post(zone_queue).delete(zone_clear))
        .route("/api/zones/{id}/queue/{index}", axum::routing::delete(zone_remove))
        .route("/api/zones/{id}/queue/move", post(zone_move))
        .route("/api/zones/{id}/queue/item/{uid}", axum::routing::delete(zone_remove_item))
        .route("/api/zones/{id}/queue/move_item", post(zone_move_item))
        .route("/api/zones/{id}/party", axum::routing::put(crate::party::set))
        .route("/api/zones/{id}/party/requests/{rid}", axum::routing::delete(crate::party::drop_request))
        .route("/api/zones/{id}/party/requests/{rid}/vote", post(crate::party::vote))
        .route("/api/zones/{id}/party/requests/{rid}/approve", post(crate::party::approve))
        .route("/api/zones/{id}/control", post(zone_control))
        .route("/api/zones/{id}/group", post(zone_group))
        .route("/api/zones/{id}/ungroup", post(zone_ungroup))
        .route("/api/zones/{id}/split", post(zone_split))
        .route("/api/zones/{id}/transfer", post(zone_transfer))
        .route("/api/zones/{id}/name", post(zone_rename))
        .route("/api/zones/{id}/icon", post(zone_icon))
        .route("/api/zones/{id}/listen", post(crate::sessions::join).delete(crate::sessions::leave))
        .route("/api/ws", get(ws))
        .route("/api/endpoint", get(browser_endpoint))
        .route("/api/settings/playback", get(playback_get).put(playback_put))
        .route("/api/settings/snapcast", get(snapcast_get).put(snapcast_put))
        .route("/api/zones/{id}/sync", get(zone_sync))
        .route("/api/zones/{id}/sleep", post(zone_sleep))
        .route("/api/outputs/{id}/calibration", post(calibration_start).delete(calibration_forget))
        .route("/api/outputs/{id}/calibration/result", post(calibration_result))
        .route("/api/outputs/{id}/sync-offset", post(sync_offset_set).delete(sync_offset_clear))
        .route("/api/alarms", get(alarms_list).post(alarm_save))
        .route("/api/alarms/{id}", axum::routing::delete(alarm_delete))
        .route("/api/alarms/{id}/test", post(alarm_test))
        .route("/api/playlists", get(playlists).post(playlist_create))
        .route("/api/playlists/{id}", get(playlist_get).patch(playlist_rename).delete(playlist_delete))
        .route("/api/playlists/{id}/tracks", post(playlist_add))
        .route("/api/playlists/{id}/tracks/{index}", axum::routing::delete(playlist_remove))
        .route("/api/playlists/{id}/move", post(playlist_move))
        .route("/api/playlists/{id}/entries/{uid}", axum::routing::delete(playlist_entry_remove))
        .route("/api/playlists/{id}/move_entry", post(playlist_entry_move))
        .route("/api/tags", get(tags_list).post(tag_create))
        .route("/api/tags/categories", get(categories_list).post(category_create))
        .route("/api/tags/categories/{id}", axum::routing::patch(category_update).delete(category_delete))
        .route("/api/tags/{id}", get(tag_get).patch(tag_update).delete(tag_delete))
        .route("/api/tags/{id}/merge", post(tag_merge))
        .route("/api/tags/{id}/image", get(tag_image).put(tag_image_put).delete(tag_image_delete).layer(axum::extract::DefaultBodyLimit::max(5 << 20)))
        .route("/api/tags/of/{kind}/{id}", get(item_tags).post(item_tag_add))
        .route("/api/tags/of/{kind}/{id}/{tag}", axum::routing::delete(item_tag_remove))
        .route("/api/favorites", get(favorites).post(favorite_add))
        .route("/api/foryou", get(for_you))
        .route("/api/favorites/{kind}/{id}", axum::routing::delete(favorite_remove))
        .route("/api/artists/{id}/appearances", get(artist_appearances))
        .route("/api/app", get(app_info))
        .route("/app/hearth.apk", get(app_apk))
        .route("/bridge/{arch}/hearth-bridge", get(bridge_build_file))
        .route("/api/login", post(crate::auth::login))
        .route("/api/login/sso", get(crate::auth::login_sso))
        .route("/api/logout", post(crate::auth::logout))
        .route("/api/setup", post(crate::auth::setup))
        .route("/api/me", get(crate::auth::me).patch(crate::auth::me_update))
        .route("/api/me/sessions", get(crate::auth::me_sessions))
        .route("/api/me/sessions/{id}", axum::routing::delete(crate::auth::me_session_end))
        .route("/api/me/tokens", post(crate::auth::me_token))
        .route("/api/me/device", post(crate::auth::me_device))
        .route("/api/me/prefs", axum::routing::put(crate::auth::me_prefs))
        .route("/api/users", get(crate::auth::users_list).post(crate::auth::user_create))
        .route("/api/users/{id}", axum::routing::patch(crate::auth::user_update).delete(crate::auth::user_delete))
        .route("/api/users/{id}/sessions", get(crate::auth::user_sessions).delete(crate::auth::user_sessions_end))
        .route("/api/devices", get(crate::auth::devices_list).post(crate::auth::device_create))
        .route("/api/devices/{id}", axum::routing::delete(crate::auth::device_delete))
        .route("/api/settings/access", get(crate::auth::access_get).put(crate::auth::access_put))
        .route("/api/permissions", get(permissions_get).put(permissions_put))
        .route("/api/zone-limits", get(zone_limits_get).put(zone_limits_put))
        .route("/api/activity", get(crate::activity::list))
        .route("/api/changelog", get(crate::changelog::list))
        .route("/api/changelog/settings", axum::routing::put(crate::changelog::set_days))
        .route("/api/changelog/{id}/undo", post(crate::changelog::undo))
        .route("/api/people", get(crate::auth::people))
        .route("/api/users/{id}/avatar", get(crate::auth::avatar_get).put(crate::auth::avatar_put).delete(crate::auth::avatar_delete).layer(axum::extract::DefaultBodyLimit::max(1 << 20)))
        .route("/api/me/avatar", axum::routing::put(crate::auth::my_avatar_put).delete(crate::auth::my_avatar_delete).layer(axum::extract::DefaultBodyLimit::max(1 << 20)))
        .route("/stream/{file}", get(stream));
    let r = crate::plugins::routes(r);
    let r = crate::setup::routes(r);
    let r = crate::serial::routes(r);
    let r = crate::suggestions::routes(r);
    let r = crate::update::routes(r);
    let r = crate::offline::routes(r);
    let r = crate::draftsapi::routes(r)
        // the change log sees who asks: inside the guard
        .layer(axum::middleware::from_fn_with_state(state.clone(), crate::changelog::layer))
        .layer(axum::middleware::from_fn_with_state(state.clone(), crate::auth::guard))
        .with_state(state);
    crate::changelog::set_router(r.clone());
    r
}

async fn status(State(s): State<AppState>, axum::Extension(who): axum::Extension<crate::auth::Who>) -> ApiResult<Value> {
    let users = crate::users::any(s.zones.settings());
    // Without the key or a login: just enough for clients to recognise the server and log in.
    if matches!(who, crate::auth::Who::Nobody) {
        return Ok(Json(
            json!({ "name": "Hearth", "id": crate::announce::server_id(s.zones.settings()), "server_name": s.server_name, "version": crate::version::full(), "auth": true, "users": users, "authorized": false, "library": null, "http_port": s.http_port, "https_port": s.https_port, "away_service": s.away_service }),
        ));
    }
    Ok(Json(json!({
        "auth": s.access_key.is_some() || users,
        "users": users,
        "authorized": true,
        "name": "Hearth",
        "id": crate::announce::server_id(s.zones.settings()),
        "server_name": s.server_name,
        "version": crate::version::full(),
        "release": crate::version::is_release(),
        "protocol": hearth_core::proto::VERSION,
        "plugin_api": crate::plugins::API_VERSION,
        "scanning": s.scanning.load(std::sync::atomic::Ordering::Relaxed),
        "library": s.lib.stats()?,
        "analysis": s.lib.analysis_progress()?,
        "http_port": s.http_port,
        "https_port": s.https_port,
        "away_service": s.away_service,
    })))
}

async fn lib_stats(State(s): State<AppState>) -> ApiResult<Value> {
    Ok(Json(serde_json::to_value(s.lib.stats()?).unwrap()))
}

async fn lib_scan(State(s): State<AppState>) -> Result<StatusCode, ApiError> {
    if start_scan(&s) { Ok(StatusCode::ACCEPTED) } else { Err(ApiError(StatusCode::CONFLICT, "scan already running".into())) }
}

#[derive(Deserialize)]
struct ListQuery {
    q: Option<String>,
    artist_id: Option<i64>,
    limit: Option<u32>,
    /// `/api/search`: only the plugins' results.
    plugins_only: Option<bool>,
    /// `/api/query` asked by a plugin backend: whose favourites `fav:` means (a smart playlist
    /// evaluated for its owner). Ignored for everyone else. Plugins with `library.read` can read
    /// the favourites table anyway, so this shows them nothing new.
    fav_of: Option<i64>,
}

async fn artists(State(s): State<AppState>, Query(q): Query<ListQuery>) -> ApiResult<Value> {
    Ok(Json(json!(s.lib.artists(q.q.as_deref())?)))
}

async fn albums(State(s): State<AppState>, Query(q): Query<ListQuery>) -> ApiResult<Value> {
    Ok(Json(json!(s.lib.albums(q.artist_id, q.q.as_deref())?)))
}

async fn album(State(s): State<AppState>, Path(id): Path<i64>, axum::Extension(who): axum::Extension<crate::auth::Who>) -> ApiResult<Value> {
    let album = s.lib.album(id)?.ok_or_else(|| not_found("album"))?;
    let tracks = s.lib.album_tracks(id)?;
    let online_art = s.lib.album_art_is_remote(id)?;
    let cover = s.lib.cover_info(id)?;
    let edits = s.lib.album_edits(id)?;
    let me = who.user().map(|u| u.id);
    let eq = crate::eqassign::list("album", id, me).unwrap_or_default();
    let track_eq = crate::eqassign::tracks_with_eq(&tracks.iter().map(|t| (t.id, t.path.to_string_lossy().into_owned())).collect::<Vec<_>>(), me);
    let origin = s.lib.album_origin(id)?;
    Ok(Json(json!({ "album": album, "tracks": tracks, "online_art": online_art && !cover.custom, "cover": cover, "edits": edits, "eq": eq, "track_eq": track_eq, "origin": origin })))
}

async fn album_art(State(s): State<AppState>, Path(id): Path<i64>) -> Result<Response, ApiError> {
    let lib = s.lib.clone();
    let art = tokio::task::spawn_blocking(move || lib.album_art(id)).await.map_err(|e| ApiError(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))??;
    let (data, mime) = art.ok_or_else(|| not_found("artwork"))?;
    Ok(([(header::CONTENT_TYPE, mime), (header::CACHE_CONTROL, "max-age=86400".into())], data).into_response())
}

// ---------- metadata edits ----------
async fn track_meta_get(State(s): State<AppState>, Path(id): Path<i64>) -> ApiResult<Value> {
    let lib = s.lib.clone();
    let m = blocking(move || lib.track_meta(id)).await?.ok_or_else(|| not_found("track"))?;
    Ok(Json(json!(m)))
}

#[derive(Deserialize)]
struct MetaChange {
    #[serde(default)]
    set: serde_json::Map<String, Value>,
    #[serde(default)]
    reset: Vec<String>,
}

/// Apply edits, tell the clients which albums changed (and where regrouped albums went).
async fn apply_edits(s: &AppState, changes: Vec<crate::library::edits::TrackChange>) -> Result<Value, ApiError> {
    let lib = s.lib.clone();
    let ids: Vec<i64> = changes.iter().map(|c| c.id).collect();
    let before: Vec<(i64, i64)> = {
        let lib = s.lib.clone();
        let ids = ids.clone();
        blocking(move || Ok(ids.iter().filter_map(|&i| lib.track(i).ok().flatten().map(|t| (i, t.album_id))).collect())).await?
    };
    let after = blocking(move || lib.edit_tracks(&changes)).await?;
    let mut albums: Vec<i64> = before.iter().map(|b| b.1).chain(after.values().copied()).collect();
    albums.sort();
    albums.dedup();
    let mut moved: Vec<(i64, i64)> = before.iter().filter_map(|(t, a)| after.get(t).filter(|n| *n != a).map(|n| (*a, *n))).collect();
    moved.sort();
    moved.dedup();
    let _ = s.events.send(Event::MetaChanged { albums: albums.clone(), moved: moved.clone() });
    Ok(json!({ "tracks": after, "albums": albums, "moved": moved }))
}

async fn track_meta_patch(State(s): State<AppState>, Path(id): Path<i64>, Json(b): Json<MetaChange>) -> ApiResult<Value> {
    apply_edits(&s, vec![crate::library::edits::TrackChange { id, set: b.set, reset: b.reset }]).await?;
    let lib = s.lib.clone();
    let m = blocking(move || lib.track_meta(id)).await?.ok_or_else(|| not_found("track"))?;
    Ok(Json(json!(m)))
}

#[derive(Deserialize)]
struct TracksMeta {
    changes: Vec<crate::library::edits::TrackChange>,
}

#[derive(Deserialize)]
struct IdList {
    ids: Vec<i64>,
}

/// The values, file names and edited fields of several tracks (the multi-edit window).
async fn tracks_meta_list(State(s): State<AppState>, Json(b): Json<IdList>) -> ApiResult<Value> {
    let lib = s.lib.clone();
    Ok(Json(json!(blocking(move || lib.tracks_brief(&b.ids)).await?)))
}

#[derive(Deserialize)]
struct WriteBody {
    ids: Vec<i64>,
    album_id: Option<i64>,
    #[serde(default)]
    cover: crate::library::writeback::CoverTarget,
    #[serde(default)]
    replace_cover: bool,
}

/// What "Write to files" would write where (nothing is written).
async fn tracks_write_plan(State(s): State<AppState>, Json(b): Json<WriteBody>) -> ApiResult<Value> {
    let lib = s.lib.clone();
    Ok(Json(json!(blocking(move || lib.write_plan(&b.ids, b.album_id)).await?)))
}

/// Write the edits (and the album's own cover, if asked) into the files.
async fn tracks_write(State(s): State<AppState>, Json(b): Json<WriteBody>) -> ApiResult<Value> {
    let lib = s.lib.clone();
    let ids = b.ids.clone();
    let album_of = |lib: Arc<Library>, ids: Vec<i64>| async move { blocking(move || Ok(ids.iter().filter_map(|&i| lib.track(i).ok().flatten().map(|t| (i, t.album_id))).collect::<Vec<_>>())).await };
    let before = album_of(s.lib.clone(), ids.clone()).await?;
    let album = b.album_id;
    let report = blocking(move || lib.write_to_files(&b.ids, b.album_id, b.cover, b.replace_cover)).await?;
    let after: std::collections::HashMap<i64, i64> = album_of(s.lib.clone(), ids).await?.into_iter().collect();
    let mut albums: Vec<i64> = before.iter().map(|x| x.1).chain(after.values().copied()).chain(album).collect();
    albums.sort();
    albums.dedup();
    let mut moved: Vec<(i64, i64)> = before.iter().filter_map(|(t, a)| after.get(t).filter(|n| *n != a).map(|n| (*a, *n))).collect();
    moved.sort();
    moved.dedup();
    let _ = s.events.send(Event::MetaChanged { albums, moved: moved.clone() });
    if let Some(aid) = album {
        if let Ok(info) = s.lib.cover_info(aid) {
            if let Some(v) = info.v {
                let _ = s.events.send(Event::CoverChanged { album_id: aid, v });
            }
        }
    }
    let mut r = json!(report);
    r["moved"] = json!(moved);
    Ok(Json(r))
}

#[derive(Deserialize)]
struct MbSearch {
    artist: Option<String>,
    album: Option<String>,
}

async fn mb_releases(Query(q): Query<MbSearch>) -> ApiResult<Value> {
    let (artist, album) = (q.artist.unwrap_or_default(), q.album.unwrap_or_default());
    if album.trim().is_empty() {
        return Err(ApiError(StatusCode::BAD_REQUEST, "search for an album".into()));
    }
    let r = blocking(move || crate::mbfill::search(artist.trim(), album.trim())).await.map_err(|e| ApiError(StatusCode::BAD_GATEWAY, format!("MusicBrainz: {}", e.1)))?;
    Ok(Json(json!(r)))
}

async fn mb_release(Path(id): Path<String>) -> ApiResult<Value> {
    let r = blocking(move || crate::mbfill::release(&id)).await.map_err(|e| ApiError(StatusCode::BAD_GATEWAY, format!("MusicBrainz: {}", e.1)))?;
    Ok(Json(json!(r)))
}

/// Several tracks at once: each with its own values and resets.
async fn tracks_meta_patch(State(s): State<AppState>, Json(b): Json<TracksMeta>) -> ApiResult<Value> {
    Ok(Json(apply_edits(&s, b.changes).await?))
}

/// Album-wide fields (album, album artist, year, genre) for all the album's tracks.
async fn album_meta_patch(State(s): State<AppState>, Path(id): Path<i64>, Json(b): Json<MetaChange>) -> ApiResult<Value> {
    use crate::library::edits::ALBUM_FIELDS;
    if let Some(k) = b.set.keys().chain(b.reset.iter()).find(|k| !ALBUM_FIELDS.contains(&k.as_str())) {
        return Err(ApiError(StatusCode::BAD_REQUEST, format!("{k} isn't an album field (album, album_artist, year, genre)")));
    }
    let lib = s.lib.clone();
    let ids = blocking(move || lib.album_track_ids(id)).await?;
    if ids.is_empty() {
        return Err(not_found("album"));
    }
    let changes = ids.iter().map(|&i| crate::library::edits::TrackChange { id: i, set: b.set.clone(), reset: b.reset.clone() }).collect();
    let mut r = apply_edits(&s, changes).await?;
    r["album_id"] = r["tracks"][ids[0].to_string()].clone();
    Ok(Json(r))
}

// ---------- AcoustID recognition settings ----------
async fn recognition_get(State(s): State<AppState>) -> ApiResult<Value> {
    let lib = s.lib.clone();
    Ok(Json(json!(blocking(move || Ok(crate::acoustid::settings(&lib))).await?)))
}

#[derive(Deserialize)]
struct RecognitionBody {
    /// The AcoustID API key (null removes it); never sent back.
    #[serde(default, deserialize_with = "double_option")]
    key: Option<Option<String>>,
    silence_db: Option<f64>,
    silence_ms: Option<i64>,
}

async fn recognition_put(State(s): State<AppState>, Json(b): Json<RecognitionBody>) -> ApiResult<Value> {
    if let Some(k) = &b.key {
        crate::acoustid::set_key(&s.lib, k.as_deref())?;
    }
    crate::acoustid::set_silence(&s.lib, b.silence_db, b.silence_ms)?;
    recognition_get(State(s)).await
}

#[derive(Deserialize)]
struct OnBody {
    on: bool,
}

/// Switch recognition (AcoustID) on or off for one input.
async fn input_recognition_put(State(s): State<AppState>, Path(id): Path<String>, Json(b): Json<OnBody>) -> ApiResult<Value> {
    crate::acoustid::set_input_on(&s.lib, &id, b.on)?;
    if !b.on {
        crate::recognize::set_listening(&id, false);
    }
    recognition_get(State(s)).await
}

// ---------- reports over the listening history ----------
#[derive(Deserialize)]
struct ReportQuery {
    /// today, week, month, year, 7d, 30d, 365d, all (default); `from`/`to` (ms) instead.
    period: Option<String>,
    from: Option<i64>,
    to: Option<i64>,
    zone: Option<String>,
    /// Plays on this speaker (alone or in a group).
    output: Option<String>,
    kind: Option<String>,
    medium: Option<String>,
    /// top: artist, album, track, genre, tag:<category>; time: hour_weekday, day, week, month;
    /// places: zone, speaker, source, medium, quality.
    by: Option<String>,
    /// plays (default) or time.
    measure: Option<String>,
    limit: Option<usize>,
    /// year: which calendar year (default: this one).
    year: Option<i32>,
    /// Whose listening (multi-user): "me" (default), "all" or a user id; see `whose`.
    user: Option<String>,
    /// With a person: "started" or "along" (listened along in a shared session); both by default.
    how: Option<String>,
    /// people: the two people whose taste to compare.
    a: Option<i64>,
    b: Option<i64>,
}

/// Whose listening a history or report shows (multi-user phase 4):
/// - before there are users: everyone's;
/// - a person: their own (asking for someone else's or everyone's is refused);
/// - an admin: their own unless they ask for everyone ("all") or someone (an id);
/// - guests and devices (kiosk screens): the household's, as before accounts.
fn whose(s: &AppState, who: &crate::auth::Who, asked: Option<&str>) -> Result<Option<i64>, ApiError> {
    use crate::auth::Who;
    if !crate::users::any(s.zones.settings()) {
        return Ok(None);
    }
    let asked = asked.filter(|a| !a.is_empty());
    let id = |a: &str| a.parse::<i64>().map_err(|_| ApiError(StatusCode::BAD_REQUEST, "user: me, all or a user id".into()));
    match who {
        Who::User { user, .. } => match asked {
            None | Some("me") => Ok(Some(user.id)),
            Some(a) if who.is_admin() => {
                if a == "all" {
                    Ok(None)
                } else {
                    id(a).map(Some)
                }
            }
            Some(a) if a != "all" && id(a)? == user.id => Ok(Some(user.id)),
            Some(_) => Err(ApiError(StatusCode::FORBIDDEN, "you may only see your own listening".into())),
        },
        Who::Open | Who::Key => match asked {
            None | Some("all") | Some("me") => Ok(None),
            Some(a) => id(a).map(Some),
        },
        _ => match asked {
            None | Some("all") | Some("me") => Ok(None),
            Some(_) => Err(ApiError(StatusCode::FORBIDDEN, "you may only see the household's listening".into())),
        },
    }
}

/// `GET /api/reports/{top|time|places|summary|year|years}`.
async fn report(State(s): State<AppState>, Path(kind): Path<String>, axum::Extension(who): axum::Extension<crate::auth::Who>, Query(q): Query<ReportQuery>) -> ApiResult<Value> {
    let user = whose(&s, &who, q.user.as_deref())?;
    if kind == "people" && !who.is_admin() {
        return Err(ApiError(StatusCode::FORBIDDEN, "only admins compare people's listening".into()));
    }
    let bad = |e: anyhow::Error| ApiError(StatusCode::BAD_REQUEST, e.to_string());
    let (mut from, mut to) = crate::library::reports::period(q.period.as_deref().unwrap_or("all")).map_err(bad)?;
    if q.from.is_some() || q.to.is_some() {
        (from, to) = (q.from, q.to);
    }
    let outputs = q.output.clone().map(|o| vec![o]).or_else(|| q.zone.as_deref().and_then(|z| s.zones.snapshot(z)).map(|z| z.outputs.iter().map(|o| o.id.clone()).collect()));
    if q.how.as_deref().is_some_and(|h| h != "started" && h != "along") {
        return Err(ApiError(StatusCode::BAD_REQUEST, "how: started or along".into()));
    }
    let scope = crate::library::reports::Scope { from, to, zone: q.zone, outputs, kind: q.kind, medium: q.medium, user, how: q.how };
    let (a, b) = (q.a, q.b);
    let measure = q.measure.unwrap_or_else(|| "plays".into());
    if measure != "plays" && measure != "time" {
        return Err(ApiError(StatusCode::BAD_REQUEST, "measure: plays or time".into()));
    }
    let lib = s.lib.clone();
    let by = q.by;
    let limit = q.limit.unwrap_or(25);
    let year = q.year.unwrap_or_else(|| chrono::Datelike::year(&chrono::Local::now()));
    let out = blocking(move || {
        Ok(match kind.as_str() {
            "top" => json!({ "rows": lib.report_top(&scope, by.as_deref().unwrap_or("artist"), &measure, limit)?, "from": from, "to": to }),
            "time" => {
                let mut v = lib.report_time(&scope, by.as_deref().unwrap_or("hour_weekday"))?;
                v["from"] = json!(from);
                v["to"] = json!(to);
                v
            }
            "places" => json!({ "rows": lib.report_places(&scope, by.as_deref().unwrap_or("zone"), &measure)?, "from": from, "to": to }),
            "summary" => {
                let mut v = lib.report_summary(&scope)?;
                v["from"] = json!(from);
                v["to"] = json!(to);
                v
            }
            "year" => lib.report_year(&scope, year)?,
            "years" => json!({ "years": lib.report_years(user)? }),
            "people" => {
                let mut v = lib.report_people(&scope, a, b)?;
                v["from"] = json!(from);
                v["to"] = json!(to);
                v
            }
            _ => anyhow::bail!("reports: top, time, places, summary, year, years or people"),
        })
    })
    .await?;
    Ok(Json(out))
}

// ---------- physical media on inputs ----------
/// Every medium, and what each input has (its default, the media it may have).
async fn media_list() -> ApiResult<Value> {
    Ok(Json(json!({ "media": crate::media::all(), "inputs": crate::media::inputs(), "icons": crate::media::ICONS })))
}

#[derive(Deserialize)]
struct MediumBody {
    name: String,
    icon: String,
}

async fn media_add(Json(b): Json<MediumBody>) -> ApiResult<Value> {
    Ok(Json(json!(crate::media::add(&b.name, &b.icon).map_err(|e| ApiError(StatusCode::BAD_REQUEST, e.to_string()))?)))
}

async fn media_remove(Path(id): Path<String>) -> Result<StatusCode, ApiError> {
    if crate::media::remove(&id)? { Ok(StatusCode::NO_CONTENT) } else { Err(not_found("one of your media with that id")) }
}

async fn input_media_put(Path(id): Path<String>, Json(b): Json<crate::media::InputMedia>) -> ApiResult<Value> {
    crate::media::set_input(&id, b).map_err(|e| ApiError(StatusCode::BAD_REQUEST, e.to_string()))?;
    media_list().await
}

#[derive(Deserialize)]
struct CurrentMedium {
    /// null: back to the input's default.
    medium: Option<String>,
}

/// What plays on an input now (changed while it plays).
async fn input_medium_put(Path(id): Path<String>, Json(b): Json<CurrentMedium>) -> ApiResult<Value> {
    crate::media::set_current(&id, b.medium.as_deref()).map_err(|e| ApiError(StatusCode::BAD_REQUEST, e.to_string()))?;
    Ok(Json(json!({ "medium": crate::media::current(&id) })))
}

// ---------- plays (the listening history of everything) ----------
#[derive(Deserialize)]
struct PlaysQuery {
    kind: Option<String>,
    /// Plays on this speaker (alone or in a group).
    output: Option<String>,
    medium: Option<String>,
    zone: Option<String>,
    input: Option<String>,
    #[serde(default)]
    counted: bool,
    before: Option<i64>,
    from: Option<i64>,
    to: Option<i64>,
    limit: Option<usize>,
    /// Whose plays: "me" (default), "all" or a user id (see `whose`).
    user: Option<String>,
}

/// Plays newest first; `before` (a start time) pages back; `counted=true` leaves skips out.
async fn plays_list(State(s): State<AppState>, axum::Extension(who): axum::Extension<crate::auth::Who>, Query(q): Query<PlaysQuery>) -> ApiResult<Value> {
    let user = whose(&s, &who, q.user.as_deref())?;
    let lib = s.lib.clone();
    // a zone means its speakers: plays on them alone or in any group
    let outputs = q.output.clone().map(|o| vec![o]).or_else(|| q.zone.as_deref().and_then(|z| s.zones.snapshot(z)).map(|z| z.outputs.iter().map(|o| o.id.clone()).collect()));
    let f = crate::library::plays::PlayFilter { kind: q.kind, zone: q.zone, outputs, input: q.input, medium: q.medium, counted_only: q.counted, before: q.before, from: q.from, to: q.to, user };
    Ok(Json(json!(blocking(move || lib.plays(&f, q.limit.unwrap_or(50))).await?)))
}

async fn play_get(State(s): State<AppState>, Path(id): Path<i64>) -> ApiResult<Value> {
    Ok(Json(json!(s.lib.play(id)?.ok_or_else(|| not_found("play"))?)))
}

async fn play_art(State(s): State<AppState>, Path(id): Path<i64>) -> Result<Response, ApiError> {
    let lib = s.lib.clone();
    let (data, mime) = blocking(move || lib.play_cover(id)).await?.ok_or_else(|| not_found("cover"))?;
    Ok(([(header::CONTENT_TYPE, mime), (header::CACHE_CONTROL, "private, max-age=86400".into())], data).into_response())
}

async fn play_delete(State(s): State<AppState>, Path(id): Path<i64>) -> Result<StatusCode, ApiError> {
    if s.lib.plays_delete(Some(id), None)? == 0 {
        return Err(not_found("play"));
    }
    let _ = s.events.send(Event::PlaysChanged);
    Ok(StatusCode::NO_CONTENT)
}

/// Delete the plays that started in [from, to) (a day, a range).
async fn plays_delete_range(State(s): State<AppState>, Query(q): Query<PlaysQuery>) -> ApiResult<Value> {
    let (Some(a), Some(b)) = (q.from, q.to) else {
        return Err(ApiError(StatusCode::BAD_REQUEST, "give a range: ?from=…&to=… (ms)".into()));
    };
    let n = s.lib.plays_delete(None, Some((a, b)))?;
    let _ = s.events.send(Event::PlaysChanged);
    Ok(Json(json!({ "deleted": n })))
}

async fn plays_settings(State(s): State<AppState>) -> ApiResult<Value> {
    Ok(Json(json!({ "paused": s.lib.plays_paused(), "days": s.lib.history_days() })))
}

#[derive(Deserialize)]
struct PlaysSettings {
    paused: Option<bool>,
    days: Option<i64>,
}

/// Pause or resume the history; how long it is kept (days, 0: everything).
async fn plays_settings_put(State(s): State<AppState>, Json(b): Json<PlaysSettings>) -> ApiResult<Value> {
    if let Some(p) = b.paused {
        s.lib.set_plays_paused(p)?;
    }
    if let Some(d) = b.days {
        s.lib.set_history_days(d)?;
    }
    let _ = s.events.send(Event::PlaysChanged);
    plays_settings(State(s)).await
}

// ---------- listening history ----------
#[derive(Deserialize)]
struct HistoryQuery {
    input: Option<String>,
    before: Option<i64>,
    limit: Option<usize>,
}

/// Entries newest first; `before` (a start time) pages back.
async fn history_list(State(s): State<AppState>, Query(q): Query<HistoryQuery>) -> ApiResult<Value> {
    let lib = s.lib.clone();
    Ok(Json(json!(blocking(move || lib.history(q.input.as_deref(), q.before, q.limit.unwrap_or(50))).await?)))
}

async fn history_get(State(s): State<AppState>, Path(id): Path<i64>) -> ApiResult<Value> {
    Ok(Json(json!(s.lib.heard_one(id)?.ok_or_else(|| not_found("entry"))?)))
}

async fn history_art(State(s): State<AppState>, Path(id): Path<i64>) -> Result<Response, ApiError> {
    let lib = s.lib.clone();
    let (data, mime) = blocking(move || lib.heard_cover(id)).await?.ok_or_else(|| not_found("cover"))?;
    Ok(([(header::CONTENT_TYPE, mime), (header::CACHE_CONTROL, "private, max-age=86400".into())], data).into_response())
}

async fn history_delete(State(s): State<AppState>, Path(id): Path<i64>) -> Result<StatusCode, ApiError> {
    let input = s.lib.heard_one(id)?.ok_or_else(|| not_found("entry"))?.input_id;
    s.lib.heard_delete(Some(id), None)?;
    let _ = s.events.send(Event::HistoryChanged { input_id: input });
    Ok(StatusCode::NO_CONTENT)
}

/// Delete all of an input's history (`?input=`).
async fn history_clear(State(s): State<AppState>, Query(q): Query<HistoryQuery>) -> ApiResult<Value> {
    let input = q.input.ok_or_else(|| ApiError(StatusCode::BAD_REQUEST, "which input? (?input=)".into()))?;
    let n = s.lib.heard_delete(None, Some(&input))?;
    let _ = s.events.send(Event::HistoryChanged { input_id: input });
    Ok(Json(json!({ "deleted": n })))
}

async fn history_settings(State(s): State<AppState>) -> ApiResult<Value> {
    Ok(Json(json!({ "days": s.lib.history_days() })))
}

#[derive(Deserialize)]
struct HistorySettings {
    days: i64,
}

/// How long the history is kept (days; 0: everything). Older entries go at once.
async fn history_settings_put(State(s): State<AppState>, Json(b): Json<HistorySettings>) -> ApiResult<Value> {
    s.lib.set_history_days(b.days)?;
    Ok(Json(json!({ "days": s.lib.history_days() })))
}

/// The cover of what plays on a live input (from its source).
async fn input_art(Path(id): Path<String>) -> Result<Response, ApiError> {
    let (data, mime) = crate::recognize::art(&id).ok_or_else(|| not_found("cover"))?;
    Ok(([(header::CONTENT_TYPE, mime.to_string()), (header::CACHE_CONTROL, "private, max-age=3600".into())], data).into_response())
}

fn cover_changed(s: &AppState, album_id: i64, v: i64) -> Value {
    let _ = s.events.send(Event::CoverChanged { album_id, v });
    json!({ "album_id": album_id, "v": v })
}

/// Upload an album's own cover (JPEG, PNG or WebP, at most 10 MB).
async fn album_cover_put(State(s): State<AppState>, Path(id): Path<i64>, body: axum::body::Bytes) -> ApiResult<Value> {
    let lib = s.lib.clone();
    let v = blocking(move || lib.set_album_cover(id, &body, "upload")).await?;
    Ok(Json(cover_changed(&s, id, v)))
}

/// Back to the original cover.
async fn album_cover_restore(State(s): State<AppState>, Path(id): Path<i64>) -> ApiResult<Value> {
    let lib = s.lib.clone();
    let v = blocking(move || lib.restore_album_cover(id)).await?.ok_or_else(|| not_found("an own cover for this album"))?;
    Ok(Json(cover_changed(&s, id, v)))
}

#[derive(Deserialize)]
struct CoverSearchQuery {
    artist: Option<String>,
    album: Option<String>,
    /// Comma-separated source ids; all when absent.
    sources: Option<String>,
}

/// Search covers online (the dialog fills in the album's artist and title).
async fn album_cover_search(State(s): State<AppState>, Path(id): Path<i64>, Query(q): Query<CoverSearchQuery>) -> ApiResult<Value> {
    let lib = s.lib.clone();
    let res = blocking(move || {
        let (artist0, album0) = lib.album_artist_title(id)?.ok_or_else(|| anyhow::anyhow!("no such album"))?;
        let artist = q.artist.unwrap_or(artist0);
        let album = q.album.unwrap_or(album0);
        if album.trim().is_empty() && artist.trim().is_empty() {
            anyhow::bail!("search for an artist or an album");
        }
        let sources: Vec<String> = q.sources.as_deref().unwrap_or("").split(',').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect();
        let token = lib.discogs_token();
        Ok(crate::covers::search(artist.trim(), album.trim(), &sources, token.as_deref()))
    })
    .await?;
    let results: Vec<Value> = res
        .results
        .iter()
        .enumerate()
        .map(|(n, c)| {
            let mut v = json!(c);
            v["n"] = json!(n);
            v["thumb"] = json!(format!("/api/covers/search/{}/{n}/thumb", res.token));
            v
        })
        .collect();
    Ok(Json(json!({ "token": res.token, "results": results, "errors": res.errors })))
}

#[derive(Deserialize)]
struct CoverPick {
    token: String,
    n: usize,
}

/// Take a search result as the album's cover: the server downloads and checks it.
async fn album_cover_pick(State(s): State<AppState>, Path(id): Path<i64>, Json(b): Json<CoverPick>) -> ApiResult<Value> {
    let lib = s.lib.clone();
    let v = blocking(move || {
        let c = crate::covers::candidate(&b.token, b.n).ok_or_else(|| anyhow::anyhow!("that search result has expired; search again"))?;
        let (data, _) = crate::covers::fetch_image(&c.full, crate::library::covers::MAX_COVER).map_err(|e| anyhow::anyhow!("couldn't download the cover from {}: {e:#}", c.source))?;
        lib.set_album_cover(id, &data, c.source)
    })
    .await?;
    Ok(Json(cover_changed(&s, id, v)))
}

async fn cover_thumb(Path((token, n)): Path<(String, usize)>) -> Result<Response, ApiError> {
    let c = crate::covers::candidate(&token, n).ok_or_else(|| not_found("search result"))?;
    let (data, mime) = blocking(move || crate::covers::fetch_image(&c.thumb, 2 << 20)).await.map_err(|_| not_found("thumbnail"))?;
    Ok(([(header::CONTENT_TYPE, mime.to_string()), (header::CACHE_CONTROL, "private, max-age=1800".into())], data).into_response())
}

async fn cover_versions(State(s): State<AppState>) -> ApiResult<Value> {
    let lib = s.lib.clone();
    Ok(Json(json!(blocking(move || lib.cover_versions()).await?)))
}

async fn cover_sources(State(s): State<AppState>) -> ApiResult<Value> {
    let discogs = s.lib.discogs_token().is_some();
    Ok(Json(json!(crate::covers::SOURCES.iter().map(|(id, name)| json!({ "id": id, "name": name, "available": *id != "discogs" || discogs })).collect::<Vec<_>>())))
}

#[derive(Deserialize)]
struct DiscogsToken {
    token: Option<String>,
}

/// Set or clear the Discogs token. It is never sent back; only whether one is set.
async fn discogs_token_put(State(s): State<AppState>, Json(b): Json<DiscogsToken>) -> ApiResult<Value> {
    s.lib.set_discogs_token(b.token.as_deref())?;
    Ok(Json(json!({ "configured": s.lib.discogs_token().is_some() })))
}

/// An artist's picture. The browser checks back each time (cheap: ETag → 304), so a new or
/// removed picture shows at once.
async fn artist_image(State(s): State<AppState>, Path(id): Path<i64>, headers: axum::http::HeaderMap) -> Result<Response, ApiError> {
    let lib = s.lib.clone();
    let version = {
        let lib = lib.clone();
        blocking(move || lib.artist_image_version(id)).await?
    };
    let etag = version.map(|v| format!("\"a{id}-{v}\""));
    if let Some(e) = &etag {
        if headers.get(header::IF_NONE_MATCH).and_then(|v| v.to_str().ok()) == Some(e.as_str()) {
            return Ok((StatusCode::NOT_MODIFIED, [(header::ETAG, e.clone()), (header::CACHE_CONTROL, "no-cache".into())]).into_response());
        }
    }
    let img = blocking(move || lib.artist_image(id)).await?;
    let (data, mime) = img.ok_or_else(|| not_found("artist image"))?;
    let mut res = ([(header::CONTENT_TYPE, mime), (header::CACHE_CONTROL, "no-cache".into())], data).into_response();
    if let Some(e) = etag.and_then(|e| axum::http::HeaderValue::from_str(&e).ok()) {
        res.headers_mut().insert(header::ETAG, e);
    }
    Ok(res)
}

/// Upload a picture for an artist (JPEG, PNG or WebP; the web app scales big ones down).
async fn artist_image_put(State(s): State<AppState>, Path(id): Path<i64>, body: axum::body::Bytes) -> Result<StatusCode, ApiError> {
    let lib = s.lib.clone();
    blocking(move || lib.set_artist_image(id, &body)).await?;
    let _ = s.events.send(Event::ArtUpdated { kind: "artist".into(), id });
    Ok(StatusCode::NO_CONTENT)
}

async fn album_art_reject(State(s): State<AppState>, Path(id): Path<i64>) -> Result<StatusCode, ApiError> {
    let lib = s.lib.clone();
    if blocking(move || lib.reject_album_art(id)).await? { Ok(StatusCode::NO_CONTENT) } else { Err(not_found("downloaded artwork for this album")) }
}

async fn artist_image_reject(State(s): State<AppState>, Path(id): Path<i64>) -> Result<StatusCode, ApiError> {
    let lib = s.lib.clone();
    if blocking(move || lib.reject_artist_image(id)).await? { Ok(StatusCode::NO_CONTENT) } else { Err(not_found("downloaded image for this artist")) }
}

async fn themes(State(s): State<AppState>) -> ApiResult<Value> {
    let dir = s.themes_dir.clone();
    Ok(Json(json!(blocking(move || Ok(crate::themes::list(&dir))).await?)))
}

// ---------- theme editor ----------

impl From<crate::themes::EditError> for ApiError {
    fn from(e: crate::themes::EditError) -> Self {
        use crate::themes::EditError::*;
        match e {
            NotFound => not_found("theme"),
            Bundled => ApiError(StatusCode::FORBIDDEN, e.to_string()),
            Bad(m) => ApiError(StatusCode::BAD_REQUEST, m),
            Io(m) => ApiError(StatusCode::INTERNAL_SERVER_ERROR, m),
        }
    }
}

async fn theme_save(State(s): State<AppState>, Json(req): Json<crate::themes::SaveRequest>) -> ApiResult<Value> {
    let dir = s.themes_dir.clone();
    let t = tokio::task::spawn_blocking(move || crate::themes::save(&dir, &req)).await.map_err(|e| anyhow::anyhow!(e))??;
    let _ = s.events.send(Event::ThemesChanged);
    Ok(Json(json!(t)))
}

async fn theme_import(State(s): State<AppState>, body: String) -> ApiResult<Value> {
    let dir = s.themes_dir.clone();
    let t = tokio::task::spawn_blocking(move || crate::themes::import(&dir, &body)).await.map_err(|e| anyhow::anyhow!(e))??;
    let _ = s.events.send(Event::ThemesChanged);
    Ok(Json(json!(t)))
}

async fn theme_delete(State(s): State<AppState>, Path(id): Path<String>) -> Result<StatusCode, ApiError> {
    let dir = s.themes_dir.clone();
    tokio::task::spawn_blocking(move || crate::themes::delete(&dir, &id)).await.map_err(|e| anyhow::anyhow!(e))??;
    let _ = s.events.send(Event::ThemesChanged);
    Ok(StatusCode::NO_CONTENT)
}

async fn theme_export(State(s): State<AppState>, Path(id): Path<String>) -> Result<Response, ApiError> {
    let dir = s.themes_dir.clone();
    let name = id.clone();
    let text = blocking(move || Ok(crate::themes::export(&dir, &id))).await?.ok_or_else(|| not_found("theme"))?;
    Ok(([(header::CONTENT_TYPE, "application/toml; charset=utf-8".to_string()), (header::CONTENT_DISPOSITION, format!("attachment; filename=\"{name}.toml\""))], text).into_response())
}

async fn theme_wallpaper(State(s): State<AppState>, Path(id): Path<String>, headers: axum::http::HeaderMap, body: axum::body::Bytes) -> ApiResult<Value> {
    let dir = s.themes_dir.clone();
    let ctype = headers.get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
    let t = tokio::task::spawn_blocking(move || crate::themes::set_wallpaper(&dir, &id, &body, &ctype)).await.map_err(|e| anyhow::anyhow!(e))??;
    let _ = s.events.send(Event::ThemesChanged);
    Ok(Json(json!(t)))
}

// ---------- wave themes ----------

async fn waves(State(s): State<AppState>) -> ApiResult<Value> {
    let dir = s.themes_dir.clone();
    Ok(Json(json!(blocking(move || Ok(crate::waves::list(&dir))).await?)))
}

/// Wave themes share the theme editor's errors; "not found" names the right thing.
fn wave_err(e: crate::themes::EditError) -> ApiError {
    match e {
        crate::themes::EditError::NotFound => not_found("wave theme"),
        e => e.into(),
    }
}

async fn wave_save(State(s): State<AppState>, Json(req): Json<crate::waves::SaveRequest>) -> ApiResult<Value> {
    let dir = s.themes_dir.clone();
    let w = tokio::task::spawn_blocking(move || crate::waves::save(&dir, &req)).await.map_err(|e| anyhow::anyhow!(e))?.map_err(wave_err)?;
    let _ = s.events.send(Event::WavesChanged);
    Ok(Json(json!(w)))
}

async fn wave_import(State(s): State<AppState>, body: String) -> ApiResult<Value> {
    let dir = s.themes_dir.clone();
    let w = tokio::task::spawn_blocking(move || crate::waves::import(&dir, &body)).await.map_err(|e| anyhow::anyhow!(e))?.map_err(wave_err)?;
    let _ = s.events.send(Event::WavesChanged);
    Ok(Json(json!(w)))
}

async fn wave_delete(State(s): State<AppState>, Path(id): Path<String>) -> Result<StatusCode, ApiError> {
    let dir = s.themes_dir.clone();
    tokio::task::spawn_blocking(move || crate::waves::delete(&dir, &id)).await.map_err(|e| anyhow::anyhow!(e))?.map_err(wave_err)?;
    let _ = s.events.send(Event::WavesChanged);
    Ok(StatusCode::NO_CONTENT)
}

async fn wave_export(State(s): State<AppState>, Path(id): Path<String>) -> Result<Response, ApiError> {
    let dir = s.themes_dir.clone();
    let name = id.clone();
    let text = blocking(move || Ok(crate::waves::export(&dir, &id))).await?.ok_or_else(|| not_found("wave theme"))?;
    Ok(([(header::CONTENT_TYPE, "application/toml; charset=utf-8".to_string()), (header::CONTENT_DISPOSITION, format!("attachment; filename=\"{name}.toml\""))], text).into_response())
}

/// A folder wave theme's particle sprite (fixed name, checked type and size).
async fn wave_asset(State(s): State<AppState>, Path((id, name)): Path<(String, String)>, headers: axum::http::HeaderMap) -> Result<Response, ApiError> {
    let dir = s.themes_dir.clone();
    let (data, ctype, etag) = blocking(move || Ok(crate::waves::asset(&dir, &id, &name))).await?.ok_or_else(|| not_found("wave theme asset"))?;
    if headers.get(header::IF_NONE_MATCH).and_then(|v| v.to_str().ok()) == Some(etag.as_str()) {
        return Ok(StatusCode::NOT_MODIFIED.into_response());
    }
    Ok(([(header::CONTENT_TYPE, ctype.to_string()), (header::ETAG, etag), (header::CACHE_CONTROL, "no-cache".to_string()), (header::X_CONTENT_TYPE_OPTIONS, "nosniff".to_string())], data)
        .into_response())
}

// ---------- appearance profiles ----------

impl From<crate::appearance::Error> for ApiError {
    fn from(e: crate::appearance::Error) -> Self {
        match e {
            crate::appearance::Error::NotFound => not_found("appearance profile"),
            crate::appearance::Error::Bad(m) => ApiError(StatusCode::BAD_REQUEST, m),
        }
    }
}

async fn profiles(State(s): State<AppState>) -> ApiResult<Value> {
    Ok(Json(json!(crate::appearance::list(s.zones.settings()))))
}

async fn profile_get(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult<Value> {
    Ok(Json(json!(crate::appearance::get(s.zones.settings(), &id).ok_or_else(|| not_found("appearance profile"))?)))
}

#[derive(Deserialize)]
struct ProfileCreate {
    name: String,
    /// Copy the data of this profile.
    #[serde(default)]
    from: Option<String>,
}

async fn profile_create(State(s): State<AppState>, Json(b): Json<ProfileCreate>) -> ApiResult<Value> {
    let p = crate::appearance::create(s.zones.settings(), &b.name, b.from.as_deref())?;
    let _ = s.events.send(Event::AppearanceChanged { profile: p.clone() });
    Ok(Json(json!(p)))
}

#[derive(Deserialize)]
struct ProfileUpdate {
    #[serde(default)]
    name: Option<String>,
    /// Keys to change; the others stay.
    #[serde(default)]
    data: Option<serde_json::Map<String, Value>>,
}

async fn profile_update(State(s): State<AppState>, Path(id): Path<String>, Json(b): Json<ProfileUpdate>) -> ApiResult<Value> {
    let p = crate::appearance::update(s.zones.settings(), &id, b.name.as_deref(), b.data.as_ref())?;
    let _ = s.events.send(Event::AppearanceChanged { profile: p.clone() });
    Ok(Json(json!(p)))
}

async fn profile_delete(State(s): State<AppState>, Path(id): Path<String>) -> Result<StatusCode, ApiError> {
    crate::appearance::delete(s.zones.settings(), &id)?;
    let _ = s.events.send(Event::AppearanceRemoved { id });
    Ok(StatusCode::NO_CONTENT)
}

/// A wallpaper or font of a folder theme (fixed names, checked type and size).
async fn theme_asset(State(s): State<AppState>, Path((id, name)): Path<(String, String)>, headers: axum::http::HeaderMap) -> Result<Response, ApiError> {
    let dir = s.themes_dir.clone();
    let (data, ctype, etag) = blocking(move || Ok(crate::themes::asset(&dir, &id, &name))).await?.ok_or_else(|| not_found("theme asset"))?;
    if headers.get(header::IF_NONE_MATCH).and_then(|v| v.to_str().ok()) == Some(etag.as_str()) {
        return Ok(StatusCode::NOT_MODIFIED.into_response());
    }
    Ok(([(header::CONTENT_TYPE, ctype.to_string()), (header::ETAG, etag), (header::CACHE_CONTROL, "no-cache".to_string()), (header::X_CONTENT_TYPE_OPTIONS, "nosniff".to_string())], data)
        .into_response())
}

async fn track(State(s): State<AppState>, Path(id): Path<i64>) -> ApiResult<Value> {
    Ok(Json(json!(s.lib.track(id)?.ok_or_else(|| not_found("track"))?)))
}

// ---------- playback settings ----------

async fn playback_get() -> ApiResult<Value> {
    Ok(Json(json!({ "replaygain": crate::replaygain::config() })))
}

#[derive(Deserialize)]
struct PlaybackBody {
    replaygain: crate::replaygain::Config,
}

async fn playback_put(State(s): State<AppState>, Json(b): Json<PlaybackBody>) -> ApiResult<Value> {
    crate::replaygain::set(b.replaygain);
    s.zones.settings().set_kv("replaygain", &json!(crate::replaygain::config()).to_string())?;
    playback_get().await
}

/// How each output of a zone keeps time: Hearth's clock, or measured (MPD, Sonos/UPnP).
async fn zone_sync(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult<Value> {
    let z = s.zones.snapshot(&id).ok_or_else(|| not_found("zone"))?;
    let outputs: Vec<Value> = z
        .outputs
        .iter()
        .map(|o| {
            let out = s.zones.output(&o.id);
            let synced = out.as_ref().is_some_and(|x| x.synced);
            let measured = crate::devsync::get(&o.id).and_then(|d| d.estimate());
            json!({
                "output_id": o.id,
                "name": o.name,
                "clock": if synced { "hearth" } else if measured.is_some() { "measured" } else { "device" },
                "calibrated_ms": out.as_ref().map(|x| x.latency_ms()),
                "measured": measured,
            })
        })
        .collect();
    Ok(Json(json!({ "zone_id": id, "outputs": outputs })))
}

async fn snapcast_get() -> ApiResult<Value> {
    Ok(Json(crate::snapcast::status()))
}

async fn snapcast_put(Json(b): Json<crate::snapcast::Patch>) -> ApiResult<Value> {
    crate::snapcast::set(b).map_err(|e| ApiError(StatusCode::BAD_REQUEST, format!("{e:#}")))?;
    // Give the listener a moment so the answer says whether it runs.
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    Ok(Json(crate::snapcast::status()))
}

// ---------- Android app updates ----------

/// (versionCode, versionName, APK path) from Gradle's output-metadata.json.
fn app_build(dir: &std::path::Path) -> Option<(i64, String, std::path::PathBuf)> {
    let meta: Value = serde_json::from_str(&std::fs::read_to_string(dir.join("output-metadata.json")).ok()?).ok()?;
    let e = &meta["elements"][0];
    let apk = dir.join(e["outputFile"].as_str()?);
    apk.is_file().then(|| (e["versionCode"].as_i64().unwrap_or(0), e["versionName"].as_str().unwrap_or("").to_string(), apk))
}

async fn app_info(State(s): State<AppState>) -> ApiResult<Value> {
    let (code, name, apk) = app_build(&s.app_dir).ok_or_else(|| not_found("app build"))?;
    let size = std::fs::metadata(&apk).map(|m| m.len()).unwrap_or(0);
    // the version in the link: a phone's browser never hands out an older download it kept
    Ok(Json(json!({ "version_code": code, "version_name": name, "url": format!("/app/hearth.apk?v={code}"), "size": size })))
}

async fn app_apk(State(s): State<AppState>) -> Result<Response, ApiError> {
    let (_, name, apk) = app_build(&s.app_dir).ok_or_else(|| not_found("app build"))?;
    let data = tokio::fs::read(&apk).await.map_err(|e| ApiError(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    let disposition = format!("attachment; filename=\"hearth-{name}.apk\"");
    // never from a cache: the same address gets a new build each time
    Ok(([(header::CONTENT_TYPE, "application/vnd.android.package-archive".to_string()), (header::CONTENT_DISPOSITION, disposition), (header::CACHE_CONTROL, "no-store".to_string())], data)
        .into_response())
}

// ---------- speaker calibration ----------

async fn calibration_start(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult<Value> {
    let zones = s.zones.clone();
    let sig = tokio::task::spawn_blocking(move || crate::calibrate::start(&zones, &id))
        .await
        .map_err(|e| ApiError(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
        .map_err(|e| ApiError(StatusCode::CONFLICT, e.to_string()))?;
    Ok(Json(json!(sig)))
}

async fn calibration_result(State(s): State<AppState>, Path(id): Path<String>, Json(r): Json<crate::calibrate::Report>) -> ApiResult<Value> {
    let zones = s.zones.clone();
    let out = tokio::task::spawn_blocking(move || crate::calibrate::finish(&zones, &id, &r))
        .await
        .map_err(|e| ApiError(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
        .map_err(|e| ApiError(StatusCode::UNPROCESSABLE_ENTITY, e.to_string()))?;
    Ok(Json(json!(out)))
}

#[derive(Deserialize)]
struct SyncOffsetBody {
    ms: i64,
}

async fn sync_offset_set(State(s): State<AppState>, Path(id): Path<String>, Json(b): Json<SyncOffsetBody>) -> ApiResult<Value> {
    let zones = s.zones.clone();
    let ms = blocking(move || zones.set_sync_offset(&id, Some(b.ms))).await?;
    Ok(Json(json!({ "sync_offset_ms": ms })))
}

async fn sync_offset_clear(State(s): State<AppState>, Path(id): Path<String>) -> Result<StatusCode, ApiError> {
    let zones = s.zones.clone();
    blocking(move || zones.set_sync_offset(&id, None)).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn calibration_forget(State(s): State<AppState>, Path(id): Path<String>) -> Result<StatusCode, ApiError> {
    s.zones.set_latency(&id, None)?;
    Ok(StatusCode::NO_CONTENT)
}

// ---------- sleep timer & alarms ----------

#[derive(Deserialize)]
struct SleepBody {
    /// Minutes from now; omit with `end_of_track: false` to cancel.
    minutes: Option<u32>,
    /// Seconds from now (finer than minutes; used by tests).
    seconds: Option<u32>,
    #[serde(default)]
    end_of_track: bool,
}

async fn zone_sleep(State(s): State<AppState>, Path(id): Path<String>, Json(b): Json<SleepBody>) -> ApiResult<Value> {
    let zones = s.zones.clone();
    let secs = b.seconds.or(b.minutes.map(|m| m * 60));
    Ok(Json(json!(blocking(move || zones.set_sleep(&id, secs, b.end_of_track)).await?)))
}

async fn alarms_list(State(s): State<AppState>) -> ApiResult<Value> {
    Ok(Json(json!(crate::alarms::list(&s))))
}

async fn alarm_save(State(s): State<AppState>, Json(a): Json<crate::alarms::Alarm>) -> ApiResult<Value> {
    Ok(Json(json!(crate::alarms::save(&s, a).map_err(|e| ApiError(StatusCode::BAD_REQUEST, e.to_string()))?)))
}

async fn alarm_delete(State(s): State<AppState>, Path(id): Path<String>) -> Result<StatusCode, ApiError> {
    crate::alarms::delete(&s, &id)?;
    Ok(StatusCode::NO_CONTENT)
}

/// Try an alarm now (same as when it goes off).
async fn alarm_test(State(s): State<AppState>, Path(id): Path<String>) -> Result<StatusCode, ApiError> {
    let a = crate::alarms::list(&s).into_iter().find(|a| a.id == id).ok_or_else(|| not_found("alarm"))?;
    let st = s.clone();
    blocking(move || crate::alarms::fire(&st, &a)).await.map_err(|e| ApiError(StatusCode::CONFLICT, e.1))?;
    Ok(StatusCode::ACCEPTED)
}

// ---------- playlists & favourites ----------

/// What someone may do with a playlist (multi-user phase 3). Before there are users: anything.
/// Private playlists are their owner's alone; shared ones others may play; collaborative ones
/// anyone let in may add to, and those who may make playlists may reorder. Owners and admins
/// edit (rename, delete, visibility, reorder anything).
#[derive(Debug, Clone, Copy, serde::Serialize)]
pub(crate) struct PlRights {
    pub(crate) see: bool,
    edit: bool,
    add: bool,
    reorder: bool,
}

pub(crate) fn pl_rights(s: &AppState, who: &crate::auth::Who, p: &crate::library::collections::Playlist) -> PlRights {
    use crate::auth::Who;
    if matches!(who, Who::Open | Who::Key) {
        return PlRights { see: true, edit: true, add: true, reorder: true };
    }
    let settings = s.zones.settings();
    let mine = who.user().is_some_and(|u| p.owner == Some(u.id));
    let may_make = crate::permissions::allowed(settings, who, crate::permissions::Cap::Playlists);
    let see = p.visibility != "private" || mine;
    let edit = see && (mine || who.is_admin());
    let collab = p.visibility == "collaborative";
    PlRights { see, edit, add: see && (edit || collab), reorder: see && (edit || (collab && may_make)) }
}

fn user_names(s: &AppState) -> std::collections::HashMap<i64, String> {
    crate::users::list(s.zones.settings()).unwrap_or_default().into_iter().map(|u| (u.id, u.name)).collect()
}

fn playlist_json(s: &AppState, who: &crate::auth::Who, p: &crate::library::collections::Playlist, names: &std::collections::HashMap<i64, String>) -> Value {
    let r = pl_rights(s, who, p);
    let mut v = json!(p);
    v["owner_name"] = json!(p.owner.and_then(|o| names.get(&o)));
    v["mine"] = json!(who.user().is_some_and(|u| p.owner == Some(u.id)));
    v["can"] = json!(r);
    v
}

/// A playlist someone may see (others' private ones don't exist for them).
pub(crate) fn visible_playlist(s: &AppState, who: &crate::auth::Who, id: i64) -> Result<(crate::library::collections::Playlist, PlRights), ApiError> {
    let p = s.lib.playlists()?.into_iter().find(|p| p.id == id).ok_or_else(|| not_found("playlist"))?;
    let r = pl_rights(s, who, &p);
    if !r.see {
        return Err(not_found("playlist"));
    }
    Ok((p, r))
}

fn pl_refuse(what: &str) -> ApiError {
    ApiError(StatusCode::FORBIDDEN, format!("you may not {what} this playlist"))
}

fn pl_changed(s: &AppState, id: i64) {
    let _ = s.events.send(Event::PlaylistChanged { id });
}

fn pl_gone(e: anyhow::Error) -> ApiError {
    let msg = e.to_string();
    if msg.contains("any more") { ApiError(StatusCode::CONFLICT, msg) } else { e.into() }
}

async fn playlists(State(s): State<AppState>, axum::Extension(who): axum::Extension<crate::auth::Who>) -> ApiResult<Value> {
    let names = user_names(&s);
    let list: Vec<Value> = s.lib.playlists()?.iter().filter(|p| pl_rights(&s, &who, p).see).map(|p| playlist_json(&s, &who, p, &names)).collect();
    Ok(Json(json!(list)))
}

#[derive(Deserialize)]
struct PlaylistCreate {
    name: String,
    #[serde(default)]
    track_ids: Vec<i64>,
    /// Save this zone's queue as the playlist.
    from_zone: Option<String>,
    /// "private", "shared" (default) or "collaborative".
    visibility: Option<String>,
}

/// A zone's queue as library track ids, plus what can't go into a playlist (radio, inputs,
/// streaming tracks), counted by kind ("radio", "input", "tidal", …).
/// What of a zone's queue can go into a playlist, in order (library and Spotify tracks), and
/// what was left out (radio, inputs, …).
fn queue_tracks(s: &AppState, zone: &str) -> Result<(Vec<crate::library::collections::NewEntry>, BTreeMap<String, usize>), ApiError> {
    use crate::library::collections::NewEntry;
    let snap = s.zones.snapshot(zone).ok_or_else(|| not_found("zone"))?;
    let mut ids = Vec::new();
    let mut left_out = BTreeMap::new();
    for q in &snap.queue {
        if let Some(uri) = q.spotify_uri() {
            let t = crate::spotify::webapi::QueueTrack {
                uri: uri.to_string(),
                title: q.title.clone(),
                artist: q.artist.clone(),
                album: q.album.clone(),
                cover: q.art_url.clone(),
                duration_ms: q.duration_ms.max(0) as u64,
                album_id: None,
                artist_id: None,
            };
            ids.push(NewEntry::Spotify(t));
        } else if q.track_id > 0 && s.lib.track(q.track_id)?.is_some() {
            ids.push(NewEntry::Track(q.track_id));
        } else if q.track_id > 0 {
            *left_out.entry("removed".into()).or_insert(0) += 1;
        } else {
            *left_out.entry(q.source.clone().unwrap_or_else(|| if q.is_live() { "radio".into() } else { "other".into() })).or_insert(0) += 1;
        }
    }
    Ok((ids, left_out))
}

async fn playlist_create(State(s): State<AppState>, axum::Extension(who): axum::Extension<crate::auth::Who>, Json(b): Json<PlaylistCreate>) -> ApiResult<Value> {
    crate::permissions::require(s.zones.settings(), &who, crate::permissions::Cap::Playlists)?;
    let ids = b.track_ids;
    let mut left_out = BTreeMap::new();
    let mut from_queue = Vec::new();
    if let Some(z) = b.from_zone {
        let (q, l) = queue_tracks(&s, &z)?;
        if q.is_empty() {
            return Err(ApiError(StatusCode::BAD_REQUEST, "nothing in this queue can go into a playlist".into()));
        }
        from_queue = q;
        left_out = l;
    }
    let owner = who.user().map(|u| u.id);
    let id = s.lib.create_playlist_by(&b.name, &ids, owner, b.visibility.as_deref().unwrap_or("shared")).map_err(|e| ApiError(StatusCode::BAD_REQUEST, e.to_string()))?;
    if !from_queue.is_empty() {
        s.lib.add_entries_by(id, &from_queue, None, owner).map_err(|e| ApiError(StatusCode::BAD_REQUEST, e.to_string()))?;
    }
    let ids_len = ids.len() + from_queue.len();
    pl_changed(&s, id);
    crate::activity::log(&s, &who, "playlist_create", None, Some(id), format!("made the playlist \"{}\"", b.name.trim()));
    Ok(Json(json!({ "id": id, "added": ids_len, "left_out": left_out })))
}

async fn playlist_get(State(s): State<AppState>, axum::Extension(who): axum::Extension<crate::auth::Who>, Path(id): Path<i64>) -> ApiResult<Value> {
    visible_playlist(&s, &who, id)?;
    let (p, entries) = s.lib.playlist_entries(id)?.ok_or_else(|| not_found("playlist"))?;
    let names = user_names(&s);
    let tracks: Vec<Value> = entries
        .iter()
        .map(|e| {
            let mut v = json!(e);
            v["added_by_name"] = json!(e.added_by.and_then(|u| names.get(&u)));
            v["mine"] = json!(who.user().is_some_and(|u| e.added_by == Some(u.id)));
            v
        })
        .collect();
    Ok(Json(json!({ "playlist": playlist_json(&s, &who, &p, &names), "tracks": tracks })))
}

#[derive(Deserialize)]
struct PlaylistPatch {
    name: Option<String>,
    visibility: Option<String>,
}

async fn playlist_rename(State(s): State<AppState>, axum::Extension(who): axum::Extension<crate::auth::Who>, Path(id): Path<i64>, Json(b): Json<PlaylistPatch>) -> Result<StatusCode, ApiError> {
    let (p, r) = visible_playlist(&s, &who, id)?;
    if !r.edit {
        return Err(pl_refuse("change"));
    }
    if let Some(n) = &b.name {
        s.lib.rename_playlist(id, n).map_err(|e| ApiError(StatusCode::BAD_REQUEST, e.to_string()))?;
        crate::activity::log(&s, &who, "playlist_rename", None, Some(id), format!("renamed the playlist \"{}\" to \"{}\"", p.name, n.trim()));
    }
    if let Some(v) = &b.visibility {
        s.lib.set_playlist_visibility(id, v).map_err(|e| ApiError(StatusCode::BAD_REQUEST, e.to_string()))?;
        crate::activity::log(&s, &who, "playlist_visibility", None, Some(id), format!("made the playlist \"{}\" {v}", b.name.as_deref().unwrap_or(&p.name).trim()));
    }
    pl_changed(&s, id);
    Ok(StatusCode::NO_CONTENT)
}

async fn playlist_delete(State(s): State<AppState>, axum::Extension(who): axum::Extension<crate::auth::Who>, Path(id): Path<i64>) -> Result<StatusCode, ApiError> {
    let (p, r) = visible_playlist(&s, &who, id)?;
    if !r.edit {
        return Err(pl_refuse("delete"));
    }
    s.lib.delete_playlist(id)?;
    pl_changed(&s, id);
    crate::activity::log(&s, &who, "playlist_delete", None, None, format!("deleted the playlist \"{}\"", p.name));
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct PlaylistAdd {
    #[serde(default)]
    track_ids: Vec<i64>,
    album_id: Option<i64>,
    /// Spotify tracks as the client has them, or a Spotify album, playlist or track to resolve.
    #[serde(default)]
    spotify_items: Vec<crate::spotify::webapi::QueueTrack>,
    spotify: Option<SpotifyRef>,
    /// Add this zone's queue (its library tracks).
    from_zone: Option<String>,
    position: Option<usize>,
}

async fn playlist_add(State(s): State<AppState>, axum::Extension(who): axum::Extension<crate::auth::Who>, Path(id): Path<i64>, Json(b): Json<PlaylistAdd>) -> ApiResult<Value> {
    let (p, r) = visible_playlist(&s, &who, id)?;
    if !r.add {
        return Err(pl_refuse("add to"));
    }
    let mut ids = b.track_ids;
    let left_out: BTreeMap<String, usize> = BTreeMap::new();
    if let Some(a) = b.album_id {
        ids.extend(s.lib.album_tracks(a)?.iter().map(|t| t.id));
    }
    if let Some(z) = b.from_zone {
        let (q, l) = queue_tracks(&s, &z)?;
        if q.is_empty() {
            return Err(ApiError(StatusCode::BAD_REQUEST, "nothing in this queue can go into a playlist".into()));
        }
        // the queue in its order, Spotify tracks included
        let n = q.len();
        s.lib.add_entries_by(id, &q, b.position, who.user().map(|u| u.id)).map_err(|e| ApiError(StatusCode::BAD_REQUEST, e.to_string()))?;
        pl_changed(&s, id);
        crate::activity::log(&s, &who, "playlist_add", None, Some(id), format!("added a zone's queue to the playlist \"{}\"", p.name));
        return Ok(Json(json!({ "added": n, "left_out": l })));
    }
    let mut sp: Vec<crate::spotify::webapi::QueueTrack> = b.spotify_items.into_iter().filter_map(|t| t.checked()).collect();
    if let Some(r) = b.spotify {
        sp.extend(resolve_spotify(&s, r).await?);
    }
    if ids.is_empty() && sp.is_empty() {
        return Err(ApiError(StatusCode::BAD_REQUEST, "nothing to add".into()));
    }
    let by = who.user().map(|u| u.id);
    if !ids.is_empty() {
        s.lib.add_to_playlist_by(id, &ids, b.position, by).map_err(|e| ApiError(StatusCode::BAD_REQUEST, e.to_string()))?;
    }
    if !sp.is_empty() {
        // after the library tracks added with them (at `position`, or the end)
        let at = b.position.map(|p| p + ids.len());
        s.lib.add_spotify_to_playlist_by(id, &sp, at, by).map_err(|e| ApiError(StatusCode::BAD_REQUEST, e.to_string()))?;
    }
    pl_changed(&s, id);
    let mut items: Vec<QueueItem> = s.lib.tracks_by_ids(&ids).unwrap_or_default().into_iter().map(Into::into).collect();
    let added = ids.len() + sp.len();
    items.extend(sp.into_iter().map(spotify_item));
    crate::activity::log(&s, &who, "playlist_add", None, Some(id), format!("added {} to the playlist \"{}\"", crate::activity::what(&items), p.name));
    Ok(Json(json!({ "added": added, "left_out": left_out })))
}

/// The old way, by position (kept for older clients): for those who may reorder the playlist.
async fn playlist_remove(State(s): State<AppState>, axum::Extension(who): axum::Extension<crate::auth::Who>, Path((id, index)): Path<(i64, usize)>) -> Result<StatusCode, ApiError> {
    let (_, r) = visible_playlist(&s, &who, id)?;
    if !r.reorder {
        return Err(pl_refuse("change"));
    }
    s.lib.remove_from_playlist(id, index).map_err(|e| ApiError(StatusCode::BAD_REQUEST, e.to_string()))?;
    pl_changed(&s, id);
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct MoveBody {
    from: usize,
    to: usize,
}

async fn playlist_move(State(s): State<AppState>, axum::Extension(who): axum::Extension<crate::auth::Who>, Path(id): Path<i64>, Json(b): Json<MoveBody>) -> Result<StatusCode, ApiError> {
    let (_, r) = visible_playlist(&s, &who, id)?;
    if !r.reorder {
        return Err(pl_refuse("reorder"));
    }
    s.lib.move_in_playlist(id, b.from, b.to).map_err(|e| ApiError(StatusCode::BAD_REQUEST, e.to_string()))?;
    pl_changed(&s, id);
    Ok(StatusCode::NO_CONTENT)
}

/// An entry may be changed by those who may reorder the playlist, or by whoever added it (if
/// they may still add to it).
fn entry_rights(s: &AppState, who: &crate::auth::Who, id: i64, uid: i64) -> Result<(), ApiError> {
    let (_, r) = visible_playlist(s, who, id)?;
    let e = s.lib.playlist_entry(id, uid)?.ok_or_else(|| ApiError(StatusCode::CONFLICT, crate::library::collections::GONE.into()))?;
    let mine = who.user().is_some_and(|u| e.added_by == Some(u.id));
    if r.reorder || (mine && r.add) { Ok(()) } else { Err(pl_refuse("change entries others added to")) }
}

async fn playlist_entry_remove(State(s): State<AppState>, axum::Extension(who): axum::Extension<crate::auth::Who>, Path((id, uid)): Path<(i64, i64)>) -> Result<StatusCode, ApiError> {
    entry_rights(&s, &who, id, uid)?;
    let title = playlist_entry_title(&s, id, uid);
    s.lib.remove_entry(id, uid).map_err(pl_gone)?;
    pl_changed(&s, id);
    crate::activity::log(&s, &who, "playlist_remove", None, Some(id), format!("removed {title} from the playlist \"{}\"", playlist_name(&s, id)));
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct EntryMove {
    uid: i64,
    after: Option<i64>,
}

async fn playlist_entry_move(State(s): State<AppState>, axum::Extension(who): axum::Extension<crate::auth::Who>, Path(id): Path<i64>, Json(b): Json<EntryMove>) -> Result<StatusCode, ApiError> {
    entry_rights(&s, &who, id, b.uid)?;
    s.lib.move_entry(id, b.uid, b.after).map_err(pl_gone)?;
    pl_changed(&s, id);
    let title = playlist_entry_title(&s, id, b.uid);
    crate::activity::log(&s, &who, "playlist_move", None, Some(id), format!("moved {title} in the playlist \"{}\"", playlist_name(&s, id)));
    Ok(StatusCode::NO_CONTENT)
}

/// For the activity feed: an entry's track ("\"Sunrise\" by Test Band"), a playlist's name.
fn playlist_entry_title(s: &AppState, id: i64, uid: i64) -> String {
    s.lib
        .playlist_entries(id)
        .ok()
        .flatten()
        .and_then(|(_, es)| es.into_iter().find(|e| e.entry == uid))
        .map(|e| format!("\"{}\" by {}", e.track.title, e.track.artist))
        .unwrap_or_else(|| "a track".into())
}

fn playlist_name(s: &AppState, id: i64) -> String {
    s.lib.playlists().ok().and_then(|ps| ps.into_iter().find(|p| p.id == id)).map(|p| p.name).unwrap_or_default()
}

/// Whose favourites: a person's own; guests, devices and servers without accounts share the
/// household's (0).
fn fav_user(who: &crate::auth::Who) -> i64 {
    who.user().map_or(0, |u| u.id)
}

async fn favorites(State(s): State<AppState>, axum::Extension(who): axum::Extension<crate::auth::Who>) -> ApiResult<Value> {
    Ok(Json(json!(s.lib.favorites_of(fav_user(&who))?)))
}

/// "For you" on the start page (see `library::foryou`): a person's own, the household's for
/// guests.
async fn for_you(State(s): State<AppState>, axum::Extension(who): axum::Extension<crate::auth::Who>) -> ApiResult<Value> {
    let lib = s.lib.clone();
    let user = who.user().map(|u| u.id);
    Ok(Json(json!(blocking(move || lib.for_you(user)).await?)))
}

#[derive(Deserialize)]
struct FavoriteBody {
    kind: String,
    #[serde(default)]
    id: i64,
    /// `kind: "spotify"`: the track (uri, title, artist, album, cover, duration_ms).
    item: Option<crate::spotify::webapi::QueueTrack>,
    /// `kind: "spotify"`: take it out of the favourites instead (its uri in `item`).
    #[serde(default)]
    remove: bool,
}

async fn favorite_add(State(s): State<AppState>, axum::Extension(who): axum::Extension<crate::auth::Who>, Json(b): Json<FavoriteBody>) -> Result<StatusCode, ApiError> {
    if b.kind == "spotify" {
        let t = b.item.and_then(|t| t.checked()).ok_or_else(|| ApiError(StatusCode::BAD_REQUEST, "a Spotify track is needed".into()))?;
        s.lib.set_spotify_favorite_of(fav_user(&who), &t, !b.remove).map_err(|e| ApiError(StatusCode::BAD_REQUEST, e.to_string()))?;
        return Ok(StatusCode::NO_CONTENT);
    }
    s.lib.set_favorite_of(fav_user(&who), &b.kind, b.id, true).map_err(|e| ApiError(StatusCode::BAD_REQUEST, e.to_string()))?;
    Ok(StatusCode::NO_CONTENT)
}

async fn favorite_remove(State(s): State<AppState>, axum::Extension(who): axum::Extension<crate::auth::Who>, Path((kind, id)): Path<(String, i64)>) -> Result<StatusCode, ApiError> {
    s.lib.set_favorite_of(fav_user(&who), &kind, id, false).map_err(|e| ApiError(StatusCode::BAD_REQUEST, e.to_string()))?;
    Ok(StatusCode::NO_CONTENT)
}

// ---------- tags ----------

async fn tags_list(State(s): State<AppState>) -> ApiResult<Value> {
    Ok(Json(json!(s.lib.tags()?)))
}

#[derive(Deserialize)]
struct TagBody {
    name: Option<String>,
    category_id: Option<i64>,
    position: Option<i64>,
    /// "#rrggbb", or null to clear (PATCH).
    #[serde(default, deserialize_with = "double_option")]
    color: Option<Option<String>>,
    /// Tags: an icon id, or null to clear.
    #[serde(default, deserialize_with = "double_option")]
    icon: Option<Option<String>>,
    /// Tags: the description, or null to clear.
    #[serde(default, deserialize_with = "double_option")]
    description: Option<Option<String>>,
    /// Tags: named links (an empty list clears).
    links: Option<Vec<crate::library::tags::TagLink>>,
}

fn double_option<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<Option<String>>, D::Error> {
    Ok(Some(Option::<String>::deserialize(d)?))
}

async fn tag_create(State(s): State<AppState>, Json(b): Json<TagBody>) -> ApiResult<Value> {
    let id = s.lib.create_tag(b.name.as_deref().unwrap_or(""), b.category_id, b.color.flatten().as_deref())?;
    Ok(Json(json!(s.lib.tag(id)?)))
}

async fn categories_list(State(s): State<AppState>) -> ApiResult<Value> {
    Ok(Json(json!(s.lib.tag_categories()?)))
}

async fn category_create(State(s): State<AppState>, Json(b): Json<TagBody>) -> ApiResult<Value> {
    let id = s.lib.create_category(b.name.as_deref().unwrap_or(""), b.color.flatten().as_deref())?;
    Ok(Json(json!(s.lib.tag_categories()?.into_iter().find(|c| c.id == id))))
}

async fn category_update(State(s): State<AppState>, Path(id): Path<i64>, Json(b): Json<TagBody>) -> ApiResult<Value> {
    let color = b.color.as_ref().map(|c| c.as_deref());
    s.lib.update_category(id, b.name.as_deref(), color, b.position)?;
    Ok(Json(json!(s.lib.tag_categories()?.into_iter().find(|c| c.id == id))))
}

async fn category_delete(State(s): State<AppState>, Path(id): Path<i64>) -> Result<StatusCode, ApiError> {
    s.lib.delete_category(id)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn tag_get(State(s): State<AppState>, Path(id): Path<i64>) -> ApiResult<Value> {
    Ok(Json(json!(s.lib.tag_items(id)?.ok_or_else(|| not_found("tag"))?)))
}

async fn tag_update(State(s): State<AppState>, Path(id): Path<i64>, Json(b): Json<TagBody>) -> ApiResult<Value> {
    let color = b.color.as_ref().map(|c| c.as_deref());
    if b.name.is_some() || b.color.is_some() || b.category_id.is_some() {
        s.lib.update_tag(id, b.name.as_deref(), color, b.category_id)?;
    }
    if b.icon.is_some() || b.description.is_some() || b.links.is_some() {
        s.lib.update_tag_extras(id, b.icon.as_ref().map(|i| i.as_deref()), b.description.as_ref().map(|d| d.as_deref()), b.links.as_deref())?;
    }
    Ok(Json(json!(s.lib.tag(id)?)))
}

/// A tag's picture (JPEG, PNG or WebP; the web app scales it down before uploading).
async fn tag_image(State(s): State<AppState>, Path(id): Path<i64>, headers: axum::http::HeaderMap) -> Result<Response, ApiError> {
    let lib = s.lib.clone();
    let (data, mime, at) = blocking(move || lib.tag_image(id)).await?.ok_or_else(|| not_found("picture"))?;
    let etag = format!("\"tag-{id}-{at}\"");
    if headers.get(header::IF_NONE_MATCH).and_then(|v| v.to_str().ok()) == Some(etag.as_str()) {
        return Ok(StatusCode::NOT_MODIFIED.into_response());
    }
    Ok(([(header::CONTENT_TYPE, mime), (header::ETAG, etag), (header::CACHE_CONTROL, "no-cache".into())], data).into_response())
}

async fn tag_image_put(State(s): State<AppState>, Path(id): Path<i64>, body: axum::body::Bytes) -> ApiResult<Value> {
    let lib = s.lib.clone();
    blocking(move || lib.set_tag_image(id, &body).map(|_| ())).await?;
    Ok(Json(json!(s.lib.tag(id)?)))
}

async fn tag_image_delete(State(s): State<AppState>, Path(id): Path<i64>) -> Result<StatusCode, ApiError> {
    let lib = s.lib.clone();
    if blocking(move || lib.delete_tag_image(id)).await? { Ok(StatusCode::NO_CONTENT) } else { Err(not_found("picture")) }
}

async fn tag_delete(State(s): State<AppState>, Path(id): Path<i64>) -> Result<StatusCode, ApiError> {
    s.lib.delete_tag(id)?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct MergeBody {
    into: i64,
}

async fn tag_merge(State(s): State<AppState>, Path(id): Path<i64>, Json(b): Json<MergeBody>) -> ApiResult<Value> {
    s.lib.merge_tags(id, b.into)?;
    Ok(Json(json!(s.lib.tag(b.into)?)))
}

async fn item_tags(State(s): State<AppState>, Path((kind, id)): Path<(String, i64)>) -> ApiResult<Value> {
    Ok(Json(json!(s.lib.item_tags(&kind, id)?)))
}

async fn item_tag_add(State(s): State<AppState>, Path((kind, id)): Path<(String, i64)>, Json(b): Json<crate::library::tags::TagRef>) -> ApiResult<Value> {
    s.lib.tag_item(&kind, id, &b)?;
    Ok(Json(json!(s.lib.item_tags(&kind, id)?)))
}

async fn item_tag_remove(State(s): State<AppState>, Path((kind, id, tag)): Path<(String, i64, i64)>) -> ApiResult<Value> {
    s.lib.untag_item(&kind, id, tag)?;
    Ok(Json(json!(s.lib.item_tags(&kind, id)?)))
}

/// One artist: name, how many albums they're on, and their songs on other people's albums
/// (for artists who only appear on compilations, the page has nothing else to show).
async fn artist_get(State(s): State<AppState>, Path(id): Path<i64>) -> ApiResult<Value> {
    let a = s.lib.artists(None)?.into_iter().find(|a| a.id == id).ok_or_else(|| not_found("artist"))?;
    let tracks = s.lib.artist_tracks_elsewhere(id)?;
    Ok(Json(json!({ "id": a.id, "name": a.name, "album_count": a.album_count, "tracks": tracks })))
}

async fn artist_appearances(State(s): State<AppState>, Path(id): Path<i64>) -> ApiResult<Value> {
    Ok(Json(json!(s.lib.appearances(id)?)))
}

async fn album_details(State(s): State<AppState>, Path(id): Path<i64>) -> ApiResult<Value> {
    let lib = s.lib.clone();
    let album = s.lib.album(id)?.ok_or_else(|| not_found("album"))?;
    let details = blocking(move || lib.album_details(id)).await?;
    Ok(Json(json!({ "album": album, "details": details, "online_info": s.online_info })))
}

async fn track_details(State(s): State<AppState>, Path(id): Path<i64>) -> ApiResult<Value> {
    let lib = s.lib.clone();
    let track = s.lib.track(id)?.ok_or_else(|| not_found("track"))?;
    let details = blocking(move || lib.track_details(id)).await?;
    let analysis = s.lib.track_analysis(id)?;
    let origin = s.lib.track_origin(id)?;
    Ok(Json(json!({ "track": track, "details": details, "analysis": analysis, "origin": origin })))
}

/// The track's waveform (2001 bytes: version, 1000 peaks, 1000 brightness values), cached by
/// the browser; 404 until the track has been analysed.
async fn track_waveform(State(s): State<AppState>, Path(id): Path<i64>, headers: axum::http::HeaderMap) -> Result<Response, ApiError> {
    let (data, tag) = s.lib.track_waveform(id)?.ok_or_else(|| not_found("waveform"))?;
    let etag = format!("\"{tag}\"");
    if headers.get(header::IF_NONE_MATCH).and_then(|v| v.to_str().ok()) == Some(etag.as_str()) {
        return Ok(StatusCode::NOT_MODIFIED.into_response());
    }
    Ok(([(header::CONTENT_TYPE, "application/octet-stream".to_string()), (header::ETAG, etag), (header::CACHE_CONTROL, "private, max-age=86400".to_string())], data).into_response())
}

#[derive(Deserialize)]
struct LangQuery {
    lang: Option<String>,
}

fn info_disabled() -> ApiError {
    ApiError(StatusCode::FORBIDDEN, "online information is turned off (online_info in hearth.toml)".into())
}

async fn album_info(State(s): State<AppState>, Path(id): Path<i64>, Query(q): Query<LangQuery>) -> ApiResult<Value> {
    if !s.online_info {
        return Err(info_disabled());
    }
    let lib = s.lib.clone();
    let lang = crate::info::lang(q.lang.as_deref());
    Ok(Json(blocking(move || crate::info::album_info(&lib, id, &lang)).await?))
}

async fn artist_info(State(s): State<AppState>, Path(id): Path<i64>, Query(q): Query<LangQuery>) -> ApiResult<Value> {
    if !s.online_info {
        return Err(info_disabled());
    }
    let name = s.lib.artist_name(id)?.ok_or_else(|| not_found("artist"))?;
    let lib = s.lib.clone();
    let lang = crate::info::lang(q.lang.as_deref());
    Ok(Json(blocking(move || crate::info::artist_info(&lib, &name, &lang)).await?))
}

async fn artist_news(State(s): State<AppState>, Path(id): Path<i64>, Query(q): Query<LangQuery>) -> ApiResult<Value> {
    if !s.online_info {
        return Err(info_disabled());
    }
    let name = s.lib.artist_name(id)?.ok_or_else(|| not_found("artist"))?;
    let lib = s.lib.clone();
    let lang = crate::info::lang(q.lang.as_deref());
    let headlines = s.artist_news;
    Ok(Json(blocking(move || crate::info::artist_news(&lib, &name, &lang, headlines)).await?))
}

async fn search(State(s): State<AppState>, Query(q): Query<ListQuery>) -> ApiResult<Value> {
    let text = q.q.unwrap_or_default();
    if text.trim().is_empty() {
        return Ok(Json(json!({ "artists": [], "albums": [], "tracks": [] })));
    }
    // `plugins_only=1`: just the plugins' results (the web app's search page has the library's
    // from `/api/query` already)
    let mut v = if q.plugins_only.unwrap_or(false) {
        json!({ "artists": [], "albums": [], "tracks": [], "plugins": [] })
    } else {
        json!({
            "artists": s.lib.artists(Some(&text))?,
            "albums": s.lib.albums(None, Some(&text))?,
            "tracks": s.lib.search_tracks(&text, q.limit.unwrap_or(100))?,
        })
    };
    // plugins (phase 5) add results of their own, under their names
    if crate::hooks::has("search") {
        let query = text.clone();
        let names: std::collections::HashMap<String, String> =
            s.plugins.as_ref().map(|p| p.list().into_iter().filter_map(|m| Some((m["id"].as_str()?.to_string(), m["name"].as_str()?.to_string()))).collect()).unwrap_or_default();
        let extra = tokio::task::spawn_blocking(move || {
            crate::hooks::plugins_with("search")
                .into_iter()
                .filter_map(|p| {
                    let answer = crate::hooks::call(&p, "search", &json!({ "query": query }))?;
                    let results: Vec<Value> = answer["results"]
                        .as_array()?
                        .iter()
                        .take(20)
                        .map(|r| {
                            let t = |k: &str| r[k].as_str().unwrap_or("").chars().take(200).collect::<String>();
                            let url = t("url");
                            // links only to web pages or inside the app
                            let url = if url.starts_with("https://") || url.starts_with("http://") || url.starts_with("#/") { url } else { String::new() };
                            json!({ "title": t("title"), "subtitle": t("subtitle"), "url": url })
                        })
                        .filter(|r| !r["title"].as_str().unwrap_or("").is_empty())
                        .collect();
                    let name = names.get(&p).cloned().unwrap_or_else(|| p.clone());
                    (!results.is_empty()).then(|| json!({ "plugin": p, "name": name, "results": results }))
                })
                .collect::<Vec<_>>()
        })
        .await
        .unwrap_or_default();
        v["plugins"] = json!(extra);
    }
    Ok(Json(v))
}

/// Advanced search (`library::query`). Plain words keep the simple search's artist/album lists.
async fn query(State(s): State<AppState>, axum::Extension(who): axum::Extension<crate::auth::Who>, Query(q): Query<ListQuery>) -> ApiResult<Value> {
    let text = q.q.unwrap_or_default();
    let fav = match (&who, q.fav_of) {
        (crate::auth::Who::Device { label, .. }, Some(u)) if label.starts_with("plugin ") => u,
        _ => fav_user(&who),
    };
    match s.lib.run_query_for(&text, q.limit.unwrap_or(300).min(2000), fav)? {
        Ok(mut r) => {
            if r.plain && !text.trim().is_empty() {
                r.artists = s.lib.artists(Some(text.trim()))?;
                let mut albums = s.lib.albums(None, Some(text.trim()))?;
                for a in r.albums.drain(..) {
                    if !albums.iter().any(|x| x.id == a.id) {
                        albums.push(a);
                    }
                }
                r.total_albums = albums.len() as i64;
                r.albums = albums;
            }
            Ok(Json(json!(r)))
        }
        // Shown inline under the search box, so not an HTTP error.
        Err(e) => Ok(Json(json!({ "error": e.message, "at": e.at }))),
    }
}

async fn outputs(State(s): State<AppState>) -> ApiResult<Value> {
    Ok(Json(json!(s.zones.output_entries())))
}

#[derive(Deserialize)]
struct EnabledBody {
    enabled: bool,
}

async fn output_enabled(State(s): State<AppState>, Path(id): Path<String>, Json(b): Json<EnabledBody>) -> ApiResult<Value> {
    let zones = s.zones.clone();
    let id2 = id.clone();
    tokio::task::spawn_blocking(move || zones.set_enabled(&id2, b.enabled)).await.map_err(|e| ApiError(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))??;
    let entry = s.zones.output_entries().into_iter().find(|e| e.info.id == id).ok_or_else(|| not_found("output"))?;
    Ok(Json(json!(entry)))
}

async fn output_eq_get(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult<Value> {
    let out = s.zones.output(&id).ok_or_else(|| not_found("output"))?;
    Ok(Json(json!({ "eq": out.eq().map(|e| (*e).clone()), "max_bands": crate::eq::MAX_BANDS })))
}

// ---------- own EQ presets ----------
async fn eq_presets(State(s): State<AppState>) -> ApiResult<Value> {
    Ok(Json(json!(s.zones.settings().eq_presets())))
}

async fn eq_preset_get(State(s): State<AppState>, Path(id): Path<i64>) -> ApiResult<Value> {
    Ok(Json(json!(s.zones.settings().eq_preset(id).ok_or_else(|| not_found("preset"))?)))
}

#[derive(Deserialize)]
struct PresetBody {
    name: Option<String>,
    eq: Option<crate::eq::EqSettings>,
}

fn presets_changed(s: &AppState) {
    crate::eqassign::bump();
    let _ = s.events.send(Event::EqPresetsChanged);
}

// ---------- EQ per album/track and speaker ----------
#[derive(Deserialize)]
struct AssignQuery {
    album_id: Option<i64>,
    track_id: Option<i64>,
    output_id: Option<String>,
    /// "me" (your own) or "everyone" (the household's; admins).
    #[serde(rename = "for")]
    for_whom: Option<String>,
    /// Whose item (for what applies to a track): a user id.
    user: Option<i64>,
}

/// Whose assignment a change is about (multi-user phase 9): "everyone" (the household's, for
/// those who may change settings) or "me" (your own; for people who may set their own EQ).
/// Without a choice: the household's for those who may change settings, else your own.
fn eq_owner(s: &AppState, who: &crate::auth::Who, choice: Option<&str>) -> Result<Option<i64>, ApiError> {
    use crate::permissions::{Cap, allowed, require};
    let settings = s.zones.settings();
    let me = who.user().map(|u| u.id);
    let everyone = match choice {
        Some("everyone") => true,
        Some("me") => false,
        None => allowed(settings, who, Cap::Settings) || me.is_none(),
        Some(_) => return Err(ApiError(StatusCode::BAD_REQUEST, "for: me or everyone".into())),
    };
    if everyone {
        require(settings, who, Cap::Settings)?;
        return Ok(None);
    }
    let me = me.ok_or_else(|| ApiError(StatusCode::FORBIDDEN, "log in to set your own EQ".into()))?;
    require(settings, who, Cap::OwnEq)?;
    Ok(Some(me))
}

fn assign_err(e: anyhow::Error) -> ApiError {
    let m = e.to_string();
    if m.starts_with("no such") { ApiError(StatusCode::NOT_FOUND, m) } else { ApiError(StatusCode::BAD_REQUEST, m) }
}

/// An album's or track's EQ on every speaker that has one: the household's and your own.
async fn eq_assignments(Query(q): Query<AssignQuery>, axum::Extension(who): axum::Extension<crate::auth::Who>) -> ApiResult<Value> {
    let (kind, id) = match (q.album_id, q.track_id) {
        (Some(a), None) => ("album", a),
        (None, Some(t)) => ("track", t),
        _ => return Err(ApiError(StatusCode::BAD_REQUEST, "name either an album or a track".into())),
    };
    let me = who.user().map(|u| u.id);
    let list = blocking(move || crate::eqassign::list(kind, id, me)).await.map_err(|e| ApiError(e.0, e.1))?;
    Ok(Json(json!(list)))
}

#[derive(Deserialize)]
struct SetAssign {
    #[serde(flatten)]
    body: crate::eqassign::SetBody,
    #[serde(rename = "for")]
    for_whom: Option<String>,
}

async fn eq_assignment_set(State(s): State<AppState>, axum::Extension(who): axum::Extension<crate::auth::Who>, Json(b): Json<SetAssign>) -> ApiResult<Value> {
    let owner = eq_owner(&s, &who, b.for_whom.as_deref())?;
    let b = b.body;
    let a = tokio::task::spawn_blocking(move || crate::eqassign::set(b, owner)).await.map_err(|e| ApiError(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?.map_err(assign_err)?;
    let _ = s.events.send(Event::EqAssignmentsChanged);
    Ok(Json(json!(a)))
}

async fn eq_assignment_delete(State(s): State<AppState>, axum::Extension(who): axum::Extension<crate::auth::Who>, Query(q): Query<AssignQuery>) -> Result<StatusCode, ApiError> {
    let owner = eq_owner(&s, &who, q.for_whom.as_deref())?;
    let out = q.output_id.clone().unwrap_or_default();
    let removed = tokio::task::spawn_blocking(move || crate::eqassign::remove(q.album_id, q.track_id, &out, owner))
        .await
        .map_err(|e| ApiError(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
        .map_err(assign_err)?;
    if !removed {
        return Err(not_found("EQ for that speaker"));
    }
    let _ = s.events.send(Event::EqAssignmentsChanged);
    Ok(StatusCode::NO_CONTENT)
}

/// What applies to a track on each speaker, when `user` queued it (theirs first, then the
/// household's; the track's own EQ, else its album's).
async fn eq_for_track(Path(id): Path<i64>, Query(q): Query<AssignQuery>) -> ApiResult<Value> {
    let user = q.user;
    let list = tokio::task::spawn_blocking(move || crate::eqassign::for_track(id, user)).await.map_err(|e| ApiError(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?.map_err(assign_err)?;
    Ok(Json(json!(
        list.into_iter()
            .map(|(o, e)| {
                let mut v = json!(e);
                v["output_id"] = json!(o);
                v
            })
            .collect::<Vec<_>>()
    )))
}

async fn eq_preset_create(State(s): State<AppState>, Json(b): Json<PresetBody>) -> ApiResult<Value> {
    let eq = b.eq.ok_or_else(|| ApiError(StatusCode::BAD_REQUEST, "a preset needs its EQ".into()))?;
    let p = s.zones.settings().create_eq_preset(b.name.as_deref().unwrap_or(""), eq).map_err(|e| ApiError(StatusCode::BAD_REQUEST, e.to_string()))?;
    presets_changed(&s);
    Ok(Json(json!(p)))
}

async fn eq_preset_update(State(s): State<AppState>, Path(id): Path<i64>, Json(b): Json<PresetBody>) -> ApiResult<Value> {
    let p = s.zones.settings().update_eq_preset(id, b.name.as_deref(), b.eq).map_err(|e| ApiError(StatusCode::BAD_REQUEST, e.to_string()))?.ok_or_else(|| not_found("preset"))?;
    crate::eqassign::sync_preset(p.id, &p.eq, &p.name);
    presets_changed(&s);
    Ok(Json(json!(p)))
}

async fn eq_preset_delete(State(s): State<AppState>, Path(id): Path<i64>) -> Result<StatusCode, ApiError> {
    if !s.zones.settings().delete_eq_preset(id).map_err(|e| ApiError(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))? {
        return Err(not_found("preset"));
    }
    presets_changed(&s);
    Ok(StatusCode::NO_CONTENT)
}

async fn output_eq_put(State(s): State<AppState>, Path(id): Path<String>, Json(eq): Json<crate::eq::EqSettings>) -> ApiResult<Value> {
    let zones = s.zones.clone();
    let id2 = id.clone();
    tokio::task::spawn_blocking(move || zones.set_eq(&id2, Some(eq)))
        .await
        .map_err(|e| ApiError(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
        .map_err(|e| ApiError(StatusCode::BAD_REQUEST, e.to_string()))?;
    output_eq_get(State(s), Path(id)).await
}

async fn output_eq_delete(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult<Value> {
    let zones = s.zones.clone();
    let id2 = id.clone();
    tokio::task::spawn_blocking(move || zones.set_eq(&id2, None))
        .await
        .map_err(|e| ApiError(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
        .map_err(|e| ApiError(StatusCode::BAD_REQUEST, e.to_string()))?;
    output_eq_get(State(s), Path(id)).await
}

/// An output's room correction and speaker setup, with what follows from it: the headroom it
/// applies, the delay it adds (counted by group sync) and how often the output clipped.
/// A speaker's buffer setting (playback fine-tuning plan): mode, what it means in ms, the
/// reaction time, Auto's state.
async fn output_buffer_get(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult<Value> {
    let out = s.zones.output(&id).ok_or_else(|| ApiError(StatusCode::NOT_FOUND, format!("no such output: {id}")))?;
    Ok(Json(crate::buffering::describe(&out)))
}

#[derive(Deserialize)]
struct BufferBody {
    mode: crate::buffering::Mode,
    #[serde(default)]
    ms: Option<u64>,
}

async fn output_buffer_put(State(s): State<AppState>, Path(id): Path<String>, Json(b): Json<BufferBody>) -> ApiResult<Value> {
    let out = s.zones.output(&id).ok_or_else(|| ApiError(StatusCode::NOT_FOUND, format!("no such output: {id}")))?;
    if b.mode == crate::buffering::Mode::Custom && b.ms.is_none() {
        return Err(ApiError(StatusCode::BAD_REQUEST, "custom needs ms".into()));
    }
    crate::buffering::set(&id, b.mode, b.ms);
    let _ = s.events.send(Event::OutputsChanged);
    Ok(Json(crate::buffering::describe(&out)))
}

async fn output_correction_get(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult<Value> {
    let out = s.zones.output(&id).ok_or_else(|| ApiError(StatusCode::NOT_FOUND, format!("no such output: {id}")))?;
    let c = out.correction();
    let stages: Vec<Value> = crate::correction::STAGES
        .iter()
        .map(|d| json!({ "id": d.id, "slot": format!("{:?}", d.slot).to_lowercase(), "active": c.as_deref().is_some_and(|c| c.enabled && (d.build)(c, 48_000, 2).is_some()) }))
        .collect();
    Ok(Json(json!({
        "correction": c.as_deref().cloned(),
        "active": c.as_deref().is_some_and(|c| c.is_active()),
        "headroom_db": c.as_deref().map_or(0.0, |c| if c.enabled { c.headroom_db(48_000.0) } else { 0.0 }),
        "latency_ms": out.correction_latency_ns() as f64 / 1e6,
        "clips": out.clips(),
        "stages": stages,
        "max_bands_per_channel": crate::correction::MAX_PEQ_PER_CHANNEL,
        "fir_max_taps": crate::correction::fir::MAX_TAPS,
        "test_tone": { "max_level_db": crate::correction::testtone::MAX_LEVEL_DB, "default_level_db": crate::correction::testtone::DEFAULT_LEVEL_DB, "max_seconds": crate::correction::testtone::MAX_SECONDS },
        "channels": 2,
    })))
}

/// Pink noise on one speaker for setting levels, within the core's limits (confirmed level,
/// at most −20 dBFS, at most 30 s, alone in an idle zone): see `crate::correction::testtone`.
async fn output_test_tone(State(s): State<AppState>, Path(id): Path<String>, Json(r): Json<crate::correction::testtone::Request>) -> ApiResult<Value> {
    let zones = s.zones.clone();
    let id2 = id.clone();
    tokio::task::spawn_blocking(move || crate::correction::testtone::start(&zones, &id2, &r))
        .await
        .map_err(|e| ApiError(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
        .map_err(|e| ApiError(StatusCode::BAD_REQUEST, e.to_string()))?;
    Ok(Json(json!({ "playing": true, "max_level_db": crate::correction::testtone::MAX_LEVEL_DB })))
}

async fn output_test_tone_stop(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult<Value> {
    let zones = s.zones.clone();
    let stopped = tokio::task::spawn_blocking(move || crate::correction::testtone::stop(&zones, &id))
        .await
        .map_err(|e| ApiError(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
        .map_err(|e| ApiError(StatusCode::BAD_REQUEST, e.to_string()))?;
    Ok(Json(json!({ "stopped": stopped })))
}

/// Upload an impulse response (WAV/FLAC; the file name in `x-filename`) as the speaker's
/// convolution filter. Refused when it would take more than a quarter of a CPU core here.
async fn output_fir_put(State(s): State<AppState>, Path(id): Path<String>, headers: axum::http::HeaderMap, body: axum::body::Bytes) -> ApiResult<Value> {
    let name = headers.get("x-filename").and_then(|v| v.to_str().ok()).unwrap_or("filter.wav").to_string();
    let zones = s.zones.clone();
    let id2 = id.clone();
    tokio::task::spawn_blocking(move || crate::correction::fir::install(&zones, &id2, &name, &body))
        .await
        .map_err(|e| ApiError(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
        .map_err(|e| ApiError(StatusCode::BAD_REQUEST, e.to_string()))?;
    output_correction_get(State(s), Path(id)).await
}

async fn output_fir_delete(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult<Value> {
    let zones = s.zones.clone();
    let id2 = id.clone();
    tokio::task::spawn_blocking(move || -> anyhow::Result<()> {
        let out = zones.output(&id2).ok_or_else(|| anyhow::anyhow!("no such output: {id2}"))?;
        let Some(c) = out.correction() else { return Ok(()) };
        let mut c = (*c).clone();
        c.fir = None;
        zones.set_correction(&id2, Some(c))
    })
    .await
    .map_err(|e| ApiError(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
    .map_err(|e| ApiError(StatusCode::BAD_REQUEST, e.to_string()))?;
    output_correction_get(State(s), Path(id)).await
}

async fn output_correction_put(State(s): State<AppState>, Path(id): Path<String>, Json(c): Json<crate::correction::Correction>) -> ApiResult<Value> {
    let zones = s.zones.clone();
    let id2 = id.clone();
    tokio::task::spawn_blocking(move || zones.set_correction(&id2, Some(c)))
        .await
        .map_err(|e| ApiError(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
        .map_err(|e| ApiError(StatusCode::BAD_REQUEST, e.to_string()))?;
    output_correction_get(State(s), Path(id)).await
}

async fn output_correction_delete(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult<Value> {
    let zones = s.zones.clone();
    let id2 = id.clone();
    tokio::task::spawn_blocking(move || zones.set_correction(&id2, None))
        .await
        .map_err(|e| ApiError(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
        .map_err(|e| ApiError(StatusCode::BAD_REQUEST, e.to_string()))?;
    output_correction_get(State(s), Path(id)).await
}

/// The web app as a speaker: the Hearth endpoint protocol over a WebSocket, one binary message
/// per frame without the length prefix (see `proto`). The session already authorised the
/// browser, so the Hello's access key isn't checked here.
async fn browser_endpoint(State(s): State<AppState>, upgrade: WebSocketUpgrade) -> Response {
    upgrade.max_message_size(1 << 20).on_upgrade(move |socket| browser_endpoint_session(s, socket))
}

async fn browser_endpoint_session(s: AppState, mut socket: WebSocket) {
    use crate::proto::{self, Msg};
    use std::time::Duration;
    let first = tokio::time::timeout(Duration::from_secs(10), socket.recv()).await;
    let hello = match first {
        Ok(Some(Ok(Message::Binary(b)))) => match proto::decode_body(&b) {
            Ok(Msg::Hello(h)) if h.protocol == proto::VERSION => h,
            _ => return,
        },
        _ => return,
    };
    let (conn, rx) = crate::endpoint::new_conn(&hello);
    // Endpoint core on its own thread: messages from the browser come in through `in_tx`.
    let (in_tx, in_rx) = crossbeam_channel::bounded::<Msg>(256);
    let (zones, name) = (s.zones.clone(), s.server_name.clone());
    let core_conn = conn.clone();
    let _ = std::thread::Builder::new().name(format!("ep-ws-{}", hello.id)).spawn(move || {
        let _ = crate::endpoint::serve(hello, core_conn, &zones, &name, "browser", || in_rx.recv_timeout(Duration::from_secs(15)).map_err(|_| anyhow::anyhow!("browser endpoint went quiet")));
    });
    // Outgoing queue → async: a small thread blocks on the crossbeam queue.
    let (out_tx, mut out_rx) = tokio::sync::mpsc::channel::<Msg>(64);
    let fwd_conn = conn.clone();
    let _ = std::thread::Builder::new().name("ep-ws-out".into()).spawn(move || {
        while let Some(m) = crate::endpoint::next_outgoing(&rx, &fwd_conn) {
            if out_tx.blocking_send(m).is_err() {
                break;
            }
        }
    });
    loop {
        tokio::select! {
            m = out_rx.recv() => {
                let Some(mut m) = m else { break };
                if let Msg::TimeResp { t3, .. } = &mut m {
                    *t3 = crate::clock::now_ns(); // stamp as late as possible
                }
                if socket.send(Message::Binary(m.encode_body().into())).await.is_err() {
                    break;
                }
            }
            msg = socket.recv() => match msg {
                Some(Ok(Message::Binary(b))) => match proto::decode_body(&b) {
                    Ok(m) => {
                        if in_tx.send_timeout(m, Duration::from_secs(1)).is_err() {
                            break;
                        }
                    }
                    Err(_) => break,
                },
                Some(Ok(Message::Close(_))) | None | Some(Err(_)) => break,
                _ => {}
            },
        }
    }
    conn.alive.store(false, std::sync::atomic::Ordering::Relaxed);
    let _ = conn.tx.try_send(crate::output::net::Outgoing::Msg(Msg::Ping));
    drop(in_tx); // the core sees the transport closed and unregisters the output
}

#[derive(Deserialize, Default)]
struct SpectrumQuery {
    /// `1`: frames also carry the raw waveform (`pcm`, base64; see `analyzer::Frame::pcm`).
    #[serde(default)]
    pcm: Option<u8>,
}

/// Live spectrum of a zone (WebSocket). Analysis only runs while at least one client listens.
async fn zone_spectrum(State(s): State<AppState>, Path(id): Path<String>, Query(q): Query<SpectrumQuery>, upgrade: WebSocketUpgrade) -> Response {
    if s.zones.snapshot(&id).is_none() {
        return not_found("zone").into_response();
    }
    let pcm = q.pcm == Some(1);
    upgrade.on_upgrade(move |socket| spectrum_session(id, socket, pcm))
}

async fn spectrum_session(zone: String, mut socket: WebSocket, pcm: bool) {
    let listener = if pcm { crate::analyzer::listen_pcm(&zone) } else { crate::analyzer::listen(&zone) };
    let mut tick = tokio::time::interval(std::time::Duration::from_millis(20));
    let (mut last_seq, mut last_rate) = (0u64, 0u32);
    loop {
        tokio::select! {
            _ = tick.tick() => {
                let Some(f) = listener.analyzer().current() else { continue };
                if f.seq == last_seq {
                    continue;
                }
                last_seq = f.seq;
                if f.rate != last_rate {
                    last_rate = f.rate;
                    let init = json!({ "type": "init", "rate": f.rate, "edges": crate::analyzer::band_edges(f.rate), "pcm_samples": if pcm { crate::analyzer::PCM_SAMPLES } else { 0 } });
                    if socket.send(Message::Text(init.to_string().into())).await.is_err() {
                        return;
                    }
                }
                let mut msg = json!({ "type": "frame", "seq": f.seq, "bands": f.bands, "peak_db": f.peak_db, "rms_db": f.rms_db, "ch_peak_db": f.ch_peak_db, "ch_rms_db": f.ch_rms_db, "wave": f.wave });
                if pcm && !f.pcm.is_empty() {
                    msg["pcm"] = Value::from(crate::services::base64(&f.pcm));
                    msg["pcm_samples"] = Value::from(crate::analyzer::PCM_SAMPLES);
                }
                if socket.send(Message::Text(msg.to_string().into())).await.is_err() {
                    return;
                }
            }
            msg = socket.recv() => match msg {
                Some(Ok(Message::Close(_))) | None | Some(Err(_)) => return,
                _ => {}
            },
        }
    }
}

#[derive(Deserialize)]
struct RangeBody {
    /// Both null resets to the full 0–100 range.
    min: Option<u32>,
    max: Option<u32>,
}

async fn output_range(State(s): State<AppState>, Path(id): Path<String>, Json(b): Json<RangeBody>) -> ApiResult<Value> {
    let range = match (b.min, b.max) {
        (Some(min), Some(max)) => Some((min, max)),
        (None, None) => None,
        _ => return Err(ApiError(StatusCode::BAD_REQUEST, "give both min and max, or neither".into())),
    };
    let zones = s.zones.clone();
    let id2 = id.clone();
    tokio::task::spawn_blocking(move || zones.set_volume_range(&id2, range))
        .await
        .map_err(|e| ApiError(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
        .map_err(|e| ApiError(StatusCode::BAD_REQUEST, e.to_string()))?;
    let entry = s.zones.output_entries().into_iter().find(|e| e.info.id == id).ok_or_else(|| not_found("output"))?;
    Ok(Json(json!(entry)))
}

#[derive(Deserialize)]
struct VolumeBody {
    volume: Option<u32>,
    /// Relative change, e.g. +5 / -5.
    delta: Option<i32>,
    muted: Option<bool>,
}

async fn output_volume(State(s): State<AppState>, Path(id): Path<String>, axum::Extension(who): axum::Extension<crate::auth::Who>, Json(b): Json<VolumeBody>) -> ApiResult<Value> {
    let out = s.zones.output(&id).ok_or_else(|| not_found("output"))?;
    // zone limits (multi-user phase 7): the highest volume this person may set here
    let target = b.volume.or_else(|| b.delta.map(|d| (out.volume() as i32 + d).clamp(0, 100) as u32));
    if let Some(v) = target.filter(|v| *v > out.volume()) {
        crate::zonelimits::require_output(&s, &who, &id, Some(v))?;
    }
    if let Some(v) = b.volume {
        out.set_volume(v);
    }
    if let Some(d) = b.delta {
        out.set_volume((out.volume() as i32 + d).clamp(0, 100) as u32);
    }
    if let Some(m) = b.muted {
        out.set_muted(m);
    }
    if let Some(z) = s.zones.zone_of_output(&id) {
        let _ = s.zones.send(&z, Cmd::Refresh);
    }
    Ok(Json(json!(out.info())))
}

/// Rename an output everywhere (`{name}`; empty: the device's own name).
async fn output_rename(State(s): State<AppState>, Path(id): Path<String>, Json(b): Json<RenameBody>) -> ApiResult<Value> {
    let (zones, id2) = (s.zones.clone(), id.clone());
    blocking(move || zones.rename_output(&id2, &b.name)).await?;
    let entry = s.zones.output_entries().into_iter().find(|e| e.info.id == id).ok_or_else(|| not_found("output"))?;
    Ok(Json(json!(entry)))
}

fn upnp_handle(s: &AppState) -> Result<Arc<crate::upnp::Handle>, ApiError> {
    s.upnp.clone().ok_or_else(|| ApiError(StatusCode::BAD_REQUEST, "network discovery is disabled (upnp = false)".into()))
}

pub(crate) async fn blocking<T: Send + 'static>(f: impl FnOnce() -> anyhow::Result<T> + Send + 'static) -> Result<T, ApiError> {
    tokio::task::spawn_blocking(f).await.map_err(|e| ApiError(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?.map_err(Into::into)
}

async fn sonos_household(State(s): State<AppState>) -> ApiResult<Value> {
    let h = upnp_handle(&s)?;
    Ok(Json(json!(blocking(move || h.household()).await?)))
}

#[derive(Deserialize)]
struct PairBody {
    left: String,
    right: String,
}

async fn sonos_pair(State(s): State<AppState>, Json(b): Json<PairBody>) -> Result<StatusCode, ApiError> {
    let h = upnp_handle(&s)?;
    blocking(move || h.create_pair(&b.left, &b.right)).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct LevelsBody {
    output: String,
    left: u8,
    right: u8,
}

async fn sonos_pair_levels(State(s): State<AppState>, Json(b): Json<LevelsBody>) -> ApiResult<Value> {
    let h = upnp_handle(&s)?;
    let lv = blocking(move || h.set_pair_levels(&b.output, crate::upnp::PairLevels { left: b.left, right: b.right })).await?;
    Ok(Json(json!(lv)))
}

#[derive(Deserialize)]
struct SeparateBody {
    output: String,
}

async fn sonos_separate(State(s): State<AppState>, Json(b): Json<SeparateBody>) -> Result<StatusCode, ApiError> {
    let h = upnp_handle(&s)?;
    blocking(move || h.separate_pair(&b.output)).await?;
    Ok(StatusCode::NO_CONTENT)
}

// ---------- streaming services ----------

fn service_of(svc: &str) -> Result<crate::services::Service, ApiError> {
    crate::services::Service::parse(svc).ok_or_else(|| not_found("streaming service"))
}

async fn services_status(State(s): State<AppState>) -> ApiResult<Value> {
    Ok(Json(json!(s.services.status())))
}

async fn service_configure(State(s): State<AppState>, Path(svc): Path<String>, Json(creds): Json<crate::services::Credentials>) -> ApiResult<Value> {
    let service = service_of(&svc)?;
    let services = s.services.clone();
    blocking(move || services.configure(service, creds)).await?;
    Ok(Json(json!(s.services.status().into_iter().find(|x| x.service == service))))
}

async fn service_remove(State(s): State<AppState>, Path(svc): Path<String>) -> Result<StatusCode, ApiError> {
    let service = service_of(&svc)?;
    s.services.remove(service)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn service_search(State(s): State<AppState>, Path(svc): Path<String>, Query(q): Query<ListQuery>) -> ApiResult<Value> {
    let provider = s.services.get(service_of(&svc)?)?;
    let text = q.q.unwrap_or_default();
    if text.trim().is_empty() {
        return Ok(Json(json!(crate::services::SearchResult::default())));
    }
    Ok(Json(json!(blocking(move || provider.search(&text)).await?)))
}

async fn service_album(State(s): State<AppState>, Path((svc, id)): Path<(String, String)>) -> ApiResult<Value> {
    let provider = s.services.get(service_of(&svc)?)?;
    let id2 = id.clone();
    let (album, tracks) = blocking(move || provider.album(&id2)).await?;
    let linked = s.lib.is_album_linked(&svc, &id)?;
    Ok(Json(json!({ "album": album, "tracks": tracks, "linked": linked })))
}

async fn service_artist(State(s): State<AppState>, Path((svc, id)): Path<(String, String)>) -> ApiResult<Value> {
    let provider = s.services.get(service_of(&svc)?)?;
    let id2 = id.clone();
    let (artist, albums) = blocking(move || provider.artist(&id2)).await?;
    let linked = s.lib.is_artist_linked(&svc, &id)?;
    let linked_albums: Vec<String> = s.lib.linked_albums()?.into_iter().filter(|a| a.service == svc).map(|a| a.id).collect();
    Ok(Json(json!({ "artist": artist, "albums": albums, "linked": linked, "linked_albums": linked_albums })))
}

async fn linked_list(State(s): State<AppState>) -> ApiResult<Value> {
    Ok(Json(json!({ "albums": s.lib.linked_albums()?, "artists": s.lib.linked_artists()? })))
}

#[derive(Deserialize)]
struct LinkBody {
    service: String,
    id: String,
}

async fn link_album(State(s): State<AppState>, Json(b): Json<LinkBody>) -> ApiResult<Value> {
    let provider = s.services.get(service_of(&b.service)?)?;
    let id = b.id.clone();
    let (album, _) = blocking(move || provider.album(&id)).await?;
    s.lib.link_album(&album)?;
    Ok(Json(json!(album)))
}

async fn unlink_album(State(s): State<AppState>, Path((svc, id)): Path<(String, String)>) -> Result<StatusCode, ApiError> {
    if s.lib.unlink_album(&svc, &id)? { Ok(StatusCode::NO_CONTENT) } else { Err(not_found("linked album")) }
}

async fn link_artist(State(s): State<AppState>, Json(b): Json<LinkBody>) -> ApiResult<Value> {
    let provider = s.services.get(service_of(&b.service)?)?;
    let id = b.id.clone();
    let (artist, _) = blocking(move || provider.artist(&id)).await?;
    s.lib.link_artist(&artist)?;
    Ok(Json(json!(artist)))
}

async fn unlink_artist(State(s): State<AppState>, Path((svc, id)): Path<(String, String)>) -> Result<StatusCode, ApiError> {
    if s.lib.unlink_artist(&svc, &id)? { Ok(StatusCode::NO_CONTENT) } else { Err(not_found("linked artist")) }
}

#[derive(Deserialize)]
struct PlayServiceBody {
    service: String,
    /// "album" or "track"
    kind: String,
    id: String,
    /// For albums: index of the track to start with.
    #[serde(default)]
    start: usize,
}

async fn zone_play_service(
    State(s): State<AppState>,
    Path(zone): Path<String>,
    axum::Extension(who): axum::Extension<crate::auth::Who>,
    Json(b): Json<PlayServiceBody>,
) -> Result<StatusCode, ApiError> {
    may_play(&s, &who, &zone, true)?;
    let service = service_of(&b.service)?;
    let provider = s.services.get(service)?;
    let zones = s.zones.clone();
    let svc = b.service.clone();
    blocking(move || {
        // Fetch the tracks so the zone can show a queue and now-playing info.
        let (title, items) = if b.kind == "album" {
            let (album, tracks) = provider.album(&b.id)?;
            (album.title.clone(), tracks.into_iter().map(|t| streaming_item(&svc, t)).collect())
        } else {
            (String::new(), Vec::new())
        };
        zones.play_streaming(&zone, &svc, &b.kind, &b.id, &title, items, b.start)
    })
    .await?;
    Ok(StatusCode::ACCEPTED)
}

fn streaming_item(service: &str, t: crate::services::STrack) -> QueueItem {
    QueueItem {
        track_id: 0,
        title: t.title,
        artist: t.artist,
        album: t.album,
        album_id: 0,
        duration_ms: t.duration_ms as i64,
        path: Default::default(),
        art_url: t.cover,
        source: Some(service.to_string()),
        stream_url: None,
        replaygain: None,
        rg_measured: false,
        uid: 0,
        added_by: None,
        added_by_name: None,
        added_at: None,
        uri: None,
        no_history: false,
    }
}

// ---------- internet radio ----------

async fn radio_search(Query(q): Query<ListQuery>) -> ApiResult<Value> {
    let text = q.q.unwrap_or_default();
    // Radio Browser not answering is its failure, not the caller's: 502 like MusicBrainz
    let r = blocking(move || crate::services::radio::search(&text)).await.map_err(|e| ApiError(StatusCode::BAD_GATEWAY, format!("Radio Browser: {}", e.1)))?;
    Ok(Json(json!(r)))
}

async fn radio_stations(State(s): State<AppState>) -> ApiResult<Value> {
    Ok(Json(json!(s.lib.stations()?)))
}

async fn radio_save(State(s): State<AppState>, Json(st): Json<crate::services::radio::Station>) -> Result<StatusCode, ApiError> {
    if st.uuid.trim().is_empty() || !(st.url.starts_with("http://") || st.url.starts_with("https://")) {
        return Err(ApiError(StatusCode::BAD_REQUEST, "station needs an id and an http(s) stream URL".into()));
    }
    s.lib.save_station(&st)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn radio_remove(State(s): State<AppState>, Path(uuid): Path<String>) -> Result<StatusCode, ApiError> {
    if s.lib.remove_station(&uuid)? { Ok(StatusCode::NO_CONTENT) } else { Err(not_found("station")) }
}

async fn zone_radio(
    State(s): State<AppState>,
    Path(zone): Path<String>,
    axum::Extension(who): axum::Extension<crate::auth::Who>,
    Json(st): Json<crate::services::radio::Station>,
) -> Result<StatusCode, ApiError> {
    may_play(&s, &who, &zone, true)?;
    let item = radio_item(&st).map_err(|e| ApiError(StatusCode::BAD_REQUEST, e.to_string()))?;
    s.zones.send(
        &zone,
        Cmd::SetQueue {
            items: {
                let mut v = vec![item];
                added_by(&mut v, &who);
                v
            },
            start: 0,
            position_ms: 0,
            play: true,
        },
    )?;
    crate::sessions::auto_join(&s, &who, &zone);
    Ok(StatusCode::ACCEPTED)
}

#[derive(Deserialize)]
struct UrlBody {
    url: String,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    artist: Option<String>,
    #[serde(default)]
    art_url: Option<String>,
    #[serde(default)]
    mode: QueueMode,
    /// `false`: keep it out of the history (plays) and the activity feed, e.g. the soundtrack of
    /// a film that Haven plays here while the picture runs on a TV (plan/haven-audio.md).
    #[serde(default = "yes")]
    history: bool,
}

fn yes() -> bool {
    true
}

/// Play (or queue) an audio file or stream by its address, e.g. something Home Assistant's
/// media browser picked.
async fn zone_url(State(s): State<AppState>, Path(zone): Path<String>, axum::Extension(who): axum::Extension<crate::auth::Who>, Json(b): Json<UrlBody>) -> ApiResult<Value> {
    may_play(&s, &who, &zone, matches!(b.mode, QueueMode::Replace))?;
    let mut item = url_item(&b.url, b.title.as_deref(), b.artist.as_deref(), b.art_url.as_deref()).map_err(|e| ApiError(StatusCode::BAD_REQUEST, e.to_string()))?;
    item.no_history = !b.history;
    added_by(std::slice::from_mut(&mut item), &who);
    let desc = item.title.clone();
    let replace = matches!(b.mode, QueueMode::Replace);
    let cmd = match b.mode {
        QueueMode::Replace => Cmd::SetQueue { items: vec![item], start: 0, position_ms: 0, play: true },
        QueueMode::Next => Cmd::InsertNext(vec![item]),
        QueueMode::Append => Cmd::Append(vec![item]),
    };
    s.zones.send(&zone, cmd)?;
    if b.history {
        crate::activity::log(&s, &who, if replace { "play" } else { "add" }, Some(&zone), None, if replace { format!("played {desc}") } else { format!("added {desc}") });
    }
    Ok(Json(json!({ "queued": 1 })))
}

/// What a virtual output got (tests only, `HEARTH_TEST_LEVELS=1`; 404 otherwise).
async fn test_levels(Path(output): Path<String>) -> ApiResult<Value> {
    let l = crate::output::null::recorded_levels(&output).ok_or_else(|| not_found("level recording (HEARTH_TEST_LEVELS=1)"))?;
    let power = crate::output::null::recorded_power(&output).unwrap_or_default();
    Ok(Json(json!({ "levels": l, "power": power })))
}

#[derive(Deserialize)]
struct AnnounceBody {
    url: String,
    /// 0–100; the zone's setting or the speaker's volume when absent (capped either way).
    volume: Option<u32>,
    mode: Option<crate::announcements::Mode>,
    chime: Option<bool>,
}

/// Play an announcement on a zone (Home Assistant's TTS and "announce"; plan phase 4).
async fn zone_announce(State(s): State<AppState>, Path(zone): Path<String>, axum::Extension(who): axum::Extension<crate::auth::Who>, Json(b): Json<AnnounceBody>) -> ApiResult<Value> {
    use crate::announcements::{self as an, FetchError};
    let z = s.zones.snapshot(&zone).ok_or_else(|| not_found("zone"))?;
    // zone limits: view-only zones and quiet hours without playing refuse it; its volume
    // never goes over the most this person may set there
    crate::zonelimits::require_play(&s, &who, &zone)?;
    let limit = crate::zonelimits::for_zone(&s, &who, &zone).1.max_volume;
    let set = an::zone_settings(s.zones.settings(), &z.home);
    let url = b.url.trim().to_string();
    let fetched = {
        let url = url.clone();
        tokio::task::spawn_blocking(move || an::fetch(&url)).await.map_err(|e| ApiError(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
    };
    let samples = fetched.map_err(|e| {
        let code = match e {
            FetchError::BadUrl(_) => StatusCode::BAD_REQUEST,
            FetchError::NotAllowed(_) => StatusCode::FORBIDDEN,
            FetchError::TooLarge => StatusCode::PAYLOAD_TOO_LARGE,
            FetchError::TooLong | FetchError::Unreadable(_) => StatusCode::UNPROCESSABLE_ENTITY,
            FetchError::Network(_) => StatusCode::BAD_GATEWAY,
        };
        ApiError(code, e.to_string())
    })?;
    let samples = an::with_chime(&samples, b.chime.unwrap_or(set.chime));
    let volume = b.volume.or(set.volume).map(|v| v.min(100));
    let volume = match (volume, limit) {
        (Some(v), Some(l)) => Some(v.min(l)),
        (None, Some(l)) => Some(z.outputs.iter().map(|o| o.volume).max().unwrap_or(l).min(l)),
        (v, None) => v,
    };
    let mode = b.mode.unwrap_or(set.mode);
    let clip = std::sync::Arc::new(an::Clip::new(samples, an::start_for(&url), mode, set.duck_db, volume));
    let (start, len) = (clip.start_ns, clip.len_ns());
    s.zones.send(&zone, Cmd::Announce(clip))?;
    let now = crate::clock::now_ns();
    let now_ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0);
    Ok(Json(json!({ "starts_at_ms": now_ms + (start - now) / 1_000_000, "duration_ms": len / 1_000_000, "mode": mode })))
}

async fn zone_announce_settings(State(s): State<AppState>, Path(zone): Path<String>) -> ApiResult<Value> {
    let z = s.zones.snapshot(&zone).ok_or_else(|| not_found("zone"))?;
    Ok(Json(json!({ "settings": crate::announcements::zone_settings(s.zones.settings(), &z.home), "max_volume": crate::announcements::max_volume() })))
}

async fn zone_announce_settings_put(State(s): State<AppState>, Path(zone): Path<String>, Json(b): Json<crate::announcements::ZoneSettings>) -> ApiResult<Value> {
    let z = s.zones.snapshot(&zone).ok_or_else(|| not_found("zone"))?;
    let saved = crate::announcements::set_zone_settings(s.zones.settings(), &z.home, b)?;
    Ok(Json(json!({ "settings": saved, "max_volume": crate::announcements::max_volume() })))
}

/// Queue item for an audio file or stream at an address.
pub fn url_item(url: &str, title: Option<&str>, artist: Option<&str>, art_url: Option<&str>) -> anyhow::Result<QueueItem> {
    let url = url.trim();
    if !(url.starts_with("http://") || url.starts_with("https://")) || url.len() > 4096 {
        anyhow::bail!("only http(s) addresses can be played");
    }
    let name = title.map(str::trim).filter(|t| !t.is_empty()).map(str::to_string).unwrap_or_else(|| {
        let tail = url.split(['?', '#']).next().unwrap_or(url).rsplit('/').find(|p| !p.is_empty()).unwrap_or(url);
        percent_decode(tail)
    });
    Ok(QueueItem {
        track_id: 0,
        title: name.chars().take(200).collect(),
        artist: artist.map(str::to_string).unwrap_or_default(),
        album: String::new(),
        album_id: 0,
        duration_ms: 0,
        path: Default::default(),
        art_url: art_url.filter(|a| a.starts_with("http://") || a.starts_with("https://")).map(str::to_string),
        source: Some("url".into()),
        stream_url: Some(url.to_string()),
        replaygain: None,
        rg_measured: false,
        uid: 0,
        added_by: None,
        added_by_name: None,
        added_at: None,
        uri: None,
        no_history: false,
    })
}

/// `%20` and friends in the last part of an address, for a readable title.
fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 3 <= b.len() {
            if let Some(v) = s.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(h, 16).ok()) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// A zone's state saved by an app (Home Assistant's `hearth.snapshot`), to put back later.
#[derive(Clone)]
struct Saved {
    items: Vec<QueueItem>,
    index: usize,
    position_ms: u64,
    playing: bool,
    repeat: Repeat,
    shuffle: bool,
    volumes: Vec<(String, u32, bool)>,
}

/// Saved states by the zone's home speaker (stable across grouping).
fn saved() -> &'static parking_lot::Mutex<std::collections::HashMap<String, Saved>> {
    static S: std::sync::OnceLock<parking_lot::Mutex<std::collections::HashMap<String, Saved>>> = std::sync::OnceLock::new();
    S.get_or_init(Default::default)
}

async fn zone_snapshot_save(State(s): State<AppState>, Path(zone): Path<String>) -> ApiResult<Value> {
    let z = s.zones.snapshot(&zone).ok_or_else(|| not_found("zone"))?;
    let volumes = z.outputs.iter().map(|o| (o.id.clone(), o.volume, o.muted)).collect();
    let st =
        Saved { items: z.queue.clone(), index: z.index.unwrap_or(0), position_ms: z.position_ms, playing: z.state == crate::zone::PlayState::Playing, repeat: z.repeat, shuffle: z.shuffle, volumes };
    saved().lock().insert(z.home.clone(), st);
    Ok(Json(json!({ "saved": z.home, "items": z.queue.len() })))
}

async fn zone_snapshot_restore(State(s): State<AppState>, Path(zone): Path<String>, axum::Extension(who): axum::Extension<crate::auth::Who>) -> Result<StatusCode, ApiError> {
    let z = s.zones.snapshot(&zone).ok_or_else(|| not_found("zone"))?;
    let st = saved().lock().get(&z.home).cloned().ok_or_else(|| not_found("saved state"))?;
    may_play(&s, &who, &zone, true)?;
    for (out, vol, _) in &st.volumes {
        if s.zones.output(out).is_some_and(|o| *vol > o.volume()) {
            crate::zonelimits::require_output(&s, &who, out, Some(*vol))?;
        }
    }
    for (out, vol, muted) in &st.volumes {
        if let Some(o) = s.zones.output(out) {
            o.set_volume(*vol);
            o.set_muted(*muted);
        }
    }
    s.zones.send(&zone, Cmd::SetRepeat(st.repeat))?;
    s.zones.send(&zone, Cmd::SetShuffle(st.shuffle))?;
    if st.items.is_empty() {
        s.zones.send(&zone, Cmd::Clear)?;
    } else {
        s.zones.send(&zone, Cmd::SetQueue { items: st.items, start: st.index, position_ms: st.position_ms, play: st.playing })?;
    }
    Ok(StatusCode::NO_CONTENT)
}

/// Queue item for an internet radio station.
pub fn radio_item(st: &crate::services::radio::Station) -> anyhow::Result<QueueItem> {
    if !(st.url.starts_with("http://") || st.url.starts_with("https://")) {
        anyhow::bail!("invalid stream URL");
    }
    let detail = [st.country.clone(), st.codec.clone(), st.bitrate.map(|b| format!("{b} kbps"))].into_iter().flatten().collect::<Vec<_>>().join(" · ");
    Ok(QueueItem {
        track_id: 0,
        title: st.name.clone(),
        artist: if detail.is_empty() { "Internet radio".into() } else { detail },
        album: "Internet radio".into(),
        album_id: 0,
        duration_ms: 0,
        path: Default::default(),
        art_url: st.favicon.clone(),
        source: Some("radio".into()),
        stream_url: Some(st.url.clone()),
        replaygain: None,
        rg_measured: false,
        uid: 0,
        added_by: None,
        added_by_name: None,
        added_at: None,
        uri: None,
        no_history: false,
    })
}

/// Queue item for a live input (a device's system audio).
pub fn input_item(src: &crate::capture::Source) -> QueueItem {
    QueueItem {
        track_id: 0,
        title: src.name.clone(),
        artist: format!("Live from {}", src.device),
        album: "Live input".into(),
        album_id: 0,
        duration_ms: 0,
        path: Default::default(),
        art_url: None,
        source: Some("capture".into()),
        stream_url: Some(format!("capture:{}", src.id)),
        replaygain: None,
        rg_measured: false,
        uid: 0,
        added_by: None,
        added_by_name: None,
        added_at: None,
        uri: None,
        no_history: false,
    }
}

/// Bridges (connected or remembered) with their cards and inputs, and this server's own.
async fn bridges(State(s): State<AppState>) -> ApiResult<Value> {
    Ok(Json(json!(crate::bridge::list(&s.zones, &s.server_name))))
}

/// Rename a bridge (`{name}`; empty: the name it reports).
async fn bridge_rename(State(s): State<AppState>, Path(id): Path<String>, Json(b): Json<RenameBody>) -> ApiResult<Value> {
    let (zones, id2) = (s.zones.clone(), id.clone());
    blocking(move || crate::bridge::rename(&zones, &id2, &b.name)).await?;
    bridge_entry(&s, &id)
}

/// Forget a bridge that isn't connected.
async fn bridge_forget(Path(id): Path<String>) -> Result<StatusCode, ApiError> {
    blocking(move || crate::bridge::forget(&id)).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Switch a bridge's card or input on/off, rename it, or set a card's format
/// (`{enabled?, name?, format?}`). `server` as the bridge id means this server's own devices.
async fn bridge_device(State(s): State<AppState>, Path((id, dev)): Path<(String, String)>, Json(b): Json<crate::bridge::DevicePatch>) -> ApiResult<Value> {
    let (zones, id2) = (s.zones.clone(), id.clone());
    blocking(move || crate::bridge::set_device(&zones, &id2, &dev, b)).await?;
    bridge_entry(&s, &id)
}

/// A bridge's screen: `{on?, output?, rotate?, brightness?, sleep_minutes?}` (`null`: default).
async fn bridge_display(State(s): State<AppState>, Path(id): Path<String>, Json(b): Json<crate::bridge::DisplayPatch>) -> ApiResult<Value> {
    let id2 = id.clone();
    blocking(move || crate::bridge::set_display(&id2, b)).await?;
    bridge_entry(&s, &id)
}

#[derive(Deserialize)]
struct PowerBody {
    action: String,
}

/// Restart or shut down a bridge's machine (`{action: "reboot" | "poweroff"}`).
async fn bridge_power(Path(id): Path<String>, Json(b): Json<PowerBody>) -> Result<StatusCode, ApiError> {
    blocking(move || crate::bridge::power(&id, &b.action)).await?;
    Ok(StatusCode::ACCEPTED)
}

/// Switch a connected bridge to the server's build for its architecture (202: it downloads,
/// checks and restarts; its status follows in the bridge list).
async fn bridge_update(Path(id): Path<String>) -> Result<(StatusCode, Json<Value>), ApiError> {
    let version = blocking(move || crate::bridge::update(&id)).await?;
    Ok((StatusCode::ACCEPTED, Json(json!({ "version": version }))))
}

/// Bridge builds offered as updates (`bridge_builds` folder).
async fn bridge_builds() -> ApiResult<Value> {
    Ok(Json(json!(tokio::task::spawn_blocking(crate::bridge::builds).await.unwrap_or_default())))
}

/// A bridge build (open like the Android app: bridges fetch it when told to update).
async fn bridge_build_file(Path(arch): Path<String>) -> Result<Response, ApiError> {
    let b = tokio::task::spawn_blocking(move || crate::bridge::build_for(&arch)).await.ok().flatten().ok_or_else(|| not_found("bridge build"))?;
    let data = tokio::fs::read(&b.path).await.map_err(|e| ApiError(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    Ok(([(header::CONTENT_TYPE, "application/octet-stream".to_string()), (header::HeaderName::from_static("x-hearth-sha256"), b.sha256)], data).into_response())
}

#[derive(Deserialize)]
struct ControlsBody {
    enabled: bool,
}

/// Use or ignore a bridge's buttons, knob and remote (`{enabled}`).
async fn bridge_controls(State(s): State<AppState>, Path(id): Path<String>, Json(b): Json<ControlsBody>) -> ApiResult<Value> {
    let id2 = id.clone();
    blocking(move || crate::bridge::set_controls(&id2, b.enabled)).await?;
    bridge_entry(&s, &id)
}

fn bridge_entry(s: &AppState, id: &str) -> ApiResult<Value> {
    crate::bridge::list(&s.zones, &s.server_name).into_iter().find(|b| b["id"] == id).map(Json).ok_or_else(|| not_found("bridge"))
}

#[derive(Deserialize, Default)]
struct InputsQuery {
    /// Also list this server's audio inputs that are switched off.
    #[serde(default)]
    all: bool,
}

/// Live inputs, each with the zones it can't play in (they contain the source device). With
/// `?all=true`, this server's audio inputs that are switched off are listed too
/// (`enabled: false`), for the settings page.
async fn inputs(State(s): State<AppState>, Query(q): Query<InputsQuery>) -> ApiResult<Value> {
    let zones = s.zones.snapshots();
    let own: std::collections::HashMap<String, crate::inputs::InputEntry> = crate::inputs::entries().into_iter().map(|e| (e.id.clone(), e)).collect();
    let mut list: Vec<Value> = crate::capture::list()
        .into_iter()
        .map(|i| {
            let src = crate::capture::get(&i.id);
            let blocked: Vec<String> =
                zones.iter().filter(|z| src.as_ref().is_some_and(|src| z.outputs.iter().filter_map(|o| s.zones.output(&o.id)).any(|o| src.loop_rule.loops_into(&o)))).map(|z| z.id.clone()).collect();
            let device_name = own.get(&i.id).map(|e| e.device_name.clone());
            json!({
                "id": i.id, "name": i.name, "device": i.device, "kind": i.kind,
                "rate": i.rate, "channels": i.channels, "bits": i.bits,
                "active": i.active, "listeners": i.listeners, "blocked_zones": blocked, "protected": i.protected && !crate::spotify::playback::recording_allowed(s.zones.settings()),
                "enabled": true, "own": crate::inputs::is_ours(&i.id), "device_name": device_name,
                "recognized": crate::recognize::get(&i.id),
                "recording": crate::recorder::status(&i.id),
            })
        })
        .collect();
    if q.all {
        let host = hearth_core::hostname("Hearth");
        for e in own.values().filter(|e| !e.enabled) {
            list.push(json!({
                "id": e.id, "name": e.name, "device": host.split('.').next().unwrap_or(""), "kind": "input",
                "rate": e.rate, "channels": e.channels, "bits": e.bits,
                "active": false, "listeners": 0, "blocked_zones": [],
                "enabled": false, "own": true, "device_name": e.device_name,
            }));
        }
    }
    Ok(Json(json!(list)))
}

/// Switch one of this server's audio inputs on or off.
async fn input_enabled(Path(id): Path<String>, Json(b): Json<EnabledBody>) -> ApiResult<Value> {
    let id2 = id.clone();
    blocking(move || crate::inputs::set_enabled(&id2, b.enabled)).await?;
    input_entry(&id)
}

/// Rename one of this server's audio inputs (empty: the device's own name).
async fn input_name(Path(id): Path<String>, Json(b): Json<RenameBody>) -> ApiResult<Value> {
    let id2 = id.clone();
    blocking(move || crate::inputs::set_name(&id2, Some(&b.name))).await?;
    input_entry(&id)
}

fn input_entry(id: &str) -> ApiResult<Value> {
    let e = crate::inputs::entries().into_iter().find(|e| e.id == id).ok_or_else(|| not_found("audio input"))?;
    Ok(Json(json!(e)))
}

#[derive(Deserialize)]
struct InputBody {
    id: String,
    /// What plays on it (vinyl, cassette, …); its default when absent.
    medium: Option<String>,
}

async fn zone_input(State(s): State<AppState>, Path(zone): Path<String>, axum::Extension(who): axum::Extension<crate::auth::Who>, Json(b): Json<InputBody>) -> Result<StatusCode, ApiError> {
    may_play(&s, &who, &zone, true)?;
    let src = crate::capture::get(&b.id).ok_or_else(|| not_found("live input"))?;
    let snap = s.zones.snapshot(&zone).ok_or_else(|| not_found("zone"))?;
    let outputs: Vec<_> = snap.outputs.iter().filter_map(|o| s.zones.output(&o.id)).collect();
    crate::capture::check_outputs(&src, &outputs).map_err(|e| ApiError(StatusCode::CONFLICT, e.to_string()))?;
    crate::media::set_current(&src.id, b.medium.as_deref()).map_err(|e| ApiError(StatusCode::BAD_REQUEST, e.to_string()))?;
    let mut items = vec![input_item(&src)];
    added_by(&mut items, &who);
    // the queue stays: the input plays now, and what was playing carries on after it
    s.zones.send(&zone, Cmd::PlayNow(items))?;
    crate::sessions::auto_join(&s, &who, &zone);
    Ok(StatusCode::ACCEPTED)
}

async fn zones(State(s): State<AppState>) -> ApiResult<Value> {
    Ok(Json(json!(s.zones.snapshots())))
}

async fn zone(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult<Value> {
    Ok(Json(json!(s.zones.snapshot(&id).ok_or_else(|| not_found("zone"))?)))
}

#[derive(Deserialize, Default, Clone, Copy, PartialEq)]
#[serde(rename_all = "snake_case")]
enum QueueMode {
    /// Replace the queue and start playing.
    #[default]
    Replace,
    /// Play after the current track.
    Next,
    /// Add to the end.
    Append,
}

#[derive(Deserialize)]
struct QueueBody {
    #[serde(default)]
    track_ids: Vec<i64>,
    album_id: Option<i64>,
    playlist_id: Option<i64>,
    /// Every track carrying this tag.
    tag_id: Option<i64>,
    /// Every track matching this search query (up to 5000).
    query: Option<String>,
    /// Spotify music through Hearth's queue (Spotify library plan): `{kind: album | playlist |
    /// track | liked, id}`.
    spotify: Option<SpotifyRef>,
    /// Spotify tracks as the client has them (uri, title, artist, album, cover, duration_ms).
    #[serde(default)]
    spotify_items: Vec<crate::spotify::webapi::QueueTrack>,
    #[serde(default)]
    mode: QueueMode,
    /// For `replace`: index within the resolved list to start from.
    #[serde(default)]
    start: usize,
}

#[derive(Deserialize)]
struct SpotifyRef {
    kind: String,
    #[serde(default)]
    id: String,
}

/// The tracks of a Spotify album, playlist, track or Liked Songs (Web API).
async fn resolve_spotify(s: &AppState, sp: SpotifyRef) -> Result<Vec<crate::spotify::webapi::QueueTrack>, ApiError> {
    if !s.spotify.account.connected() {
        return Err(ApiError(StatusCode::CONFLICT, "Spotify isn't connected (Settings → Streaming and radio → Spotify)".into()));
    }
    let account = s.spotify.account.clone();
    tokio::task::spawn_blocking(move || crate::spotify::webapi::queue_tracks(&account, &sp.kind, &sp.id))
        .await
        .map_err(|e| ApiError(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
        .map_err(|e| ApiError(StatusCode::BAD_GATEWAY, format!("{e:#}")))
}

/// A Spotify track as an entry of Hearth's queue.
pub fn spotify_item(t: crate::spotify::webapi::QueueTrack) -> QueueItem {
    QueueItem {
        track_id: 0,
        title: t.title,
        artist: t.artist,
        album: t.album,
        album_id: 0,
        duration_ms: t.duration_ms as i64,
        path: Default::default(),
        art_url: t.cover,
        source: Some("spotify".into()),
        replaygain: None,
        rg_measured: false,
        stream_url: None,
        uid: 0,
        added_by: None,
        added_by_name: None,
        added_at: None,
        uri: Some(t.uri),
        no_history: false,
    }
}

/// The permissions matrix: the abilities (with their names), what users and listeners may do.
async fn permissions_get(State(s): State<AppState>, axum::Extension(who): axum::Extension<crate::auth::Who>) -> ApiResult<Value> {
    crate::permissions::require(s.zones.settings(), &who, crate::permissions::Cap::Users)?;
    let caps: Vec<Value> = crate::permissions::CAPS.iter().map(|(c, name, _)| json!({ "id": c, "name": name })).collect();
    Ok(Json(json!({ "caps": caps, "matrix": crate::permissions::matrix(s.zones.settings()), "defaults": crate::permissions::Matrix::default() })))
}

async fn permissions_put(State(s): State<AppState>, axum::Extension(who): axum::Extension<crate::auth::Who>, Json(m): Json<crate::permissions::Matrix>) -> ApiResult<Value> {
    crate::permissions::require(s.zones.settings(), &who, crate::permissions::Cap::Users)?;
    crate::permissions::set_matrix(s.zones.settings(), m)?;
    permissions_get(State(s), axum::Extension(who)).await
}

/// Zone permissions and limits (multi-user phase 7): the rules, for admins.
async fn zone_limits_get(State(s): State<AppState>, axum::Extension(who): axum::Extension<crate::auth::Who>) -> ApiResult<Value> {
    crate::permissions::require(s.zones.settings(), &who, crate::permissions::Cap::Users)?;
    Ok(Json(json!({ "rules": crate::zonelimits::rules(s.zones.settings()) })))
}

async fn zone_limits_put(State(s): State<AppState>, axum::Extension(who): axum::Extension<crate::auth::Who>, Json(b): Json<Value>) -> ApiResult<Value> {
    crate::permissions::require(s.zones.settings(), &who, crate::permissions::Cap::Users)?;
    let rules: Vec<crate::zonelimits::Rule> = serde_json::from_value(b.get("rules").cloned().unwrap_or(json!([]))).map_err(|e| ApiError(StatusCode::BAD_REQUEST, e.to_string()))?;
    crate::zonelimits::validate(&rules).map_err(|e| ApiError(StatusCode::BAD_REQUEST, e))?;
    crate::zonelimits::set_rules(s.zones.settings(), rules)?;
    // everyone's web app shows the new limits
    for z in s.zones.snapshots() {
        let _ = s.zones.send(&z.id, Cmd::Refresh);
    }
    zone_limits_get(State(s), axum::Extension(who)).await
}

/// Who queued these items, and when (multi-user: shown in the queue; a listener may reorder or
/// remove what they queued themselves).
pub(crate) fn added_by(items: &mut [QueueItem], who: &crate::auth::Who) {
    let now = chrono::Utc::now().timestamp_millis();
    for q in items {
        if let Some(u) = who.user() {
            q.added_by = Some(u.id);
            q.added_by_name = Some(u.name.clone());
        }
        q.added_at = Some(now);
    }
}

/// A queue item to change by its id: it must still be there (409 otherwise), and the change is
/// for those who may reorder, or for whoever queued it.
fn own_or_reorder(s: &AppState, who: &crate::auth::Who, zone: &str, uid: u64) -> Result<(), ApiError> {
    let snap = s.zones.snapshot(zone).ok_or_else(|| not_found("zone"))?;
    if snap.external.is_some() {
        return Err(ApiError(StatusCode::CONFLICT, "the speakers play this queue themselves; it can't be changed here".into()));
    }
    let item = snap.queue.iter().find(|q| q.uid == uid).ok_or_else(|| ApiError(StatusCode::CONFLICT, "that item isn't in the queue any more".into()))?;
    let mine = who.user().is_some_and(|u| item.added_by == Some(u.id));
    if mine { Ok(()) } else { crate::permissions::require(s.zones.settings(), who, crate::permissions::Cap::Reorder) }
}

async fn zone_remove_item(State(s): State<AppState>, Path((id, uid)): Path<(String, u64)>, axum::Extension(who): axum::Extension<crate::auth::Who>) -> Result<StatusCode, ApiError> {
    own_or_reorder(&s, &who, &id, uid)?;
    let title = queue_item_title(&s, &id, uid);
    s.zones.send(&id, Cmd::RemoveItem(uid))?;
    crate::activity::log(&s, &who, "remove", Some(&id), None, format!("removed {title}"));
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct MoveItem {
    uid: u64,
    /// Put it after this item (absent or null: at the top).
    after: Option<u64>,
}

async fn zone_move_item(State(s): State<AppState>, Path(id): Path<String>, axum::Extension(who): axum::Extension<crate::auth::Who>, Json(b): Json<MoveItem>) -> Result<StatusCode, ApiError> {
    own_or_reorder(&s, &who, &id, b.uid)?;
    if let Some(a) = b.after {
        let snap = s.zones.snapshot(&id).ok_or_else(|| not_found("zone"))?;
        if !snap.queue.iter().any(|q| q.uid == a) {
            return Err(ApiError(StatusCode::CONFLICT, "the item to put it after isn't in the queue any more".into()));
        }
    }
    s.zones.send(&id, Cmd::MoveItem { uid: b.uid, after: b.after })?;
    crate::activity::log(&s, &who, "move", Some(&id), None, format!("moved {}", queue_item_title(&s, &id, b.uid)));
    Ok(StatusCode::NO_CONTENT)
}

/// For the activity feed: a queue item ("\"Sunrise\" by Test Band").
fn queue_item_title(s: &AppState, zone: &str, uid: u64) -> String {
    s.zones.snapshot(zone).and_then(|z| z.queue.into_iter().find(|q| q.uid == uid)).map(|q| crate::activity::what(&[q])).unwrap_or_else(|| "a track".into())
}

/// Playing something in a zone: in an idle zone that's playing, in a busy one replacing; adding
/// to the queue is its own ability (multi-user: only admins replace by default).
pub(crate) fn may_play(s: &AppState, who: &crate::auth::Who, zone: &str, replace: bool) -> Result<(), ApiError> {
    use crate::permissions::Cap;
    let idle = s.zones.snapshot(zone).map(|z| z.state == crate::zone::PlayState::Stopped || z.queue.is_empty()).unwrap_or(true);
    let cap = if !replace {
        Cap::Add
    } else if idle {
        Cap::Play
    } else {
        Cap::Replace
    };
    crate::permissions::require(s.zones.settings(), who, cap)?;
    // zone limits: quiet hours without playing (multi-user phase 7)
    crate::zonelimits::require_play(s, who, zone)
}

async fn zone_queue(
    State(s): State<AppState>,
    Path(id): Path<String>,
    axum::Extension(who): axum::Extension<crate::auth::Who>,
    crate::auth::ConnectInfoOpt(peer): crate::auth::ConnectInfoOpt,
    Json(b): Json<QueueBody>,
) -> ApiResult<Value> {
    // party mode: what listeners (and users, if chosen) add becomes a request
    let party = crate::party::requests_from(&id, &who);
    if party {
        crate::permissions::require(s.zones.settings(), &who, crate::permissions::Cap::Add)?;
        crate::zonelimits::require_play(&s, &who, &id)?;
    } else {
        may_play(&s, &who, &id, matches!(b.mode, QueueMode::Replace))?;
    }
    let mut items: Vec<QueueItem> = Vec::new();
    if let Some(album) = b.album_id {
        items.extend(s.lib.album_tracks(album)?.into_iter().map(Into::into));
    }
    if let Some(pl) = b.playlist_id {
        visible_playlist(&s, &who, pl)?;
        // in the playlist's order, its Spotify tracks too
        for it in s.lib.playlist_items(pl)?.ok_or_else(|| not_found("playlist"))?.1 {
            items.push(match it {
                crate::library::collections::PlaylistItem::Local(t) => t.into(),
                crate::library::collections::PlaylistItem::Spotify(t) => spotify_item(t),
            });
        }
    }
    if let Some(q) = b.query.as_deref() {
        items.extend(s.lib.tracks_by_ids(&s.lib.query_track_ids_for(q, 5000, fav_user(&who))?)?.into_iter().map(Into::into));
    }
    if let Some(tag) = b.tag_id {
        items.extend(s.lib.tracks_by_ids(&s.lib.tag_track_ids(tag)?)?.into_iter().map(Into::into));
    }
    items.extend(s.lib.tracks_by_ids(&b.track_ids)?.into_iter().map(Into::into));
    // Spotify tracks the client already has (a page's rows, a selection, favourites)
    items.extend(b.spotify_items.into_iter().filter_map(|t| t.checked()).map(spotify_item));
    if b.spotify.is_some() || items.iter().any(|i| i.spotify_uri().is_some()) {
        if !s.spotify.account.connected() {
            return Err(ApiError(StatusCode::CONFLICT, "Spotify isn't connected (Settings → Streaming and radio → Spotify)".into()));
        }
        if !crate::spotify::queue::any_ready() {
            return Err(ApiError(StatusCode::CONFLICT, "no Spotify device is ready to play it: add one in Settings → Streaming and radio → Spotify".into()));
        }
    }
    if let Some(sp) = b.spotify {
        items.extend(resolve_spotify(&s, sp).await?.into_iter().map(spotify_item));
    }
    if items.is_empty() {
        return Err(ApiError(StatusCode::BAD_REQUEST, "nothing to queue".into()));
    }
    added_by(&mut items, &who);
    // plugins (phase 5): each may stop this or keep only some items
    if crate::hooks::has("queue_add") {
        let mode = match b.mode {
            QueueMode::Replace => "replace",
            QueueMode::Next => "next",
            QueueMode::Append => "append",
        };
        let user = who.user().map(|u| json!({ "id": u.id, "name": u.name }));
        let zone = id.clone();
        items = tokio::task::spawn_blocking(move || -> Result<Vec<QueueItem>, String> {
            for p in crate::hooks::plugins_with("queue_add") {
                let input = json!({ "zone": zone, "mode": mode, "party": party, "user": user, "items": items });
                let Some(answer) = crate::hooks::call(&p, "queue_add", &input) else { continue };
                if let Some(why) = crate::hooks::veto(&p, &answer) {
                    return Err(why);
                }
                if let Some(keep) = crate::hooks::kept(&answer, items.len()) {
                    items = keep.into_iter().map(|i| items[i].clone()).collect();
                }
            }
            Ok(items)
        })
        .await
        .map_err(|e| ApiError(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
        .map_err(|why| ApiError(StatusCode::CONFLICT, why))?;
        if items.is_empty() {
            return Err(ApiError(StatusCode::CONFLICT, "a plugin left nothing to queue".into()));
        }
    }
    let n = items.len();
    if party {
        let items = if matches!(b.mode, QueueMode::Replace) { items.split_off(b.start.min(n.saturating_sub(1))) } else { items };
        let desc = crate::activity::what(&items);
        let (rid, waiting) = crate::party::request(&id, &who, crate::auth::voter_key(&who, peer), items).ok_or_else(|| not_found("party"))?;
        let _ = s.zones.send(&id, Cmd::Refresh);
        crate::activity::log(&s, &who, "request", Some(&id), None, format!("asked for {desc}"));
        return Ok(Json(json!({ "requested": rid, "waiting": waiting, "queued": 0 })));
    }
    let desc = crate::activity::what(&items);
    let (kind, text) = match b.mode {
        QueueMode::Replace => ("play", format!("played {desc}")),
        QueueMode::Next => ("add", format!("added {desc} to play next")),
        QueueMode::Append => ("add", format!("added {desc}")),
    };
    let cmd = match b.mode {
        QueueMode::Replace => Cmd::SetQueue { items, start: b.start, position_ms: 0, play: true },
        QueueMode::Next => Cmd::InsertNext(items),
        QueueMode::Append => Cmd::Append(items),
    };
    s.zones.send(&id, cmd)?;
    crate::activity::log(&s, &who, kind, Some(&id), None, text);
    crate::sessions::auto_join(&s, &who, &id);
    Ok(Json(json!({ "queued": n })))
}

async fn zone_clear(State(s): State<AppState>, Path(id): Path<String>, axum::Extension(who): axum::Extension<crate::auth::Who>) -> Result<StatusCode, ApiError> {
    // clearing what plays is replacing it; an idle queue is only tidied
    let idle = s.zones.snapshot(&id).map(|z| z.state == crate::zone::PlayState::Stopped).unwrap_or(true);
    crate::permissions::require(s.zones.settings(), &who, if idle { crate::permissions::Cap::Reorder } else { crate::permissions::Cap::Replace })?;
    s.zones.send(&id, Cmd::Clear)?;
    crate::activity::log(&s, &who, "clear", Some(&id), None, "cleared the queue");
    Ok(StatusCode::NO_CONTENT)
}

async fn zone_remove(State(s): State<AppState>, Path((id, index)): Path<(String, usize)>) -> Result<StatusCode, ApiError> {
    s.zones.send(&id, Cmd::Remove(index))?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct QueueMove {
    from: usize,
    to: usize,
}

/// Reorder the queue (drag and drop). Not for queues the speakers play from themselves.
async fn zone_move(State(s): State<AppState>, Path(id): Path<String>, Json(b): Json<QueueMove>) -> Result<StatusCode, ApiError> {
    let snap = s.zones.snapshot(&id).ok_or_else(|| not_found("zone"))?;
    if snap.external.is_some() {
        return Err(ApiError(StatusCode::CONFLICT, "the speakers play this queue themselves; it can't be reordered here".into()));
    }
    if b.from >= snap.queue.len() || b.to >= snap.queue.len() {
        return Err(ApiError(StatusCode::BAD_REQUEST, "position out of range".into()));
    }
    s.zones.send(&id, Cmd::Move { from: b.from, to: b.to })?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
enum Control {
    Play,
    Pause,
    PlayPause,
    Stop,
    Next,
    Previous,
    Jump {
        index: usize,
    },
    Seek {
        position_ms: u64,
    },
    Repeat {
        mode: Repeat,
    },
    Shuffle {
        enabled: bool,
    },
    /// Set every output in the zone to the same volume.
    Volume {
        volume: u32,
    },
}

async fn zone_control(State(s): State<AppState>, Path(id): Path<String>, axum::Extension(who): axum::Extension<crate::auth::Who>, Json(c): Json<Control>) -> Result<StatusCode, ApiError> {
    let cap = match c {
        Control::Play | Control::Pause | Control::PlayPause | Control::Stop => crate::permissions::Cap::Pause,
        _ => crate::permissions::Cap::Control,
    };
    crate::permissions::require(s.zones.settings(), &who, cap)?;
    // zone limits (multi-user phase 7): quiet hours allow pausing, stopping and a lower volume
    let playing = s.zones.snapshot(&id).is_some_and(|z| z.state == crate::zone::PlayState::Playing);
    match &c {
        Control::Volume { volume } => crate::zonelimits::require_volume(&s, &who, &id, *volume)?,
        Control::Play | Control::Next | Control::Previous | Control::Jump { .. } | Control::Seek { .. } => crate::zonelimits::require_play(&s, &who, &id)?,
        Control::PlayPause if !playing => crate::zonelimits::require_play(&s, &who, &id)?,
        _ => {}
    }
    let starts = matches!(c, Control::Play | Control::Jump { .. }) || (matches!(c, Control::PlayPause) && !playing);
    // a zone playing one of Hearth's Spotify devices: Spotify is the queue (Spotify Connect)
    if let Some(r) = spotify_control(&s, &id, &c).await? {
        return Ok(r);
    }
    let snap = s.zones.snapshot(&id);
    let current = snap.as_ref().and_then(|z| z.now_playing.clone()).map(|q| crate::activity::what(&[q]));
    let logged = match &c {
        Control::Next => Some(("skip", format!("skipped {}", current.clone().unwrap_or_else(|| "a track".into())))),
        Control::Previous => Some(("skip", "went back a track".to_string())),
        Control::Jump { index } => {
            Some(("skip", format!("jumped to {}", snap.as_ref().and_then(|z| z.queue.get(*index).cloned()).map(|q| crate::activity::what(&[q])).unwrap_or_else(|| "a track".into()))))
        }
        Control::Stop => Some(("stop", "stopped playing".to_string())),
        _ => None,
    };
    let cmd = match c {
        Control::Play => Cmd::Play,
        Control::Pause => Cmd::Pause,
        Control::PlayPause => Cmd::PlayPause,
        Control::Stop => Cmd::Stop,
        Control::Next => Cmd::Next,
        Control::Previous => Cmd::Previous,
        Control::Jump { index } => Cmd::Jump(index),
        Control::Seek { position_ms } => Cmd::Seek(position_ms),
        Control::Repeat { mode } => Cmd::SetRepeat(mode),
        Control::Shuffle { enabled } => Cmd::SetShuffle(enabled),
        Control::Volume { volume } => {
            let snap = s.zones.snapshot(&id).ok_or_else(|| not_found("zone"))?;
            for o in snap.outputs {
                if let Some(out) = s.zones.output(&o.id) {
                    out.set_volume(volume);
                }
            }
            Cmd::Refresh
        }
    };
    s.zones.send(&id, cmd)?;
    if let Some((kind, text)) = logged {
        crate::activity::log(&s, &who, kind, Some(&id), None, text);
    }
    if starts {
        crate::sessions::auto_join(&s, &who, &id);
    }
    Ok(StatusCode::NO_CONTENT)
}

/// Controls on a zone that plays a Spotify device go to Spotify (the page, or the Web API for
/// shuffle and repeat); `None` for every other zone.
async fn spotify_control(s: &AppState, zone: &str, c: &Control) -> Result<Option<StatusCode>, ApiError> {
    let on_spotify = s.zones.snapshot(zone).and_then(|z| z.input).is_some_and(|i| i.starts_with("spotify:"));
    if !on_spotify {
        return Ok(None);
    }
    let (action, value) = match c {
        Control::Play => ("play", None),
        Control::Pause => ("pause", None),
        Control::PlayPause => ("playpause", None),
        Control::Next => ("next", None),
        Control::Previous => ("previous", None),
        Control::Seek { position_ms } => ("seek", Some(*position_ms)),
        Control::Stop => ("stop", None),
        Control::Shuffle { .. } | Control::Repeat { .. } => {
            let dev = s.spotify.devices.for_zone(zone).ok_or_else(|| not_found("Spotify device"))?;
            let sid = dev.status().spotify_id.ok_or_else(|| ApiError(StatusCode::CONFLICT, format!("{} isn't ready in Spotify", dev.conf.name)))?;
            let account = s.spotify.account.clone();
            let c2 = match c {
                Control::Shuffle { enabled } => Ok(*enabled),
                Control::Repeat { mode } => Err(match mode {
                    Repeat::Off => "off",
                    Repeat::All => "context",
                    Repeat::One => "track",
                }),
                _ => unreachable!(),
            };
            blocking(move || {
                dev.call(&sid, |sid| match c2 {
                    Ok(on) => crate::spotify::webapi::shuffle(&account, sid, on),
                    Err(mode) => crate::spotify::webapi::repeat(&account, sid, mode),
                })
            })
            .await?;
            return Ok(Some(StatusCode::NO_CONTENT));
        }
        _ => return Ok(None),
    };
    let (devices, zone2) = (s.spotify.devices.clone(), zone.to_string());
    let handled = blocking(move || devices.control(&zone2, action, value)).await?;
    Ok(handled.then_some(StatusCode::NO_CONTENT))
}

#[derive(Deserialize)]
struct GroupBody {
    /// Zones to merge into this one.
    #[serde(default)]
    zones: Vec<String>,
    /// Alternatively: outputs whose current zones should be merged into this one.
    #[serde(default)]
    outputs: Vec<String>,
}

async fn zone_group(State(s): State<AppState>, Path(id): Path<String>, axum::Extension(who): axum::Extension<crate::auth::Who>, Json(b): Json<GroupBody>) -> ApiResult<Value> {
    let mut others = b.zones;
    for o in &b.outputs {
        let z = s.zones.zone_of_output(o).ok_or_else(|| not_found("output"))?;
        if z != id && !others.contains(&z) {
            others.push(z);
        }
    }
    for z in &others {
        crate::zonelimits::require_control(&s, &who, z)?;
    }
    let zones = s.zones.clone();
    let snap = tokio::task::spawn_blocking(move || zones.group(&id, &others)).await.map_err(|e| ApiError(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))??;
    Ok(Json(json!(snap)))
}

async fn zone_ungroup(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult<Value> {
    let zones = s.zones.clone();
    let new = tokio::task::spawn_blocking(move || zones.ungroup(&id)).await.map_err(|e| ApiError(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))??;
    Ok(Json(json!({ "new_zones": new })))
}

#[derive(Deserialize)]
struct SplitBody {
    output: String,
}

async fn zone_split(State(s): State<AppState>, Path(id): Path<String>, Json(b): Json<SplitBody>) -> ApiResult<Value> {
    let new = s.zones.split(&id, &b.output)?;
    Ok(Json(json!({ "new_zone": new })))
}

#[derive(Deserialize)]
struct RenameBody {
    /// New name; empty string restores the generated name.
    name: String,
}

async fn zone_rename(State(s): State<AppState>, Path(id): Path<String>, Json(b): Json<RenameBody>) -> ApiResult<Value> {
    let zones = s.zones.clone();
    Ok(Json(json!(blocking(move || zones.rename(&id, &b.name)).await?)))
}

#[derive(Deserialize)]
struct IconBody {
    /// Icon id from the client's icon set; null or empty restores the default.
    icon: Option<String>,
}

async fn zone_icon(State(s): State<AppState>, Path(id): Path<String>, Json(b): Json<IconBody>) -> ApiResult<Value> {
    let zones = s.zones.clone();
    let icon = b.icon.filter(|i| !i.is_empty());
    if icon.as_deref().is_some_and(|i| !crate::zone::valid_icon(i)) {
        return Err(ApiError(StatusCode::BAD_REQUEST, "invalid icon name".into()));
    }
    Ok(Json(json!(blocking(move || zones.set_icon(&id, icon.as_deref())).await?)))
}

#[derive(Deserialize)]
struct TransferBody {
    to: String,
}

async fn zone_transfer(State(s): State<AppState>, Path(id): Path<String>, axum::Extension(who): axum::Extension<crate::auth::Who>, Json(b): Json<TransferBody>) -> Result<StatusCode, ApiError> {
    // playing on in the other zone: that zone's limits too
    crate::zonelimits::require_play(&s, &who, &b.to)?;
    s.zones.transfer(&id, &b.to)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn stream(State(s): State<AppState>, path: Path<String>, headers: axum::http::HeaderMap) -> Response {
    crate::stream::handler(State(s.hub.clone()), path, headers).await
}

async fn ws(State(s): State<AppState>, upgrade: WebSocketUpgrade) -> Response {
    upgrade.on_upgrade(move |socket| ws_session(s, socket))
}

async fn ws_session(s: AppState, mut socket: WebSocket) {
    // Subscribe before taking the snapshot so no event falls in between.
    let mut rx = s.events.subscribe();
    for zone in s.zones.snapshots() {
        let msg = serde_json::to_string(&Event::ZoneChanged { zone }).unwrap();
        if socket.send(Message::Text(msg.into())).await.is_err() {
            return;
        }
    }
    loop {
        tokio::select! {
            ev = rx.recv() => match ev {
                Ok(ev) => {
                    let msg = serde_json::to_string(&ev).unwrap();
                    if socket.send(Message::Text(msg.into())).await.is_err() {
                        return;
                    }
                }
                Err(RecvError::Lagged(_)) => {
                    // Client fell behind: resend full state.
                    for zone in s.zones.snapshots() {
                        let msg = serde_json::to_string(&Event::ZoneChanged { zone }).unwrap();
                        if socket.send(Message::Text(msg.into())).await.is_err() {
                            return;
                        }
                    }
                }
                Err(RecvError::Closed) => return,
            },
            msg = socket.recv() => match msg {
                Some(Ok(Message::Close(_))) | None | Some(Err(_)) => return,
                _ => {}
            },
        }
    }
}
