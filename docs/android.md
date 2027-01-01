# Android app

The Android app shows Hearth's web app and adds what a website can't do on a phone. It lives
in [`android/`](../android/) as a standalone Gradle project.

## What it does

- **Media controls for the selected zone:** in the notification, the lock screen and the
  quick-settings player (title, artist, cover, play/pause, previous/next, seek). The **volume
  keys** change the zone's volume, also with the app in the background where the phone
  supports it.
- **Quick-settings tile and home-screen widget** for the selected zone.
- **How the phone plays** (Settings → This device → *How this phone plays*): as a **speaker in a room** (a
  zone of the server) or with its **own player** (on the go, offline music). One or the other,
  never both: choosing one stops the other.
- **The phone as a speaker** (speaker mode, Settings → This device → *Use this phone as a speaker*): the phone becomes a
  zone and plays in sync with your other speakers. It asks for at most 48 kHz, gets lossless
  FLAC, goes quiet during calls, and shows a notification while it's available.
- **Share the phone's audio** (Settings → This device → *Share this phone's audio*): what music and video apps
  play shows up under **Inputs** as "*phone* system audio", so any zone can play it. Android
  asks for permission each time a zone starts playing it. With notification access allowed,
  the app also reports what's playing (title, artist, cover).
- **Speaker calibration** (Settings → This device → *Speaker calibration* → *Measure*): hold the phone near a
  speaker; the server plays five chirps, the phone times them, and Hearth stores the speaker's
  delay so mixed groups play together ([zones](zones.md#calibrating-with-a-phone)).
- **Measuring speakers** with the Room correction plugin (Settings → Room correction, and
  matching a Sonos stereo pair's sides): the app records with the phone's microphone itself,
  unprocessed, so it works without HTTPS ([measuring](room-correction.md#measuring)).
- **Playing on the phone itself** (own player: *This phone* in the player bar, or *Play on
  phone* on an album, a playlist or picked tracks): for listening on the go over a VPN or mobile data. The phone fetches the original files and
  plays them alone (not in sync with your rooms); the playing track and the next ones are
  loaded completely ahead, so dead spots pass unheard. See
  [playing on the phone](#playing-on-the-phone-and-offline-music).
- **Offline music** (*Keep offline* on an album or playlist): downloaded to the phone, played
  without the server. When Hearth can't be reached, the app opens its offline list by itself.
- **Access from away** (Settings → This device → *Access from away*): on mobile data or
  another Wi-Fi, the app reaches your Hearth through a WireGuard connection of your router
  (e.g. the FRITZ!Box), for the app only; at home it connects directly. See
  [access from away](#access-from-away).
- **Updates:** once a day the app asks the server whether a newer APK is available (from the
  server's `app_dir`) and offers to install it. Settings → This device → *Check for updates* asks right
  away.

Inside the app, Hearth's Settings get an **App** tab for these switches and for changing the
server.

## Installing

Download `hearth-<version>.apk` from the
[releases page](https://github.com/RomanoZumbe/Hearth/releases), copy it to the phone and open
it (allow installing from that source). Release candidates may carry a debug build
(`…-debug.apk`); moving between a debug and a signed build means uninstalling the app first.
Put the APK in the server's `app_dir` and the app's update check finds new versions there.

### Building it yourself

Build the APK (needs the Android SDK with platform 35 and build-tools 35, JDK 17, and for
the built-in WireGuard Go 1.26 or newer and an Android NDK; the
Gradle wrapper brings its own Gradle):

```sh
cd android
export ANDROID_HOME=$HOME/Android/Sdk
./gradlew assembleDebug
# → app/build/outputs/apk/debug/app-debug.apk
```

Copy `app-debug.apk` to the phone and open it (allow installing from that source), or with USB
debugging: `adb install -r app/build/outputs/apk/debug/app-debug.apk`.

Point the server's `app_dir` at the APK's folder (the default already is) and the app's update
check finds new builds there.

## First start

The app searches the network for Hearth servers. If it finds none (another subnet, guest
Wi-Fi), enter the address, e.g. `192.168.1.10:9330`. Log in like in a browser; the app then
gets a device token of its own for its speaker and audio sharing.

## Playing on the phone and offline music

This needs the app's own player (Settings → This device → *How this phone plays* → *Own player*, the default
unless the phone was already a speaker). As a speaker zone the phone doesn't play on its own,
and with its own player it isn't a speaker zone: the two never run at the same time.

**This phone** is then in the zone picker of the player bar, first, like a room. With it picked,
the player bar works on the phone: Play on an album, a playlist or picked tracks plays them on
the phone itself, in their original quality; play/pause, next, previous, seeking, shuffle and
repeat control it; where a zone shows its format, the bar says how many next tracks are already
loaded, or *Waiting for the connection…* while the network is gone (it carries on by itself when
it's back). The queue page shows the phone's queue (tap a track to play it, × removes it). Pick
a room in the zone picker to control the rooms again; the phone keeps playing.

While a room is picked, albums and playlists also have **Play on phone** (and picked tracks
**On phone**): it plays them on the phone and picks *This phone*. The notification, lock screen
and headset buttons control the phone's player while it has a queue; *Stop and clear* on its
queue page gives them back to the zone selected in Hearth.

Albums and playlists also get **Keep offline**:

- It downloads the album or playlist into the app's storage. The button shows how
  far it is (*Offline 3/12*), then *Offline*; tap it again to remove the copy. A playlist is
  brought up to date (new tracks, changed files) whenever the server can be reached. Downloads
  run in the background with a notification and resume where they stopped.
- **Without the server** (with its own player), the app opens **Offline music**: the kept albums and playlists with
  their covers; a tap plays them, with a small player at the bottom. *Back to Hearth* tries
  the server again.
- What the phone plays goes into your **history** (as played on the phone, with its name), also
  when it played offline: those plays are sent when the server is back.

Settings → This device:

- **Load ahead:** how many next tracks are loaded completely (3 by default; the playing one
  always). **Cache:** the space for that (1 GB by default; the least recently played goes first;
  a new size applies when the app starts again). *Empty cache* frees it.
- **Download only on Wi-Fi** (on by default): on mobile data, downloads wait.
- The kept items with their size, and *Remove all*.

Only music from your library plays on the phone (not radio or streaming services). On a server
with accounts the app gets a token of its own for the person logged in (listed under your
sessions as *Hearth app on …*), so downloads keep working while the web login is far away.

## Access from away

The app has WireGuard built in, for its own connections only: no VPN for the whole phone (no VPN
key in the status bar, no VPN permission), and other VPN apps keep working. At home it connects
directly as always; elsewhere it goes through a WireGuard server at home, usually the router's. Everything works
the same way through it: the web interface, the media controls, playing on the phone with its
read-ahead and cache, downloads, the history, even the phone as a speaker (with more delay).

**Set it up** (once per phone):

1. In the FRITZ!Box: **Internet → Permit Access → VPN (WireGuard) → Add connection →
   Connect a single device** (German interface: *Internet → Freigaben → VPN (WireGuard) →
   Verbindung hinzufügen → Einzelnes Gerät verbinden*), named e.g. "Hearth phone". The FRITZ!Box
   shows a QR code and offers the settings file (`wg_config.conf`). If it asks whether all
   traffic should go through the tunnel, either is fine: Hearth only sends its own connections.
   Other WireGuard servers work too (a standard `.conf` with one `[Peer]`).
2. In the app: **Settings → This device → Access from away → Set up…** (also on the *Can't reach
   Hearth* page and on the first-start page), then **Scan QR code** (Google's scanner opens; Hearth
   doesn't get the camera permission), **Open a .conf file** or **Paste text**. The screen then
   shows the server's address and the phone's tunnel address, never the keys.

### Own access from a pairing service

With a WireGuard server of your own and a pairing service next to it (`away_service` in the
[configuration](configuration.md)), nothing has to be made or imported by hand:

1. At home, open **Settings → This device → Access from away → Set up…** and tap **Set up**.
2. The browser opens. Log in, check that it shows the same number as the app, and allow it.
3. Go back to the app: the screen shows the connection. It also gets there by itself when Android
   closed it meanwhile.

The phone makes its own key and only sends the public half. *Set up again* replaces the access,
*Remove* deletes it on the service too (at home; away from home, delete it on the service's page).
After *Set up* the app changes to the address the access reaches (once it has checked that the same
Hearth answers there) and keeps you logged in; if it can't, the screen says so:

- **The access names the server** (`hosts`, e.g. `{"hearth.example.org": "192.168.1.10"}`): the app uses
  `https://hearth.example.org` from then on, at home and away. A reverse proxy with a valid certificate has to
  answer there on port 443. The sound for the phone as a speaker still goes to port 9331 of the same address,
  without TLS; away from home the tunnel encrypts it.
- **It names none:** the app uses `http://<server's IP>:9330`, at home too. The name of a reverse proxy can't be
  looked up through such an access.

The service is any web server with these three calls, all JSON:

| Call | Answer |
|---|---|
| `POST /api/v1/requests` `{"app": "hearth", "device", "public_key"}` | `id`, `secret`, `code` (the number), `url` (page to allow it) |
| `GET /api/v1/requests/<id>` with `Authorization: Bearer <secret>` | `state`: `pending`, `denied` or `approved` with `config` (`address`, `dns`, `mtu`, `hosts`, `server_public_key`, `endpoint`, `allowed_ips`) |
| `DELETE /api/v1/peers/<id>` with the same header | gives the access back |

### One connection per app

**Give Hearth its own connection.** Each app with built-in WireGuard needs a connection of its
own in the router: one key pair can only be in use once, so Hearth, another app with the same
feature (e.g. Haven) and the phone's WireGuard app each get their own entry. Name them so you
know which is which; removing one doesn't affect the others.
What a shared connection looks like: whichever app connects last takes the session over, and
the other one stops getting answers. Hearth may stay *Offline* while Haven is connected, or
both apps drop out every few minutes when you use them away at the same time. It can seem to
work while the other app is idle. Fix: create a second connection, then *Remove* the old one
in *Access from away* and import the new one.

### How it works

**How it decides:** when the app starts, when the phone changes networks and when a connection
fails, it asks the server directly (for about 1.5 s) and checks that the answer comes from *your*
Hearth (the server's id from `/api/status`, learned when you set up the server). If it does:
*Direct*. If not (another network, or a different server answers at that address): it starts
the tunnel and asks through it: *Through WireGuard*. If that fails too: *Offline*, and it tries
again by itself (after 15 s, then less often). On mobile data the tunnel starts while the direct
check runs. The state shows under Settings → This device and on the *Access from away* screen.

**Switching paths:** when you leave home or come back while the phone plays, the player picks up
at its position on the other path, read-ahead goes on where it stopped, downloads that stopped
resume and plays kept while offline are sent. When the server can't be reached at all, the app
opens the offline music as before.

**Rooms at home:** while the app goes through WireGuard (or reaches the server over mobile data
or another VPN, e.g. the phone's own WireGuard app), picking a room (zone) or starting music
in one first asks *You're not at home*: **Cancel**, **Play on this phone** (with the phone's own
player) or **Play in *room***. The answer holds for that room until the phone is home again. Only
starting asks (Play, an album, a station, a mix, a plugin's radio, moving a queue there); pausing, volume and skipping in a
room that already plays don't. *This phone*, and in speaker mode the phone's own zone, never ask.
The app's notification, widget and Quick Settings tile don't ask either.

**Options** on the *Access from away* screen:

- *Use WireGuard*: **Automatic** (direct at home, through WireGuard otherwise), **Always** (also
  at home, for trying it out) or **Off** (direct only).
- *Disconnect after* 2, 5, 10 or 30 minutes unused (5 by default): saves battery; the next
  request connects again within a second or two.
- *DNS through WireGuard*: only needed when the server's address is a name; empty uses the DNS
  server from the configuration, or enter e.g. your Pi-hole's address.
- *Download only on Wi-Fi* keeps judging the phone's real network: mobile data stays mobile data
  through WireGuard.

**Security:** the keys are encrypted with a key in the phone's keystore, stored where backups
don't reach, never logged and never sent to the server. Hearth's connections enter the tunnel
through a local door with a password that changes with every tunnel; the web interface's door
(the WebView can't use a password) only lets connections to the Hearth server's web port
through, nothing else at home. *Remove* deletes the keys; delete the connection in the router too.

**Limits:** the app plays the original files also when away (no lower quality to choose:
Hearth doesn't transcode for the phone); the tunnel's speed is your home upload. Installing an
update from the server's update offer opens the browser, which doesn't use the app's tunnel: do
that at home. The QR scanner needs Google Play services; without them use the file or paste the
text. The app gets about 7 MB bigger (WireGuard for arm64 and x86_64).

## Limits

- **Headset and Bluetooth media buttons** only reach an app that plays on the phone itself, so
  they work while the phone is a playing speaker, not for remote zones.
- **Volume keys in the background** for remote zones depend on the phone; with the app open
  they always work.
- **Bluetooth headphones** add delay Android only partly reports; sync with other rooms is
  approximate there. The phone's speaker and wired headphones keep tight sync.
- **Sharing phone audio:** apps can refuse to be recorded (many DRM video apps do); calls are
  never captured; expect about a second of delay plus the speaker's own buffer.
- When the selected zone is stopped and the app is closed, Android removes the controls; open
  the app to bring them back.
- **Calibration** measures the delay to where the phone is (about 3 ms per metre of distance).
  Echoey rooms can make it fail; it then asks you to try closer.

More technical detail (protocol, testing in the emulator) is in
[`android/README.md`](../android/README.md).
