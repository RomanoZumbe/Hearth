# Plan: the web app as a Hearth endpoint ("This browser" zone)

Status: **Phases 1–5 done** (2026-11-21), except the optional AudioWorklet engine (see phase 4) (written 2026-11-21, after commit `d29e639`; user decisions in §5). Self-contained:
everything needed to pick this up later is in this file.

**Goal.** Any browser that has the Hearth web app open can become a speaker: it shows up as
an output with its own zone, selectable from every client, with the features other endpoints
have: grouping in sync with other speakers, transfer, volume, EQ, ReplayGain, crossfade,
signal path, playback health, sync fine-tuning, alarms and live inputs.

**Answer to "is it possible?": yes.** The Hearth endpoint protocol (HEP) already describes
everything a speaker needs: timestamped audio, clock sync and status. A browser can do each
part: WebSocket as transport, Web Audio for sample-accurate scheduling, and
`performance.now()` plus the audio clock for timing. Expected sync accuracy is a few ms
(desktop Chrome/Firefox), comparable to the Android app. The limits are browser policies
(autoplay, background tabs, secure context), not the protocol. See §3.

Name in the UI: **"This browser"** in the zone picker; the output is called after the device,
e.g. "Firefox on Linux", and can be renamed. Code name: *web endpoint*. Output kind:
`browser`.

---

## 0. Ground rules (carry over to every phase)

- Hearth is an original Roon-*inspired* server; never copy Roon code.
- **Tests must be silent**: virtual or null outputs and fakes. The emulator runs with
  `-no-audio`. Never play to or change the user's real Sonos speakers. A browser endpoint on
  the host would really play sound, so manual checks on the host only at verified volume 0
  (or muted at OS level), and only when the user agrees.
- **Commit only when the user asks.** Don't run `rm`.
- The user's email and credentials never go into code, logs or requests.
- adb only against the emulator `hearth-test`, never a personal phone.
- Update `README.md` (roadmap) and `hearth.example.toml` when adding features or options.
- Restarting the user's server after a build: stop the running
  `./target/release/hearth --config hearth.toml`, then start it again from `projects/hearth`.

### How to build and test
- Build: `cargo build --release` in `projects/hearth`.
- All tests: `tests/run.sh` (68 unit tests + 33 suites, all silent). Single suites:
  `tests/run.sh analysis eq`. Suites start their own server with a generated config,
  fakes are in `tests/fakes/`, API tests in `tests/api/*.py`, UI tests (jsdom with the real
  `web/app.js`) in `tests/ui/*.mjs` with helpers in `tests/ui/lib.mjs`. Node 26 has a global
  `WebSocket` client, which UI/protocol tests can use. jsdom has **no Web Audio and no
  canvas**: audio logic must sit in a module that can be tested with fakes (§4.2).
- Visual/real-browser checks: emulator `~/Android/Sdk/emulator/emulator -avd hearth-test
  -no-window -no-audio`; the Hearth app's WebView loads `http://10.0.2.2:9348/` (run a scratch
  server on port 9348, e.g. with `null_outputs = 1`, `local_outputs = false`). Drive it
  through the DevTools socket: `adb forward tcp:9229
  localabstract:webview_devtools_remote_<pid>`, then `Runtime.evaluate` (a small helper,
  `cdp.mjs`, did this before; rewrite it if the scratchpad is gone). No desktop browser is
  installed on the host.

---

## 1. How endpoints work today (facts from the code)

- **HEP v1** (`src/proto.rs`): TCP, frames `u32 len | u8 type | payload`. Messages:
  1 Hello (JSON: `protocol, id, name, version, max_rate, capture, playback, format, key`),
  2 Welcome, 3 TimeReq `i64 t1`, 4 TimeResp `t1,t2,t3`, 5 Configure `u32 rate, u16 ch`,
  6 Audio f32, 7 Flush, 8 Ping, 9–11 capture, 12 AudioS16, 13 AudioS24 (packed 3 bytes),
  14 AudioFlac, 15 Status (JSON `SinkStats`: dropouts, dropout_ms, interruptions,
  latency_ms, sync_error_ms, buffered_ms). Audio messages carry `play_at`, the **server
  clock** time (ns) at which the first frame must be *heard*.
- **Server side** (`src/endpoint.rs`, `connection()`): blocking threads. It reads Hello and
  checks the access key, creates `EndpointConn{id,name,max_rate,format,tx,alive,status}`,
  starts a writer thread that drains a crossbeam channel of `Outgoing` (it stamps `t3` of
  TimeResp at send time and sends Ping after 5 s idle), registers `Output::new("ep:<id>",
  name, OutputKind::Endpoint, factory → NetSink)` with `zones.add_output`, then loops on
  reads (TimeReq → TimeResp, Status → `conn.status`, CaptureData). On disconnect it calls
  `zones.remove_output` (output and zone vanish; per-output settings stay in the DB under
  the id).
- **`NetSink`** (`src/output/net.rs`): `configure` sends Configure (resampling down to
  `max_rate` if needed), `write(play_at, samples)` encodes in the endpoint's format,
  `flush` sends Flush, `stats()` returns the last Status, and `signal_steps()` describes the
  transport.
- **Timing**: the zone player writes audio ahead of its play time (`lead_ms`, plus `AHEAD_NS`
  of 0.5 s, or `network_buffer_ms` of 8 s for zones made only of UPnP/MPD/Cast). Endpoints
  get audio ~0.5 s+ ahead and must buffer it until `play_at`.
- **Reference players**:
  - `src/bin/hearth-endpoint.rs` (Linux, cpal);
  - Android `SyncedPlayer.kt`. It maps `play_at` to local time with the clock offset
    (server − local, from min-RTT TimeReq samples). It learns when written frames are heard
    from `AudioTrack.getTimestamp()`. Errors > 20 ms (`HARD_NS`) are fixed at once by
    inserting silence or dropping frames. Smaller errors are low-passed
    (`smooth = 0.95·smooth + 0.05·err`) and corrected one frame at a time above a soft
    threshold. It reports Status every 2 s.
- **Volume**: endpoints have no device volume control (`Output::has_device_volume()` is
  false), so the server applies software volume before sending. The same goes for EQ,
  ReplayGain and fades.
- **Web app**: `web/app.js` (plain JS, no build step), `/api/ws` event WebSocket, cookie
  session auth when enabled, `store` helper for localStorage. The Android app's WebView
  exposes `window.HearthApp`. There **the native endpoint already exists**, so the web
  endpoint must stay off inside the app.
- The server only speaks **HTTP** (no TLS). That matters for §3.3.

---

## 2. Design

### 2.1 Transport: HEP over WebSocket
- New route **`GET /api/endpoint`** (WebSocket upgrade, behind the same auth as `/api/ws`).
- Each **binary WS message is exactly one HEP frame without the `u32 len` prefix**:
  `u8 type | payload`. The same `proto::Msg` encoding/decoding is reused (factor the frame
  body out of `read_msg`/`write_msg` into `encode_body`/`decode_body`).
- The access key isn't needed on this path (the session already authorised the browser). The
  Hello `key` is ignored here.
- **Refactor `endpoint::connection`** into a transport-independent core:
  `run_endpoint(hello, zones, incoming: Receiver<Msg>, outgoing: Sender<Outgoing>, peer)`.
  - The TCP path keeps its reader and writer threads and feeds channels.
  - The WS path uses one tokio task: it reads WS messages and decodes them into `incoming`,
    and `spawn_blocking` (or a small thread) drains `outgoing` into the WS sender.
  - `t3` is stamped right before `socket.send`.
  - Keepalive: WS ping or HEP Ping every 5 s; drop after 15 s of silence, as with TCP.
- Hello gains an optional `"kind": "browser"`: the output is created with a new
  `OutputKind::Browser` (icon, signal-path wording, "This browser" detection by id). Old
  clients don't send it, so nothing changes for them.
- Format: the browser asks for **`s24`** by default (lossless, 1.5× the size of s16; Web Audio
  works in float anyway). CD stereo is about 2.1 Mbit/s and 96 kHz/24 about 6.9 Mbit/s,
  which is fine on a LAN. **FLAC** (type 14) is used when `AudioDecoder.isConfigSupported(
  {codec: "flac"})` says yes (WebCodecs: Chrome/Edge, Safari 17+; check Firefox at
  implementation time). That is phase 4.
- `max_rate`: the AudioContext's `sampleRate` (usually 48000). Higher sources are then
  resampled by the server (better quality than the browser's), and lower ones are sent as is
  and resampled by the browser. Both are reported on the signal path.

### 2.2 The player in the browser (`web/endpoint.js`)
A separate ES module, loaded by `app.js` only when the feature is switched on. It keeps the
2000+ line `app.js` clean and can be unit-tested with fakes.

**Clock sync.** Every 2 s (every 250 ms for the first 2 s) it sends TimeReq with
`t1 = localNs()`, where `localNs() = (performance.timeOrigin + performance.now()) · 1e6`.
- It keeps the last 8 samples and uses the offset of the one with the smallest RTT:
  `offset = ((t2 − t1) + (t3 − t4)) / 2`.
- Server time from local time is `local + offset`.
- It tracks drift between the server clock and `performance.now()` by a linear fit over
  minutes.
- Note: `performance.now()` is coarsened (Firefox 1 ms without cross-origin isolation, Chrome
  100 µs). With min-RTT filtering over many samples this still lands at ~1 ms.

**Audio clock vs. wall clock.** Web Audio plays on the sound card's clock
(`ctx.currentTime`). `ctx.getOutputTimestamp()` returns `{contextTime, performanceTime}`:
when a given context time is *heard* (Chrome includes output latency; elsewhere add
`ctx.outputLatency` when `performanceTime` doesn't include it). From that comes a mapping
from server ns to context seconds:
`ctxTime(serverNs) = ts.contextTime + ((serverNs − offset)/1e6 − ts.performanceTime)/1000`.

**Scheduling: two engines behind one interface.**
1. **Scheduled buffers (works everywhere, also over plain HTTP).** Each Audio message is
   decoded to Float32 and goes into an `AudioBuffer` at the stream rate. An
   `AudioBufferSourceNode` is started with `start(when)`.
   - Consecutive chunks are placed back to back in *frame* units: `next = prev +
     frames/rate`. Web Audio places them sample-accurately, so there are no gaps.
   - Only the first chunk after Configure, Flush or a hard correction uses `ctxTime(play_at)`.
   - Look-ahead: schedule up to ~1.5 s into the future. More stays queued in JS, so it can
     still be flushed cheaply; already-started nodes are stopped on Flush.
2. **AudioWorklet ring buffer (secure contexts only, phase 4).** A worklet pulls from a
   SharedArrayBuffer/MessagePort ring. Per-sample control gives smoother drift correction
   and lower latency. It is optional, since engine 1 must work anyway.

**Drift and error correction** (like `SyncedPlayer.kt`, tuned for the browser):
- `err` = (context time at which the current chunk will be heard) − `ctxTime(play_at)`.
- |err| > 20 ms: hard correction. Drop the queued audio up to `play_at` (late), or delay the
  next chunk (early); count it as a dropout only while aligned (same rule as the Linux sink).
- Smaller errors: low-pass `smooth = 0.95·smooth + 0.05·err`. Above 1 ms, set
  `playbackRate` of the *next* buffers to `1 ± min(0.0005, |smooth|/window)` (±0.05 %, which
  is inaudible) until it is back under 0.25 ms. Alternative if pitch shift is unwanted: drop
  or repeat single frames when filling buffers, like Android does.
- Typical drift between sound card and system clock is 10–100 ppm, i.e. 0.6–6 ms per
  minute, so these corrections run continuously but stay tiny.

**Status (type 15) every 2 s**:
- `latency_ms` = `ctx.baseLatency + ctx.outputLatency` (information only; the endpoint
  compensates it itself);
- `buffered_ms` = scheduled + queued audio ahead of now;
- `sync_error_ms` = `smooth`;
- `dropouts` and `dropout_ms` from hard corrections and late chunks;
- `interruptions` = AudioContext suspensions while playing (see §3.1).

**Volume**: the server applies software volume as for all endpoints, so it shows up in the
signal path. No local GainNode except a master **mute** for the "pause this browser" button
(phase 3).

### 2.3 UI
- **Settings → This browser**: a switch "Use this browser as a speaker", a name field
  (default from `navigator.userAgentData` or a UA parse, e.g. "Firefox on Linux"), and the
  format shown (s24 or FLAC). Stored per browser: `hearth.endpoint.enabled`,
  `hearth.endpoint.id` (random UUID, stable, so EQ, name, latency and sync offset survive
  reloads), `hearth.endpoint.name`. Hidden inside the Android app (`window.HearthApp`
  present) with a note that the app has its own speaker setting.
- **Zone picker**: the browser's own zone is labelled "This browser", sorts first, and gets
  a browser icon. Optional: select it automatically when switched on.
- **Audio unlock**: browsers start an AudioContext only after a user gesture. On load with
  the feature on: create the context and connect the WS (so the zone exists). If the context
  is `suspended`, show a slim banner "Tap to let this browser play" and resume on the first
  click or key anywhere. Report this to the server (Status field `needs_gesture: true`, a new
  optional field) so other controllers show "Waiting for a tap on Firefox on Linux" instead
  of silence (zone list and signal-path warning).
- **Media Session API**: title, artist, album, art and play/pause/next/previous handlers that
  call the zone controls. It gives OS media keys, the lock screen on Android Chrome, and the
  macOS Now Playing widget.
- **Signal path** steps for `Browser` outputs:
  - transport ("Hearth web stream · 24-bit PCM / FLAC");
  - resampling by the browser when the stream rate ≠ context rate (quality *High*: the
    browser's resampler is unknown);
  - "Browser audio output (shared mixer)" (neutral, but explaining that the OS mixer is
    involved, like the local mixer step);
  - output latency.

---

## 3. Limits and risks (decide or document)

### 3.1 Autoplay and background tabs
- Autoplay: handled by the unlock banner above. After a reload the browser needs a tap
  again. Exception: Chrome remembers sites with high "media engagement" and often allows it.
- Background tabs, desktop: audio keeps playing. Timers are throttled to ~1/s and
  WebSocket messages still arrive, but the main thread runs less often. Mitigation: schedule
  ≥1.5 s ahead (engine 1), or use the worklet ring (engine 2). The server already sends
  ≥0.5 s ahead; for browser outputs **treat them like network speakers for the write-ahead
  depth** (`ahead_ns` → e.g. 3 s) so a throttled tab never starves. That makes Flush/seek
  slightly slower to take effect, which the existing decoded-ahead handling covers.
- **Mobile**: Android Chrome keeps playing with the screen off while audio plays, more
  reliably with an active Media Session. iOS Safari suspends Web Audio when the screen locks
  or the tab is hidden, so iPhone/iPad support stays "foreground only". The status
  `interruptions` makes this visible in the health view. Document it.

### 3.2 Several tabs in one browser
Same `hearth.endpoint.id` in each tab would mean two connections with one id. Use a
`BroadcastChannel("hearth-endpoint")` lock (or the Web Locks API `navigator.locks`): only the
tab holding the lock is the endpoint; others show "Playing in another tab". The server also
replaces an older connection with the same id instead of adding a duplicate (check
`zones.add_output` behaviour with an existing id).

### 3.3 Secure context
- Over plain `http://<lan-ip>` the page is **not** a secure context. That rules out
  AudioWorklet, SharedArrayBuffer, `getUserMedia` (microphone) and `navigator.locks` (use
  BroadcastChannel instead).
- `http://localhost` is secure, which only helps on the server machine.
- Hence engine 1 (scheduled buffers) is the default.
- Optional phase 5: HTTPS. A `tls_cert`/`tls_key` config with rustls (already a dependency),
  plus docs for a local CA (mkcert). It would also allow calibrating with the browser's own
  microphone.

### 3.4 Quality honesty
The OS mixer and the browser's resampler are outside Hearth's control. The path can never be
"bit-perfect", so the signal path shows *High* when the browser resamples, otherwise
*Lossless* with a neutral "shared mixer" note. Same rule as the local mixer output.

### 3.5 Calibration and latency
- The phone calibration (Hearth app microphone, `src/calibrate.rs`) works unchanged: the
  browser output is a normal output.
- Bluetooth headphones on laptops often report a wrong `outputLatency`. Sync fine-tuning
  (per-output offset, already built) fixes that by ear.

---

## 4. Phases

### Phase 1: server: HEP over WebSocket (no browser audio yet) [done]
- `proto.rs`: `encode_body`/`decode_body` (frame without length prefix), Hello `kind`
  (optional, serde default), Status `needs_gesture` (optional).
- `endpoint.rs`: refactor `connection()` into `run_endpoint(...)` with channels; TCP path on
  top of it, unchanged behaviour.
- `api.rs`: `GET /api/endpoint` WS route, auth like `/api/ws`.
- `output/mod.rs`: `OutputKind::Browser` (serialised `"browser"`), zone icon, signal-path
  steps in `NetSink::signal_steps` depending on kind. Duplicate id: the new connection
  replaces the old one.
- `zone/player.rs`: browser outputs get a deeper write-ahead (new config
  `browser_buffer_ms`, default 3000; same mechanism as `network_buffer_ms`, applied when a
  zone has **only** browser outputs; in mixed groups the normal 0.5 s applies, so the
  browser's scheduler must work from WebSocket message events, not timers).
- *As built:* `endpoint::serve()` is the shared core (TCP `connection()` and the WS session
  in `api.rs` `browser_endpoint_session` both call it), `endpoint::new_conn`/`next_outgoing`
  are used by both transports, `ZoneManager::remove_output_if` only removes the exact
  output (so a replaced connection's cleanup can't remove the new one). Status JSON gained
  `needs_gesture` (optional). Web UI: "Browsers" group in Settings → Speakers, health line in
  the signal path. Suite `webendpoint` (`tests/api/webendpoint.mjs`, 21 checks).
- **Tests**: new suite `webendpoint` (Node script with the global `WebSocket`):
  - connects, sends Hello `{kind:"browser", format:"s24"}`;
  - checks the output appears with kind `browser`;
  - answers TimeReq;
  - queues an album on that zone and checks that Configure and AudioS24 arrive with
    increasing `play_at` ahead of the server clock;
  - sends Status and sees it in the signal-path health;
  - disconnects and checks the output is gone;
  - a second connection with the same id replaces the first;
  - when auth is enabled and no session is present, the connection is rejected.
  Existing `flac`, `netbuffer`, `signalpath` and `health` suites must stay green (TCP path
  unchanged).

### Phase 2: browser player [done]
- `web/endpoint.js` (ES module, imported dynamically):
  - `class WebEndpoint { start(), stop(), status }`;
  - parts: `ClockSync`, `Decoder` (s16/s24 → Float32 planar), `Scheduler` (engine 1, with
    hard and soft correction), `Reporter` (Status);
  - everything that touches `AudioContext` goes through a small adapter so tests can inject
    a fake context with a controllable `currentTime` and `getOutputTimestamp`.
- Reconnect with backoff; on reconnect, Hello again (same id), so the zone comes back and
  keeps its settings.
- **Tests**:
  - Node unit tests for the module with a fake AudioContext: clock-sync math (min-RTT
    selection, drift), frame-exact back-to-back scheduling, hard correction on 30 ms error,
    soft correction converging under a 50 ppm drift, Flush stops scheduled nodes, status
    numbers;
  - an integration test: the module in Node against a test server (fake AudioContext that
    "plays" in real time) checks `sync_error_ms` stays < 2 ms over 20 s, and that it plays
    in a group with a `null` output (both timelines agree).
- Check in the emulator WebView (`-no-audio`, silent). The WebView supports Web Audio. That
  is only a smoke test: inside the app the feature is hidden, so test with a URL flag
  `?webendpoint=1` that overrides the hiding, for testing only.
- *As built:* `web/endpoint.js` exports `ClockSync`, `Scheduler`, `WebEndpoint`,
  `decodeAudio`, `parse`, `defaultName`, `newId`. Scheduled buffers carry `node.playAt`.
  Keepalive and clock sync also ride on incoming messages (the endpoint answers server
  Pings), so throttled timers in background tabs don't drop the connection. `app.js` has a
  minimal hook at the end: it starts when `localStorage["hearth.endpoint.enabled"] === "1"`
  (not inside the Android app) or with `?webendpoint=1`; any click or key unlocks audio;
  `window.hearthEndpoint()` returns the instance. Suite `webplayer` (36 checks: formats,
  clock sync with noise and 50 ppm drift, back-to-back scheduling, gliding under 80 ppm
  drift < 1.5 ms over 2 min, hard correction, flush, late audio, suspended context, and a
  real-time run against a server: every chunk within 2 ms, seek, health on the server).
  Emulator WebView (Chrome engine, silent): 189 chunks, 0 dropouts, sync error 0.02 ms,
  3.2 s buffered, seek and pause fine.
- Not done yet (moved to phase 3): `needs_gesture` isn't shown anywhere on the server side
  yet (it's stored in `SinkStats` but not part of the signal-path `Health`).

### Phase 3: UI and integration [done]
- Settings section, unlock banner, "This browser" in the zone picker, Media Session, tab lock,
  `needs_gesture` shown on other controllers, mute button.
- README and `hearth.example.toml` (`browser_buffer_ms`).
- **Tests**: jsdom UI suite `webendpointgui` with a stubbed `AudioContext` on `window`:
  switching on creates the zone and labels it "This browser"; the banner appears while
  suspended and disappears after a click; the setting is hidden when `window.HearthApp`
  exists; renaming updates the output name.
- *As built:* Settings tab "This Browser" (`settingsBrowser()` in `app.js`): switch, status,
  name field (renames the browser's zone via `/zones/{id}/name`; others see that name), audio
  details, "Select" button. Turning it on selects the zone (`WEP.autoSelect`). `zoneLabel(z)`
  shows "This Browser" for the browser's own single-output zone (player bar, zone panel with
  the real name as subtitle, Now Playing, queue, zones page); it sorts first; browser zones
  default to the laptop icon. Zone panel: "Waiting for a click in X" from
  `health.needs_gesture`. Tabs agree over `BroadcastChannel("hearth-endpoint")` (who / mine
  / take / released): one tab plays, others offer "Play in this tab instead" and take over
  when it closes. Media Session metadata and playback state follow the selected zone.
  Server numbers duplicate browser names ("Chrome on Linux 2"). Suite `thisbrowsergui`
  (20 checks); `webendpoint` checks the numbering.
- Left out: a separate mute button (zone volume/mute already does it). The tab handover is
  not covered by an automated test (jsdom runs a single tab).
- Seen on the user's desktop Chrome: 2 hard corrections (≈48 ms each) right after playback
  started, none later. Probably the output timestamp settling when the device starts; worth
  ignoring corrections in the first second after an anchor (phase 4).

### Phase 4: FLAC [done], AudioWorklet [not done, see below]
- FLAC via WebCodecs `AudioDecoder` (feature-detected; Hello `format:"flac"` only when
  supported). The server's per-sink FLAC encoder (`flac.rs`, used by Android) already
  exists.
- AudioWorklet engine when `isSecureContext` (localhost or HTTPS): ring buffer, per-sample
  drift correction, lower write-ahead.

- *As built (FLAC):* `FlacStream` in `web/endpoint.js` with WebCodecs `AudioDecoder`. The
  server sends bare frames, so the browser builds the header (`flacDescription(rate,
  channels)`: "fLaC" + STREAMINFO, 24 bit, block sizes 16..65535). Outputs are matched to
  play times **in order** (FIFO): Chrome recomputes output timestamps from durations, so
  they can't be used as keys (found in real Chrome; the fake decoder now does the same).
  **WebCodecs needs a secure context**, so FLAC is used on https or localhost only; on
  plain http the browser asks for s24. A decoder error reconnects with s24.
  Verified in real Chrome 124 (emulator, localhost, silent): 158 chunks, 0 dropouts, sync
  0.2–0.4 ms, decoded sine correct.
- *As built (startup):* the scheduler counts hard corrections as `settled`, not as
  dropouts, for 2 s after a fresh anchor and for 3 s after the output timestamp mapping
  jumps by > 5 ms (browsers revise output latency when the device starts).
- *AudioWorklet: not done, on purpose.* Engine 1 already places buffers sample-accurately
  (0.02–0.4 ms sync error measured in Chrome), corrects drift inaudibly, and schedules
  seconds ahead, so main-thread jank doesn't matter. A worklet would mainly replace the
  ±0.05 % rate glide by sample insert/drop, but it needs its own resampler (it runs at the
  device rate; buffers resample for free) and a context per rate. Revisit only if real use
  shows a problem engine 1 can't handle.

### Phase 5: HTTPS [done]
- `tls_cert`/`tls_key` in the config, rustls with axum, and a doc section for mkcert. This
  opens up the worklet, the browser microphone (calibration from a laptop) and
  `navigator.locks`.

- *As built:* `src/tls.rs`. Config `https_listen`, `tls_cert`, `tls_key`. Separate HTTPS
  listener next to HTTP (tokio-rustls + hyper http1 with upgrades, so WebSockets work; no
  HTTP/2, the local crate index lacked a new enough `h2`). Without cert files: self-signed
  certificate via rcgen in `<database dir>/tls/` (cert.pem, key.pem with mode 0600, `info`
  with expiry + names), 800 days, SANs hostname, hostname.local, localhost, LAN IP,
  127.0.0.1, ::1; renewed when names change or < 30 days left. A bad certificate logs
  "HTTPS disabled" and HTTP keeps running. `/api/status` has `https_port`; Settings → This
  Browser offers "Open securely" when on plain HTTP. Note: the https origin has its own
  localStorage, so the browser speaker there has a separate id. Suites `https` (12 checks),
  `httpsbad` (3); 2 unit tests.
- Not done: microphone calibration from the browser (possible now on https; not planned
  yet), Secure flag on the login cookie for https.

---

## 5. Decisions (user, 2026-11-21)
1. **Desktop browsers first** (Chrome/Edge, Firefox, Safari on macOS). Mobile browsers:
   best effort, documented limits only.
2. **Auto-select**: switching the feature on selects the browser's own zone in that browser.
3. **The zone disappears** when the tab closes (same as other endpoints); settings stay
   stored under the stable id and come back on reconnect.
4. **HTTPS: yes.** Phase 5 is part of the plan, not optional. Plain HTTP keeps working with
   engine 1, while HTTPS enables the worklet engine, the browser microphone for calibration
   and `navigator.locks`. Consider doing phase 5 before phase 4.
5. **Naming**: the browser's own zone is shown as **"This Browser"** in that browser only.
   - Everyone else sees the output's name, by default derived from the device (e.g.
     "Firefox on Linux", "Chrome on Mac"), with a browser icon.
   - If several browsers would get the same default name, the server appends a number
     ("Firefox on Linux 2").
   - The name can be changed in Settings → This device (e.g. "Office laptop") or, like
     every output, in Settings → Speakers; that name is shown everywhere else.
   - In "This Browser" the real name appears as a subtitle ("This Browser · Office laptop"),
     so it's clear what others see.
