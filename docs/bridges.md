# Bridges

`hearth-bridge` turns any Linux machine into Hearth speakers: an old laptop in the kitchen, a
PC with a good DAC, a Raspberry Pi. It offers the machine's **sound cards**, its **system
sound** (what plays on it) and its **audio inputs** (line in, microphones, USB ADCs) to the
server. Everything else is set up from the web app.

Bridges play in sample-accurate sync with each other and with the server's own sound cards.

## Installing

- **Docker:** the `ghcr.io/romanozumbe/hearth-bridge` image, for example with the commented
  `hearth-bridge` service in [`docker-compose.yml`](../docker-compose.yml). Pass the sound
  cards in with `devices: [/dev/snd]`; its flags go into `command:`
  ([installing](install.md#a-bridge-in-docker)).
- **Release archive:** unpack `hearth-<version>-linux-x86_64.tar.gz` (or `…-aarch64` for a
  Pi or another arm64 board) and run `sudo ./install.sh --bridge --bridge-args "--name Kitchen"`.
  It installs the bridge as a system service; its flags live in `/etc/default/hearth-bridge`
  ([installing](install.md#release-archives-linux)).
- **Raspberry Pi:** flash the [Pi image](pi-image.md), which has the bridge built in.
- **Windows:** `msiexec /i hearth-<version>-windows-x86_64.msi ROLE=bridge BRIDGE_NAME=Office`,
  or from the zip `hearth-bridge.exe service install --name Office` as administrator
  ([installing](install.md#windows)). It offers the PC's sound cards (shared or exclusive),
  system sound and inputs; the Pi parts (screen, buttons, IR) aren't there.
- **From source:** the bridge is built along with the server (`cargo build --release` →
  `target/release/hearth-bridge`). `tools/build_bridge_portable.sh` makes an x86-64 bridge that
  runs on most distributions; `tools/build_arm64.sh` makes arm64 builds in a Docker container,
  into `target/arm64/dist/`.

## Running

```sh
hearth-bridge --name "Kitchen"                  # finds the server by broadcast
hearth-bridge --name "Kitchen" --server 192.168.1.10
hearth-bridge --list-devices                    # what this machine offers
```

The bridge finds the server on its own (UDP broadcast on port 9332), connects, and appears in
**Settings → Speakers** under its name. Its sound cards then become speakers in Hearth: system
sound and cards on, audio inputs off until you switch them on.

As a user service, for a source build (the archive's `install.sh` already set up a system
service):

```sh
contrib/systemd/install.sh bridge "--name Kitchen"
systemctl --user enable --now hearth-bridge
loginctl enable-linger "$USER"     # start at boot without logging in
```

### Options

| Option | What it does |
|---|---|
| `-n`, `--name NAME` | The name shown in Hearth (default: the host name). |
| `-s`, `--server HOST[:PORT]` | The server's address, if broadcast doesn't reach it (another subnet). |
| `--key KEY` | The server's access key, if it has one (or `HEARTH_KEY`). |
| `--only-device ID` | Offer only this device (repeatable; `system` for system sound). |
| `--no-inputs` | Don't offer audio inputs. |
| `--no-system-sound` | Don't offer the system sound. |
| `--no-media-info` | Don't tell Hearth what the media player plays. |
| `-d`, `--device ID` | Offer exactly one sound card (single-card mode, no inputs). |
| `--format FORMAT` | The audio format to ask for when Hearth has none set: `f32`, `s24`, `s16` or `flac`. |
| `--all-devices` | Also list ALSA aliases (plughw, front, surround…). |
| `--id ID` | A fixed bridge id (default: generated on first start). |
| `--state FILE` | Where the id and last server are kept (default `~/.local/state/hearth-bridge/state.json`). |
| `--kiosk-url-file FILE` | For a screen showing Hearth: write the page to open to this file ([screens](pi-image.md#a-screen)). |
| `--display-file FILE` | Hearth may set up this machine's screen: on/off, rotation, brightness, off when idle. |
| `--power-cmd CMD` | Hearth may restart or shut down the machine (runs `CMD reboot` or `CMD poweroff`). |
| `--update-dir DIR` | Hearth may update the bridge ([updates](#updates)). |
| `--controls` | Buttons, a rotary knob, an IR remote and media keys on this machine control its zone. |

The bridge remembers its id and the last server it reached. When broadcast finds nothing, it
tries that server.

## Setting it up in Hearth

Each bridge has a section in Settings → Speakers:

![A bridge in Settings → Speakers](images/settings-devices-kitchen.png)

- **Status:** online, or when it was last seen, and its version.
- **Rename** it. A bridge that isn't connected can be **forgotten**.
- **Sound cards:** on or off, name, **format** and volume source:

  | Format | Use it for |
  |---|---|
  | 32-bit float | Wired networks; lossless, the most traffic |
  | 24-bit | Lossless, a quarter less |
  | 16-bit | Lossless for CD material |
  | FLAC | Lossless 24-bit at about half the size; good for Wi-Fi |

- **Audio inputs:** on or off and name. An input that's on is a [live input](inputs.md) any zone
  can play.
- **System sound:** what plays on the machine, as a live input. Hearth refuses to play it on
  the same machine's speakers (that would feed back).
- **Screen, buttons, restart, update:** below, when the bridge allows them.

Renaming and changing a card's format apply while it plays. Cards and inputs plugged in or out
show up within three seconds.

A bridge with one card switched on is named after the bridge ("Kitchen"); with several, each
card is "Bridge · Card".

## What's playing on the machine

When a zone plays a bridge's system sound, the bridge asks the desktop's media player what's
playing (MPRIS: Spotify, browsers, VLC, Rhythmbox and others) and Hearth shows the title,
artist and cover like a library track. See [inputs](inputs.md#what-plays-on-an-input).

## A screen

With `--display-file` (and `--kiosk-url-file`) a screen on the bridge shows Hearth's Now
Playing for the bridge's zone, and Settings → Speakers sets it up: on or off, which zone it
shows, rotation, brightness, screen off when idle, and the cover or VU meters. The Pi image
does all of this; see [Raspberry Pi image](pi-image.md#a-screen).

## Buttons, knob and remote

With `--controls`, input devices on the machine control the bridge's zone: play/pause, next,
previous, stop, volume and mute. That includes keyboards and remotes with media keys, rotary
knobs (`REL_DIAL`) and IR receivers. Grouped zones turn every speaker up or down. Settings →
Devices can switch them off. On a Pi they are wired to the GPIO pins
([Pi image](pi-image.md#buttons-knob-and-ir-remote)).

## CD drives

A USB CD drive on a bridge rips like one on the server: the bridge reads the disc and sends the
audio; the server names, checks, encodes and files it. The bridge needs `cd-info` and
`cd-paranoia`, but no internet access. See [ripping](recording-and-ripping.md#ripping-cds).

Without them the drive still shows up, with "Can't rip: cd-info and cd-paranoia aren't
installed there", and nothing is ripped. Install them (Debian and Raspberry Pi OS:
`libcdio-utils` and `cd-paranoia`; on a Pi with the Hearth image, set `readonly = no` in
`hearth.txt` first, see [updates](pi-image.md#updates-and-power)) and the bridge
finds them within a minute, without a restart.

## Updates

The server can update its bridges:

1. **The builds:**
   - **A server from a release** (Docker, the release archive, the Pi image) takes them from
     its own release by itself: the archives for Raspberry Pis (aarch64) and x86-64, checked
     against the release's `SHA256SUMS`. This happens with the daily update check, so not
     when that's off ([update notice](releases.md#update-notice)). Settings → About and updates shows
     whether they're ready.
   - **A server built from source:** run `tools/publish_bridge.sh` on the server's machine.
     It builds the bridge for both and puts the builds in the server's `bridge_builds` folder.
2. Settings → Speakers shows **Update** for bridges running an older version.
3. The bridge downloads the new build, checks its checksum, keeps it in its `--update-dir` and
   exits; whatever starts it (systemd, the Pi image) starts the new one. The Windows service
   runs the bridge with `--supervise`, which does that itself. For Windows bridges, put
   `hearth-bridge.exe` into `bridge_builds` as `hearth-bridge-x86_64_windows` with a
   `hearth-bridge-x86_64_windows.version` file holding its version.

On the Pi image and on Windows, a new version that fails three starts, or doesn't reach the
server within two minutes, is replaced by the previous one, and Hearth says so.

## Restart and shut down

With `--power-cmd`, Settings → Speakers has **Restart** and **Shut down** for the machine. The Pi
image lets its `hearth` user run exactly `systemctl reboot` and `systemctl poweroff`.

## Coming from hearth-endpoint

`hearth-endpoint`, the older single-card program, is now an alias for the bridge in
single-card mode and is kept for one release. `contrib/systemd/install.sh migrate` turns an
installed endpoint service into a bridge. Its speakers move from `ep:<id>` to
`br:<id>:<card>`.
