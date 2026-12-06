# Plan: automatic playlists

Status: **done** (2026-11-29: phase 1 sound features and moods as data; phases 2–6 the For You slot, the Mixes plugin with smart playlists, mixes, mood mixes and radio, the docs). Split into core + the `plugins/mixes` plugin on 2026-11-29.

## Context
From your list of ideas (cluster C): playlists that make and update themselves.

**Your decisions (2026-11-29):**
- **All four kinds:**
  - **Smart playlists:** rules that update themselves.
  - **Mixes from your listening:** per person, refreshed daily.
  - **More like this:** a radio from a track, album or artist.
  - **Mood and energy mixes:** from the sound itself.
- **New sound analysis:** the background analysis gains tempo (BPM), energy, danceability,
  brightness and key. All of it is computed locally from the audio, with no online service.
- **Everything lives on For You** (the start page), not in the Playlists page.
  - A mix or smart list can still be **saved as a normal playlist** by an explicit "Keep as
    playlist". That makes a fixed copy, so the Playlists page stays yours.
- **Core and plugin, decided 2026-11-29:**
  - the sound features and a "For You" slot for plugins are core;
  - smart playlists, mixes, moods and radio are one real plugin, `plugins/mixes`.

  See "Core and plugin" below.

**Already in place:**
- **The search language** (`src/library/query.rs`, about 30 functions): artist, album, genre,
  tag, year, added, plays, favourite, origin, lengths and more, with boolean logic. Smart
  playlists can be saved searches in exactly this language.
- **For You** (`src/library/foryou.rs`, multi-user phase 6): album rows per person (recently
  played, played a lot but not lately, more like your favourites with "seed" artists sharing
  genres and tags, new from artists you like).
- **Listening history:** `plays` per person, counted by the Last.fm rule, with skips; reports
  over it (`src/library/reports.rs`).
- **Favourites** per person; the ratings example plugin.
- **Audio analysis** (`src/analysis.rs`, background, streaming over decoded audio): a waveform
  (1000 points, RMS and brightness above ~4 kHz), loudness (LUFS, LRA), true peak, and silence
  at start and end. Stored per track and versioned (`VERSION`), so new fields mean a new
  analysis version.
- **Track metadata:** genres and tags (MusicBrainz genres), artist relations through
  `track_artists`, years, origins.
- **Queues and zones:** playing a list of track ids on a zone, with the queue modes.
- **Where For You already reaches:** the HA integration's media browser has a "For you" node,
  and the knob menu can get a "For you" entry.

## Core and plugin
- **Core**, because it needs the decoded audio or is library data everything uses:
  - **Sound features:** analysis version 3 in the existing background analysis, plus the
    search fields (`bpm:`, `energy:`, `key:`, `camelot:`, `dance:`) and track details. Plugins
    have no access to decoded audio, and streaming whole files through the WASM boundary would
    be slow.
  - **Moods as data:** library-relative percentile thresholds and `mood:` in search. These are
    computed with the features so search can use them. The mood *mixes* belong to the plugin.
  - **A `foryou.rows` slot** in the plugin API (frontend), so plugins can add rows to the start
    page. Also a `for_you` read path, so HA's For You node and the knob menu can list what
    plugins put there. Plugins describe their rows through a backend route.
- **Plugin `plugins/mixes`** (WASM backend, its own database, a web part), everything else:
  - **Smart playlists:** saved searches, sort and limit, kept in its own database, evaluated
    through `hearth_get` search, with the rule editor in its web part.
  - **Mixes and mood mixes:** a nightly `schedule`. It reads `plays` and the library through
    its read-only `hearth` schema (permissions `history.read`, `library.read`) and stores the
    results in its own database.
  - **Radio:** follows `track_start` events, tops up the queue with `hearth_zone`, and computes
    similarity from library data and the sound features.
  - **"Keep as playlist":** through `library.write`.
  - **Generated covers:** in its web part, as canvas mosaics.
  - **Its routes** (start radio, list mixes, create smart playlist) are what the MCP plugin
    calls, through the cross-plugin route calls of `plan/ai-mcp.md`.
- **What this means:**
  - Everything goes through Hearth's normal API, so permissions, zone limits, party mode and
    shared listening apply.
  - The plugin can be switched off without losing the sound features or search.

## Design

### Sound features (the analysis grows)
- **Analysis version 3:** the existing streaming analyser computes, per track:
  - **Tempo (BPM)** with a confidence value. Onset strength (spectral flux on a mel-like band
    split), then autocorrelation and a comb-filter tempo estimate in 60–200 BPM, with
    half/double resolved by a prior around 120.
  - **Energy (0–1):** loudness-normalised RMS density plus spectral flux, so a loud master and
    a quiet one of the same song score alike.
  - **Danceability (0–1):** beat strength and regularity (peak height and stability of the
    tempo autocorrelation) combined with tempo closeness to danceable ranges.
  - **Brightness:** the existing high-band share, summarised per track.
  - **Key and mode:** chroma (12 pitch classes) correlated with major/minor key profiles
    (Krumhansl–Schmuckler, from the published values), giving e.g. "A minor", a confidence,
    and the Camelot code for smooth transitions.
  - **Acousticness hint:** a low spectral-flatness and percussiveness share; only a weak
    signal, used as a tie-breaker.
- **Written from scratch.** The common libraries for this (Essentia: AGPL; aubio: GPL) are off
  limits, because Hearth stays free of GPL code.
- **Re-analysis:** existing tracks are re-analysed in the background, at a low priority. It is
  resumable and doesn't disturb playback (same scheduler as today). A Pi gets throttled.
  Progress shows in Settings.
- **Searchable:** `bpm:120-130`, `energy:>0.7`, `key:"A minor"`, `camelot:8A`, `dance:>0.6`,
  `mood:calm`, the last derived as below.
- **Shown:** in track details (tempo, key, energy) and as a filter in search.
- **Accuracy is checked against generated test material** (click tracks at known tempos, tones
  in known keys), plus a small set of the user's own tracks that you check by ear later. No
  claims beyond that.

### Moods (derived from the features)
- **Simple, explainable rules, not a black box:**

  | Mood | Rule (roughly) |
  |---|---|
  | Calm | energy < 0.35, tempo < 100 or low beat strength |
  | Focus | energy 0.25–0.55, low dynamics changes, few vocals hints (bright mid band steady), steady tempo |
  | Energetic | energy > 0.65, tempo > 115 |
  | Party | danceability > 0.65, energy > 0.55 |
  | Melancholic | minor key, energy < 0.5 |

- **Thresholds** are relative to your library: percentiles, not fixed numbers, so a library of
  quiet jazz still has an "energetic" end.
- **Genres and tags** (e.g. "ambient", "classical") nudge the mood when the sound is ambiguous.

### Smart playlists (rules)
- **Defined by a search in Hearth's search language,** including the new sound fields, plus:
  - an optional **sort** (random, most played, recently added, tempo rising, …);
  - a **limit** (by count or duration).
- **The rule editor:** a simple form for the common rules (genre, year range, plays, favourites,
  added within, mood, tempo range) that writes the search text. You can edit the text directly
  too.
- **Who sees them:** owned by a person; private or shared with the household, like playlists in
  multi-user phase 3.
- **Kept up to date:** evaluated whenever opened or played, so they're always current; cached
  briefly.
- **"Keep as playlist":** a fixed copy as a normal playlist.

### Mixes from your listening (per person, refreshed daily at night)
- **On repeat:** what you've played most in the last 30 days, at track level.
- **Forgotten favourites:** tracks you played a lot or marked as favourite, not heard in 90
  days.
- **Discover in your library:** tracks never or rarely played that fit your taste: the seed
  artists, genres and tags from For You, plus the sound profile of what you play.
- **Daily mix 1–3:** clusters of your listening by style and sound (genre/tag families plus
  features). Each mix mixes favourites with nearby unplayed tracks, about 50 tracks, varying
  daily.
- **Mood mixes:** Calm, Focus, Energetic, Party (and Melancholic if you want it), drawn from the
  whole library with a bias towards your taste.
- **Who gets them:** each person; the household (guests, devices) gets household mixes from the
  shared history.
- **Rules for every mix:** no artist more than twice in a row, no track twice, and skips count
  against a track.

### More like this (radio)
- **Starting points:** any track, album or artist (track menu, album page, artist page, Now
  Playing): **"Start radio"** fills the zone's queue and keeps topping it up while it plays.
- **Similarity score, from what Hearth knows:**
  - shared artists and collaborations (`track_artists`);
  - genres and tags (weighted, rarer ones count more);
  - era (years apart);
  - sound (distance in tempo, energy, danceability, brightness and key compatibility via
    Camelot neighbours);
  - and your own co-listening: tracks often played in the same session.
- **Variety:** a walk that drifts slowly from the seed instead of repeating it. It avoids
  recent tracks and artist repeats, and skipped tracks steer it away.
- **Tuning:** "More like this" and "Less like this" on queue items nudge the radio.
- **Party mode and shared listening:** the radio's top-ups are added like the host's queue
  items, and party request rules apply to people's requests as usual.

### For You (the only home)
- **Rows added to the start page:**
  - Your mixes (On repeat, Forgotten favourites, Discover, Daily mixes);
  - Mood mixes;
  - Your smart playlists, with "New smart playlist";
  - Radio from what you played last.
- **Each card:** shows a generated cover (a mosaic of four album covers with the mix name),
  play, shuffle, and "Keep as playlist".
- **Outside the web app:**
  - the HA integration's "For you" node lists the mixes and smart lists;
  - the knob menu gets a "For you" entry;
  - Android shows them on its start page if it already mirrors For You, otherwise noted for
    later.

### Plugins
- **Read access:** the sound features become readable for plugins through the existing
  `library.read` API paths and the plugin database's `hearth` schema whitelist.
- **A hook to add mixes** (`for_you`) is a candidate for later and is noted, not built.

## Phases (each committed when you say so)

0. **Housekeeping.** Save this plan as `plan/autoplaylists.md`, with the core/plugin split.

1. **Core: sound features and moods as data.**
   - Analysis version 3: tempo, energy, danceability, brightness summary, key/mode/Camelot,
     the acousticness hint.
   - Background re-analysis with throttling.
   - Library-relative mood thresholds.
   - The search fields (`bpm:`, `energy:`, `key:`, `camelot:`, `dance:`, `mood:`) and track
     details.
   - **Tests:**
     - **Unit:** generated click tracks at 80/120/174 BPM within ±2 BPM; tones and chords in
       known keys; energy ordering; loudness-normalised energy; percentile moods.
     - **API:** the fields are stored and searchable.
     - **Re-analysis:** resumes after a restart.

   **Done, as built (2026-11-29):**
   - **`src/features.rs`** (new, written from scratch): the mono mix low-passed and decimated
     to ~11 kHz; a 1024-point spectrum every 128 samples (~86 frames/s) for the onset strength
     (log-compressed spectral flux), high-band share and flatness; a 4096-point spectrum every
     8th frame for the chroma (100 Hz–2 kHz).
     - **Tempo:** autocorrelation of the detrended onset envelope, scored by a comb over 4 beat
       multiples, minus evidence for a beat at half the period, times a broad prior around
       120 BPM; 60–200 BPM on a 0.25 BPM grid, refined by a parabola.
     - **Key:** Pearson correlation of the chroma with the 24 rotated Krumhansl–Kessler
       profiles; Camelot code from the key.
     - **Energy, danceability, brightness, acousticness:** combinations of level-independent
       measures (log-spectral flux, transient share, high-band share, flatness, beat strength,
       tempo).
     - Under 5 s, or (nearly) silent: no features.
   - **`src/analysis.rs`:** `VERSION` 3. The waveform blob keeps its own `WAVEFORM_VERSION` 2,
     so clients see no change. The analyser feeds the extractor sample by sample, streaming as
     before.
   - **Storage:** feature columns added to `track_analysis` by `analysis::migrate`.
   - **Background re-analysis:** new and changed files go first, then tracks of older
     versions. An old row keeps its loudness/ReplayGain until it's redone, and the work is
     resumable per track.
     - On machines with ≤ 4 cores, it pauses as long as each track took (about half a core).
     - `HEARTH_ANALYSIS_IDLE_SECS` shortens the idle wait for tests.
   - **`src/library/moods.rs`:** percentile ranks of energy and danceability across the
     library, the five mood rules, calm-genre nudge. Stored as `energy_pct`, `dance_pct`,
     `moods` (",calm,focus,"); recomputed at start and after every batch of 20 analysed
     tracks.
   - **Search** (`src/library/query.rs`): `bpm:` (a single number matches ±3 BPM),
     `energy:`, `dance:` (0–1 or a percentage, a single number means at least), `key:` and
     `camelot:` (enharmonics match through the Camelot code), `mood:`. It matches the sound mood
     *or* tags of a "Mood" tag category, if one exists, so existing searches keep working.
   - **Web:** track details show tempo, key (Camelot), energy, danceability, moods.
     Settings → Music folders has a "Sound analysis" line with progress.
   - **Measured on generated material:**
     - clicks at 80/120/174 BPM → 80.0/120.2/173.8 BPM (confidence 1.0);
     - C major, A minor, G major, D minor progressions all right (confidence 0.90–0.94);
     - clicks 14 dB quieter keep the same energy (0.96) and danceability;
     - chords 0.25 vs clicks 0.96 energy.
   - **Speed:** about 1.5 s per track including decoding (≈ 40 tracks/min on this machine), so
     the 1 496-track library is re-analysed in about 40 minutes. A Pi is several times slower,
     and throttled.
   - **Tests:**
     - **Unit:** `features::tests` (tempo, keys, energy ordering and level independence,
       short/silent, key parsing and Camelot), `moods::tests`, query number parsing.
     - **API suite:** `soundfeatures` (generated library from `tests/gen/sound.py`), covering
       analysis, details, every search field, helpful errors, and re-analysis of an older
       version keeping the loudness meanwhile.
   - **Decisions:**
     - `mood:` matches both sound moods and a "Mood" tag category, rather than renaming one.
     - Key names use C#, Eb, F#, Ab, Bb in both modes.
     - Moods are only as good as the simple rules: they're for you to judge on your library
       (finalization plan).

2. **Core: the For You slot.**
   - `foryou.rows` in web/plugins.js, rows from plugins on the start page.
   - A `for_you` read path listing plugin rows, for HA's For You node and the knob menu.
   - Plugin read access to the sound features in the `hearth` schema whitelist.
   - **Tests:** the plugin points suite (a test plugin adds a row; switching the plugin off
     removes it); the HA browse suite and the knob suite list plugin rows.

3. **Plugin `plugins/mixes`: smart playlists.**
   - The package (manifest with `library.read`, `history.read`, `library.write`,
     `zones.control`, `events`, `storage`, routes for users).
   - Smart playlists in its own database, the rule editor, evaluation, play, "Keep as
     playlist", its For You row.
   - **Tests:** API (create, evaluate, limits, visibility per role) and the UI suite.

4. **Plugin: mixes and mood mixes.**
   - The nightly per-person generation of On repeat, Forgotten favourites, Discover, Daily
     mixes 1–3 and mood mixes, with the variety rules, generated covers and For You rows.
   - **Tests:** a seeded history gives the expected membership; variety rules hold; per-person
     separation; the nightly schedule runs (accelerated in tests); the UI suite.

5. **Plugin: radio.**
   - Similarity, start radio from track/album/artist (track menu, album and artist actions,
     Now Playing), top-up on `track_start`, drift, more/less like this, skips steering.
   - It respects party mode and shared listening.
   - **Tests:** similarity ordering on a synthetic library; no repeats; top-up keeps the queue
     filled on silent fake devices; skips steer; party rules.

6. **Documentation.** `docs/for-you.md` (mixes, smart playlists, radio, moods, the search
   fields; that they come from the Mixes plugin), docs/search.md, docs/library.md,
   docs/plugins (the new slot and read paths), README (docs-after-plans).

   **Done, as built (2026-11-29), phases 2–6:**
   - **Phase 2, core** (`src/plugins.rs`, `src/permissions.rs`, `src/api.rs`, `src/wasmhost.rs`,
     `web/plugins.js`, `web/app.js`):
     - Manifest `[backend] foryou = true` (needs `routes`). Hearth asks such a plugin's routes
       `GET /foryou` (rows) and `GET /foryou/<item>/tracks`, **as the person looking**, through
       the same checks as `/api/plugins/<id>/r/…` (`call_route`).
     - `GET /api/foryou/plugins` (all rows, a failing plugin left out),
       `GET /api/foryou/plugins/<id>/<item>/tracks`, and
       `POST /api/foryou/plugins/<id>/<item>/play {zone, mode, shuffle}`: the tracks from the
       plugin, queued **with the caller's rights** (zone limits, party requests). An answer
       with `radio` then gets `POST /radio/follow`, unless party mode made it a request.
     - `/api/query?fav_of=<user>`, for plugin principals only: `is:fav` for a smart
       playlist's owner.
     - `track_analysis` added to the plugin database's readable tables, so the sound
       features are there once phase 1 lands.
     - Web: the `foryou.rows` slot; plugin rows on For you as cards with a mosaic of four
       covers, play, shuffle, and "Keep as playlist" (done in the browser as the person, so
       the plugin needs no `library.write`).
     - Home Assistant: For you lists plugin rows as folders (`hearth://foryou/plugin:<p>:<row>`);
       items play whole (`hearth://foryouplugin/<p>/<item>`).
     - Knob: a **For you** menu entry. It plays an item's tracks with `zones::post`, without
       radio top-ups.
   - **Phases 3–5, `plugins/mixes`** (Rust → WASM, its own workspace, in CI's rustfmt loop
     and the Docker image):
     - **Manifest:** `storage`, `library.read`, `history.read`, `zones.read`,
       `zones.control`, `events`. Settings: tracks per mix, mood mixes on/off, radio batch.
       `routes = "any"`, so listeners, guests and the knob get rows; the routes that change
       something check roles themselves.
     - **Data:** the library (tracks, artists, genres plus genre tags, features when there)
       is loaded from the `hearth` schema, in pages, per instance; it's dropped after a scan
       and at the nightly run. Its own tables: `smartlists`, `mixes`, `radios`.
     - **Smart playlists:** a search through `/api/query` (with `fav_of`), then a sort
       (random, title, artist, added, year, plays, least played, tempo) and count/minute
       limits.
       - Private or shared. Only the owner (or an admin) changes one. A bad search is
         refused with the search's own message.
       - Web: an editor with a live preview, and a manager (edit, delete).
     - **Mixes** per person, and 0 for the household:
       - On repeat (≥ 2 plays in 30 days);
       - Forgotten favourites (≥ 3 plays or a favourite, none in 90 days);
       - Discover (≤ 1 play, scored by your genre weights);
       - Daily mixes 1–3 (your top three genres, about 3 favourites to 2 fresh);
       - moods Calm/Focus/Energetic/Party (Hearth's moods once analysed, genre words before).
       - Rules: no track twice; no artist three in a row unless only that artist is left;
         often-skipped tracks out.
       - Made when missing or older than 20 h, nightly at 04:00 for everyone who listened,
         or on `POST /refresh`. Picks are seeded per day, so they're stable within a day.
     - **Radio:** a profile of the seed (artists, genres, era, tempo/energy when known), plus
       the last five played (drift) and "more like this". Minus "less like this" and early
       skips. Plus co-listening (plays within two hours, by anyone). Plus a little noise.
       - No repeats (the last 200). Variety against the two before.
       - Tops up 10 tracks when fewer than 5 are left (`on_event` zone changes).
       - It stops when something else plays, the zone refuses, or party mode turns the
         addition into a request.
       - `follow` and `steer` are for users and admins only.
       - Web: "Start radio" in the track actions, "Radio" on album and artist pages,
         More / Less like this on Now Playing while a radio follows the zone.
   - **Phase 6, docs:** `docs/for-you.md` (new), `docs/plugins.md` (Mixes),
     `docs/plugins/{manifest,frontend-api,backend,database}.md` (the `foryou` flag, the
     slot, For you rows, `track_analysis`), and links from library, Home Assistant, knob and
     the docs index.
   - **Tests:** `mixes` (API), `mixesgui` (UI), `mixesha` (HA media browser), on the new
     "mixes" test library from `tests/gen_music.sh`. The knob suite's menu check still holds.
   - **Decisions (conservative, yours to change):**
     - `routes = "any"` instead of "users", so the knob, Home Assistant and listeners see
       rows.
     - No `library.write`: "Keep as playlist" runs in the browser as the person.
     - Only users/admins keep a radio going. Listeners can play its first batch.
     - The knob plays mixes without radio top-ups.
     - Melancholic isn't a mood mix (the plan's "if you want it").
     - "More / Less like this" are on Now Playing, not on each queue item.
   - **Left over:**
     - the form-style rule builder (the editor takes search text, with a hint line);
     - "Start radio" from Now Playing itself;
     - Android's start page;
     - an accelerated test of the nightly schedule (the cron is set; generation on demand is
       tested);
     - more than 10 000 distinct played tracks per person are cut off in the history query.

## Critical files
- **New, core:**
  - `src/features.rs` (tempo, energy, key: the DSP);
  - `src/library/moods.rs` (percentile thresholds).
- **New, plugin:**
  - `plugins/mixes/` (`plugin.toml`, `migrations/`, Rust backend for smart lists, mixes,
    radio, similarity; `web/` for For You rows, the rule editor, start radio, covers);
  - `tests/api/mixes.py`, `tests/api/radio.py`, `tests/ui/mixes.mjs`.
- **Changed:**
  - `src/analysis.rs` (version 3), `src/library/analysis.rs` (storage);
  - `src/library/query.rs` (the new fields);
  - `web/plugins.js` (`foryou.rows`), `web/app.js` (For You rendering of plugin rows, track
    details);
  - `src/plugins.rs` / `src/wasmhost.rs` (the `for_you` read path, the feature whitelist);
  - `custom_components/hearth/browse_media.py` and `plugins/knob/src/lib.rs` (list plugin
    rows).

## Verification
- **Tests:** unit and suite tests per phase as listed, plus the full `tests/run.sh` after each
  phase, and CI on every push.
- **Silent only:** radio and mixes only ever play on silent fake devices in tests.
- **The real check is yours:**
  - do the mood mixes feel right on your library;
  - do tempo and key look right on a few tracks you know;
  - is the radio pleasant over an evening.
