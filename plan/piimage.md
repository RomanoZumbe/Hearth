# Plan: Hearth Pi image


Status: **all phases (1–7) done** (2026-11-25). Self-contained.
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

   *As built:*
   - **Build:**
     - `tools/pi-image/build.sh`: arm64 build, pi-gen `arm64` branch cloned into
       `target/pi-image/pi-gen`, our `stage-hearth` and `config` copied into its tree, then
       `build-docker.sh` with `PIGEN_DOCKER_OPTS="-v /dev:/dev"`.
     - Without the live `/dev` the export fails ("losetup … (lost)"): a privileged
       container's `/dev` is filled at its start, before the loop device exists.
     - `PRESERVE_CONTAINER=1` / `CONTINUE=1` for quick rebuilds. A full build takes about
       40 min; the image is 0.82 GB compressed, 4 GB unpacked.
   - **Packages:** cage, chromium, wlr-randr, Noto fonts, overlayroot, initramfs-tools, ALSA.
   - **First boot:**
     - The hearth user is in audio/video/render/input.
     - `rpi-resize` and the `resize` in cmdline.txt are off (that space becomes `/data`).
     - The journal is volatile.
     - No user wizard: `DISABLE_FIRST_BOOT_USER_RENAME=1` and a random, unstored
       `FIRST_USER_PASS`. Without that, `userconfig.service` waits on the console forever.
     - The user, Wi-Fi and SSH come from Raspberry Pi Imager (cloud-init).
   - **`hearth-setup`** (Python, at every boot):
     - parses `hearth.txt` and writes `/run/hearth/bridge.conf` (quoted; the key goes in the
       environment) and `/run/hearth/display`;
     - on first boot appends the `hearthdata` partition after the system partition. The card
       size comes from `/sys/block/*/size`: MBR tables have no `lastlba`, which was a bug
       found in the QEMU boot;
     - sets the DAC overlay block in config.txt and `overlayroot=tmpfs:recurse=0` in
       cmdline.txt (only once `/data` exists);
     - keeps `/data/hearth/setup.log`;
     - when something changed, restarts once, after `cloud-final.service`.
   - **The screen:** `hearth-kiosk.service` runs Cage + Chromium on tty1 (PAM session). The
     `hearth-kiosk` script shows a waiting page, opens the page from `kiosk.url` and reopens
     it when the file changes. The profile is in `/run`, and `wlr-randr` applies the rotation.
   - **Tests:**
     - suite `piimage` (11 checks): parsing, argument quoting through the start script,
       config/cmdline edits, MBR and GPT partition planning, dry runs, shell syntax, units;
     - `tools/pi-image/check.py`: 25 checks on the built image (debugfs, mtools);
     - `tools/pi-image/smoke.py`: QEMU raspi3b first boot (console ttyAMA1, no initramfs,
       watchdog driver off: QEMU's watchdog resets at once) gives `/data`, fstab, cmdline and
       config edits, the setup log and one restart.
   - **Not yet tested:** the read-only second boot (needs the initramfs), screen, sound and
     network on real hardware.
4. **Setup from the server** (HEP: BridgeConfig gets `display` and `system` parts; Settings →
   Bridges gets a Display section).
   - Display on/off and which output's zone it shows.
   - Rotation (`wlr-randr`) and brightness (backlight sysfs, official display).
   - Screen off after N minutes idle, waking when playback starts.
   - Reboot and shutdown commands.
   - Name and cards as today.

   *As built:*
   - **HEP:**
     - Hello `features` (bridges): `display`, `brightness` (a backlight in
       `/sys/class/backlight`), `power`.
     - BridgeConfig `display`: `{on, rotate?, brightness?, sleep_minutes}`, only to bridges
       with `display`; older bridges ignore it.
     - 23 Power `{action: reboot|poweroff}`, 24 Activity `{playing}`: whether the zone the
       screen shows plays. The server follows zone and bridge events on a thread
       (`bridge::watch_activity`) and sends it on changes.
   - **Server:** a bridge's saved settings gain `display` (on, shown output, rotate,
     brightness, idle minutes). `PUT /api/bridges/{id}/display` (`null` = default),
     `POST /api/bridges/{id}/power` (202). The kiosk page follows the chosen output, which
     can be any speaker's.
   - **Bridge:** `--display-file FILE` (module `screen`) writes `screen=on|off`, `rotate=`,
     `brightness=` atomically. The bridge decides idle: any key/button/wheel/touch event on
     `/dev/input/event*` (read directly, new devices every 5 s), its zone not playing.
     `--power-cmd CMD` runs `CMD reboot|poweroff`.
   - **Image:**
     - hearth-setup passes `--display-file /run/hearth/screen` (only with a screen) and
       `--power-cmd /opt/hearth/bin/hearth-power`;
     - `hearth-power` runs `sudo -n systemctl reboot|poweroff`, and `/etc/sudoers.d/hearth-power`
       allows exactly those two;
     - a udev rule lets the video group write the backlight;
     - `hearth-kiosk` applies the screen file every second: `wlr-randr --on/--off
       --transform`, `bl_power` and `brightness`. Without a rotate line, hearth.txt's
       rotation applies.
   - **Web:** Settings → Speakers, per bridge: a Screen row (shows Hearth on/off, which zone,
     rotation, off when idle, brightness slider) and Restart / Shut down buttons with a
     confirmation.
   - **Tests:**
     - suite `screen` (27 checks, real bridge, a FIFO as touch screen, a 1 s "minute"):
       settings in the file, idle off, wake on touch and on playback, switched off, another
       zone, power command, refusals, kept offline;
     - `bridgesgui` +13 UI checks; proto roundtrip; unit tests for the screen logic;
     - `piimage` +1 (hearth-kiosk against a fake wlr-randr and backlight);
     - `check.py`: sudoers, udev rule, hearth-power.
   - **Not yet tested on a Pi:** whether Cage keeps running with its only output switched
     off, and the official display's backlight. A touch that wakes the screen also reaches
     the page.

5. **Updates from the server.**
   - The server offers bridge builds from a configured folder (arm64 and x86-64, with version
     and sha256), like it offers the Android APK.
   - Settings → Bridges shows "Update" for bridges that are behind. The bridge downloads over
     HTTP, checks the sha256, and keeps the previous version on `/data` (A/B) to fall back to
     if the new one doesn't start. Then systemd restarts it.

   *As built:*
   - **Builds:** `tools/build_id.sh` gives the git commit, plus a timestamp when there are
     uncommitted changes. `build_arm64.sh` and `build_bridge_portable.sh` stamp it into the
     bridge (`HEARTH_BUILD`; version `0.1.0+<id>`) and write `dist/hearth-bridge.version`.
     `tools/publish_bridge.sh` builds both and copies them into the server's `bridge_builds`
     folder (default `target/bridge-builds`) as `hearth-bridge-<arch>` + `.version`.
     "Behind" means a different version, not an older one: the bridge follows the server.
   - **HEP:** Hello `arch` and feature `update`; 25 Update `{version, http_port, path, sha256,
     size}`; 26 UpdateStatus `{version, state: downloading|restarting|failed, message}`.
   - **Server:** `GET /api/bridge-builds` (the checksum is cached by size and modification
     time), `GET /bridge/{arch}/hearth-bridge` (open, like the APK),
     `POST /api/bridges/{id}/update` (202). The bridge list gains `arch`, `update` (offered
     version and size) and `update_status`.
   - **Bridge** (`--update-dir`, module `update`): plain HTTP GET from the server's web port,
     size and SHA-256 check (own SHA-256 in hearth-core, no new dependency), then in the
     folder: what ran becomes `.prev` (or a stale `.prev` goes when the built-in program
     ran), plus `trying`, `trying.version` and the new `hearth-bridge`. Then it exits. A
     build on trial removes `trying` once connected, or exits after 120 s without a
     connection. It reports a `rolled-back` note to the server as a failed update.
   - **Image:**
     - `hearth-bridge-start` runs the staged build and counts its starts in `trying`; at
       the fourth it puts `.prev` back (or moves the failed build aside for the built-in
       one);
     - `StartLimitIntervalSec=0` on the service, so systemd never stops restarting it;
     - hearth-setup passes `--update-dir /data/hearth/update`.
   - **Web:** Settings → Speakers shows "Update to …" (what runs, what the server offers, the
     size), then the progress, or why it failed.
   - **Tests:**
     - suite `bridgeupdate` (25 checks) plus `bridgeupdatearm64`: the real bridge started by
       the image's start script under a small supervisor (instead of systemd). It covers
       listing, download, update and keep, a build that exits at once and one that never
       connects (both go back after three starts and are reported), and bridges without
       `--update-dir`;
     - `piimage` +1: the start script's A/B and rollback;
     - `bridgesgui` +3; unit tests: SHA-256 vectors, response parsing, checks, staging.
   - **Only the bridge updates;** the server, kiosk script and system files change with a new
     image.

6. **Buttons, knob, IR remote.**
   - Device-tree overlays (`rotary-encoder`, `gpio-key`, `gpio-ir` with `ir-keytable`) turn
     them into Linux input devices.
   - The bridge reads them with evdev (volume up/down, encoder steps, play/pause, next,
     previous) and sends a new HEP Control message. The server applies it to the zone of that
     bridge's output.
   - Pins and the remote's keymap are set in `hearth.txt`.

   *As built:*
   - **HEP:** 27 Control `{action: play_pause|play|pause|stop|next|previous|volume|mute,
     steps}`, bridge to server, with Hello feature `controls`.
   - **Server:**
     - controls act on the bridge's zone: the zone of `shown_output` (what its screen shows,
       else its own first card);
     - a volume step is 2 %, applied to every output of the zone; mute toggles them all;
     - per bridge `controls` on/off (`PUT /api/bridges/{id}/controls`);
     - the list shows `controls: {enabled, last: {action, at}}`.
   - **Bridge:**
     - module `keys` reads `/dev/input/event*` once for everything. The screen's idle
       tracking now uses it too; before, `screen` had its own reader;
     - `--controls` maps media keys, held volume keys and `REL_DIAL` steps to Control, and
       ignores mouse `REL_X`, touch, releases and other keys.
   - **Image:**
     - hearth.txt `encoder` (two pins, optional steps per click 1/2/4), `encoder_button`,
       `buttons` (`pin:action`), `ir`, `ir_protocols`, `ir_keymap`;
     - hearth-setup writes the `rotary-encoder` (`relative_axis=1,linux_axis=7`),
       `gpio-key` and `gpio-ir` overlays into its config.txt block and checks the pins
       (0–27, each once, a warning for the DAC pins 2, 3 and 18–21);
     - `/run/hearth/ir.conf` feeds `hearth-ir.service` (root, `ir-keytable -c -p … -w
       keymap`);
     - `ir-keytable` is installed, and there is an example `hearth-remote.toml` (NEC) on
       the boot partition;
     - the bridge always runs with `--controls`.
   - **Web:** Settings → Speakers shows a "Buttons, knob and remote" row with a switch, the
     zone it controls and the last one used.
   - **Tests:**
     - suite `controls` (18 checks) plus `controlsarm64`: the real bridge with a FIFO as
       input device. Covers the knob, volume keys (also held), play/pause, next, mute,
       grouped volume, non-controls, switching off and on;
     - `piimage` +4: overlays, problems, the keymap template, `hearth-ir` against a fake
       `ir-keytable`;
     - `bridgesgui` +3; unit tests for parsing and the control mapping.
   - **Not yet tested on a Pi:** the overlays with real hardware (rotary-encoder steps per
     click vary by knob), and IR receivers.

7. **Server variant.**
   - `role=server` runs `hearth` with a generated `/data/hearth/hearth.toml`.
   - Music comes from a USB drive (automounted) and/or a NAS share (CIFS/NFS from
     `hearth.txt`).
   - Its own sound cards are outputs directly, and the kiosk shows its local zone.
   - Pi 4/5 recommended.

   *As built:*
   - **hearth-setup**, with `role = server`:
     - writes `/run/hearth/hearth.toml` at every start: listen `0.0.0.0:9330`, name, access
       key, database/bridge builds/app on `/data`, `music_dirs = ["/media/hearth"]`,
       `local_outputs`, `rescan_minutes = 30`. It appends `/data/hearth/extra.toml`;
     - writes `role-server`, and `server.key` (root only) for USB scans;
     - for `share`, writes runtime systemd mount and automount units in `/run/systemd/system`
       (cifs with a credentials file or as guest, or nfs; read-only, `nofail`).
     - The setup tests check that every generated key is a field of `Config`: the server
       ignores unknown keys, so a typo would otherwise go unnoticed.
   - **Next to the server**, the bridge runs with `--server 127.0.0.1 --only-device none
     --no-inputs --no-system-sound`, so the screen, power, buttons and updates all work. The
     server's `shown_output` gives a card-less bridge on its own machine its first local
     output. It re-pushes that bridge's config when the outputs change. The web app hides the
     "same machine" note for such a bridge.
   - **Fix found here:** the bridge didn't send an empty device list (equal to the "nothing
     sent yet" default), so the server never pushed the kiosk page to a card-less bridge. It
     now always sends the first list.
   - **Image:**
     - `hearth-server.service`;
     - udev `71-hearth-usb.rules` → `hearth-usb@<dev>.service` → `hearth-usb` (mounts
       read-only below `/media/hearth/usb-<label>`, asks the server to scan, cleans up on
       removal);
     - cifs-utils and nfs-common;
     - the web app and the themes tracked in git under `/opt/hearth/share` (no personal
       themes from the build machine).
   - **Tests:**
     - suite `serverpi` (11 checks): the real server with the generated config (only paths
       and port moved), the library from a "USB drive", and the real card-less bridge from
       `bridge_args`. Covers access key, own card, kiosk URL, knob, screen idle and wake;
     - `piimage` +5: config keys, shares, bridge arguments, server first boot, `hearth-usb`
       against fake mount tools and a local stand-in for the scan call;
     - `check.py` +4; `smoke.py [hearth.txt]` boots a copy with any hearth.txt (with
       `role = server` it also checks the server started and made its database).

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
