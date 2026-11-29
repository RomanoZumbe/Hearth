# Plan: automatic playlists

Status: **planned** (2026-11-29)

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

0. **Housekeeping.** Save this plan as `plan/autoplaylists.md`.

1. **Sound features.**
   - Analysis version 3 with tempo, energy, danceability, brightness summary, key/mode/Camelot
     and the acousticness hint.
   - Background re-analysis with throttling.
   - The search fields, and track details.
   - **Tests:**
     - **Unit:** generated click tracks at 80/120/174 BPM within ±2 BPM; tones and chords in
       known keys give the right key; energy ordering on synthetic loud and quiet material;
       loudness-normalised energy.
     - **API:** the fields are stored and searchable.
     - **Re-analysis:** resumes after a restart.

2. **Smart playlists.**
   - Saved searches with sort and limit, the rule editor that writes search text, owner and
     visibility, evaluation on open/play, "Keep as playlist".
   - The For You row.
   - **Tests:** API (create, evaluate, limits, visibility per role) and the UI suite (editor,
     playing, keeping).

3. **Mixes from your listening and mood mixes.**
   - The nightly per-person generation of On repeat, Forgotten favourites, Discover, Daily
     mixes 1–3 and mood mixes.
   - Moods derived from features, with library percentiles.
   - Variety rules, generated covers, the For You rows.
   - **Tests:**
     - a seeded history gives the expected membership (on repeat, forgotten);
     - variety rules hold;
     - mood thresholds by percentile;
     - per-person separation;
     - the UI suite.

4. **More like this.**
   - The similarity score, radio from track/album/artist, top-up while playing, the drift,
     more/less like this, skips steering away.
   - It respects party mode and shared listening.
   - **Tests:**
     - similarity ordering on a synthetic library (same artist > same genre and era > far
       away);
     - no repeats;
     - top-up keeps the queue filled on silent fake devices;
     - skips steer;
     - party rules.

5. **Elsewhere and docs.**
   - The For You node in HA (mixes and smart lists).
   - The knob menu's For You entry.
   - The Android start page if it already shows For You.
   - Plugin read access to the features.
   - Docs: `docs/for-you.md` (new; mixes, smart playlists, radio, moods, the search fields),
     plus updates to docs/search.md, docs/library.md and docs/README (docs-after-plans).

## Critical files
- **New:**
  - `src/library/smartlists.rs`, `src/library/mixes.rs`, `src/library/radio.rs`,
    `src/library/moods.rs`;
  - `src/features.rs` (tempo, energy, key: the DSP);
  - `tests/api/smartlists.py`, `tests/api/mixes.py`, `tests/api/radio.py`,
    `tests/ui/foryoumixes.mjs`.
- **Changed:**
  - `src/analysis.rs` (version 3, the features), `src/library/analysis.rs` (storage);
  - `src/library/query.rs` (the new fields);
  - `src/library/foryou.rs`, `src/api.rs`, `src/zone/*` (radio top-up);
  - `web/app.js` (For You rows, the rule editor, start radio, track details);
  - `custom_components/hearth/browse_media.py`, `plugins/knob/src/lib.rs` (For You entries);
  - `src/plugins.rs` / `src/wasmhost.rs` (feature read access whitelist).

## Verification
- **Tests:** unit and suite tests per phase as listed, plus the full `tests/run.sh` after each
  phase, and CI on every push.
- **Silent only:** radio and mixes only ever play on silent fake devices in tests.
- **The real check is yours:**
  - do the mood mixes feel right on your library;
  - do tempo and key look right on a few tracks you know;
  - is the radio pleasant over an evening.
