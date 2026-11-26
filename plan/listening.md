# Plan: listening history, reports and visualizations

Status: **phases 1–4 done** (2026-11-26); phase 5 is covered by multi-user phase 4; phase 6 (streaming on Sonos) open. Builds on the recognition plan's history of live inputs.

## Context
You want a history of everything listened to in Hearth, with reports and visualizations by
artist, genre, time of day, device and more.

**Your decisions (2026-11-26):**
- **Sources:** library playback, live inputs (what was recognised), internet radio, and
  streaming on Sonos speakers.
- **What counts as a play:** the Last.fm rule. A track counts when it has played at least 30 s
  and either half its length or 4 minutes. Shorter plays are kept as "skipped", for a skip
  report.
- **Reports:**
  - top lists;
  - time patterns;
  - places and devices;
  - a year in review.
- **People:** plays can optionally be told apart by person. Nothing is shared outside Hearth
  (no Last.fm or ListenBrainz, no import).
- **Physical media on inputs (added 2026-11-26):** when an input plays, you can say what is
  playing on it: vinyl, reel-to-reel, cassette, CD, MiniDisc, DAT, 8-track, shellac (78s), a
  radio tuner, or your own names.

**Already in place:**
- **Live inputs:** the `heard` table (recognition phase 3) records what plays on them, with
  covers, MusicBrainz ids and retention. "Recently heard" lives in the Inputs view.
- **Zones** announce every change (`ZoneChanged`, `Position`). A queue item knows its track,
  album, length and source; the stream knows codec, rate and bits; outputs have names and kinds.
- **Radio** streams send song titles (`live_title`).
- **Sonos streaming** is only known by its label ("TIDAL via Sonos"); the track isn't read yet.
- **Tags and genres** are kept per album and track (with categories), so reports by genre or by
  any tag category can use them.
- **No charts so far.** The web app draws its waveforms and meters itself (canvas/SVG), with no
  chart library.

## How it fits together
- **One table, `plays`, for everything heard.** Each row has:
  - started and ended, and the time actually played (seeks and pauses don't count);
  - the kind (library, radio, input, stream) and what it was: track id and file for library
    tracks; title, artist, album and MusicBrainz id for all kinds;
  - the zone (id and name) and its speakers (ids, names, kinds);
  - the quality (codec, rate, bits, lossless);
  - `counted` (the Last.fm rule) and `skipped`;
  - the person, if any.
- **The live-input history moves into it** (a migration). "Recently heard" then reads
  `plays` filtered to inputs, so there is one history and one retention setting.
- **A play tracker on the server** follows the zones' events. It doesn't touch the player.
  - It notes when an item starts, adds up the milliseconds actually heard while the zone
    plays, and closes the play when the item changes or playback stops.
  - Grouped speakers make one play with all their speakers. Each zone counts on its own.
- **Genres and tags** are joined when a report runs (tracks and albums by their keys), so
  re-tagging later changes old reports too. Plays of files no longer in the library keep the
  artist and album stored with them.
- **Reports are worked out in SQL** over `plays`, with indexes on time, kind, zone and
  person. Each report has the same filters: a period, zone, speaker, source, person, and
  counted plays only or all.
- **Charts are drawn in SVG by the web app**, in the theme's colours, light and dark.
  - Each chart has an accessible table behind it ("Show as table"). Hovering shows details,
    and clicking leads to the artist, album or day.
  - No chart library is needed.
- **Physical media on inputs:**
  - **The media:**
    - A list of media, each with a name and an icon: vinyl, reel-to-reel, cassette, CD,
      MiniDisc, DAT, 8-track, shellac, tuner.
    - You can add your own, e.g. "Lathe cut" or "Acetate".
  - **Per input:**
    - Each input gets a default medium in Settings (a turntable on line 1 → vinyl). An input
      can also list several media, for one line in shared by a tape deck and a reel-to-reel
      behind a switch box.
    - When you play an input you pick the medium, or the default is used. You can change it
      while it plays, from the player bar and from Now Playing.
  - **Where it shows:**
    - Now Playing and the player bar show it with its icon: "LIVE · Vinyl".
    - Every play records it (`medium` in `plays`), so the reports can filter by medium and
      have a **by medium** view ("vinyl vs. digital", hours on tape this year).
  - **With AcoustID:** knowing the medium helps.
    - Vinyl and tape prefer releases on that format when following a record.
    - The longer silence while a side is turned or a tape is flipped ends the side rather
      than guessing the next track; the other side starts with a new lookup.
    - CD keeps the normal rules.
- **Privacy:**
  - A "pause history" switch.
  - Delete one play, a day or everything; the existing retention setting covers all of it.
  - It all stays on the server.

## Phases (each committed when you say so)

1. **Recording plays.**
   - The `plays` table, the play tracker (library, radio, inputs), the `heard` migration, and
     the Last.fm rule with skips.
   - **Radio:** one play per song title when the stream sends titles; otherwise one per
     listening session, as "Station name".
   - **API:** `GET /api/plays` (newest first, paging, filters), `DELETE` (one play, a day, a
     range), pause and resume.
   - **Web:** a new **History** view with "Recently played": all sources, filters, delete.
     The Inputs view's "Recently heard" now reads from it.
   - **Tests:**
     - silent playback on null outputs: a play counted, a skip, a seek, a pause, grouped
       speakers, two zones at once;
     - radio titles from the fake radio;
     - live inputs through the existing fakes;
     - the migration of an old `heard` table.

1b. **Physical media on inputs.**
   - **Settings → Inputs:** the list of media (built-in and your own, with icons), and per
     input its default medium and which media it may have.
   - **Choosing it:** when you play an input (Inputs view, zone panel), a choice of the
     input's media; changeable while playing, from the player bar and Now Playing.
   - **Recording it:** `medium` in the zone snapshot and in each play. The history shows it
     ("Vinyl" chip), and you can filter by it.
   - **AcoustID (recognition phase 4):**
     - a vinyl or tape medium prefers releases on that format;
     - a side ends at the long pause instead of the next track being expected (a new lookup
       follows on the other side);
     - CD keeps the normal rules.
   - **Tests:** API (media list, defaults per input, choosing at play time, recorded in
     plays), the AcoustID side rule with the fake record (a long pause → no expected track),
     and a UI suite (choosing, the chip in the bar and Now Playing, changing it while
     playing).

2. **Reports (server).**
   - `GET /api/reports/{kind}`, where kind is one of:
     - `top` (artists, albums, tracks, genres, any tag category);
     - `time` (hour × weekday, per day, week or month);
     - `places` (zones, speakers, sources, physical media, quality);
     - `summary` (totals, counts, listening time, skips, sessions, streaks).
   - Each takes a period (preset or custom), the filters, and plays or time as the measure.
   - A test fixture loads a year of generated plays into a test server, so reports are
     checked against known numbers.
   - **Tests:** unit tests for the aggregations; an API suite against the fixture with exact
     expected values.

3. **Reports and visualizations (web).** The History view gets these tabs:
   - **Overview:** totals and a listening-over-time chart.
   - **Top:** artists, albums, tracks and genres as ranked bars with covers and pictures;
     clicking leads to the page.
   - **Time:** an hour × weekday heatmap, a calendar heatmap of the year, and plays per day,
     week or month.
   - **Places:** zones, speakers, sources, physical media (vinyl vs. digital) and quality, as
     bars or a ring.
   - **On every tab:** a period picker (week, month, year, all time, custom) and filters
     (zone, source, person). Every chart can also be shown as a table.
   - **Tests:** a jsdom suite (charts from fixture data: bars, heatmap cells, tables,
     filters, navigation); real-browser layout checks on desktop and phone, in light and dark.

4. **Year in review.**
   - A page per year:
     - totals;
     - top artists, albums, tracks and genres;
     - "new to you" (artists first heard that year);
     - the most-played month and day;
     - the longest session;
     - the hour you listen most;
     - favourite zone.
   - Laid out to scroll like a story; it uses the report API.
   - **Tests:** UI suite and layout checks with the fixture year.

5. **Per person (optional).**
   - **Listeners** (names) are set up in Settings. A device (browser or app profile), a zone or
     a bridge can belong to a listener.
   - A play is attributed to whoever started it (the client that started the playback),
     otherwise to the zone's listener, otherwise to nobody.
   - Reports and the year in review can be filtered by person. Everything works without it.
   - **Tests:** attribution rules (API) and the person filter (UI).

6. **Streaming on Sonos.**
   - While a Sonos group plays TIDAL or Spotify itself, Hearth reads the track from the
     coordinator (`GetPositionInfo` track metadata, DIDL-Lite: title, artist, album, cover,
     length) on each change. It records plays of kind `stream` from that and shows the track in
     Now Playing (today only the label shows).
   - **Tests:** the fake Sonos gets track metadata for streaming; plays recorded and counted.
     The real speakers are never touched.

## Verification
- Every phase: its suites, the full `tests/run.sh`, and the server rebuilt and restarted.
- **Silent playback only** (null outputs); fakes for radio, Sonos and inputs; the report numbers
  come from a generated fixture, never from your real history.
- **Your real history starts with phase 1:** nothing before it can be counted, except the
  live-input history, which moves over.
