# Plan: what plays on live inputs (recognition and display)

Status: **all phases done (1–4)** (2026-11-25). Self-contained.

## Context
You want Hearth to find out what music plays on every live input (line in, system sound of a
bridge PC, phone audio, …) and show it as if it were an album from the library: in the
player bar and in Now Playing.

**Your decisions (2026-11-25):**
- **Sources:** **ask the source** (where the input itself knows what plays) and **AcoustID
  online** (an open, MusicBrainz-based service; only a fingerprint is sent, with your own
  free API key). Not chosen: matching against the library, commercial services.
- **Besides showing it:** a **listening history** of recognised tracks per input.

**Already in place:**
- **Live inputs:** bridge inputs (`bi:<bridge>:<dev>`, system sound and audio inputs over
  HEP), this server's own inputs (`src/inputs.rs`), the Android app's phone audio
  (endpoint capture).
- **Display today:** a zone playing an input shows its name and "LIVE". Internet radio
  already carries a song title (`ZoneSnapshot.live_title`, from the stream).
- **Metadata services:** `src/metadata.rs` talks to MusicBrainz, with a contact setting for
  the User-Agent (`metadata_contact`; only what you set, never your email otherwise).
- **No fingerprinting** and no play history yet.

## How it fits together
- **One record per input**, `InputMeta`: title, artist, album, cover, duration, position,
  playing, where it came from (`source`: mpris, android, acoustid), MusicBrainz ids when
  known, and since when.
- **The best source wins:** what the source says is preferred over AcoustID; anything older
  than its track length (or 10 min) runs out.
- **Zones that play an input** carry `recognized` in their snapshot. The bar and Now Playing
  then show it like a library track:
  - title; artist · album; the cover (served by Hearth, cached);
  - progress when duration and position are known;
  - a small "LIVE · recognised by …" chip.
  - Without a recognition it stays as today.
- **Off switch:** recognition can be switched off per input, in Settings and in the Inputs
  view of the UI plan. AcoustID is off until you enter a key.

## Phases (each committed when you say so)

1. **Model and display, with bridge PCs as the first source.**
   - HEP 28 **InputMeta** (bridge or endpoint → server): JSON `{dev, title, artist,
     album, duration_ms?, position_ms?, playing, art_url?, art?}`. `art` is the picture's
     bytes (base64, ≤ 512 KB) for pictures the server can't fetch (file:// URLs);
     `art_url` (http/https) is fetched and cached by the server. Older servers ignore the
     message.
   - **Bridge** (system sound on a Linux desktop): while the system input is sending, it
     asks the playing MPRIS player every 2 s. It uses `busctl --user --json=short`
     (systemd, present on desktops; no new dependency) for Metadata, PlaybackStatus and
     Position, picks the player that is playing, and sends InputMeta when something
     changes. It covers Spotify, browsers, VLC, Rhythmbox and others.
   - **Server:** a store of the latest InputMeta per input, expiry, `recognized` in the zone
     snapshot, `GET /api/inputs/{id}/art`, and `recognized` in `/api/inputs`.
   - **Web:** the bar and Now Playing render a recognised track like a library one. The
     cover colours follow the cover (or the theme, after the UI plan's phase 2), with
     progress, the chip, and an expanded and kiosk view.
   - **Tests:** unit tests for the MPRIS parsing (busctl output fixtures); the real bridge
     with a fake `busctl` in its PATH (no real players); a fake bridge sending InputMeta
     (expiry, art upload and URL, a zone grouping and ungrouping); a jsdom suite for the
     bar and Now Playing.

2. **Phones: the Android app reports what the phone plays.**
   - Shared phone audio (an endpoint capture input) carries metadata from the phone's
     active media session: `MediaSessionManager.getActiveSessions` through a notification
     listener. You allow "notification access" once; the app explains why and works
     without it.
   - It sends title, artist, album, duration, position, playing state and the cover
     (scaled, as `art`) when they change.
   - **Tests:** a unit test for the conversion; on the emulator only, an instrumented test
     with a test media session.

3. **Listening history.**
   - A table `heard`: input, input name, zone(s), title, artist, album, MusicBrainz
     recording id, source, started, ended. Entries are merged when the same track continues
     and closed when it changes or stops.
   - `GET /api/history?input=&before=&limit=`, and deletion (one entry, or all of an
     input). Retention is a setting (default: keep everything).
   - **Web:** "Recently heard" per input in the Inputs view (the UI plan's phase 1), with
     cover, time and source; a tap opens a detail with the MusicBrainz link when known.
   - **Tests:** an API suite (merging, closing, paging, deletion, retention); a UI suite.

4. **AcoustID.**
   - **Fingerprints:** `fpcalc` (Chromaprint's command-line tool), run as a separate
     program on the raw input audio (`-format s16le -rate … -channels … -`, up to 120 s).
     It's an optional dependency: without it, AcoustID stays unavailable and Settings says
     so. Gentoo: `media-libs/chromaprint[tools]`; Debian and the Pi image:
     `libchromaprint-tools`.
   - **Track starts:** the input's level is followed; silence (below −50 dBFS for ≥ 1 s,
     adjustable) between loud parts marks a new track (vinyl and CD).
   - **The limitation, and how it's handled:** an AcoustID lookup needs the track's full
     length, which a live input only knows once the track has ended. So:
     - the first track of a session is looked up when it ends (with its real length) and
       goes into the history; meanwhile Now Playing shows "Listening…";
     - once a track is known, Hearth follows its release (track list and lengths from
       MusicBrainz). After the next silence it expects the next track, shows it at once,
       and checks it with a lookup using the expected length once 30 s are in. If the check
       fails, it falls back to waiting for the end;
     - continuous mixes without silence get only the end-of-track lookups.
   - **First step of this phase:** a short check of how much the length may be off, using
     your API key and a fingerprint of one of your library files. Only the fingerprint
     goes out. If the tolerance turns out wide, early lookups with a guessed length come
     in.
   - **Services:** AcoustID (`api.acoustid.org/v2/lookup`, at most 3 requests/s),
     MusicBrainz (release and track list, 1 request/s, Hearth's User-Agent) and the Cover
     Art Archive for the cover. The API key goes in Settings or `hearth.toml`, never in
     chat.
   - **Tests:**
     - fake AcoustID, MusicBrainz and Cover Art Archive servers (base URLs configurable
       for tests), and a fake `fpcalc` returning fixture fingerprints;
     - silence detection on generated test signals (silent audio only);
     - the release-following logic as unit tests (expected next track, check failing →
       fallback).

## Critical files
- `crates/hearth-core/src/proto.rs` (28 InputMeta), `crates/hearth-bridge` (MPRIS through
  busctl).
- `src/capture.rs` / `src/inputs.rs` (meta per input, silence tracking), new
  `src/recognize.rs` (store, expiry, AcoustID pipeline, release following).
- `src/zone` (snapshot `recognized`), `src/api.rs` (art, history), `src/metadata.rs`
  (MusicBrainz release lookups).
- `android/…` (notification listener, media sessions).
- `web/app.js` (bar, Now Playing, history in the Inputs view).

## Order with the UI plan
The history needs the Inputs view (UI plan phase 1), and recognised covers use the
cover/theme colour switch (UI plan phase 2). Either do UI phases 1–2 first, or phase 3 here
adds a simple history list to the Radio page and moves later.

## Verification
- **New suites per phase** (fake bridge, fake busctl, fake services); `tests/run.sh` passes
  after each phase.
- **Silent audio only:** no real players, no real speakers. The Android tests run on the
  emulator only.
- **Network:** nothing goes to AcoustID or MusicBrainz in tests. The one real AcoustID check
  in phase 4 sends a single fingerprint, only after you've entered your key.
