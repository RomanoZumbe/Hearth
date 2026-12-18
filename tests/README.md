# Tests

`tests/run.sh` runs the unit tests and then API and UI suites against real Hearth servers.
Everything is silent and isolated: virtual outputs, fake MPD/Sonos/streaming services
(`fakes/`), generated sine-tone libraries (`gen_music.sh`), UPnP limited to the fakes, no MPD
discovery, no sound cards.

```sh
tests/run.sh                 # all offline suites
tests/run.sh zones eq        # selected suites
ONLINE=1 tests/run.sh        # adds suites that query MusicBrainz/Wikipedia (public test album only)
```

Needs cargo, node (jsdom is installed into `tests/ui/node_modules` on the first run), python3
and ffmpeg. Logs and generated music go to `$HEARTH_TEST_DIR` (default `~/.cache/hearth-tests/default`, on disk: `/tmp` is often a RAM disk that full runs can fill).

- `ui/*.mjs`: the real web client (`web/app.js`) in jsdom; shared helpers in `ui/lib.mjs`
  (`HEARTH_URL` selects the server).
- `api/*`: HTTP/WebSocket-level checks (MPD output, volume ranges, live inputs, EQ + spectrum,
  persistence across restarts, access key, library/playlists, timers/alarms, calibration, Cast,
  endpoint formats incl. FLAC through a real `hearth-endpoint` (the bridge's single-card alias) on
  ALSA's null device, bridges with a Python fake bridge (`bridge`) and the real `hearth-bridge`
  with virtual devices only (`bridgeprog`, `volume`, `parity`)).
- `HEARTH_FAKE_DEVICES=<file.json>` gives the server (and the bridge) virtual sound cards and
  inputs instead of real ones (`inputs`, `inputsgui` suites); virtual inputs send an inaudible
  test pattern that the tests check sample by sample.
- `fakes/*`: fake bridge (`fake_bridge.py`), fake MPD player, Sonos household, TIDAL/Spotify/radio APIs, a UPnP renderer and a
  Google Cast device (TLS with a throwaway self-signed certificate, made with openssl).

Needs openssl for the Cast suite.

## Groups, shards and CI

```sh
tests/run.sh --list                       # the suites that would run, one per line
HEARTH_SHARD=2/5 tests/run.sh             # every 5th suite, starting with the 2nd
HEARTH_CI=1 tests/run.sh                  # without the "local" group (below)
HEARTH_DOCKER=0 tests/run.sh              # without the suites that need Docker
HEARTH_DOCKER=only tests/run.sh           # only those
HEARTH_SKIP_BUILD=1 HEARTH_SKIP_UNIT=1 …  # use the binaries in target/release, skip the unit tests
```

- **Docker suites** (`DOCKER_SUITES` in `run.sh`: `layoutshots`, `e2ecrawl`, `e2eflow`,
  `wasmplugins`, `wasmhooks`, `mcp`, `knob`, `knobnavgui`, `roomcorrection`,
  `roomcorrectiongui`, `mixes`, `mixesgui`, `mixesha`) need Docker: a headless Chromium (image
  `hearth-shot`, `tools/ui-shot`) and the WASM plugin builds. Without Docker they're left out.
  - `e2ecrawl` (`e2e/crawl.mjs`): every page and Settings tab in the real browser, with no
    accounts, then as admin, user, listener and guest; fails on JS errors, failed or refused
    requests, the error screen or an empty page (screenshots of failures in the log folder).
  - `e2eflow` (`e2e/flow.mjs`): the main flows with real mouse clicks and typing, from the
    first-run wizard to logging out (play, group, EQ, a playlist, Review, a plugin), and the
    player bar's layout at 1440–900 px.
- **Checks of the whole API:** `permmatrix` calls every route of every module as admin, user,
  listener, guest, device and nobody and compares with the permission table; `upgrade` sets up a
  database with the previous release (its archive is downloaded once from GitHub and checked
  against SHA256SUMS, or `HEARTH_PREV_ARCHIVE`) and opens it with this server.
- **FreeIPA** (`ipa`, `ipagui`): a fake directory (`fakes/fake_ldap.py`, plain LDAP) and
  Hearth's fake Kerberos, switched on by a keytab file starting with `HEARTH-FAKE-KEYTAB` together
  with `HEARTH_IPA_FAKE_GSS=1`. LDAPS and the BER code are covered by the unit tests (an
  in-process directory with a generated CA). Hearth's real Kerberos bind against a real FreeIPA
  is an ignored unit test run by hand (`real_kerberos_bind`, see `src/ipa/gss.rs`).
- **Outside `run.sh`:** `tools/check_api_docs.py` and `tools/check_config_docs.py` (in CI's
  Checks job), `tools/check_release.sh` (a published release from the outside), `tools/soak.sh`
  (hours of busy playback watched for leaks; not in CI).
- **The "local" group** runs only on a developer's machine and is left out with `HEARTH_CI=1`:
  the Pi builds under qemu (`*arm64`, only present after `tools/build_arm64.sh`), `groupsync`,
  which checks sync to a few milliseconds and needs an unloaded machine, and `cast`, whose fake
  Cast device on GitHub's runners sometimes receives no audio in its two-second measuring window
  (twice in eight runs, also after waiting for the first bytes; it passes reliably locally).
- **GitHub Actions** (`.github/workflows/ci.yml`) builds once, runs the unit tests, then the
  suites in five parallel shards with `HEARTH_CI=1 HEARTH_DOCKER=0`, plus one job for the Docker
  suites. Failed jobs upload their logs as an artifact. The HA suites set up their own venv
  with uv (`tests/ha/requirements.txt`).
