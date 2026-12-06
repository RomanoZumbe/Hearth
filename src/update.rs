//! Update notice and bridge builds from releases (release plan, phase 7).
//!
//! - **The check:** once a day (the first a minute after start) Hearth asks the GitHub releases
//!   API (`release_api`, default github.com/RomanoZumbe/Hearth) which releases exist. Only that
//!   request goes out, with a User-Agent naming Hearth's version (GitHub asks for one); nothing
//!   about this server or its library is sent.
//! - **Switched off** by `update_check = false` (`HEARTH_UPDATE_CHECK=false`), which wins, or in
//!   Settings → About and updates (the settings table `update_check`). Then no request is made at all, also
//!   none for bridge builds.
//! - **The notice:** the newest release offered to this server, when it is newer by SemVer, with
//!   its notes and how to update this install type (`install_type`, or detected: Docker, the
//!   release archive, the Pi image, a source build). **Pre-releases** are offered only to a
//!   server that runs a pre-release itself (a release candidate or a development build).
//! - **Bridge builds:** the release of this very version (release builds only) carries the
//!   archives for aarch64 and x86_64. Their `hearth-bridge` is downloaded, checked against the
//!   release's `SHA256SUMS`, and put into `bridge_builds` (`hearth-bridge-<arch>` and `.version`,
//!   like `tools/publish_bridge.sh`), so Settings → Speakers offers it to bridges that run an older
//!   version. A build already there that is newer (published by hand) is kept.
//! - **API:** `GET /api/updates`, `PUT /api/updates {enabled}`, `POST /api/updates/check`, all
//!   for admins.
//!
//! Tests point `release_api` at a fake server; `HEARTH_TEST_VERSION` stands in for this build's
//! version here (as it does in the bridge).

use std::path::Path;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Extension, Json, Router};
use parking_lot::Mutex;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::api::{ApiError, ApiResult, AppState};
use crate::auth::Who;
use crate::settings::Settings;
use crate::version::Version;

/// Where releases are asked for, unless `release_api` says otherwise.
pub const DEFAULT_API: &str = "https://api.github.com/repos/RomanoZumbe/Hearth";
const RELEASES_PAGE: &str = "https://github.com/RomanoZumbe/Hearth/releases";
/// Settings table: "0" when an admin switched the check off.
const SETTING: &str = "update_check";
/// The bridge builds taken from a release.
const ARCHS: &[&str] = &["aarch64", "x86_64"];
const DAY_MS: i64 = 86_400_000;
/// After a failed check, the next try.
const RETRY_MS: i64 = 3_600_000;
/// The first check, after the server started.
const FIRST_DELAY: Duration = Duration::from_secs(60);
/// A release archive at most (they are about 20 MB).
const ARCHIVE_LIMIT: u64 = 512 << 20;

struct Updater {
    config_on: bool,
    api: String,
    install: String,
    settings: Arc<Settings>,
    state: Mutex<Checked>,
    /// One check at a time.
    busy: Mutex<()>,
}

#[derive(Default)]
struct Checked {
    /// When the last check ended (ms since the epoch).
    at: Option<i64>,
    error: Option<String>,
    releases: Vec<Release>,
    /// Per architecture: the bridge build from this version's release.
    bridges: Vec<Value>,
}

#[derive(Clone, Debug)]
struct Release {
    version: String,
    parsed: Version,
    name: String,
    notes: String,
    url: String,
    published: String,
    prerelease: bool,
    assets: Vec<Asset>,
}

#[derive(Clone, Debug)]
struct Asset {
    name: String,
    url: String,
}

static UPDATER: OnceLock<Updater> = OnceLock::new();

/// Set up the check (once, at start) and run it in the background while it is on.
pub fn start(config_on: bool, api: &str, install_type: &str, settings: Arc<Settings>) {
    let api = if api.trim().is_empty() { DEFAULT_API } else { api.trim() };
    let u = Updater { config_on, api: api.trim_end_matches('/').to_string(), install: install_type.trim().to_string(), settings, state: Mutex::default(), busy: Mutex::new(()) };
    if UPDATER.set(u).is_err() {
        return;
    }
    if !config_on {
        tracing::info!("update check: off (update_check in the config)");
    }
    std::thread::Builder::new()
        .name("update-check".into())
        .spawn(|| {
            std::thread::sleep(FIRST_DELAY);
            loop {
                if let Some(u) = UPDATER.get() {
                    if u.enabled() && u.due() {
                        u.check();
                    }
                }
                std::thread::sleep(Duration::from_secs(60));
            }
        })
        .ok();
}

fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

/// The version this server runs (`HEARTH_TEST_VERSION` in tests).
fn running() -> String {
    std::env::var("HEARTH_TEST_VERSION").ok().filter(|v| !v.trim().is_empty()).unwrap_or_else(|| crate::version::full().to_string())
}

/// Whether `v` is a pre-release (`0.9.0-rc.1`, `0.9.0-dev+…`).
fn is_pre(v: &str) -> bool {
    Version::parse(v).is_some_and(|v| !v.pre.is_empty())
}

impl Updater {
    fn enabled(&self) -> bool {
        self.config_on && self.settings.kv(SETTING).as_deref() != Some("0")
    }

    fn due(&self) -> bool {
        let st = self.state.lock();
        match st.at {
            None => true,
            Some(at) => now_ms() - at >= if st.error.is_some() { RETRY_MS } else { DAY_MS },
        }
    }

    /// Ask for the releases, and fetch this version's bridge builds. Errors land in the state.
    fn check(&self) {
        let _one = self.busy.lock();
        let result = self.releases();
        let mut bridges = Vec::new();
        let error = match &result {
            Ok(list) => {
                let me = running();
                if let Some(mine) = Version::parse(&me).and_then(|v| list.iter().find(|r| r.parsed.precedence(&v).is_eq() && r.parsed.build == v.build).cloned()) {
                    bridges = fetch_bridges(&mine);
                }
                None
            }
            Err(e) => {
                tracing::warn!("update check: {e:#}");
                Some(format!("{e:#}"))
            }
        };
        let mut st = self.state.lock();
        st.at = Some(now_ms());
        st.error = error;
        if let Ok(list) = result {
            st.releases = list;
        }
        if !bridges.is_empty() {
            st.bridges = bridges;
        }
        if let Some(r) = offered(&st.releases) {
            tracing::info!("update check: Hearth {} is available (this is {})", r.version, running());
        }
    }

    /// Every release that isn't a draft and has a version as its tag.
    fn releases(&self) -> Result<Vec<Release>> {
        let body = download(&format!("{}/releases?per_page=30", self.api), "application/vnd.github+json", 16 << 20)?;
        let v: Value = serde_json::from_slice(&body).context("the releases aren't JSON")?;
        let list = v.as_array().ok_or_else(|| anyhow!("the releases aren't a list"))?;
        Ok(list.iter().filter_map(parse_release).collect())
    }

    fn json(&self) -> Value {
        let me = running();
        let st = self.state.lock();
        let on = self.enabled();
        let newest = if on { offered(&st.releases) } else { None };
        let kind = install_type(&self.install);
        json!({
            "enabled": on,
            "config_off": !self.config_on,
            "current": me,
            "prerelease": is_pre(&me),
            "checked": st.at,
            "error": st.error,
            "available": newest.is_some(),
            "latest": newest.map(|r| json!({ "version": r.version, "name": r.name, "notes": r.notes, "url": r.url, "published": r.published, "prerelease": r.prerelease })),
            "install": install_steps(&kind, newest),
            "bridges": st.bridges,
            "source": self.api,
        })
    }
}

fn parse_release(r: &Value) -> Option<Release> {
    if r["draft"].as_bool() == Some(true) {
        return None;
    }
    let tag = r["tag_name"].as_str()?;
    let version = tag.strip_prefix('v').unwrap_or(tag).to_string();
    let parsed = Version::parse(&version)?;
    let notes: String = r["body"].as_str().unwrap_or("").chars().take(20_000).collect();
    let assets = r["assets"]
        .as_array()
        .map(|a| a.iter().filter_map(|x| Some(Asset { name: x["name"].as_str()?.to_string(), url: x["browser_download_url"].as_str()?.to_string() })).collect())
        .unwrap_or_default();
    Some(Release {
        prerelease: r["prerelease"].as_bool().unwrap_or(false) || !parsed.pre.is_empty(),
        version,
        parsed,
        name: r["name"].as_str().filter(|n| !n.trim().is_empty()).unwrap_or(tag).to_string(),
        notes,
        url: r["html_url"].as_str().unwrap_or(RELEASES_PAGE).to_string(),
        published: r["published_at"].as_str().unwrap_or("").to_string(),
        assets,
    })
}

/// The release to tell about: the newest one offered to this server (pre-releases only to a
/// pre-release), when it is newer than what runs.
fn offered(list: &[Release]) -> Option<&Release> {
    let me = running();
    let mine = Version::parse(&me)?;
    let pre_ok = !mine.pre.is_empty();
    list.iter().filter(|r| pre_ok || !r.prerelease).max_by(|a, b| a.parsed.precedence(&b.parsed)).filter(|r| r.parsed.precedence(&mine).is_gt())
}

/// How this server was installed: `install_type` when set, else detected.
fn install_type(configured: &str) -> String {
    match configured {
        "docker" | "archive" | "pi" | "source" => return configured.to_string(),
        _ => {}
    }
    if Path::new("/.dockerenv").exists() {
        return "docker".into();
    }
    let exe = std::env::current_exe().ok();
    if exe.as_deref() == Some(Path::new("/opt/hearth/bin/hearth")) {
        return "pi".into();
    }
    if exe.as_deref().and_then(Path::parent).is_some_and(|d| d.join("hearth-server").is_file()) {
        return "archive".into();
    }
    "source".into()
}

/// What to do to update, for an install type (and the release, when one is offered).
fn install_steps(kind: &str, r: Option<&Release>) -> Value {
    let v = r.map(|r| r.version.as_str()).unwrap_or("<version>");
    let arch = std::env::consts::ARCH;
    let archive = format!("hearth-{v}-linux-{arch}.tar.gz");
    let url = r.and_then(|r| r.assets.iter().find(|a| a.name == archive)).map(|a| a.url.clone()).unwrap_or_else(|| format!("{RELEASES_PAGE}/download/v{v}/{archive}"));
    let (label, steps, note): (&str, Vec<String>, &str) = match kind {
        "docker" => ("Docker", vec!["docker compose pull".into(), "docker compose up -d".into()], "In the folder with your docker-compose.yml. Your data in ./data stays."),
        "archive" => (
            "Release archive",
            vec![format!("curl -LO {url}"), format!("tar xf {archive}"), format!("sudo ./hearth-{v}-linux-{arch}/install.sh --server")],
            "Your data and settings stay. Bridges installed the same way update with --bridge.",
        ),
        "pi" => (
            "Pi image",
            vec![
                "Copy /data/hearth/hearth.db (and extra.toml) off the card".into(),
                format!("Write hearth-pi-{v}-arm64.img.xz to the card (Raspberry Pi Imager)"),
                "Put hearth.db back into /data/hearth/ and start the Pi".into(),
            ],
            "A new image replaces the whole card. Pis that are bridges update from Settings → Speakers instead.",
        ),
        _ => ("Built from source", vec!["git pull".into(), "cargo build --release".into(), "restart Hearth".into()], "Or switch to Docker or a release archive (see docs/install.md)."),
    };
    json!({ "type": kind, "label": label, "steps": steps, "note": note })
}

fn agent() -> &'static ureq::Agent {
    static AGENT: OnceLock<ureq::Agent> = OnceLock::new();
    AGENT.get_or_init(|| ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(300))).http_status_as_error(false).build().into())
}

fn download(url: &str, accept: &str, limit: u64) -> Result<Vec<u8>> {
    let mut res = agent().get(url).header("User-Agent", crate::services::user_agent()).header("Accept", accept).call().with_context(|| format!("{url}"))?;
    if !res.status().is_success() {
        bail!("{url}: HTTP {}", res.status().as_u16());
    }
    Ok(res.body_mut().with_config().limit(limit).read_to_vec().with_context(|| format!("{url}"))?)
}

/// Put this version's bridge builds into the builds folder: per architecture what happened.
fn fetch_bridges(r: &Release) -> Vec<Value> {
    let Some(dir) = crate::bridge::builds_dir() else { return Vec::new() };
    let mut sums: Option<Result<String, String>> = None;
    ARCHS
        .iter()
        .map(|arch| {
            let row = |state: &str, message: String| json!({ "arch": arch, "version": r.version, "state": state, "message": message });
            let have = std::fs::read_to_string(dir.join(format!("hearth-bridge-{arch}.version"))).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
            if dir.join(format!("hearth-bridge-{arch}")).is_file() {
                match &have {
                    Some(h) if h == &r.version => return row("ready", String::new()),
                    Some(h) if !crate::version::offer_update(&r.version, h) => return row("kept", format!("a newer build ({h}) is there already")),
                    _ => {}
                }
            }
            match fetch_one(dir, r, arch, &mut sums) {
                Ok(()) => {
                    tracing::info!("bridge build {} for {arch} taken from the release", r.version);
                    row("ready", String::new())
                }
                Err(e) => {
                    tracing::warn!("bridge build {} for {arch}: {e:#}", r.version);
                    row("failed", format!("{e:#}"))
                }
            }
        })
        .collect()
}

fn fetch_one(dir: &Path, r: &Release, arch: &str, sums: &mut Option<Result<String, String>>) -> Result<()> {
    let name = format!("hearth-{}-linux-{arch}.tar.gz", r.version);
    let asset = r.assets.iter().find(|a| a.name == name).ok_or_else(|| anyhow!("the release has no {name}"))?;
    let listed = sums
        .get_or_insert_with(|| {
            let a = r.assets.iter().find(|a| a.name == "SHA256SUMS").ok_or_else(|| "the release has no SHA256SUMS".to_string())?;
            download(&a.url, "application/octet-stream", 1 << 20).map_err(|e| format!("{e:#}")).map(|b| String::from_utf8_lossy(&b).into_owned())
        })
        .clone()
        .map_err(|e| anyhow!(e))?;
    let want = listed
        .lines()
        .filter_map(|l| l.split_once(char::is_whitespace))
        .find(|(_, file)| file.trim().trim_start_matches('*') == name)
        .map(|(sum, _)| sum.trim().to_ascii_lowercase())
        .ok_or_else(|| anyhow!("{name} isn't in SHA256SUMS"))?;
    let data = download(&asset.url, "application/octet-stream", ARCHIVE_LIMIT)?;
    let got = crate::sha256::hex(&data);
    if got != want {
        bail!("{name}: the checksum doesn't match SHA256SUMS (got {got}), so it wasn't used");
    }
    let bridge = archive_file(&data, "hearth-bridge").ok_or_else(|| anyhow!("{name} has no hearth-bridge"))?;
    std::fs::create_dir_all(dir).with_context(|| format!("{}", dir.display()))?;
    // the program first, then its version (a build is offered once both are there)
    let path = dir.join(format!("hearth-bridge-{arch}"));
    let part = dir.join(format!(".hearth-bridge-{arch}.part"));
    std::fs::write(&part, &bridge).with_context(|| format!("{}", part.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&part, std::fs::Permissions::from_mode(0o755))?;
    }
    std::fs::rename(&part, &path)?;
    std::fs::write(dir.join(format!("hearth-bridge-{arch}.version")), format!("{}\n", r.version))?;
    Ok(())
}

/// The file `<top folder>/<name>` in a `.tar.gz` (ustar and GNU tar, long names included).
fn archive_file(gz: &[u8], name: &str) -> Option<Vec<u8>> {
    use std::io::Read;
    let mut tar = Vec::new();
    flate2::read::GzDecoder::new(gz).take(ARCHIVE_LIMIT).read_to_end(&mut tar).ok()?;
    let text = |b: &[u8]| String::from_utf8_lossy(b.split(|c| *c == 0).next().unwrap_or(b)).into_owned();
    let mut i = 0;
    let mut long: Option<String> = None;
    while i + 512 <= tar.len() {
        let h = &tar[i..i + 512];
        if h.iter().all(|b| *b == 0) {
            break;
        }
        let size = usize::from_str_radix(text(&h[124..136]).trim(), 8).ok()?;
        let start = i + 512;
        let end = start.checked_add(size).filter(|e| *e <= tar.len())?;
        let path = long.take().unwrap_or_else(|| {
            let (n, prefix) = (text(&h[0..100]), if &h[257..262] == b"ustar" { text(&h[345..500]) } else { String::new() });
            if prefix.is_empty() { n } else { format!("{prefix}/{n}") }
        });
        match h[156] {
            b'L' => long = Some(text(&tar[start..end])),
            b'0' | 0 => {
                let p = path.trim_start_matches("./");
                if p.split_once('/').is_some_and(|(top, rest)| !top.is_empty() && rest == name) {
                    return Some(tar[start..end].to_vec());
                }
            }
            _ => {}
        }
        i = start + size.div_ceil(512) * 512;
    }
    None
}

// ---------- HTTP ----------

fn updater() -> Result<&'static Updater, ApiError> {
    UPDATER.get().ok_or_else(|| ApiError(StatusCode::SERVICE_UNAVAILABLE, "the update check isn't set up".into()))
}

fn admin(who: &Who) -> Result<(), ApiError> {
    if who.is_admin() { Ok(()) } else { Err(ApiError(StatusCode::FORBIDDEN, "only admins see and manage updates".into())) }
}

pub fn routes(r: Router<AppState>) -> Router<AppState> {
    r.route("/api/updates", get(show).put(set)).route("/api/updates/check", post(check_now))
}

async fn show(Extension(who): Extension<Who>) -> ApiResult<Value> {
    admin(&who)?;
    Ok(Json(updater()?.json()))
}

#[derive(Deserialize)]
struct SetBody {
    enabled: bool,
}

async fn set(State(_): State<AppState>, Extension(who): Extension<Who>, Json(b): Json<SetBody>) -> ApiResult<Value> {
    admin(&who)?;
    let u = updater()?;
    if b.enabled && !u.config_on {
        return Err(ApiError(StatusCode::CONFLICT, "update checks are switched off in the server's config (update_check)".into()));
    }
    u.settings.set_kv(SETTING, if b.enabled { "1" } else { "0" })?;
    Ok(Json(u.json()))
}

async fn check_now(Extension(who): Extension<Who>) -> ApiResult<Value> {
    admin(&who)?;
    let u = updater()?;
    if !u.enabled() {
        return Err(ApiError(StatusCode::CONFLICT, "update checks are switched off".into()));
    }
    tokio::task::spawn_blocking(|| updater().map(Updater::check)).await.map_err(|e| ApiError(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))??;
    Ok(Json(u.json()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rel(tag: &str, pre: bool) -> Value {
        json!({ "tag_name": tag, "prerelease": pre, "draft": false, "name": tag, "body": "notes", "assets": [] })
    }

    #[test]
    fn pre_releases_only_for_pre_releases() {
        let list: Vec<Release> =
            [rel("v1.2.0", false), rel("v1.3.0-rc.1", true), rel("v1.1.0", false), json!({ "tag_name": "v9.0.0", "draft": true }), rel("nightly", false)].iter().filter_map(parse_release).collect();
        assert_eq!(list.len(), 3);
        let pick = |me: &str| {
            let mine = Version::parse(me).unwrap();
            let pre_ok = !mine.pre.is_empty();
            list.iter().filter(|r| pre_ok || !r.prerelease).max_by(|a, b| a.parsed.precedence(&b.parsed)).filter(|r| r.parsed.precedence(&mine).is_gt()).map(|r| r.version.clone())
        };
        assert_eq!(pick("1.1.0"), Some("1.2.0".into()));
        assert_eq!(pick("1.2.0"), None);
        assert_eq!(pick("1.2.0-rc.2"), Some("1.3.0-rc.1".into()));
        assert_eq!(pick("1.3.0-rc.1"), None);
        assert_eq!(pick("1.2.0-dev+abc"), Some("1.3.0-rc.1".into()));
    }

    #[test]
    fn steps_per_install_type() {
        assert_eq!(install_type("docker"), "docker");
        assert_eq!(install_steps("docker", None)["steps"][0], "docker compose pull");
        let r = parse_release(&rel("v1.2.0", false)).unwrap();
        let a = install_steps("archive", Some(&r));
        assert!(a["steps"][1].as_str().unwrap().starts_with("tar xf hearth-1.2.0-linux-"), "{a}");
        assert_eq!(install_steps("source", None)["steps"][0], "git pull");
        assert!(install_steps("pi", Some(&r))["steps"][1].as_str().unwrap().contains("hearth-pi-1.2.0-arm64.img.xz"));
    }

    /// A tar entry: a ustar header and the data, padded to 512 bytes.
    fn entry(name: &str, data: &[u8], kind: u8) -> Vec<u8> {
        let mut h = vec![0u8; 512];
        h[..name.len().min(100)].copy_from_slice(&name.as_bytes()[..name.len().min(100)]);
        h[124..135].copy_from_slice(format!("{:011o}", data.len()).as_bytes());
        h[156] = kind;
        h[257..262].copy_from_slice(b"ustar");
        let mut out = h;
        out.extend_from_slice(data);
        out.resize(out.len().div_ceil(512) * 512, 0);
        out
    }

    #[test]
    fn finds_the_bridge_in_an_archive() {
        use std::io::Write;
        let long = format!("hearth-1.2.0-linux-x86_64/{}/x", "d".repeat(120));
        let mut tar = Vec::new();
        tar.extend(entry("hearth-1.2.0-linux-x86_64/", b"", b'5'));
        tar.extend(entry("././@LongLink", format!("{long}\0").as_bytes(), b'L'));
        tar.extend(entry(&long[..100], b"long", b'0'));
        tar.extend(entry("hearth-1.2.0-linux-x86_64/hearth", b"server", b'0'));
        tar.extend(entry("hearth-1.2.0-linux-x86_64/hearth-bridge", b"the bridge", b'0'));
        tar.extend(vec![0u8; 1024]);
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        gz.write_all(&tar).unwrap();
        let gz = gz.finish().unwrap();
        assert_eq!(archive_file(&gz, "hearth-bridge").as_deref(), Some(&b"the bridge"[..]));
        assert_eq!(archive_file(&gz, "nothing"), None);
        assert_eq!(archive_file(b"not gzip", "hearth-bridge"), None);
    }
}
