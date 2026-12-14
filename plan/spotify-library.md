# Plan: Spotify in the library, played from Hearth's queue

Status: phases 0–6 done (2026-12-14): 0 checked with your account; 1 deployed (881b250); 2–5 built
and tested against the fakes, deployed with rc.8. Still to try with your account: playing from
the queue (phase 3) and Spotify's queue for gapless runs (`POST /me/player/queue`, phase 4).

**How phases 2–5 turned out:**
- No separate "Hearth" device: the queue uses the zone's own device, else any ready one (a
  device's sound is a live input any zone can play).
- `Cmd::ServiceEnded` / `Cmd::ServiceAdvanced` move the zone on; `src/spotify/queue.rs` follows
  the SDK's reports. The device stops when the zone pauses, stops, goes past the entry or opens
  something else (the zone opens the next entry before the current one has been heard).
- Liked Songs: mirrored with the library, a playlist card and page (`#/spotify/liked`), in the
  search's "In your Spotify library". The search page has the source filter too.

**Phase 0 result (Check access, your account, 2026-12-14):**
- Allowed:
  - `/me`, `/me/albums`, `/me/following?type=artist`, `/me/playlists`, `/me/tracks`;
  - `/albums/{id}/tracks`, `/playlists/{id}/items`, `/search`;
  - `/me/player`, `/me/player/queue` (GET);
  - `/me/library/contains`, `PUT /me/library` (saving and following).
- Refused (403) since Spotify's 2026 changes:
  - `/playlists/{id}/tracks` (fixed in a5b37b2: playlist pages use `/items`);
  - `/me/albums/contains`;
  - `PUT /me/albums`;
  - `PUT /me/following`.
- Not yet tried: `POST /me/player/queue` (adding to the queue, phase 4), which needs playback.

**Your decision (2026-12-14):** saving and following in Spotify from Hearth isn't needed now.
The library is a read-only mirror of your Spotify library. Both-way changes move to a later,
optional phase (through `/me/library`).

## Context
You want your Spotify music to show up in Hearth's library next to your own: albums under
Albums, artists under Artists, playlists under Playlists, each marked with a Spotify icon. You
want to start it from Hearth like any other music.

**Your decisions (2026-12-14):**
- **Hearth's queue plays it.** Spotify tracks are ordinary entries in Hearth's queue, mixed
  freely with your own music. Shuffle, Play next, Mixes, party mode and alarms all work on them.
  Today the album or playlist is handed to Spotify, which then owns the queue.
- **Everything goes in its own place, marked with an icon:**
  - saved albums under Albums;
  - followed artists under Artists;
  - playlists (your own and followed ones) under Playlists;
  - Liked Songs where Hearth lists tracks. You said "alles", so I read it as included; say if
    not.
- **One Spotify account per server**, as today. Per-person accounts become a later phase.

**Already in place:**
- **Spotify Connect devices** (`src/spotify/devices.rs`): Spotify's Web Playback SDK runs in a
  hidden Chromium per device. What a device plays arrives as a live input that any zone can play,
  in sync. The SDK reports its state (track URI, position, paused, what comes next), and Hearth's
  play, pause, seek, next and volume controls reach the device.
- **Web API with the user's token** (`src/spotify/webapi.rs`, `src/services/spotify.rs`):
  - catalog search;
  - album and artist pages;
  - `/me/playlists`, `/me/albums`, playlist tracks;
  - `PUT /me/player/play`.
- **Linked albums and artists** (`linked_albums`, `linked_artists`): added one by one, merged
  into Albums and Artists in the web app with a badge.
- **Live inputs keep the queue** (`Cmd::PlayNow`, 2026-12-14): Spotify taking over a zone from
  the phone no longer wipes Hearth's queue.

## Limits to design around
- **One account plays one stream at a time.** Spotify allows a Premium account to play on
  one device at once.
  - Two zones can't play different Spotify tracks at the same time. A group plays one
    stream to all its speakers, which is fine.
  - When a second zone starts a Spotify track, the first zone's Spotify track stops (Spotify
    moves the playback). Hearth then pauses that zone and says why, instead of letting it hang.
- **One device is enough for Hearth's queue.** A device's sound is a live input, and any zone
  can play any input, so the queue doesn't need a device in every zone.
  - Hearth uses one device as its own player: the zone's device if it has one, otherwise a
    shared "Hearth" device.
  - The per-zone devices stay for starting Spotify from the phone.
- **Delay:** pause and seek reach the speakers after the zone's delay, as with every live input.
- **Gaps:**
  - Between two Spotify tracks, gapless takes Spotify's own queue (phase 4). Until then there's
    a short gap of about half a second.
  - Between Spotify and your own music, the source changes, so there's a short gap.
- **Spotify's API for developer apps:**
  - Since November 2024 developer apps get no recommendations, no audio features and no related
    artists.
  - Spotify's own algorithmic and editorial playlists (Discover Weekly, Daily Mix, …) can't be
    read.
  - So those playlists won't show. Hearth's own Mixes and audio analysis can't use Spotify
    tracks: Hearth never has the files.
  - The February 2026 developer-mode changes are checked in phase 0.
- **New permissions:** reading and changing saved albums, followed artists, Liked Songs and
  playlists needs new scopes:
  - `user-library-read` and `user-library-modify`;
  - `user-follow-read` and `user-follow-modify`;
  - `playlist-read-private` and `playlist-read-collaborative`.

  You log in to Spotify once more after the update.

## Design

### The library mirror
- **What it holds:** a table `spotify_library` with
  - `kind`: album, artist, playlist or track;
  - `spotify_id`;
  - `data` (JSON: title, artist, cover, year, track count, duration);
  - `added_at`, `position`, `synced_at`.
- **Why a mirror:** the Albums, Artists and Playlists pages load from it at once. Sorting,
  filters and search work without asking Spotify each time.
- **Sync:**
  - when the account connects, every 30 minutes, and on **Sync now** (Settings → Spotify);
  - paged and incremental (by `added_at`), within Spotify's rate limits (with back-off);
  - things removed in Spotify disappear from the mirror.
- **Read-only:** the mirror follows your Spotify library. Hearth doesn't save or follow
  anything in Spotify (a later phase may, through `/me/library`). The albums and artists linked
  by hand so far stay; a linked album that's also saved shows once.
- **In the web app:**
  - Albums, Artists, Playlists and the track lists show Spotify items mixed in, each with the
    Spotify icon.
  - A source filter (All · Mine · Spotify) on each page; it's remembered.
  - Artist pages put your albums and the Spotify ones of the same artist together (matched by
    name, MusicBrainz id where known).
  - Search finds the mirror first (fast, offline), then the catalog as today.
- **Liked Songs:**
  - a playlist "Liked Songs (Spotify)";
  - their tracks where Hearth lists tracks, with the icon;

### Spotify tracks in Hearth's queue
- **Queue entries:**
  - A queue entry gets a persisted `uri` (`spotify:track:…`) next to `source: "spotify"`, with
    title, artist, album, duration and cover, so the queue survives restarts.
  - The album and playlist Play, Play next and Add to queue buttons resolve tracks through the
    Web API (album: up to 50 per page; playlist: paged, up to a limit such as 2,000) and
    queue them like local tracks, with who added them.
- **The player:** when a Spotify entry comes up, the zone:
  1. picks the device (the zone's own, else the shared "Hearth" device);
  2. calls `PUT /me/player/play` with the track's URI on it;
  3. plays that device's live input;
  4. follows the SDK's state:
     - position for Now Playing;
     - the track's end: paused at 0 with the track in `previous_tracks`, or the duration plus a
       margin as a fallback;
     - then it moves to the next entry, local or Spotify.
- **Controls:**
  - Pause, seek and skip work on the entry as on a local track, through the SDK.
  - Volume stays Hearth's zone volume, and the device plays at full level.
- **The one-stream rule:**
  - Hearth notices when the device stops because Spotify moved elsewhere (another zone, the
    phone).
  - It pauses the zone with "Spotify is playing on <where>" instead of skipping through the
    queue.
- **History:**
  - each Spotify entry counts for whoever queued it, like local tracks;
  - the device-based counting stays for Spotify started from the phone;
  - Recording stays forbidden as today unless allowed.
- **Spotify started from the phone** works as now: the zone switches to the device's input
  (live, Spotify owns the queue), with Hearth's queue kept behind it.

### Gapless (phase 4)
- **Queueing the next track:**
  - While a Spotify entry plays and the next entry is Spotify too, Hearth adds it to Spotify's
    queue about 15 s before the end (`POST /me/player/queue`).
  - The device then moves on by itself without a gap. Hearth sees the new track in the SDK
    state and advances its index without reopening the input.
- **When the queue changes:**
  - Spotify's queue can't be edited through the API, so Hearth only ever queues the one next
    track.
  - If you change what comes next after that, Hearth corrects it when the wrong track starts:
    one short glitch.

## Phases (each committed when you say so)
0. **Check with your account:**
   - the new scopes (log in again);
   - `/me/albums`, `/me/following`, `/me/playlists`, `/playlists/{id}/items`, `/me/tracks`,
     `/me/player/queue` and saving and unsaving all work for a developer app after February 2026;
   - whatever doesn't work is dropped from the plan before building.
1. **Library mirror:**
   - table, sync and API;
   - Albums, Artists and Playlists with Spotify items, icon and source filter;
   - old links shown once next to saved albums.
2. **Spotify tracks in the queue:**
   - persisted `uri`;
   - resolving albums and playlists;
   - Play, Play next and Add to queue on Spotify items;
   - the queue shows them with the icon.
3. **The player plays them:**
   - device choice and the shared "Hearth" device;
   - start, follow, track end;
   - pause, seek and skip;
   - the one-stream rule;
   - history.
4. **Gapless runs** through Spotify's queue, with the correction when the queue changed.
5. **Liked Songs and search:**
   - the Liked Songs playlist and the tracks;
   - search over the mirror.
6. **Docs, tests, rc:**
   - `docs/streaming-and-radio.md`, `docs/library.md`, `api.md`;
   - a full test run;
   - a new rc.
7. **Later, optional:**
   - saving, following and the heart in Spotify, through `/me/library`;
   - a Spotify account per person (each person's library under "Me", the device switching
     accounts when someone else starts).

## Tests
- **The fake Web API** (`tests/fakes/fake_services.py`) gets:
  - saved albums, followed artists, playlists with paging, Liked Songs;
  - `/me/player/queue`.
- **The fake player page** (`tests/fakes/fake_browser.mjs`):
  - plays the URI it's given as a quiet tone of a set length (a few seconds per track);
  - reports state like the SDK (track change, end at position 0, previous tracks);
  - honours the queue added through the fake API.
- **Suites:**
  - sync (additions, removals, paging);
  - library pages with the icon and the filter (jsdom);
  - mixed queue: local → Spotify → Spotify → local, with the gap, the order, the history and the
    positions;
  - gapless run and correction;
  - the one-stream rule with two zones;
  - restart with Spotify entries in the queue.
- **The real check with your account:** after phases 0 and 3, silent wherever it can be.
  Nothing on the Sonos speakers without you there.
