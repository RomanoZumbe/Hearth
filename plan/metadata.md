# Plan: covers, metadata editing, album/track EQ

Status: **all phases done (1–6)** (2026-11-25). Self-contained; comes before `plan/recognition.md` unless
you say otherwise.

## Context
You want to:
- **change album covers**, by uploading one or by searching online databases. The search
  dialog opens already filled in with the artist and album name;
- **edit track metadata**: one track at a time, a whole album, several tracks at once (one
  field for all of them, find and replace, …), including all the tracks a search found;
- **attach an EQ to an album or a track on one speaker**, visible on the album page, in Now
  Playing and wherever else it matters;
- **create your own EQ presets**.

**Your decisions (2026-11-25):**
- **Where edits go:** into Hearth's **database**, so they survive rescans and the music files
  stay untouched. A separate, explicit **"Write to files"** action writes them into the tags
  (and the cover into the folder or file) when you choose to.
- **Cover search sources:** all four: **Cover Art Archive** (MusicBrainz), **iTunes**,
  **Deezer** and **Discogs**. Discogs needs your free personal token, entered in Settings.
- **Album/track EQ against the speaker's own EQ** (for example room correction): **chosen per
  assignment**, either *add to* it or *replace* it.

**Already in place:**
- **Scanning:** tags are read with `lofty` (`src/library/scan.rs` `read_meta`). Tracks are
  keyed by path; albums are grouped by album title and album artist (`album_id`).
- **Covers:** the folder image (`art_path`), embedded art, or art fetched from MusicBrainz
  and the Cover Art Archive by the background worker (`src/metadata.rs`, with its pacing and
  a User-Agent contact). Served by `album_art`.
- **EQ:** a per-speaker EQ (`src/eq.rs` `EqSettings`, up to 10 bands, preamp, auto preamp)
  at `/api/outputs/{id}/eq`, applied per sink in the player (`zone/player.rs`) and shown in
  the quality chain as "EQ · n bands". Built-in presets exist only in the web app
  (`EQ_PRESETS`).
- **The tag phase** brought picture upload (scaled in the browser, checked by its first
  bytes, stored in the database) and a modal editor pattern to reuse.

## How it fits together
- **Edits are overrides, keyed by file path:** table `track_edits(path PRIMARY KEY, fields
  JSON, updated_at)`. Its fields are title, artist, album, album artist, track number, disc
  number, year, genre and composer.
  - **The scan applies them** right after `read_meta` and before albums are grouped. So
    retitling an album or changing its album artist regroups it as if the files said so, and
    a rescan keeps the edits.
  - The original values stay readable, so every field can be reset on its own.
- **Covers are overrides too:** table `album_covers(album_key PRIMARY KEY, mime, data,
  source, updated_at)`.
  - **The key** is album artist plus title, normalised, so it survives rescans and moves
    along when an edit renames the album.
  - **The order** is a custom cover first, then the folder image, embedded art, and the
    fetched cover.
  - **Cover addresses carry a version** (`?v=`), so every client, including bridge kiosks,
    shows the new cover at once.
- **Online cover search goes through the server:**
  - The server queries the sources in parallel, with short timeouts, and returns candidates:
    thumbnail, full-size address, size and source.
  - When you pick one, the server downloads it, checks its type by its first bytes (JPEG,
    PNG, WebP) and its size (at most 3000 px, 10 MB; larger pictures are refused with a
    hint), and stores it.
  - **Requests send only the search words.** The User-Agent is the existing contact setting
    or a generic name, never your email. The Discogs token lives in `hearth.toml` or the
    Settings UI, never in chat or logs.
- **EQ presets:** table `eq_presets(id, name, settings JSON)`, the same `EqSettings`.
- **EQ assignments:** table `eq_assignments(kind album|track, item_key, output_id,
  preset_id or inline settings, mode add|replace)`.
  - **The item key** uses the same stable keys as above: the album key, or the track path.
  - **The player** works out each sink's effective EQ per track. A track EQ wins over an
    album EQ. In *add* mode it runs after the speaker's own EQ; in *replace* mode instead of
    it.
  - **Switching** happens at track boundaries, gapless, with a short crossfade of the filter
    state so nothing clicks.

## Phases (each committed when you say so)

1. **Custom covers.**
   - **API:**
     - `PUT /api/albums/{id}/cover` uploads a cover; `DELETE` goes back to the original.
     - `GET /api/albums/{id}/cover/search?q=…&sources=…` searches;
       `POST /api/albums/{id}/cover/pick {source, url}` takes a search result.
     - Album and track listings get a `cover_v` version for cache-busting.
   - **Sources:** Cover Art Archive (through MusicBrainz release groups, as the worker does),
     iTunes Search, Deezer, and Discogs (only when a token is set). Settings → Metadata gets
     the Discogs token field.
   - **Web:**
     - "Change cover…" in the album page's ⋯ menu and on its cover. It opens a dialog with
       *Upload* (file or drop; large pictures are scaled in the browser to 3000 px) and
       *Search*.
     - Search is filled in with "artist album", with a source filter. The results show as a
       grid with size and source; a click previews, *Use this cover* takes it.
     - *Restore original* goes back.
   - **Tests:**
     - API: upload, type and size checks, restore, versioning, and the search against **fake
       source servers** (no real network in tests; the source addresses can be configured).
     - UI suite; real-browser layout checks on desktop and phone.

2. **Editing metadata: track and album.**
   - **Server:**
     - `track_edits`, applied by the scan; the album regroups and the cover follows.
     - `GET/PATCH /api/tracks/{id}/meta` returns `{current, original, edited fields}` and sets
       or resets fields.
     - `PATCH /api/albums/{id}/meta` takes album-wide fields (album, album artist, year,
       genre) for all its tracks.
     - Edits rescan only the tracks they touch, at once, and send a `library_changed` event.
   - **Web:**
     - "Edit info…" on a track row's ⋯ menu opens a dialog with all fields. Edited fields are
       marked, and each has a reset.
     - "Edit album…" opens the album fields on top and **a grid of all tracks** below:
       number, disc, title and artist, editable in place with Tab and Enter, like a
       spreadsheet.
   - **Tests:** API (edit, regroup, rescan keeps edits, reset, the original stays) and a UI
     suite.

3. **Editing several tracks at once.**
   - **Selection:** check boxes on track rows (album, tag, playlist and search results).
     Shift-click selects a range, and there is *Select all*. A selection bar shows "n
     selected · Edit · Add to queue · Tag".
   - **The multi-edit dialog** shows each field with its common value, or "(several)".
     Whatever you change applies to all selected tracks; untouched fields stay as they are.
   - **Tools in the dialog:**
     - **Find and replace** in a field, with an option for regular expressions and a live
       preview of the changes.
     - **Numbering:** numbers the tracks in their current order, optionally per disc.
     - **Capitalisation:** Title Case, Sentence case.
     - **From the file name:** a pattern like `%n - %t`.
     - **Fill from MusicBrainz:** search for the release (filled in with artist and album),
       pick it, and its tracks are matched by number and length. The changes are shown as a
       before/after table before anything is applied.
   - **Server:** `PATCH /api/tracks/meta {ids, set, reset}` in one transaction; find and
     replace and the other tools are worked out in the browser and sent as plain values.
   - **Tests:** API batch tests and UI tests for the selection, the dialog and every tool.

4. **Writing to files (optional, explicit).**
   - "Write to files…" on the album page, and for a selection. First it shows what will be
     written to which files, then you confirm.
   - The server writes only the edited fields through `lofty`, keeping all other tags. It can
     also write the custom cover as `cover.jpg` into the folder, or embed it; you choose in
     the dialog.
   - **Afterwards** the edits that are now in the files are cleared, and the new modification
     time is taken over, so the next scan doesn't see a change.
   - **Safety:**
     - It refuses when a folder isn't writable, and reports per file what failed.
     - Nothing is written unless you start it.
     - **Tests only write to temporary copies**, never to your music.
   - **Tests:** tags written and read back (FLAC, MP3, M4A, Ogg), other tags kept, cover
     file and embedding, errors for read-only folders.

5. **Your own EQ presets.**
   - **API:** `GET/POST /api/eq/presets`, `PATCH/DELETE /api/eq/presets/{id}`.
   - **Web:** the speaker EQ panel shows built-in and your own presets. *Save as preset…*
     takes the current curve; your own presets can be renamed and deleted. Settings → EQ
     presets lists them, with an editor that uses the same curve view.
   - Built-in presets stay read-only, and a preset can start from one of them.
   - **Tests:** API CRUD and validation (`EqSettings::validate`); a UI suite.

6. **EQ per album or track and speaker.**
   - **API:**
     - `GET/PUT/DELETE /api/eq/assignments`, for an album or track, a speaker, a preset or
       its own curve, and *add* or *replace*.
     - Album, track and zone data list their assignments.
   - **Player:** the effective EQ per sink and track, as described above. The quality chain
     shows "EQ · album · *preset name* · added to the speaker's EQ" (or "instead of").
   - **Where it shows:**
     - **The album page:** an "EQ" chip per speaker under the facts ("EQ on Wohnzimmer:
       Warm"). The ⋯ menu has *EQ for this album…*, which opens a dialog: pick a speaker,
       a preset or your own curve, and add or replace.
     - **Track rows:** a small EQ mark on tracks that have their own.
     - **Now Playing and the player bar:** an EQ chip when one applies to what's playing on
       this zone. A click opens it.
     - **The zone panel:** the mark on the speaker that uses it.
   - **Tests:** player-level unit tests (which EQ applies, add and replace, switching at the
     track boundary without clicks); API tests; UI suites; a silent playback check on a
     null output. Never on real speakers.

## Verification
- Every phase: its API and UI suites, real-browser layout checks where a dialog is new, the
  full `tests/run.sh`, and the server rebuilt and restarted.
- No real network in tests: cover sources and MusicBrainz go to fake servers.
- Writing to files is tested only on temporary copies of the test music.
- Playback checks only on null or virtual outputs, silent.
