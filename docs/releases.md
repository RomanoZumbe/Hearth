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
- Settings → About;
- `/api/status` (`version`, `release`);
- `hearth --version` and `hearth-bridge --version`;
- the first line of the log.

### Bridge updates

The server offers a bridge an update (Settings → Devices) only when its build for that
bridge is **newer**, or the same version but another build. The second case covers
development builds, which differ only in their build id. Hearth never offers an older build.

## Compatibility

Three things have their own numbers, because they change rarely and independently of
releases:

| What | Number now | Where | Rule |
|---|---|---|---|
| Bridge protocol (HEP) | 1 | `crates/hearth-core/src/proto.rs` (`proto::VERSION`), shown in Settings → About | A server talks to bridges of the same protocol. New messages are optional features announced in the bridge's hello, so older bridges keep working. Only a new protocol number needs bridges updated, and that only comes with a new MAJOR version. |
| Plugin API | 1 | `src/plugins.rs` (`API_VERSION`), a plugin's `hearth = 1` | A plugin written for API 1 runs on every Hearth that supports API 1. New host functions and slots are additions. A new API number comes only with a new MAJOR version, and Hearth then says which plugins need updating. |
| Database schema | grows by itself | the `meta` table (`schema`) and the migrations in `src/library/` | Upgrading migrates the database when the server starts. Going back to an older version after that isn't supported. Back up `hearth.db` first if you might. |

**Separate versions:**
- **Plugins** carry their own `version` in `plugin.toml`.
- **The plugin SDK crate** (`crates/hearth-plugin`) follows the plugin API, not Hearth's
  version.
- **The knob's firmware** has its own version (shown on the knob and in its plugin tab).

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
4. The release workflow builds everything for the tag and publishes it (release plan,
   phases 5–6).

`tools/check_versions.sh` checks that every part carries the same number. With a tag
(`tools/check_versions.sh v0.10.0`), it also checks that the tag matches and that the
changelog has the section. CI runs it.

`tools/version.sh` prints the version string the binaries report. The build scripts use it
for the version files of bridge builds offered as updates (`tools/publish_bridge.sh`).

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

The arm64 archive is checked the same way on GitHub's arm64 runners by CI (release plan,
phases 5–6). Locally that would need qemu registered for Docker, which takes privileged Docker.

Installing from an archive is described in [Installing Hearth](install.md#release-archives-linux).
