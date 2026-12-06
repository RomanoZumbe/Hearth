# Plan: Hearth on Windows (native server and bridge)

Status: **Done, as built** (2026-11-30), on the `windows` branch; real Windows hardware still to
be checked by you (`plan/finalization.md`, "Hearth on Windows").

**As built:**
- **Phase 1:** `hearth-core/src/platform/` with eleven traits, `linux/` (today's code moved),
  `fake/` (the test variables, as before, plus `HEARTH_FAKE_NOW_PLAYING`). Shared between
  systems: `cpal_audio.rs` (a `Naming` per system), `serial.rs` (the `serialport` crate on
  Linux too; the termios code is gone), `cdtools.rs` (libcdio's programs; the local ripper now
  reads raw PCM like the bridge and writes the WAV itself), `evdev.rs`.
  `tools/check_platform_code.sh` runs in CI. Full `tests/run.sh` green apart from the known
  flaky `reordergui` and `groupsync`.
- **Phase 2:** `platform/windows/` (System, cpal WASAPI shared). Paths: Windows' `\\?\` prefix
  dropped, music folders compared without case, network shares rescanned instead of watched,
  `HEARTH_MUSIC`/`HEARTH_BROWSE_ROOTS` split by the system's separator. The plugin unpacker
  refuses drive letters, `:`, reserved names and trailing dots on every system. CI job on
  `windows-latest` with the Windows suite group (`HEARTH_WINDOWS=1`).
- **Phase 3:** endpoint volume, WASAPI loopback, the exclusive sink. Cards that pull audio
  themselves are a `PullDevice` in `playback.rs` (same callback code as cpal); such a card is
  let go at a stop or seek and opened again by the next write. The choice per card ("Shared /
  Exclusive (bit-perfect)") for this server's cards and a bridge's, applied at once (the zone
  reopens its sinks); a fake exclusive card and the `exclusive` suite test it on both systems.
- **Phase 4:** media sessions (GSMTC), the native CD reader (`DeviceIoControl`, shared
  `cdread.rs` with offset and re-reads, the TOC as `cd-info` text so the server is unchanged),
  USB serial ports on Windows, `fpcalc` found next to Hearth's program.
- **Phase 5:** `hearth service …` / `hearth-bridge service …` (virtual account, data folder ACL,
  restart on failure, Event Log), `--data-dir`, `--log-dir` (daily files, 7 days), the bridge's
  `--supervise` (the Pi start script's update rules in Rust) for the Windows service, the WiX 5
  MSI and the zip (`contrib/windows/`), release and CI jobs.
- **Phase 6:** docs (install, getting started, bridges, speakers, ripping, configuration,
  releases, README, architecture, tests/README).
- **CI on `windows`:** the Windows job is green: release build, all unit tests, the Windows
  suite group (14 suites) and the MSI round trip (installs, the service runs and answers,
  firewall rule, uninstalls, the data stays). `.gitattributes` keeps LF in Windows checkouts.
  Not run yet: `release.yml`'s Windows job (it runs on a tag or the `release-dry-run` branch).

**Decisions made while building:**
- **The installer's choice** between server and bridge is an MSI property
  (`ROLE=bridge BRIDGE_NAME=… BRIDGE_SERVER=…`), not a dialog; double-clicking installs the
  server. The services are set up by the programs themselves (`… service install`), so the
  MSI and the zip share one code path.
- **Firewall rules** are per program (hearth.exe, hearth-bridge.exe; private networks), which
  covers the web port, discovery, SSDP and mDNS without listing ports.
- **Bridge updates on Windows** don't rename the running exe in Program Files (the service
  account can't write there): the service runs the bridge under `--supervise`, which starts
  the newest build from the update folder and goes back after three failed starts.
- **fpcalc isn't bundled** (its Windows builds contain FFmpeg; a licence review would be
  needed). Hearth finds an installed one (PATH, next to hearth.exe, `HEARTH_FPCALC`).
- **Spotify devices on Windows:** Chrome/Edge are found, but each device's sound can't be
  captured on its own yet (that needs per-process loopback); left for later.
- **The CD TOC** uses `IOCTL_CDROM_READ_TOC` (MSF addresses); CD-Text isn't read on Windows
  (MusicBrainz gives the names).
- **No code signing** (your decision: cost, identity); the docs explain SmartScreen.

## Context
Docker Desktop on Windows can't give Hearth what it needs. Speaker discovery (SSDP, mDNS, UDP
broadcast) stays inside its virtual machine, there are no sound cards to pass in, and new files
on Windows drives aren't noticed. Windows users need a native `hearth.exe`.

**Your decisions (2026-11-29):**
- **Server and bridge.** A Windows PC can be the Hearth server, or a bridge offering its sound
  cards and system sound to a server elsewhere. The Pi-only parts stay Linux-only: the kiosk
  screen, GPIO buttons, the IR remote and the backlight.
- **MSI installer plus a portable zip.** The MSI installs Hearth as a Windows service, adds
  firewall rules and a Start menu link. Both are built by the release workflow.
- **Shared and exclusive audio.** WASAPI shared mode first, like any app. Then an exclusive-mode
  output per speaker for bit-perfect playback.
- **A native Windows CD ripper.** It reads through Windows' own CD interface and re-reads until
  reads agree. The existing AccurateRip check and the Review flow are reused unchanged.
- **Little duplicated code.** Everything that depends on the operating system goes behind
  interchangeable interfaces. The rest of Hearth doesn't know which system it runs on.

**What already works on Windows (from reading the code):**
- **Audio:**
  - playback and recording go through `cpal`, which has a WASAPI backend (`hearth-core`:
    `playback.rs`, `input.rs`, `devices.rs`);
  - DSP, EQ, room correction, the limiter, analysis and decoding (symphonia) are plain Rust.
- **Network and server:** discovery (`mdns-sd`, SSDP and UDP sockets) and all network speakers
  (Sonos/UPnP, Cast, MPD, Snapcast, browsers, bridges, HA). The web server, TLS (rustls),
  SQLite (bundled) and WASM plugins (wasmtime).
- **Files:** watching folders (`notify`, which uses `ReadDirectoryChangesW` on Windows).
- **Serial:** the `serialport` crate, already a dependency of the bridge (used by espflash),
  works on Windows.

**What is Linux-specific today:**

| Area | Where | Linux mechanism |
|---|---|---|
| Hardware and system volume | `hearth-core/src/mixer.rs` | ALSA mixer (`alsa` crate), `wpctl`, `pactl` |
| System sound capture | `hearth-core/src/system_sound.rs` | `pw-record` / `parec` |
| What the desktop plays | `hearth-core/src/mpris.rs` | MPRIS through `busctl` |
| Device ids and twins | `hearth-core/src/playback.rs`, `devices.rs` | ALSA names (`hw:`, `/proc/asound`) |
| CD drives | `hearth-core/src/cdrom.rs`, `hearth-bridge/src/cd.rs` | sysfs, `ioctl`, `cd-info`, `cd-paranoia`, `eject` |
| Serial ports | `hearth-bridge/src/serial.rs` | `/sys/class/tty`, termios through `libc` |
| Buttons, knob, IR, screen | `hearth-bridge/src/keys.rs`, `screen.rs` | `/dev/input`, `/sys/class/backlight` |
| Machine identity | `hearth-core/src/client.rs`, `lib.rs`, `src/bridge.rs`, `src/capture.rs`, `src/tls.rs` | `/etc/machine-id`, `/proc/sys/kernel/hostname` |
| Stopping and services | `src/main.rs` | SIGTERM, systemd units, `install.sh` |
| Bridge self-update | `hearth-bridge/src/update.rs` | replace the file, `chmod`, restart through systemd |
| File modes | `src/tls.rs` | private key with mode 0600 |
| File names as bytes | `src/drafts.rs` | `OsStrExt` |
| Folder browser | `src/setup.rs` | one root `/`, hidden `/proc`, `/sys`, `/dev`, `/run` |
| Music list in the environment | `src/config.rs` | `HEARTH_MUSIC` split on `:` |
| Fingerprints | `src/acoustid.rs` | `fpcalc` from the distribution |
| Spotify devices | `src/spotify/devices.rs` | headless Chromium with Widevine |
| Tests | `tests/run.sh`, `tests/fakes/` | bash, Linux fakes |

## Design

### The platform layer
- **One place for operating-system code:** `crates/hearth-core/src/platform/`, shared by the
  server and the bridge (both already depend on `hearth-core`).
  ```
  platform/
    mod.rs        the interfaces (traits and shared types), and `current()`
    linux/        today's code, moved here
    windows/      the new code
    fake/         the test doubles (HEARTH_FAKE_DEVICES and friends), for every OS
  ```
- **Interfaces, one per concern.** Each is a trait with a shared type for its results.
  Everything outside `platform/` uses only the traits.

  | Interface | Does | Linux | Windows | Fake |
  |---|---|---|---|---|
  | `AudioDevices` | list outputs and inputs, stable ids, hotplug, twins | cpal + ALSA names | cpal WASAPI, endpoint ids | JSON file (today's) |
  | `OutputOpener` | open a `Sink` for a device | cpal (ALSA) | cpal shared; own WASAPI exclusive sink | paced, silent |
  | `VolumeControl` | read and set hardware or system volume, notice outside changes | ALSA mixer, `wpctl`, `pactl` | `IAudioEndpointVolume` | JSON file (today's) |
  | `SystemSound` | capture what the machine plays (48 kHz stereo) | `pw-record` / `parec` | WASAPI loopback (cpal) | `HEARTH_CAPTURE_CMD` (today's) |
  | `NowPlaying` | what the desktop's media player plays | MPRIS through `busctl` | Windows media sessions (GSMTC) | JSON file |
  | `CdDrives` | list drives, disc status, TOC, eject, read audio sectors | sysfs, `cd-info`, `cd-paranoia`, `eject` | `DeviceIoControl` (TOC, raw read, eject) | test disc image (today's tools overridden) |
  | `SerialPorts` | list with USB ids, open, speed, DTR/RTS | `serialport` crate | `serialport` crate | virtual ports (today's) |
  | `InputEvents` | buttons, knob, IR, media keys | `/dev/input` | not offered | `HEARTH_INPUT_DIR` (today's) |
  | `Display` | screen on/off, rotation, brightness | display file + backlight | not offered | display file |
  | `System` | host name, machine id, default data and config folders, browse roots, path list separator, private file permissions | `/proc`, `/etc/machine-id`, `/`, mode 0600 | `GetComputerNameExW`, `MachineGuid`, `%ProgramData%\Hearth`, drive letters, ACL to the service account | test folders |
  | `Service` | stop requests, readiness, run as a service, replace own binary and restart | SIGTERM/Ctrl+C, systemd | Service Control Manager (`windows-service`), Ctrl+C | — |

- **How an implementation is picked:**
  - **The operating system** at compile time (`#[cfg(target_os = …)]` in `platform/mod.rs`).
    One `current()` returns the platform's set of implementations.
  - **The fakes** at run time, when the test variables are set, the same way on every system.
    The test setup then works the same on Linux and Windows.
  - A feature a platform doesn't have returns "not available". The bridge reports its features
    to the server as today, so the web app hides what a machine can't do. No Windows checks
    outside `platform/`.
- **Serial on Linux moves to the `serialport` crate too.** The termios code goes away: one
  implementation for both systems, less code than today.
- **Dependencies by target:**
  - `alsa` and `libc` only on Linux;
  - the `windows` crate (WASAPI, endpoint volume, media sessions, `DeviceIoControl`) and
    `windows-service` only on Windows.
- **Rule for the code review:** no `cfg(target_os)` and no OS paths outside `platform/`. A CI
  check greps for them.

### Paths and file names
- **Library paths** are stored as Hearth stores them today (strings). On Windows:
  - drive letters and backslashes;
  - case-insensitive comparison for "same file" (the scanner, moves, the watcher);
  - UNC shares (`\\nas\music`) as music folders.
- **Folders that aren't watched:** on network shares, Windows' change notices are unreliable.
  Such folders get the periodic rescan that NFS folders already get.
- **Plugin zips:** the unpacker refuses Windows-style absolute paths and drive letters
  (`C:\…`, `\\server\…`) as well as `..`, alongside today's Unix checks. A security test covers
  both systems.
- **The setup's folder browser** shows drives (and mapped network drives) instead of `/`.
- **`HEARTH_MUSIC`** uses the system's list separator (`;` on Windows) through
  `std::env::split_paths`. The docs say so.
- **File names as bytes in drafts** become a portable conversion.

### Audio on Windows
- **Shared mode** (cpal WASAPI):
  - every playback device is an output, with its endpoint id as the stable id;
  - plugging in and out is noticed;
  - the signal path shows "Windows mixer: resampled to 48 kHz" when the file's rate differs
    from the device's mix format.
- **Hardware volume:** Hearth's slider moves the device's own volume (`IAudioEndpointVolume`),
  and Windows' volume keys stay in step, as `wpctl` does on Linux.
- **Exclusive mode** (per speaker: Settings → Speakers → *Exclusive (bit-perfect)*):
  - a Hearth `Sink` of its own on WASAPI exclusive, event-driven: the file's rate and bit depth
    go to the DAC unchanged when the device supports them, the next supported format
    otherwise;
  - while it plays, other apps can't use that device. The setting explains this, and Hearth
    releases the device when the zone stops;
  - the signal path shows "bit-perfect (exclusive)".
  - It lives in `platform/windows/` behind `OutputOpener`. The players, sync and the clock
    don't change. Sync uses the device's own clock position, as the ALSA path does.
- **System sound:** WASAPI loopback on the default output (cpal supports it). It needs no extra
  tool, unlike Linux.
- **Inputs:** line ins and microphones through cpal WASAPI capture, as today.
- **ASIO isn't included:** its SDK licence doesn't fit Hearth's licence. Exclusive WASAPI
  covers bit-perfect playback.

### CD ripping on Windows
- **Drives:** listed through the system (drive letters of CD drives), disc status, eject
  (`IOCTL_STORAGE_EJECT_MEDIA`).
- **TOC:** `IOCTL_CDROM_READ_TOC_EX`. The same TOC types as `cdtoc.rs` feed MusicBrainz and
  AccurateRip lookups unchanged.
- **Reading:** `IOCTL_CDROM_RAW_READ` in blocks, with the drive's read offset applied (the
  setting exists). Each block is read twice and accepted when both reads match. Otherwise it's
  re-read up to N times with cache-busting reads between, and the track is marked "review"
  as on Linux if it never settles.
- **Checking:** the ripper's existing AccurateRip CRCs (v1, v2) and its verdicts apply as they
  are. They work on the PCM, not on how it was read.
- **Shape:** `CdDrives::read_track(…) -> PCM stream`. On Linux that stays `cd-paranoia`, on
  Windows it's the native reader. `ripper.rs` and the bridge's `cd.rs` call only the interface.

### Other features on Windows
- **What plays on the desktop:** Windows' media session API (GSMTC) gives title, artist and
  album of the app that plays. It's used while system sound is captured, as MPRIS is on Linux.
- **AcoustID:** `fpcalc.exe` isn't bundled. Its Windows builds link FFmpeg, and redistributing
  them needs a licence review. Hearth finds it when it's installed (PATH, or a set path in
  Settings), and the docs say where to get it. Phase 4 checks whether bundling is possible.
- **Spotify devices:** Chrome and Edge on Windows have Widevine built in. The device module
  finds an installed Chrome or Edge (registry, standard paths) instead of Chromium. Devices may
  then work better on Windows than in Docker.
- **The knob:** serial and flashing work through `serialport`/espflash on Windows. A Windows
  bridge can carry the knob; the knob plugin doesn't change.
- **Home Assistant, plugins, MCP, the web app:** no changes.

### Running Hearth on Windows
- **`hearth.exe`** runs in a console window as today. `hearth service install | uninstall |
  start | stop` sets it up as a Windows service. The service runs as `NT SERVICE\Hearth`, a
  virtual account with no password.
- **Folders:**
  - data in `%ProgramData%\Hearth` (the database, covers, plugins, certificates), readable only
    by the service account and administrators;
  - logs in `%ProgramData%\Hearth\logs`, rotated;
  - start and stop also go to the Event Log.
- **The bridge** is the same: `hearth-bridge.exe service install --name "Office"`.
- **The MSI** (WiX, built in the release workflow):
  - installs to `Program Files\Hearth`;
  - installs and starts the service;
  - adds firewall rules for the web port, discovery (UDP 9332), SSDP and mDNS (private
    networks only);
  - a Start menu link "Open Hearth" opens the browser at the server;
  - a choice between server and bridge, plus the bridge's name;
  - updates in place; uninstalling keeps the data unless asked otherwise.
- **The zip** carries the same files for people who don't want an installer. The firewall then
  asks on first start.
- **Updates:**
  - the server: a newer MSI over the old one;
  - bridges: updated from the server as on Linux. On Windows the running exe is renamed, the new
    one put in place, and the service restarted. The old one stays for falling back, as on the
    Pi.
- **Code signing:** unsigned builds trigger SmartScreen warnings. A signing certificate is your
  decision (cost, identity). Until then the docs explain the warning, and the release lists
  checksums.
- **Machines:** Windows 10 (1809+) and 11, x86-64. Windows on ARM later, if asked.

### Tests
- **The fakes become a platform implementation,** so the API and UI suites can run on Windows
  with the same fake devices.
- **CI on `windows-latest`:**
  - build, clippy, `cargo test --workspace`;
  - a Windows suite group: the server on fake devices, a selection of API suites (library,
    playback with virtual outputs, zones, plugins, setup, paths), the plugin-zip security test.
    `tests/run.sh` runs under Git Bash, which GitHub's Windows runners have, with Python fakes
    instead of shell ones where needed;
  - the MSI installs, the service starts and answers, and the MSI uninstalls, on the runner.
- **On Linux,** after phase 1 the full `tests/run.sh` must pass unchanged. The refactor changes
  nothing visible.
- **Real Windows sound cards, exclusive mode and CD drives** can't be tested in CI. They're
  checked by you on a real PC, silently first (volume 0, the silent-audio rule), then by ear
  when you choose.

## Phases (each committed when you say so)

0. **Housekeeping.** Save this plan as `plan/windows.md`. Add its checks to
   `plan/finalization.md`.

1. **The platform layer, on Linux only.**
   - `hearth-core/src/platform/` with the interfaces. Today's Linux code moves into `linux/`,
     today's test doubles into `fake/`.
   - Every caller (server, bridge, `ripper.rs`, `inputs.rs`, `bridge.rs`, `main.rs`, …) uses
     the interfaces.
   - Serial on Linux moves to the `serialport` crate.
   - The CI check: no OS-specific code outside `platform/`.
   - **No behaviour changes.**
   - **Tests:** the full `tests/run.sh` and CI green, unchanged. Unit tests per interface for
     the fakes.

2. **Building and running on Windows (server first).**
   - The target-specific dependencies.
   - `platform/windows/` with:
     - `System` (names, folders, browse roots, permissions);
     - `Service` (Ctrl+C);
     - `AudioDevices` and shared-mode `OutputOpener` on cpal WASAPI;
     - everything else "not available".
   - Paths: drive letters, UNC, case-insensitive matching, the unpacker's Windows checks, the
     folder browser's drives, `HEARTH_MUSIC` with `;`.
   - **Result:** a Windows server with network speakers, browsers and the PC's sound cards in
     shared mode.
   - **Tests:** the Windows CI job (build, unit tests, the Windows suite group), the unpacker
     security test on both systems.

3. **Windows audio in full.**
   - `VolumeControl` through the endpoint volume.
   - `SystemSound` through WASAPI loopback.
   - Inputs.
   - The exclusive-mode sink, its setting, and the signal path entries.
   - The bridge on Windows: sound cards, system sound, inputs.
   - **Tests:**
     - the fakes in CI;
     - a manual checklist for real devices, silent first: format negotiation, sync against a
       second zone, releasing the device on stop, hotplug.

4. **Windows extras.**
   - `NowPlaying` through media sessions.
   - `CdDrives` with the native reader.
   - Serial and flashing for the knob through a Windows bridge.
   - AcoustID with an installed `fpcalc.exe` (and the bundling decision).
   - Spotify devices with Chrome or Edge.
   - **Tests:**
     - unit tests for the reader's re-read and offset logic, on recorded sector data;
     - the ripper's existing AccurateRip tests;
     - manual: one real CD on a real drive, compared with a Linux rip of the same disc
       (AccurateRip verdicts and bit-identical files).

5. **Packaging and services.**
   - `hearth service …` and `hearth-bridge service …`.
   - Logs and the Event Log.
   - The bridge self-update on Windows.
   - The MSI (server or bridge, firewall rules, Start menu link) and the zip.
   - `release.yml` builds `hearth-<version>-windows-x86_64.msi` and `.zip`, with checksums.
   - **Tests:** install, start, answer and uninstall in CI; a bridge self-update from a test
     server.

6. **Documentation.**
   - `docs/install.md` gets a Windows section (MSI, zip, service, firewall, SmartScreen).
   - Getting started, bridges, speakers (exclusive mode), recording and ripping (the Windows
     reader), configuration (`;` in `HEARTH_MUSIC`, `%ProgramData%`), releases, and the README.
   - `docs/architecture.md` describes the platform layer for contributors.
   - Docs-after-plans.

## Critical files
- **New:**
  - `crates/hearth-core/src/platform/` (`mod.rs`, `linux/`, `windows/`, `fake/`);
  - `contrib/windows/` (WiX sources, the firewall rules, the Start menu link);
  - `tools/check_platform_code.sh`;
  - `tests/fakes/*.py` replacing the shell fakes that Windows can't run.
- **Changed:**
  - `crates/hearth-core/src/{mixer,system_sound,mpris,cdrom,playback,devices,input,client,lib}.rs`
    (moved behind the interfaces);
  - `crates/hearth-bridge/src/{serial,cd,keys,screen,update,lib}.rs`;
  - `src/{main,config,setup,tls,drafts,bridge,capture,acoustid,ripper,inputs}.rs`,
    `src/spotify/devices.rs`, `src/library/scan.rs`, `src/watch.rs`, `src/plugins.rs`
    (unpacker);
  - the `Cargo.toml`s (dependencies per target);
  - `.github/workflows/ci.yml` and `release.yml`;
  - `tests/run.sh`;
  - docs.

## Verification
- **Linux:** the full `tests/run.sh` and CI stay green after every phase. Phase 1 changes no
  behaviour.
- **Windows CI:** build, unit tests, the Windows suite group, and the MSI install round trip on
  every push.
- **Silent only:** tests use fake devices. Real Windows devices start at volume 0.
- **The real check is yours,** on a Windows PC:
  - install the MSI;
  - set up the server and play to a Sonos and to the PC's DAC (shared, then exclusive);
  - capture system sound;
  - rip one CD;
  - run a Windows bridge for a Linux server.
