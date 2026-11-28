# Plan: CrowPanel rotary knob plugin

Status: **planned** (2026-11-28). Phase 1 identification and backup done; test firmware not yet written.

## Context
You bought an **Elecrow CrowPanel 1.46" ESP32 rotary display** (SKU DHR55146D) and want to
connect it by USB to a Pi running a Hearth bridge. It should:
- show the **current volume** as a ring, with the value in the middle;
- show a **VU meter**;
- let you **navigate the UI**.

All of this is to be implemented as a **plugin**.

**Your decisions (2026-11-28):**
- **Navigation: both.**
  - **Menus on the knob's own round screen:** zone, play/pause/skip, favourites, playlists,
    radio, inputs.
  - **A mode that drives the Pi's kiosk screen:** the web UI, when the Pi has one.
- **Connection: USB to the Pi bridge.** USB carries power and data, and the bridge passes the
  serial link through to the plugin. No Wi-Fi setup on the knob.

**The hardware** (from Elecrow's product page and wiki; to be confirmed on the device):

| Part | Details |
|---|---|
| Chip | ESP32-S3R8, 16 MB flash, 8 MB PSRAM, Wi-Fi, BLE 5 |
| Screen | 1.46" round IPS, 360×360, JD9855 controller over SPI (SCLK 10, MOSI 11, CS 9, DC 3, RST 14), backlight GPIO46 |
| Touch | CST816T on I²C (SDA 6, SCL 7, INT 5, RST 13) |
| Knob | encoder A GPIO45, B GPIO42, push GPIO41 |
| Lights | RGB LED GPIO48, power LED GPIO40 |
| Ports | 4-pin "USB" (5 V + data; native USB or USB-UART bridge: phase 1), UART and I²C on 4-pin connectors |
| Software | Elecrow's Arduino/LovyanGFX/LVGL examples (GitHub: Elecrow-RD/CrowPanel-1.46inch-HMI-ESP32-Rotary-Display), ESPHome |

**Already in place / depends on:**
- **Plugin system:**
  - **Phases 1–2 (built):** frontend extension points, packages, Settings → Plugins.
  - **This plan needs phases 4–5:** the WASM backend with events, zone control and hooks. The
    knob's backend part is a WASM plugin.
- **Bridges** (`crates/hearth-bridge`):
  - already handle buttons, encoders and IR through evdev (Pi image plan, phase 6), with
    `Control` messages to the server;
  - already send their state over HEP.
  - What's new here is passing a USB serial device through.
- **Live levels:** the server's live analysis (`src/analyzer.rs`) sends per-channel RMS and peak
  in dBFS about 30 times a second. The web VU meter uses them, and so will the knob.
- **Zone volume and limits:** `src/zone/*` with zone limits (multi-user phase 7). Knob turns
  go through the normal volume path, so limits and quiet hours apply.

## Bring-up results (2026-11-28)
- **USB:** native ESP32-S3 USB-Serial/JTAG (Espressif `303a:1001`), so the knob shows up as
  `/dev/ttyACM0`. There is no bridge chip. Flashing and the serial link use the same port, and
  esptool resets the chip by itself (no BOOT button needed).
- **Chip:** ESP32-S3 (QFN56) revision v0.2, embedded 8 MB PSRAM (3.3 V), 40 MHz crystal,
  MAC 44:bd:8d:71:d0:78.
- **Flash:** 16 MB quad, manufacturer 0xba (Zbit), device 0x4018.
- **Factory firmware:**
  - an Arduino build (arduino-lib-builder, ESP-IDF v4.4.6);
  - partitions: nvs 20 KB @0x9000, otadata 8 KB @0xe000, app0 10 MB @0x10000, spiffs
    896 KB @0xa10000, coredump 64 KB @0xaf0000.
- **Backup:** the full 16 MB image is at `hardware/knob/factory-flash-16MB.bin` (gitignored),
  SHA-256 `8be671e99a0756dc9f91c09883f6df289c3104c941c5997f2f32650abb6318c2`. To restore:
  `esptool.py --port /dev/ttyACM0 write_flash 0 factory-flash-16MB.bin`.
- **Elecrow's example repository has no licence**, so none of its code is copied. The display
  init (JD9855) and drivers are written from the controller's datasheet and the published pin
  table, or taken from permissively licensed drivers (Espressif's `esp_lcd` components, LVGL
  MIT).

## Design

### The pieces
```
knob (ESP32-S3, our firmware) ──USB serial──> Pi: hearth-bridge ──HEP tunnel──> server
                                                                       │
                                     knob plugin (WASM backend) <──────┘
                                       ├─ zone state, volume, levels, now playing → knob
                                       ├─ knob turns/presses/touch → zone commands, menus
                                       └─ kiosk mode → the Pi's web UI (frontend part)
```

### Firmware (shipped inside the plugin)
- **Toolchain:** ESP-IDF with LVGL, built in Docker (`espressif/idf` at a pinned version).
  Nothing is installed on the host. The JD9855 init sequence and the pin set come from
  Elecrow's examples; their licence gets checked in phase 1, and if it's unclear we write the
  init ourselves from the datasheet.
- **Screens** (360×360 round):
  - **Volume:** a ring that fills with the volume, the number large in the middle, and the
    zone name below. Mute shows the ring dimmed.
  - **VU:** two arcs (L/R) with peak hold, at about 30 fps from the server's levels. Styles
    follow the web VU meter where it makes sense on a round screen.
  - **Now playing:** title, artist, a small cover (JPEG decoded on the device, sent scaled to
    the screen), and the position on the rim.
  - **Menus:** a round list (turn to scroll, press to open, touch the centre or long-press to
    go back). Entries: Zone, Play/Pause, Next/Previous, Favourites, Playlists, Radio, Inputs,
    Kiosk mode, Settings (brightness, which screen is shown at rest).
- **Behaviour:**
  - Turning the knob at rest changes the volume and shows the volume screen. After a few
    seconds it returns to the resting screen (VU or now playing, as set).
  - The RGB LED can follow the theme accent or the VU level, or be off.
  - The screen dims and goes off after idle, and wakes when touched, turned or when playback
    starts.
- **Protocol:**
  - Versioned, framed messages over the serial link: length-prefixed CBOR or JSON lines, with
    a `hello` that carries the firmware version and the device id.
  - **Host → knob:** state (zone, volume, mute, playing, now playing), levels, a menu page,
    a cover image, settings.
  - **Knob → host:** turn (steps, speed), press, long press, double press, touch, menu
    choice.
  - The knob never decides on its own what happens: it only displays and reports, so all logic
    lives in the plugin and can change without reflashing.
- **Without Hearth:** if the link is silent, the knob shows "waiting for Hearth" plus its
  firmware version.

### Bridge: USB serial passthrough (a small core feature)
- **Discovery:** the bridge recognises the knob by its USB ids and a `hello` handshake, and
  announces it to the server as a device of a plugin (new HEP messages: device announce,
  data both ways, close).
- **Permission:** passthrough only to plugins with a new `devices.serial` permission, for
  devices matching the plugin's declared USB ids. Generic serial access is not allowed.
- **Flashing through the bridge:**
  - the plugin offers a firmware update;
  - the bridge flashes with **espflash** (a Rust crate, MIT/Apache; no Python on the Pi);
  - progress shows in Settings;
  - it's only allowed for the declared device.
- **Pi image:** a udev rule (stable `/dev/hearth-knob*` names, group access for the `hearth`
  user).

### The knob plugin
- **Backend (WASM):**
  - It keeps the knob in sync with its zone through events, zone state, the live levels feed
    and covers.
  - Knob turns become volume steps. Fast turns take bigger steps, with a cap per turn. The
    zone's limits apply because the change goes through `zone_command`.
  - It builds the menu pages (zones, favourites, playlists, radio, inputs) from the library
    API and runs the choices.
- **Settings page (generated form plus a small tab):**
  - which zone the knob controls (default: the zone of its bridge's speaker);
  - volume step, the resting screen, brightness and idle time, the LED mode;
  - firmware version and Update.
- **Kiosk mode (frontend part):**
  - It's for when the knob's bridge also runs the kiosk.
  - The plugin's frontend module adds **knob navigation** to the web UI: turn moves a visible
    focus through the current view's items, press opens, long press goes back, double press
    leaves kiosk mode.
  - Events come over the plugin's backend route.
  - On the knob, kiosk mode shows a small "driving the screen" face with the volume still on
    the rim.
- **Permissions:** `devices.serial`, `zones.read`, `zones.control`, `audio.spectrum`,
  `library.read`, `events`.

## Phases (each committed when you say so)

0. **Housekeeping.** Save this plan as `plan/knob.md`.

1. **Bring-up (you connect the knob to this PC).**
   - **Identify:** the USB type (native USB-CDC or a bridge chip), and chip and flash info
     with esptool (`uvx`, read-only).
   - **Back up** the full factory firmware (16 MB) to `projects/hearth/hardware/knob/` (kept
     out of git if it's large).
   - **Elecrow examples:** check their licence.
   - **Test firmware:** an ESP-IDF + LVGL build in Docker, showing display, touch, encoder,
     push and LED.
   - **Flashing only after you say so.** The factory image can be restored from the backup.
   - **Result:** the hardware table above confirmed or corrected in this plan.

2. **Firmware: protocol and screens.**
   - The protocol, the volume, VU, now playing and menu screens, idle behaviour, the LED.
   - A host-side test tool (`tools/knob/knobctl.py`) that talks to the knob directly over
     serial, to try it without Hearth.
   - **Tests:**
     - a protocol unit test (framing, versions) in the firmware's host-buildable part and in
       Python;
     - an on-device check that you do by eye, with my screenshots off the device where
       possible.

3. **Bridge passthrough and flashing.**
   - HEP device messages, USB id matching, the `devices.serial` permission, espflash
     flashing with progress, the udev rule in the Pi image.
   - **Tests:** a fake serial device (pty) on a test bridge; flashing tested against a fake
     flasher. Never your Pi during tests.

4. **The knob plugin (after plugin phases 4–5).**
   - **Backend:** sync, turns to volume, menus.
   - Settings page, firmware update offer.
   - **Tests:**
     - a fake knob on a fake bridge;
     - turns change the fake zone's volume within limits;
     - menus play things on silent fake devices;
     - levels and covers arrive.
     - No real speakers, no volume changes on real devices.

5. **Kiosk navigation mode.**
   - Focus navigation in the web UI driven by knob events; enter and leave; the face on the
     knob.
   - **Tests:** a jsdom UI suite (focus moves through albums, opens, goes back) and layout
     shots of the focus ring.

6. **Documentation.**
   - `docs/knob.md`: what it does, connecting it, settings, flashing, restoring the factory
     firmware.
   - The Pi image docs and README updated (docs-after-plans).

## Critical files
- **New:**
  - `plugins/knob/` (`plugin.toml`, WASM backend source and build, `web/` for settings and
    kiosk navigation, `firmware/` ESP-IDF project and built image);
  - `tools/knob/` (Docker build, knobctl);
  - `hardware/knob/` (notes, factory backup reference);
  - `tests/api/knob.py`, `tests/ui/knobnav.mjs`, `tests/fakes/fake_knob.py`.
- **Changed:**
  - `crates/hearth-core/src/proto.rs` (device passthrough messages);
  - `crates/hearth-bridge` (USB serial discovery, passthrough, espflash);
  - `src/bridge.rs`, `src/plugins.rs` (`devices.serial`);
  - `tools/pi-image` (udev rule).

## Verification
- **Tests:** suites with fakes, as listed, plus the full `tests/run.sh` per phase.
- **On the device, by you:** flashing only after you say so, and the factory backup is kept.
- **The real check is yours:** the knob on your Pi bridge with your speakers. Volume changes
  happen only when you turn it; tests never change the real speakers' volume.
- **After the last phase:** update the docs and README (docs-after-plans).
