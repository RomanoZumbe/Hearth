# Plan: Hearth Bridge (`hearth-bridge`)

Status: **all phases done (1–6, plus 4b)** (2026-11-22); plan written after commit `fb92203`; user
decisions in §6. Self-contained: everything needed to pick this up later is in this file.

**Goal.** A small program for any machine with audio hardware that makes it act as a Hearth
target and source, much like the server. Every one of its sound cards becomes an output you
can pick, its system sound and its audio inputs become live inputs, and all of it is set up
from the Hearth web UI. The server gets the same audio-in feature for its own inputs. Server
and bridge share the device, capture, input and protocol code through a common crate, but
build into separate programs. The bridge doesn't pull in the library, database or web server.

Name in the UI: **Bridge** ("Kitchen bridge"). Program: `hearth-bridge`. It replaces
`hearth-endpoint` (§6).

---

## 0. Ground rules (carry over to every phase)

- Hearth is an original Roon-*inspired* server; never copy Roon code. "Bridge" is a generic
  name for a device-hosting client, and no Roon Bridge internals are studied or reproduced.
- **Tests must be silent.** Use virtual sound cards and virtual inputs only (§4.6). Never open
  a real input device or real sound card in a test. Never play to or change the user's real
  Sonos speakers. The emulator runs with `-no-audio`.
- A bridge on the host machine would open real cards. Manual checks there happen only at
  verified volume 0, and only when the user agrees. A real mic or line-in is opened only when
  the user asks.
- **Commit only when the user asks.** Don't run `rm`. When files move, use `git mv`, and
  leave any leftover empty folders for the user.
- The user's email and credentials never go into code, logs or requests.
- adb only against the emulator `hearth-test`, never a personal phone.
- Update `README.md` (roadmap, run instructions), `hearth.example.toml`, `tests/README.md` and
  `contrib/systemd/` when features or options change.
- Restarting the user's server after a build: stop the running
  `./target/release/hearth --config hearth.toml`, then start it again from `projects/hearth`.

### How to build and test
- Build: `cargo build --release` in `projects/hearth`. After phase 1 this builds the whole
  workspace. `cargo build --release -p hearth-bridge` builds the bridge alone.
- All tests: `tests/run.sh` (68+ unit tests and 39 suites, all silent). Single suites:
  `tests/run.sh capture flac`. Suites start their own server with a generated config. Fakes
  live in `tests/fakes/`, API tests in `tests/api/*.py|mjs`, and UI tests (jsdom with the
  real `web/app.js`) in `tests/ui/*.mjs`. Endpoint tests today start
  `target/release/hearth-endpoint --device virtual` with `HEARTH_CAPTURE_CMD` as fake capture
  (`tests/api/capture.py`, `flac.py`, `health.py`, `auth.py`).

---

## 1. What exists today (facts from the code)

- **`hearth-endpoint`** (`src/bin/hearth-endpoint.rs`, 280 lines, 3.1 MB): one process per
  sound card (`--device`, `virtual` for tests). It does broadcast discovery
  (`HEARTH-DISCOVER 1`), NTP-style clock sync, and plays through `output::local::LocalSink`
  against the shared clock offset. `--capture` offers system sound, `--format
  f32|s24|s16|flac` picks the format, `--key` / `HEARTH_KEY` gives the access key, and it
  sends `Status` (SinkStats) every ~2 s. Several cards mean several processes, each set up
  by CLI flags on that machine. There's a systemd unit in `contrib/systemd/`.
- **HEP v1** (`src/proto.rs`): TCP frames `u32 len | u8 type | payload`, messages 1–15 (Hello,
  Welcome, TimeReq/Resp, Configure, Audio f32/s16/s24/FLAC, Flush, Ping, CaptureStart/Stop/
  Data, Status). The Hello has `protocol, id, name, version, max_rate, capture, playback,
  format, key, kind`. Browsers speak it over a WebSocket and the Android app speaks it too.
- **Server side** (`src/endpoint.rs`): `serve()` registers one `Output` (`ep:<id>`,
  `OutputKind::Endpoint`, `synced: true`, sink `output::net::NetSink`) per connection. It also
  registers a `capture::Source` with `LoopRule::Output` when `capture: true`, handles a
  reconnect with the same id by replacing the old one, and answers time requests.
- **Live inputs** (`src/capture.rs`): `Source` registry with a `Backend` trait (start/stop on
  demand, captures only while a zone listens). The format is **fixed at 48 kHz s16 stereo**
  (`RATE`, `CHANNELS`, 20 ms chunks). If a listener lags more than 25 chunks, audio is
  dropped. Sources are the server's own system sound (`pw-record`, falling back to `parec`;
  `HEARTH_CAPTURE_CMD` overrides) and endpoints. **There are no audio inputs** (line-in, mic,
  ADC) anywhere yet. `GET /api/inputs` lists sources, and the UI shows them under Radio → Live
  inputs.
- **Local outputs** (`src/output/local.rs`): cpal/ALSA. `list_devices(all)`, `max_rate(id)`,
  `LocalSink`, and the `virtual` device. They're found once at startup (`config.local_outputs`,
  `all_alsa_devices`), with no hotplug.
- **Per-output features live on the server**, on `Output`: volume and range, mute, EQ,
  calibration latency, sync offset, enabled/disabled (`settings.disabled_outputs`), zone
  membership, signal path and health (from `SinkStats`). A bridge output that is an `Output`
  backed by `NetSink` gets all of these for free.
- **Settings → Speakers** groups outputs by kind. The "Hearth endpoints" group is described as
  "Machines running hearth-endpoint…" in `web/app.js`. You can rename zones
  (`/api/zones/{id}/name`) but not outputs.
- **Dependencies blocking a lean split.** `audio::Format` sits in `audio.rs`, next to the
  symphonia decoders. `proto.rs` uses `output::SinkStats`. `output/mod.rs` (the `Sink` trait)
  uses `signalpath::Step` and `eq`. `capture.rs` uses `output::{Output, OutputKind}` for
  `LoopRule`. The bridge binary links the whole `hearth` lib today. Dead code is stripped,
  but the boundary isn't enforced.

---

## 2. Target architecture

```
Cargo workspace (root Cargo.toml = package "hearth" + [workspace])
├── crates/hearth-core/     shared, no server deps (no rusqlite/axum/symphonia/tokio)
│   ├── format.rs           Format, SampleFormat
│   ├── proto.rs            HEP messages (moved), new bridge messages (§3)
│   ├── clock.rs  dsp.rs  flac.rs        (moved)
│   ├── sink.rs             Sink trait, SinkStats, signal-path Step types (moved)
│   ├── devices.rs          sound cards and inputs: list, describe, watch (hotplug), fakes
│   ├── playback.rs         LocalSink (moved from output/local.rs)
│   ├── input.rs            NEW: audio-in capture at native rate (cpal input streams)
│   ├── system_sound.rs     pw-record/parec process + chunk reader (moved from capture.rs)
│   ├── timesync.rs         client-side NTP-style estimator (moved out of hearth-endpoint)
│   └── client.rs           NEW: HEP client session (connect, discover, sync, reconnect)
├── crates/hearth-bridge/   bin "hearth-bridge" (+ "hearth-endpoint" alias for one release)
└── src/  (server, as today) re-exports core modules: `pub use hearth_core::{proto, clock, …}`
          so `crate::proto::…` paths keep working; Output, zones, capture registry,
          LoopRule, endpoint.rs, NEW bridge.rs stay here.
```

The rule: **anything that touches a device, a capture, the protocol or the clock is in
`hearth-core`**. The server and the bridge both call the same `devices::list()`,
`input::open()`, `system_sound::spawn()`, `playback::LocalSink` and `proto`. Server-only
concepts stay in the server: `Output`, zones, the source registry, loop rules, settings, API.

### 2.1 How a bridge talks to the server

1. **Control connection** (one per bridge): `Hello { kind: "bridge", id, name, version,
   protocol: 1, key, … }`. It handles clock sync (time requests), the device list, the
   configuration from the server, inputs (start/stop/data), status and keepalive.
2. **One output connection per enabled sound card**: a normal HEP endpoint Hello with
   `parent: <bridge id>` and `device: <device id>`, id `<bridge id>/<device id>`. On the server
   it goes through the existing `serve()` → `NetSink` → `Output`. That keeps everything that
   works today (formats, FLAC, flush, status, health, max rate, reconnect) on one tested path.
   It also gives each card its own TCP stream, so a slow card can't hold up another. These
   connections don't send time requests. They use the offset from the control connection,
   which keeps all cards on a bridge on exactly the same clock estimate.

Why not put everything on one connection: it would need a stream id in every audio frame,
new flow control, and a second `NetSink`. The win is a few idle sockets, which isn't worth it.

### 2.2 Who decides what

- The **server** is the source of truth for configuration, stored in a new `bridges` settings
  table. It holds which cards and inputs are on, output and input names, the output format,
  and whether system sound is offered. The bridge gets it in a `BridgeConfig` message after
  the Hello and whenever it changes.
- The **bridge's local flags** can only restrict, never add. Examples: `--only-device`,
  `--no-inputs`, `--no-system-sound`. Whoever runs the machine keeps the final say over what
  can leave it.
- The bridge has **no listening port**. It only connects out to the server it was pointed at
  or found, and authenticates with the access key. So remote configuration adds no new attack
  surface on the bridge machine.

---

## 3. Protocol additions (HEP v1, backwards compatible)

Old endpoints, the Android app and browsers keep working unchanged. New fields are optional.
New message types are only sent to peers that announced `kind: "bridge"` or `parent`.

| type | dir | payload |
|---|---|---|
| Hello (1) | ep→srv | new optional fields: `kind: "bridge"`; for output connections `parent`, `device` |
| 16 Devices | ep→srv | JSON `{outputs:[{dev, name, max_rate, rates[], bits, default}], inputs:[{dev, name, kind:"system"\|"input", rate, rates[], channels, bits}]}`, sent after Welcome and again on every hotplug change |
| 17 BridgeConfig | srv→ep | JSON `{outputs:{dev:{enabled, format}}, inputs:{dev:{enabled}}}` |
| 18 InputStart | srv→ep | JSON `{dev, rate, channels, format:"s16"\|"s24"\|"flac"}` |
| 19 InputStop | srv→ep | JSON `{dev}` |
| 20 InputData | ep→srv | `u16 dev_index, i64 captured_at (server clock ns), payload` (s16 / packed s24 / FLAC frames, `flac.rs`) |

- `dev_index` is the input's position in the last `Devices` message. Every `Devices` message
  starts a new numbering, and the server drops `InputData` for unknown indices.
- `captured_at` lets the server correct drift (§4.3) and see how late live audio arrives.
- System sound on a bridge is the input `dev: "system"`, sent at 48 kHz, so messages 9–11 are
  only for old endpoints. The server keeps handling them.
- `SinkStats` (`Status`, type 15) gets optional `device_rate`, `device_bits`, `bit_perfect`,
  so the signal path for a bridge card is as detailed as for a server card.

---

## 4. Design details

### 4.1 Device listing and hotplug (core, used by both)
- `devices::list()` returns sound cards (output) and inputs (cpal input devices). It also
  returns system sound if `pw-record`/`parec` exist or `HEARTH_CAPTURE_CMD` is set. Each
  entry has a stable id (ALSA name, as today), a friendly name, and its supported rates and
  bits.
- `devices::watch(interval)` polls every 3 s and reports added and removed devices, because
  cpal has no hotplug events on ALSA. The bridge sends `Devices` when something changes. The
  server uses the same watcher for its own cards, which adds hotplug on the server as a side
  effect: a USB DAC plugged in later shows up.
- When a card disappears, its output connection closes and the output leaves its zone, as
  when an endpoint disconnects. When it comes back with the same id, it gets its settings
  back.
- The rule for "which ALSA ids" (`all_alsa_devices`) moves into core and becomes a bridge
  flag `--all-devices`.

### 4.2 Audio in (core `input.rs`, server and bridge)
- `input::open(dev, want)` opens a cpal input stream at the device's **native** rate and
  format (up to 192 kHz, 24-bit). It returns a reader of timestamped f32 chunks (20 ms) with
  dropout counts.
- **Opened only while a zone plays it**, like system sound today. An input is never opened
  just to list it.
- **Privacy default.** Each input is **off until switched on once** in Settings → Speakers,
  because a mic could otherwise be recorded from anywhere on the network. System sound keeps
  its current behaviour (offered when available). While an input records, the UI shows a
  recording dot on it, in Live inputs and in Devices.
- **Feedback rule**: the existing `LoopRule` stays for system sound (playing a machine's
  system sound back onto that machine feeds back). Line-in and mic inputs have **no** block,
  because a turntable on a bridge's ADC playing through that same bridge's DAC is a normal
  setup. Mics get a warning ("may feed back if the speaker is in the same room") but aren't
  refused.

### 4.3 Live sources at any rate (server `capture.rs`)
- `Source` gets a `Format` instead of the fixed `RATE`/`CHANNELS`. The zone player already
  resamples to the output (`dsp::Resampler`, outputs' `max_rate`), so a 96 kHz input plays
  as 96 kHz where the output allows it.
- **Drift correction.** A capture card's clock and Hearth's reference clock drift apart
  (±100 ppm is about 0.1 s over a 20-minute LP side). Today a lagging listener drops whole
  chunks, which you'd hear. New (as built, `capture::Slip`): every chunk carries its arrival
  time (`captured_at` from a bridge, else the time it arrived). Chunks are never early, only
  late by a varying amount, so the lowest lateness over the last three seconds shows the
  source's clock without the jitter. When it has moved 0.5 ms from where it started, one
  frame is dropped (source fast) or repeated (source slow), at most one per 20 ms chunk (up
  to 1000 ppm). This is the same technique the sound-card sink uses. Every other sample
  passes unchanged, so inputs stay bit-exact, which a resampler nudge wouldn't. Dropping
  whole chunks (backlog over 0.5 s) remains the last resort.
- Signal path source step: "Line in · USB Audio CODEC · 96 kHz/24-bit", rated lossless, with
  FLAC transport over the network shown as lossless.

### 4.4 Bridge program (`crates/hearth-bridge`)
```
hearth-bridge [--server host[:port]] [--name "Kitchen"] [--id kitchen] [--key …|HEARTH_KEY]
              [--only-device ID]… [--all-devices] [--no-inputs] [--no-system-sound]
              [--state ~/.local/state/hearth-bridge.toml] [--list-devices]
              [--device ID]        # single-card mode, today's hearth-endpoint behaviour
```
- Finds the server by broadcast if `--server` is missing (`HEARTH-DISCOVER 2`, the JSON
  reply). It reconnects with backoff and keeps outputs, inputs and capture in step with the
  current `BridgeConfig`.
- The state file only holds what the bridge needs offline: a stable generated id (so
  renaming the host doesn't create a new bridge) and the last known server address.
  Configuration lives on the server.
- `hearth-endpoint` stays one release as a thin alias binary. It maps `--device X` to
  single-card mode, `--capture` to "offer system sound", and `--format` to the requested
  format, then prints a one-line deprecation note.
- `contrib/systemd/hearth-bridge.service.in` plus `install.sh` replace the endpoint unit. The
  installer migrates an existing `hearth-endpoint.service` config by mapping its flags.
- Linux first, since system sound needs PipeWire/PulseAudio. cpal also covers macOS and
  Windows for cards and inputs, but system-sound capture there needs its own backend: out of
  scope here, noted in §7.

### 4.5 Server side (`src/bridge.rs`, API, UI)
- `bridge.rs` handles `kind: "bridge"` Hellos. It keeps a registry (`BridgeInfo`: id, name,
  host, version, connected since, devices, config), loads and saves config in the settings
  table `bridges`, sends `BridgeConfig`, and registers each enabled input as a
  `capture::Source` with a `BridgeInput` backend (InputStart/InputStop over the control
  connection, `InputData` → `Source::publish`).
- Output connections with `parent` go through `endpoint::serve()` as today. The output gets
  `bridge: Some(id)` in `OutputInfo`, and its name is "<bridge> · <card>", e.g.
  "Kitchen · USB DAC", unless renamed.
- **The server's own devices use the same model.** "This server" appears as a built-in
  bridge in the UI with its cards and inputs. Its inputs are opened through the same core
  `input.rs`. Config: `inputs = true` (offer the server's own audio inputs; each one still
  has to be switched on once) next to `local_outputs`.
- API:
  - `GET /api/bridges`: bridges incl. "this server", their devices, config and connection.
  - `PUT /api/bridges/{id}/devices/{dev}` with `{enabled?, name?, format?}`.
  - `DELETE /api/bridges/{id}`: forget an offline bridge and its settings.
  - `PUT /api/outputs/{id}/name`: rename any output (new, useful for all kinds).
  - Event `bridges_changed`.
- Settings → Speakers: **Bridges** replaces "Hearth endpoints". Each bridge is a card with its
  name (editable), host, version, online state and format, followed by its sound cards and
  inputs. Each row has a toggle, a name, its quality, and a recording dot when active.
  Old-style endpoints (the Android app, `hearth-endpoint` before upgrade) are listed as
  "Endpoints" below. Zone pickers and Live inputs need no new UI, because bridge outputs and
  inputs are ordinary outputs and sources.
- A bridge on the same machine as the server would duplicate the server's own cards. The
  server notices (same host id in the Hello) and shows a note. It doesn't hide anything
  automatically.

### 4.6 Silent testing
- **Fake devices in core**: `HEARTH_FAKE_DEVICES=<file.json>` replaces the real device list,
  for the server and the bridge alike. Example: `{"outputs":[{"dev":"virtual-1",…}],
  "inputs":[{"dev":"vin-1","rate":96000,"bits":24,…}]}`. The file is re-read by the watcher,
  so tests do hotplug by rewriting it. Virtual outputs are paced like the current `virtual`
  device. Virtual inputs produce a **deterministic, inaudible test pattern** (a counter in the
  low bits, about −130 dBFS), so tests can check bit-exact transport, including FLAC at
  96/24.
- System sound in tests: `HEARTH_CAPTURE_CMD`, as today.
- Never real cards or inputs. Suites refuse to start the bridge without
  `HEARTH_FAKE_DEVICES`. Audio only ever reaches virtual or null devices.

---

## 5. Phases

Each phase ends with `tests/run.sh` green, the docs updated, and the user's server restarted
on the new build. Commit only when asked.

### Phase 1: Workspace and `hearth-core` (no behaviour change)
- Make the root a workspace and create `crates/hearth-core`. Move `proto`, `clock`, `dsp`,
  `flac`, `Format`/`SampleFormat` (out of `audio.rs`), `Sink`/`SinkStats`/signal-path step
  types (out of `output/mod.rs`, `signalpath.rs`), `LocalSink` with `list_devices`/`max_rate`,
  the system-sound process and chunk reader, and the client time-sync estimator. The server
  re-exports them so `crate::…` paths keep compiling. Fix the dependency knots from §1.
- Move `hearth-endpoint` to `crates/hearth-bridge` (still the same program for now).
- **Done when**: all tests pass unchanged; `cargo tree -p hearth-bridge` has no rusqlite,
  axum, symphonia, tokio or lofty; the bridge binary is smaller than today's 3.1 MB
  endpoint; `cargo build -p hearth-core` builds on its own. A unit test in core checks that
  proto encode/decode is unchanged (golden bytes for each message).
- *As built:* root `Cargo.toml` is the server package plus `[workspace]` with shared
  `[workspace.dependencies]` and `default-members = [".", "crates/hearth-bridge"]`, so
  `cargo build --release` builds both programs. Core modules: `clock`, `dsp`, `flac`,
  `format` (`Format`), `playback` (was `output/local.rs` minus `discover`), `proto`, `signal`
  (`Quality`, `Step`, `combine`, labels, resample/channel steps), `sink` (`Sink`,
  `SinkStats`), `system_sound` (capture process, `available()`, chunk reader, `RATE` …),
  `timesync`, plus `hostname()`. The server re-exports them (`pub use hearth_core::{clock,
  dsp, flac, proto}` in `lib.rs`; `audio::Format`, `output::{Sink, SinkStats}`,
  `output::local::*`, `signalpath::*`, `capture::{RATE, …}`), so no call sites changed.
  `crates/hearth-bridge` still builds the binary `hearth-endpoint` (2.9 MB, was 3.1 MB); its
  tree has no rusqlite/axum/symphonia/tokio/lofty/hyper/ureq/rustls. symphonia is only a
  dev-dependency of core (FLAC cross-check). `tests/run.sh` runs `cargo test --workspace --lib`.

### Phase 2: Audio in on the server
- Core: `devices.rs` (listing incl. inputs, the fake-devices file, polling watcher) and
  `input.rs` (native-rate capture). Server: `Source` with a `Format`, drift correction (§4.3),
  local inputs registered as sources, off until enabled, config `inputs`, hotplug of the
  server's own cards and inputs, recording indicator data in `/api/inputs`.
- UI: inputs in Settings → Speakers under "This server" (toggle and name), quality and
  recording dot in Live inputs, mic feedback warning. Signal path step for inputs.
- Tests:
  - suite `inputs`: a fake 96/24 input arrives bit-exact at a null output;
  - it's opened only while played, refused while off, and toggling is saved;
  - hotplug adds and removes an input and a card;
  - drift: a fake input running 0.05 % fast plays for 10 simulated minutes with no dropped
    chunks;
  - jsdom `inputsgui`;
  - unit tests for the drift controller and the device diff.
- *As built:*
  - **Core.** `devices.rs` provides `outputs()`, `inputs()` (an input's capture format is
    read once when it appears; listing records nothing), `Snapshot`/`diff`/`watch` (3 s poll)
    and `HEARTH_FAKE_DEVICES` (re-read on every poll; only `virtual…` ids; inputs may set
    `drift_ppm`). `input.rs` provides `open(dev, on_chunk, on_end)`: cpal input stream at the
    picked config. Direct `hw:` devices get the highest rate ≤ 192 kHz, ≤ 2 channels and the
    widest integer format; shared devices get their default. Virtual inputs send
    `pattern(n) = (n % 251) − 125` LSB at 24 bits. `virtual-…` cards play through the paced
    virtual sink.
  - **Server.** `capture::Source` has `kind` (system/input), `format`, `bits`;
    `Captured { at, samples }`; `LoopRule::None`; `Slip` (above), used in `audio.rs`. Live
    sources' start, stop, add and remove send `inputs_changed`. `src/inputs.rs` handles
    on/off, names (settings kv `inputs`) and registration (`in:<device id>`); its backend
    drops captures on a helper thread, because stop can come from the capture thread itself.
    Unregistering a running source now also stops its capture. `main.rs` takes one device
    snapshot for startup and the watcher (cards added or removed become outputs; inputs
    follow). Config `inputs = true`.
  - **API.** `GET /api/inputs` gains `kind, rate, channels, bits, enabled, own,
    device_name`; `?all=true` adds own inputs that are off. New:
    `POST /api/inputs/{id}/enabled|name`.
  - **UI.** Settings → Speakers gets an "Audio inputs" group above the output groups (switch,
    rename, format, feedback hint, recording dot; follows `inputs_changed`). Radio → Live
    inputs shows a mic icon and quality and updates live. New `i-mic` icon (60 symbols;
    the Lucide set keeps Hearth's mic until `build_lucide.py` maps one).
  - **Signal path.** Source step "Audio input" (lossless) with "<name> · 96 kHz · 24-bit ·
    stereo".
  - **Tests.** Suites `inputs` (30 checks, Python HEP endpoint asking for s24) and
    `inputsgui` (21). Unit tests: drift 500 ppm fast / 300 ppm slow / 0 over 10 simulated
    minutes with 30 ms jitter, single-frame slips, device diff, fake file, virtual input
    pacing. Test servers default to `inputs = false`.

### Phase 3: Bridge protocol and server registry
- Proto messages 16–20, optional Hello fields, the SinkStats extension. Server `bridge.rs`,
  the `bridges` table, `BridgeConfig` push, output connections with `parent`, `BridgeInput`
  backend, API and `bridges_changed`.
- Tests: a Python fake bridge (`tests/fakes/fake_bridge.py`, speaks HEP) checks:
  - devices are registered, and enabling a card makes an output appear;
  - disabling makes it disappear and the config comes back after reconnecting;
  - input start/stop and `InputData` in s16, s24 and FLAC;
  - unknown `dev_index` is dropped, and a bad key is refused;
  - old endpoints are unaffected (the existing suites).
- *As built:*
  - **Protocol** (`hearth-core` `proto.rs`).
    - Hello gains `parent`, `device`, `host`.
    - New messages: 16 `Devices` (outputs `{dev, name, max_rate}`, inputs `{dev, name, kind,
      rate, channels, bits}`), 17 `BridgeConfig` (`outputs: {dev: {enabled, format?}}`,
      `inputs: {dev: {enabled}}`), 18 `InputStart {dev, rate, channels, format}`,
      19 `InputStop {dev}`, 20 `InputData`.
    - Deviation from §3: InputData is `u16 index, u8 format, i64 captured_at, data`. The
      format byte (0 f32, 1 s16, 2 s24, 3 FLAC) makes it self-describing.
    - `SampleFormat::{encode, decode, code, from_code, name}`.
    - `SinkStats` gains `device_rate`, `device_bits`, `bit_perfect` (LocalSink fills them;
      NetSink uses them for `bit_perfect()` and a resample step "on the endpoint").
  - **Server: `src/bridge.rs`.**
    - Registry: `saved` from the `bridges` table plus `online` (control conn, devices, card
      conns).
    - `serve()` handles the control connection: time sync, Devices (sanitised; stored device
      names; cards no longer listed lose their connection; config push; inputs registered),
      InputData (`captured_at` used if within 5 s of now).
    - `admit_card()` checks a card Hello. The server sets the card's id (`<key>/<dev>`), name
      ("Bridge · Card"), format and output id `br:<key>:<dev>`.
    - `card_connected`/`card_gone` remember card conns. Renaming, a format change or
      switching off closes the card's conn; the bridge reopens it if it's still on.
    - Defaults: cards on, system sound on, audio inputs off.
    - Inputs: `bi:<key>:<dev>`. Audio inputs are asked for as FLAC, system sound as s16.
      System sound gets `LoopRule::Bridge(key)` (all of that bridge's cards).
    - `same_machine` compares the Hello `host` with /etc/machine-id.
    - `OutputInfo.bridge`. Event `bridges_changed`.
  - **Endpoint server.** `connection()` dispatches bridges vs cards vs plain endpoints. The
    writer thread now shuts the socket when it stops, so a connection closed by the server
    ends at once.
  - **API.**
    - `GET /api/bridges` (incl. `server` with local cards and inputs).
    - `PUT|DELETE /api/bridges/{id}`.
    - `PUT /api/bridges/{id}/devices/{dev}` with `{enabled, name, format}`. For `server`:
      inputs on/off/rename, cards on/off.
    - Output rename (`PUT /api/outputs/{id}/name`) is left for phase 5.
  - **Tests.** Suite `bridge` (39 checks, with an access key) and a Python fake bridge that
    sends s24/s16 input. FLAC transport for inputs is covered by unit tests now and end to
    end by the real bridge in phase 4. Unit tests cover the bridge messages and fixed
    bytes, lossless input formats, ids/defaults and device sanitising.

### Phase 4: The `hearth-bridge` program
- The client session in core (`client.rs`: discovery, connect, time sync, reconnect),
  multi-card handling with one output connection per enabled card, inputs and system sound,
  the hotplug watcher, local restricting flags, the state file, single-card mode, and the
  `hearth-endpoint` alias. Then systemd unit, installer migration, README run instructions.
- Tests: suite `bridge` runs the real `hearth-bridge` against the server with
  `HEARTH_FAKE_DEVICES` (2 cards, 1 input, fake system sound) and checks:
  - both cards become outputs, can be grouped, and stay in sync (status sync error);
  - enabling and disabling from the API, and hotplug by rewriting the file;
  - the input plays bit-exact;
  - `--only-device` beats the server config;
  - restarting the bridge keeps the same id and settings;
  - the alias with old flags still works.

  The existing endpoint suites (`capture`, `flac`, `health`, `auth`) move to `hearth-bridge`.
- *As built:*
  - **Core.** `client.rs` has `discover`, `resolve`, `connect` and `machine_id`. Time sync
    stays in `timesync.rs`.
  - **`crates/hearth-bridge`.**
    - Code layout: `lib.rs` (`Options`, `run`, `print_devices`), `main.rs` (the
      `hearth-bridge` CLI) and `bin/hearth-endpoint.rs` (the old flags mapped to single-card
      mode: `--capture` → system sound, no audio inputs, id `<host>-<device>`, deprecation
      warning).
    - Session: the control connection does time sync (burst, then 1 s). On Welcome it sends
      Devices and starts a 3 s device poll that re-sends on change.
    - `BridgeConfig` opens and closes card threads. Each card thread reconnects with backoff
      while the card is on; a format change restarts it.
    - `InputStart` starts system sound (`spawn_system_capture`) or `input::open`, encoded in
      the requested format, with `captured_at` = local now + offset.
    - Card connections send Ping + Status every 2 s and play only once the clock is synced.
    - State file `~/.local/state/hearth-bridge/state.json` (or `--state`) holds the id
      (`<host>-<6 hex>`) and the last server.
    - `max_rate` per card is read once (it opens the device).
    - Binary 3.5 MB; still no server-only dependencies.
  - **Server.**
    - A bridge with exactly one card (no custom card name) names the output after the
      bridge.
    - A card's format is the server's choice, else the one in its Hello (the bridge's
      `--format`).
  - **systemd.** `hearth-bridge.service.in`. `install.sh bridge "args"` and
    `install.sh migrate` (maps an installed hearth-endpoint unit's flags; the old unit file
    is left in place).
  - **Tests.**
    - Suite `bridgeprog` (28 checks): state-file id, two cards grouped in sync (< 2 ms),
      card off, FLAC card, audio input bit-exact through FLAC, system sound with the loop
      rule, hotplug, `--only-device`, restart keeps settings. The real bridge only runs with
      `HEARTH_FAKE_DEVICES`.
    - The old endpoint suites run on the alias. `capture` was updated to the new ids. In
      `health`, the bridge reports health on its own every 2 s, so the warning arrives
      sooner; the test now waits 3 s before the next playback.
    - The double-lock deadlock found by `bridgeprog` is fixed (never take a parking_lot
      mutex twice in one statement).

### Phase 4b: Hardware and system volume (added 2026-11-22 at the user's request)
Before, bridge cards and the server's own cards always used software volume: Hearth scaled
the samples. Now a card with its own volume control uses it, unless switched off per card.
Benefits: bit-perfect to the DAC, no lost resolution at low volume, and the machine's volume
keys and Hearth's slider stay in step.
- *As built:*
  - **Core: `mixer.rs`.**
    - `Mixer::find(dev)` picks the control:
      - direct `hw:` cards (device 0 only): the ALSA simple-mixer element, first of Master,
        PCM, Speaker, Headphone, Digital, Playback with playback volume;
      - `default`/`alsa:default`/`pipewire`/`pulse`: system volume via `wpctl`, falling back
        to `pactl`;
      - fake cards: `"mixer": "<file>"` in `HEARTH_FAKE_DEVICES`.
    - Levels are 0–100. ALSA elements wider than 24 dB use a "mapped" (loudness-like) scale,
      narrower ones raw steps. Mute uses the playback switch, else minimum volume.
    - `Control::start(mixer, poll, on_change)` runs one thread per card: it applies the
      newest requested level and polls every second. Changes made on the machine are
      reported; its own changes (read back after setting) are not.
  - **Protocol.**
    - `OutputDevice.volume_control` (description).
    - `OutputConfig.device_volume`.
    - Message 21 `Volume {dev, volume, muted}`, both ways.
  - **Server.**
    - `Output.volume_ctl` is now switchable (`attach_volume`/`detach_volume`), so outputs
      stay `synced`. `OutputInfo` gains `volume_control` and `device_volume`.
    - The choice is stored per output id (`output_settings.device_volume`, NULL = on).
    - Server cards: `local::setup_volume` at startup and for hotplugged cards.
    - Bridge cards: `Card::setup_output` sends `Volume` over the bridge's control connection,
      and the bridge's level reports update the slider.
    - Switching to software volume leaves the mixer as it is and puts Hearth at 100 %, so
      loudness doesn't jump. Switching back takes the mixer's level.
    - The volume range maps onto the mixer as for Sonos.
    - Signal path: "Volume N on the device", rated neutral, so the path stays lossless.
      Virtual cards no longer show "System mixer".
    - API: `PUT /api/bridges/{id|server}/devices/{dev}` with `{device_volume}`.
  - **Bridge.** It reports `volume_control` per card (looked up once). Where the config
    asks for it, it runs a `Control`, reports the level when it starts and on local changes,
    and applies `Volume` messages. Otherwise it never touches the mixer.
  - **Tests.** Suite `volume` (25 checks, fake mixers): a server card and a real bridge
    card; volume, mute, knob changes coming back, lossless path, range, switching to
    software and back, cards without a mixer. Unit tests: tool output parsing, card/element
    rules, mapping, the fake mixer, Control (latest wins, no echo).
  - **Note.** On a desktop, the `default` card's slider *is* the system volume (it moves
    everything playing there). Switch that card to software volume if that's unwanted (UI
    in phase 5).

### Phase 5: Web UI for bridges
- Settings → Speakers "Bridges" (§4.5): bridge cards, device rows, rename for bridges and
  outputs, format, forget an offline bridge, and the duplicate-host note. Output rename
  everywhere (zone picker, signal path, health). The empty-zones text points at
  `hearth-bridge`.
- Tests: jsdom `bridgesgui` against the fake bridge: toggles make outputs appear, a rename
  shows up in the zone picker, the recording dot appears while an input plays, and the page
  updates live on `bridges_changed`. A screenshot check in the emulator WebView for layout on
  a phone.

- *As built:*
  - **Settings → Speakers.**
    - A "This server" section lists its sound cards (show/hide, rename, volume source,
      sync, range) and audio inputs (on/off, rename, quality, recording dot).
    - Then one section per bridge: status dot, name with rename, address and version (or
      "offline · last seen …" plus Forget), and a note when it runs on the server's machine.
    - Bridge cards: on/off, rename, format (f32/s24/s16/FLAC), volume source, plus sync and
      range once the card is connected. Bridge inputs: on/off, rename, quality, recording
      dot; system sound is labelled "what this machine plays".
    - The remaining groups stay as before. "Hearth endpoints" became "Other endpoints"
      (Android app etc.), without bridge cards.
    - Device rows got a second line for controls (`.device-row.stack`), so names aren't
      squeezed on phones. The page updates on `bridges_changed`, `inputs_changed` and
      `outputs_changed`.
  - **Volume source** (user request): a select per card with its own control, "Volume:
    card mixer “PCM”" vs "Volume: software (Hearth)", for this server's cards and for bridge
    cards.
  - **Output rename everywhere.**
    - `PUT /api/outputs/{id}/name`; empty restores the device's name.
    - `Output.name` is now changeable, with `device_name` kept. `OutputInfo` gains
      `device_name`.
    - Stored like a single speaker's zone name (the same names map), so renaming a
      one-speaker zone renames the speaker and vice versa. Custom names are applied when an
      output registers.
    - Bridge cards are renamed through the bridge API, which composes "Bridge · Card".
  - **Text.** The empty-zones message points at hearth-bridge.
  - **Tests.**
    - Suite `bridgesgui` (30 checks): a Python fake bridge started by the test, plus a fake
      server card with a fake mixer. Covers the volume source on server and bridge cards,
      card on/off, rename (output and zone list), format, input on, bridge rename, renaming
      any output and resetting it, live offline, and Forget.
    - `inputsgui` was adjusted.
    - Visual check in the emulator on a phone screen (server and bridge sections).

### Phase 6: Parity check and docs
- Go through every per-output and per-input feature on a bridge card, a server card, a bridge
  input and a server input. Output features: grouping and sync, transfer, volume and range,
  mute, EQ, ReplayGain, crossfade, signal path incl. device bits and bit-perfect, health,
  calibration, sync offset, alarms. Input features: live inputs in alarms, feedback rules.
  Fill any gap, and add a test row for each to the `bridge` suite.
- README (roadmap, run instructions, protocol table), `tests/README.md`,
  `hearth.example.toml` (`inputs`), and the deprecation note for `hearth-endpoint`.

- *As built:*
  - **Suite `parity`** (25 checks) runs a real `hearth-bridge` with virtual devices. Covered:
    - a mixed group with a server output, playing in sync;
    - transport and lossless rating in the signal path; health;
    - software volume and mute; EQ; ReplayGain;
    - renaming and changing the format while playing, with no reconnect and no interruption;
    - sync offset; calibration start; transfer from a server zone;
    - an alarm on the bridge card whose source is the bridge's line in (volume set,
      recording);
    - a bridge restart: name, format, EQ, sync offset, software volume and group come back.

    Device volume is covered by `volume`, system sound and the feedback rule by `bridge` and
    `bridgeprog`. Crossfade isn't a Hearth feature, so there was nothing to check.
  - **Gaps found and fixed.**
    - *Reconnects reset volume and broke groups.* An endpoint or bridge card that reconnects
      used to come back at 100 % software volume and alone. Now `ZoneManager` remembers volume,
      mute and zone partners of outputs that went away (10 min) and gives them back. This
      also helps the Android app and browsers on flaky Wi-Fi.
    - *Renames and format changes forced a reconnect.* Renaming a bridge or card and changing
      a card's format no longer reconnect it:
      - `Output.device_name` is changeable (`set_device_name`; a custom name stays);
      - `EndpointConn.format` is switchable (endpoints decode every audio type);
      - the bridge keeps the card connected and only remembers the format for a later
        reconnect.
  - **Docs.** README roadmap and API, `tests/README.md`, this plan. `hearth.example.toml`
    already has `inputs`; the `hearth-endpoint` deprecation is in the README run
    instructions.

---

## 6. User decisions (2026-11-22)

1. **The bridge replaces `hearth-endpoint`.** One program; `--device X` keeps the single-card
   behaviour; `hearth-endpoint` stays one release as an alias.
2. **Cargo workspace** with a shared `hearth-core` crate. Server and bridge are separate
   crates and programs, and the bridge doesn't link server-only dependencies.
3. **Local devices only.** The bridge offers its sound cards, system sound and audio inputs.
   It doesn't relay network speakers (UPnP/Cast/MPD), which stay with the server.
4. **Audio in at native rate, lossless.** Up to 192 kHz/24-bit, sent as FLAC. System sound
   stays at 48 kHz.

Choices made in this plan that the user may still change: inputs are off until switched on
once (privacy); the bridge config lives on the server, and local flags can only restrict; one
output connection per card rather than a multiplexed one.

---

## 7. Later / out of scope

- System-sound capture on macOS (ScreenCaptureKit/aggregate device) and Windows (WASAPI
  loopback). Cards and inputs work there through cpal once someone builds and tests it.
- Prebuilt bridge binaries for Raspberry Pi (`aarch64-unknown-linux-gnu`). Phase 1 makes it
  possible, but it needs a cross linker on the host.
- Relaying network speakers through a bridge (declined for now, decision 3).
- Bridge in the Android app (it already is an endpoint; it could announce `kind: "bridge"`
  later to offer the mic as an input).
