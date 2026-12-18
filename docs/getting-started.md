# Getting started

This page takes you from nothing to music playing: install Hearth, let the setup point it at
your music, and play something.

## What you need

- **A Linux machine for the server.** It can be a desktop, a home server, a NAS that runs
  containers or a Raspberry Pi 4/5. It doesn't need speakers: Sonos, MPD players, Snapcast
  clients and other machines running the [bridge](bridges.md) can do the playing.
- **Your music** as files in folders: FLAC, MP3, AAC/ALAC (M4A), Ogg Vorbis, Opus, WAV, AIFF,
  WavPack or APE. A network share (NFS or SMB) mounted on the server works too.

## Install

The quickest way is **Docker** with the Compose plugin:

1. Make a folder for Hearth and put [`docker-compose.yml`](../docker-compose.yml) in it.
2. In that file, replace `/path/to/your/music` with your music folder.
3. Start it: `docker compose up -d`.

Until the first stable release, replace `latest` with `0.9.0-rc.1` in the compose file.

Without Docker, the [release archives](install.md#release-archives-linux) install Hearth as a
system service (`sudo ./install.sh --server`), and the [Pi image](pi-image.md) makes a Pi the
server. [Installing](install.md) covers all of them, including sound cards and CD drives in
Docker. To build Hearth yourself, see [building from source](#building-from-source).

## First start

Open **http://&lt;server&gt;:9330** in a browser, on any computer, tablet or phone on your
network. The **setup** asks for:
- an admin account;
- your music folders (inside Docker they are below `/music`);
- the server's name.

Hearth then scans your music. A few thousand tracks take a minute or two. In the background it
analyses each track once (about half a second per track) for the waveform seek bar, loudness
and sound features like tempo and mood.

![The albums view](images/albums.png)

Hearth needs no config file. [Configuration](configuration.md) explains every option, set
in the web app, as `HEARTH_<KEY>` environment variables or in an optional `hearth.toml`. Two
you may want to look at now:

- `online_artwork`, `online_info`, `online_genres`, `artist_news`: Hearth looks up covers,
  artist pictures, genres and background information online (MusicBrainz, Cover Art Archive,
  Wikidata, Wikipedia). Set them to `false` if you'd rather it didn't send album and artist
  names anywhere.
- `upnp`, `mpd`, `cast`: Hearth finds Sonos and other UPnP speakers, MPD players and Google
  Cast devices on your network by itself. Switch off what you don't have.

## Accounts

The setup creates the first admin. If you skipped that, Hearth stays open to everyone on your
network until someone creates an account in **Settings → Users and roles**. With accounts:

- people log in with their own name and password (or, with [FreeIPA](users.md#freeipa), with
  their FreeIPA account; browsers on computers of the domain log in by themselves);
- visitors on the home network can still listen as guests (you can switch that off);
- bridges and the Android app keep working without logging in from the home network.

[Users and roles](users.md) has the details. If you only want to keep strangers out and don't
need accounts, set an `access_key` instead.

## Play something

1. Pick a zone with the zone button at the bottom right. Each speaker starts as its own zone.
2. Open an album and press **Play**, or hover over a cover and press its play button.
3. Use the player bar for pause, skip, seek and volume. Click the cover in the player bar for
   Now Playing.

[Playback](playback.md) and [Zones and grouping](zones.md) explain the rest.

## Add more speakers

- **Sonos, UPnP/DLNA, MPD and Google Cast** speakers appear by themselves when they are on the
  same network ([speakers](speakers.md)).
- **Any other Linux machine** with a sound card becomes a Hearth speaker with
  [`hearth-bridge`](bridges.md).
- **A Raspberry Pi** becomes one by flashing the [Hearth Pi image](pi-image.md).
- **Phones** play along with the [Android app](android.md); any browser can play as
  "This Browser" ([speakers](speakers.md#browsers)).
- **Snapcast clients** can join once you switch on the Snapcast server
  ([speakers](speakers.md#snapcast-clients)).

## HTTPS (optional)

Browsers allow some audio features only on https pages. Hearth needs them when a browser plays
as a speaker ("This Browser"). Add an HTTPS listener next to the plain one: `HEARTH_HTTPS_LISTEN=0.0.0.0:9443` in the
compose file (or `/etc/default/hearth` for the archives), or in `hearth.toml`:

```toml
https_listen = "0.0.0.0:9443"
```

Plain HTTP keeps running, because Sonos, Cast and MPD players fetch their audio over it.

- **Without `tls_cert`/`tls_key`**, Hearth makes a self-signed certificate in `tls/` in the data folder. It is valid for the host name, `<host>.local`, `localhost` and the LAN
  address, and is renewed when those change or 30 days before it expires. Browsers warn once;
  confirm it.
- **Without warnings:** make a certificate with [mkcert](https://github.com/FiloSottile/mkcert),
  whose local certificate authority your browsers then trust:
  `mkcert -install && mkcert myhost myhost.local 192.168.1.10`, and set `tls_cert` and
  `tls_key` to the two files. Other devices need the mkcert authority installed too.

## Updating

- **Docker:** `docker compose pull && docker compose up -d`.
- **Release archives:** unpack the newer archive and run its `install.sh` again.
- **From source:** `git pull`, `cargo build --release`, restart.

Your data and settings stay. The database is upgraded on start; web files are fetched again on
the next page load, so browsers don't need a forced reload. To update bridges from the server,
see [bridges](bridges.md#updates). [Versions and releases](releases.md) explains the version
numbers.

## Building from source

For development, or a machine the archives don't cover. You need:
- **Rust 1.85 or newer** (edition 2024), from [rustup](https://rustup.rs) or your distribution;
- **ALSA development files and pkg-config**, for sound cards. Debian/Ubuntu:
  `sudo apt install build-essential pkg-config libasound2-dev`; Fedora:
  `sudo dnf install alsa-lib-devel pkgconf`; Gentoo: `media-libs/alsa-lib`.

```sh
git clone https://github.com/RomanoZumbe/Hearth.git
cd Hearth
cargo build --release
./target/release/hearth                  # data in ./data; reads ./hearth.toml if there is one
./target/release/hearth -c /etc/hearth/hearth.toml
./target/release/hearth --list-outputs   # the sound cards and network speakers it finds
```

This builds two programs in `target/release/`:
- `hearth`: the server, which also serves the web app from the `web/` folder;
- `hearth-bridge`: the program for other machines with speakers ([bridges](bridges.md)).

`hearth.example.toml` lists every option. `tools/build_release.sh` makes a release archive
from your build, and `docker build .` an image ([installing](install.md#building-the-image-yourself)).

Optional programs that Hearth uses when they are installed (the Docker image already has them):

| Program | Package (Debian) | What for |
|---|---|---|
| `pw-record` or `parec` | `pipewire-bin` / `pulseaudio-utils` | Offering the server's own system sound as a [live input](inputs.md) |
| `wpctl` or `pactl` | `wireplumber` / `pulseaudio-utils` | Using the system volume for the default sound device |
| `fpcalc` | `libchromaprint-tools` | Recognising music on line inputs with AcoustID ([inputs](inputs.md#acoustid)) |
| `cd-info`, `cd-paranoia` | `libcdio-utils`, `cd-paranoia` | [Ripping CDs](recording-and-ripping.md#ripping-cds) |

### As a user service

`contrib/systemd/install.sh` installs systemd **user** services for a source build:

```sh
contrib/systemd/install.sh                        # the server, with ./hearth.toml
contrib/systemd/install.sh server /path/to.toml   # the server, with another config
systemctl --user enable --now hearth
loginctl enable-linger "$USER"                    # start at boot without logging in

contrib/systemd/install.sh bridge "--name Kitchen"   # a bridge, on another machine
systemctl --user enable --now hearth-bridge
```
