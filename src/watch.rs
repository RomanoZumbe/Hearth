//! Keeps the library current without manual rescans:
//! - file-system notifications (inotify on Linux, ReadDirectoryChangesW on Windows) for local folders: a rescan starts 5 s after the last
//!   change, so copying an album triggers one scan;
//! - a periodic rescan (`rescan_minutes`) for network shares (NFS/SMB don't report changes made
//!   on the server; Windows shares aren't watched at all, the platform says which they are). Rescans only look at modification times, so unchanged files cost little.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use crossbeam_channel::{RecvTimeoutError, unbounded};
use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher};

use crate::api::{AppState, start_scan};

const QUIET: Duration = Duration::from_secs(5);

pub fn start(state: AppState, dirs: Vec<PathBuf>, rescan_minutes: u64, rt: tokio::runtime::Handle) {
    std::thread::Builder::new()
        .name("library-watch".into())
        .spawn(move || {
            let _guard = rt.enter(); // start_scan uses tokio's blocking pool
            let (tx, rx) = unbounded::<()>();
            let watcher = RecommendedWatcher::new(
                move |res: notify::Result<notify::Event>| {
                    if let Ok(ev) = res {
                        if matches!(ev.kind, EventKind::Create(_) | EventKind::Modify(_) | EventKind::Remove(_)) {
                            let _ = tx.send(());
                        }
                    }
                },
                notify::Config::default(),
            );
            let _watcher = match watcher {
                Ok(mut w) => {
                    for d in &dirs {
                        if hearth_core::platform::current().system.unreliable_watch(d) {
                            tracing::info!("{} is a network share: rescanned every {rescan_minutes} min instead of watched", d.display());
                            continue;
                        }
                        match w.watch(d, RecursiveMode::Recursive) {
                            Ok(()) => tracing::info!("watching {} for changes", d.display()),
                            Err(e) => tracing::warn!("can't watch {}: {e}", d.display()),
                        }
                    }
                    Some(w)
                }
                Err(e) => {
                    tracing::warn!("file watching unavailable: {e}");
                    None
                }
            };
            let periodic = (rescan_minutes > 0).then(|| Duration::from_secs(rescan_minutes * 60));
            let mut last_scan = Instant::now();
            let mut dirty_since: Option<Instant> = None;
            loop {
                match rx.recv_timeout(Duration::from_secs(1)) {
                    Ok(()) => dirty_since = Some(Instant::now()),
                    Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => {
                        std::thread::sleep(Duration::from_secs(1)); // watcher gone: periodic only
                    }
                }
                while rx.try_recv().is_ok() {
                    dirty_since = Some(Instant::now());
                }
                let changed = dirty_since.is_some_and(|t| t.elapsed() >= QUIET);
                let due = periodic.is_some_and(|p| last_scan.elapsed() >= p);
                if (changed || due) && start_scan(&state) {
                    tracing::info!("library rescan ({})", if changed { "files changed" } else { "periodic" });
                    dirty_since = None;
                    last_scan = Instant::now();
                }
            }
        })
        .expect("spawn library watcher");
}
