# Plan: Roon/RAAT-inspired features for Hearth

Status: **done** (2026-11-28): phases 1–4 and 7 built (2026-11-21); the optional phases 5–6 are dropped (you decided on 2026-11-28 not to do them). Self-contained: everything needed to
pick this up later is in this file. Background research details: `../../roon/notes.md`
(section "RAAT and the signal-path display").

---

## 0. Ground rules (carry over to every phase)

- **Inspiration only.** Hearth is an original Roon-*inspired* server in Rust, not a clone.
  Never copy Roon code, names of internal classes, protocol messages or assets. The decompiled
  Roon excerpts in `projects/roon/decomp/` are analysis material only. Don't decrypt
  `raat.dat` (encrypted Lua bundle); it isn't needed.
- **Tests must be silent**: virtual/null outputs, ALSA `null` device, fakes. Never play to or
  change the user's real Sonos speakers (Esszimmer, Esszimmer 2, Wohnzimmer). Read-only
  queries to real devices are OK when needed for diagnosis.
- **Commit only when the user asks.** Don't run `rm`; leave deletions to the user.
- The user's email and credentials never go into code, logs or requests.
- adb only against the emulator `hearth-test`, never a personal phone.
- Update `README.md` (roadmap section) and `hearth.example.toml` when adding features/options.
- Restarting the user's server after a build: stop the running
  `./target/release/hearth --config hearth.toml` (SIGTERM saves zones), then start it again
  from `projects/hearth`.

### How to build and test
- Build: `cargo build --release` (in `projects/hearth`).
- All tests: `tests/run.sh` (unit tests + ~28 suites). Single suites: `tests/run.sh netbuffer eq`.
  Set `HEARTH_TEST_DIR` to a scratch dir. Suites start their own server with a generated
  config (`server <library> [toml lines]` in `tests/run.sh`), fakes live in `tests/fakes/`,
  API tests in `tests/api/*.py`, UI tests (jsdom, real `web/app.js`) in `tests/ui/*.mjs`
  with helpers in `tests/ui/lib.mjs`. Generated test music: `tests/gen_music.sh`
  (libraries `basic`, `long`, `info`; sine tones, deterministic).
- Android: `cd android && JAVA_HOME=/opt/openjdk-bin-17 ./gradlew testDebugUnitTest assembleDebug`;
  emulator `~/Android/Sdk/emulator/emulator -avd hearth-test -no-audio`; host reachable as
  `10.0.2.2`. Debug WebView can be driven via the DevTools socket (adb forward to
  `localabstract:webview_devtools_remote_<pid>`).

---

## 1. What Roon does (the parts that matter here)

Facts from public Roon material and static analysis of Roon Server 2.75 (summarised; no code):

- **Clock ownership.** In RAAT the device's clock paces playback (pull). For groups one device
  is the clock master; others follow it and compensate drift. Sync goal ~1 ms.
- **Clock sync** is a small UDP request/response: the core sends 3 probes 5 ms apart, keeps
  the minimum-RTT sample, tracks drift (ppm). **Every reply also carries the device's output
  delay (ns)** → the core always knows each device's playback latency.
- **Buffers.** Devices get a 5 s buffer, start once 2.25 s are buffered; start time of a group
  = now + max(50 ms, slowest output delay + 20 ms), translated into each device's clock, plus
  a per-device manual "sync adjustment" (ms).
- **In-band parameters.** Volume-leveling gain (and peak) travels *inside* the audio stream at
  the sample where it applies, so devices apply it in time even with big buffers.
- **Dropouts** are reported per device (frame counts), counted on the signal path; > 3 s lost
  within 30 s kills the stream.
- **Signal path.** An ordered list of processing elements, each with a quality:
  `Low < HighQuality < Lossless < Enhanced` (+ neutral, + inactive). Path quality = minimum
  of all elements (neutral counts as Lossless); if that is Lossless and any element is
  Enhanced, the path is **Enhanced** ("processing you asked for"). Colours: purple Lossless,
  blue Enhanced, green High Quality (conversions you didn't choose), yellow Low (lossy source).
  Element rules: lossless file formats → Lossless, lossy → Low; high-quality upsampling →
  Enhanced, downsampling → HighQuality, crude resampling → Low; leveling 0 dB → Lossless,
  otherwise Enhanced; bit-perfect network transport → Lossless. Live badges on the path:
  clipping (lit for 450 ms after a clipped sample), processing speed (× real time), dropout
  count and seconds. A coloured dot in the player bar opens the path popup.
- **Audio analysis** per track: loudness (integrated), loudness range, per-channel true peak
  and sample peak, leading/trailing silence positions, and a **waveform** of 1000 points with
  two values each: peak level (30 dB scale) and "treble"/brightness (40 dB scale), drawn as the
  seek bar.

---

## 2. Hearth today (relevant parts)

Rust server `projects/hearth` (axum 0.8, tokio, rusqlite, symphonia 0.6, lofty 0.25), web UI
in `web/` (plain JS, no build step: `app.js`, `app.css`, `index.html` with SVG icon symbols),
Android app in `android/` (Kotlin, WebView + media controls + endpoint).

- **Zone player** `src/zone/player.rs` (thread per zone). Pipeline per chunk:
  decode (symphonia, `crate::decode`) → ReplayGain factor `rg_gain` (computed in
  `open_decoder` via `crate::replaygain::gain`) → fade (play-time based) → analyzer feed
  (`crate::analyzer`, spectrum for the EQ/Now Playing views) → **per sink**: output gain
  (`Output::gain()`: software volume, 1.0 when the device has its own volume control) →
  per-output EQ (`crate::eq::EqProcessor`) → `sink.write(play_at, samples)`.
  `play_at` = reference-clock ns when the frame should sound (`stream_start + frames/rate`,
  `stream_start = now + lead_ms`), plus `output::delay_plan` per output (calibrated latency
  compensation). Network-speaker-only zones may run up to `network_buffer_ms` (8 s) ahead.
  `ZoneState.stream: Option<StreamInfo { sample_rate, channels, bit_perfect }>`
  (`src/zone/mod.rs`); `bit_perfect` = every sink reports `bit_perfect()` and no EQ active.
- **Outputs/sinks** `src/output/`: `mod.rs` (`Output`, `OutputKind {Local, Endpoint, Upnp,
  Mpd, Cast, Null}`, `synced` flag, `latency_ms` from phone calibration, `delay_plan`,
  `in_sync`), `local.rs` (cpal/ALSA; sync against DAC time from driver latency; hard resync
  >20 ms with silence/skip, else one-frame drift correction), `net.rs` (`NetSink` → Hearth
  endpoints over HEP, formats f32/s24/s16/flac, resamples to endpoint `max_rate`),
  `upnp.rs` (Sonos/UPnP: live WAV via `src/stream.rs`, 16-bit S1 / 24-bit S2, ≤48 kHz),
  `mpd.rs`, `../cast.rs` (Chromecast: WAV 16-bit ≤48 kHz), `null.rs`.
  Resampler: `src/dsp.rs` windowed-sinc (`dsp::Linear` alias), used by sinks.
- **Endpoint protocol HEP v1** `src/proto.rs`: TCP frames `u32 len | u8 type | payload`.
  1 Hello(JSON: protocol, id, name, version, max_rate, capture, playback, format, key),
  2 Welcome, 3 TimeReq(t1), 4 TimeResp(t1,t2,t3), 5 Configure(rate, channels),
  6 Audio f32, 7 Flush, 8 Ping, 9–11 capture, 12 AudioS16, 13 AudioS24, 14 AudioFlac.
  Clock: the **endpoint** syncs to the server clock (NTP-style, min-RTT of last 30 samples).
  Server side `src/endpoint.rs`; Linux endpoint `src/bin/hearth-endpoint.rs` (uses
  `LocalSink`); Android `android/.../EndpointClient.kt` + `SyncedPlayer` (AudioTrack,
  `getTimestamp()`, logs "sync: avg error … hard … one-frame corrections" every 10 s).
- **Library** `src/library/` (SQLite; scan reads tags via lofty, no audio decode),
  `tags.rs` (tag categories, genres), `query.rs` (advanced search). Background workers:
  `src/metadata.rs` (artwork), `src/genres.rs` (MusicBrainz genres), `src/watch.rs`.
- **API** `src/api.rs` (`/api/...`, WebSocket `/api/ws` with `Event`s from `src/events.rs`,
  serialized `{"type": "snake_case", ...}`). Zone JSON comes from `ZoneSnapshot`
  (`src/zone/mod.rs`).
- **UI** `web/app.js`: player bar (`P.*`, seek range input `P.seek`), Now Playing view
  (`#/now`, spectrum canvas), EQ view (`#/eq`, live spectrum + level meters with clip
  warning), zone panel, Settings tabs.

---

## 3. Phases

Order chosen for value vs. effort: 1 → 2 → 3 → 4 → 7, with 5 and 6 as an optional later pair.

### Phase 1 — Signal path (model, API, UI)  ★ start here

**Goal.** For each playing zone (and each output in it), show the real processing chain with a
quality per step and an overall quality colour, like Roon's signal path, but from Hearth's own
data. Honest: show every change Hearth makes.

**Model** (new `src/signalpath.rs`):
```text
enum Quality { Low, High, Lossless, Enhanced }       // order matters for min()
struct Step { kind: StepKind, quality: Option<Quality> /* None = neutral */, label: String,
              detail: serde_json::Value }
struct Path { steps: Vec<Step>, quality: Quality /* computed */, live: Live }
struct Live { clipping: bool, dropouts: u32, dropout_secs: f64, speed: Option<f64> }
```
Rule: quality = min over steps (neutral → Lossless); if result is Lossless and any step is
Enhanced → Enhanced. Empty path → inactive (no colour).

**Steps Hearth can produce** (zone-level steps first, then per-output branch):
| Step | When | Quality |
|---|---|---|
| Source | always: codec, rate, bits, channels, bitrate; radio/live input marked | lossless codecs (FLAC, ALAC, WAV, AIFF, WavPack, APE) → Lossless; lossy (MP3, AAC, Vorbis, Opus) → Low; live input (capture) → High (s16 48 k capture) |
| ReplayGain | `rg_gain != 1` | Enhanced (shows dB, track/album mode) |
| Fade | sleep timer/alarm fade active | Enhanced (transient) |
| Software volume | output has no device volume and volume < 100 | High (shows dB) |
| EQ | per-output EQ active | Enhanced (shows band count, preamp) |
| Resample | sink resamples (rate change) | High: Hearth only resamples because a device needs it (down to `max_rate`, Sonos/Cast ≤48 kHz), never by user choice. Shows from→to and "windowed sinc". If a user-chosen upsampling option is ever added, that would be Enhanced |
| Channel mapping | mono→stereo upmix or downmix in sinks | High |
| Bit depth | sink converts to s16 (Sonos S1 WAV, Cast, HEP s16) from >16-bit source | High (dither? Hearth truncates/rounds → say "rounded to 16-bit") |
| Transport | HEP f32/s24/flac → Lossless; HEP s16 from 24-bit → High; UPnP/Sonos WAV, Cast WAV, MPD WAV: Lossless if no conversion, else covered by steps above | as stated |
| Output | device kind: ALSA hw (exclusive, bit-perfect) / shared system mixer (PipeWire → High, Roon also marks OS mixers as "can't guarantee") / endpoint / Sonos / Cast / MPD / Null | as stated |

**Where the data comes from.**
- Add `fn signal_steps(&self) -> Vec<Step>` to the `Sink` trait (default: none) so each sink
  reports its own conversions (resample from→to, channel map, sample format, transport kind).
  `LocalSink` knows exclusive `hw:` vs shared/default; `NetSink` knows format and `max_rate`;
  `UpnpSink` knows bits (16/24) and resampling; `CastSink` likewise.
- Player assembles: source (from decoder format + queue item / codec), RG, fade, then per
  output: volume, EQ, sink steps, output step. Store in `ZoneState` (new field
  `signal_path: Option<ZonePath>` with `zone_steps` + `outputs: [{output_id, steps, quality}]`
  + overall quality = min over outputs' paths). Rebuild on: track change (`open_decoder`),
  format change, EQ change (`eq_changed`), volume change, outputs change. Cheap; no per-chunk
  allocation.
- **Live badges:** clipping = any sample |x| ≥ 1.0 after gain/EQ in the player (count per
  chunk, light for 450 ms; reuse the EQ level-meter clip logic). Processing speed = decode +
  DSP time vs. audio duration (optional). Dropouts: Phase 3.

**API.** Include `signal_path` in the zone snapshot (already pushed over WebSocket on
changes). Keep `stream.bit_perfect` for compatibility. Optionally
`GET /api/zones/{id}/signal-path`.

**UI.**
- Player bar: small quality dot (colours: Lossless purple, Enhanced blue, High green, Low
  yellow, inactive grey) next to the format text; click → popover.
- Popover: vertical chain, one row per step: icon, label, detail ("FLAC 96 kHz/24-bit",
  "ReplayGain −6.2 dB (album)", "Resample 96 → 48 kHz (windowed sinc)", "Sonos Play:1 ·
  WAV 16-bit"), per-step dot; for grouped zones the chain forks into one branch per output.
  Live badges (clipping, dropouts) at the bottom. Short legend.
- Same chain on the Now Playing view (compact) and in the zone panel per output.
- Themes: colours via CSS variables so themes can override (`themes/README.md`).

**Tests.**
- Unit: quality rule (min / Enhanced exception / neutral / empty), source classification.
- API suite `tests/api/signalpath.py`: basic library + null outputs:
  FLAC 44.1/16 on null output → Lossless; MP3 → Low; enable EQ → Enhanced; volume 50 on
  software-volume output → High; 96 k file to a HEP endpoint with `max_rate` 48 k (real
  `hearth-endpoint` on ALSA null, see `tests/api/flac.py` for the pattern) → resample step
  High; ReplayGain album mode with tags (library `info` has RG tags) → Enhanced; grouped zone
  → two branches; fake renderer (`tests/fakes/fake_renderer.py`, `upnp_devices`) → 16-bit
  WAV step.
- UI suite: dot colour, popover rows, branch per output.

**Done when:** every playing zone shows a correct chain, colour and badges; suites pass.
Effort: ~1–2 days.

---

### Phase 2 — Endpoints report their output delay

**Goal.** Hearth endpoints (Linux `hearth-endpoint`, Android app) tell the server their real
playback latency continuously, like RAAT's clock replies do, so positions and mixed-group
alignment are right without phone calibration.

**Design.**
- New HEP message `15 Status` (endpoint → server), JSON:
  `{"output_delay_ns": i64, "buffered_ns": i64, "dropouts": u32, "dropout_frames": u64,
    "sync_error_us": f64}` sent every 2 s and on change. Server ignores unknown fields;
  old endpoints simply don't send it (keep protocol version 1, message is optional).
- Linux endpoint: from `LocalSink` (driver latency = playback − callback timestamp, already
  computed in `local.rs` `fill`), expose an atomic `output_delay_ns`.
- Android: `SyncedPlayer` already measures via `AudioTrack.getTimestamp()`; report latency
  (frames written − frames presented) and Bluetooth state if known.
- Server: store on the `EndpointConn` / `Output` (`Output::reported_delay_ms`), use in
  `output::delay_plan` when there is no calibration (`latency_ms == 0`), show in the signal
  path output step ("output delay 38 ms") and in Settings → Speakers.
- **Correction (found while implementing):** Hearth endpoints already compensate their own
  DAC latency (they play at `play_at` minus it), so the reported delay must NOT go into
  `delay_plan` (that would compensate twice). It is shown as information/diagnostics only;
  `delay_plan` keeps using calibrated residual latencies. Implemented as `SinkStats`
  (`src/output/mod.rs`) in HEP message 15 `Status`.
- Note: Hearth endpoints already compensate their own DAC latency when playing at `play_at`;
  the reported delay matters for (a) mixed groups with Sonos/Cast and (b) Bluetooth, where
  Android reports extra latency.

**Tests.** Unit for message encode/decode (`src/proto.rs` tests). Extend `tests/api/flac.py`
or a new suite: real `hearth-endpoint` on ALSA null → `/api/outputs` shows a plausible
reported delay. Android JVM test for the status JSON.

Effort: ~1 day.

---

### Phase 3 — Dropout / underrun accounting

**Goal.** Count and show dropouts per output (signal path badge, device list), like Roon.

**Design.**
- Define a dropout = audio that should have played but didn't (underrun → silence inserted,
  or a hard resync that skips/inserts > 20 ms).
- Local sink (`src/output/local.rs`): count hard resyncs and underruns (callback with empty
  ring buffer) → `Output::note_dropout(frames)`.
- Endpoints: via Phase 2 `Status` (`dropouts`, `dropout_frames`).
- Network speakers (Sonos/UPnP/Cast/MPD): Hearth can't see their buffer. Only server-side
  signals are available: stream session reader falling behind (data dropped from the
  60 s session buffer in `src/stream.rs`), HTTP reconnects/Range restarts → count as
  "stream interruptions" (separate label, not "dropouts").
- Keep a 30 s window per output; expose `dropouts`, `dropout_secs` (since stream start) in the
  signal path `Live`. Optional policy (configurable, default off): if > 3 s lost in 30 s,
  log a warning and suggest raising `network_buffer_ms` / `lead_ms` in the UI.

**Tests.** Unit for the window logic. API test with a deliberately stalled endpoint (pause the
`hearth-endpoint` process with SIGSTOP for 1 s → server/endpoint counts), and fake renderer
`/stall` beyond the buffer → interruption counted.

Effort: ~1 day.

---

### Phase 4 — Per-output manual sync offset

**Goal.** A per-output "sync offset" (ms, −500…+2000) the user can nudge by ear, applied on
top of calibration/reported delay, like Roon's per-device sync adjustment.

**Design.** `output_settings.sync_offset_ms` column (`src/settings.rs`, like `latency_ms`),
`PATCH /api/outputs/{id}` or `POST /api/outputs/{id}/sync-offset`, used in
`output::delay_plan` (effective latency = calibrated or reported + offset). UI: slider in
Settings → Speakers and in the zone panel for grouped zones ("Fine-tune sync"). Show in the
signal path output step.

**Note.** Roon's "clock master priority" doesn't apply: Hearth's reference is always the
server clock and every synced output corrects its own drift. No change there.

**Tests.** Extend `tests/api/calibrate.py`: offset shifts `delay_plan` (unit test in
`src/output/mod.rs` `delay_plan_lines_up_mixed_groups`) and persists across restart.

Effort: ~0.5 day.

---

### Phase 5 — (optional, pairs with 6) In-band timed parameters for Hearth endpoints

**Goal.** With deep endpoint buffers (Phase 6) EQ/volume changes would lag like they now do on
Sonos (8 s). Roon solves this by sending gain changes inside the stream at the exact sample.
For Hearth endpoints: apply software volume (and optionally EQ) on the endpoint, timed by
`play_at`.

**Design.** New HEP message `16 Params { play_at: i64, json }` with `{"gain": f32}` (and later
`{"eq": EqConfig}`); endpoint keeps a small queue and applies the parameters when the
corresponding `play_at` is reached (sample-accurate, short ramp to avoid clicks). Server: for
`NetSink` outputs with a capable endpoint (Hello field `params: true`), stop applying gain/EQ
in the player and send `Params` instead. Signal path then shows "volume on device".

**Tests.** Endpoint unit tests (gain applied at the right sample); API test with a real
endpoint writing to a file sink (add `--device file:<path>` debug sink to
`hearth-endpoint` for tests) to verify the gain change position.

Effort: ~2 days. Only worth it together with Phase 6.

---

### Phase 6 — (optional) Larger buffer for Wi-Fi endpoints

**Goal.** Hearth endpoints currently play `lead_ms` (400 ms) after decode. On weak Wi-Fi a
Roon-like deeper buffer (RAAT: 5 s, start at 2.25 s) avoids dropouts.

**Design.** Per-output `buffer_ms` setting (default = global `lead_ms`); a zone's lead =
max over its outputs (synced outputs must share one timeline). Endpoint `LocalSink` ring
buffer sized from it. Pause/seek still act immediately (Flush message). Combine with Phase 5
so volume/EQ stay responsive. Show "buffer 3 s" in the signal path.

**Tests.** Netbuffer-style test: endpoint behind the counting TCP proxy from
`tests/api/flac.py`, add an artificial stall in the proxy → no dropout with buffer 3 s,
dropout with 400 ms (Phase 3 counters).

Effort: ~1 day (+ Phase 5).

---

### Phase 7 — Audio analysis and waveform seek bar

**Goal.** Analyse every track once in the background (like the genre/artwork workers):
waveform for a Roon-style seek bar, plus loudness data that improves ReplayGain and gapless
behaviour.

**Analysis per track** (new `src/analysis.rs`, worker thread, low priority, paced, resumable):
- Decode with symphonia (existing `crate::decode`), mono-sum per block.
- Waveform: 1000 points; per point: peak (dBFS, map −30…0 dB → 0…255) and brightness (energy
  above ~4 kHz relative to total, via a simple first-order high-pass or the existing FFT in
  `src/analyzer.rs`, map 40 dB range → 0…255). Store 2000 bytes (+ version byte).
- Integrated loudness (EBU R128 / ITU-R BS.1770: K-weighting biquads, 400 ms blocks,
  −70 LUFS absolute gate, −10 LU relative gate), loudness range (LRA), sample peak, true
  peak (4× oversampling with the existing sinc resampler), leading/trailing silence
  (first/last frame above −60 dBFS).
- Table `track_analysis(path PRIMARY KEY, mtime, version, waveform BLOB, lufs REAL,
  lra REAL, peak REAL, true_peak REAL, silence_start_ms INTEGER, silence_end_ms INTEGER)` —
  keyed by path + mtime so rescans keep it. Re-analyse when mtime changes or version bumps.
- Config: `audio_analysis = true` (default), `analysis_threads = 1`. Progress in
  `/api/status` and Settings ("Analysed 812 of 1390 tracks").

**Uses.**
1. **Waveform seek bar** in the player bar and Now Playing: canvas drawing peaks as bars,
   colour/brightness from the treble value, played part in accent colour, hover shows time.
   API: `GET /api/tracks/{id}/waveform` → base64 or binary (2001 bytes), cached by the
   browser (ETag = mtime+version). Radio/live inputs: no waveform (plain bar).
2. **ReplayGain fallback**: tracks without RG tags get gain from measured loudness
   (target −18 LUFS, like ReplayGain 2.0), album gain from the album's combined loudness;
   peak from true peak. Shown as "ReplayGain (measured)" in the signal path.
3. Track details panel: loudness, LRA, true peak, silence.
4. Optional later: skip leading/trailing silence (setting), smarter crossfade.

**Tests.** Unit: loudness of generated sine (−20 dBFS 1 kHz sine ≈ −23.0 LUFS mono per
BS.1770 reference; check ±0.2), true peak of an inter-sample-peak test signal, silence
detection, waveform length/scale. API suite: basic library → analysis completes, waveform
endpoint returns 2001 bytes, measured gain applied to a track without RG tags (level check
via the null-output/MPD fake level approach used in `tests/api/library.py`). UI suite: seek
bar canvas drawn, click seeks.

Effort: ~2–3 days.

---

## 4. Suggested order and milestones

1. Phase 1 (signal path) — visible value, mostly existing data.
2. Phase 2 (endpoint status/delay) and Phase 3 (dropouts) — fill the signal path's live data.
3. Phase 4 (sync offset) — small.
4. Phase 7 (analysis + waveform + measured ReplayGain).
5. Phases 5 + 6 only if Wi-Fi endpoints still drop out after Phase 3 shows numbers.

Each phase: implement → unit + suite tests → run `tests/run.sh` → update README roadmap /
example config → report to the user → commit only when asked.

## 5. Open questions for the user

- Signal path colours: reuse Roon's colour meanings (purple/blue/green/yellow) or Hearth's own
  palette with the same four levels? (Default plan: same meanings, theme-able colours.)
- Should software volume below 100 % count as "High" (Roon does) or neutral?
- Audio analysis CPU budget on the server (NFS library, 1390 tracks today): one thread,
  paced; OK to run continuously at startup?
- Measured ReplayGain target: −18 LUFS (RG 2.0) or −23 LUFS (EBU)?
