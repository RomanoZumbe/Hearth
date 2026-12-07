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
| Long press | The menu: play/pause, next, previous, **Zone** (which zone it controls), favourite albums, playlists, **For you** (the [Mixes](for-you.md) plugin's mixes, when it is on), radio, inputs |
| Swipe left / right | Next / previous track |

In the menu, **Drive the screen** appears when the knob's bridge also shows Hearth on a screen
(the Pi image's kiosk). See [Driving the screen](#driving-the-screen).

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
   passthrough (it shows `serial` among its features; update it in Settings → Speakers). The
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

The plugin's page in Settings (**Speakers → Rotary knob**) lists the knobs it found, with their firmware
version and zone. When the plugin carries a newer firmware than a knob runs, **Update** has
the bridge flash it; progress shows there and in Settings → Plugins. The knob restarts and
reconnects by itself.

## Driving the screen

When the knob's bridge also shows Hearth on a screen (the Pi image with a display), the knob can
drive that screen instead of the volume: long-press for the menu, then **Drive the screen**.

| On the knob | On the screen |
|---|---|
| Turn | Moves a highlighted ring to the next or previous item on the page |
| Press | Opens what has the ring (like a tap) |
| Long press | Back to the previous page |
| Double press | Stops driving the screen: the knob controls the volume again |

While it drives the screen, the knob shows its kiosk face, with the volume still on the rim.
Only the screen of the knob's own bridge follows it; other screens and browsers don't. Using
the screen this way counts as touching it, so the kiosk doesn't jump back to Now Playing while
you browse. Unplugging the knob also ends it.

## Flashing by hand, and the factory firmware

Firmware updates normally go through Hearth (above). To flash from a PC instead, connect the
knob by USB (it shows up as `/dev/ttyACM0`; you need to be in the `dialout` group) and run:

```
uvx --from esptool esptool.py --chip esp32s3 --port /dev/ttyACM0 --baud 921600 \
    write_flash 0x0 plugins/knob/firmware/build/hearth-knob-merged.bin
```

The knob's original firmware was saved before Hearth's was first flashed, as
`hardware/knob/factory-flash-16MB.bin` (the whole 16 MB flash; kept out of git, its SHA-256 in
`hardware/knob/factory-flash-16MB.sha256`). To put the knob back as it came:

```
uvx --from esptool esptool.py --chip esp32s3 --port /dev/ttyACM0 --baud 921600 \
    write_flash 0x0 hardware/knob/factory-flash-16MB.bin
```

It then runs Elecrow's demo again and no longer talks to Hearth until Hearth's firmware is
flashed again.
