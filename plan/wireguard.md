# Plan: access from away, in-app WireGuard in the Android app (wireguard)

**2026-12-31, 0.9.0-rc.21:** the app can get its access from a pairing service
(`away_service`, docs/android.md "Own access from a pairing service"); the import stays.
`android/homenet` is now written by `tools/vendor.sh` of the private homenet repository (version in
`android/homenet/VERSION`): never edit it here. Its unit tests run there. Tested on the emulator with
the real service and a userspace peer: allow, deny, cancel, replace, remove, app killed while
waiting, home → away through the tunnel. Works on a real phone (Pixel 3a, 2026-12-31).
Lesson from that test: set up with the reverse proxy's name the app stayed *Offline*, because the
access has no DNS and doesn't reach the proxy. Since 0.9.0-rc.22 the app changes to the address the
access reaches after pairing (`fitAddress`, port from `http_port` in `/api/status`), keeps the
login, and warns in *Access from away* when an address doesn't fit.

**2027-01-01, https:** an access that names the server (`hosts`) is used as `https://<name>` only, at home
and away (`AwayAddress.reaches/named/better`). The direct check may take 2.5 s (a first TLS connection is slow on
older phones). Tracks queued before the address changed follow it (`PhoneCache.follow`); before, they kept the
old address and lost the login. An `https://` address typed without a port no longer gets `:9330`. Tried in the
emulator with a real Hearth behind Caddy and a test certificate: update from rc.22 with the old access (works on),
paired again, web app and WebSocket over HTTP/2, own player, speaker (9331), download and a start away from home,
back home direct; works on a real phone with rc.23 (2027-01-01). Display settings kept in the page belong to the address and start afresh.


Status: **released in 0.9.0-rc.20** (2026-12-18, merged c9e6bba, deployed as hearth:7d802f1).
Romano tested it on the Pixel and it works. Lesson from that test: he first shared Haven's
FRITZ!Box connection, and Hearth stayed *Offline* while Haven held the session; each app needs
its own connection (docs/android.md). Open: his own "Hearth Pixel" connection, and the
checklist below away from home (foreign Wi-Fi, switching during playback).

## Context
Romano uses the same feature in Haven's phone app ("wireguard funktioniert gut") and wants it
for Hearth. Hearth's app reached the server only on the home network (or over the phone's own
VPN app, which takes over the whole phone).

Decided (2026-12-18):
- Haven's module `receiver/homenet` is copied into `android/homenet` (same author; no dependency
  on the Haven repo): wireguard-go on gVisor's userspace netstack via gomobile, an authenticated
  SOCKS5 proxy on 127.0.0.1, `HomeNet` (reachability and routing), FRITZ!OS-aware parser,
  Keystore-sealed store. No VpnService.
- Each app gets its own connection in the FRITZ!Box (one key pair is in use only once).
- The app's language is English: the module's messages are English in this copy.

## How it works
- **AwayNet** (one per process) holds the configuration and `HomeNet`; nothing runs without a
  configuration. Probe: `GET /api/status`, `name == "Hearth"` and the server's stable `id`
  (`announce::server_id`, already in the unauthenticated answer: no server change), remembered
  in `Prefs.serverId` at setup or from the first answer.
- **Routed:** `PhoneCache.http` (player, read-ahead into the 1 GB cache, covers, downloads,
  plays), `HearthClient` (event stream, controls, widget), `EndpointClient` sockets (speaker,
  calibration), the update check, setup's server probe (through the tunnel if direct fails).
- **WebView:** `ProxyController` with a reverse bypass for the server's host only → `LocalSocks`
  (SOCKS5/4a on 127.0.0.1, no password: the WebView can't send one) → the server's web port,
  routed like the rest; anything else at home is refused.
- **Switching:** on a route change the module evicts the pool and now also closes open direct
  connections to home addresses (they would hang until their read timeout, 30 s for the player);
  a stalled tunnel (sent without an answer for 20 s) triggers a re-check. The app then retries
  the player at its position (`PhonePlayback.retryNow`), restarts read-ahead, resumes stopped
  downloads and sends kept plays. The error page reloads when the server is reachable again.
- **UI:** native `AwayActivity` (status, QR/file/paste import, remove, mode Automatic/Always/
  Off, idle time 2/5/10/30 min, DNS through the tunnel); opened from Settings → This device →
  *Access from away* (web, `HearthApp.openAway`, status via `awayStatus`/`window.hearthAway`),
  the *Can't reach Hearth* page and the first-start page.
- **Not done:** a lower streaming quality away (Hearth plays original files on the phone, no
  transcoding); the update download opens the browser, which doesn't use the tunnel.

## Changes to the copied module
OkHttp 4 (mockwebserver 4 in tests), AGP 8.7 build file, English messages, `isHomeAddress` and
`ensureTunnel` public, `HomeRouter.connected` + closing direct home connections when the route
leaves DIRECT, the stall check. Both new behaviours are worth taking back into Haven's copy.

## Tests (2026-12-18)
- JVM: 71 (`./gradlew testDebugUnitTest`): homenet 31 (incl. the new stall test), app 40 (new:
  `AwayIdentityTest` 9, `LocalSocksTest` 7, `AwayRouteTest` 8 with a fake Hearth, a home Wi-Fi
  forwarder and a password SOCKS tunnel on the loopback: direct at home, tunnel away, another
  Hearth at the address, leaving home mid-download resumes intact through the tunnel, a hanging
  home path is cut at once (62 s without the fix, 4 s with it), back home direct, offline then
  back, mobile data stays mobile data).
- Lint: `:homenet:lintDebug` clean; `:app:lintDebug` has 11 errors, all in untouched code from
  before (UnsafeOptInUsageError in EndpointService/HearthWidget/UpNext, RestrictedApi in
  MainActivity.dispatchKeyEvent); CI doesn't run Android lint.
- UI suites (jsdom): phoneplaygui 40 checks (new: the away row, Set up…, route updates),
  settingsnavgui, appmediagui, thisbrowsergui, client green. `offline` (API suite) fails at
  `POST /api/me/tokens` the same way without these changes (server code untouched here).
- Emulator (AVD hearth-test, API 35, `-no-audio`, media volume 0 checked, silent WAV tracks)
  against `tests/fakes/fake_hearth_android.py` + the Go test peer (android/README.md):
  - setup by instrumentation (`AwayOnDeviceTest`): DIRECT at home, TUNNEL with home off; id
    learned.
  - WebView through the SOCKS door, direct and through the tunnel; the page kept reporting
    across switches.
  - Leaving home while the player and read-ahead loaded: route TUNNEL after 2.7 s ("connection
    failed"), 7 direct connections closed, read-ahead finished through the tunnel, playback
    never buffered, the next track played, its play arrived through the tunnel.
  - Mobile data (Wi-Fi off): *Download only on Wi-Fi* waited (`waiting_wifi`) also through the
    tunnel; back on Wi-Fi (tunnel) the album downloaded through the tunnel (0 bytes on the home
    path).
  - Tunnel dropped (peer frozen): stall detected after 21 s, OFFLINE 15 s later; playback went on
    from the cache, two plays kept; peer back: TUNNEL within 5 s, both plays sent, downloads
    completed.
  - App started with neither path: the offline music opened by itself; the error page showed
    "Access from away: Checking the connection…" and reloaded by itself once the tunnel was back.
  - Back home (Wi-Fi reconnect): DIRECT, tunnel down. Modes Always/Off/Automatic from the
    screen; Remove deleted the sealed file and the WebView proxy.
  - Not tried: the QR scanner (Play services module download), a real FRITZ!Box, a phone.

## For rc.20 (coordinator)
- Merge `wireguard`; bump the version (the APK's versionCode follows Cargo.toml), changelog
  section. The release workflow's Android job now sets up Go (`actions/setup-go`, version from
  `android/homenet/go/go.mod`); the runner's SDK has the NDK. First build downloads gomobile and
  the Go modules.
- The APK grows by about 7 MB (libgojni.so for arm64-v8a and x86_64).

## To check on the real phone
1. FRITZ!Box: a new WireGuard connection "Hearth phone" (single device), import by QR in the
   app (Settings → This device → Access from away → Set up…).
2. Home Wi-Fi: *Direct · Wi-Fi · At home*.
3. Mobile data: *Through WireGuard* within ~2 s; the web app, covers, the player bar work.
4. Play an album on the phone at home, walk out of the Wi-Fi: it keeps playing; read-ahead
   continues (the bar's "next tracks ready").
5. *Keep offline* on mobile data with *Download only on Wi-Fi* on: waits; off: downloads.
6. Haven's app with its own connection at the same time: both work.
7. A day in the background: no noticeable battery use (tunnel down after 5 min unused).
