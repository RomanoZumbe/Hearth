# Installing Hearth

The quickest way is **Docker**. Other ways:
- [the release archives](#release-archives-linux): server and bridge for Linux x86-64 and arm64,
  installed as a system service;
- [Windows](#windows): an installer (MSI) or a zip, server or bridge;
- [build from source](getting-started.md);
- [the Raspberry Pi image](pi-image.md), for a Pi as a speaker or a server.

Every [GitHub release](https://github.com/RomanoZumbe/Hearth/releases) carries the archives, the
Windows installer and zip, the Android app, the Home Assistant integration (`hearth-ha.zip`), the
browser extension and the Pi image, with checksums.
The Docker images are `ghcr.io/romanozumbe/hearth:<version>` and
`ghcr.io/romanozumbe/hearth-bridge:<version>`; `latest` is the newest release, not a release
candidate. Until the first stable release there is no `latest` yet: use the release candidate's
tag, e.g. `ghcr.io/romanozumbe/hearth:0.9.0-rc.1`. Download links follow one pattern:
`https://github.com/RomanoZumbe/Hearth/releases/download/v<version>/hearth-<version>-linux-x86_64.tar.gz`.
[Versions and releases](releases.md) explains the numbers, release candidates and how to verify a
download. `tools/build_release.sh` builds an archive yourself.

## Docker

You need Docker with the Compose plugin on a Linux machine: a desktop, a home server, a NAS
that runs containers, or a Raspberry Pi 4/5. The image works on x86-64 and arm64 machines.

1. Make a folder for Hearth and put [`docker-compose.yml`](../docker-compose.yml) in it.
2. In that file, replace `/path/to/your/music` with your music folder (and, until the first
   stable release, `latest` with `0.9.0-rc.1`).
3. Start it:
   ```sh
   docker compose up -d
   ```
4. Open `http://<that machine>:9330`. The **setup** asks for the rest: an admin account,
   your music folders, the server's name. `docker compose logs hearth` shows the exact
   address.

### What the compose file sets up

| Part | Why |
|---|---|
| `network_mode: host` | Hearth finds speakers on your network (mDNS, SSDP, UDP broadcast), Sonos speakers fetch their stream from it, and bridges find it by broadcast. All of that needs the host's network; with port mapping only, the web app works but most speakers don't. |
| `./data:/data` | Everything Hearth keeps: database, covers, settings, accounts, plugins, themes made in the app, HTTPS certificates. Back up this folder. |
| `/path/to/your/music:/music:ro` | Your music, read-only. Subfolders are fine. More folders: mount each one below `/music` (e.g. `/mnt/nas:/music/nas:ro`) and add it in Settings → Music folders. Saving [recordings and rips](recording-and-ripping.md) and editing tags write into the music folder: for those, leave out `:ro` (see [Music on a share](#music-on-a-share)). |
| `TZ` | Your time zone, for alarms, quiet hours and the history. |

Hearth runs as an unprivileged user (`hearth`, uid 1000) inside the container. On its first
start it takes over `./data`, so you don't need to change owners on the host. With `user:` in
the compose file it runs as that user instead, and `./data` must then be writable by them.

### Options

Set them under `environment:`. Any [config key](configuration.md) works as `HEARTH_<KEY>`.

| Variable | Default in the image | |
|---|---|---|
| `HEARTH_NAME` | `Hearth` | The server's name (the setup can set it too). |
| `HEARTH_PORT` | `9330` | The web app's port. |
| `HEARTH_HTTPS_LISTEN` | – | e.g. `0.0.0.0:9443`: https for phones, this browser as a speaker, the Spotify login. |
| `HEARTH_MUSIC` | `/music` | Music folders inside the container, `:`-separated. |
| `HEARTH_BROWSE_ROOTS` | `/music` | What the setup's folder browser may show. |
| `HEARTH_DATA` | `/data` | The data folder. |

| `HEARTH_UMASK` | – | e.g. `0002`: new files and folders in the music folders stay writable for their group (see below). |

A `hearth.toml` in `./data` is read as well, if you prefer a file.

### Music on a share

Folders on a NAS or NFS share often belong to a group (e.g. `2770 root:media`). Hearth reads and
writes them as a member of that group: give it with `group_add:` (the number, as the share shows
it), and `HEARTH_UMASK=0002`, so the files Hearth saves stay editable for the group's other
members:
```yaml
    group_add: ["1234"]
    environment:
      - HEARTH_UMASK=0002
    volumes:
      - /mnt/share/music:/music        # without :ro, to save recordings and rips
```

Recordings and rips wait in the staging folder until you import them: a 4-hour recording is
about 2 GB, and cutting it needs as much again. With a small local disk, put the staging folder
on the share too, next to the music rather than in it (the database must stay on a local
disk):
```yaml
    environment:
      - HEARTH_STAGING_DIR=/mnt/share/hearth/staging
    volumes:
      - /mnt/share/hearth/staging:/mnt/share/hearth/staging
```

### Sound cards, CD drives

To use the machine's own sound cards as speakers, or a CD drive for
[ripping](recording-and-ripping.md#ripping-cds), pass them in:
```yaml
    devices:
      - /dev/snd
      - /dev/sr0
```
The image adjusts its groups to the devices' owners at start.

### A bridge in Docker

On another Linux machine with Docker, its sound cards can become Hearth speakers with the
bridge image. It finds the server by itself on the same network. See the commented
`hearth-bridge` service in `docker-compose.yml`, and [bridges](bridges.md) for its options
(`--name`, `--device`, …). A Raspberry Pi is easier with the [Pi image](pi-image.md).

### Updating

Settings → About and updates says when a new version is out (a daily check you can switch off, see
[releases](releases.md#update-notice)). Then:

```sh
docker compose pull
docker compose up -d
```
Your data stays in `./data`. The plugins that come with Hearth are updated in
`./data/plugins` at each start; plugins you added yourself are left alone.

### Building the image yourself

From a clone of the repository:
```sh
docker build -t hearth .                          # the server
docker build -t hearth-bridge --target bridge .   # the bridge
docker buildx build --platform linux/amd64,linux/arm64 -t you/hearth .   # both architectures
```
The build compiles everything inside the container, so nothing is installed on your machine.
For arm64 it cross-compiles on the build machine. `tools/docker_smoke.sh` builds the image and
checks it: it starts, scans test music, lists its plugins, logs no errors and is healthy. It
also builds the bridge image and starts it next to the server with a silent virtual card: the
server must list it online, with the same version.

### Spotify devices

[Speakers in the Spotify app](streaming-and-radio.md#speakers-in-the-spotify-app) run Spotify's
own player (the Web Playback SDK) in a hidden browser. Spotify's streams are DRM-protected, so that
browser needs Google's **Widevine** module, and the sound goes through a **PulseAudio** server.
Hearth's image has neither, on purpose:

- Widevine and Google Chrome are proprietary software that only Google may distribute. Hearth's
  image may not contain them, and Debian's Chromium (the free one) comes without Widevine.
- So you build a small image on top of Hearth's yourself. Its build downloads Google Chrome
  from Google onto your machine, under [Google's terms](https://www.google.com/chrome/terms/).
  Hearth doesn't pass it on.

From a clone of the repository (only [`contrib/docker/spotify/`](../contrib/docker/spotify) is used):
```sh
docker build -t hearth-spotify contrib/docker/spotify
# a fixed version instead of :latest:
docker build -t hearth-spotify --build-arg BASE=ghcr.io/romanozumbe/hearth:0.9.0 contrib/docker/spotify
```
Then, in `docker-compose.yml`, replace the image and start it again:
```yaml
    image: hearth-spotify
```
```sh
docker compose up -d
```
The image adds Google Chrome, PulseAudio, and an entrypoint that starts PulseAudio before Hearth.
It also sets `HEARTH_SPOTIFY_BROWSER` (Chrome `--headless=new --no-sandbox
--disable-dev-shm-usage`, as Chrome's sandbox can't run in a container) and `HEARTH_SPOTIFY_AUDIO=pulse`.
Connect your Spotify account and pick speakers as in
[streaming](streaming-and-radio.md#tidal-and-spotify). The card shows each device as ready once
Spotify knows it.

- **Updating:** after `docker compose pull`, build `hearth-spotify` again (that also brings
  Chrome's security updates; do it now and then even without a new Hearth).
- **Memory:** each device is a Chrome of about 230 MB.
- **Not on arm64:** Google has no Chrome for Linux on arm64. Raspberry Pi OS has Widevine for
  its Chromium as a package (`sudo apt install libwidevinecdm0`), so on a Pi run the server
  without Docker; this hasn't been tried yet, and the [Pi image](pi-image.md) doesn't install it.
- **Without Docker** it's the same: Chrome or Chromium with Widevine, and PipeWire or
  PulseAudio, on the server ([configuration](configuration.md#spotify-devices)).

### Limits

- **Spotify devices** need an image you build yourself, see [Spotify devices](#spotify-devices).
  Not on arm64.
- **The rotary knob's firmware** is only bundled when it was built before the image. Updating
  the knob from the image's knob plugin needs that build (see [the knob](knob.md)).

## Release archives (Linux)

One archive per machine type: `hearth-<version>-linux-x86_64.tar.gz` for PCs and servers,
`…-linux-aarch64.tar.gz` for Raspberry Pi 3/4/5 (64-bit) and other arm64 boards. They run on any
Linux with glibc 2.34 or newer: Raspberry Pi OS, Debian 12+, Ubuntu 22.04+. Each archive holds:
- the server and the bridge;
- the web app, themes and plugins;
- the services and the install scripts.

```sh
sha256sum -c SHA256SUMS --ignore-missing     # check the download
tar xf hearth-0.9.0-linux-x86_64.tar.gz
cd hearth-0.9.0-linux-x86_64
sudo ./install.sh --server --music /srv/music    # the server
sudo ./install.sh --bridge                       # or: this machine as a speaker for a server
```

`install.sh`:
- creates the `hearth` user (with access to sound cards, CD drives and USB serial devices);
- puts the program in `/opt/hearth` and your data in `/var/lib/hearth`;
- installs ALSA with apt if it's missing;
- sets up the systemd service and starts it, then prints the address to open.

The server needs no config file. On first start the setup in the web app asks for the music
folders, unless you gave `--music`.

**Settings** live in `/etc/default/hearth` as `HEARTH_*` variables, for example:
- `HEARTH_MUSIC=/srv/music:/mnt/nas/music`
- `HEARTH_PORT=9330`
- `HEARTH_NAME=Living room`

Every key of `hearth.example.toml` works as `HEARTH_<KEY>`. A `/var/lib/hearth/hearth.toml` works
too; the variables win. Restart after changes: `sudo systemctl restart hearth`.

**A bridge's flags** (`--server host`, `--name Kitchen`) go into `/etc/default/hearth-bridge` as
`HEARTH_BRIDGE_ARGS="…"`, or `install.sh --bridge --bridge-args "…"`.

**Without systemd** (e.g. in a container), `install.sh` installs everything and prints how to start
it by hand: `sudo -u hearth /opt/hearth/hearth-server`.

**Optional extras** (Debian/Ubuntu packages) for some features:
- `pipewire-bin` or `pulseaudio-utils`: system sound as a source;
- `libchromaprint-tools`: recognising what plays on inputs;
- `libcdio-utils` and `eject`: ripping CDs;
- `chromium`: Spotify devices.

**Updating:** Settings → About and updates says when a new version is out and shows the commands. Unpack the
newer archive and run its `install.sh` again. Your data and settings stay.
The themes and plugins that come with Hearth are refreshed; themes you made and plugins you
uploaded stay.

**Removing:** `sudo /opt/hearth/uninstall.sh` removes the program and keeps your data.
`--purge` removes the data, the settings and the `hearth` user too.

## Windows

Windows 10 (1809 or newer) and 11, x86-64. Docker Desktop can't give Hearth speaker discovery,
sound cards or new-file notices, so Hearth runs natively there.

**The installer**, `hearth-<version>-windows-x86_64.msi`:
- installs into `Program Files\Hearth`;
- sets up the **Hearth** service (started with Windows, as the virtual account
  `NT SERVICE\Hearth`, no password) and starts it;
- keeps the data in `%ProgramData%\Hearth` (database, covers, plugins, certificates), readable
  only by the service and administrators; logs in its `logs` folder, a file per day, kept 7
  days; start and stop also go to the Event Log;
- adds firewall rules for Hearth (private networks only);
- adds **Open Hearth** to the Start menu.

Then open `http://localhost:9330`; the setup asks for your music folders (local drives, mapped
drives or shares like `\\nas\music`). The folder browser starts at the drives.

**A bridge** (this PC as a speaker for a Hearth server elsewhere): the same MSI from a console,

```bat
msiexec /i hearth-0.9.0-windows-x86_64.msi ROLE=bridge BRIDGE_NAME=Office
msiexec /i hearth-0.9.0-windows-x86_64.msi ROLE=bridge BRIDGE_NAME=Office BRIDGE_SERVER=hearth.local
```

It sets up the **HearthBridge** service, data in `%ProgramData%\HearthBridge`. Double-clicking
the MSI installs the server.

**Updating:** run a newer MSI; the service and your data stay. **Removing:** Windows' Settings → Apps,
or `msiexec /x …`. The data stays; `msiexec /x … PURGE=1` removes it too.

**The zip**, `hearth-<version>-windows-x86_64.zip`, has the same files for running Hearth
without installing it: `hearth.exe` in a console window (data in `.\data`), or as a service:

```bat
hearth.exe service install       :: as administrator; data in %ProgramData%\Hearth
hearth.exe service start
hearth-bridge.exe service install --name Office [--server host]
hearth.exe service stop | uninstall
```

Windows' firewall asks on the first start: allow private networks.

**SmartScreen:** the downloads aren't signed (a code signing certificate costs money and needs
an identity; that's the maintainer's decision), so Windows may warn about an unknown publisher.
Check the file against `SHA256SUMS` from the release (`certutil -hashfile <file> SHA256`), then
**More info → Run anyway**.

**What works on Windows:**
- network speakers, browsers, phones, Home Assistant, plugins, as on Linux;
- the PC's sound cards in shared mode, and **exclusive mode** per card for bit-perfect playback
  ([speakers](speakers.md#sound-cards-on-the-server));
- the device's own volume (Windows' volume keys stay in step), system sound (WASAPI loopback,
  no extra program), what the playing app plays (Windows' media sessions), line ins and
  microphones;
- ripping CDs with Windows' own CD interface ([ripping](recording-and-ripping.md#ripping-cds));
- the knob on a Windows bridge (USB serial and flashing).

**Not on Windows:** the Pi parts (kiosk screen, GPIO buttons, IR remote, backlight) and ASIO
(its licence doesn't fit; exclusive mode covers bit-perfect playback). Spotify devices find
Chrome or Edge, but capturing each device's sound on its own isn't there yet. AcoustID needs
Chromaprint's `fpcalc.exe` (next to `hearth.exe` or on the PATH); it isn't included, because
its Windows builds contain FFmpeg, which would need a licence review.
