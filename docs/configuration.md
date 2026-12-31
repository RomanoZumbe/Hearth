# Configuration

**A config file is optional.** Without one, Hearth starts with the defaults, keeps its data
in `./data`, and the web app's [setup](#first-run-setup) asks for your music folders. When
you want one, Hearth reads a TOML file at start:
- the file given with `-c`/`--config`, which must exist;
- else `$HEARTH_CONFIG`;
- else `hearth.toml` in the current folder;
- else `$HEARTH_DATA/hearth.toml`.

`hearth.example.toml` is a commented starting point. Relative paths are relative to the folder
Hearth is started in.

Most day-to-day choices are made in the web app's [Settings](settings.md) and saved in the
database. The file holds what the server needs before it starts: folders, ports, and which
kinds of devices to look for.

```sh
hearth                             # no file needed: defaults, ./data, set up in the web app
hearth -c /path/to/hearth.toml     # another config file
hearth --list-outputs              # list the sound cards and speakers found, then exit
hearth --scan-only                 # scan the library, print counts, then exit
```

At start, Hearth logs which file and which variables it used. It also logs where to open the
web app: `Open http://192.168.1.20:9330 to set up Hearth` on a fresh server.

## Environment variables

They override the file. That's handy for Docker and service files.

| Variable | What it does |
|---|---|
| `HEARTH_DATA` | The data folder: the database, caches, certificates, plugin data. Default `./data` when there's no config file; with a file, its `database` setting, else `hearth.db` in the current folder. |
| `HEARTH_MUSIC` | Music folders, separated by `:`, e.g. `/music:/mnt/nas/music`. More can be added in the web app. |
| `HEARTH_PORT` | The web app's port (default 9330). |
| `HEARTH_NAME` | The server's name. |
| `HEARTH_PLUGINS` | The plugins folder. |
| `HEARTH_CONFIG` | The config file to read. |
| `HEARTH_BROWSE_ROOTS` | The folders the setup's folder browser may show, separated by `:` (default `/`). The Docker image says `/music`. |
| `HEARTH_<KEY>` | **Any key below**, e.g. `HEARTH_LOCAL_OUTPUTS=false`, `HEARTH_NULL_OUTPUTS=2`, `HEARTH_UPNP_DEVICES=["http://10.0.5.20:1400/xml/device_description.xml"]`. The value is read as TOML, or taken as text when it isn't valid TOML. |

## First-run setup

On a fresh server (no setup finished, no music, and no config file with `music_dirs`), the web
app opens **Set up Hearth** for admins:
1. **Admin account:** create one, or keep Hearth open for everyone on your network.
2. **Music:** pick folders with a browser of the server's folders.
3. **Name:** the server's name.
4. **Speakers:** the speakers found so far, listed by name. Nothing plays.
5. **Phones & apps:** the address to open, https, the Android app, Home Assistant.
6. **Done:** the library scan is already running.

"Skip setup" closes it, and **Settings → About and updates** opens it again. Music folders are managed
later in **Settings → Music folders**:
- **Folders added there** are kept in the database.
- **Folders from the config file or `HEARTH_MUSIC`** are marked "from the config" and changed
  there.

Adding or removing a folder starts a scan; a removed folder's tracks leave the library, and the
files stay. A folder added in the web app is watched for changes from the next start; until
then the periodic rescan covers it.

## Server and web app

| Option | Default | What it does |
|---|---|---|
| `listen` | `"0.0.0.0:9330"` | Address and port of the web app and API (plain HTTP). |
| `https_listen` | – | Also serve over HTTPS, e.g. `"0.0.0.0:9443"`. Plain HTTP stays on, because network speakers fetch their audio over it. See [HTTPS](getting-started.md#https-optional). |
| `tls_cert`, `tls_key` | – | Certificate and key (PEM files) for HTTPS. Without them Hearth makes a self-signed certificate in `tls/` next to the database. |
| `name` | `"Hearth"` | The server's name, shown in the app and announced to devices. |
| `web_root` | `"web"` | Folder with the web app's files. |
| `mdns_announce` | `true` | Announce Hearth on the network (mDNS `_hearth._tcp`), so apps such as [Home Assistant](home-assistant.md)'s integration find it by themselves. |
| `plugins_dir` | `"plugins"` | Folder with [plugins](plugins.md), one folder per plugin named by its id. Uploaded plugins are unpacked here. |
| `themes_dir` | `"themes"` | Folder with UI themes and wave themes ([appearance](appearance.md)). Themes made in the app are saved here as `custom-…`. |
| `update_check` | `true` | Look for new Hearth versions once a day (GitHub's releases list; nothing else is sent) and take this version's bridge builds from its release. `false` (or `HEARTH_UPDATE_CHECK=false`): never asked, and it can't be switched on in Settings → About and updates ([update notice](releases.md#update-notice)). |
| `release_api` | `"https://api.github.com/repos/RomanoZumbe/Hearth"` | Where releases are asked for. Tests point it at a fake. |
| `install_type` | detected | How this server was installed, for the update steps: `docker`, `archive`, `pi` or `source`. The Docker image, the release archive's start script and the Pi image set it (`HEARTH_INSTALL_TYPE`). |

## Library

| Option | Default | What it does |
|---|---|---|
| `music_dirs` | – | Your music folders, e.g. `["/home/you/Music", "/mnt/nas/music"]`. More can be added in Settings → Music folders. Imports from Review go to the folder chosen in Settings → Recording and ripping (the first writable one when none is chosen). |
| `database` | `"hearth.db"` (`data/hearth.db` without a config file) | The SQLite database: library, settings, history, accounts. |
| `rescan_minutes` | `60` | Rescan every this many minutes. Local folders are also watched for changes (inotify, 5 s delay); network shares don't report changes, so they need the periodic rescan. `0` switches it off. |
| `audio_analysis` | `true` | Analyse every track once in the background (about 0.5 s per track): waveform seek bar, loudness, peaks, silence, and measured ReplayGain for files without ReplayGain tags. |
| `staging_dir` | `staging` next to the database | Where recordings and rips wait in [Review](recording-and-ripping.md) before they are imported. |

> **Network shares:** a music folder that can't be read when a scan runs (a share that isn't
> mounted, a stale NFS mount, a folder that is suddenly empty or doesn't answer within 10 s)
> keeps its tracks; the scan reports it as unavailable and picks it up again once it's back.
> Only files that are really gone are removed.

## Online lookups

Each of these sends album or artist names to the services named. Switch off what you don't
want.

| Option | Default | What it does |
|---|---|---|
| `online_artwork` | `true` | Download missing album covers and artist pictures (MusicBrainz, Cover Art Archive, Wikidata, Wikimedia Commons). |
| `online_info` | `true` | Album and artist information in the detail panels (MusicBrainz, Wikidata, Wikipedia), fetched when a panel is opened. |
| `artist_news` | `true` | The artist panel's News tab (a Google News search). |
| `online_genres` | `true` | Genres for albums whose files have none, from MusicBrainz (about one request per second in the background). They become tags in the Genre category. |
| `metadata_contact` | – | A contact address sent to MusicBrainz in the User-Agent, as MusicBrainz recommends. Optional. |

## Announcements

Home Assistant's TTS and "announce" (and `POST /api/zones/{id}/announce`) play a message on a
zone: the music ducks (−20 dB by default) or pauses, the announcement plays, the music comes
back. A zone that plays nothing plays it alone. Speakers whose volume Hearth sets in software
play it at the announcement volume; speakers with their own volume (Sonos, MPD, Cast, a
bridge's hardware volume) can only play it quieter than they're set: Hearth never turns a
device up for an announcement. Announcements are never recorded and never count as plays.

| Option | Default | What it does |
|---|---|---|
| `announce_max_volume` | `60` | The loudest an announcement may play (0–100, the volume slider's scale). |
| `announce_allow_public` | `false` | Allow announcements from addresses outside this machine and the local network. |

## Devices on this machine

| Option | Default | What it does |
|---|---|---|
| `local_outputs` | `true` | Offer this machine's sound cards: the shared system output plus each `hw:` device (exclusive, bit-perfect). |
| `all_alsa_devices` | `false` | Also list ALSA aliases (plughw, front, surround…). |
| `capture` | `true` | Offer this machine's system sound (what plays on its default output) as a [live input](inputs.md). Needs `pw-record` or `parec`. Audio is only captured while a zone plays it. |
| `inputs` | `true` | Offer this machine's audio inputs (line in, microphones, USB ADCs). Each is off until you switch it on in Settings → Speakers. |
| `null_outputs` | `0` | This many silent virtual outputs, for trying out zones and grouping. |

## Network speakers

| Option | Default | What it does |
|---|---|---|
| `upnp` | `true` | Find UPnP/DLNA renderers and Sonos speakers (SSDP). |
| `upnp_allow` | `[]` | Only use UPnP/Sonos devices at these addresses (empty: all). |
| `upnp_devices` | `[]` | Device description URLs to add without discovery, e.g. a speaker on another subnet: `"http://10.0.5.20:1400/xml/device_description.xml"`. |
| `mpd` | `true` | Find MPD players (mDNS `_mpd._tcp`). |
| `mpd_hosts` | `[]` | MPD players that don't announce themselves: `"host"`, `"host:port"` or `"password@host:port"`. |
| `cast` | `true` | Find Google Cast devices (mDNS `_googlecast._tcp`). |
| `cast_devices` | `[]` | Cast devices mDNS doesn't reach: `"host"` or `"host:port"`. |
| `snapcast` | `false` | Run a Snapcast server so Snapcast clients become synced speakers. Settings → Speakers can switch it too, and that choice wins. |
| `snapcast_port` | `1704` | Port for Snapcast clients. |
| `snapcast_announce` | `true` | Announce the Snapcast server over mDNS (`_snapcast._tcp`), so clients find it without an address. |

## Spotify devices

Speakers picked in Settings → Streaming and radio → Spotify appear in the Spotify app
([streaming](streaming-and-radio.md#tidal-and-spotify)). Each runs Spotify's player in a hidden
browser whose sound Hearth captures. That browser needs Google's Widevine (Chrome has it, the
free Chromium of most distributions doesn't), which Hearth can't ship; in Docker, build the
Spotify image yourself ([install](install.md#spotify-devices)).

| Option | Default | What it does |
|---|---|---|
| `spotify_browser` | Chromium headless | How a device's browser starts (run with `sh -c`). `{url}`, `{profile}`, `{sink}` and `{alsa}` are filled in. For a virtual display: `xvfb-run -a chromium … {url}`. |
| `spotify_audio` | `"pulse"` | `"pulse"`: a PipeWire/PulseAudio null sink per device, captured from its monitor. `"alsa-loopback"`: the `snd-aloop` kernel module (device N plays to `hw:Loopback,0,N`), for systems without PipeWire or PulseAudio. |
| `spotify_capture` | `parec` / `arecord` | The command that captures a device's sound (raw 16-bit stereo 48 kHz on stdout); `{sink}` and `{alsa}` are filled in. |
| `spotify_pactl` | `"pactl"` | The `pactl` that makes and removes the null sinks. |

## Bridges, phones and browsers

| Option | Default | What it does |
|---|---|---|
| `endpoint_port` | `9331` | TCP port for [bridges](bridges.md), the Android app and browser speakers. Discovery answers on UDP 9332. `0` switches both off. |
| `lead_ms` | `400` | Time from decoding to playing for Hearth's own outputs: their "Balanced" buffer. Each speaker can choose another in Settings → Speakers ([buffer per speaker](speakers.md#buffer-per-speaker)). |
| `network_buffer_ms` | `8000` | The "Balanced" buffer of network speakers (Sonos/UPnP, MPD, Cast): this much audio ahead, so their own buffers ride out Wi-Fi stalls. EQ changes on them are heard this much later. |
| `browser_buffer_ms` | `3000` | The "Balanced" buffer of browsers, so a background tab doesn't run dry. |
| `bridge_builds` | `"target/bridge-builds"` | Folder with bridge builds offered as updates ([bridges](bridges.md#updates)). A release server fills it from its release; otherwise `tools/publish_bridge.sh`. |
| `app_dir` | `"android/app/build/outputs/apk/debug"` | Folder with the Android APK the app's update check offers ([Android app](android.md)). |
| `away_service` | (none) | Address (https) of a [homenet pairing service](android.md#own-access-from-a-pairing-service) in your home network. The Android app then gets its own WireGuard access there instead of importing a configuration. |

## Access

| Option | Default | What it does |
|---|---|---|
| `access_key` | – | A shared key for the web app, the API and devices. Browsers ask once and keep a cookie; bridges and other endpoints use `--key` or `HEARTH_KEY`. Without accounts this keeps strangers out. With accounts, the key only serves devices. |
| `guest_networks` | private ranges and this machine | Networks guests, the PIN login and devices without a token may come from, e.g. `["192.168.178.0/24", "127.0.0.0/8"]`. See [users](users.md). |
| `ipa_url` | – | FreeIPA: people log in with their FreeIPA password, e.g. `"ldaps://ipa.home.lan"`. See [users](users.md#freeipa). |
| `ipa_ca` | public roots | FreeIPA's CA certificate (PEM) for LDAPS, e.g. `"/etc/ipa/ca.crt"`. |
| `ipa_base` | from `ipa_url` | The directory's base, e.g. `"dc=home,dc=lan"`. |
| `ipa_users_group`, `ipa_admins_group` | `hearth-users`, `hearth-admins` | FreeIPA groups: who may log in, who is an admin. |
| `ipa_realm` | the base in capitals | The Kerberos realm (`HOME.LAN`). |
| `ipa_keytab` | – | Keytab of Hearth's service principal: single sign-on in the browser and the hourly group check. |
| `ipa_principal` | `HTTP/hearth.<domain>` | The keytab's principal, e.g. `"HTTP/hearth.home.lan"`. |
| `ipa_sso` | `true` | Single sign-on when a keytab is set. |

## Environment variables

For special setups and testing:

| Variable | What it does |
|---|---|
| `HEARTH_CAPTURE_CMD` | Replaces the system-sound capture command. It must write raw s16le, 48 kHz stereo to stdout, e.g. to record one particular PipeWire sink. |
| `HEARTH_CD_DEVICES` | CD drives to watch instead of `/dev/sr*` (empty: none). |
| `HEARTH_OUTPUT_PERIOD_MS` | Sound cards (server and bridges, Linux): the card's period in ms; the card buffers two periods. Default `20` (a 40 ms buffer); `0` leaves it to the driver (often ~10 ms, which runs dry on a busy Raspberry Pi). |
| `HEARTH_FAKE_DEVICES` | A JSON file of virtual sound cards and inputs that replace the real ones (tests). |
| `RUST_LOG` | Log detail, e.g. `RUST_LOG=hearth=debug`. |

## A complete example

```toml
listen = "0.0.0.0:9330"
https_listen = "0.0.0.0:9443"
name = "Living Room Hearth"
music_dirs = ["/srv/music", "/mnt/nas/music"]
database = "/var/lib/hearth/hearth.db"

rescan_minutes = 120
online_artwork = true
online_info = true
artist_news = false
online_genres = true

local_outputs = true
capture = false
inputs = true

upnp = true
mpd = false
cast = false
snapcast = true

guest_networks = ["192.168.1.0/24"]
```
