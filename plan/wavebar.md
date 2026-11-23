# Plan: the wave bar (seek bar) – fixes, separate places, wave themes

Status: **all phases done (1–6)** (2026-11-24); plan written after commit `d644696`; user decisions in
§6. Self-contained: everything needed to pick this up later is in this file.

**Goal.**
- Fix the thin line that shows behind the wave in Now Playing.
- Give Now Playing and the player bar at the bottom their own wave settings.
- Make the wave bar themeable with **wave themes**: their own theme files, with renderers,
  shapes and music-driven effects. Colours default to the current UI theme and can be
  overridden by the wave theme, by the UI theme and per appearance profile in Settings.

Words used here:
- **Place**: Now Playing (`now`) or the player bar (`bar`).
- **Source**: what the wave shows. `waveform` is the track's loudness over time, `live` is the
  oscilloscope of what is heard, `plain` is a slider.
- **Wave theme**: how it looks.

---

## 0. Ground rules (carry over to every phase)

- Original work; no copying of other players' visuals or code.
- **Commit only when the user asks.** Don't run `rm`.
- Tests are silent: null/virtual outputs only. Visual checks happen in the emulator
  (`-no-audio`), against a scratch server with `audio_analysis = true` and the test
  library `/tmp/hearth-tests/music/long` (90 s tones). Never play on the user's Sonos.
- Wave theme files are data, never code (§6): every value is validated on the server, as
  for UI themes (`src/themes.rs`). Nothing from a file ends up in CSS or JS as a string
  without a check.
- Effects respect `prefers-reduced-motion` and get lighter on touch devices (as the card
  effects do). The spectrum stream is only opened when something shown needs it.
- Update `README.md`, `themes/README.md` and the tests with every phase. Restart the user's
  server after Rust builds.

### How to build and test
- `cargo build --release`.
- `tests/run.sh` runs all suites; `tests/run.sh cardsgui themes` runs single ones.
- UI tests run the real `web/app.js` in jsdom (`tests/ui/*.mjs`, helpers in `lib.mjs`).
  jsdom has **no canvas**, so drawing code must be split into geometry (testable, plain
  numbers) and painting (checked with a recording fake 2D context and in the emulator).
- Emulator: `~/Android/Sdk/emulator/emulator -avd hearth-test -no-window -no-audio`. Use
  `adb reverse tcp:9348 tcp:9348`, open `http://localhost:9348/#/now` in Chrome, then
  `adb forward tcp:9230 localabstract:chrome_devtools_remote` and evaluate JS over CDP. Pick
  the tab by URL: old tabs with the same URL are frozen.

---

## 1. What exists today (facts from the code)

- **One setting for both places.** `seekStyle()` in `web/app.js` (localStorage
  `hearth.seekStyle`, profile key `seek_style`, values `waveform | scope | plain`) is used by
  the player bar (`drawPlayerWaveform`, `.seek-wrap` with canvas `.seek-wf`) *and* by Now
  Playing (`npFrame`, `.np-progress` with canvas `.np-wf`). The W key and the wave button in
  Now Playing (`cycleSeekStyle`) change both.
- **Track waveform.** `waveformFor(track_id)` loads the analysis (1000 loudness points plus
  1000 brightness points). `waveformBars(wf, bars)` spreads loud and quiet parts per track.
  `drawWaveform(canvas, wf, frac, col)` draws mirrored rounded bars, 3 px step (2 px bar,
  1 px gap): the played part in the accent (brighter sound leans to `accent-2`), the rest in
  muted text colour.
- **Live wave.** `SCOPE` shares one `/api/zones/{id}/spectrum` WebSocket between both
  places. Frames carry `bands` (log-spaced FFT bands), `peak_db`, `rms_db` and `wave`
  (oscilloscope samples). `drawScope` draws a smooth line, with fill and glow on the played
  side and muted on the rest, **plus a full-width centre line**
  (`ctx.fillRect(0, mid, w, 1)` in `col.line`).
- **Colours.** `seekColors(el, nowPlaying)`:
  - player bar: `--accent`, `--accent-2`, `--text-3`, line `--line`;
  - Now Playing: the cover colour `--np-accent`, highlight white, rest white at 32 %, and
    line **white** (drawn at 80 % opacity).
- **The "thin line" (confirmed in the emulator, 2026-11-22):** it's that centre line in the
  live wave in Now Playing: white at 80 % across the whole width, behind the trace. The
  waveform style draws no such line.
- **UI themes** (`src/themes.rs`, `themes/`) already have:
  - a typed `LOOK` schema, variants, folder themes with assets;
  - a suggested `layout-preset` (offered, not forced);
  - safe value checks, the in-app editor (custom themes `custom-*`), import/export;
  - profile sync (`appearance_profiles`: `theme`, `seek_style`, `grid_size`, `icon_set`,
    `layout`).
- **Now Playing** already reads the spectrum stream (`NP.spec`, bass for its own effects),
  so music-driven wave effects there need no new server data.

---

## 2. Places and sources

- Per place: **source** (`waveform | live | plain`) and **wave theme**. Profile key `wave`:
  ```json
  {"now": {"source": "live", "theme": "neon-glow"}, "bar": {"source": "waveform", "theme": "hearth"}}
  ```
  A missing part means the default: source `waveform`, theme `hearth`, or what the UI
  theme suggests once accepted.
- **Migration.** An existing `seek_style` becomes the source of both places. After that it
  is no longer written; old clients keep reading it, so one profile field stays for one
  release.
- The W key and the wave button change the **place you're looking at**: in Now Playing
  only Now Playing, elsewhere the player bar. Settings → Appearance gets a "Wave bar"
  section with both places (§5).
- Each place opens the spectrum stream only if it needs it: source `live`, or a wave theme
  with music effects while that place is visible.

---

## 3. Wave themes

### 3.1 Files
`themes/waves/<id>.toml`, or a folder `themes/waves/<id>/wave.toml` with fixed assets
(only `sprite.png` ≤ 512 KB for particle shapes, checked like theme assets). Served by
`GET /api/waves` (validated and merged with variants, like `/api/themes`). Custom wave
themes from the editor are `themes/waves/custom-*`. Import/export works as for UI themes.

```toml
name = "Neon Glow"
author = "Hearth"
format = 1

[shape]                  # how the values are drawn
renderer = "mirror-bars" # bars | mirror-bars | blocks | dots | line | area | ribbon
bar-width = 2            # px (1–12)
gap = 1                  # px (0–8)
radius = 1               # px, capped at half the bar width
height = 0.92            # share of the bar's height (0.2–1)
baseline = "center"      # center | bottom
smooth = 0.6             # line/area/ribbon smoothing (0–1)
line-width = 2           # line/ribbon (0.5–6)
center-line = "none"     # none | played | full (the line behind the wave)

[colors]                 # each a UI theme token or a colour (#rgb, #rrggbb, rgb(), rgba(), hsl())
played = "accent"        # tokens: accent, accent-2, text, text-2, text-3, line, bg, cover
played-2 = "accent-2"    # gradient end / bright-sound tint
rest = "text-3"
rest-opacity = 0.55
glow = "accent"
gradient = "brightness"  # none | horizontal | vertical | brightness

[effects]                # all optional, 0 = off
glow = 6                 # px blur around the played part
playhead = "glow"        # none | line | dot | glow
bass-pulse = 0.4         # bars swell with the bass (live data)
sparks = 0.3             # small particles thrown off loud peaks at the playhead
trail = 0.5              # live wave: earlier traces fade out behind the current one
shimmer = 0.2            # a light sweep along the played part
reflection = 0.25        # a faint mirror image below (baseline = bottom)

[variants.soft]          # like UI themes: only the differences
name = "Soft"
effects = { glow = 2, sparks = 0 }
```

- **Values.** Every key has a type and range (word list or number range), validated in
  Rust with the same pattern as `LOOK` in `themes.rs`. Unknown keys are refused, with a
  message naming the key.
- **Colours.** Only plain colours and the listed tokens are accepted, as `safe_value` does:
  no `url()`, no `var()`, no other functions.
- **Renderers and sources.**
  - `bars`, `mirror-bars`, `blocks` (LED segments) and `dots` draw magnitudes: the
    waveform's bar heights, or for the live wave the trace's envelope per slot.
  - `line`, `area` and `ribbon` draw the live trace itself, or the waveform's outline.
  - So every wave theme works with both sources.

### 3.2 Bundled wave themes
- **Hearth**: today's waveform bars and live line, without the centre line.
- **Hearth Line**: a thin outline for both sources.
- **Studio**: flat bars, no effects.
- **LED**: blocks with a peak hold.
- **Neon Glow**: mirror bars, glow, sparks, playhead glow; suggested by Neon Tokyo.
- **Ink**: area with a soft vertical gradient.
- **Vinyl Groove**: thin ribbon with a reflection.

Where a variant fits (soft, compact), it's added as a variant rather than a new file.

### 3.3 Colours: who decides
Per colour role (`played`, `played-2`, `rest`, `rest-opacity`, `glow`), the first that is
set wins:
1. **Settings, per profile.** An override for this wave theme, saved in the appearance
   profile (`wave.colors.<theme>.<role>`).
2. **The wave theme file.** A plain colour wins here. A token (`accent`, …) goes on to 3–4.
3. **The UI theme's `[wave]` table.** Colours for the roles; variants can change them. See
   §3.4.
4. **The UI theme's token.** `accent`, `accent-2`, `text-3`, … In Now Playing, `accent`
   (and the `cover` token) means the cover colour `--np-accent`, unless the wave theme
   sets `colors.cover = false`.

The defaults reproduce today's colours, so nothing changes for anyone who doesn't pick
anything.

### 3.4 UI themes and waves
A UI theme may have:
```toml
[wave]
theme = "neon-glow"      # suggested wave theme (offered once, like layout-preset)
played = "#ff3cac"
glow = "#7b2fff"
```
It is validated in `themes.rs`, and variants can override it. Neon Tokyo suggests Neon Glow
and sets its colours; its variants (Arcade, Hologram, Night Market, …) can choose their own
wave theme and colours.

### 3.5 Drawing (web)
- A new module `web/wave.js`, imported by `app.js`. It holds: the renderers, colour
  resolution, effects state, and one place object per canvas (`now`, `bar`, Settings
  previews).
- **Geometry vs painting.** Geometry (bar rectangles, line points, block cells, spark
  particles) is computed into plain arrays. A painter draws them on a 2D context. Tests
  check geometry and use a recording fake context.
- Canvases are sized to the device pixel ratio as now. Bar heights stay cached per track
  and width (`waveformBars`).
- **Frame budget.**
  - No music effects: redraw about 10× a second, as now.
  - With effects: animation frames, but only while the place is visible and the zone is
    playing.
  - Touch devices: glow blur is capped and sparks are fewer.
  - `prefers-reduced-motion`: effects are off, only the wave and the playhead remain.
- **Effect inputs.** `rms_db` and the bass bands from the spectrum frames (the same
  smoothing as Now Playing's bass), plus the play position.

---

## 4. Server
- `src/waves.rs`: load, validate and merge variants of wave themes. It shares validation
  helpers with `themes.rs`: move the common parts (colour check, ranges, variants merge,
  assets) into a small shared module.
- API:
  - `GET /api/waves`;
  - `POST /api/waves` (save own), `POST /api/waves/import`, `DELETE /api/waves/{id}`,
    `GET /api/waves/{id}/export`;
  - `GET /api/waves/{id}/{asset}`;
  - event `waves_changed`.

  Bundled wave themes can't be changed (same rules as UI themes).
- `themes.rs`: the `[wave]` table (suggested theme, role colours) for themes and variants.
- `appearance.rs`: the profile key `wave`, checked: places `now`/`bar`, sources, theme
  ids, colours via the same colour check. `seek_style` is still accepted (migration).

---

## 5. Settings and editor
- **Settings → Appearance → Wave bar.**
  - Two rows, **Now Playing** and **Player bar**. Each has a source switch (Waveform, Live,
    Plain) and a wave theme picker with live previews: small canvases drawing a demo
    waveform, animated only on hover or focus.
  - Under the picker: colour overrides for the chosen theme (played, second colour, rest,
    glow), each with "theme default" and reset.
  - A hint when the UI theme suggests a wave theme (Apply / No thanks), like the layout
    suggestion.
- **Wave theme editor**, modelled on the theme editor (`openThemeEditor`): groups Shape,
  Colours, Effects; live preview in both places; Save / Save as copy (`custom-*`);
  Remove, Import, Export.
- The W key and the wave button as in §2. The button's tooltip names the place.

---

## 5a. Phases

Each phase ends with its tests green, docs updated, a visual check in the emulator (both
places), and the user's server restarted if Rust changed. Commit only when asked.

### Phase 1: Fix the line, separate the places
- Remove the full-width centre line in Now Playing; in the player bar make it a faint line
  on the played side only. Phase 2 makes it a wave theme setting.
- Separate source per place: profile key `wave` with migration from `seek_style`, the W
  key and the button act on the current place, Settings shows both places (source only for
  now). Server: `appearance.rs` accepts and checks `wave`.
- Tests:
  - UI: the places are independent, W in Now Playing doesn't change the bar, migration
    from `seek_style`, the setting follows another device on the same profile;
  - API: bad `wave` values are refused;
  - geometry check that the live wave in Now Playing has no full-width line (recording
    fake context).
- *As built:*
  - **`web/app.js`.**
    - `waveData()` / `waveSource(place)` / `setWaveSource(place, v)` / `setWaveData` use
      localStorage `hearth.wave`.
    - Migration: without it, the old `hearth.seekStyle` (`scope` → `live`) applies to both
      places.
    - `liveShown()`: the live stream is wanted if the bar shows `live`, or Now Playing does
      while it's open.
    - `drawScope(…, centerLine)` takes `"none"` (Now Playing), `"played"` (player bar, 35 %,
      played side only) or `"full"`.
    - `cycleWaveSource(place)`: the W key uses Now Playing on `#/now`, else the bar. The
      Now Playing button changes Now Playing; its tooltip says "Wave bar here".
    - Settings → Appearance "Wave bar" has a source switch per place
      (`.seg.wave-source[data-place]`).
    - Profiles: `wave` is written; a profile with only `seek_style` is read as both places.
  - **Server.** `appearance.rs` `check_wave`: places `now`/`bar` only, `source` in
    waveform/live/plain, unknown keys inside a place dropped (for later phases). `null`
    removes it. `seek_style` is still accepted.
  - **Tests.**
    - New suite `wavegui` (17 checks). A recording canvas context and fixed canvas size in
      jsdom check: no full-width line in Now Playing, a played-side-only line in the bar.
      Also: the migration, places independent (W in and outside Now Playing, the button),
      the profile from another device, Settings.
    - `analysisgui` and `profilesgui` updated.
    - Unit test `wave_places_are_checked`.
    - Emulator check: both places with the live wave.

### Phase 2: Wave theme files and the server
- `src/waves.rs`, the shared validation module, `/api/waves` and assets. Bundled
  **Hearth** and **Hearth Line** reproduce today's looks (minus the line); the rest of
  §3.2 follows in phase 3.
- Tests: unit tests (parse, ranges, colours, unknown keys, variants, assets, refusal of
  `url()`/`var()`); API (list, save own, import/export, bundled refused).
- *As built:*
  - **`src/themefile.rs`** (new, shared with `themes.rs`):
    - `Kind` (Word/Num/Bool/**Color**(tokens)) and `Schema`;
    - `sections(table, schema, what, strict)`: strict refuses unknown keys by name;
      UI themes stay lenient;
    - `safe_value` (UI theme colours) and `safe_color` (wave colours: hex, or
      rgb/rgba/hsl/hsla with plain numbers);
    - `to_toml`, `valid_id`, `valid_variant_id`, `magic_ok`, `check_asset_file`,
      `new_custom_id`, `clean_name`.

    `themes.rs` now uses these; behaviour is unchanged and its tests pass.
  - **`src/waves.rs`.** Schema `shape`/`colors`/`effects` as in §3.1, plus
    `shape.live-renderer` (the live wave's renderer, e.g. bars for the waveform and a line
    for live) and `effects.particle` (dot/star/sprite).
    - Top-level keys and variant keys are checked too.
    - `format` must be 1 if given.
    - Folders `waves/<id>/wave.toml` with `sprite.png` (PNG, ≤ 512 KB); `particle = "sprite"`
      needs it.
    - `list` (Hearth first), `asset`, `save`/`delete`/`export`/`import` (`custom-…` only;
      bundled → 403), `SaveRequest {id?, name, look}`.
  - **API.** `GET|POST /api/waves`, `POST /api/waves/import`, `DELETE /api/waves/{id}`,
    `GET /api/waves/{id}/export`, `GET /api/waves/{id}/{asset}`; event `waves_changed`.
  - **Bundled.** `themes/waves/hearth.toml` (today's look: mirror bars 2/1 px with radius 1
    and brightness tint, live line 1.8 px with glow 6, no centre line) and
    `hearth-line.toml` (outline for both, playhead dot).
  - **Docs.** Format reference in `themes/README.md`.
  - **Tests.** Suite `waves` (23 checks, on a copy of the themes folder). Unit tests: wave
    parsing, refusals naming their key, bundled files, editing roundtrip, shared colour and
    strict-section checks.

### Phase 3: Renderers and colours in the web app
- `web/wave.js` with geometry and painter. Renderers: bars, mirror-bars, blocks, dots,
  line, area, ribbon, all working with both sources. Colour resolution steps 2–4 of §3.3
  (no profile overrides yet). The wave theme picker per place in Settings. The bundled
  themes from §3.2.
- Tests: geometry per renderer and source, colour resolution (tokens, Now Playing cover
  colour, plain colours), the picker saving to the profile, previews present.
- *As built:*
  - **`web/wave.js`** (ES module, imported by `app.js`; runs in Node too):
    - `DEFAULT_LOOK` and `fullLook`;
    - `parseColor` (hex 3/4/6/8, rgb/rgba/hsl/hsla), `resolveColors(look, tokens,
      {nowPlaying, override})`;
    - `waveformBars` (moved from app.js), `traceEnvelope`, `demoBars`;
    - geometry: `magnitudeGeometry` (bars, mirror-bars, blocks, dots), `pathGeometry`
      (live trace; waveform envelope with mirror, or bottom baseline), `slotCount`;
    - `paintWave(ctx, size, data, frac, look, col)`. Magnitude renderers colour each item
      (brightness, horizontal or vertical gradient). Path renderers draw the played and rest
      sides in clipped passes, with a soft fill under Hearth's live line, an area fill, and a
      ribbon (trace plus its mirror). Also: the centre line (none/played/full), glow
      (shadowBlur on the played part), playhead (line/dot/glow).
    - `fitCanvas`.
  - **`app.js`.**
    - `waveTokens(el, nowPlaying)`: page tokens. In Now Playing, text tokens are white
      (`text-3` = white at 60 %), `accent-2` is white, and `cover` is `--np-accent`, so the
      old Now Playing look stays the default.
    - `loadWaves`/`waveChoices` (variants as `<wave>:<variant>`), `waveLook(place)`,
      `paintWaveOn(place, canvas, data, frac)`.
    - The old `drawWaveform`/`drawScope`/`seekColors` are removed.
    - Place data gains `theme`; profiles carry it (`waveForProfile`).
    - Settings → Wave bar: per place, the source switch plus a grid of wave themes with
      previews (demo waveform, or a demo trace when that place shows the live wave). Hidden
      for "plain".
    - `waves_changed` reloads the list and redraws.
  - **Server.** `check_wave` accepts `theme` per place (same id rule as UI theme refs).
  - **Bundled.** Added Studio, LED (+ Amber variant), Neon Glow (+ Soft; values for
    sparks/bass-pulse are kept for phase 4), Ink, Vinyl Groove (`reflection` kept for
    phase 4).
  - **Tests.**
    - New suite `wavejs` (26 checks, Node only): colours, resolution order, geometry of
      every renderer, and painting every renderer × source into a recording context
      (centre line, glow, played/rest split, playhead).
    - `wavegui` is now 26 checks on a copy of the themes folder: picker per place,
      previews, choosing LED makes Now Playing draw blocks, the profile from another
      device, and a wave theme imported elsewhere appearing.
    - Emulator check of the picker and of Neon Glow in Now Playing.
  - **Note.** A paused live wave settles into a flat trace, which looks like a line; that's
    the wave itself (silence). Phase 4 could fade it out when nothing plays.

### Phase 4: Music effects
- Glow, playhead, bass pulse, sparks, trail, shimmer, reflection, with inputs from the
  spectrum stream.
- The stream opens only when a visible place needs it. Reduced motion turns effects off;
  touch devices get lighter effects.
- Tests: effect geometry from synthetic frames (bass → swell, peak → sparks, trail decay),
  the reduced-motion switch, the stream not opened when not needed (fake WebSocket count).
  Visual check in the emulator, plus a frame-time check with many effects on: software
  rendering, as for the card effects.
- *As built:*
  - **`wave.js`.**
    - `musicLevels(bands, rms_db)` gives bass (lowest tenth of the bands) and level.
    - `createFx`/`stepFx(state, look, input, {reduced, light})`:
      - bass smoothing (fast attack, slower release);
      - sparks: emitted at the playhead when the level jumps 0.1 above its recent average,
        count ∝ `sparks` (touch: about 40 %); gravity, about 1 s life, capped at 120 (touch
        40);
      - trails: the last `trail × 8` live traces (touch × 3);
      - the shimmer phase;
      - `activity`, which goes to 0 when no audio arrives.
    - `needsMusic`/`animates`.
    - `paintWave(…, st)` draws:
      - bass pulse (heights × up to 1 + 0.6·pulse);
      - trails (fainter strokes behind the live trace);
      - shimmer (`source-atop` sweep over the played part only);
      - reflection (bottom baseline: the wave uses 72 % of the height, mirrored copy below
        via `drawImage`, faded with `destination-out`);
      - sparks (dot/star/sprite);
      - the live wave fading to 25 % when paused (no stray flat line).
    - "Reduce motion": no pulse, shimmer, sparks or trails. Touch devices: glow capped at
      3 px (blur is costly in software rendering).
  - **`app.js`.**
    - `WFX` per place, `motionOpts()` (matchMedia), `stepWaveFx(place)`. The bar's input
      comes from the shared spectrum socket (now keeping `bands`/`rms_db`); Now Playing's
      from its own spectrum connection (no extra socket).
    - The stream opens for the live wave *or* a bar wave theme with music effects
      (`barMusic`), only while a zone plays.
    - The bar's animation loop also runs for animated waveform themes (`barAnimated`), and
      Now Playing redraws every frame when its theme animates.
    - Sprites are loaded from `/api/waves/<id>/sprite.png`.
  - **Bundled.** Neon Glow gained `shimmer = 0.25`; Vinyl Groove's reflection is now drawn.
  - **Tests.**
    - `wavejs` is now 42 checks: levels; bass; sparks emitted at the playhead, falling and
      dying; fewer on touch; none with reduce motion; trails; pulse makes taller bars;
      shimmer `source-atop` (not with reduced motion); sparks drawn; reflection with
      `drawImage`; paused fade; touch glow cap.
    - `wavegui` is now 31 checks: no spectrum socket for waveform + Hearth, one for a bar
      theme with music effects, closed again when switched back; Neon Glow's shimmer in
      Now Playing, and none with reduce motion (matchMedia stub).
  - **Emulator** (software rendering, median frame time on Now Playing): no wave 67 ms,
    Hearth (live line with glow) 150 ms, Neon Glow in both places 117–150 ms. The effects add
    nothing measurable; the cost is canvas blur and the emulator's software rendering.

### Phase 5: Colour overrides and UI themes
- The `[wave]` table in UI themes (suggested theme, colours; variants). The suggestion is
  offered in Settings. Per-profile colour overrides in Settings.
- Neon Tokyo: suggests Neon Glow with its colours; its variants pick fitting wave
  themes/colours.
- Tests: resolution order 1–4 of §3.3 end to end; suggestion offered, not forced; Apply /
  No thanks; overrides follow the profile to another device.
- *As built:*
  - **`themes.rs`.**
    - `[wave]` for themes and variants: `theme` (`valid_wave_ref`: `<wave>[:<variant>]`) and
      the roles played/played-2/rest/glow (colour or token, `Kind::Color`) plus
      rest-opacity (0–1).
    - Variants extend the base's table. `Theme.wave`/`Variant.wave` are in `/api/themes`.
    - The theme editor's `SaveRequest.wave` keeps it when a theme is copied (the client
      passes `src.wave`).
  - **`appearance.rs`.** `wave.colors` is checked: wave theme id → roles (colour or token;
    rest-opacity 0–1), at most 100 themes.
  - **`wave.js`.** `resolveColors(…, {override, uiWave})` resolves per role: profile
    override, then a plain colour in the wave theme, then the UI theme's `[wave]` (only
    where the wave theme names a token), then the token. `fullLook` records `colorsSet`, so
    the wave theme's own `rest-opacity` wins over the UI theme's.
  - **`app.js`.**
    - The UI theme's `[wave]` is stored with the active theme (`UI_WAVE`; a live preview in
      the theme editor counts too). `waveThemeId`/`waveOverrides`; profiles carry
      `wave.colors`.
    - Settings → Wave bar:
      - a suggestion banner ("Neon Tokyo suggests the Neon Glow wave bar", Apply sets both
        places, No thanks is remembered per theme and look);
      - under each place's picker, colour controls for its wave theme (Played, Second, Rest,
        Glow as colour pickers showing the colour in use, rest opacity, a reset per colour,
        "Reset all").
    - Previews use the same colours as the bars.
  - **Neon Tokyo.** `[wave]` suggests Neon Glow with its pink/cyan. Variants:
    - Compact → Studio;
    - Soft → Neon Glow · Soft; Glass → Neon Glow · Soft with a cyan glow;
    - Arcade → LED in cyan/pink;
    - Hologram → Hearth Line in cyan; Thin Lines → Hearth Line;
    - Vinyl Bar → Vinyl Groove in orange;
    - Night Market → Neon Glow in amber.
  - **Tests.**
    - `wavejs` is now 47 checks (the resolution order with `uiWave` and overrides).
    - `wavegui` is now 45 checks: the suggestion is offered and not applied; Apply; No thanks
      remembered; Night Market's amber reaching Studio's preview; a colour picked in
      Settings is saved per wave theme, used and resettable; a colour set on another device
      applies.
    - Unit tests for `[wave]` parsing and `wave.colors` checks.
    - Emulator check of the banner and colour controls.

### Phase 6: Wave theme editor and finish
- Editor (save/copy/remove/import/export, live preview in both places), the
  `waves_changed` event, README / `themes/README.md` (format reference for wave themes),
  examples.
- Tests: editor suite like `themeeditorgui`; import/export roundtrip; a list that updates
  when a wave theme is added elsewhere.
- *As built:*
  - **Settings → Wave bar.** Each place (not "plain") has a toolbar: **Customise** (or
    **Edit wave theme** for an own one), **Import .toml** (adds a `custom-…` wave theme and
    uses it for that place), **Export** (the place's wave theme file).
  - **Wave theme editor** (`openWaveEditor`/`drawWaveEditor`/`closeWaveEditor`; panel
    `.theme-editor.wave-editor`, a bottom sheet on phones):
    - name;
    - two previews (waveform and live demo);
    - groups Shape, Colours, Effects (`WAVE_SCHEMA`, matching the server's schema). Colours
      are Default (follow the UI theme), a token, or "Own colour" with a picker. Ranges have
      a reset; "sprite" particles are only offered when the wave theme has `sprite.png`.
    - While open, `waveLook()` returns the draft, so Now Playing and the player bar preview
      it live. The editor keeps open groups, scroll and focus on redraws.
    - Save / Save as copy (`POST /api/waves`; the copy is used by the place it was opened
      from), Cancel (back to the saved look), Remove (places using it fall back to Hearth).
  - **Profile help text** mentions the wave bar (sources, wave themes, colours).
  - **Tests.** Suite `waveeditorgui` (21 checks, on a copy of the themes folder): the
    editor for a bundled theme; previews; the playing player bar drawing the draft; Cancel;
    Save as copy with own colour/token/effects; the place uses it and the profile has it;
    Save overwrites; Export link and file; Import used by the place; Remove falls back to
    Hearth. Wave themes added elsewhere updating the list are covered in `wavegui`.
  - **Emulator check** of the editor on a phone screen.

---

## 6. User decisions (2026-11-22)

1. **Style and look per place.** Now Playing and the player bar each have their own source
   (waveform / live / plain) and wave theme. The W key and the wave button change the place
   you're looking at.
2. **Looks plus music effects.** Renderers, shapes, colours, gradients, glow, and effects
   driven by the music (bass pulse, sparks, playhead glow, trails, …). Reduced motion is
   respected, and effects are lighter on phones.
3. **Declarative TOML.** A fixed, server-validated set of renderers, effects and values; no
   code in theme files.
4. **Colour overrides in all three places.** The wave theme file, the UI theme (`[wave]`,
   which can also suggest a wave theme), and Settings per appearance profile. Defaults come
   from the current UI theme.

---

## 7. Later / out of scope
- Wave themes reacting to individual frequency bands (spectrum bars in the seek bar). The
  data is there; the seek bar is too small to read it well.
- Wave themes for the Android app's notification (not a web canvas).
- Animated wallpapers driven by the music (that belongs to UI themes, not the wave bar).
