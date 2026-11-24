# Plan: Hearth Pi image


Status: **phases 1–2 done** (2026-11-24); phases 3–7 open. Self-contained.
## Context
You want a flashable image for Raspberry Pi 3 and newer. It holds the OS, the Hearth bridge
and everything else needed, so a Pi becomes a Hearth speaker by flashing a card. A bridge
with a screen shows Hearth's UI: Now Playing, expanded, with its own zone selected.

**Your decisions (2026-11-24):**
- **Base:** Raspberry Pi OS Lite, built with pi-gen.
- **Display:** a Cage kiosk running Chromium.
- **Extras, all four:**
  - setup from the server;
  - updates from the server;
  - robust against power cuts;
  - buttons, rotary knob and IR remote.
- **Server variant:** a server variant of the same image as well.

**Already in place:**
- **Discovery:** the bridge finds the server by itself (UDP 9332; discovery v2 also gives the
  web port) and keeps its state in `state.json`.
- **Configuration:** the server already configures it (HEP 17 BridgeConfig, 21 Volume).
- **Kiosk view:** the web app has the Now Playing view with an expanded full-window mode
  (`npSetExpanded`, `F`) and remembers the selected zone (`hearth.zone`).
- **Builds:** `tools/build_bridge_portable.sh` builds x86-64 only. Docker and
  qemu-aarch64 (binfmt) are available here.

## Phases (each committed when you say so)

0. **Housekeeping.** Commit group sync phase 7, which is still uncommitted. Save this plan as
   `plan/piimage.md`.

1. **arm64 builds.**
   - `tools/build_arm64.sh` cross-compiles `hearth` and `hearth-bridge` for
     `aarch64-unknown-linux-gnu` in a Debian container (same release as the image). The
     container has Rust, `gcc-aarch64-linux-gnu` and `libasound2-dev:arm64`. Output goes to
     `target/arm64/dist/`.
   - The binaries are linked against the image's glibc, so they run on any Pi 3/4/5
     (all 64-bit).
   - **Test:** the arm64 bridge runs under qemu-user against a test server with silent
     virtual devices (`HEARTH_FAKE_DEVICES`), as a variant of the `bridgeprog` suite.

   *As built:*
   - **Build:** `tools/arm64/Dockerfile` (Debian trixie, rustup 1.98.1 with the aarch64
     target, `gcc-aarch64-linux-gnu`, `libasound2-dev:arm64`, cross env for ring and SQLite).
     `tools/build_arm64.sh` runs as your user with your cargo registry mounted and writes
     `target/arm64/dist/{hearth,hearth-bridge}`; the first build took 1 min 49 s.
   - **Running them here:** the build also copies the Pi's libraries into
     `target/arm64/sysroot` and writes launchers `target/arm64/qemu/*`
     (`qemu-aarch64 -L sysroot`). This machine has no binfmt entry for ARM.
   - **Tests:**
     - `bridgearm64`: `bridgeprog` with `HEARTH_BRIDGE_BIN`, 28 checks.
     - `serverarm64`: `query` against the ARM server, 36 checks.
     - Both join the full run when the launchers and qemu exist.
   - **Docker:** your user is in the `docker` group since 2026-11-24. Sessions started earlier
     need `sg docker -c …`.
2. **Kiosk mode in the web app.**
   - **URL:** `/#/now?kiosk=1&output=<output id>`.
     - It selects the zone that contains that output and keeps following it when the output
       is grouped or ungrouped.
     - It opens Now Playing expanded and hides navigation until the screen is touched.
     - It uses lighter effects when `navigator.deviceMemory` ≤ 1 (Pi 3).
   - **Access key:** when the server has one, it gives the bridge a kiosk token over its
     control connection (new HEP message). The kiosk exchanges it for a session cookie, so the
     key never appears in a URL.
   - **The bridge** writes the kiosk URL (server address, web port, its card's output id,
     token) to `/run/hearth/kiosk.url`, which the kiosk service waits for.
   - **Tests:** a jsdom UI suite for kiosk mode; a fake bridge for the token message.

   *As built:*
   - **Protocol:** Hello gets `kiosk: bool`, which older servers ignore. HEP 22 `Kiosk`
     `{http_port, path}` (srv→br) is sent only to such bridges, so older bridges never see it.
   - **Server** (`src/bridge.rs`):
     - `kiosk_for` builds `/?kiosk=1&output=<first enabled card>&token=…#/now`, sent with every
       config push when it changed (`kiosk_sent`).
     - The web port comes from `bridge::set_web` (main).
   - **Tokens:**
     - One kiosk token per bridge (kv `kiosk_tokens`, 128-bit random), dropped when the
       bridge is forgotten.
     - `auth::authorized` and `login` accept it like the key; the cookie then holds the token.
   - **Bridge:** `--kiosk-url-file FILE` writes `http://<server>:<port><path>` atomically
     (tmp + rename) when it changes. The token is left out of the log.
   - **Web:**
     - `KIOSK` from `location.search`: `output`, `token`, `idle` (60 s); light effects when
       `deviceMemory` ≤ 1.
     - `kioskFollow` in `scheduleZoneRender` selects the zone holding the output.
     - `kioskStart` opens `#/now` expanded and goes back after the idle time.
     - `kioskLogin` logs in with the token and removes it from the address. No pointer, no
       "Log out".
   - **Tests:**
     - `kiosk` (13 checks): the real bridge, server with a key, token login, the card switch,
       a bridge without a screen getting no kiosk message.
     - `kioskgui` (9 checks): following the zone through group and ungroup, expanded view,
       going back after idle.
     - Not covered: the page's own token login (the API test covers the request).
3. **The image** (pi-gen in Docker; `tools/pi-image/`, custom stage `stage-hearth`).
   - **Contents:**
     - Pi OS Lite arm64 (Pi 3/4/5);
     - ALSA, DAC overlays, `cage`, `chromium`, fonts;
     - the Hearth binaries;
     - system units: `hearth-bridge`, `hearth-kiosk` (Cage + Chromium on tty1), and later
       `hearth` for the server role;
     - a `hearth` system user.
   - **First boot:** `hearth.txt` on the boot partition, editable on any PC before first
     boot. It holds:
     - role (bridge or server);
     - name, server address (optional, else discovery) and key;
     - display on/off, DAC overlay;
     - GPIO and IR settings.
     Wi-Fi, hostname and SSH come from Raspberry Pi Imager's normal customisation.
   - **Robust against power cuts:**
     - The root file system is read-only (overlayfs).
     - A writable `/data` partition (ext4) holds `state.json`, the generated config, updates
       and the server's database.
     - The journal lives in RAM.
   - **Output:** `hearth-pi-<version>-arm64.img.xz`.
   - **Building it runs pi-gen's privileged Docker container.** I'll ask before running that.

4. **Setup from the server** (HEP: BridgeConfig gets `display` and `system` parts; Settings →
   Bridges gets a Display section).
   - Display on/off and which output's zone it shows.
   - Rotation (`wlr-randr`) and brightness (backlight sysfs, official display).
   - Screen off after N minutes idle, waking when playback starts.
   - Reboot and shutdown commands.
   - Name and cards as today.

5. **Updates from the server.**
   - The server offers bridge builds from a configured folder (arm64 and x86-64, with version
     and sha256), like it offers the Android APK.
   - Settings → Bridges shows "Update" for bridges that are behind. The bridge downloads over
     HTTP, checks the sha256, and keeps the previous version on `/data` (A/B) to fall back to
     if the new one doesn't start. Then systemd restarts it.

6. **Buttons, knob, IR remote.**
   - Device-tree overlays (`rotary-encoder`, `gpio-key`, `gpio-ir` with `ir-keytable`) turn
     them into Linux input devices.
   - The bridge reads them with evdev (volume up/down, encoder steps, play/pause, next,
     previous) and sends a new HEP Control message. The server applies it to the zone of that
     bridge's output.
   - Pins and the remote's keymap are set in `hearth.txt`.

7. **Server variant.**
   - `role=server` runs `hearth` with a generated `/data/hearth/hearth.toml`.
   - Music comes from a USB drive (automounted) and/or a NAS share (CIFS/NFS from
     `hearth.txt`).
   - Its own sound cards are outputs directly, and the kiosk shows its local zone.
   - Pi 4/5 recommended.

## Critical files
- **New:** `tools/build_arm64.sh`, `tools/pi-image/` (pi-gen config, `stage-hearth`, units,
  first-boot script), `tests/ui/kiosk.mjs`.
- **Bridge:** `crates/hearth-bridge/src/lib.rs` (kiosk URL, display and system commands,
  evdev input, self-update).
- **Shared:** `crates/hearth-core/src/proto.rs` (new HEP messages: KioskToken, Control,
  Update; display/system parts in BridgeConfig).
- **Server:** `src/bridge.rs`, `src/api.rs` (kiosk token login, bridge update files);
  `web/app.js` (kiosk mode, Settings → Bridges display/update).
- Reuse `contrib/systemd/*.service.in` as a base for the image's units.

## Verification
- **Unit and suite tests** for the new HEP messages, kiosk mode (jsdom) and updates (fake
  bridge).
- **The arm64 bridge** under qemu-user against a test server, silent virtual devices only.
- **The image:** checked offline (mount the image read-only, check units, config, binaries,
  partition layout). A smoke boot in `qemu-system-aarch64` where practical.
- **The real test** is yours: flash a Pi. I never touch your devices.
- **Full `tests/run.sh`** passes after each phase; the server is restarted after builds.
