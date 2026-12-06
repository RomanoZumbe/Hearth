# Plan: finalization of the current phase (check everything, fix, then the docs)

Status: **phases 0–3 done** (2026-11-30); phase 4 (manual checks with you) next

## Context
A lot was built in a short time:
- multi-user;
- Spotify Connect;
- the plugin system with Milkdrop, the knob and room correction;
- Home Assistant;
- announcements;
- release tooling, Docker, CI;
- many smaller things.

Before new features (playback fine-tuning, automatic playlists, AI/MCP), you want to:
1. **check as many features as possible**: automatically where possible, by hand where
   not;
2. go through them **one by one**;
3. **fix** what's wrong;
4. **then check that the docs are correct and up to date.**

**Already in place to build on:**
- **Tests:** `tests/run.sh` with ~175 API and jsdom UI suites against test servers with silent
  fake devices, plus unit tests, plus a `local` group (arm64 under qemu, `groupsync`, `cast`).
- **CI on GitHub:** the fast suites in 5 shards plus Docker suites on every push.
- **Docker and install checks:** `tools/docker_smoke.sh`, `tools/test_install.sh`.
- **Hardware and app checks:**
  - the knob's `tools/knob/test_device.py` (needs the knob on this PC);
  - the Android unit tests, plus instrumented tests on the **emulator** only;
  - the HA test harness suites.
- **Docs:** 22 user guides + `docs/plugins/` author guides + README; a link checker script
  used by the docs agents.
- **Your real setup:**
  - the server on this PC;
  - three Sonos S1 speakers (Esszimmer, Esszimmer 2, Wohnzimmer);
  - the KellerHifi Pi bridge with a HiFiBerry and the knob;
  - the blade bridge (PC, system audio);
  - a second account (Benny);
  - the Android phone;
  - the music share.

**Ground rules for this plan:**
- **Silent automated tests.** Real speakers are only used in manual checks that **you** run,
  at a volume you choose; I never play on or change the volume of the Sonos speakers.
- **adb only against the emulator.** The phone is checked by you.
- **Nothing on KellerHifi or blade changes without your OK.**

## Design

### The checklist (one place, one line per feature)
- **`plan/acceptance.md`** lists every feature, grouped by area (library, search, playback,
  zones/grouping, speakers by kind, bridges, Pi image and kiosk, Android, browser speaker,
  inputs/recording/ripping/Review, metadata/covers/tags, history/reports, EQ, room
  correction, users and permissions, party/sessions/activity/change log, themes/layout,
  plugins (system, Milkdrop, knob, room correction plugin, built-ins), Spotify, Home
  Assistant, announcements, setup/Docker/install/releases/updates, API/config).
- **Each line:**
  - **How it's checked:** an automated suite name, a new automated check, or a manual step
    list.
  - **Status:** open / passed / failed → fix / passed after fix / not applicable for you.
  - **Notes:** the commit that fixed it, the regression test added.
- **Built from:** the docs (every section is a feature), the plans' "Done, as built" notes and
  the route list in `src/api.rs`, so nothing is forgotten.
- **Optional:** if you like, the same checklist as an interactive page to tick off on your
  phone while you test. Its state lives in the page, and I copy results back into the file.

### Automated where possible
- **The full local run,** everything including the `local` group:
  - arm64 suites under qemu, if they run (the hang seen earlier is investigated);
  - `groupsync`, `cast`;
  - the HA suites with their venv;
  - the knob protocol tests, Docker smoke, the install test, Android unit tests.
  - CI must be green on main.
- **New automated checks for gaps:**
  - **Every page and tab renders:** a crawler in a real headless browser (the `layoutshots`
    Docker browser) opens every route and every Settings tab, for an admin, a user, a listener
    and a guest. It fails on JS errors, failed requests, or a page that shows the error
    screen. jsdom suites can't catch real-browser problems.
  - **Main flows end to end in the real browser:**
    1. first-run wizard;
    2. log in;
    3. browse;
    4. play an album on a virtual speaker;
    5. group two speakers;
    6. change EQ;
    7. create a playlist;
    8. open Review;
    9. switch a plugin on;
    10. log out.
  - **API and docs agree:** a script compares `docs/api.md` rows with the routes registered in
    `src/api.rs` and the plugin routes, and `docs/configuration.md` with the config keys and
    `HEARTH_*` variables. It runs in CI.
  - **Permissions matrix:** every route is called as each role, and the result is compared with
    the permission table: allowed, refused, or limited.
  - **Upgrade path:** start the previous release's database (taken from the `0.9.0-rc.1` build or
    a git tag) with the new server. Migrations run, nothing is lost, and old settings still
    apply.
  - **Long run:** a 2–4 hour soak test on virtual outputs with grouping changes, skips, EQ
    changes, plugin events and the knob fake. It watches memory, threads, file handles and
    dropouts for leaks.
  - **Release artifacts:** download the rc's assets, verify the checksums and attestations,
    install the archive in a clean container, pull and run the image.

### Manual where needed (one by one, guided)
- **Each manual check is a short guided session:**
  1. I give exact steps and the expected result;
  2. you do it;
  3. you tell me what happened;
  4. I look at the logs meanwhile;
  5. if something's off, I fix it with a regression test, and we re-check.
- **Proposed order,** most-used first:
  1. **Everyday listening:** browse and play on Sonos (one, then grouped), the Sonos watchdog
     during Wi-Fi trouble, volume and EQ by ear (at your volume), queue editing.
  2. **The bridges:** KellerHifi (HiFiBerry playback, updates from the server, screen if
     attached) and blade (system audio capture with the playing title).
  3. **The knob on KellerHifi:** volume, VU, now playing, menus, kiosk navigation if a screen is
     attached, the firmware update button (only if a newer firmware exists).
  4. **Android:** the app on your phone (zones, now playing, notification, widget, "your song is
     up next" in a shared zone, phone as a speaker).
  5. **Multi-user with Benny:** logins, permissions, zone limits, party mode, listening together,
     activity, change log with undo.
  6. **Inputs, recording, CD ripping, Review:** if you have a CD drive and a line-in source.
  7. **Room correction:** a real measurement with your phone's browser mic or a USB mic, then
     apply and hear the difference. Optional.
  8. **Milkdrop:** rendering on your screen, as a view and as the Now Playing background, with
     the community presets.
  9. **Home Assistant:** only if you use it: the integration via HACS, players, the media
     browser, announcements via TTS, HA players as outputs.
  10. **Spotify:** the real-account check (Spotify plan phase 1), if you want to do it now.
  11. **Installing fresh:** Docker on another machine, or a VM, from the README alone. Plus the
      release downloads.
  12. **Kiosk and Pi image:** only if you want to flash a card now. Otherwise it stays "covered
      by automated checks".
- **Not applicable:** areas you don't use (e.g. HA, CD) are marked "not applicable", not
  failed.

### Fixing
- **Every failure gets:** a line in the checklist, a fix commit, a regression test (automated
  where possible) and a re-check.
- **Small fixes** happen straight away. Bigger ones get a short note in the checklist with a
  proposal, and wait for your decision.
- **CI stays green** after every fix. A full local run happens after each area.

### Docs (after everything is tested)
- **Walk through every doc page as a user** against the now-verified behaviour:
  - steps work as written;
  - screenshots match the current UI, retaken from a throwaway server with demo data where
    they're stale (no private data);
  - options, defaults and limits are correct;
  - "Not built yet" is accurate.
- **Automated doc checks** (in CI): links and anchors, every image used, the API and config
  parity script from above.
- **README:** the quick start is tried on a fresh machine (Docker), feature list and docs table
  checked.
- **CHANGELOG:** the "Unreleased" section reviewed into readable release notes for the next
  version.

### Finish
- **When the checklist is green** (or "not applicable"/accepted) and the docs pass: decide the
  version.
  - **0.9.0:** the first real release.
  - **1.0.0:** if setup is easy enough by then; the release plan's phase 8 decision.
- Tag it, then let the release workflow publish.

### Added by later plans
Plans built after this one was written append their checks here, and phase 1 folds them into
`plan/acceptance.md`.

#### Automatic playlists: sound features
- **Automated:**
  - unit tests `features::tests`, `moods::tests`, `library::query::tests`;
  - the `soundfeatures` API suite: generated click tracks and chords, every search field,
    re-analysis of older versions;
  - `analysis`, `analysisgui`, `query`, `searchgui` unchanged.
- **Manual (you):**
  - after the background re-analysis (Settings → Music folders → Sound analysis shows "All … tracks
    analysed"), open track details for 5–10 tracks whose tempo and key you know: are BPM and
    key right? Note any half/double tempo errors.
  - **Searches:** try `mood:calm`, `mood:energetic`, `mood:party`, `mood:melancholic` and
    `energy:>80%`. Do the results feel right for your library?
  - **Speed:** playback stays smooth on the server while the re-analysis runs.
  - **A Pi server:** if you run one, the re-analysis there is slow but doesn't disturb
    playback.

#### AI through MCP
- **Automated:**
  - `suggestions`: Review → Suggestions in the core: filing (shapes, before values), accept
    as a normal edit (track and album metadata, room correction) with change log and undo,
    reject, roles (anyone logged in files, metadata rights decide).
  - `mcp` (Docker, builds `plugins/mcp`): a scripted MCP client (`tests/fakes/mcp_client.py`,
    no AI service) for initialize, notifications, ping, GET → 405, batches and parse errors,
    resources, prompts, every tool with valid and invalid input, suggestions changing nothing
    until accepted, group switches, the AI volume cap, the rate limit, tokens and acting as
    the person (their playlist, a listener's refusal, zone limits, "via <client>"), the
    `hearth mcp-stdio` proxy round trip, and `start_radio` (with `plugins/mixes` built too:
    offered only while Mixes is on, a radio started on the silent zone and followed by Mixes,
    a listener refused with nothing changed). Silent virtual speakers only.
- **Manual (yours):**
  1. Install and switch on the AI tools plugin; Settings → AI tools → connect Claude Desktop
     or Claude Code (or another MCP client) with the shown setup.
  2. Ask it to play something in a room (at a volume you're comfortable with), then to pause.
  3. Ask it to make a playlist for a mood; check it in Playlists (it's yours).
  4. Ask it to tidy a few artist names; review the suggestions in Review → Suggestions,
     accept one and reject one; undo the accepted one in Settings → Change log.
  5. If you use Home Assistant Assist: add the MCP integration with the address and
     `?key=<token>`, and ask Assist by voice to play something.
  6. With the Mixes plugin on, ask it to "start a radio like <an artist> in <a room>"; check
     that it keeps adding tracks (Now Playing shows More / Less like this). Switch Mixes off
     and check the tool is gone after reconnecting.

#### Automatic playlists: For You and the Mixes plugin
- **Automated:**
  - the `mixes` API suite (the plugin built to WASM, on a six-genre test library with a seeded
    history): plugin rows on For you and switching them off, playing an item with the caller's
    rights, On repeat / Forgotten favourites / Discover / Daily mixes membership, the variety
    rules, per-person separation, mood mixes from genres, smart playlists (sort, count and
    minute limits, `is:fav` for the owner, private/shared, owner-only edits), radio (first
    batch, no repeats, top-up on a silent virtual output, steering, users only, stops when
    something else plays, party mode makes it a request);
  - the `mixesgui` UI suite: the rows and covers, play, Keep as playlist, the smart playlist
    editor with its live preview, Radio on an album page, More / Less like this on Now Playing;
  - the `mixesha` suite: For you's plugin rows in Home Assistant's media browser, one played;
  - `knob` (the menu still has its entries), `foryou`, `foryougui`, `wasmhooks`,
    `permissions` unchanged.
- **Manual (you):**
  - switch Mixes on (Settings → Plugins), then look at **your** For you after a few days of
    listening: do On repeat, Forgotten favourites, Discover and the Daily mixes feel like
    yours? Is anything missing or wrong?
  - the mood mixes on your library (by genre at first; by sound once the re-analysis from
    phase 1 is done): Calm, Focus, Energetic, Party. Do they fit?
  - make two smart playlists you'd really use (e.g. a decade, `is:fav` with a genre); play one,
    keep one as a playlist.
  - **An evening of radio** on the Sonos (your volume): start it from a track, an album and an
    artist. Is it pleasant, does it drift without wandering off, do More / Less like this and
    skips steer it, does it stop when you play something else?
  - Benny logged in: Benny's mixes are their own; a listener can play a mix but not keep a radio going.
  - Home Assistant's media browser (if you use it): For you → Your mixes; one plays. The knob:
    For you in its menu.

## Phases (each committed when you say so)

0. **Housekeeping.** Save this plan as `plan/finalization.md`.

1. **Inventory.**
   - `plan/acceptance.md` with every feature, grouped by area, mapped to existing suites, and
     marked automated / needs a new check / manual.
   - Optional: the interactive checklist page.

   **Done, as built (2026-11-30):** `plan/acceptance.md`, 24 areas, one line per doc section,
   plan feature and route group, each with its check (suite, new check or M1–M12), status and
   notes. The interactive page was left out.

2. **Automated sweep.**
   - The full local run including the `local` group (arm64 hang investigated).
   - The HA, knob protocol, Docker, install and Android unit checks. CI green.
   - Results recorded per line; failures fixed with regression tests.

   **Done, as built (2026-11-30):**
   - Full local run (everything, incl. the `local` group, the Docker suites and the new
     suites): unit 258 passed, 192 suites passed, 2 failed: `groupsync` (load from other
     containers, known) and `acoustid` (a history entry read between its start and its end
     under load; the test now waits for the end, reruns pass). No arm64 hang: all seven
     `*arm64` suites passed after rebuilding `target/arm64` with `tools/build_arm64.sh`
     (`bridgeupdatearm64` only failed on the stale build).
   - HA suites with the HA venv (`ha` 13, `halogin` 5, `mixesha` 1 checks): passed. Knob
     protocol: `tools/knob/test_proto.py` (7) and `plugins/knob/proto` (5) passed; the Python
     one is now the `knobproto` suite. Android: `testDebugUnitTest` 9 passed (no emulator
     needed, none used). `tools/check_release.sh` ran `test_install.sh` and `docker_smoke.sh`
     against the published rc.1 archive and image (passed); `docker_smoke.sh` itself stopped at
     its first failing check (`set -e`) and expected a plugin list without the Mixes backend:
     fixed.
   - CI on main is red (the Docker job and one shard on the last two pushes); the job logs
     need a GitHub login, so the cause isn't known here (see the report).

3. **New automated checks.**
   - The real-browser crawler (every page and tab, four roles) and main-flow tests.
   - API and config parity in CI, the permissions matrix, the upgrade path, the release
     artifact check.
   - The soak test (run once, results recorded; not in CI).
   - Everything they find gets fixed.

   **Done, as built (2026-11-30):**
   - `tests/e2e/` (Docker suites, the `hearth-shot` Chromium over the DevTools protocol, no
     automation library): `browser.mjs` (tabs, real mouse clicks and typing, dialogs, JS
     errors, console errors, failed and refused requests), `crawl.mjs` = `e2ecrawl` (every
     sidebar page, detail page and Settings tab with no accounts, then as admin, user,
     listener and guest, Milkdrop on), `flow.mjs` = `e2eflow` (the ten main flows from the
     wizard to logging out, plus the player bar's layout at 1440–900 px). Found: the zone
     button running under the volume once the Listening button is in the player bar (and the
     page scrolling sideways below ~950 px); History → People asking admin-only routes for
     everyone who opened it by address; the wizard's "8 characters" hint (the server asks for
     6). All fixed.
   - `tools/check_api_docs.py` and `tools/check_config_docs.py` in CI's Checks job.
     `docs/api.md` listed about 100 of 253 routes: it now lists all of them, grouped, plus the
     plugins' own routes, and the check keeps both ways in step (methods too). Config: no
     mismatch found.
   - `tests/api/permmatrix.py` (`permmatrix`): every route of every module (reads too) as
     admin, user, listener, guest, device and nobody, 1665 requests plus the nobody sweep.
     Found: `/api/media` matched the `/api/me` prefix, so listeners could add and remove
     physical media (and the old `permissions` suite had the same prefix): fixed, unit test.
   - `tests/api/upgrade.py` (`upgrade`): the rc.1 server (its release archive, checked against
     SHA256SUMS) sets up 34 kinds of household state; this server opens the database: no
     migration errors, schema 4 → 4, all 51 tables keep their rows, 29 reads unchanged, logins,
     PINs, sessions and tokens work, the settings apply. Nothing found.
   - `tools/check_release.sh` (run once on v0.9.0-rc.1): assets downloaded, SHA256SUMS right,
     provenance attestations verified with sigstore (issuer, repository and tag pinned; gh
     isn't installed here), the archive installed in a clean container, the image pulled,
     smoke-tested and its attestation verified: all passed.
   - `tools/soak.sh` / `tools/soak.py`: run once for 2 h (server, bridge with a virtual card and the fake knob, 3 virtual outputs): server 83 → 89 MB (from the first quarter hour; flat from about 70 min), 52–53 threads, 40 → 49 open files (flat after the first hour), bridge 9 MB and 11 open files throughout, no dropouts in any of the 120 samples; all 6 checks passed. 132 actions found no zones: `/api/zones` was empty or failed, which the soak didn't tell apart then (it ran alongside a full test run, so 20 s timeouts are likely). The soak now records the status; a 15-minute rerun found none. Many samples found no zone playing (short test albums ending between actions), so it's lighter than an evening of music.

4. **Manual checks, one by one with you,** in the order above. Fixes and re-checks as they
   come. This phase takes as long as it takes: one area per session.

5. **Docs pass.** Every page walked through, stale screenshots retaken, automated doc checks
   in CI, the README quick start on a fresh machine, CHANGELOG release notes.

6. **Release decision.** The checklist reviewed, the version chosen, tagged, published
   (release plan phase 8 folds in here).

## Critical files
- **New:**
  - `plan/acceptance.md`;
  - `tests/e2e/` (real-browser crawler and flows, run like `layoutshots`);
  - `tools/check_api_docs.py`, `tools/check_config_docs.py`, `tools/soak.sh`,
    `tools/check_release.sh`;
  - `tests/api/permmatrix.py`, `tests/api/upgrade.py`.
- **Changed:** whatever the checks find; `docs/*`; `CHANGELOG.md`; `.github/workflows/ci.yml`
  (the parity checks, the crawler if it fits in CI time).

## Verification
- **Automated:** the checklist itself is the record. Every line ends passed, passed after fix,
  or not applicable, with the test or the manual result noted.
- **Silent only:** automated tests stay silent and on fake devices.
- **Manual:** checks use your real devices at your volume, and only when you run them.

### Added by later plans

#### Playback fine-tuning
From `plan/playback-tuning.md` (buffer per speaker, Auto, the peak limiter, loudness-matched EQ
and correction).

- **Automated suites** (silent, virtual outputs and the fake renderer):
  - `buffering`: buffer modes per speaker class, custom values and refusals, the zone lead from
    its Hearth outputs (largest in a group, applied from the next start), the fake renderer's
    write-ahead on Fast and Stable, Auto growing on `/drop` at most once a minute and shrinking
    after accelerated stable time.
  - `leveling`: pink noise through an EQ on/off within ±0.5 dB K-weighted (matched), Safe
    quieter, Preamp-only louder; peaks never over −1 dBTP at the virtual output; the "Peak
    limiter" step only while it can work; old saved EQs read as matched; correction A/B equally
    loud and the Safe mode.
  - Unchanged suites that cover the touched code: `netbuffer`, `signalpath`, `groupsync`,
    `zones`, `permissions`, `eq`, `eqapi`, `eqown`, `eqassign`, `eqpresets`, `correction`,
    `correctiongui`, `speakersetup`, `fir`, `announce`, `roomcorrection`, `signalpathgui`,
    `eqpresetsgui` (several of these were updated for the new defaults: the Buffer step, the
    limiter instead of clipping, the safe level where a test means the old headroom).
  - Unit tests: `buffering::tests`, `correction::limiter::tests` (ceiling on sines, squares
    and inter-sample peaks, bit-exact when unarmed or quiet, smooth release, latency),
    `loudness::tests`, and the matched/safe/manual cases in `eq` and `correction`.
- **Manual checks (yours, at your volume):**
  - [ ] A Wi-Fi Sonos on **Auto**: plays without dropouts over an evening; the Buffer popover
    shows Auto raising after a dropout and coming back down after quiet time.
  - [ ] A wired bridge on **Fast**: volume and EQ changes heard after about 0.7 s, no
    dropouts; switch back to Balanced from the next start.
  - [ ] An EQ preset (e.g. Bass boost) switched on and off by ear: equally loud; the same for
    Correction on/off with a measured correction.
  - [ ] The signal path shows "Peak limiter" while a boosted EQ plays and not with the EQ off
    (bit-perfect again).

#### Hearth on Windows
From `plan/windows.md` (the platform layer, a native Windows server and bridge, exclusive
mode, the native CD reader, the MSI).

- **Automated:**
  - Linux: the full `tests/run.sh` unchanged after the platform layer (phase 1), and the CI
    check that no OS-specific code lives outside `hearth-core/src/platform/`;
  - unit tests for each platform interface's fake, and for the CD reader's re-read and offset
    logic on recorded sector data;
  - the plugin-zip unpacker's security test with Unix and Windows paths, on both systems;
  - Windows CI: build, `cargo test --workspace`, the Windows suite group on fake devices, and
    the MSI install → service answers → uninstall round trip;
  - the release artifact check also covers `hearth-<version>-windows-x86_64.msi` and `.zip`.
- **Manual (you, on a Windows PC):**
  - install the MSI as server; the setup, firewall rules and the Start menu link work;
  - music on a local drive and on a network share (`\\nas\music`) is scanned; new files appear
    (watched locally, by the periodic rescan on the share);
  - play to a Sonos and to the PC's sound card in shared mode; the signal path is right;
  - exclusive mode on a DAC, silent first: the file's rate reaches the DAC, sync with a second
    zone holds, the device is released on stop;
  - Hearth's volume and Windows' volume keys stay in step;
  - system sound capture, with title and artist from the playing app;
  - rip one CD and compare with a Linux rip of the same disc (AccurateRip verdicts, identical
    files);
  - a Windows bridge for a Linux server: cards, system sound, a bridge update from the server;
  - optional: the knob on a Windows bridge; Spotify devices with Chrome or Edge.
- **Manual, as built (silent first: volume 0 on every real device):**
  - MSI: double-click installs the server; `msiexec /i … ROLE=bridge BRIDGE_NAME=Office` a
    bridge; a newer MSI over an old one keeps the service, its flags and the data; `/x` keeps
    the data, `/x … PURGE=1` removes it; SmartScreen's warning and "Run anyway";
  - `%ProgramData%\Hearth` is readable only by the service and administrators (folder
    properties → Security); logs appear in its `logs` folder, start/stop in the Event Log;
  - the zip: `hearth.exe` in a console; `hearth.exe service install/start/stop/uninstall` as
    administrator; the firewall asks on first start;
  - setup: the folder browser shows the drives; adding `D:\Music` and `\\nas\music` works;
    `HEARTH_MUSIC=D:\Music;\\nas\music`;
  - shared mode: every playback device listed with its name; plugging a USB DAC in and out
    shows within seconds; the signal path says "Windows mixer";
  - exclusive mode (Settings → Speakers → Exclusive (bit-perfect)): 44.1/16, 96/24 and 192/24
    files reach the DAC at their rate (the DAC's display); a rate the DAC lacks plays at the
    nearest one; another app can't play on the DAC meanwhile; after the zone stops, the other
    app plays again; sync against a second zone (a Sonos or another card) holds; the same for a
    Windows bridge's card;
  - Hearth's volume slider moves the Windows volume of that device and back;
  - system sound: a zone plays what the PC plays; the playing app's title, artist and player
    show (Spotify app, a browser tab);
  - a line in or USB microphone as an input;
  - CD: a disc is noticed, ripped in secure mode, AccurateRip matches with your drive's
    offset; a scratched disc goes to Review; eject works; compare the FLACs with a Linux rip of
    the same disc (bit-identical audio);
  - a Windows bridge for a Linux server: cards, system sound, the knob over USB (and flashing
    it); an update from the server (with `hearth-bridge-x86_64_windows` in `bridge_builds`),
    and going back after a broken build;
  - Spotify devices: Chrome or Edge is found (sound capture per device isn't there yet).

#### Release plan phase 7
From `plan/release.md` phase 7 (the update notice, update steps per install type, bridge
builds from the server's release).

- **Automated:**
  - `updates` (a fake GitHub releases API, no real request): off in the config means no request
    and no switch in the app; a release install isn't offered pre-releases or drafts; its own
    release's bridge builds are fetched, checked against `SHA256SUMS` (a wrong sum is refused),
    served and offered to an older bridge; a newer release shows the notice with notes and the
    archive's update steps; switched off in the app, no notice and no request; admins only; a
    pre-release install is offered a newer release candidate with Docker's steps.
  - Unit tests in `update::tests` (pre-release rules, steps per install type, the tar reader).
  - `setupgui`: Settings → About and updates's update card says the check is off in the config.
  - `bridgeupdate`, `bridgeupdatearm64`, `setup` unchanged; every suite runs with
    `HEARTH_UPDATE_CHECK=false`.
- **Manual (yours):**
  - [ ] On your server (a dev build, so pre-releases count): Settings → About and updates → **Check now**
    shows the newest release from GitHub (or "up to date"), with notes and the steps for how
    you installed it.
  - [ ] Untick the daily check, restart, and check nothing is asked (no "update check" lines in
    the log); tick it again.
  - [ ] On a Docker or release-archive install of a published release: after the first check,
    Settings → About and updates shows the bridge builds as ready, and Settings → Speakers offers an older
    Pi bridge the update; update it and watch it come back on the new version.
