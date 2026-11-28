# Plan: CrowPanel rotary knob plugin

Status: **all phases done** (2026-11-28; phase 4 as a real WASM plugin, phase 5 kiosk
navigation, phase 6 docs).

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
- **Elecrow's example repository** has no licence file. You said on 2026-11-28 that the
  example code is free for everybody to use, so we take what is useful (display init, pin
  setup), with a note of where it came from in the source.

## Test firmware (phase 1, built 2026-11-28, not yet flashed)
- **Where:** `plugins/knob/firmware/`, an ESP-IDF project.
- **Toolchain:** `espressif/idf:v5.3.2` in Docker, LVGL 9.2.2 and espressif/led_strip 2.5.5
  pinned through the component manager. Nothing is installed on the host.
- **Taken from Elecrow's examples:**
  - the panel init sequence (their bundled LovyanGFX `Panel_ST77961`, FreeBSD licence);
  - the pins;
  - the power rails: GPIO1/GPIO2 high before the panel, GPIO17 high for the LEDs, the power
    LED on GPIO40 active low;
  - the CST816T registers (0x15; 0xFA IRQ control, 0xFE no auto-sleep, a 6-byte read from
    0x01);
  - the knob wiring (A 45, B 42, push 41 active low).
  - Elecrow's LovyanGFX config names the panel ST77961; the product page says JD9855. Both are
    the same family, and the init sequence is what counts.
  - The **LED ring is 8 WS2812 LEDs** on GPIO48, not a single RGB LED.
- **Our own drivers:**
  - the display is driven through `esp_lcd` SPI panel IO (CS 9, DC 3, mode 0) at **40 MHz**.
    Elecrow uses 80 MHz, but these pins go through the GPIO matrix; raise it after testing.
  - LVGL partial buffers in internal DMA RAM, RGB565 byte-swapped for the panel;
  - the knob on the pulse counter (full quadrature, glitch filter);
  - touch polled every 20 ms;
  - the LED ring via RMT.
- **Partition table:** a new standard 16 MB layout with **two OTA slots** (4 MB each) for
  later updates through the bridge, plus 8 MB of storage. It is not the factory layout; the
  factory image is restored from the backup.
- **What it shows:**
  - "Hearth knob test" and the firmware version;
  - an orange ring with a large number that follow the knob (0–100, starting at 50);
  - counters for presses, long presses (≥ 600 ms) and double presses (< 300 ms apart);
  - a blue dot and coordinates where the screen is touched;
  - the LED ring following the value (blue → red, dim).
- **JSON events on the USB console:** every input is printed as one JSON line on
  `/dev/ttyACM0`: `hello`, `turn` (steps, raw counts, value), `press_down`, `release` (ms),
  `press`, `long_press`, `double_press`, `touch` (down, x, y).
- **To check on the device:**
  - the colours: red shown as blue means the RGB/BGR bit in 0x36 must flip;
  - the counts per knob detent (assumed 4);
  - the touch orientation;
  - whether 80 MHz SPI is stable.
- **Build:** `sg docker -c tools/knob/build.sh` produces `build/hearth-knob.bin` (629 KB) and
  `build/hearth-knob-merged.bin` (757 KB, flash at 0x0).
- **Flash (only after you agree):**
  `uvx --from 'esptool==4.8.1' esptool.py --chip esp32s3 --port /dev/ttyACM0 --baud 921600 write_flash 0x0 plugins/knob/firmware/build/hearth-knob-merged.bin`
- **Restore the factory firmware:**
  `esptool.py --chip esp32s3 --port /dev/ttyACM0 write_flash 0x0 hardware/knob/factory-flash-16MB.bin`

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
  Elecrow's examples (free to use, per you), credited in the source.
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

### Bridge: generic USB serial passthrough (a small core feature, no knob code)
Decided 2026-11-28: **the bridge knows nothing about the knob.** Everything knob-specific
lives in the plugin on the server.

- **Declared by the plugin:**
  - The manifest lists the USB ids it wants (`[devices] serial = ["303a:1001"]`).
  - Once an admin approves the `devices.serial` permission, the server tells its bridges which
    ids to offer and for which plugin.
- **The bridge offers matching ports as plain serial devices:**
  - device appeared or gone (USB id, serial number, port);
  - open and close;
  - set the speed;
  - set DTR/RTS;
  - bytes both ways.

  These are new HEP messages. The bridge doesn't interpret the data: no handshake, no protocol
  and no screens.
- **The plugin does the rest:** the `hello` handshake, the protocol, menus and screens.
- **Flashing: a generic ESP32 flasher in the bridge** (option 1). The bridge flashes an image
  the server sends it, for a device a plugin declared, with **espflash** (Rust crate,
  MIT/Apache; no Python on the Pi). Progress is reported to the server and shown in Settings.
  It works for any ESP32-based device and isn't specific to the knob.
- **No offline fallback:** with no knob code on the bridge, a knob whose bridge can't reach
  the server shows "Waiting for Hearth" and does nothing else.
- **Pi image:** a generic udev rule giving the `hearth` user access to USB serial devices
  (ttyACM/ttyUSB), plus stable names by USB id.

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
   - **Done, as built (2026-11-28):** the test firmware (0.1.0-test) was flashed with your OK.
     You confirmed the display colours, knob direction and steps, button, touch orientation and
     LED ring.

2. **Firmware: protocol and screens.**
   - The protocol, the volume, VU, now playing and menu screens, idle behaviour, the LED.
   - A host-side test tool (`tools/knob/knobctl.py`) that talks to the knob directly over
     serial, to try it without Hearth.
   - **Tests:**
     - a protocol unit test (framing, versions) in the firmware's host-buildable part and in
       Python;
     - an on-device check that you do by eye, with my screenshots off the device where
       possible.
   - **Done, as built (2026-11-28), firmware 0.2.0:**
     - **Protocol** (`plugins/knob/firmware/PROTOCOL.md`):
       - **Framing:** COBS + CRC-16/CCITT-FALSE, `version | type | payload | crc` per packet,
         0x00-delimited. A receiver resyncs at the next 0x00, so ROM boot text or a reset in
         the middle of a frame costs one frame.
       - **Frame types:** MSG (JSON with `t`), BLOB (covers in, snapshots out; 11-byte
         header) and LOG (ESP-IDF logs, wrapped so they never mix into the data).
       - **Messages:** host → knob `state`, `levels`, `cover`, `menu`, `settings`, `ping`,
         `hello`, `snapshot`, `inject`. Knob → host `hello`, `turn` (steps, speed, seq),
         `press`, `long_press`, `double_press`, `touch` (tap/swipe), `menu_select`,
         `menu_back`, `pong`, `snapshot`.
       - **Volume preview:** turns carry a `seq`, and the host's `state` acknowledges the last
         one it applied (`ack`). The knob shows the host's volume plus the turns not yet
         acknowledged, so the number moves at once and never jumps back.
     - **Screens:**
       - waiting (spinner, firmware version, device id);
       - volume (270° ring, a 96 px number, zone; muted dims it);
       - VU (two arcs with peak dots, attack 30 ms / release 300 ms, peak hold 1.2 s then
         20 dB/s);
       - now playing (a round 150 px cover, title, artist, album, the position on the rim);
       - menus (a round five-row list, the highlighted row in the accent colour, a scroll arc);
       - the kiosk face.
     - **Behaviour:**
       - idle dims, then the screen turns off; it wakes on input or when playback starts;
       - LED ring modes: off, accent, volume, VU.
       - Settings aren't stored on the knob; the host sends them on connect.
     - **Text:** Montserrat (OFL) rendered on the device with LVGL's TinyTTF, so umlauts and
       all Latin-1/Extended-A letters show. The built-in LVGL fonts are ASCII only. Kerning is
       off, because TinyTTF's kerning lookup in Montserrat took seconds per line and tripped
       the watchdog.
     - **Main task stack:** raised to 16 KB.
     - **Debug messages:** `snapshot` sends the screen (RGB565) for checking without looking.
       `inject` acts as if the knob or screen were used, for unattended tests.
     - **Tools:**
       - `tools/knob/knobctl.py` (stdlib only): `monitor`, `demo`, `menu`, `snapshot`,
         `send`, `inject`;
       - `tools/knob/screens.py` puts every screen up and saves PNGs.
     - **Tests:**
       - `tools/knob/test_proto.py` (7 tests: CRC check value, round trips, resync after
         garbage and damage, split reads, blob header, PNG). It also builds the firmware's
         `frame.c` with the host's compiler (`test_frame.c`: self-checks plus byte-for-byte
         comparison with the Python encoder).
       - `tools/knob/test_device.py` (8 tests against the real knob, skipped without one):
         hello, ping, turn with seq, buttons, touch, menu (scroll, select, tap, back), cover +
         snapshot, bad input ignored.
     - **Screenshots** from the device: `plugins/knob/firmware/docs/` (waiting, volume,
       volume-muted, vu, now, menu, kiosk).
     - **For you to check by eye:** the idle dimming and screen-off (default 60 s / 120 s),
       the LED ring in VU mode while `knobctl.py demo` runs, and how fast turning feels with
       the preview.

3. **Generic bridge passthrough and ESP32 flashing.**
   - HEP serial-device messages and USB id matching from what plugins declare.
   - The `devices.serial` permission and `[devices]` in the manifest.
   - The generic espflash flasher with progress.
   - The generic udev rule in the Pi image.
   - No knob code in the bridge.
   - **Tests:** a fake serial device (pty) on a test bridge, bytes round-trip unchanged, ids not
     declared are not offered, flashing against a fake flasher. Never your Pi during tests.

   **Done, as built (2026-11-28):**
   - **HEP messages 33–38** (`crates/hearth-core/src/proto.rs`):
     - SerialOffer (srv→br, the declared USB ids);
     - SerialDevices (br→srv, matching devices plugged in);
     - SerialCtl (open/close/baud/lines, with a server-chosen handle);
     - SerialData (`u32 handle | bytes`, both ways);
     - SerialEvent (opened/closed/error/flash progress);
     - SerialFlash (image path, size, SHA-256, offset).

     The bridge has a new Hello feature `serial`; the server sends these only to bridges that
     have it, so older bridges never see them. Id patterns are `vvvv:pppp` or `vvvv:*`.
   - **Bridge (`crates/hearth-bridge/src/serial.rs`):**
     - finds `ttyACM*`/`ttyUSB*` through `/sys/class/tty` (USB vendor/product/serial) and
       reports the offered ones on every change (looked at every 0.7 s);
     - raw termios ports with read and write threads, DTR/RTS by ioctl;
     - a device that goes closes its port;
     - nothing knob-specific.
   - **Flashing on the bridge:**
     - espflash 4.7 as a library (`serialport` feature, no CLI, no libudev), which also picks
       the reset sequence for ESP USB-Serial/JTAG;
     - the image is downloaded from the server's web port, then size and SHA-256 are checked;
     - an open port on that device is closed first;
     - progress is reported every 0.2 s.
   - **Server (`src/serial.rs`):**
     - the registry of declared ids (from approved, switched-on plugins), devices per bridge,
       open handles and flashes;
     - images are served at `/serial/flash/<token>.bin` only while flashing;
     - `GET /api/serial` (admins);
     - event `serial_changed`.
   - **Manifest (`src/plugins.rs`):**
     - `[devices] serial = [...]` (at most 16) needs the new `devices.serial` permission;
     - switching a plugin on or off re-sends the offer to every bridge;
     - a plugin that loses a device has its port closed.
   - **Settings → Plugins:** the declared ids, the matching devices plugged in (product, bridge,
     port, in use), and a firmware update line with progress.
   - **Pi image:** `72-hearth-serial.rules` (dialout group, `/dev/hearth-serial/<vid>-<pid>-<serial>`),
     with the `hearth` user in `dialout`; `check.py` checks both.
   - **Interface for plugins phase 4** (the WASM host functions call these; each call names the
     plugin and is checked against its approved manifest):
     - `serial::devices(plugin)`;
     - `serial::open(plugin, device, baud) → Port`, with `write`, `read(wait) → Data | Closed | Error`,
       `set_lines(dtr, rts)`, `set_baud`, and close on drop;
     - `serial::flash(plugin, device, image, offset)`;
     - `serial::flash_status(device)`.

     Device ids are `<bridge>/<vvvv:pppp:serial>`.
   - **Tests:**
     - `serialbridge` (and `serialbridgearm64`): the real bridge with two fake devices on ptys
       (`HEARTH_SERIAL_DEVICES`) and a test plugin, through the test routes
       (`HEARTH_TEST_SERIAL=1`, acting as the plugin);
     - covered: nothing offered while the plugin is off; only the declared device; all 256 byte
       values both ways; DTR/RTS; speeds; another plugin and undeclared devices refused;
       unplug/replug; a 1.1 MB fake flash with progress, written exactly; the port closed for
       it; the plugin switched off and on; the bridge leaving;
     - unit tests for the protocol, id patterns, base64, image checks and claims.
   - **Decisions (conservative):**
     - one plugin opens a device at a time;
     - devices are offered to every bridge, with no per-bridge choice;
     - espflash brings in `serialport` (MPL-2.0, a file-level licence, not GPL) as its port
       library;
     - flashing from the UI waits for the plugin (phase 4): only plugins start a flash.

4. **The knob plugin (after plugin phases 4–5).**
   - **Backend:** sync, turns to volume, menus.
   - Settings page, firmware update offer.
   - **Tests:**
     - a fake knob on a fake bridge;
     - turns change the fake zone's volume within limits;
     - menus play things on silent fake devices;
     - levels and covers arrive.
     - No real speakers, no volume changes on real devices.
   - **Done, as built (2026-11-28):** a real plugin package, not compiled into Hearth (the
     user turned down a built-in shortcut).
     - **`plugins/knob/`:** `plugin.toml` (permissions `devices.serial` for `303a:1001`,
       `zones.read`, `zones.control`, `library.read`, `audio.spectrum`, `events`, `storage`),
       the backend crate (`src/lib.rs`, built to `plugin.wasm` by
       `tools/build_wasm_plugins.sh`), the framing crate `proto/` (COBS + CRC16, unit tests
       with the same frames as `knobctl.py`), and `web/main.js` (the Settings tab).
     - **Backend:** opens declared knobs every 2 s scan (keep-alive pings at the same time,
       so the knob never falls back to "Waiting for Hearth"); answers the knob's hello with
       its settings, the zone's state and cover (150×150 RGB565 in 4000-byte chunks); sends
       only what changed afterwards (on `zone_changed`); follows the first knob's zone's
       levels.
     - **Turns:** step × clicks, ×2 from 6 clicks/s, ×3 from 12, at most 10 at once,
       clamped to 0–100, through the zone's volume control (limits apply). The answer
       carries the volume the zone really has and `ack` = the turn's `seq`.
     - **Buttons:** press play/pause, double press next, long press the menu; swipes
       next/previous.
     - **Menus:** play/pause, next, previous, Zone, favourite albums, playlists, radio,
       inputs; submenus start with Back.
     - **Which zone:** chosen in the knob's menu (kept per device), else the setting's zone
       name, else the zone of the knob's bridge's own speaker, else the first zone.
     - **Firmware updates:** when `firmware/build/hearth-knob-merged.bin` exists at build
       time, `build.rs` puts it inside the plugin (with `PROJECT_VER`). The tab's **Update**
       leaves `flash_request` in the plugin's shared storage; the backend picks it up within
       2 s and has the bridge flash it at 0x0. Without a firmware build the plugin works
       the same, without updates. The image isn't committed (775 KB, gitignored as before).
     - **Decisions:** the knob acts as a device and follows the users' rules; when users may
       not replace what plays (the default), a menu choice is queued to play next instead, and
       the log says so (the admin can allow replacing in Users → Permissions). The knob's Zone
       menu choice is kept per device in the plugin's shared storage, so it survives restarts; levels follow one zone per plugin (the first knob's);
       covers only for library albums (radio and inputs show none).
     - **Tests:** suite `knob`: the real bridge with a fake knob on a pty and the real plugin.
       It checks nothing happens while off; hello, settings and state; title and cover when an
       album plays; levels; a turn (+4, acknowledged), a fast turn (+10 at most), never above
       100; pings; press pauses; the menu and a favourite album playing; switching off closes
       the port. `proto` unit tests. Targeted suites only.
     - **Kiosk navigation (phase 5)** came next (below).

5. **Kiosk navigation mode.**
   - Focus navigation in the web UI driven by knob events; enter and leave; the face on the
     knob.
   - **Tests:** a jsdom UI suite (focus moves through albums, opens, goes back) and layout
     shots of the focus ring.
   - **Done, as built (2026-11-28):**
     - **Generic pieces, not knob code:**
       - **Server → web part messages:** a new host function `hearth_message(json)` (SDK
         `message(data)`, no permission, at most 16 KB) sends a `plugin_message` event. The web
         app hands it only to that plugin's `hearth.messages.on(fn)` (and its own
         `events.on`), never to other plugins.
       - **`hearth.kiosk`:** `{ output, bridge }` on a bridge's screen (bridge from `screen=`,
         else from a `br:<bridge>:…` output), `null` elsewhere.
       - **`hearth.ui.focus`:** a ring (`.hearth-focus`) moved through what can be clicked in
         the current view (an open modal or popover first): `start`, `move(n)`, `activate`
         (a click), `back` (history back), `stop`. It fires `hearth:input`, which the kiosk
         counts as a touch, so it doesn't jump back to Now Playing while someone browses.
     - **The knob plugin:**
       - **Menu entry:** "Drive the screen" appears only when the knob's bridge reports
         `display`.
       - **In kiosk mode** the backend sends the knob `mode: "kiosk"`, which the firmware
         already had as its kiosk face with the volume on the rim, so **no firmware change** was
         needed. It also sends messages `{ kind: "kiosk", bridge, device, op }` with `start`,
         `move` (steps), `activate`, `back` and `stop`. A turn moves the focus instead of the
         volume, a press opens, a long press goes back (no knob menu), and a double press
         leaves.
       - **Unplugging:** unplugging the knob while it drives the screen sends `stop`.
       - **The web part:** active only when `hearth.kiosk.bridge` matches the message's
         bridge. A turn after `stop` restarts the ring, since the knob may still be in kiosk
         mode after a page reload.
     - **Tests:**
       - **`knob` suite, extended (bridge started with a display):** the menu offers it; the
         kiosk face; `start`; a turn → `move` with the volume unchanged; a press → `activate`
         with playback untouched; a long press → `back` with no menu; a double press → `stop`
         and the normal face; then turns change the volume again.
       - **New `knobnavgui` (jsdom kiosk page, the real plugin's web part; messages sent by a
         test-only route behind `HEARTH_TEST_PLUGIN_MESSAGES=1`):** start, move ±1, another
         bridge ignored, onto an album card, press opens the album, back, stop, restart, and
         plugin off → nothing.
       - **`layoutshots`:** the ring round an album card, a 3 px outline with a glow, on
         screen.

6. **Documentation.**
   - `docs/knob.md`: what it does, connecting it, settings, flashing, restoring the factory
     firmware.
   - The Pi image docs and README updated (docs-after-plans).
   - **Done, as built (2026-11-28):**
     - `docs/knob.md`: "Driving the screen", plus flashing by hand and restoring the factory
       firmware from `hardware/knob/factory-flash-16MB.bin`;
     - `docs/plugins.md`: `hearth.messages`, `hearth.kiosk`, `hearth.ui.focus`, `message()`;
     - `docs/pi-image.md`: USB devices for plugins, the knob;
     - README feature list: plugins, the knob.

## Critical files
- **New:**
  - `plugins/knob/` (`plugin.toml`, WASM backend source and build, `web/` for settings and
    kiosk navigation, `firmware/` ESP-IDF project and built image);
  - `tools/knob/` (Docker build, knobctl);
  - `hardware/knob/` (notes, factory backup reference);
  - `tests/api/knob.py`, `tests/ui/knobnav.mjs`, `tests/fakes/fake_knob.py`.
- **Changed:**
  - `crates/hearth-core/src/proto.rs` (device passthrough messages);
  - `crates/hearth-bridge` (generic USB serial passthrough, generic ESP32 flashing; nothing knob-specific);
  - `src/bridge.rs`, `src/plugins.rs` (`devices.serial`);
  - `tools/pi-image` (udev rule).

## Verification
- **Tests:** suites with fakes, as listed, plus the full `tests/run.sh` per phase.
- **On the device, by you:** flashing only after you say so, and the factory backup is kept.
- **The real check is yours:** the knob on your Pi bridge with your speakers. Volume changes
  happen only when you turn it; tests never change the real speakers' volume.
- **After the last phase:** update the docs and README (docs-after-plans).
