# Android app

The Android app shows Hearth's web app and adds what a website can't do on a phone. It lives
in [`android/`](../android/) as a standalone Gradle project.

## What it does

- **Media controls for the selected zone:** in the notification, the lock screen and the
  quick-settings player (title, artist, cover, play/pause, previous/next, seek). The **volume
  keys** change the zone's volume, also with the app in the background where the phone
  supports it.
- **Quick-settings tile and home-screen widget** for the selected zone.
- **The phone as a speaker** (App tab → *Use this phone as a speaker*): the phone becomes a
  zone and plays in sync with your other speakers. It asks for at most 48 kHz, gets lossless
  FLAC, goes quiet during calls, and shows a notification while it's available.
- **Share the phone's audio** (App tab → *Share this phone's audio*): what music and video apps
  play shows up under **Inputs** as "*phone* system audio", so any zone can play it. Android
  asks for permission each time a zone starts playing it. With notification access allowed,
  the app also reports what's playing (title, artist, cover).
- **Speaker calibration** (App tab → *Speaker calibration* → *Measure*): hold the phone near a
  speaker; the server plays five chirps, the phone times them, and Hearth stores the speaker's
  delay so mixed groups play together ([zones](zones.md#calibrating-with-a-phone)).
- **Measuring speakers** with the Room correction plugin (Settings → Room correction, and
  matching a Sonos stereo pair's sides): the app records with the phone's microphone itself,
  unprocessed, so it works without HTTPS ([measuring](room-correction.md#measuring)).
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
