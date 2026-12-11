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

Build the APK (needs the Android SDK with platform 35 and build-tools 35, and JDK 17; the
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
