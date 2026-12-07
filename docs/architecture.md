# How Hearth works

A tour of the inside, for the curious and for contributors. For using Hearth, start at the
[documentation index](README.md).

```
            ┌──────────── axum: REST + WebSocket (/api, /api/ws) ── web client (web/)
            │
 Library ───┤  SQLite (artists / albums / tracks), lofty tags, folder + embedded art
            │
 ZoneManager ── Zone (thread) ── Player: symphonia decode → gain → fan-out ──┬─ Sink (ALSA hw / PipeWire)
            │      queue, repeat, shuffle, gapless, audible-position tracking ├─ Sink (virtual)
            │                                                                ├─ Sink (endpoints: HEP)
            │                                                                └─ Sink (UPnP/Sonos, MPD, Cast)
 Outputs ───┘  discovered at startup; each starts as its own zone
```

* **Zone**: a queue playing to one or more outputs. Grouping merges zones (the leader keeps its
  queue and position). `split` / `ungroup` separate them again. `transfer` moves a queue between zones.
* **Gapless**: the next track's decoder starts writing into the same sinks as soon as the current
  one ends. Segments map written frames to queue items, so the reported track and position follow
  what is *audible*, not what is being decoded. A sample-rate change between tracks drains and
  reconfigures (no gapless across formats).
* **Sync**: every chunk carries a *play-at* time on the server's monotonic clock
  (`now + lead_ms` at stream start, then advancing by frames/rate). Every sink, local or remote,
  works out when its next frame will reach the DAC (from driver-reported latency) and compares
  that with the play-at time. Errors over 20 ms are fixed at once with silence or skipped frames.
  Smaller drift (crystal tolerance, clock-offset updates) is low-passed and corrected by dropping
  or repeating a single frame. Measured on one host: about 0.1 ms self-reported error. Not yet
  measured acoustically or across machines.
* **Bridges and endpoints** (`hearth-bridge`, the Android app, browsers; protocol in
  `crates/hearth-core/src/proto.rs`): connect over TCP 9331 and find
  the server via UDP 9332. They estimate the clock offset from NTP-style exchanges (the
  min-RTT sample of the last 30) and play through the same synced local sink. They appear as
  outputs and zones on connect and disappear on disconnect.
* **Snapcast clients** (`src/snapcast.rs`, written from the Snapcast protocol description only):
  with `snapcast = true` (or Settings → Speakers) Hearth listens on TCP 1704 like a Snapcast
  server. Each client becomes an output (`snap:<client ID>`) on Hearth's clock: chunks carry
  their play-at time minus `bufferMs`, clients find the server's clock from Time messages.
  FLAC (24-bit, Hearth's own encoder) or 16-bit PCM; a seek or skip sends a fresh Codec Header
  so clients drop what they buffered. Volume and mute go both ways (Server Settings out,
  Client Info in) and are remembered per client. The server announces itself over mDNS
  (`_snapcast._tcp`, switchable), so clients started without an address find it.
* **Bit-perfect**: a local sink opens the card at the source rate and channel count when it can.
  Otherwise it falls back to the card default with a linear resampler. `stream.bit_perfect`
  reports which path is active. Software volume below 100 % obviously alters samples.

## Code layout

A Cargo workspace:

- **`src/`**: the server (the root package): library and scanning, zones and the player,
  outputs (local, endpoints, UPnP/Sonos, MPD, Cast, Snapcast), the HTTP API and WebSocket,
  accounts and permissions, recording, ripping, analysis.
- **`crates/hearth-core`**: what the server shares with the bridge: the endpoint protocol
  (`proto.rs`), clock, sound-card playback and capture, mixer, DSP and resampler, FLAC encoder
  and file writer, and the platform layer (below). It has no server-only dependencies.
- **`crates/hearth-bridge`**: the `hearth-bridge` program (and the `hearth-endpoint` alias).
- **`web/`**: the web app, plain JavaScript without a build step.
- **`android/`**: the Android app (a separate Gradle project).
- **`themes/`**: UI themes and wave themes.
- **`tools/`**: build scripts (arm64, portable bridge, Pi image, bridge publishing).
- **`contrib/systemd/`**: systemd user units and their installer.
- **`contrib/windows/`**: the Windows installer (WiX), its build script and the zip's README.
- **`plan/`**: the design plans each feature was built from, with "as built" notes.
- **`tests/`**: the test runner and suites ([development](development.md)).

## The platform layer

Everything that depends on the operating system is in `crates/hearth-core/src/platform/`. The
rest of Hearth doesn't know which system it runs on.

- **One trait per concern** in `platform/mod.rs`, reached through `platform::current()`:

  | Interface | Linux | Windows | Fake (tests) |
  |---|---|---|---|
  | `AudioDevices` | cpal + ALSA names | cpal WASAPI, endpoint ids | `HEARTH_FAKE_DEVICES` |
  | `OutputOpener` | cpal (`hw:` exclusive, others shared) | cpal shared; own WASAPI exclusive sink | paced, silent; exclusive if marked |
  | `VolumeControl` | ALSA mixer, `wpctl`, `pactl` | `IAudioEndpointVolume` | mixer file |
  | `SystemSound` | `pw-record` / `parec` | WASAPI loopback | `HEARTH_CAPTURE_CMD` |
  | `NowPlaying` | MPRIS (`busctl`) | media sessions (GSMTC) | `HEARTH_FAKE_NOW_PLAYING` |
  | `CdDrives` | `/dev/sr*`, libcdio's programs | `DeviceIoControl` + `cdread.rs` | `HEARTH_CD_DEVICES` + fake programs |
  | `SerialPorts` | `serialport` | `serialport` | `HEARTH_SERIAL_DEVICES` (ptys) |
  | `InputEvents` | `/dev/input` | not offered | `HEARTH_INPUT_DIR` |
  | `Display` | backlight | not offered | — |
  | `System` | `/proc`, machine-id, `/`, mode 0600 | computer name, `MachineGuid`, drives, ACLs | — |
  | `Service` | SIGTERM (systemd via install.sh) | service manager, Event Log | — |

- **Picking:** the system at compile time (`linux/`, `windows/`); the fakes at run time when
  their variable is set (`fake/`), the same on every system, so the suites run on Windows too.
- **Shared code** where the systems agree: `cpal_audio.rs` (with a `Naming` per system),
  `serial.rs`, `cdtools.rs` (libcdio's programs), `cdread.rs` (sector reading with offset and
  re-reads, the TOC as `cd-info` prints it), `evdev.rs`.
- **A card that pulls audio itself** (WASAPI exclusive, the fake exclusive card) is a
  `playback::PullDevice`: it runs the same callback code as cpal cards, so sync doesn't change.
- **The rule:** no `cfg(target_os)`, `libc`, `std::os::*` or system paths outside `platform/`.
  `tools/check_platform_code.sh` checks it in CI; a deliberate test line ends in
  `// platform-ok`.
- **Windows CI** (`windows-latest`): build, unit tests, the Windows suite group
  (`HEARTH_WINDOWS=1 tests/run.sh` under Git Bash), and the MSI install round trip.

## Feature notes

The implementation history, milestone by milestone, with technical detail. Entries were written
as each step was built; later work (metadata editing, recognition, listening history, accounts,
recording and ripping, the Pi image) is described in the plans in [`plan/`](../plan/), whose
status lines say what is done. Open items still open today: AirPlay, Squeezebox, a FLAC stream
option for UPnP renderers, and acoustic sync measurement across machines.

- [x] M1 core: library scan + art, zones, grouping/split/transfer, gapless, seek, repeat/shuffle,
      per-output volume, local ALSA/PipeWire, virtual outputs, REST + WS
- [x] M2 sync: reference clock, timestamped audio, per-sink drift correction
- [x] M3 endpoint protocol v1 + `hearth-endpoint`: broadcast discovery, clock sync, lossless f32 PCM
- [x] M3.1: endpoint formats f32 / s24 / s16 / flac (HEP 12–14; FLAC is Hearth's own small
      encoder in `crates/hearth-core/src/flac.rs`: fixed predictors, Rice coding, stereo decorrelation, wasted
      bits; lossless 24-bit at 42–54 % of s24 on CD material, ~230× realtime; frames verified
      against symphonia), endpoints resampled to their `max_rate`, systemd user units
      (`contrib/systemd/`), zones/queues/groups saved and restored across restarts
- [ ] Cross-machine acoustic sync measurement (hardware volume on bridges: done, see below)
- [x] Access key (`access_key`): API, WebSocket, web UI (login screen, HttpOnly cookie) and
      endpoints; `/stream/*` stays open with random ids so renderers can fetch it
- [x] Accounts (`src/users.rs`, `src/auth.rs`; plan `plan/multiuser.md`): the first admin is
      created in Settings → Users and roles; then people log in with a password (Argon2id) or switch in
      with a PIN on the home network, guests on the home network are listeners (switchable,
      `guest_networks`), sessions and API tokens are revocable, devices use device tokens or
      the old key
- [x] Speaker calibration with a phone (`src/calibrate.rs`, Android `Calibrator.kt`): the
      server plays five chirps at known play-at times, the app records them (clock synced over
      HEP), finds them by cross-correlation and reports when each was heard; the median is the
      speaker's latency. Mixed groups are then lined up: Hearth's own outputs are delayed to
      match the slowest self-buffering device (Sonos, Cast, MPD), Bluetooth-like delays on
      synced outputs are played early. A calibrated mixed group counts as in sync.
- [x] Android app (`android/`, standalone Gradle project): web UI in a WebView, media controls for
      the selected zone (notification, lock screen, volume keys), phone as a synced speaker
      (Kotlin endpoint), phone audio as a live input (playback capture, consent per session).
      Server: `HEARTH-DISCOVER 2` (JSON with the web port), Hello `playback: false` for
      capture-only endpoints, live inputs get 60 s for their first audio, endpoints'
      `max_rate` is honoured by resampling on the server.
- [ ] M4 Squeezebox (slimproto server; squeezelite works as an endpoint)
- [x] M5 UPnP/DLNA renderers incl. Sonos: SSDP discovery every 30 s (expire after 100 s), room names,
      live 16-bit WAV stream per zone (`/stream/<id>.wav`), device volume via RenderingControl.
      Not sample-synced with other outputs. Sonos is capped at 48 kHz (linear resample above).
- [x] M5.1 Sonos: zone topology (room names, bonded/satellite speakers hidden, S2 → 24-bit,
      players found via topology), native grouping (one stream to a coordinator, others join with
      `x-rincon:`, strays released first, soundbars avoided as coordinator), file-like stream
      serving (fixed Content-Length, Range/206, header-only answers to probes).
- [x] Sonos stereo pairs: create/separate from Settings (DeviceProperties CreateStereoPair /
      SeparateStereoPair); Sonos layout re-read every scan, so bonded speakers disappear and
      separated ones come back; multiple Sonos households supported.
- [x] MPD players (HiFiBerry OS, Volumio, moOde, ...): found via mDNS `_mpd._tcp` or listed in
      `mpd_hosts`; Hearth adds its live 24-bit WAV stream with `addid`/`playid` and removes only
      its own queue entry again; volume via `setvol`. Probed every 30 s, removed after two misses.
      Not sample-synced with other outputs.
- [x] Group sync (`plan/groupsync.md`, all phases done; real devices not yet tried): Snapcast server (clients as synced
      outputs, FLAC or PCM, volume both ways, mDNS announcement, Settings → Speakers); Hearth
      measures where MPD players (`elapsed`, ms) and Sonos/UPnP speakers (`RelTime`, timed at
      the second tick) really are while they play its stream: delay behind Hearth's clock and
      drift, shown in the signal path and at `/api/zones/{id}/sync` (`src/devsync.rs`); in
      mixed groups network speakers get their full buffer again, while Hearth's own outputs
      get each chunk just in time (volume and EQ still react at once); mixed groups start on
      silence, measure their devices, pad the faster ones and start the music together (MPD
      within about 1 ms, Sonos within a few ms of Hearth's outputs in tests); while playing
      everyone follows the slowest device's drift by repeating or dropping single samples, and
      catches up at once when a device rebuffers. Calibrating MPD/Sonos with the app stores
      only the delay after their reported position (the rest is measured live).
- [x] Live inputs: a device's system audio (what plays on its standard output) as a source any
      zone can play. The server captures its own default output (PipeWire monitor via `pw-record`,
      `parec` as fallback); endpoints started with `--capture` send theirs over HEP (messages
      9–11, s16 48 kHz stereo). Captures only while a zone plays it, one capture shared by all
      zones. Zones containing the source device are refused (feedback). Latency is about
      `lead_ms` plus the output's own buffer (~2–3 s on Sonos). `HEARTH_CAPTURE_CMD` replaces
      the capture command (raw s16le 48 kHz stereo on stdout), e.g. to record a specific sink.
- [x] Bridges, server side (`src/bridge.rs`, plan in `plan/bridge.md`): a bridge's control
      connection (Hello `kind: "bridge"`) carries time sync, its device list (HEP 16), the
      server's configuration (17) and input audio (18–20, self-describing format, capture
      time on the server clock). Each enabled card plays over its own endpoint connection
      (Hello `parent`/`device`), so bridge cards (`br:<bridge>:<card>`, named "Bridge · Card")
      have every endpoint feature. The server stores and decides which cards and inputs are on
      (cards and system sound on, audio inputs off until switched on), their names and the
      cards' format, and closes a card's connection when that changes. Inputs are live inputs
      (`bi:<bridge>:<dev>`); a bridge's system sound is refused on all of its cards. Endpoint
      Status may report the card's rate/bit depth for the signal path. The `hearth-bridge`
      program is below.
- [x] `hearth-bridge` (`crates/hearth-bridge`): one control connection (time sync, device
      list, config, input audio) and one connection per card the server switches on, all
      cards playing against the control connection's clock offset. Offers every sound card,
      system sound (`pw-record`/`parec`, s16) and audio inputs (native rate, FLAC); polls for
      cards and inputs plugged in or out every 3 s. A stable id is generated on first start
      and kept in `~/.local/state/hearth-bridge/state.json` (with the last server, tried when
      broadcast finds nothing). Local flags only restrict (`--only-device`, `--no-inputs`,
      `--no-system-sound`); `--device` is single-card mode; `--format` is the card format
      asked for when the server has none. A bridge with one card is named after the bridge.
      `hearth-endpoint` is now an alias (old flags, single-card mode) kept for one release;
      its outputs move from `ep:<id>` to `br:<id>:<device>`. systemd: `install.sh bridge`,
      `install.sh migrate`.
- [x] Hardware/system volume (`crates/hearth-core/src/mixer.rs`): sound cards of the server and
      of bridges with their own volume control use it for Hearth's volume instead of scaling
      the samples (direct `hw:` cards: the ALSA mixer element, e.g. "PCM"; the `default`
      device: the system volume via `wpctl`/`pactl`), so the audio reaches the DAC unchanged
      and the signal path stays lossless. Changes made on the machine (volume keys, desktop
      mixer) come back to Hearth within a second. Per card it can be switched back to
      software volume (`PUT /api/bridges/{id|server}/devices/{dev}` `{device_volume}`); cards
      without a control (HDMI, many USB DACs) use software volume.
- [x] Settings → Speakers for bridges: "This server" (its cards with volume source and its
      audio inputs) and one section per bridge (status, rename, forget when offline, cards
      on/off with name, format and volume source, inputs on/off). Any output can be renamed
      (`PUT /api/outputs/{id}/name`); the name is used everywhere (zones, signal path).
- [x] Bridge parity: every output feature (groups, transfer, volume, EQ, ReplayGain, signal
      path, health, calibration, sync offset, alarms) works on bridge cards and inputs (suite
      `parity`). Renaming a bridge or card and changing a card's format apply while it plays.
      An endpoint or bridge card that reconnects within 10 minutes gets its software volume,
      mute and group back.
- [x] Audio inputs (`inputs`, `src/inputs.rs`, capture in `crates/hearth-core/src/input.rs`):
      line in, microphones and USB ADCs of the server as live inputs, captured at the device's
      native rate (direct `hw:` devices: the highest rate up to 192 kHz) and bit depth. Each
      input is off until switched on in Settings → Speakers (names can be changed there), is
      recorded only while a zone plays it, and shows a recording dot meanwhile. No feedback
      block (a turntable on the server's ADC may play through its DAC). Drift correction for
      every live input: the lowest arrival lateness over a few seconds shows the source's clock,
      and one frame is dropped or repeated when it has moved by 0.5 ms (max one per 20 ms
      chunk); other samples pass bit-exact. Sound cards and inputs plugged in or removed while
      the server runs appear and disappear (polled every 3 s). `HEARTH_FAKE_DEVICES` replaces
      the real devices with virtual ones (tests).
- [x] Network buffer: zones of self-buffering speakers only (UPnP/Sonos, MPD, Cast) are decoded
      up to `network_buffer_ms` (8 s) ahead, so the speaker's own buffer rides out Wi-Fi
      stalls instead of stuttering; pause/skip still act at once (the stream is replaced).
      Fades follow the audio's play time, and a sleep-timer fade-out pauses only after it has
      been heard. Queue edits that change tracks already decoded ahead ("play next", removing
      the upcoming track, shuffle, repeat) let the current track finish, then start a fresh
      stream with the right track (about a second of rebuffering on network speakers).
      Tested with a fake renderer that models a device buffer and simulated stalls.
- [x] Signal path (`src/signalpath.rs`): per zone and output, every step from the source to
      the speaker with a quality rating (lossy source = low; conversions a device needs =
      high quality; untouched = lossless; processing you chose = enhanced; the path takes the
      worst step, lossless plus chosen processing shows as enhanced). Steps: source (codec,
      rate, bits), ReplayGain, fade, volume (software or on the device), EQ, channel mapping,
      resampling, bit depth, system mixer vs direct hardware, transport (HEP format, Sonos/
      UPnP/Cast/MPD WAV), sync delay, network buffer, output. Clipping badge (follows play
      time). Player-bar dot opens a live popover; Now Playing chip; colours are theme keys.
- [x] Playback health (HEP 15 `Status`): endpoints (Linux, Android) report output latency,
      buffer level, sync error and dropout totals every 2 s; the local sink detects dropouts
      itself (underruns followed by more audio, hard resyncs while playing). Network speakers:
      the device re-requesting a stream it had played a while counts as a stream restart. The
      signal path shows per output: readings, dropouts since playback started and in the last
      30 s, and a warning with advice when they are frequent (player bar: amber "!").
      Reported latency is information only: endpoints already compensate it themselves.
      `hearth-endpoint --device virtual`: silent device paced like a sound card, for tests.
- [x] Sync fine-tuning per speaker (−500…+2000 ms, positive = it sounded late), added to the
      calibrated delay for lining up groups; a speaker tuned by ear counts as lined up. Clock
      button in Settings → Speakers and in the zone panel for grouped zones, applied live;
      resyncs caused by tuning aren't counted as dropouts; shown in the signal path.
- [x] Wave bar per place (plan in `plan/wavebar.md`, phase 1): Now Playing and the player bar
      each have their own source (waveform, live wave, plain), saved in the appearance profile
      (`wave`); W and the Now Playing wave button change the place you're looking at. The live
      wave no longer draws a full-width line behind the trace (Now Playing: none; player bar:
      a faint one on the played side).
- [x] Wave themes, server side (`src/waves.rs`, phase 2): TOML files in `themes/waves/` (shape,
      colours as UI theme tokens or plain colours, effects; variants; folder themes with a
      sprite), strictly validated (unknown keys refused by name); `/api/waves` with saving own,
      import/export. Drawn by `web/wave.js` (phase 3): seven renderers (bars, mirror bars, LED
      blocks, dots, line, area, ribbon) for both the track waveform and the live wave, colours
      from UI theme tokens (in Now Playing the cover colour), glow and playhead; a wave theme
      picker with previews per place in Settings. Bundled: Hearth, Hearth Line, Studio, LED,
      Neon Glow, Ink, Vinyl Groove (some with variants). Music effects (phase 4): bass pulse,
      sparks from loud peaks, live-wave trails, shimmer, reflection; the spectrum stream opens
      only when something shown needs it; off with "reduce motion", lighter on touch devices.
      Colours (phase 5): a UI theme's `[wave]` sets wave colours and can suggest a wave theme
      (offered in Settings, like layout presets); per profile, each wave theme's colours can
      be changed in Settings. A wave theme editor (phase 6) customises any wave theme with a
      live preview in both places and saves own ones (`custom-…`); import/export of files.
- [x] Audio analysis (`src/analysis.rs`, background worker, `audio_analysis`): per track a
      1000-point waveform (loudness + brightness, scaled per track) for the seek bar (player
      bar and Now Playing; or a live oscilloscope of what's playing, key W),
      integrated loudness (ITU-R BS.1770 / EBU R128, checked against the EBU −23 LUFS
      reference tone), loudness range (EBU 3342), sample and true peak (4× oversampling),
      leading/trailing silence. Stored by path + mtime. Files without ReplayGain tags get
      measured track/album gain (−18 LUFS reference; album = energy average of its tracks),
      shown as "(measured)" in the signal path; values in the track details. ~0.5 s/track.
- [x] Web app as a speaker ("This Browser", plan in `plan/browser-endpoint.md`, phases 1–5 done):
      HEP over a WebSocket (`/api/endpoint`, one binary message per frame, session auth),
      output kind `browser`, a reconnect with the same id replaces the old connection,
      browser-only zones get `browser_buffer_ms` (3 s) of audio ahead. Player
      (`web/endpoint.js`): clock sync over the WebSocket, Web Audio buffers scheduled back to
      back at their play time, drift corrected by ±0.05 % playback rate, hard correction above
      20 ms, status reports. Settings → This device: switch (selects its zone), name (others
      see it, duplicates numbered), click banner, "waiting for a click" on other devices, one
      playing tab per browser, OS media controls. HTTPS (`https_listen`, own or self-signed
      certificate, see above); on https the browser gets FLAC (WebCodecs; half the traffic).
- [ ] M5.2: FLAC stream option, topology change events (GENA), renderer latency compensation for
      the position display, track metadata on the device
- [x] M6 Google Cast (`src/cast.rs`): mDNS discovery or `cast_devices`, Cast v2 over TLS
      (hand-encoded protobuf frames, rustls), Default Media Receiver playing Hearth's live WAV
      stream (16-bit, ≤48 kHz), device volume/mute, heartbeat. Tested against a fake device
      (`tests/fakes/fake_cast.py`); not yet on real hardware. Not sample-synced (calibrate).
- [ ] M7 AirPlay: postponed. AirPlay 2 needs HomeKit pairing and a real device to test against;
      AirPlay 1 (RAOP) alone wouldn't reach most current speakers.
- [x] Library: folder watching (inotify, 5 s debounce) plus periodic rescans for network
      shares, playlists (stored by path, survive rescans; reorder, save queue as playlist),
      favourites, multi-artist tracks (";", " / ", feat.) with "Appears on" pages
- [x] Playback: ReplayGain (off/track/album/auto, preamp, peak-limited), sleep timer (time or
      end of track, fade-out), alarms (album/playlist/radio/input, weekdays, fade-in, volume)
- [x] Tags (`src/library/tags.rs`): one central list on albums, tracks and playlists (stored by
      natural key, survive rescans), sorted into categories (built-in Genre and Other, plus
      your own such as Mood or Occasion; names unique per category, colours per tag or
      category). Genres fill the Genre category automatically: from the files (split on ";"
      and "/", case-insensitive) or, for albums whose files have none, from MusicBrainz
      (`src/genres.rs`: release-group genres by votes, else the artist's; `online_genres`).
      Albums carry their tracks' genres. Renaming, moving, merging and deleting a genre tag is
      remembered through aliases, so rescans and lookups respect it; removing a genre tag from
      one item records an exclusion. Tags view (sections and filters per category), tag pages
      (play a tag), Settings → Tags and genres (categories and tags), tag editor on every
      album/track/playlist.
- [x] Advanced search (`src/library/query.rs`, `/api/query`): words plus fields (title, artist,
      album, path, tag, every tag category by name, year, format, rate, bits, duration,
      playlist, is:fav/hires/lossless/lossy/tagged/untagged), comparisons and ranges
      (`year:1970..1979`, `rate:>48k`, `duration:>8m`), `AND`/`OR`/`NOT`/`-`, parentheses,
      quotes, `*` wildcards and `~` (contains) for tags. Compiled to parameterized SQL; errors
      are reported with their position. Search page: filter builder that edits the query
      (flat all/any lists of conditions with NOT), Play all / Add to queue for the whole
      result (`query` in the queue API), matching playlists (by tag or name).
- [x] Library: tag-edit overrides (metadata editing, `plan/metadata.md`)
- [x] Parametric EQ per output (`src/eq.rs`): up to 10 bands (peak, shelves, low/high cut;
      RBJ cookbook biquads, f64 state), preamp with automatic headroom, applied in the zone
      player after volume; marks the stream as not bit-perfect while active. Stored per output.
      Not applied to speaker-side streaming (TIDAL on Sonos).
- [x] Live spectrum (`src/analyzer.rs`, `/api/zones/{id}/spectrum` WebSocket): 4096-point FFT,
      72 log bands, ~30 frames/s, released at the audio's play-at time; runs only while watched.
- [x] EQ view (`#/eq`): drag bands on the curve over the song's live spectrum and the computed
      after-EQ spectrum, scroll for width, double-click to add, presets, bypass (B), level meters
      with clip warning, copy EQ to all speakers of a zone.
- [x] Now playing view (`#/now`, from the player bar): large cover with a glow that follows the
      bass, blurred artist picture (or cover) as a slowly drifting background, accent colour
      taken from the cover, live spectrum bars with the zone's EQ curve, progress and controls.
- [x] Collapsible sidebar (icon rail, remembered per browser); now playing view can expand to
      the whole window (button or F, Esc to restore) and go browser full screen.
- [x] Detail panels: album (cover click: large art, folder, files, formats, bitrate, ReplayGain,
      artwork source, and MusicBrainz/Wikipedia info), track (ⓘ icon: path, audio properties,
      all tags), artist (picture click: enlarged picture, Info and News tabs: Wikipedia
      summary, members, links; latest releases and Google News headlines). Online info is
      fetched on demand and cached (`online_info`, `artist_news`).
- [x] DSP: windowed-sinc resampler (32 taps, Kaiser β 8.6, 512 phases; >80 dB SNR, aliasing
      <−60 dB) for every rate conversion
- [x] Web client v1 (`web/`, no build step): albums/artists/search/album pages, queue, zones
      (select, group, split, ungroup, transfer, per-output volume), player bar with seek and
      volume, live WebSocket state, keyboard (space, shift+←/→, /), light/dark, phone layout
- [x] Hide devices: per-output enabled flag stored in the database; hidden outputs get no zone,
      are never opened, and get no commands. Settings page in the web client.
- [x] Artwork: covers from the Cover Art Archive and artist pictures from Wikimedia Commons
      (via MusicBrainz/Wikidata), stored in the database. Local art wins; exact-match only;
      wrong images can be removed. Compilations without album-artist tags are merged.
- [x] Device volume ranges (Settings → Speakers): sliders stay 0–100 everywhere, 1–100 map onto
      the device's min..max (0 is always silent). Stored per output; a device above the new
      maximum is turned down at once; device-reported levels are mapped back.
- [x] Zone panel in the player bar: every zone with volume, mute and per-speaker volume; group
      editor (add zones, split speakers off), transfer, ungroup, name + icon editor. Zone icons
      (20 bundled, stored like custom names, groups inherit a speaker's icon) shown in the player,
      panel, queue, Zones page and Settings. Settings in tabs (Appearance, Zones, Devices, Sonos,
      Streaming; tab kept in the URL).
- [x] Themes: TOML files or folders in `themes/` (format in `themes/README.md`), 30 bundled
- [x] Theme look, format v2 (plan in `plan/theming.md`): typed `[shape]` (corner radius, pill
      shape, density, system font stacks, font scale), theme variants as chips in the picker
      (Neon Tokyo: Compact, Soft); colour values can no longer contain `url()`. Device settings
      for reduced motion, transparency and higher contrast win over themes.
- [x] Theme looks, phase 2: album card styles (glass, floating with tilt and reflection, cover
      wall, vinyl sleeve with the record spinning while the album plays, spotlight in the
      cover's colour), title placement, hover effects, cover radius, a per-browser cover size
      (Albums view), album header styles (hero, centred); surfaces (glass, outline, soft) for
      sidebar, player, popovers and panels; backgrounds (gradient, ambient = the playing cover
      cross-fading, wallpaper); theme folders with a checked wallpaper and font (`/api/themes/
      <id>/<asset>`). New themes Frosted, Gallery, Vinyl Lounge, Studio, Halo; Neon Tokyo
      became a folder theme (generated wallpaper, Orbitron) with five more variants. Off-screen
      cards skip rendering; phones drop the live panel blur and reflections. Web files are
      revalidated on each load (no forced reload after updates).
- [x] Appearance profiles (theming phase 3): named profiles on the server hold the theme or
      variant, seek bar style and cover size; each browser follows one (Settings → Appearance)
      or keeps its look to itself, and changes reach every device on the profile live. A
      profile without choices takes the first browser's, so nothing changes on upgrade.
- [x] Icon sets (theming phase 4): Hearth's icons, generated bold and thin versions, Lucide
      (ISC, built into `web/icons/lucide.svg` by `tools/build_lucide.py`) and a theme's own
      `icons.svg` (rebuilt by the server from allowed shapes and attributes only). Themes set
      one (`[icons] set`), each browser or profile can override it (Settings → Appearance →
      Icons); icons a set lacks stay Hearth's. Neon Tokyo: duotone icons, Thin Lines and
      Lucide variants.
- [x] Layout (theming phase 5): Settings → Layout chooses the sidebar's order and links
      (Settings always stays), up to five links for the phone's bottom bar (the rest under
      More), player bar controls, the lines under album covers, track list columns (number,
      artist, quality, tags, duration), Now Playing parts and the start page; presets Classic,
      Minimal, Power user and Cover wall. Stored in the appearance profile. Themes may suggest
      a preset (`layout-preset`), offered but never applied by themselves.
- [x] Theme editor (theming phase 6): Settings → Appearance → Customise opens a side panel
      with a live preview: colours (picker or any CSS colour, optional ones "auto"), every
      look option, the suggested layout, and a WCAG contrast check. Bundled themes are saved
      as a copy (`custom-…`, with the source's wallpaper, font and icons); own themes can be
      saved, removed and given an uploaded wallpaper. Import a `.toml`, export any theme.
- [x] Custom zone names, saved per set of speakers
- [x] Streaming: TIDAL (official JSON:API, client credentials) and Spotify (Web API, account
      login with PKCE) catalogs: unified search, artist and album pages, link albums and
      artists into the collection (badged). TIDAL plays on Sonos zones via the speakers' own
      linked account (queue URIs follow the conventions documented by the SoCo project), with
      Hearth mirroring and controlling it; TIDAL offers no full streams to self-built apps.
- [x] Spotify Connect (`plan/spotify-connect.md`, phases 2–5): speakers as devices in the
      Spotify app through the official Web Playback SDK in a hidden browser, captured into a
      protected live input; metadata, controls and volume both ways, the zone switching over,
      playing and "Move here" from Hearth. Built and tested against fakes; the check with a
      real Premium account (phase 1) is still to come, devices on bridges (phase 7) optional.
- [x] Internet radio (Radio Browser): search, favourites, ICY song titles; plays through
      Hearth on every zone, including synced groups (plain HTTP streams; HLS not supported)
- [ ] Web client: PWA install (drag-to-reorder queue, artist images, playlists and settings are done)
- [x] Sonos/UPnP watchdog (`src/output/upnp.rs`): a speaker that stopped Hearth's stream on its
      own is started again (at most three times in five minutes); one taken over by another app
      is let go and the output fails, so the zone doesn't keep "playing" into the void.
- [x] Library scan safety (`src/library/scan.rs`): folders are walked before the database is
      locked; a music folder that can't be read (an unmounted share), is suddenly empty or
      can't be read in part keeps its tracks instead of being taken as deleted.
- [x] Plugins (`plan/plugins.md`, all phases; `src/plugins.rs`, `src/wasmhost.rs`,
      `src/hooks.rs`, `web/plugins.js`, `crates/hearth-plugin`): packages with a manifest and
      admin-approved permissions; web parts through the `hearth` object (pages, slots,
      visualizers, settings pages (in a group, or a section of a core page), track actions, focus navigation); WebAssembly server parts on
      Extism with limits and a fault counter, host functions for zones, the library, levels,
      covers, USB serial devices, storage, schedules and HTTP to listed hosts; synchronous hooks
      (queue_add, import, scan_track, search, track start/end), plugin routes, a database per
      plugin with Hearth's library attached read-only. Optional parts of Hearth are switchable
      built-in plugins. Shipped plugins: Milkdrop (butterchurn, with the community presets),
      the rotary knob, room correction.
- [x] Correction chain (`src/correction/`, `plan/roomcorrection.md` part A): per output,
      headroom, parametric EQ per channel, partitioned convolution, Linkwitz-Riley crossovers
      and bass management, levels, distances (fractional delays), polarity, float clip
      detection; its latency goes into group sync. Measuring, targets, fitting and importers
      are the Room correction plugin (part B); generated FIR filters (phase 8) are still open.
- [x] Home Assistant (`plan/homeassistant.md`): mDNS announcement, linked apps, the custom
      integration (`custom_components/hearth`: media players, media browser, services, sensors,
      events), announcements with ducking (`src/announcements.rs`), and Home Assistant's players
      as Hearth outputs (`src/output/ha.rs`).
- [x] USB serial passthrough on bridges (`src/serial.rs`, `crates/hearth-bridge/src/serial.rs`):
      devices a plugin declares are tunnelled to it unchanged; ESP32 devices are flashed with
      espflash. Used by the CrowPanel knob (`plugins/knob`, `plan/knob.md`).
