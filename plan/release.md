# Plan: easy setup, releases and versioning

Status: **phases 1–4 done** (2026-11-29): versions; zero-config start and the setup wizard; Docker (server and bridge images, compose, smoke test); release archives; phase 5 done (2026-11-29): CI on GitHub Actions; phase 6 done (2026-11-29): the release workflow, first pre-release v0.9.0-rc.1; phase 7 done (2026-11-30): the update notice, update steps per install type, bridge builds from the release; phase 8 planned

## Context
Setting Hearth up is too hard today. You clone the repo, install Rust, run `cargo build`, write
a `hearth.toml` by hand and run the binary yourself. The plugin `.wasm` files and the Pi image
have to be built separately, and there are no downloads and no clear versions.

You want:
- **an easy way to install**, e.g. Docker;
- **ready-made artifacts** on the repo (GitHub releases);
- **a clear versioning strategy.**

**Your decisions (2026-11-29):**
- **Ways to install** (each one a release artifact built automatically):
  - a **Docker image + docker-compose**;
  - **prebuilt binaries** (server and bridge, Linux x86-64 and arm64) with systemd units and an
    install script;
  - the **Pi image, the Android APK and the Home Assistant integration** on every release.
  - No Debian packages for now.
- **CI: GitHub Actions.**
  - Every push builds and runs the fast tests.
  - A version tag (`v1.2.3`) builds every artifact and creates the GitHub release.
  - Slow and hardware suites stay local.
- **Versions: one SemVer for everything:** server, bridge, web app, Android app and HA
  integration. It starts at 0.9.0, and 1.0.0 comes once setup is easy. Protocols and the
  plugin API keep their own numbers. The CHANGELOG is generated from commit messages.

**Where things stand:**
- **Versions are scattered:**
  - the Cargo workspace says `0.1.0`;
  - the bridge stamps `0.1.0+<git>` (`tools/build_id.sh`), and bridge updates are offered for
    "any other version";
  - the Android app says `0.9.0` (versionCode 9);
  - the HA integration says `0.1.0`;
  - plugins have their own `version`;
  - the plugin API is `hearth = 1`, and HEP has its own protocol version.
- **`hearth.toml` is required:** `Config::load` fails without one, and the music folders exist
  only there. First-run setup in the web app only creates the admin account (`/api/setup`).
- **Builds:**
  - `tools/build_arm64.sh` (Debian container, cross-compiled);
  - `tools/build_bridge_portable.sh`;
  - `tools/build_wasm_plugins.sh` (Docker);
  - `tools/pi-image/` (pi-gen, privileged Docker);
  - `tools/publish_bridge.sh` (bridge builds offered as updates);
  - the Android app built with Gradle.
- **Services:** `contrib/systemd/*.service.in` and `contrib/systemd/install.sh` exist.
- **Tests:** `tests/run.sh` (about 170 suites, about 40 minutes, some need Docker, qemu or fakes
  on fixed ports). There is no CI.

## Design

### Versions
- **One number** in the workspace `Cargo.toml` (`[workspace.package] version`), which the crates
  inherit. Everything else reads it:
  - the Android app (`versionName`, and `versionCode` = major·10000 + minor·100 + patch);
  - the HA integration's `manifest.json`;
  - the Docker image tag;
  - archive and image names.
- **`tools/bump_version.sh 0.10.0`** sets it everywhere, adds the CHANGELOG section, commits
  and tags. A CI check fails if the numbers disagree.
- **Build stamp:**
  - **A release build** is `0.9.0`.
  - **Any other build** is `0.9.0-dev+<git>[.dirty]`: SemVer with build metadata, replacing
    `build_id.sh`'s scheme.
  - Shown in `/api/status`, Settings → About and updates and the log at start.
- **Bridge updates compare SemVer:** a bridge is offered an update only when the server's
  version is newer, with dev builds handled as today.
- **Kept separate, each documented in `docs/releases.md` with a compatibility table:**
  - the HEP protocol version (bridges);
  - the plugin API version (`hearth = 1`);
  - the database schema (migrations).

  The rule: a minor release never breaks a bridge or plugin of the same major version.
- **SemVer meaning for Hearth:**
  - **major:** breaking changes to config, API, plugins, or bridges that need updating first;
  - **minor:** features;
  - **patch:** fixes.

  Before 1.0, minor releases may still break, but the CHANGELOG says so.
- **CHANGELOG.md:**
  - **Generator:** git-cliff (MIT), grouping commits by their existing "Area: summary" style
    (Spotify:, Knob:, Plugins:, …), plus a hand-written "Highlights" paragraph per release.
  - **Left out:** merge commits and "Tests:" commits.
  - **Release notes:** taken from the matching CHANGELOG section.

### Zero-config start (needed for Docker and binaries alike)
- **`hearth.toml` becomes optional.** Every key has a default, and environment variables
  override them. The important ones:
  - `HEARTH_MUSIC` (folders, `:`-separated);
  - `HEARTH_DATA` (database, caches, certificates, plugin data);
  - `HEARTH_PORT`;
  - `HEARTH_NAME`;
  - `HEARTH_PLUGINS`.

  Hearth prints which file and which variables it used.
- **One data folder** (default `./data`, `/data` in Docker, `/var/lib/hearth` with the install
  script) holds:
  - `hearth.db`;
  - covers and caches;
  - `tls/`;
  - `plugin-data/`;
  - `plugin-cache/`;
  - optionally `hearth.toml`.

  Existing setups keep working: their paths still apply when set.
- **Music folders become editable in the web app** (Settings → Music folders). They're stored in the
  settings database. Config or env values are the starting list and are marked "from the
  config".
- **A first-run wizard in the web app:**
  1. create the admin account (exists);
  2. pick the music folders: a folder browser of the server's filesystem, limited to mounted
     volumes in Docker;
  3. name the server;
  4. show the speakers Hearth found, with test buttons that play nothing loud (a short
     identify blink or name only, never sound);
  5. optional: https for phones and Spotify, and the Android app link;
  6. done, and the library scan starts.

  It can be skipped and reopened from Settings → About and updates.
- **Start-up message:** the server prints its address (`Open http://<ip>:9330 to set up
  Hearth`).

### Docker
- **The image:** `ghcr.io/romanozumbe/hearth:<version>` and `:latest`, multi-arch (amd64,
  arm64), built from a multi-stage `Dockerfile`:
  - **build stage:** Rust, wasm32, and the plugins;
  - **runtime stage:** Debian slim with `libasound2`, `pipewire-bin`/`pulseaudio-utils` for
    capture, `libchromaprint-tools` (fpcalc), CA certificates, and `cdparanoia`-style tools
    only if ripping needs them.
- **Contents:** the server, `web/`, `themes/` and the built plugins.
- **Runs as a non-root user** in the `audio` group, with a healthcheck on `/api/status`.
- **`docker-compose.yml`:**
  - **`network_mode: host`:** speaker discovery (mDNS, SSDP, UDP 9332) and Sonos fetching
    streams need it;
  - **volumes:** `./data:/data` and `/path/to/music:/music:ro`;
  - **optional:** `devices: [/dev/snd]` for local sound cards, and `/dev/sr0` for CD ripping;
  - a commented example for Spotify devices (Chromium in the image would be large, so
    phase 1 of the Spotify plan decides whether that's a separate `-spotify` image variant).
- **A bridge image** (`ghcr.io/romanozumbe/hearth-bridge`) for x86 machines that run Docker.
  Pis keep the Pi image.
- **Tested** by a CI smoke test: build, start with a test music folder, `/api/status` and a
  scan answer, no errors in the log.

### Prebuilt binaries
- **Per release, for x86-64 and aarch64:** `hearth-<version>-linux-<arch>.tar.gz` containing:
  - `hearth` and `hearth-bridge`;
  - `web/`, `themes/` and `plugins/` (with built `.wasm`);
  - `hearth.example.toml`;
  - `contrib/systemd/` units;
  - `install.sh`, `uninstall.sh` and a short `README`.
- **Built** in a Debian bookworm container, so they run on any glibc ≥ 2.36 (Pi OS, Debian 12+,
  Ubuntu 22.10+).
- **`install.sh`:**
  - creates the `hearth` user, `/opt/hearth` and `/var/lib/hearth`;
  - installs and enables the service (server or bridge, asked or by flag);
  - prints the URL.
  - Updating means running the new archive's `install.sh`; data is kept.
- **Checksums and signatures:** `SHA256SUMS` on every release, plus GitHub artifact
  attestations (signed provenance) for the archives and the Docker image.

### Pi image, Android app, HA integration on releases
- **Pi image:**
  - `hearth-pi-<version>-arm64.img.xz`, built by CI (pi-gen in privileged Docker works on
    GitHub's runners), with `tools/pi-image/check.py` run on it.
  - It takes about an hour, so it's a separate job that only runs on tags.
  - It includes the CD-ripping packages (the ripping plan's open item).
- **Android:**
  - `hearth-<version>.apk`, signed with a release key kept in GitHub's secrets.
  - **Needs you, once:** make the keystore, or let me make one locally and you add it as a
    secret.
  - Until then, CI builds a debug-signed APK and says so.
- **HA integration:**
  - The release carries `hearth-ha-<version>.zip`. HACS installs from release tags once
    `manifest.json`'s version matches.
  - `hacs.json` gets `zip_release` and `filename`, so HACS takes the zip instead of the whole
    repo.
- **The server offers matching bridge builds** from the release it belongs to, so `publish_bridge.sh`
  isn't needed for released versions.

### GitHub Actions
- **On every push and pull request** (`ci.yml`):
  - `cargo fmt --check` and `clippy` (warnings shown, not failing at first);
  - unit tests;
  - the web JS syntax check;
  - the fast API and jsdom UI suites, split into a few parallel jobs. The suites that need
    qemu, the HA venv, Docker-in-Docker or long timing runs stay local, as the `local` group
    in `tests/run.sh`.
  - Cargo caching keeps it within about 10–15 minutes.
- **On a `v*` tag** (`release.yml`):
  1. check that the version numbers agree;
  2. build:
     - the binaries (x86-64 natively; arm64 on GitHub's free arm64 runners, or cross with
       `build_arm64.sh`);
     - the plugins;
     - the Docker images, pushed to GHCR;
     - the APK and the HA zip;
     - the Pi image;
  3. checksums and attestations;
  4. create the GitHub release with the CHANGELOG section as notes, the artifacts attached and
     "pre-release" for 0.x versions if you want.
- **Secrets:** only `GITHUB_TOKEN` (GHCR, releases) and the Android keystore. Nothing personal
  goes into the workflow files.

### Keeping up to date
- **Update notice:** Settings → About and updates shows "Hearth 0.10.0 is available" with the release notes.
  - It's a daily check of the GitHub releases API, which sends no data beyond the request.
  - It can be switched off, and it's off by default in tests.
- **How to update,** shown per install type:
  - Docker: `docker compose pull && docker compose up -d`;
  - binaries: the new `install.sh`;
  - Pi image: the existing server-driven bridge update, now from the release.

### Docs
- **README:** a **Quick start** at the top, three lines of docker compose. The current build-from-source
  steps move to `docs/development.md`.
- **`docs/install.md`:** Docker, binaries, the Pi image, bridges, the Android app, HA, and
  upgrading.
- **`docs/releases.md`:** the versioning policy, the compatibility table, the release process
  (`bump_version.sh`, tag, CI), and how to verify checksums and attestations.

## Phases (each committed when you say so)

0. **Housekeeping.** Save this plan as `plan/release.md`.

1. **Versions.**
   - The workspace version 0.9.0 inherited by all crates.
   - The version stamp (release / dev+git) in place of `build_id.sh`.
   - SemVer comparison for bridge updates.
   - The Android and HA versions from the same number.
   - `tools/bump_version.sh` and the CI-style consistency check (`tools/check_versions.sh`).
   - git-cliff config and a first `CHANGELOG.md`, from history up to now, grouped by area.
   - `docs/releases.md`.
   - **Tests:**
     - unit tests (version parsing and comparison, the stamp);
     - the bridge update suites (offered only when newer; dev builds);
     - `check_versions.sh` on the tree.
   - **Done, as built (2026-11-29):**
     - **One number:** `[workspace.package] version = "0.9.0"` in `Cargo.toml`; the server,
       `hearth-core` and `hearth-bridge` inherit it. The plugin SDK crate keeps its own (it
       follows the plugin API).
     - **The stamp:** `hearth_core::version` (re-exported as `hearth::version`).
       - `HEARTH_RELEASE=1` at build time: `0.9.0`.
       - Otherwise: `0.9.0-dev+<id>`, with the id from `HEARTH_BUILD` (`tools/build_id.sh`,
         used by the build scripts), or the commit (`hearth-core/build.rs` runs git), or plain
         `0.9.0-dev`.
       - `tools/version.sh` prints the same string for the bridge build `.version` files
         (`build_arm64.sh`, `build_bridge_portable.sh`).
       - `build_id.sh` stays; it is the build id part.
     - **Where it shows:** `hearth --version` and `hearth-bridge --version`; the first log
       line; `/api/status` (`version`, plus `release`, `protocol`, `plugin_api`); mDNS TXT;
       Settings → **About** (a new last tab: version, server name, bridge protocol, plugin
       API, links to the changelog and `docs/releases.md`). Phase 2 adds the wizard link
       there.
     - **Bridge updates:** `offer_update(available, running)` follows SemVer precedence:
       newer, or the same version with other build metadata (dev builds); never older;
       unparsable versions fall back to "different".
     - **Android:** `versionName` is read from `../Cargo.toml` at build time, and
       `versionCode` = major·10000 + minor·100 + patch (900 for 0.9.0, up from 9).
     - **HA:** the manifest says 0.9.0.
     - **Scripts:**
       - `tools/check_versions.sh [vX.Y.Z]`: crates inherit the version, `Cargo.lock`, the HA
         manifest, the Android build reads Cargo, a CHANGELOG section (or `[Unreleased]`), and
         with a tag, that the tag matches.
       - `tools/bump_version.sh X.Y.Z [--tag]`: sets everything, runs git-cliff, adds a
         summary placeholder, checks, commits "Release X.Y.Z", and tags locally only with
         `--tag`.
     - **Changelog:** `cliff.toml` (git-cliff 2.7.0 via its Docker image, not installed)
       groups the "Area: summary" commits into Plugins, Room correction, People, Bridges and
       the Pi image, Speakers and sync, Library and history, Web app and looks, Android app,
       Streaming and Spotify, Home Assistant, Rotary knob, Other, Docs, Plans. Merges and
       Tests: commits are left out. The first `CHANGELOG.md` holds everything so far under
       `[Unreleased]`; the first `bump_version.sh` turns it into a release section.
     - **Docs:** `docs/releases.md` covers the policy, release/dev builds, bridge updates,
       the compatibility table (HEP 1, plugin API 1, database schema), the changelog, the
       release process and the release archives.
     - **Tests:**
       - 4 unit tests in `hearth_core::version`: the stamp, parsing, the SemVer precedence
         order from semver.org, and update offers.
       - `bridgeupdate` now reads the version from `Cargo.toml` and checks two more cases:
         an older build is not offered, another build of the same version is.
       - `zones` expects the About tab.
       - The Android debug build reports versionName 0.9.0 and versionCode 900.

2. **Zero-config start and the setup wizard.**
   - Optional `hearth.toml`, env variables, the data folder, music folders in Settings →
     Library (settings DB), the startup message.
   - The first-run wizard (admin, folders with a folder browser, name, speakers, https/app),
     reopenable from Settings → About and updates.
   - **Tests:**
     - a server started with no config and only env vars;
     - folders added in the UI get scanned;
     - the wizard's UI suite;
     - existing `hearth.toml` setups unchanged (all suites).

   **Done, as built (2026-11-29):**
   - **Config (`src/config.rs`):** `Config::resolve`.
     - **Where the file comes from:** `--config` must exist; else `$HEARTH_CONFIG`,
       `./hearth.toml` or `$HEARTH_DATA/hearth.toml`; else the defaults.
     - **Every key also as `HEARTH_<KEY>`:** the value is parsed as TOML, else taken as text.
       A unit test keeps the key list in step with the struct, and no existing `HEARTH_*`
       variable collides.
     - **The special variables:** `HEARTH_DATA` (data folder), `HEARTH_MUSIC` (`:`-separated),
       `HEARTH_PORT`, `HEARTH_PLUGINS`.
     - **The data folder:** `$HEARTH_DATA`, or `./data` when there's no file. A file keeps its
       own `database` unless `HEARTH_DATA` is set, and a file without `database` keeps
       `hearth.db`, so existing setups don't change.
   - **The log at start:** the file, the variables used, the data folder, and "Open
     http://<LAN ip>:<port> to set up Hearth" (or "Hearth is at …"). The LAN address comes from
     a UDP socket's route; no packet is sent.
   - **Music folders:** `Library` keeps the config folders plus the folders added in the app
     (settings table `music_dirs_added`), and `music_dirs()` is their union for the scanner,
     write-back and import.
   - **`src/setup.rs`:**
     - `GET /api/setup/state`;
     - `POST /api/setup/done`;
     - `PUT /api/setup/name` (settings `server_name`, used from the next start);
     - `GET/PUT/DELETE /api/library/folders`: adding or removing scans now, or right after a
       running scan;
     - `GET /api/library/browse`: admins only, directory names only, below
       `HEARTH_BROWSE_ROOTS` (default `/`), without hidden folders, `/proc`, `/sys`, `/dev` or
       `/run`, with no `..` and absolute paths only.
   - **When the wizard shows:** "done" means finished or skipped, or a config file with
     `music_dirs` (existing installs and test servers), or a library with tracks.
   - **Web app:**
     - the wizard (`#/setup`: admin, music, name, speakers by name with nothing played, phones &
       apps, done) opens by itself for admins on a fresh server, not in the kiosk or the
       Android app;
     - Settings → **Library** (folders, browser, scan now) and a minimal Settings → **About**
       (version, open the setup).
   - **Tests:**
     - `setup` (31 checks): a no-config server started only with variables, from an empty
       folder so it never sees the repo's `hearth.toml`, and silent through
       `HEARTH_LOCAL_OUTPUTS=false` and the like;
     - `setupgui` (21 checks);
     - 3 config unit tests;
     - `zones.mjs` updated for the two new tabs.
   - **Decisions:**
     - **The name applies from the next start:** network announcements use it.
     - **A folder added in the app is watched for changes from the next start;** the periodic
       rescan covers it until then.
     - **The browser may show the whole filesystem by default (admins only).** The Docker image
       limits it to `/music`.

3. **Docker.**
   - `Dockerfile` (multi-stage, multi-arch), `docker-compose.yml`, `.dockerignore`, the bridge
     image, healthcheck, non-root.
   - `docs/install.md` (Docker part).
   - **Tests:** a local smoke test script (`tools/docker_smoke.sh`), later run by CI: build,
     start, status, scan of test music, plugins listed.

   **Done, as built (2026-11-29):**
   - **`Dockerfile`:**
     - **Build stage:** Debian bookworm on the *build* platform, Rust 1.98.1 with the wasm32
       and aarch64 targets. It cross-compiles `hearth` and `hearth-bridge` for `TARGETARCH`
       (amd64 natively, arm64 with gcc-aarch64-linux-gnu, the same setup as
       `tools/build_arm64.sh`) and strips them.
     - **Plugins:** it builds the WASM backends of `plugins/knob` and `plugins/roomcorrection`
       and collects the server's `web/`, `themes/` and the three bundled plugins.
     - **`runtime`** (bookworm-slim): ca-certificates, curl, libasound2, pulseaudio-utils,
       pipewire-bin, and the user `hearth` (uid/gid 1000, group audio).
     - **Target `bridge`:** `hearth-bridge --state /data/state.json`, run as `hearth`.
     - **Target `server`** (the default): plus libchromaprint-tools, libcdio-utils, cd-paranoia
       and eject.
       - Layout: `/opt/hearth`, with `HEARTH_DATA=/data`, `HEARTH_MUSIC=/music`,
         `HEARTH_BROWSE_ROOTS=/music`, and plugins, themes, app and bridge builds below
         `/data`.
       - Ports 9330 and 9443, and a healthcheck on `/api/status`.
     - **Plain `docker build`:** works without BuildKit/buildx, through `ARG BUILDPLATFORM`
       and `TARGETARCH` defaults. With buildx, `--platform linux/amd64,linux/arm64` builds
       both.
   - **`contrib/docker/entrypoint.sh`:**
     - copies the bundled plugins and themes into `/data` on each start; ones added or made
       stay;
     - gives a fresh `/data` to `hearth`;
     - adds groups for passed-in `/dev/snd` and `/dev/sr*`;
     - then runs the server as `hearth` with `setpriv`. With `user:` it runs as that user
       directly.
   - **`docker-compose.yml`:** host network (and why), `./data:/data`, music read-only at
       `/music`, TZ, a commented https, devices and bridge service.
   - **`.dockerignore`:** keeps out target/, .git/, your data, `hearth.toml`, built
     `.wasm`, android/ and hardware/.
   - **`docs/install.md`:** the Docker part, linked from docs/README.md.
   - **Tests:** `tools/docker_smoke.sh`, all 11 checks passing:
     - it builds unless an image is given, then runs the image with a mapped port (no host
       network) and every device search and online lookup off, against generated test music;
     - the server answers, 14 tracks are scanned, the three plugins are listed (two with WASM
       backends), the web app is served, setup counts as done;
     - "no config file", data folder `/data`, no ERROR lines in the log;
     - it runs as `hearth` and owns its data, and the healthcheck turns healthy.
   - **Image size:** server 355 MB. Most of that is pipewire-bin and libchromaprint-tools
     with its FFmpeg libraries (the AcoustID/CD layer alone is 190 MB). The bridge image is
     118 MB.
   - **Not done here:**
     - **arm64 image:** not built locally, because this machine has no buildx and no arm64
       binfmt. The cross-compile path is the one `build_arm64.sh` already uses; CI (phase
       5–6) builds it with buildx.
     - **Spotify devices:** they need Chromium + Widevine and aren't in the image (noted in the
       docs).
     - **Knob firmware:** it's only bundled when built before the image (a CI step in phase 6).

4. **Release archives.**
   - `tools/build_release.sh <arch>`: the bookworm build, plugins, the archive layout,
     `install.sh`/`uninstall.sh`, `SHA256SUMS`.
   - **Tests:** the install script run in a throwaway Debian container (installs, starts,
     answers, uninstalls), for both arches (arm64 under qemu).
   - **Done, as built (2026-11-29):**
     - **`tools/build_release.sh x86_64|aarch64`:**
       - builds in `tools/release/Dockerfile` (Debian 12, Rust 1.98.1, arm64 cross);
       - builds the plugins with `tools/build_wasm_plugins.sh`;
       - stages and packs `target/release-dist/hearth-<version>-linux-<arch>.tar.gz`, about
         21 MB for x86-64 and 19 MB for arm64;
       - updates `SHA256SUMS`.
     - **The archive:** `hearth` and `hearth-bridge` (stripped), `web/`, `themes/` (not
       `custom-*`), `plugins/` (each plugin's manifest, `plugin.wasm`, `web/`, `migrations/`,
       readme; no source), `hearth.example.toml`, `systemd/` (`hearth.service`,
       `hearth-bridge.service`), `hearth-server`, `install.sh`, `uninstall.sh`, `README.txt`,
       `VERSION`, `LICENSE`, `CHANGELOG.md`.
       - Both binaries need only ALSA and glibc ≥ 2.34 (checked with objdump for both arches):
         Raspberry Pi OS, Debian 12+, Ubuntu 22.04+.
     - **`install.sh`, simplified with phase 2:**
       - `--server` / `--bridge` (or it asks), `--music DIR` (repeatable), `--port`,
         `--bridge-args`, `--no-start`;
       - creates the `hearth` system user (groups audio, cdrom, dialout), `/opt/hearth` (the
         program, replaced as a whole) and `/var/lib/hearth` (data);
       - refreshes the themes and plugins that come with Hearth there, while custom themes and
         uploaded plugins stay;
       - installs missing libraries with apt (`ldd` check: ALSA);
       - writes **no `hearth.toml`**: the settings go once into `/etc/default/hearth`
         (`HEARTH_MUSIC`, `HEARTH_PORT`, kept on updates);
       - installs and starts the systemd unit, or without systemd prints how to start it;
       - prints the URL.
     - **`hearth-server`:** a small start script, run by the service and for manual starts. It
       reads `/etc/default/hearth` and sets `HEARTH_DATA`, `HEARTH_WEB_ROOT`,
       `HEARTH_THEMES_DIR`, `HEARTH_PLUGINS` and `HEARTH_BRIDGE_BUILDS` to the install paths.
       An older install's `/var/lib/hearth/hearth.toml` still works (`$HEARTH_DATA/hearth.toml`).
     - **The bridge service:** runs `hearth-bridge --state /var/lib/hearth/bridge-state.json
       $HEARTH_BRIDGE_ARGS` (from `/etc/default/hearth-bridge`).
     - **`uninstall.sh`:** removes the program, services and bridge flags and keeps the data;
       `--purge` also removes `/var/lib/hearth`, `/etc/default/hearth` and the user.
     - **`tools/test_install.sh x86_64`** (23 checks, all passing) in a throwaway
       `debian:bookworm` container:
       - install with `--music`, user, paths, settings, no config file, the start script,
         ownership;
       - started via `hearth-server`, `/api/status` with the archive's version, a 1-track scan,
         the database in the data folder;
       - reinstall keeps settings, database and custom themes;
       - `--bridge` with flags, the bridge reports the version;
       - uninstall keeps the data, `--purge` removes it.
     - **Docker:** the image build now takes `--build-arg HEARTH_BUILD` / `HEARTH_RELEASE`, so
       images report the proper version (`tools/docker_smoke.sh` passes the build id).
     - **Not done here, for CI:** the arm64 archive is built but not test-installed. Running
       arm64 containers needs qemu registered with binfmt (privileged Docker), and running the
       binaries under qemu-user hung. It gets tested on GitHub's native arm64 runners in
       phases 5–6.

5. **GitHub Actions: CI.**
   - `ci.yml` with the fast suites split into jobs.
   - The `local` suite group in `run.sh`.
   - Caching.
   - The first green run on GitHub, after your OK to push the workflow.

   **Done, as built (2026-11-29, branch `ci-setup`):**
   - **`.github/workflows/ci.yml`** on every push and pull request:
     - *Build and unit tests* (release build, `cargo test --workspace --lib`, binaries kept as an
       artifact for the suites), about 3 minutes warm (7½ cold), cached with `Swatinem/rust-cache`;
     - *Checks*: `tools/check_versions.sh`, `node --check` on the web scripts, rustfmt and clippy
       report-only (the code isn't rustfmt-formatted: about 600 places even at width 200; whether
       to adopt rustfmt is your call);
     - *Suites 1/5…5/5* (`HEARTH_CI=1 HEARTH_DOCKER=0 HEARTH_SHARD=i/5`, 6½–9½ minutes each)
       and *Suites that need Docker* (8½ minutes). Failed jobs upload their logs.
     - About 13 minutes wall time per push.
   - **`tests/run.sh`**: `--list`, `HEARTH_SHARD`, `HEARTH_CI` (the `local` group),
     `HEARTH_DOCKER=0|only`, `HEARTH_SKIP_BUILD`, `HEARTH_SKIP_UNIT`; `fake()` waits until the
     fake listens. Documented in `tests/README.md`.
   - **The `local` group** (left out in CI): the qemu/arm64 suites, `groupsync` (millisecond
     sync on shared runners) and `cast` (its fake Cast device sometimes got no audio in its
     measuring window on the runners, twice in eight runs, also after a fix; passes locally).
   - **Real bugs CI found and fixed:** "database is locked" between the library's and the
     settings' connections (busy timeout, IMMEDIATE transactions); a failed scan never reported
     its end (clients showed "scanning"); a bridge card's mixer level arriving during setup was
     lost (slider at 100); History filters could show an older answer.
   - **Test fixes:** four fakes saved their state from several threads through one temp file;
     slow-start tolerance in flac/cast; stale snapshots in party, activitygui, thisbrowsergui;
     millisecond rounding in mpd; the flac tool installed.

6. **GitHub Actions: releases.**
   - `release.yml`: binaries, plugins, Docker images (GHCR), APK (debug-signed until the key
     exists), the HA zip, `hacs.json` with `zip_release`, the Pi image job, checksums,
     attestations, the release with notes.
   - **A dry run** on a test tag (`v0.9.0-rc.1`, a pre-release that can be deleted). **Needs
     your OK:** it creates a public release and pushes an image.
   - **Done, as built (2026-11-29):**
     - **`.github/workflows/release.yml`.** A tag `v*` publishes. A push to the branch
       `release-dry-run`, or **Run workflow**, builds and tests everything without publishing.
       Jobs:
       - **Version:** `check_versions.sh <tag>`.
       - **Archives:** both arches built on ubuntu-latest (`build_release.sh`, cached), the
         x86-64 install test, then the **arm64 install test natively** on `ubuntu-24.04-arm`
         (the gap from phase 4 is closed).
       - **Docker:** the amd64 image smoke-tested (`docker_smoke.sh`), then the server and
         bridge images multi-arch (buildx + qemu for the arm64 runtime stage), pushed to
         `ghcr.io/romanozumbe/hearth` and `…/hearth-bridge` with the version tag (`latest`
         only for releases), plus provenance attestations.
       - **Android:** `assembleRelease`, signed with the release key when the four
         `ANDROID_*` secrets exist, else `hearth-<version>-debug.apk`.
       - **HACS:** `hearth-ha.zip`, a fixed name as HACS's `zip_release` needs (`hacs.json`:
         `zip_release`, `filename`).
       - **Release:** the downloads, `SHA256SUMS`, attestations, the notes from the version's
         CHANGELOG section, `gh release create`, a pre-release for versions with `-`.
       - **Pi image:** natively on `ubuntu-24.04-arm` (pi-gen about 10 min, no qemu) from the
         release archive's arm64 binaries (`HEARTH_PI_BINARIES`), `check.py` (now mtools on the
         host, exit 1 on failures), the image and its `.sha256` added to the release.
         `continue-on-error`, so a failed image doesn't hold the release back.
     - **Release candidates:** `X.Y.Z-rc.N` in Cargo.toml, tag `vX.Y.Z-rc.N`. The Android
       versionCode counts candidates: (major·10000 + minor·100 + patch)·100 + N, or 99 for the
       release (0.9.0 → 90099).
     - **Android release keystore:** made for you outside the repo
       (`~/.config/hearth-release/`, with a README on adding the secrets).
     - **Dry runs:** five on `release-dry-run` until green. Fixes along the way: ffmpeg for
       the smoke test's music, image tags without `+`, no build-record artifacts, mtools for
       the check. The last dry run took about 26 minutes in total: archives 8, Docker 16, Pi
       image 10 after the release job.
     - **CI flake fixed on the way:** `flac` with 3-second test tracks on slow runners.

7. **Updates and server-side bridge builds from releases.**
   - The update notice (GitHub releases API, can be switched off).
   - Update instructions per install type.
   - The server fetches the matching bridge build from its release.
   - **Tests:** a fake release API server; the notice shown and switched off; the bridge build
     fetched and offered.
   - **Done, as built (2026-11-30):**
     - **`src/update.rs`:** a background thread, first a minute after the start, then daily
       (an hour after a failed try): `GET <release_api>/releases?per_page=30` with Hearth's
       User-Agent, nothing else. Drafts and tags that aren't versions are skipped.
     - **Config:** `update_check` (default true; `false` wins over the app), `release_api`
       (default `https://api.github.com/repos/RomanoZumbe/Hearth`), `install_type`. Settings
       table `update_check` = "0" when an admin switches it off.
     - **The notice:** the newest release offered, when newer by SemVer. Pre-releases (the
       GitHub flag or a `-` in the version) only for a server running a pre-release (a release
       candidate or a dev build: `0.9.0-rc.1-dev+…` sees `0.9.0`, a newer rc and newer
       releases).
     - **Install type:** `install_type`, else detected: `/.dockerenv` → docker,
       `/opt/hearth/bin/hearth` → pi, a `hearth-server` next to the binary → archive, else
       source. The Dockerfile sets `HEARTH_INSTALL_TYPE=docker`, `contrib/install/hearth-server`
       `archive`, the Pi image's `hearth-server.service` `pi`. Steps per type (the archive's
       with the download address for this machine's arch).
     - **Bridge builds:** only from the release whose version equals this server's (release
       builds; dev builds have none, `publish_bridge.sh` stays for them). Per arch (aarch64,
       x86_64): skipped when `bridge_builds` already has that version, or a newer one (kept);
       else the archive is downloaded, its SHA-256 compared with the release's `SHA256SUMS`
       (a mismatch writes nothing and is reported), `<top>/hearth-bridge` taken out of the
       tar.gz (own small ustar/GNU reader with flate2, no new dependency), written as
       `hearth-bridge-<arch>` (0755, via a temp file) and then `.version`. The existing
       update path offers it to older bridges.
     - **API:** `GET /api/updates` (enabled, config_off, current, prerelease, checked, error,
       available, latest {version, name, notes, url, published, prerelease}, install {type,
       label, steps, note}, bridges [{arch, version, state, message}], source),
       `PUT /api/updates {enabled}` (409 when off in the config), `POST /api/updates/check`
       (409 when off). Admins only.
     - **Web:** Settings → About and updates, for admins: "Hearth X is available" with the release name,
       a link, the notes (folded), how to update, the bridge builds' state, **Check now**, and
       the daily check's checkbox (disabled when the config switched it off).
     - **Tests never ask GitHub:** `tests/run.sh` exports `HEARTH_UPDATE_CHECK=false`;
       `docker_smoke.sh` and `test_install.sh` switch it off too. `HEARTH_TEST_VERSION` stands
       in for the server's version in the update module (as in the bridge).
     - **Tests:** suite `updates` (30 checks) with `tests/fakes/fake_releases.py` (GitHub-shaped
       releases, real tar.gz archives, `SHA256SUMS`, a request log) and three servers it starts
       itself: off in the config (no request, can't be switched on); a release install 1.2.0
       (no pre-release or draft offered, x86_64 build fetched and served, aarch64 refused on a
       wrong checksum, then fetched; a newer 1.2.1 shows the notice with notes and archive steps;
       no second download; an older fake bridge is offered 1.2.0, one on 1.2.0 isn't; switched
       off in the app: no notice, no request; admins only); a pre-release install 1.3.0-rc.1
       (offered rc.2, Docker steps, its own release's builds). Unit tests: pre-release rules,
       steps per type, the tar reader.
       `setupgui` +1: the About card says the check is off in the config, checkbox disabled.
     - **Not done here:** a UI check of the notice itself (the API suite covers its data); the
       first real check against GitHub happens on your server.

8. **Docs and 1.0 readiness.**
   - The README quick start, `docs/install.md` complete, `docs/development.md` with the
     source build, upgrade notes.
   - A last check that a fresh machine gets from zero to music with only docker compose and
     the wizard, done by the agent in a throwaway VM/container and by you on a real machine.
   - Then the decision on 1.0.0.

## Critical files
- **New:**
  - `Dockerfile`, `docker-compose.yml`, `.dockerignore`;
  - `.github/workflows/{ci,release}.yml`;
  - `cliff.toml`, `CHANGELOG.md`;
  - `tools/{bump_version,check_versions,build_release,docker_smoke}.sh`;
  - `contrib/install/{install,uninstall}.sh`;
  - `docs/{install,releases}.md`;
  - `src/version.rs`, `src/setup.rs` (wizard API), `src/updates.rs`.
- **Changed:**
  - `Cargo.toml` (workspace version), `crates/*/Cargo.toml`;
  - `src/config.rs` (optional file, env, data folder);
  - `src/library/` (folders from settings);
  - `src/bridge.rs` / `crates/hearth-bridge` (SemVer updates);
  - `web/app.js` (wizard, Settings → Music folders folders, About);
  - `android/app/build.gradle.kts`;
  - `custom_components/hearth/manifest.json`, `hacs.json`;
  - `tools/pi-image`, `tools/build_id.sh` (replaced);
  - `tests/run.sh` (suite groups);
  - `README.md`.

## Verification
- **Tests:**
  - unit and suite tests per phase, plus the full local `tests/run.sh` after each phase;
  - CI green on GitHub from phase 5;
  - the release dry run in phase 6;
  - the fresh-machine check in phase 8.
- **Real devices:** nothing in CI touches real devices or networks beyond GitHub. Docker smoke
  tests use silent virtual outputs only.
- **Needs you:**
  - pushing workflows and the first tag;
  - the Android release key;
  - making the GHCR package public;
  - a real-machine install.
