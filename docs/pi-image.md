# Raspberry Pi image

A card image that turns a Raspberry Pi 3, 4 or 5 into a Hearth speaker, or into the Hearth
server itself. It is Raspberry Pi OS Lite (64-bit) with the Hearth bridge, the server, a kiosk
for a screen, and the tools for CD ripping and music recognition. The system is read-only, so
pulling the plug can't damage it.

The full reference is [`tools/pi-image/README.md`](../tools/pi-image/README.md). This page is the
short version.

## Getting the image

Download `hearth-pi-<version>-arm64.img.xz` from the
[releases page](https://github.com/RomanoZumbe/Hearth/releases) and check it against its
`.sha256`. Raspberry Pi Imager flashes the `.xz` directly.

### Building it yourself

```sh
tools/pi-image/build.sh                      # → target/pi-image/hearth-pi-<version>-arm64.img.xz
tools/pi-image/check.py target/pi-image/hearth-pi-*.img.xz   # what the image contains
```

It needs Docker, about 15 GB of free space and network access. pi-gen runs in a
**privileged** container (it needs loop devices); a full build takes about 40 minutes.

## Putting it on a card

1. **Flash it** with Raspberry Pi Imager ("Use custom"). Set Wi-Fi, host name, user and SSH in
   Imager's settings as usual.
2. **Edit `hearth.txt`** on the card's boot partition if you need to. Every setting is
   explained in the file:

   | Setting | What it does |
   |---|---|
   | `role` | `bridge` (a speaker, the default) or `server` |
   | `name` | The name shown in Hearth |
   | `server` | The server's address (empty: found automatically) |
   | `key` | The server's access key, if it has one |
   | `display` | `auto`, `on` or `off` |
   | `rotate` | Turn the picture: 0, 90, 180, 270 |
   | `dac` | Your DAC's overlay, e.g. `hifiberry-dacplus` |
   | `readonly` | `yes` or `no` |
   | `encoder`, `encoder_button`, `buttons`, `ir`, `ir_protocols`, `ir_keymap` | A volume knob, buttons and an IR remote |

3. **First start:** the Pi makes a `/data` partition from the rest of the card, switches the
   system to read-only and restarts once. It then appears in Hearth under Settings → Speakers;
   switch its sound cards on there.

## A screen

With a screen attached (the official touch display, HDMI, a long bar display), the Pi shows
Hearth's Now Playing for its own zone, expanded to fill the screen:

![A Pi's screen](images/kiosk.png)

![A wide bar display, 1920×480](images/kiosk-bar.png)

- It follows its zone when the speaker is grouped or ungrouped.
- A touch brings back the menu for a while; after a minute without touches it returns to Now
  Playing. Logged-in people can switch in with their PIN.
- On a Pi 3 it uses lighter effects.

Set it up in **Settings → Speakers**, under the Pi's name:

| Setting | What it does |
|---|---|
| **Shows Hearth** | The screen on or off |
| **Shows** | Its own speaker's zone, or any other zone |
| **View** | Like the profile, the cover, or VU meters |
| **Rotation** | Overrides `rotate` in `hearth.txt` |
| **Off when idle** | Screen off after 1 minute to 1 hour with nothing touched and the zone not playing. It wakes when the zone starts playing or the screen is touched. |
| **Brightness** | For screens with a backlight, like the official display |
| **Appliance look** | The VU view fills the screen edge to edge, without buttons |

## Buttons, knob and IR remote

Wire them to the GPIO pins and name the pins (BCM numbers) in `hearth.txt`:

```ini
encoder = 17,27                             # rotary knob: volume (optional third value: steps per click)
encoder_button = 22                         # its push button: play/pause
buttons = 5:previous, 6:playpause, 13:next  # between the pin and ground
ir = 23                                     # IR receiver, e.g. TSOP38238
```

They control the zone the screen shows, otherwise the Pi's own speaker's. USB keyboards and
remotes with media keys work without any setting. Windows Media Center remotes work without a
keymap; for other remotes, the image README explains how to make one.

**USB devices for plugins.** USB serial devices plugged into the Pi (`ttyACM*`, `ttyUSB*`) are
open to the bridge and get stable names under `/dev/hearth-serial/`. A plugin that declares a
device can use it through the bridge, for example the [rotary knob](knob.md): plug it in,
switch its plugin on, and it controls this Pi's zone. With a screen on the Pi, the knob can
also drive that screen (**Drive the screen** in the knob's menu).

## Updates and power

- **Update:** when the server offers a newer bridge (a server from a release takes it from its
  release; otherwise `tools/publish_bridge.sh`), Settings → Speakers shows **Update**. The Pi downloads it, checks it, keeps it on `/data` and restarts
  with it. A version that fails three starts, or doesn't reach the server within two minutes,
  is replaced by the previous one.
- **Restart / Shut down** from Settings → Speakers.
- **System updates with apt:** set `readonly = no` in `hearth.txt`, restart, update, and set it
  back to `yes`.

## As the Hearth server

`role = server` makes the Pi the server itself (a Pi 4 or 5 is recommended):

- The web app is at `http://<the Pi>:9330`; `name` is its name and `key` its access key.
- Its own sound card is a speaker.
- **Music** comes from USB drives (mounted read-only below `/media/hearth/usb-<label>` when
  plugged in) and/or a network share: `share = //nas.local/music` (SMB, with `share_user` and
  `share_password`) or `share = nas.local:/volume1/music` (NFS).
- The database, recordings waiting for review, imported music, bridge builds and the Android
  app live on `/data`.
- Settings of your own go in `/data/hearth/extra.toml`.

## CD ripping and recording

A USB CD drive on any Pi (bridge or server) rips CDs; a bridge only reads the disc and the
server does the rest. Recordings of a turntable on a USB sound card work the same way as on any
other machine. See [recording and ripping](recording-and-ripping.md).

## Read-only system

The system partition is read-only (overlayroot); writes go to RAM and are gone after a restart.
What survives lives on `/data`: the bridge's id and settings, bridge updates, and
`hearth/setup.log` with the messages of the last starts.
