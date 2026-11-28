# Hearth image for Raspberry Pi

A card image that turns a Raspberry Pi 3, 4 or 5 into a Hearth speaker. With a screen attached,
it also shows Hearth: Now Playing, expanded, with its own zone. It is Raspberry Pi OS Lite
(64-bit, trixie) plus the Hearth bridge, built with pi-gen. It includes `fpcalc` (Chromaprint),
so a Pi running the server variant can recognise what plays on line inputs with AcoustID once
the AcoustID key is set in Settings → Streaming, and libcdio's `cd-info` and `cd-paranoia`, so
a USB CD drive on any Pi (bridge or server) can rip CDs.

## Building it

```
tools/pi-image/build.sh                      # → target/pi-image/hearth-pi-<version>-arm64.img.xz
tools/pi-image/check.py target/pi-image/hearth-pi-*.img.xz   # what the image contains (no root)
tools/pi-image/smoke.py target/pi-image/hearth-pi-*.img.xz   # first boot in QEMU's Pi 3 (~10 min)
```

**Requirements:**
- Docker usable by your user;
- about 15 GB free;
- network access.

**How it builds:**
- pi-gen runs in a **privileged** container: it needs loop devices and chroots. A full build
  takes about 40 minutes.
- `PRESERVE_CONTAINER=1` keeps the build container. `CONTINUE=1` then continues a stopped or
  changed build in a few minutes.
- The default user gets a random password at build time that isn't stored anywhere.

## Putting it on a card

1. **Flash** with Raspberry Pi Imager ("Use custom"). Set Wi-Fi, host name, user and SSH in
   its settings as usual.
2. **Edit `hearth.txt`** on the card's boot partition, if needed. Every setting is explained in
   the file:
   - `name`: the name shown in Hearth;
   - `server`: your server's address (left empty, the server is found automatically);
   - `key`: the server's access key, if it has one;
   - `display`: auto, on or off;
   - `rotate`: turn the picture (0, 90, 180, 270);
   - `dac`: your DAC's overlay, e.g. `hifiberry-dacplus`;
   - `readonly`: yes or no.
   - `encoder`, `encoder_button`, `buttons`, `ir`, `ir_protocols`, `ir_keymap`: a volume
     knob, buttons and an IR remote (see below).
3. **For a Hearth server** instead of a speaker, set `role = server` (see "As the Hearth server").
4. **First start:**
   - The Pi makes the `/data` partition from the rest of the card.
   - It switches the system to read-only and restarts once.
   - The Pi then appears in Hearth under Settings → Devices; switch its sound cards on there.

## Setting it up from Hearth

Settings → Devices, under the Pi's name:
- **Screen:**
  - whether it shows Hearth;
  - which zone it shows (its own speaker's, or any other's);
  - rotation (overrides `rotate` in `hearth.txt`);
  - screen off after an idle time: nothing touched, its zone not playing. It wakes when its
    zone starts playing or when touched;
  - brightness, for screens with a backlight, like the official display.
- **Update**, when the server offers another bridge version (`tools/publish_bridge.sh` on the
  server's machine). The Pi downloads it, checks its checksum, keeps it on `/data` and restarts
  with it. If the new version fails three starts, or doesn't reach the server within two
  minutes of starting, it goes back to the previous one and Hearth says so.
- **Restart / Shut down.** The `hearth` user may run exactly `systemctl reboot` and
  `systemctl poweroff` as root, nothing else.

## Buttons, knob and IR remote

Wire them to the GPIO pins and name the pins (BCM numbers) in `hearth.txt`:

```
encoder = 17,27                           # rotary knob: volume (optional third value: steps per click)
encoder_button = 22                       # its push button: play/pause
buttons = 5:previous, 6:playpause, 13:next  # between the pin and ground
ir = 23                                   # IR receiver, e.g. TSOP38238 (3.3 V, ground, data)
```

- They control this Pi's zone: the one its screen shows, otherwise its own speaker's. Grouped
  zones turn every speaker up or down.
- Settings → Devices can switch them off.
- USB keyboards and remotes with media keys work without any setting.
- A DAC HAT uses pins 2, 3 and 18–21. hearth-setup warns about those, and about pins used
  twice; the messages are in `/data/hearth/setup.log`.

**IR remotes:**
- Without a keymap, Windows Media Center remotes work.
- For any other remote:
  1. Log in over SSH and run `ir-keytable -s rc0 -p all -t`.
  2. Press each button, and note the protocol and scancode it prints.
  3. Put them in `hearth-remote.toml` on the boot partition (an example is there).
  4. Set `ir_keymap = hearth-remote.toml`, and `ir_protocols` to that protocol.

## As the Hearth server

`role = server` in `hearth.txt` makes the Pi the Hearth server itself. A Pi 4 or 5 is
recommended.
- **The app** is at `http://<the Pi>:9330`. Its name comes from `name` (or the host name),
  and `key` is its access key.
- **Its own sound card** (`dac`) is a speaker in Hearth.
- **Music comes from:**
  - USB drives: plugged in, they are mounted read-only below `/media/hearth/usb-<label>`
    and the library is scanned;
  - a network share: `share = //nas.local/music` (Windows/Samba, with `share_user` and
    `share_password`, or as guest) or `share = nas.local:/volume1/music` (NFS), mounted
    read-only at `/media/hearth/share` on first use.
- **Its data:** the library database, bridge builds for updates
  (`/data/hearth/bridge-builds`), the Android app (`/data/hearth/app`), recordings and rips
  waiting for review (`/data/hearth/staging`) and imported music (`/data/hearth/music`) live on
  `/data`.
- **Its configuration** is written from `hearth.txt` at every start
  (`/run/hearth/hearth.toml`). Settings of your own go in `/data/hearth/extra.toml`, which is
  added to it (don't repeat the settings hearth.txt makes).
- **A screen, buttons, knob and remote** work as on a bridge. A bridge without sound cards
  runs next to the server for them. They show and control the zone of the Pi's own sound
  card, and Settings → Devices lists them under the Pi's name.

## Ripping CDs and recording

- **A USB CD drive** on a bridge or on the server Pi: an audio CD put in is ripped by itself
  (Settings → Import → Ripping on the server: per drive on/off, review, eject, secure or fast
  reading, the drive's read offset). A bridge only reads the disc and sends the audio to the
  server, which names it (MusicBrainz), checks it (AccurateRip), encodes it to FLAC and files
  it; the bridge needs no internet access.
- **Recording:** the record button on any input (a turntable on a USB sound card's line in, a
  PC's system audio over a bridge) records into Review; there it is cut into tracks and named.
- **Where it goes on the server Pi:** drafts wait in `/data/hearth/staging`; imported albums go
  to `/data/hearth/music` (a music folder of its own, since USB drives and shares are mounted
  read-only). To import onto a USB drive or share instead, mount it writable through
  `extra.toml` and pick it in Settings → Import.
- The `hearth` user is in the `cdrom` group for the drives.

## USB serial devices

Plugins can use USB serial devices plugged into a bridge Pi (for example an ESP32-based knob
with a screen). The bridge passes them through to the server: it reports the ones whose USB
ids a switched-on plugin declares, opens them when the plugin asks, and can update the firmware
of ESP32-based ones. It doesn't interpret their data. `72-hearth-serial.rules` puts `ttyACM*`
and `ttyUSB*` devices in the `dialout` group (the `hearth` user is a member) and gives each a
stable name under `/dev/hearth-serial/` (vendor id, product id, serial number).

## Read-only system

The system partition is read-only (overlayroot), so cutting the power can't damage it. Writes go
to RAM and are gone after a restart.

**What survives on `/data`:**
- the bridge's id and settings;
- bridge updates from Hearth (`hearth/update/`, with the previous version kept);
- `hearth/setup.log`, the messages of the last starts (the journal is kept in RAM).

**To update the system with apt:**
1. Set `readonly = no` in `hearth.txt` and restart.
2. Update.
3. Set it back to `yes`.

## How it fits together

| Path | What |
|---|---|
| `/opt/hearth/bin/hearth-setup` | runs at every start: reads `hearth.txt`, writes `/run/hearth/*`, makes `/data` the first time, sets the DAC overlay and the read-only switch |
| `hearth-bridge.service` | the bridge (`/opt/hearth/bin/hearth-bridge-start` with the settings from `/run/hearth/bridge.conf`). It runs an update from `/data/hearth/update` when there is one, else the built-in `/opt/hearth/bin/hearth-bridge` |
| `hearth-kiosk.service` | Cage + Chromium on tty1, only with a screen. It opens the page the bridge writes to `/run/hearth/kiosk.url` (a waiting page until then) and applies `/run/hearth/screen` (on/off, rotation, brightness) |
| `hearth-server.service` | the server, with `role = server` (`/opt/hearth/bin/hearth`, web app in `/opt/hearth/share`) |
| `hearth-usb@.service` | server role: mounts a USB drive for the library (`hearth-usb`, started by udev) |
| `hearth-ir.service` | sets up the IR receiver from `hearth.txt` (`ir-keytable`; only with `ir =`) |
| `/opt/hearth/bin/hearth-power` | restart or shut down when Hearth asks (`/etc/sudoers.d/hearth-power`) |
| `/boot/firmware/hearth.txt` | the settings |

## Tested so far

- **On this machine:** `tests/pi/test_setup.py` (suite `piimage`), `check.py` and `smoke.py`.
  The emulated Pi 3 runs the first start: `/data` made, read-only switch set, one restart.
- **Emulation limits:** QEMU can't use the initramfs or the watchdog, so the read-only second
  start, the screen and the sound are for a real Pi.
