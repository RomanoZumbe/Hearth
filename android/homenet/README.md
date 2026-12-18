# homenet: in-app WireGuard for Android apps

Module `:homenet`. Lets an app reach its home server from anywhere through the existing WireGuard
server (e.g. the FRITZ!Box) without Android's VpnService. Copied from Haven's phone app (same
author), app-neutral; Hearth uses it for "Access from away" (`app/.../AwayNet.kt`, see
[`docs/android.md`](../../docs/android.md#access-from-away)). Differences to Haven's copy: OkHttp 4,
English messages, `isHomeAddress` and `ensureTunnel` public; when the route leaves DIRECT, open
direct connections to home addresses are closed (`HomeRouter.connected`), so transfers retry on
the new route at once instead of after their read timeout; a tunnel that gets no answer for 20 s
after sending is re-checked (stall check).

- `go/`: [wireguard-go](https://git.zx2c4.com/wireguard-go) on the gVisor userspace network stack
  (`golang.zx2c4.com/wireguard/tun/netstack`), bound with gomobile (`build-go.sh`, Gradle task
  `goMobile`, output `build/gomobile/`: classes jar + `libgojni.so` for arm64-v8a and x86_64). The
  app's connections enter it through a SOCKS5 proxy on 127.0.0.1 with a random username/password per
  tunnel, so other apps cannot use it. No VPN permission, no routes on the phone, other VPNs unaffected.
- `WgConfig`: wg-quick parser (FRITZ!OS export: `DNS = 192.168.x.1, fritz.box`, `AllowedIPs = …,0.0.0.0/0`),
  UAPI generation, redacted `toString`.
- `HomeNet`: the reachability logic (direct probe ≈1.5 s → tunnel → offline, mobile data starts the
  tunnel alongside, re-check on network change / failed connections / backoff while offline, idle-down),
  and the routing: `install(OkHttpClient.Builder)` sets a `SocketFactory` + `Dns` that send only home
  destinations (the server's hosts, AllowedIPs without default routes, names resolved through the
  tunnel) through the tunnel; everything else (CDNs, plugin streams) stays direct.
- `NetworkMonitor` (default network kind and changes, no location/SSID), `SecretBox` (AES-GCM with an
  Android Keystore key), `HomeNetStore` (sealed configuration in `noBackupFilesDir`, options).

Nothing here is app-specific: the app supplies the `Probe` (identity check of its server) and the
server host(s).

## Build

Needs Go (≥ 1.26) and an Android NDK (`sdkmanager "ndk;29.0.14206865"`); gomobile/gobind are
installed into the build folder at the version pinned in `go/go.mod` (the first build downloads them
and the Go modules). `./gradlew :homenet:testDebugUnitTest :homenet:lintDebug`.
Go tests (both ends userspace, also a throughput figure): `cd go && go test ./...`.

## Emulator test through a local peer

`go/cmd/testpeer` is a userspace WireGuard peer that plays the FRITZ!Box (no root):

```sh
cd go && go run ./cmd/testpeer -port 28916 -endpoint 10.0.2.2 -blob 9000 -conf /tmp/peer.conf
# second shell; only ever against the emulator:
cd android && ./gradlew :homenet:assembleDebugAndroidTest
adb -s emulator-5592 install -r -t homenet/build/outputs/apk/androidTest/debug/homenet-debug-androidTest.apk
adb -s emulator-5592 shell am instrument -w -e conf "$(base64 -w0 /tmp/peer.conf)" -e server 10.99.0.1:9000 \
    de.romanozumbe.homenet.test/androidx.test.runner.AndroidJUnitRunner
```

`TunnelOnDeviceTest` lets `HomeNet` decide (AUTO: 10.99.0.1 is not reachable directly → tunnel) and
downloads 64 MiB through the tunnel. Do not use `connectedAndroidTest` while other devices are attached
to adb (it installs on all of them).
