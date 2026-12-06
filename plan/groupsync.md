# Plan: group sync – Snapcast clients as outputs, measured sync for MPD and Sonos

Status: **all phases done (1–7)** (2026-11-24). Open: the real snapclient (0.26) disconnects after 2.3 s; real devices not yet tried with measured sync. Self-contained.

## Context

Grouping Workstation (local card), hifiberrykeller (MPD) and a Sonos speaker plays wildly out
of sync; speaker calibration didn't help.

- **Hearth's own outputs are tight.** Local cards, bridges, browsers and null outputs follow
  Hearth's reference clock. `crates/hearth-core/src/playback.rs` corrects hard above 20 ms and
  slips single frames below that.
- **MPD and UPnP/Sonos are open loop.** `MpdSink` and `UpnpSink` push a WAV stream; the device
  starts whenever it has buffered enough, then runs on its own crystal. `output::delay_plan`
  (`src/output/mod.rs:413`) shifts Hearth outputs by one *fixed* calibrated latency. So:
  1. **The start-up delay differs on every start** (HTTP connect, `addid`/`playid`, the
     device's prebuffer).
  2. **Mixed groups starve the devices.** `ahead_ns()` (`src/zone/player.rs:978`) gives 8 s
     write-ahead only in device-only zones, 0.5 s in mixed ones, so the devices start much
     later than when they were calibrated.
  3. **Nothing follows drift** (±50–100 ppm, several ms per minute).
- **Sonos with Sonos is fine:** native Sonos groups (`upnp::open_zone`).

**User decisions (2026-11-24):**
- Implement a **Snapcast-compatible server**: Hearth's side written from Snapcast's protocol
  documentation only. No Snapcast code is copied, so Hearth isn't bound to the GPL.
- hifiberrykeller stays on MPD for now. A bundled client package (bridge for the Pi) comes later.
- AirPlay 2 comes later.
- GStreamer: not used.

## Part A – Snapcast server (phases 1–2)

Every snapclient that connects becomes a Hearth output in the reference-clock domain, as tight
as a bridge card. That covers the many Pi audio systems that include snapclient.

### Protocol (from `doc/binary_protocol.md` of the Snapcast project)
- **Transport:** TCP on port 1704 by default (configurable), little endian.
- **Base header (26 bytes):**
  - `type` u16, `id` u16, `refersTo` u16;
  - `sent` and `received` timestamps (each `sec` i32 + `usec` i32);
  - `size` u32 of the payload.
- **Messages:**

  | Id | Name | Direction | Payload |
  |----|------|-----------|---------|
  | 1 | Codec Header | S→C | codec string + header bytes (PCM: a RIFF WAVE header; FLAC: the FLAC stream header) |
  | 2 | Wire Chunk | S→C | timestamp sec/usec + data |
  | 3 | Server Settings | S→C | JSON `bufferMs`, `latency`, `volume`, `muted` |
  | 4 | Time | both | `latency` sec/usec |
  | 5 | Hello | C→S | JSON `ID`, `HostName`, `ClientName`, `MAC`, `Instance`, `Version`, `SnapStreamProtocolVersion`, optional `Auth` |
  | 7 | Client Info | C→S | JSON `volume`, `muted` |
  | 8 | Error | S→C | code + message + details |

- **Sequence:** Hello → Server Settings → Codec Header → Wire Chunks. The client sends Time
  regularly; the server answers each one with `refersTo` set and `latency` = server receive
  time − client sent time, and stamps its own `sent`.
- **What the document leaves open** (decide from it plus interop tests against a real
  snapclient, never from its code):
  - codec strings (expected `pcm` and `flac`);
  - how Wire Chunk timestamp, `bufferMs` and `latency` give the play time. Expected: the
    client plays a chunk at timestamp + bufferMs in server time, earlier by its `latency`;
  - the clock base of the timestamps;
  - whether Server Settings is re-sent on change.

### Mapping to Hearth
- **New module `src/snapcast.rs`:** listener, per-client session, Time replies, and an
  `Output` per client.
  - Kind `Snapcast`, `synced = true`.
  - Id `snap:<ID>`, named after `HostName` and renamable like other outputs.
- **New sink** (pattern of `src/output/net.rs`), sending Wire Chunks:
  - timestamp = the frame's play-at time (server clock) − `bufferMs`, so the client's own
    buffer logic lands it exactly at play-at;
  - `bufferMs` derived from the zone's lead time;
  - PCM 16/24-bit, or FLAC through the existing encoder in `crates/hearth-core/src/flac.rs`
    (per client, chosen in settings);
  - a format change sends a new Codec Header.
- **Volume and mute:** sent in Server Settings. Changes the user makes on the client arrive as
  Client Info and are fed to `note_device_level`. This is device volume, so no software gain.
- **Per-output latency and sync offset:** go into Server Settings `latency`, or are folded into
  the timestamps. Speaker calibration works as it does for bridges.
- **Discovery:** advertise `_snapcast._tcp` over mDNS (`mdns-sd`, as `src/mpd.rs` already uses).
- **Settings:** Snapcast server on/off, port, codec, buffer; connected clients listed under
  Settings → Speakers.
- **Returning clients:** keep volume, group and enabled state, using the existing 10-minute
  return logic in `src/zone/mod.rs`.
- **Auth:** none in phase 1. Optional later as Hello `Auth`, tied to Hearth's auth.

### Phases
1. **Protocol and PCM output:** a snapclient plays in a zone and stays in sync with a local or
   null output; Time sync; Settings toggle and port.
   *As built:* `src/snapcast.rs` (wire format, listener that Settings can stop, restart or
   move, client sessions, `SnapSink`). Chunk timestamp = play-at − `bufferMs`;
   `bufferMs` = max(1000, lead_ms + 600). Time replies carry server receive time − client
   sent time, plus the request's id in `refersTo`. A flush (seek, skip, stop) marks the next
   write to send a fresh Codec Header, because Snapcast has no flush message. Output ids
   `snap:<ID>` (`-<Instance>` above 1), named after `HostName`. A reconnect with the same
   id replaces the old connection. The setting is in the settings table (kv `snapcast`) and
   wins over hearth.toml. Software volume for now. Tests: unit (header, time values,
   payloads, Hello ids), `snapcast` (33 checks, `tests/fakes/fake_snapclient.py`; compares
   play time and samples with a fake bridge card in the same group, within 0.1 ms) and
   `snapcastgui` (16 checks). Not yet tried with a real snapclient.
2. **FLAC, volume/mute both ways, latency/calibration, mDNS, returning clients, UI polish,
   docs.**
   *As built:*
   - **FLAC** is the default: Codec Header "flac" with `flac::stream_header` (fLaC +
     STREAMINFO, 24-bit stereo); each Wire Chunk holds the frames from `flac::encode` for up
     to 1024 frames, numbered from the last Codec Header. Changing the codec in Settings takes
     effect at the next chunk with a new Codec Header, without a restart.
   - **Volume** is the client's device volume (`attach_volume`): Hearth sends Server Settings,
     and Client Info from the client updates the slider. The level is kept per client in the
     settings table (kv `snapcast_levels`) and sent in the first Server Settings on connect.
   - **mDNS:** `_snapcast._tcp` with the server's name, through `mdns-sd`, while the server
     runs and `announce` is on (`snapcast_announce` in hearth.toml, the switch in Settings).
     Test servers always have it off.
   - **Calibration and sync offset** need nothing special: they go through `delay_plan` like
     any synced output.
   - **A returning client** rejoins its group through the zone manager's existing logic.
   - **Settings:** PUT `/api/settings/snapcast` takes any of `enabled, port, codec, announce`.
   - **Tests:** `snapcast` (51 checks: FLAC decoded with ffmpeg and compared with the bridge
     card, codec switch while playing, volume both ways and remembered, sync offset −40 ms
     exact, calibration, rejoining the group) and `snapcastgui` (20).
   - **Real client (hifiberrykeller, Snapclient 0.26.0, 2026-11-24):**
     - It connects, and the announcement works.
     - The first try dropped after exactly 2 s: Server Settings must answer the Hello
       (`refersTo` = the Hello's id). Fixed.
     - It still disconnects about 2.3 s after connecting, although every Time request is
       answered. It closes cleanly, with nothing left unanswered.
     - Open: the client's own log is needed. A guess: it expects audio (silence) to keep
       coming while nothing plays.
     - Debug logging of the exchange: `RUST_LOG=info,hearth::snapcast=debug`.
   - **Also fixed:** `ZoneManager::remove_output_if` was check-then-remove. A connection being
     replaced could remove its successor. Output add and remove are now serialised by a
     `membership` lock.

## Part B – measured sync for MPD and Sonos/UPnP (phases 3–7)

The approach is unchanged from the first draft.
- **Measuring:** MPD `status.elapsed` (ms) and UPnP `RelTime` (whole seconds, timed at the
  moment it ticks over).
- **Lining up:** a per-device clock fit (offset + ppm) in a new `src/devsync.rs`; the
  slowest or coarsest device is the reference.
- **Starting together ("prime and place"):** devices start on silence, get measured, then the
  music is placed in each stream so everyone starts at the same time T.
- **Following:** frame slip for Hearth outputs and device streams, reusing the slip logic of
  `capture::Slip` (`src/capture.rs:283`) split into a helper.

3. **Measure and show:** `GET /api/zones/:id/sync`, a sync line per output, and fakes
   (`tests/fakes/fake_mpd.py`, `tests/fakes/fake_sonos.py`) that really consume the stream
   with a set delay and drift.
   *As built (phase 3):*
   - **`src/devsync.rs`:** one `DevSync` per output, registered by output id. `start(frame0)`
     is called when a device stream starts, with Hearth's play-at time of its first frame;
     `stop()` when it ends.
   - **Position readings (MPD):** the delay sample is the request's midpoint minus
     (frame0 + elapsed). Requests over 250 ms are dropped.
   - **Tick readings (UPnP `RelTime`, whole seconds):** each reading bounds T0, the moment
     position 0 was heard, to [sent − (s+1) s, recv − s s]. Readings from the last 20 s are
     intersected. `next_tick_poll` aims at the middle of the predicted next tick, which halves
     the interval per reading; it converges to about the round trip in roughly 10 s. A sample
     (T0 mid − frame0) is taken once the interval is under 200 ms, at most one per second.
     Position 0 is ignored, since it also means "buffering". A `RelTime` with a fraction is
     treated as a position reading.
   - **Fit:** a least-squares line over the last 120 s gives the delay now. Drift (ppm, positive
     = device fast) is reported after a 20 s span.
   - **Pollers:**
     - MPD: `mpd::poll_position` runs on its own connection, every 250 ms for the first 5 s,
       then every 1 s, and only counts while `songid` is Hearth's entry.
     - UPnP: a thread in `UpnpSink`, using `Controller::rel_time` (one SOAP call).
     - Both end with the stream.
   - **Shown in:** health fields `measured_delay_ms`, `drift_ppm`, `measure_accuracy_ms` in the
     signal path (web: "plays 300 ms behind Hearth's clock (±1 ms) · its clock +300 ppm"), and
     `GET /api/zones/{id}/sync`.
   - **Fakes:**
     - `fake_mpd`: `FAKE_MPD_DELAY_MS` / `FAKE_MPD_PPM`, reports `elapsed`, logs `zero_unix`.
     - `fake_sonos`: `FAKE_SONOS_DELAY_MS` / `FAKE_SONOS_PPM` for Hearth's stream only, logs a
       "zero" event.
   - **Tests:**
     - `groupsync` (14 checks): MPD within 5 ms of the truth and drift +300 ± 40 ppm; Sonos
       within 25 ms.
     - `groupsyncgui` (5 checks).
     - Unit tests for the fit and the tick convergence.
   - **Not yet tried with your real speakers:** whether a real Sonos reports `RelTime` for
     Hearth's stream as it plays.
4. **Per-output write-ahead and hold queue** for mixed groups (`src/zone/player.rs`).
   *As built (phase 4):*
   - **Write-ahead per output:** `output_ahead_ns` gives `network_buffer_ms` for
     self-buffering devices, `browser_buffer_ms` for browsers and 0.5 s otherwise. The zone
     decodes as far ahead as its most patient output.
   - **Hold queue:** an output with a shorter write-ahead gets each chunk in its `held` queue
     (play-at without delay, raw samples). `release_held`, at the start of every `step`, hands
     chunks over once they are within lead + its own write-ahead. Delay, volume and EQ are
     applied at release (`write_to`), so Hearth's outputs still react within about 1 s.
   - Flush, stop and shutdown clear the queues. Clipping and EQ bookkeeping were moved into
     `note_clip` / `eq_switched`.
   - **Side effect:** browsers grouped with sound cards now keep their 3 s buffer (before:
     0.5 s).
   - **Measured** (`groupsync`, 22 checks): MPD in a group with a bridge card gets its stream
     7.7 s ahead (before: 0.9 s); the card gets chunks 0.9 s before play; a volume change on the
     card is heard 1.0 s later.
5. **Prime and place.**
   *As built (phase 5):*
   - **When:** a fresh stream (start, seek, skip, format change) in a zone with a measurable
     device (it has a `DevSync`) plus a Hearth output or a second device starts with
     **priming**.
   - **Priming:**
     - The decoded chunk waits. 50 ms silence chunks are written, paced only lead + 0.5 s
       ahead.
     - Devices play them; Hearth's outputs hold them.
     - `check_priming` waits until every active device is `ready()` (MPD: 3 position
       readings; ticks: accuracy ≤ 30 ms), at most 10 s.
   - **Lining up:**
     - Each device's heard delay = measured delay + its sync offset (a device without a
       measurement uses its calibration).
     - The target is the largest of those and of the Hearth outputs' calibrated latencies.
     - Faster devices get `Sink::insert_silence(target − delay)`: zeros into the stream, and
       `DevSync::shift`, which moves frame0 and ignores position readings until the silence
       has played.
   - **Hearth's outputs:**
     - Delay = target − their own latency (`delays()`, the `sync_lock`).
     - Held silence whose time has passed is dropped, so their first write anchors at the
       right moment. Sound cards anchor once, which is why they wait.
   - **Also aware of the target:** position, end-of-queue drain, the output delay (fades,
     queue switches).
   - **Shown in:** the snapshot gets `measured_sync {starting, target_ms}`; `in_sync` is true
     once measured.
   - **Tick polling** steps through the window of the next tick (step w/8, at least 20 ms), so
     Sonos is ready about 3 s after its first tick. A sharper reading replaces the second's
     sample, and much coarser older samples are dropped.
   - **Measured** (`groupsync`, 29 checks; the fakes report where the music starts in their
     stream):
     - MPD + card: 0.2 ms apart.
     - MPD + Sonos + card: card − Sonos 3.9 ms, card − MPD 0.9 ms; MPD got +1598 ms silence.
     - Start: about 1.3 s of measuring with MPD, 4.4 s with Sonos (music after 7.2 s in
       total).
   - **Not yet:** following drift during playback (phase 6). Seeks prime again.
6. **Following and hard correction on rebuffer;** `in_sync()` understands measured groups.
   *As built (phase 6):*
   - **Reference:** the slowest measured device at the start (`sync_ref`). `target_now()` is
     its fitted delay plus its sync offset, falling back to the start value.
   - **Hearth's outputs** (`follow_delay`): the first chunk fixes `base_delay`. Differences
     after that are made up with `slip_frames` (repeat or drop up to 1 + frames/1000 frames
     per chunk, spread out), with a 1 ms deadband; 50 ms or more is corrected at once
     (silence, or skipped audio). The chunk's play-at stays base + slip, so timestamp-based
     sinks (Snapcast) and anchor-once sinks (cards, bridges) agree.
   - **Other devices** (`follow_device`): error = target − (fitted delay + sync offset +
     corrections still in their buffer). Slips are applied in their stream (deadband 2 ms for
     position readings, 8 ms for ticks); ±80 ms or more gets inserted silence or skipped
     audio. Every change is recorded with `DevSync::correct(stream position, ns)`; the sinks
     report `stream_pos_ns`.
   - **DevSync:**
     - Fits the device's raw delay; the estimate adds the corrections up to its current
       position (`last_pos`). `pending` gives the ones still in its buffer. That way inserted
       silence never looks like a jump and isn't added twice. That was a bug in the first
       try: the start padding got inserted again.
     - Three readings in a row more than 30 ms (ticks: 60 ms) off the fit replace it
       (`jumps`).
   - **Shown in:** `measured_sync` gets `reference` and per-output `delay_ms`, published about
     once a second.
   - **Measured** (`groupsync`, 36 checks):
     - MPD + card, after 45 s: card 295.9 vs MPD 295.0 ms (13 ms drift followed).
     - MPD + Sonos + card, after 45 s: 1912.0 / 1915.9 / 1911.0 ms; MPD corrections
       1602 + 17.5 ms.
     - MPD rebuffers by 200 ms: the card waits 199 ms and is within 1 ms again.
7. **Calibration against the reported position** (`src/calibrate.rs`); old device values
   flagged "recalibrate"; docs.

**Expected accuracy:**
- Snapcast and bridges: about 1 ms.
- MPD: a few ms.
- Sonos: ±10–20 ms (whole-second positions). The UI shows that accuracy.

   *As built (phase 7):*
   - **Calibrating a measured device:** while it plays the signal, the device is measured as
     usual; for those devices the signal runs on with silence to 14 s, so the measurement
     settles and is still running when the app reports. The stored latency = heard − its
     measured delay at that time (`DevSync::recent`, which keeps the last estimate for 60 s
     after a stream ends). `Outcome` gets `basis: "position"` and `device_delay_ms`.
   - **Stored and applied:**
     - Kept per output (`Output::latency_after_position`, settings kv
       `latency_after_position`).
     - Added for devices wherever their heard delay is used: start, reference target,
       followers (`after_position_ns`).
   - **Shown in:** `OutputInfo` gets `latency_basis` (position / stream) and `recalibrate` (an
     MPD/UPnP device with an old stream-based value). The signal path now shows the delay
     actually applied.
   - **The app is unchanged:** chirps at 1–5 s, 12 s recording.
   - **Fixed on the way:** ungrouping three or more outputs left one in two zones (`ungroup`
     split one at a time against a member list that updates asynchronously). It now sends one
     SetOutputs and spawns the rest.
   - **Tests:**
     - `calibrate` (23 checks): fake MPD heard + 45 ms → stores 45 ms "position", with the
       device's own delay reported.
     - `groupsync` (38 checks): after that calibration the card sounds with the player's sound
       card within about 2 ms.

## Later (not in this plan)
- A client package (bridge + Snapcast-free Hearth client) for hifiberrykeller.
- AirPlay 2 sender for Sonos models that support it.

## Critical files
- **Part A:** new `src/snapcast.rs`; `src/output/mod.rs` (new kind);
  `crates/hearth-core/src/flac.rs`; `src/config.rs` / `src/settings.rs`; `src/api.rs`;
  `web/app.js` (Settings → Speakers).
- **Part B:** new `src/devsync.rs`; `src/zone/player.rs`; `src/output/{mod,mpd,upnp}.rs`;
  `src/mpd.rs`; `src/upnp.rs`; `src/stream.rs`; `src/calibrate.rs`.

## Verification (silent only)
- **Part A:**
  - Rust unit tests for message encode/decode (header, each type) and the Time reply.
  - `tests/fakes/fake_snapclient.py`, written from the document: it checks the sequence,
    decodes chunks, computes the time offset, and logs when each chunk would play. The test
    compares that with a null output's play times (within 2 ms).
  - Interop with the real snapclient (Gentoo `media-sound/snapcast`, if you emerge it), run
    with its file or null player so nothing is audible. Used as a black-box test tool only.
- **Part B:**
  - Unit tests: the clock fit with jitter, whole-second positions, ppm.
  - `tests/api/groupsync.py`: fake MPD (700 ms, +300 ppm) + fake Sonos (2.3 s, −200 ppm) + a
    null output. Error at start and after 60 s: MPD within 5 ms, Sonos within 25 ms. A forced
    rebuffer causes one correction.
- **All suites** pass (`tests/run.sh`); restart the server after the build.
- Never your real Sonos speakers or real players; your own listening is up to you.
