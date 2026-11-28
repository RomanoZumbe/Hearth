# Rotary knob

The **Elecrow CrowPanel 1.46" ESP32 rotary display** works as a remote for one Hearth zone:
plug it into a Hearth bridge (a Raspberry Pi, for example) by USB, and it shows the zone's
volume, a VU meter and what plays, and controls it.

It runs Hearth's own firmware (`plugins/knob/firmware`) and is driven by the **Rotary knob
plugin** (`plugins/knob`). The plugin's backend runs on the server; the bridge only passes the
USB connection through.

## What it does

| On the knob | Does |
|---|---|
| Turn | Volume of its zone, in steps (faster turns take bigger steps). Zone limits apply. |
| Press | Play / pause |
| Double press | Next track |
| Long press | The menu: play/pause, next, previous, **Zone** (which zone it controls), favourite albums, playlists, radio, inputs |
| Swipe left / right | Next / previous track |

The knob acts like a device in Hearth, so it follows the rules for **users** in Users →
Permissions and the zone limits. By default users may not replace what is playing: an album,
playlist or station chosen in the knob's menu then plays **next** instead. Allow "replace" for
users if the knob should start it right away.

The screen shows the volume ring while you turn. Otherwise it shows the resting screen you
chose: now playing (with the cover), a VU meter or the volume. It dims after a while and turns
off after twice that. The LED ring can show the accent colour, the volume or the VU level.

## Setting it up

1. **The firmware.** The knob needs Hearth's firmware once (the factory firmware doesn't
   speak to Hearth). Build it with `tools/knob/build.sh` (in Docker) and flash it from a PC:
   ```
   uvx --from esptool esptool.py --chip esp32s3 --port /dev/ttyACM0 --baud 921600 \
       write_flash 0x0 plugins/knob/firmware/build/hearth-knob-merged.bin
   ```
   After that, updates go through Hearth (below).
2. **The plugin.** Build its backend: `tools/build_wasm_plugins.sh plugins/knob`. That writes
   `plugins/knob/plugin.wasm`; when the firmware has been built, its image goes inside the
   plugin, so the plugin can update knobs. With Hearth's default `plugins_dir`, the plugin is
   found where it is; otherwise copy the `plugins/knob` folder (`plugin.toml`, `plugin.wasm`,
   `web/`) into your plugins folder.
3. **The bridge.** The knob goes into a USB port of a bridge that is new enough for serial
   passthrough (it shows `serial` among its features; update it in Settings → Devices). The
   Pi image gives the bridge access to USB serial devices.
4. **Switch it on.** In Settings → Plugins, switch **Rotary knob** on and approve its
   permissions:
   - USB devices on bridges (the knob, `303a:1001`);
   - seeing and controlling zones;
   - reading the library (menus, covers);
   - the live audio levels (VU meter);
   - server events and its own storage.

   The knob then shows the zone of the bridge it's plugged into.

## Settings

In Settings → Plugins → Rotary knob:

| Setting | Default | |
|---|---|---|
| Zone it controls | (empty) | A zone name. Empty: the zone of the bridge's own speaker. Choosing a zone in the knob's menu wins over both. |
| Volume step per click | 2 | 1–10 |
| Screen when idle | Now playing | Now playing, VU meter or volume |
| Brightness | 80 % | |
| Dim after | 60 s | 0 = never |
| LED ring | Accent colour | Accent, volume, VU meter or off |

## Firmware updates

The plugin's tab in Settings (**Rotary knob**) lists the knobs it found, with their firmware
version and zone. When the plugin carries a newer firmware than a knob runs, **Update** has
the bridge flash it; progress shows there and in Settings → Plugins. The knob restarts and
reconnects by itself.

## Not yet

- Driving the Pi's kiosk screen with the knob (knob plan, phase 5).
