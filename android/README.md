# Hearth for Android

A small companion app for a Hearth server on the local network. It shows Hearth's web
interface and adds what a website can't do on Android:

- **Media controls for the selected zone**: notification, quick-settings player and lock
  screen (title, artist, cover, play/pause, previous/next, seek), and the hardware volume keys
  change the zone's volume, also when the app is in the background. The zone is the one
  selected in the web interface (the page tells the app through `window.HearthApp`).
- **The phone as a speaker** (App tab → "Use this phone as a speaker"): the app becomes a Hearth
  endpoint and the phone shows up as a zone. It speaks the endpoint protocol (clock sync,
  timestamped PCM) and plays with AudioTrack, aligning to the server's play-at times with
  `getTimestamp()` like the Linux endpoint: errors over 20 ms are fixed at once, smaller drift
  one frame at a time. A notification shows while it is available ("Turn off" stops it). It
  asks the server for at most 48 kHz, takes audio focus (goes quiet during calls) and holds a
  Wi-Fi lock while running. `adb logcat -s HearthPlayer` shows a sync report every 10 s.
- Volume keys: for a zone played elsewhere they change that zone's volume (always while the app
  is open; in the background if the phone supports remote volume); for the phone's own zone
  they change the phone's volume.
- **Share the phone's audio** (App tab → "Share this phone's audio"): what music and video apps
  play shows up in Hearth under Radio → Live inputs as "<phone> system audio". When a zone
  plays it, the server asks the phone (HEP `CaptureStart`); the app shows Android's capture
  prompt (directly if open, otherwise via a notification), records with playback capture
  (Hearth's own playback excluded, so no feedback) and sends 16-bit PCM back (`CaptureData`).
  Recording and the capture session end when the zone stops. Works with the speaker switch off
  too (then the phone isn't listed as an output). The phone's own volume doesn't affect the
  shared level, so it can be turned down. Needs the microphone permission (Android requires it
  for playback capture).

- **Quick-settings tile and home-screen widget** for the selected zone (play/pause; the widget
  also shows the track and has previous/next).
- **Speaker calibration** (App tab → Speaker calibration → Measure): hold the phone near a
  speaker; the server plays five chirps, the microphone times them and Hearth stores that
  speaker's latency so mixed groups (Sonos, Cast, MPD with Hearth's own outputs) play together.
- **Update check**: once a day the app asks the server (`/api/app`) whether a newer APK is
  available (served from the server's `app_dir`) and offers to install it.
- **Access key**: if the server has one, the web login also unlocks the app's media controls,
  tile, widget and endpoint (the key is kept in the app's private storage).
- The endpoint receives FLAC (lossless 24-bit, decoded in `FlacDecoder.kt`).

- **Access from away** (in-app WireGuard, `AwayNet.kt`, `AwayActivity.kt`, module
  [`homenet/`](homenet/README.md)): the user imports the router's WireGuard connection (QR, file,
  paste); every connection to the server is routed through `HomeNet` (OkHttp `install()`:
  `PhoneCache.http` for the player, read-ahead, downloads and plays; `HearthClient` for the
  event stream and controls; the endpoint/calibration sockets via `socketFactory`/`dns`; the
  update check). The WebView can't take a socket factory: `androidx.webkit.ProxyController`
  gives it a proxy for the server's host only (reverse bypass) pointing at `LocalSocks`, a SOCKS
  door on 127.0.0.1 that connects to the server's web port (routed) and refuses anything else at
  home. Route changes call `PhonePlayback.retryNow()`, resume stopped downloads and send kept
  plays. Without a configuration nothing runs. Server identity: `/api/status`'s `id`
  (`Prefs.serverId`).

The app is self-contained in this folder. It talks to the server only over the existing HTTP
API, the WebSocket event stream and UDP discovery (`HEARTH-DISCOVER 2`, answered with JSON
that includes the web port).

## Build

Needs the Android SDK (platform 35, build-tools 35), JDK 17, and for the WireGuard module Go
(≥ 1.26) and an Android NDK (`sdkmanager "ndk;29.0.14206865"`; the build looks in
`$ANDROID_HOME/ndk`). The Gradle wrapper pins
Gradle 8.10.2, so a newer system Gradle doesn't matter.

```sh
export ANDROID_HOME=$HOME/Android/Sdk          # or put sdk.dir in local.properties
JAVA_HOME=/opt/openjdk-bin-17 ./gradlew assembleDebug
# → app/build/outputs/apk/debug/app-debug.apk
```

## Install on a phone

Copy `app-debug.apk` to the phone and open it (allow installing from that source), or with USB
debugging enabled: `adb install -r app/build/outputs/apk/debug/app-debug.apk`.

On first start the app searches the network for Hearth servers; if none is found (different
subnet, guest Wi-Fi, emulator), enter the address, e.g. `192.168.43.159:9330`.
Hearth's Settings get an **App** tab inside the app to change the server later.

## Limits

- **Headset/Bluetooth media buttons** are only delivered by Android to an app that plays audio
  on the phone itself: they work while the phone is a playing speaker, not for remote zones only.
- **Volume keys in the background** for remote zones depend on the phone (some manufacturers
  don't route them to remote media sessions); with the app open they always work.
- **Bluetooth headphones** add latency Android only partly reports, so sync with other rooms
  is approximate there; the phone speaker and wired headphones keep tight sync.
- **Sharing phone audio**: Android asks for permission every time a zone starts playing it;
  apps can refuse to be recorded (many DRM video apps do); calls are never captured; expect a
  delay of about a second plus the target's own buffering.
- When the selected zone is stopped and the app is closed, Android removes the controls; open
  the app again to bring them back.
- Plain HTTP on the local network (`network_security_config.xml` allows it). Set an
  `access_key` on the server to keep others on the network out.
- Calibration measures the delay to where the phone is; a meter or two of distance adds ~3 ms
  per meter. Echoey rooms can make it fail; it then asks to try closer to the speaker.

## Testing in the emulator

The emulator reaches the host as `10.0.2.2`, but can't receive the discovery broadcast replies,
so enter the address manually. Start it silent: `emulator -avd hearth-test -no-audio`.

JVM unit tests (chirp detection, FLAC decoding against frames written by the server's encoder,
access from away with fakes on the loopback; the homenet module is a copy, tested in its own repository):
`JAVA_HOME=/opt/openjdk-bin-17 ./gradlew testDebugUnitTest`. Go tests of the tunnel:
`cd homenet/go && go test ./...`. The fixture in
`app/src/test/resources` is regenerated by the server's `cargo test` (`flac::tests::android_fixture`).

### Testing access from away

Everything local and silent: a fake Hearth, a userspace WireGuard peer standing in for the
FRITZ!Box, and an emulator (only ever an emulator, by its serial; never `connectedAndroidTest`
while other devices are attached).

```sh
# silent tracks
mkdir -p /tmp/away/music && for i in 1 2 3; do ffmpeg -f lavfi -i anullsrc=r=44100:cl=stereo -t 40 -c:a pcm_s16le /tmp/away/music/t$i.wav; done
# the fake (127.0.0.1:28931) with its "home Wi-Fi" forwarder (127.0.0.1:28930 = the emulator's 10.0.2.2:28930)
python3 ../tests/fakes/fake_hearth_android.py --port 28931 --home 28930 --music /tmp/away/music &
# the router: inside the tunnel 10.0.2.2:28930 reaches the fake too
(cd homenet/go && go run ./cmd/testpeer -port 28916 -endpoint 10.0.2.2 -extra 10.0.2.2 \
    -forward 10.0.2.2:28930=127.0.0.1:28931 -allowed 10.99.0.0/24,10.0.2.2/32 -conf /tmp/away/peer.conf) &
emulator -avd hearth-test -port 5592 -no-audio -read-only &
adb -s emulator-5592 shell cmd media_session volume --stream 3 --set 0
./gradlew assembleDebug assembleDebugAndroidTest
adb -s emulator-5592 install -r app/build/outputs/apk/debug/app-debug.apk
adb -s emulator-5592 install -r -t app/build/outputs/apk/androidTest/debug/app-debug-androidTest.apk
# sets the app up for the fake and imports the peer's throwaway configuration
adb -s emulator-5592 shell am instrument -w -e conf "$(base64 -w0 /tmp/away/peer.conf)" \
    -e server http://10.0.2.2:28930 -e route DIRECT -e class local.hearth.android.AwayOnDeviceTest \
    local.hearth.android.test/androidx.test.runner.AndroidJUnitRunner
adb -s emulator-5592 shell am start -n local.hearth.android/.MainActivity
```

With `--away-service http://10.0.2.2:<port>` the fake names a pairing service (plain http only for this
host), so the app offers *Set up*.

The fake's page reports the app's state; drive it from the host:
`curl -d '{"do":"play"}' localhost:28931/_ctl` (the phone's player, silent tracks),
`{"do":"offline"}` (keep the album offline), `{"home":false}` (leave home: the forwarder closes,
the app switches to WireGuard), `{"home":true}`; `curl localhost:28931/_state` shows the last
report, the bytes that came through the home path and in total, and the plays received.
