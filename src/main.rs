use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use anyhow::Result;
use clap::Parser;
use tower_http::services::ServeDir;
use tracing_subscriber::EnvFilter;

use hearth::api::{self, AppState};
use hearth::library::Library;
use hearth::stream::StreamHub;
use hearth::zone::ZoneManager;
use hearth::{config, endpoint, output, upnp};

#[derive(Parser)]
#[command(name = "hearth", version = hearth::version::full(), about = "Hearth local music server")]
struct Args {
    /// Config file (TOML). Optional: without one, Hearth uses ./hearth.toml or
    /// $HEARTH_DATA/hearth.toml when there, else the defaults and the HEARTH_* environment
    /// variables (HEARTH_DATA, HEARTH_MUSIC, HEARTH_PORT, HEARTH_NAME, HEARTH_PLUGINS).
    #[arg(short, long)]
    config: Option<PathBuf>,
    /// Scan the library, print stats and exit.
    #[arg(long)]
    scan_only: bool,
    /// List detected outputs and exit.
    #[arg(long)]
    list_outputs: bool,
    /// The data folder (as HEARTH_DATA). The Windows service passes it.
    #[arg(long, value_name = "DIR")]
    data_dir: Option<PathBuf>,
    /// Write the log to daily files in DIR (kept 7 days) instead of the console. The Windows
    /// service passes it.
    #[arg(long, value_name = "DIR")]
    log_dir: Option<PathBuf>,
    #[command(subcommand)]
    cmd: Option<Cmd>,
}

#[derive(clap::Subcommand)]
enum Cmd {
    /// A stdio proxy to Hearth's MCP endpoint, for AI tools that only start local servers
    /// (e.g. Claude Desktop): one JSON-RPC message per line in and out.
    McpStdio {
        /// Hearth's MCP address, e.g. http://hearth.local:9330/api/plugins/mcp/r/mcp
        #[arg(long)]
        url: String,
        /// A file holding your Hearth API token (or set HEARTH_TOKEN).
        #[arg(long)]
        token_file: Option<PathBuf>,
    },
    /// Hearth as a system service (Windows; on Linux install.sh sets up systemd).
    Service {
        #[command(subcommand)]
        action: ServiceCmd,
    },
}

#[derive(clap::Subcommand)]
enum ServiceCmd {
    /// Set up the "Hearth" service: started with the machine, as the virtual account
    /// NT SERVICE\Hearth, data in %ProgramData%\Hearth (or --data-dir).
    Install,
    /// Stop and remove the service (the data stays).
    Uninstall,
    Start,
    Stop,
}

const SERVICE: &str = "Hearth";

fn service(action: &ServiceCmd, data_dir: Option<PathBuf>) -> Result<()> {
    let svc = &hearth_core::platform::current().service;
    match action {
        ServiceCmd::Install => {
            let data = data_dir.or_else(|| hearth_core::platform::current().system.service_data_dir(SERVICE)).ok_or_else(|| anyhow::anyhow!("give the data folder with --data-dir"))?;
            let logs = data.join("logs");
            svc.install(&hearth_core::platform::ServiceSpec {
                name: SERVICE.into(),
                display_name: "Hearth music server".into(),
                description: "Hearth, the local music server: plays your music library on the speakers at home.".into(),
                args: vec!["--data-dir".into(), data.to_string_lossy().into_owned(), "--log-dir".into(), logs.to_string_lossy().into_owned()],
                data_dir: Some(data.clone()),
            })?;
            println!("service {SERVICE} installed (data in {}); start it with: hearth service start", data.display());
        }
        ServiceCmd::Uninstall => {
            svc.uninstall(SERVICE)?;
            println!("service {SERVICE} removed; the data stays");
        }
        ServiceCmd::Start => svc.start(SERVICE)?,
        ServiceCmd::Stop => svc.stop(SERVICE)?,
    }
    Ok(())
}

/// `--data-dir` (how the Windows service runs, like install.sh's layout on Linux): the data
/// there (also the working folder), the program's own files (web app, themes and plugins that
/// come with Hearth) next to the program; the bundled themes and plugins are copied into the
/// data folder, refreshed on every start, so users' own stay beside them. Variables already set
/// win. Runs before any thread starts (the configuration reads these variables).
fn service_layout(data: &std::path::Path) -> Result<()> {
    std::fs::create_dir_all(data)?;
    let exe_dir = std::env::current_exe()?.parent().map(std::path::Path::to_path_buf).unwrap_or_default();
    let set = |k: &str, v: PathBuf| {
        if std::env::var_os(k).is_none() {
            unsafe { std::env::set_var(k, v) };
        }
    };
    set("HEARTH_DATA", data.to_path_buf());
    set("HEARTH_WEB_ROOT", exe_dir.join("web"));
    set("HEARTH_THEMES_DIR", data.join("themes"));
    set("HEARTH_PLUGINS", data.join("plugins"));
    set("HEARTH_BRIDGE_BUILDS", data.join("bridge-builds"));
    for dir in ["themes", "plugins"] {
        copy_tree(&exe_dir.join(dir), &data.join(dir));
    }
    std::env::set_current_dir(data)?;
    Ok(())
}

/// Copy a folder's files over another's (missing source: nothing).
fn copy_tree(from: &std::path::Path, to: &std::path::Path) {
    for e in walkdir::WalkDir::new(from).into_iter().filter_map(|e| e.ok()) {
        let Ok(rel) = e.path().strip_prefix(from) else { continue };
        let dst = to.join(rel);
        let _ = if e.file_type().is_dir() { std::fs::create_dir_all(&dst) } else { std::fs::copy(e.path(), &dst).map(|_| ()) };
    }
}

fn main() -> Result<()> {
    let args = Args::parse();
    if let Some(Cmd::Service { action }) = &args.cmd {
        return service(action, args.data_dir.clone());
    }
    if let Some(d) = &args.data_dir {
        service_layout(d)?;
    }
    // run as the system's service when it started us (Windows), else directly
    let result = std::sync::Arc::new(std::sync::Mutex::new(None));
    let r2 = result.clone();
    hearth_core::platform::current().service.run(
        SERVICE,
        Box::new(move || {
            let r = tokio::runtime::Builder::new_multi_thread().enable_all().build().map_err(anyhow::Error::from).and_then(|rt| {
                let r = rt.block_on(run(args));
                // threads still serving a stream or waiting on a device don't hold up the end
                rt.shutdown_timeout(std::time::Duration::from_secs(2));
                r
            });
            if let Err(e) = &r {
                tracing::error!("{e:#}");
                hearth_core::platform::current().service.log_event(SERVICE, true, &format!("Hearth stopped: {e:#}"));
            }
            *r2.lock().unwrap() = Some(r);
        }),
    );
    let r = result.lock().unwrap().take();
    r.unwrap_or(Ok(()))
}

async fn run(args: Args) -> Result<()> {
    // the MCP proxy: stdout belongs to the protocol, so no logging set up at all
    if let Some(Cmd::McpStdio { url, token_file }) = &args.cmd {
        let (url, token_file) = (url.clone(), token_file.clone());
        return tokio::task::spawn_blocking(move || hearth::mcpstdio::run(&url, token_file.as_deref())).await?;
    }
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    match &args.log_dir {
        Some(dir) => {
            let file = hearth_core::logfile::DailyFile::new(dir, "hearth")?;
            tracing_subscriber::fmt().with_env_filter(filter).with_ansi(false).with_writer(std::sync::Mutex::new(file)).init();
        }
        None => tracing_subscriber::fmt().with_env_filter(filter).init(),
    }
    tracing::info!("Hearth {}", hearth::version::full());
    let loaded = config::Config::resolve(args.config.as_deref())?;
    let mut cfg = loaded.cfg;
    match &loaded.file {
        Some(f) => tracing::info!("config: {}", f.display()),
        None => tracing::info!("config: no file, the defaults"),
    }
    if !loaded.env.is_empty() {
        tracing::info!("from the environment: {}", loaded.env.join(", "));
    }
    if let Some(d) = &loaded.data_dir {
        std::fs::create_dir_all(d).map_err(|e| anyhow::anyhow!("can't create the data folder {}: {e}", d.display()))?;
        tracing::info!("data folder: {}", d.display());
    }
    hearth::setup::set_configured(loaded.file.is_some() && !cfg.music_dirs.is_empty());

    if args.list_outputs {
        for o in output::discover(cfg.local_outputs, cfg.all_alsa_devices, cfg.null_outputs) {
            println!("{:<40} {:?}  {}", o.id, o.kind, o.device_name());
        }
        return Ok(());
    }

    let lib = Arc::new(Library::open(&cfg.database, cfg.music_dirs.clone())?);
    // folders added in the web app, and a name given there, are in the settings table
    {
        let settings = hearth::settings::Settings::open(&cfg.database)?;
        lib.set_added_dirs(hearth::setup::added_dirs(&settings));
        if let Some(n) = settings.kv("server_name").filter(|n| !n.trim().is_empty()) {
            cfg.name = n;
        }
    }
    if lib.music_dirs().is_empty() {
        tracing::info!("no music folder yet: add one in the web app (setup or Settings → Music folders), or set HEARTH_MUSIC");
    }
    hearth::drafts::init(cfg.staging_dir.clone().unwrap_or_else(|| cfg.database.parent().map(|p| p.join("staging")).unwrap_or_else(|| "staging".into())));
    if args.scan_only {
        let st = lib.scan(|n| eprint!("\rscanned {n} files"))?;
        eprintln!();
        println!("{}", serde_json::to_string_pretty(&serde_json::json!({ "scan": st, "library": lib.stats()? }))?);
        return Ok(());
    }

    let (events, _) = tokio::sync::broadcast::channel(256);
    // Sound cards and audio inputs now; the watcher below follows them being plugged in or out.
    let devices_now = hearth::devices::Snapshot::take(cfg.local_outputs, cfg.inputs, cfg.all_alsa_devices);
    let mut outputs: Vec<_> = devices_now.outputs.iter().map(output::local::output).collect();
    outputs.extend((1..=cfg.null_outputs).map(output::null::output));
    tracing::info!("{} output(s): {}", outputs.len(), outputs.iter().map(|o| o.device_name()).collect::<Vec<_>>().join(", "));
    let settings = Arc::new(hearth::settings::Settings::open(&cfg.database)?);
    if let Some(rg) = settings.kv("replaygain").and_then(|j| serde_json::from_str(&j).ok()) {
        hearth::replaygain::set(rg);
    }
    // per-speaker buffers (playback fine-tuning): "balanced" is what the config says
    hearth::buffering::set_balanced(cfg.lead_ms, cfg.network_buffer_ms, cfg.browser_buffer_ms);
    hearth::buffering::init(settings.clone());
    let zones = ZoneManager::new(outputs, events.clone(), cfg.lead_ms, settings.clone());
    hearth::capture::set_events(events.clone());
    hearth::bridge::init(settings.clone(), events.clone());
    if cfg.inputs {
        hearth::inputs::start(settings.clone(), devices_now.inputs.clone());
    }
    // Volume changed on a device itself (volume keys, desktop mixer): refresh its zone.
    {
        let zones = zones.clone();
        output::on_volume_changed(move |id| {
            if let Some(z) = zones.zone_of_output(id) {
                let _ = zones.send(&z, hearth::zone::Cmd::Refresh);
            }
        });
    }
    // Sound cards with their own mixer use it for Hearth's volume (unless switched off).
    for e in zones.output_entries().into_iter().filter(|e| e.info.kind == output::OutputKind::Local) {
        if let Some(o) = zones.output(&e.info.id) {
            output::local::setup_volume(&o, settings.output_device_volume(&o.id) != Some(false));
            output::local::setup_exclusive(&o, settings.output_exclusive(&o.id));
        }
    }
    if cfg.local_outputs || cfg.inputs {
        let zones = zones.clone();
        let settings = settings.clone();
        hearth::devices::watch(devices_now, cfg.local_outputs, cfg.inputs, cfg.all_alsa_devices, std::time::Duration::from_secs(3), move |c| {
            for d in &c.added_outputs {
                let o = output::local::output(d);
                output::local::setup_volume(&o, settings.output_device_volume(&o.id) != Some(false));
                output::local::setup_exclusive(&o, settings.output_exclusive(&o.id));
                zones.add_output(o);
            }
            for id in &c.removed_outputs {
                zones.remove_output(&output::local::output_id(id));
            }
            if !c.added_inputs.is_empty() || !c.removed_inputs.is_empty() {
                hearth::inputs::devices_changed(&c.added_inputs, &c.removed_inputs);
            }
        });
    }
    let http_port = cfg.listen.rsplit(':').next().and_then(|p| p.parse().ok()).unwrap_or(9330);
    let access_key: Option<Arc<str>> = cfg.access_key.as_deref().map(str::trim).filter(|k| !k.is_empty()).map(Arc::from);
    if access_key.is_some() {
        tracing::info!("access key required for the API and endpoints");
    }
    hearth::auth::init(access_key.as_deref(), cfg.guest_networks.as_deref())?;
    hearth::bridge::set_web(http_port, access_key.is_some());
    hearth::bridge::watch_activity(zones.clone(), events.subscribe());
    hearth::bridge::set_builds_dir(cfg.bridge_builds.clone());
    hearth::update::start(cfg.update_check, &cfg.release_api, &cfg.install_type, zones.settings().clone());
    if cfg.endpoint_port != 0 {
        endpoint::start(zones.clone(), cfg.endpoint_port, cfg.name.clone(), http_port, access_key.clone())?;
    }
    // built-in plugins switched off in Settings → Plugins (read before anything starts)
    hearth::builtins::load(&cfg.database);
    let on = hearth::builtins::on;
    hearth::snapcast::init(zones.clone(), cfg.snapcast && on("core.snapcast"), cfg.snapcast_port, cfg.snapcast_announce, cfg.lead_ms, &cfg.name);
    let hub = Arc::new(StreamHub::default());
    let upnp = (cfg.upnp && on("core.upnp")).then(|| upnp::start(zones.clone(), hub.clone(), http_port, cfg.upnp_allow.clone(), cfg.upnp_devices.clone()));
    if (cfg.cast || !cfg.cast_devices.is_empty()) && on("core.cast") {
        hearth::cast::start(zones.clone(), hub.clone(), http_port, cfg.cast_devices.clone(), cfg.cast);
    }
    if (cfg.mpd || !cfg.mpd_hosts.is_empty()) && on("core.mpd") {
        hearth::mpd::start(zones.clone(), hub.clone(), http_port, cfg.mpd_hosts.clone(), cfg.mpd);
    }
    // Home Assistant's media players as outputs (idle until set up in Settings)
    if on("core.homeassistant") {
        hearth::homeassistant::start(zones.settings().clone(), zones.clone(), hub.clone(), events.clone(), http_port);
    }
    hearth::metadata::set_contact(cfg.metadata_contact.clone());
    hearth::eqassign::init(zones.settings().clone(), lib.clone());
    {
        let zones = zones.clone();
        hearth::recognize::init(Box::new(move |input| zones.input_meta_changed(input)));
    }
    {
        let zones = zones.clone();
        hearth::media::init(lib.clone(), Box::new(move |input| zones.input_meta_changed(input)));
    }
    if on("core.recognition") {
        hearth::acoustid::start(lib.clone());
    }
    hearth::plays::start(lib.clone(), zones.clone(), events.clone());
    hearth::party::start(zones.clone(), events.clone());
    hearth::sessions::start(zones.clone());
    hearth::recorder::init(lib.clone(), zones.settings().clone(), events.clone());
    hearth::auth::migrate_favorites(&lib, zones.settings());
    {
        // the listening history of live inputs
        let (lib, zones, ev) = (lib.clone(), zones.clone(), events.clone());
        let _ = lib.close_open_history();
        let _ = lib.prune_history();
        hearth::recognize::on_history(Box::new(move |e| {
            use hearth::recognize::HistoryEvent as H;
            let input = match &e {
                H::Started { input_id, .. } | H::Art { input_id, .. } | H::Ended { input_id, .. } | H::Discard { input_id } => input_id.clone(),
            };
            let r = match e {
                H::Started { input_id, title, artist, album, source, player, mbid, at } => {
                    let name = hearth::capture::get(&input_id).map(|s| s.name.clone()).unwrap_or_else(|| input_id.clone());
                    let zone_names = zones.zones_playing_input(&input_id).join(", ");
                    // whose listening: who started the input on its zone (for Spotify: the
                    // person its plays count for), plus a shared session's members
                    let who = zones.input_listener(&input_id);
                    let _ = lib.prune_history();
                    lib.heard_start(&hearth::library::history::Started {
                        input_id: &input_id,
                        input_name: &name,
                        zones: &zone_names,
                        title: &title,
                        artist: &artist,
                        album: &album,
                        source: &source,
                        player: player.as_deref(),
                        mbid: mbid.as_deref(),
                        at,
                        medium: hearth::media::current(&input_id).map(|m| m.id).as_deref(),
                        user_id: who.user_id,
                        user_name: who.user_name.as_deref(),
                        along: hearth::library::plays::along_text(&who.along),
                        zone_id: who.zone_id.as_deref(),
                        outputs: (!who.outputs.is_null()).then(|| who.outputs.to_string()),
                    })
                    .map(|_| ())
                }
                H::Art { input_id, hash, mime, data } => lib.heard_art(&input_id, hash, mime, &data),
                H::Ended { input_id, at } => lib.heard_end(&input_id, at),
                H::Discard { input_id } => lib.heard_discard(&input_id),
            };
            match r {
                Ok(()) => {
                    let _ = ev.send(hearth::events::Event::HistoryChanged { input_id: input });
                }
                Err(e) => tracing::warn!("listening history: {e:#}"),
            }
        }));
    }
    if cfg.online_artwork {
        hearth::metadata::start(lib.clone(), events.clone(), cfg.metadata_contact.clone());
    }
    if cfg.audio_analysis {
        hearth::analysis::start(lib.clone(), events.clone());
    }
    if cfg.online_genres && on("core.metadata") {
        hearth::genres::start(lib.clone(), events.clone());
    }
    if cfg.capture {
        hearth::capture::register_local(&cfg.name);
    }
    let spotify = hearth::spotify::Spotify::new(settings.clone(), hearth::spotify::devices::Launch::from_config(&cfg));
    if on("core.spotify") {
        spotify.start();
        hearth::spotify::library::start(lib.clone(), spotify.account.clone(), events.clone());
    }
    spotify.devices.attach(zones.clone(), events.subscribe());
    let services = hearth::services::Services::new(settings.clone(), spotify.account.clone());
    // HTTPS next to HTTP; a bad certificate only disables HTTPS.
    let tls = cfg.https_listen.as_ref().and_then(|listen| {
        let data_dir = cfg.database.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(std::path::Path::new("."));
        match hearth::tls::server_config(cfg.tls_cert.as_deref(), cfg.tls_key.as_deref(), data_dir) {
            Ok((tc, source)) => {
                let port = listen.rsplit(':').next().and_then(|p| p.parse::<u16>().ok());
                Some((listen.clone(), tc, source, port))
            }
            Err(e) => {
                tracing::error!("HTTPS disabled: {e:#}");
                None
            }
        }
    });
    let https_port = tls.as_ref().and_then(|t| t.3);
    let plugins = match hearth::plugins::Plugins::open(&cfg.database, cfg.plugins_dir.clone()) {
        Ok(p) => Some(p),
        Err(e) => {
            tracing::warn!("plugins unavailable: {e:#}");
            None
        }
    };
    // USB serial devices on bridges, for the plugins that declare them
    hearth::serial::init(events.clone());
    if let Some(p) = &plugins {
        p.sync_serial();
    }
    // plugin backends (WASM), next to the database for their compile cache
    #[cfg(feature = "plugins")]
    if let Some(p) = &plugins {
        let data_dir = cfg.database.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(std::path::Path::new("."));
        hearth::wasmhost::start(p.clone(), events.clone(), data_dir, lib.clone(), zones.clone());
    }
    hearth::announcements::configure(cfg.announce_max_volume, cfg.announce_allow_public);
    if cfg.mdns_announce {
        hearth::announce::start(zones.settings(), &cfg.name, http_port, https_port);
    }
    let state = AppState {
        lib,
        themes_dir: cfg.themes_dir.clone(),
        services,
        spotify,
        hub,
        upnp,
        zones: zones.clone(),
        events,
        scanning: Arc::new(AtomicBool::new(false)),
        online_info: cfg.online_info,
        artist_news: cfg.artist_news,
        access_key: access_key.clone(),
        app_dir: cfg.app_dir.clone(),
        server_name: cfg.name.clone(),
        https_port,
        plugins,
    };
    api::start_scan(&state);
    if on("core.recording") {
        // the rip runs on its own thread: the scan is started inside the runtime
        let (st, rt) = (state.clone(), tokio::runtime::Handle::current());
        hearth::ripper::start(
            state.lib.clone(),
            zones.settings().clone(),
            state.events.clone(),
            Box::new(move || {
                let _guard = rt.enter();
                api::start_scan(&st);
            }),
        );
    }
    hearth::alarms::start(state.clone());
    hearth::watch::start(state.clone(), state.lib.music_dirs(), cfg.rescan_minutes, tokio::runtime::Handle::current());

    // Web files are revalidated on every load (cheap: ETag → 304), so an updated web app shows up
    // without a forced reload; API responses set their own caching.
    let web = tower_http::set_header::SetResponseHeader::if_not_present(ServeDir::new(&cfg.web_root), axum::http::header::CACHE_CONTROL, axum::http::HeaderValue::from_static("no-cache"));
    let fresh_setup = !hearth::setup::done(&state);
    let app = api::router(state).fallback_service(web);
    if let Some((listen, tc, source, _)) = tls {
        let how = match &source {
            hearth::tls::Source::Files => "certificate from tls_cert".to_string(),
            hearth::tls::Source::SelfSigned { names, .. } => format!("self-signed certificate for {}", names.join(", ")),
        };
        tracing::info!("listening on https://{listen} ({how})");
        let app = app.clone();
        tokio::spawn(async move {
            if let Err(e) = hearth::tls::serve(&listen, app, tc).await {
                tracing::error!("HTTPS stopped: {e:#}");
            }
        });
    }
    let listener = tokio::net::TcpListener::bind(&cfg.listen).await?;
    tracing::info!("listening on http://{}", cfg.listen);
    {
        let host = match cfg.listen.rsplit_once(':').map(|(h, _)| h) {
            Some("0.0.0.0") | Some("[::]") | None => config::lan_ip().map(|ip| ip.to_string()).unwrap_or_else(|| "localhost".into()),
            Some(h) => h.to_string(),
        };
        let fresh = fresh_setup;
        tracing::info!("{} http://{host}:{http_port}{}", if fresh { "Open" } else { "Hearth is at" }, if fresh { " to set up Hearth" } else { "" });
    }
    let (stopping, stopped) = tokio::sync::oneshot::channel::<()>();
    let serve = axum::serve(listener, app.into_make_service_with_connect_info::<std::net::SocketAddr>()).with_graceful_shutdown(async move {
        // Ctrl-C, or the system asking (SIGTERM from systemd or docker, the Windows service
        // manager): stop cleanly so zones are saved.
        let (tx, mut term) = tokio::sync::mpsc::unbounded_channel::<()>();
        hearth_core::platform::current().service.on_stop(Box::new(move || {
            let _ = tx.send(());
        }));
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = term.recv() => {}
        }
        tracing::info!("shutting down");
        let _ = stopping.send(());
    });
    // Graceful shutdown waits for every open connection, and some never end by themselves (the
    // web app's live updates, a speaker's stream): they get a few seconds, then Hearth stops.
    tokio::select! {
        r = serve => r?,
        _ = async {
            if stopped.await.is_ok() {
                tokio::time::sleep(SHUTDOWN_GRACE).await;
            } else {
                std::future::pending::<()>().await;
            }
        } => tracing::info!("connections still open after {} s (live updates, streams): closing them", SHUTDOWN_GRACE.as_secs()),
    }
    let z = zones.clone();
    tokio::task::spawn_blocking(move || z.shutdown()).await?;
    tracing::info!("stopped");
    Ok(())
}

/// How long open connections get to finish when Hearth stops.
const SHUTDOWN_GRACE: std::time::Duration = std::time::Duration::from_secs(3);
