# Getting started

This page takes you from the source code to music playing: build Hearth, point it at your
music, open the web app and create the first account.

## What you need

- **A Linux machine for the server.** It can be a desktop, a home server or a Raspberry Pi 4/5
  (see [Raspberry Pi image](pi-image.md) for a ready-made card). It doesn't need speakers:
  Sonos, MPD players, Snapcast clients and other machines running the
  [bridge](bridges.md) can do the playing.
- **Rust 1.85 or newer** (edition 2024), from [rustup](https://rustup.rs) or your distribution.
- **ALSA development files and pkg-config**, for sound cards. Debian/Ubuntu:
  `sudo apt install build-essential pkg-config libasound2-dev`; Fedora:
  `sudo dnf install alsa-lib-devel pkgconf`; Gentoo: `media-libs/alsa-lib`.
- **Your music** as files in folders: FLAC, MP3, AAC/ALAC (M4A), Ogg Vorbis, Opus, WAV, AIFF,
  WavPack or APE. A network share (NFS or SMB) mounted on the server works too.

Optional programs that Hearth uses when they are installed:

| Program | Package (Debian) | What for |
|---|---|---|
| `pw-record` or `parec` | `pipewire-bin` / `pulseaudio-utils` | Offering the server's own system sound as a [live input](inputs.md) |
| `wpctl` or `pactl` | `wireplumber` / `pulseaudio-utils` | Using the system volume for the default sound device |
| `fpcalc` | `libchromaprint-tools` | Recognising music on line inputs with AcoustID ([inputs](inputs.md#acoustid)) |
| `cd-info`, `cd-paranoia` | `libcdio-utils`, `cd-paranoia` | [Ripping CDs](recording-and-ripping.md#ripping-cds) |

## Build

```sh
git clone https://github.com/RomanoZumbe/Hearth.git
cd Hearth
cargo build --release
```

This builds two programs in `target/release/`:

- `hearth`: the server, which also serves the web app from the `web/` folder.
- `hearth-bridge`: the program for other machines with speakers ([bridges](bridges.md)).

## Configure

Copy the example configuration and set your music folders:

```sh
cp hearth.example.toml hearth.toml
```

```toml
music_dirs = ["/home/you/Music", "/mnt/nas/music"]
```

Everything else has sensible defaults. [Configuration](configuration.md) explains every
option. Two you may want to look at now:

- `online_artwork`, `online_info`, `online_genres`, `artist_news`: Hearth looks up covers,
  artist pictures, genres and background information online (MusicBrainz, Cover Art Archive,
  Wikidata, Wikipedia). Set them to `false` if you'd rather it didn't send album and artist
  names anywhere.
- `upnp`, `mpd`, `cast`: Hearth finds Sonos and other UPnP speakers, MPD players and Google
  Cast devices on your network by itself. Switch off what you don't have.

To see which sound cards and network speakers Hearth finds:

```sh
./target/release/hearth --list-outputs
```

## Start

```sh
./target/release/hearth            # reads hearth.toml in the current folder
./target/release/hearth -c /etc/hearth/hearth.toml
```

The first start scans your music folders. A few thousand tracks take a minute or two. In the
background Hearth then analyses each track once (about half a second per track) for the
waveform seek bar and loudness.

Open **http://&lt;server&gt;:9330** in a browser, on any computer, tablet or phone on your
network.

![The albums view](images/albums.png)

## Create the first account

Until someone creates an account, Hearth is open to everyone on your network. To set up
accounts, go to **Settings → Users** and create the first admin. From then on:

- people log in with their own name and password;
- visitors on the home network can still listen as guests (you can switch that off);
- bridges and the Android app keep working without logging in from the home network.

[Users and roles](users.md) has the details. If you only want to keep strangers out and don't
need accounts, set an `access_key` in `hearth.toml` instead.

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

## Run it as a service

`contrib/systemd/install.sh` installs systemd **user** services:

```sh
contrib/systemd/install.sh                        # the server, with ./hearth.toml
contrib/systemd/install.sh server /path/to.toml   # the server, with another config
systemctl --user enable --now hearth

loginctl enable-linger "$USER"                    # start at boot without logging in
```

On another machine, for a bridge:

```sh
contrib/systemd/install.sh bridge "--name Kitchen"
systemctl --user enable --now hearth-bridge
```

## HTTPS (optional)

Browsers allow some audio features only on https pages. Hearth needs them when a browser plays
as a speaker ("This Browser"). Add an HTTPS listener next to the plain one:

```toml
https_listen = "0.0.0.0:9443"
```

Plain HTTP keeps running, because Sonos, Cast and MPD players fetch their audio over it.

- **Without `tls_cert`/`tls_key`**, Hearth makes a self-signed certificate in `tls/` next to
  the database. It is valid for the host name, `<host>.local`, `localhost` and the LAN
  address, and is renewed when those change or 30 days before it expires. Browsers warn once;
  confirm it.
- **Without warnings:** make a certificate with [mkcert](https://github.com/FiloSottile/mkcert),
  whose local certificate authority your browsers then trust:
  `mkcert -install && mkcert myhost myhost.local 192.168.1.10`, and set `tls_cert` and
  `tls_key` to the two files. Other devices need the mkcert authority installed too.

## Updating

```sh
git pull
cargo build --release
```

Then restart the server. The database is upgraded on start; web files are fetched again on the
next page load, so browsers don't need a forced reload. To update bridges from the server, see
[bridges](bridges.md#updates).
