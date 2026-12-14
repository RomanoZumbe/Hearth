# Versions and releases

Hearth has **one version number** for everything you install: the server, the bridge, the
web app, the Android app and the Home Assistant integration. A bridge, the app and the
integration with the same number as your server belong together.

The number lives in one place, `[workspace.package] version` in `Cargo.toml`, and everything
else takes it from there.

## What the numbers mean

Hearth follows [Semantic Versioning](https://semver.org): `MAJOR.MINOR.PATCH`.

| Part | Goes up when… | You need to… |
|---|---|---|
| **MAJOR** (`2.0.0`) | something breaks: the config, the HTTP API, plugins, or bridges need an update before the server | read the release notes before updating |
| **MINOR** (`1.4.0`) | new features | nothing |
| **PATCH** (`1.4.2`) | fixes only | nothing |

**Before 1.0.** While the version starts with `0.`, a minor release may still change things
incompatibly. The release notes say so when it does. 1.0.0 comes once Hearth is easy to set
up (see `plan/release.md`).

### Release and development builds

| Build | Version it reports | Where it comes from |
|---|---|---|
| Release | `0.9.0` | a tagged release (built with `HEARTH_RELEASE=1`) |
| Development | `0.9.0-dev+1e4bbee` | any other build: the commit it was built from, plus a time stamp (`.d20261129…`) when it had uncommitted changes |

A development build sorts *before* its release (`0.9.0-dev+… < 0.9.0`). The number shows in:
- Settings → About and updates;
- `/api/status` (`version`, `release`);
- `hearth --version` and `hearth-bridge --version`;
- the first line of the log.

### Bridge updates

The server offers a bridge an update (Settings → Speakers) only when its build for that
bridge is **newer**, or the same version but another build. The second case covers
development builds, which differ only in their build id. Hearth never offers an older build.

A server from a release takes the bridge builds from **its own release** (the archives for
aarch64 and x86-64, checked against `SHA256SUMS`), so bridges follow the server's version.
A build already in `bridge_builds` that is newer, published by hand, is kept.

## Update notice

Once a day, starting a minute after it starts, Hearth asks GitHub's releases API which
releases exist. Only that request goes out (with a User-Agent naming Hearth's version);
nothing about your server or your music is sent.

- **Settings → About and updates** (admins) shows **Hearth X is available**, the release notes, a link to
  the release, and how to update this install:
  - **Docker:** `docker compose pull`, then `docker compose up -d`;
  - **release archive:** download the new archive, unpack it, run its `install.sh --server`;
  - **Pi image:** copy `/data/hearth/hearth.db` off the card, write the new image, put it back;
  - **built from source:** `git pull`, `cargo build --release`, restart.

  Hearth knows the install type from `install_type` (set by the image, the archive's start
  script and the Pi image), or guesses it.
- **Pre-releases** (`X.Y.Z-rc.N`) are offered only to a server that runs a pre-release itself
  (a release candidate or a development build). A release install only hears about releases.
- **Switching it off:** the checkbox in Settings → About and updates, or `update_check = false`
  (`HEARTH_UPDATE_CHECK=false`), which also keeps it off in the app. Then nothing is asked,
  and bridge builds aren't fetched either.
- **Check now** in Settings → About and updates asks at once.
- API: `GET /api/updates`, `PUT /api/updates {"enabled": false}`, `POST /api/updates/check`
  (admins).

## Compatibility

Three things have their own numbers, because they change rarely and independently of
releases:

| What | Number now | Where | Rule |
|---|---|---|---|
| Bridge protocol (HEP) | 1 | `crates/hearth-core/src/proto.rs` (`proto::VERSION`), shown in Settings → About and updates | A server talks to bridges of the same protocol. New messages are optional features announced in the bridge's hello, so older bridges keep working. Only a new protocol number needs bridges updated, and that only comes with a new MAJOR version. |
| Plugin API | 1 | `src/plugins.rs` (`API_VERSION`), a plugin's `hearth = 1` | A plugin written for API 1 runs on every Hearth that supports API 1. New host functions and slots are additions. A new API number comes only with a new MAJOR version, and Hearth then says which plugins need updating. |
| Database schema | grows by itself | the `meta` table (`schema`) and the migrations in `src/library/` | Upgrading migrates the database when the server starts. Going back to an older version after that isn't supported. Back up `hearth.db` first if you might. |

**Separate versions:**
- **Plugins** carry their own `version` in `plugin.toml`.
- **The plugin SDK crate** (`crates/hearth-plugin`) follows the plugin API, not Hearth's
  version.
- **The knob's firmware** has its own version (shown on the knob and on its plugin page in Settings).

## The changelog

`CHANGELOG.md` lists every release, newest first:
- a short summary written by hand;
- then the commits, grouped by area (Plugins, Spotify, Speakers and sync…).

The list is generated with [git-cliff](https://git-cliff.org) from the commit messages,
which read `Area: what changed`. The grouping is in `cliff.toml`. Merges and test-only
commits are left out.

## Making a release

1. Run `tools/bump_version.sh 0.10.0`. It:
   - sets the number in `Cargo.toml`, `Cargo.lock` and the Home Assistant manifest (the
     Android app reads it from `Cargo.toml`);
   - adds the CHANGELOG section;
   - runs `tools/check_versions.sh`;
   - commits "Release 0.10.0".
2. Write the summary at the top of the new CHANGELOG section, then `git commit --amend`.
3. Tag and push: `git tag -a v0.10.0 -m "Hearth 0.10.0" && git push origin main v0.10.0`.

   `bump_version.sh 0.10.0 --tag` tags straight away, if the summary can wait.
4. The release workflow (`.github/workflows/release.yml`) builds everything for the tag and
   publishes it. See [What a release contains](#what-a-release-contains).

### Release candidates

A release candidate is a pre-release version: `tools/bump_version.sh 0.10.0-rc.1`, tag
`v0.10.0-rc.1`. SemVer orders it before the release (`0.10.0-rc.1 < 0.10.0-rc.2 < 0.10.0`),
and bridges update along that order.
- **On GitHub:** marked **pre-release**. Its Docker images get only the version tag, never
  `latest`.
- **Android:** the app's versionCode counts candidates too: (major·10000 + minor·100 + patch)·100
  plus the candidate's number, or 99 for the release itself (`0.10.0-rc.1` → 100001,
  `0.10.0` → 100099). So a candidate updates to the release.

### Trying the workflow without publishing

- **Branch:** push to the branch `release-dry-run`, or start **Actions → Release → Run
  workflow**. Everything is built and tested (the install tests on x86-64 and arm64, the Docker
  smoke test, the app, the HACS zip, the Pi image on request), but nothing is published. The
  files stay as workflow artifacts for a few days.

### What a release contains

| File | What |
|---|---|
| `hearth-<version>-linux-x86_64.tar.gz` | server and bridge for PCs and servers ([install](install.md#release-archives-linux)) |
| `hearth-<version>-linux-aarch64.tar.gz` | the same for Raspberry Pi 3/4/5 (64-bit) and other arm64 boards |
| `hearth-<version>-windows-x86_64.msi` | the Windows installer, server or bridge ([install](install.md#windows)); unsigned |
| `hearth-<version>-windows-x86_64.zip` | the same files without installing |
| `hearth-<version>.apk` | the Android app (`…-debug.apk` while no release key is configured) |
| `hearth-ha.zip` | the Home Assistant integration, as HACS installs it (`hacs.json`: `zip_release`) |
| `hearth-browser-chromium-<version>.zip`, `hearth-browser-firefox-<version>.xpi` | the [browser extension](browser-extension.md); the .xpi is signed by Mozilla once the repository secrets `AMO_JWT_ISSUER` and `AMO_JWT_SECRET` hold an addons.mozilla.org API key |
| `hearth-pi-<version>-arm64.img.xz` (+ `.sha256`) | the Raspberry Pi image, added when its slower build is done |
| `SHA256SUMS` | checksums of the files above (the Pi image has its own `.sha256`) |
| `ghcr.io/romanozumbe/hearth:<version>` | the server image (amd64, arm64); `latest` = the newest release |
| `ghcr.io/romanozumbe/hearth-bridge:<version>` | the bridge image |

Every file and both images carry **signed build provenance** (GitHub artifact attestations):
proof that they were built by this repository's workflow from the tagged commit.

### Verifying a download

```sh
sha256sum -c SHA256SUMS --ignore-missing
gh attestation verify hearth-0.10.0-linux-x86_64.tar.gz -R RomanoZumbe/Hearth
gh attestation verify oci://ghcr.io/romanozumbe/hearth:0.10.0 -R RomanoZumbe/Hearth
```

### The Android release key

The workflow signs the app with a release key when the repository has these secrets:
- `ANDROID_KEYSTORE_B64` (the keystore, base64);
- `ANDROID_KEYSTORE_PASSWORD`;
- `ANDROID_KEY_ALIAS`;
- `ANDROID_KEY_PASSWORD`.

Without them it attaches a debug-signed `…-debug.apk` and says so in the release notes. The app
switches between the two keys only by uninstalling: Android refuses an update signed with
another key. Locally the same build signs with the key when `HEARTH_KEYSTORE` (the file),
`HEARTH_KEYSTORE_PASSWORD`, `HEARTH_KEY_ALIAS` and `HEARTH_KEY_PASSWORD` are set.

### The Docker images' visibility

New packages on GitHub's container registry start **private**. Once, after the first release:
the repository's **Packages** → `hearth` (and `hearth-bridge`) → Package settings → Change
visibility → Public. Then `docker pull` works without logging in.

`tools/check_versions.sh` checks that every part carries the same number. With a tag
(`tools/check_versions.sh v0.10.0`), it also checks that the tag matches and that the
changelog has the section. CI runs it.

`tools/version.sh` prints the version string the binaries report. The build scripts use it
for the version files of bridge builds offered as updates (`tools/publish_bridge.sh`). A
release server reads the version of its bridge builds from the release tag.

## Release archives

`tools/build_release.sh x86_64` (or `aarch64`) builds the release archive for that machine
type: `target/release-dist/hearth-<version>-linux-<arch>.tar.gz`.
- **Contents:** the server and the bridge (stripped); the web app, themes and plugins (built);
  the example config; the systemd units; the start script `hearth-server`; `install.sh` and
  `uninstall.sh`; a README.
- **Built in a Debian 12 container,** so it needs glibc 2.34 or newer.
- **Checksums:** `SHA256SUMS` lists the archives built so far.

`tools/test_install.sh x86_64` checks an archive in a throwaway Debian container:
- it installs the server with a music folder, starts it and checks the version and a scan;
- it installs over it (data kept), installs a bridge, then uninstalls and purges.

The release workflow checks the arm64 archive the same way, natively on GitHub's arm64 runners
(`tools/test_install.sh aarch64`). Locally that would need qemu registered for Docker, which takes
privileged Docker.

Installing from an archive is described in [Installing Hearth](install.md#release-archives-linux).
