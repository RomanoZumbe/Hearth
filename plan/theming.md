# Plan: theming: looks, album display, icons and layout

Status: **all six phases done** (foundations, album display, profiles, icons, layout, editor) (written 2026-11-21, after commit
`8df9f84`; see "As built" at the end). Self-contained:
everything needed to pick this up later is in this file. **User decisions are in §6; where they
differ from §3/§4, §6 wins.**

**Goal.** Today a Hearth theme only sets colours. The user wants to shape the whole look and
feel:
- how albums are shown (e.g. a glass-like effect);
- surfaces and shapes;
- which icons are used;
- which options are shown where (sidebar, player bar, cards, menus).

All of it should be shareable as theme files, editable in the app, and safe (a theme must never
be able to inject code).

---

## 0. Ground rules (carry over to every phase)

- Hearth is an original Roon-*inspired* server. Its themes and icons are original or properly
  licensed, never copied from Roon or other commercial apps.
- **Commit only when the user asks.** Don't run `rm`.
- Tests stay silent (virtual outputs, fakes). Never touch the user's Sonos speakers.
- adb only against the emulator `hearth-test`, never a personal phone.
- Update `README.md` (roadmap), `themes/README.md` (format) and `hearth.example.toml` when
  adding features or options.
- Restart the user's server after Rust changes: stop the running
  `./target/release/hearth --config hearth.toml`, then start it again from `projects/hearth`.
  Web-only changes need no restart; a reload with Ctrl+Shift+R is enough.

### How to build and test
- Build: `cargo build --release`. All tests: `tests/run.sh` (70 unit tests + 38 suites).
  Single suites: `tests/run.sh themes zones`.
- UI tests run the real `web/app.js` in jsdom (`tests/ui/*.mjs`, helpers in
  `tests/ui/lib.mjs`). jsdom computes no layout and has no canvas, so tests can check classes,
  data attributes, CSS variables and DOM structure, but not pixels.
- Visual checks: emulator `~/Android/Sdk/emulator/emulator -avd hearth-test -no-window
  -no-audio`; the Hearth app's WebView loads `http://10.0.2.2:9348/`; a scratch server on
  port 9348 with `null_outputs = 1` and real music, e.g. a few album folders from
  `/mnt/share/music`, own database. Screenshots via `adb exec-out screencap -p`.
  - Drive the WebView over DevTools: `adb forward tcp:9229
    localabstract:webview_devtools_remote_<pid>` plus a small CDP `Runtime.evaluate` helper.
  - The emulator also has Chrome (`com.android.chrome`, socket
    `localabstract:chrome_devtools_remote`). Use it for secure-context pages via
    `adb reverse` + `http://localhost:…`.
  - No desktop browser is installed on the host.

---

## 1. How theming works today (facts from the code)

- **Theme files**: `themes/*.toml` (26 bundled, format in `themes/README.md`): `name`,
  `author`, `variant` ("dark"/"light"), `[colors]` with tokens `bg, bg-raised, bg-sunk,
  bg-hover, line, text, text-2, text-3, accent, accent-2, accent-ink, accent-soft, danger, ok,
  shadow, sp-lossless, sp-enhanced, sp-high, sp-low`. Required: `bg, bg-raised, text,
  accent`.
- **Server** `src/themes.rs`: `parse()` keeps only known tokens; `safe_value()` allows only
  `[A-Za-z0-9 #(),.%-/]`, ≤ 120 characters, so no `url()` or `;`. `list(dir)` reads the folder
  on every request. API `GET /api/themes`.
- **Client** `web/app.js` (around line 3680):
  - `DERIVED` fills missing tokens with `color-mix()`; `themeVars()` and `applyTheme()` set
    them as inline CSS variables on `<html>`, plus `data-theme` = variant.
  - The choice is stored per browser (`localStorage["hearth.theme"]` holds the id, variant
    and the resolved variables). An inline script in `index.html` applies it before first
    paint.
  - Picker: Settings → Appearance (`loadThemes`, `themeCard`). Also there: the seek bar style
    (`hearth.seekStyle`: waveform / live wave / plain).
- **CSS** `web/app.css` (~900 lines): `:root` variables, including the non-colour ones
  `--radius: 10px`, `--radius-sm: 6px`, `--sidebar: 220px`, `--player: 84px`, and `--font`
  (system font stack). Built-in default palette plus a light variant via
  `prefers-color-scheme`.
- **Album display**:
  - `albumCard(a)` (app.js ~1227) builds `.card > .art (+ .play-fab) + .t (title) + .s
    (artist · year)`; `streamingAlbumCard` is the same plus a source badge and an add button.
  - Grids are `.grid` (`repeat(auto-fill, minmax(160px, 1fr))`), used on Albums, Artist,
    Search, Tags, Favourites and Home.
  - `.card .art` has a shadow and lifts 2 px on hover.
  - Covers without art show `.initials` on a generated gradient.
- **Now Playing view** (`renderNow`, `.np-view`):
  - blurred artist image or cover as background;
  - `--np-accent` computed from the cover's average colour (app.js ~2562);
  - glow behind the cover pulsing with the bass (`--np-beat`);
  - live spectrum canvas.
  This is the existing "glass/ambient" precedent.
- **Icons**:
  - one SVG sprite inline in `index.html`: 59 `<symbol>`s, `i-*` (UI icons, mostly
    stroke-based 24×24 line drawings with their own `stroke-width` attributes) and `z-*`
    (zone icons);
  - `icon(name)` → `<svg><use href="#i-name">`;
  - the sidebar nav is static HTML in `index.html` (Albums, Artists, Search, Radio,
    Playlists, Tags, Queue, Zones, EQ, Settings).
- **Per-browser settings already in localStorage**: `hearth.theme`, `hearth.seekStyle`,
  `hearth.nav` (sidebar collapsed), `hearth.albumSort`, `hearth.searchFilters`,
  `hearth.tag*`, `hearth.zone`, `hearth.endpoint.*`.
- The **Android app** shows the same web UI in a WebView (`window.HearthApp` present).
  Everything here applies there too.

---

## 2. Concepts

Two separate things, kept separate on purpose:

1. **Theme = how it looks.** Colours, shapes, surfaces and effects, album card style, icon
   set, fonts, background. A theme is a file (or a folder with assets) that can be shared.
   Picking a theme changes nothing about *what* is shown.
2. **Layout = what is shown where.** Sidebar items and their order, player bar controls,
   card info lines, track list columns, row actions vs. "…" menu, Now Playing elements, start
   page. A layout is a personal preference. A theme may *suggest* a layout preset (e.g. a
   "Cover wall" theme suggests cards without text), but applying it is the user's choice.

Both resolve to the same mechanism in the client:
- **CSS variables** for continuous values (`--radius`, `--blur`, `--glass-alpha`,
  `--grid-min`, …);
- **data attributes on `<html>`** for discrete styles (`data-card="glass"`,
  `data-density="compact"`, `data-hover="tilt"`, `data-icons="bold"`, `data-wallpaper="ambient"`);
- **a small registry** (`layout.slot("player.right")`) consulted by the render code.
CSS does the looks; JavaScript only decides which elements exist.

---

## 3. Design

### 3.1 Theme format v2 (backward compatible)
Existing files keep working unchanged. New optional sections, all validated server-side
against typed schemas: enums from fixed lists, numbers with ranges, colours via `safe_value`.
Unknown keys are ignored.

```toml
name = "Frosted"
variant = "dark"
version = 2

[colors]            # as today
accent = "#8ab4ff"
# …

[shape]
radius = 14         # px, 0–28   (cards, panels)  → --radius
radius-small = 8    # px, 0–16   (buttons, inputs) → --radius-sm
density = "comfortable"   # compact | comfortable | spacious → spacing scale
font = "rounded"    # system | rounded | serif | mono | condensed (system font stacks only)
font-scale = 1.0    # 0.85–1.25

[surface]           # panels: sidebar, player bar, popovers, cards
style = "glass"     # solid | glass | outline | soft (neumorphic-ish shadows)
blur = 18           # px, 0–40, for glass
opacity = 0.55      # 0.2–1, panel opacity over the background
border = "subtle"   # none | subtle | strong
shadow = "soft"     # none | soft | deep | glow (glow uses the accent)
noise = 0.04        # 0–0.15, film-grain overlay on glass (CSS-generated, no image)

[background]        # what's behind the panels: glass needs something to blur
style = "ambient"   # plain | gradient | ambient | image
#   gradient: from accent / accent-2 / bg (angle below)
#   ambient:  the playing album's cover, heavily blurred, slowly cross-fading on track change
#   image:    a file from the theme folder (see 3.5)
angle = 135
image = "wallpaper.webp"
dim = 0.35          # 0–0.9, darkens the background for readable text

[cards]             # album (and playlist/artist) cards
style = "glass"     # plain | glass | floating | minimal | vinyl | polaroid | list
title = "below"     # below | overlay | hover | hidden
hover = "lift"      # none | lift | zoom | tilt | glow
size = "medium"     # small | medium | large → --grid-min 130/160/210 px
cover-radius = 10   # px, 0–50 (50 = round covers)
reflection = false  # mirror reflection under the cover (floating style)

[icons]
set = "hearth"      # hearth | hearth-bold | hearth-thin | rounded | <folder icons.svg>
```

### 3.2 Album display styles (the core wish)
Each style is pure CSS on the existing card markup. Where a style needs an element, add it
always and hide it by default (e.g. a `.card-bg` layer, a `.vinyl` disc), so render code
stays the same.
- **plain**: today's look.
- **glass**: the card is a frosted panel holding cover and text.
  - **Performance**: `backdrop-filter` on hundreds of grid cards makes scrolling stutter,
    especially in the Android WebView. So glass *cards* don't use `backdrop-filter`. Each
    card gets its own background: its cover image, scaled up and blurred with `filter: blur()`
    on a pseudo-layer, with translucency, a highlight border and a soft inner glow. That looks
    the same but is cheap; covers are cached and drawn once.
  - Real `backdrop-filter` only for a few large surfaces: sidebar, player bar, popovers,
    modal.
- **floating**: no frame; a deep shadow and an optional reflection; hover lifts or tilts in
  3D (`perspective`, mouse position via one shared listener).
- **minimal / cover wall**: covers only, no gaps or tiny ones; title and artist appear on
  hover as an overlay gradient. Good with `size = "small"`.
- **vinyl**: on hover a record slides out of the sleeve. A CSS radial-gradient disc with a
  label in the album's colour; no images needed.
- **polaroid**: white (or `bg-raised`) frame, slight random rotation per card (from the
  album id, stable), title handwritten-style (with `font = "rounded"`).
- **list**: rows with a small cover, title, artist, year, quality badge. Dense browsing; it
  replaces the grid when chosen.
- The same `[cards]` options apply to artist cards (round by default) and playlist cards.
  The album page header gets matching variants: classic (cover left), **hero** (wide
  blurred-cover banner with the cover overlapping), centred.
- Per-browser size slider (S/M/L) in the Albums view header, independent of the theme:
  layout.
- Accessibility:
  - honour `prefers-reduced-motion` (no tilt or slide);
  - honour `prefers-reduced-transparency` (glass → solid);
  - honour `prefers-contrast: more`;
  - keep text contrast: glass text sits on a `dim` layer; the editor (3.6) warns below WCAG
    AA 4.5:1.

### 3.3 Surfaces, background, fonts
- **Surfaces** (`[surface]`): one set of CSS rules keyed by `data-surface`, applied to
  `.sidebar`, `.player`, `.popover`, `.modal`, `.card`, `.settings-group`, `.device-row`.
  Solid is today's look.
- **Background** (`[background]`):
  - a fixed full-window layer `#backdrop` behind the app;
  - **ambient** reuses the Now Playing cover-colour code: the cover as a CSS background,
    `filter: blur(60px) saturate(1.4)`, two layers that cross-fade on track change, updated
    from `renderPlayer` when `now_playing` changes;
  - Now Playing's own background stays as is.
- **Fonts**: named system font stacks only (no downloads, no third-party requests):
  - `system`: today's;
  - `rounded`: `ui-rounded, "SF Pro Rounded", "Nunito", …, system-ui`;
  - `serif`: `ui-serif, Georgia, …`;
  - `mono`: `ui-monospace, …`;
  - `condensed`: `"Roboto Condensed", "Arial Narrow", …`.
  - Optional later: a `.woff2` in the theme folder (see 3.5).

### 3.4 Icons
- **Mechanism**:
  - move the inline sprite from `index.html` to `web/icons/hearth.svg`. Keep a copy inline
    for first paint, or load it synchronously before `app.js` renders.
  - An icon set is another sprite with the same symbol ids. Missing ids fall back to the
    default set, so partial sets work.
  - Switching sets replaces the hidden sprite container's content. `<use href="#i-…">`
    references update by themselves, so no re-render is needed.
- **Bundled sets**:
  - `hearth`: today's line icons;
  - `hearth-bold` and `hearth-thin`: generated at load time from `hearth` by rewriting
    `stroke-width` (2.4 / 1.3). Presentation attributes inside `<symbol>` can't be overridden
    from outside CSS, so the client clones the symbols with new attributes; no extra
    artwork;
  - `rounded`: a filled/duotone set drawn for Hearth, about 45 UI icons. Real artwork work;
    could also come from a permissively licensed set (see §6, question 4).
- **Custom sets in theme folders**: `themes/<id>/icons.svg`, served through
  `/api/themes/<id>/icons.svg` after **server-side sanitising**:
  - allowed elements only: `svg, symbol, g, path, circle, ellipse, rect, line, polyline,
    polygon, defs, linearGradient, radialGradient, stop`;
  - allowed attributes only: geometry, `fill`, `stroke*`, `opacity`, `transform`, `id`,
    `viewBox`, `offset`, `stop-color`, `gradientUnits`;
  - no `style`, no `href` or `xlink:href`, no event attributes, no `<script>`, no
    `<foreignObject>`, no external references; at most 256 KB.
  - Parse with `roxmltree` (already a dependency) and re-serialise only the allowed parts.
- Zone icons (`z-*`) are part of a set too; a set may restyle or extend them.

### 3.5 Theme folders and assets
- A theme can be a single `name.toml` (as now) or a folder `themes/<id>/theme.toml` with
  assets: `wallpaper.(webp|jpg|png|avif)`, `icons.svg`, later `font.woff2`.
- `GET /api/themes/<id>/<asset>` serves only those fixed names, with the right content type,
  a size limit (8 MB images, 256 KB icons, 1 MB font), sanitised SVG, `ETag` and
  `Cache-Control`.
- A theme references its assets by name only (`image = "wallpaper.webp"`). The client builds
  the URL; the TOML never contains URLs.

### 3.6 In-app theme editor
- Settings → Appearance gets **"Customise"** on the active theme, or "New theme" from any
  theme. It opens an editor panel with **live preview**: every change applies to the real UI
  immediately, through the same variables and attributes.
  - Colours: pickers per token. Derived tokens are shown as "auto" and can be overridden.
  - Shape, surface, background, cards and icons: segmented controls and sliders.
  - A contrast checker for text on surfaces (WCAG AA), with a warning chip.
- **Save**: `POST /api/themes` writes `themes/<id>.toml`, or `themes/<id>/theme.toml` when
  there are assets. Validated with the same parser, and only by authorised clients (behind
  the access key when one is set).
  - It never overwrites bundled themes: "Save as copy". User-made themes get
    `author = "you"` and a `custom-` id prefix.
- Wallpaper upload: `PUT /api/themes/<id>/wallpaper` (image types only, size limit,
  re-encoding not needed).
- **Import/export**: download a theme as `.toml` (or a `.zip` for folder themes, later);
  import by dropping a file onto the Appearance page.
- `DELETE /api/themes/<id>` for user-made themes only.

### 3.7 Layout: what is shown where
- **Registry** (`web/layout.js`, new module): each customisable *slot* declares its items with
  id, label, icon and default visibility/order:
  - `nav`: Albums, Artists, Search, Radio, Playlists, Tags, Queue, Zones, EQ, Settings;
    Settings can't be hidden, so you can't lock yourself out;
  - `nav.mobile`: the up to 5 items of the phone bottom bar, the rest in "More";
  - `player.left/centre/right`: shuffle, repeat, signal-path badge, zone button, volume, the
    seek-bar style button;
  - `card.info`: title, artist, year, quality badge (bit depth/rate), play count, tags;
  - `tracks.columns`: number, title, artist, album, duration, quality, tags, rating;
  - `tracks.actions`: buttons shown on the row (e.g. play next, add to queue) vs. kept in
    the "…" menu (tag, details, go to album, add to playlist);
  - `album.actions`: header buttons (play, shuffle, queue, tag, details, favourite);
  - `now.elements`: spectrum, glow, quality chips, waveform, artist background, lyrics later;
  - `home.sections`: recently added, favourites, tags…, order;
  - `start`: which page opens first.
- Render code asks `layout.items("player.right")` instead of hard-coding. The nav moves from
  static HTML into `renderNav()`, keeping the inline script's collapsed state.
- **Editor**: Settings → **Layout**: per slot, a list with drag handles and visibility
  toggles, and a live preview of the real UI. Plus "Reset to default" per slot and overall.
  Later, an in-place "edit mode": a pencil in the header, where slots show handles and "+".
- **Presets**: *Classic* (today), *Minimal* (fewer controls, covers only), *Power user* (all
  columns and actions), *Cover wall*.

### 3.8 Where preferences live
Today everything is per browser (localStorage). That's right for the theme choice (a
phone and a desktop may want different looks). Layout is a judgement call, so this is
question 2 in §6.
- **Option A, per browser** (simplest; today's model): each device configured separately.
- **Option B, appearance profiles on the server**: named profiles (e.g. "Desktop", "Phone",
  "Kitchen tablet") store theme id + layout in the settings DB (`/api/appearance/profiles`).
  Each browser picks a profile and remembers which. Changes sync to every device on that
  profile, live via the existing event WebSocket. Default profile "Default".
  **Recommended**: one place to set things up, the phone app gets it too.
- Either way the inline first-paint script keeps a cached copy in localStorage, so there's no
  flash of the default theme.

---

## 4. Phases

Each phase ends with tests, docs, a visual check in the emulator, and a commit when the user
asks.

### Phase 1: foundations (format v2, shapes, fonts, plumbing)
- `src/themes.rs`:
  - typed v2 sections (`shape`, `surface`, `background`, `cards`, `icons`) with validation
    (enums, ranges, `safe_value` for colours);
  - API output adds a `look` object next to `colors`;
  - unit tests for every section, including rejection of bad values and of `url(`/`;`.
- Client:
  - `applyTheme` sets variables and `data-*` attributes; the first-paint script handles
    them;
  - CSS: density scale (spacing variables used where hard-coded paddings are today),
    `--radius*` everywhere, font stacks, font scale;
  - reduced-motion/transparency/contrast handling.
- Bundled themes keep their look (no v2 keys → today's defaults).
- Theme variants (`[variants.<id>]`, see §6 item 8): parser, API, picker chips, ids
  `<theme>:<variant>`; Neon Tokyo gets its phase-1 variants.
- **Tests**: `themes` UI suite extended (attributes and variables applied, the first-paint
  cache includes them); server unit tests.

### Phase 2: album display and surfaces
- Card styles plain, glass, floating, minimal, vinyl, polaroid, list; hover effects; cover
  radius; title placement; size; artist and playlist cards; album header variants.
- Surfaces (solid, glass, outline, soft) for sidebar, player, popovers, modals and settings;
  backgrounds (plain, gradient, ambient with cross-fade, image via assets).
- Theme folders and the asset route (wallpaper only in this phase).
- 4–6 new bundled themes showing it off, e.g. "Frosted" (glass + ambient), "Gallery" (cover
  wall), "Vinyl Lounge" (vinyl + warm), "Paper" (polaroid, light), "Studio" (floating,
  dark).
- **Performance check** in the emulator WebView: scroll an album grid of ~100 covers with
  each style and measure frame times over DevTools (`Performance.getMetrics`, or
  `requestAnimationFrame` deltas). Glass/floating must stay smooth; tune or degrade (e.g.
  no reflection on low-end) if not.
- **Tests**: UI suite `cardsgui` (each style gives the expected classes/elements, title
  placement, list style renders rows, reduced-motion disables tilt); `themes` API tests for
  folder themes and assets (types, size limit, path traversal refused).

### Phase 3: icons
- Sprite moved to `web/icons/hearth.svg`; set loader with fallback; generated bold/thin
  variants; `rounded` set (artwork or licensed); custom `icons.svg` in theme folders with the
  server-side sanitiser (`roxmltree`).
- Settings → Appearance: an icon-set picker with a preview row of ~12 icons.
- **Tests**: sanitiser unit tests (scripts, `on*`, `href`, `style`, `foreignObject`,
  external refs removed; geometry kept; size limit); UI test that switching sets changes the
  sprite and missing ids fall back.

### Phase 4: layout
- `web/layout.js` registry; nav rendered from it (desktop sidebar + phone bottom bar with
  "More"); player bar controls, card info lines, track columns, row actions vs "…" menu,
  album header actions, Now Playing elements, home sections, start page.
- Settings → Layout editor with drag-and-drop and toggles, presets, reset.
- **Tests**: UI suite `layoutgui`: hiding/reordering nav items, player controls, track
  columns and row actions works and persists. Settings can't be hidden. Presets apply.
  Reset restores the defaults.

### Phase 5: theme editor
- Customise/New/Save as copy/Delete; live preview; contrast checker; wallpaper upload;
  import/export.
- Server: `POST/DELETE /api/themes`, `PUT /api/themes/<id>/wallpaper`, behind auth; never
  touches bundled themes (tracked by a list of bundled ids, or a `bundled` flag from a
  manifest).
- **Tests**: API (write, validate, refuse bad values, refuse overwriting bundled, delete
  only own); UI suite `themeeditorgui` (live preview changes variables, save → appears in the
  list, contrast warning).

### Phase 6 (if option B in §3.8): appearance profiles
- Settings DB table `appearance_profiles(id, name, theme_id, layout_json, updated_at)`; API
  plus event `appearance_changed`; the client follows its profile live; picker in
  Settings → Appearance.
- **Tests**: API and a UI test with two simulated clients on one profile.

---

## 5. Risks
- **Performance of glass and blur** in the Android WebView and on older laptops: covered by
  the per-card cover-blur technique, the performance check in phase 2, and automatic
  degradation with `prefers-reduced-transparency`.
- **CSS growth**: today's single `app.css` (~900 lines). Split into `base.css`,
  `surfaces.css`, `cards.css` and `layout.css`. Keep it build-free: several `<link>` tags.
- **Hard-coded values**: paddings and colours in `app.css` and inline styles in `app.js`
  (`style: { … }` in a few dozen places) bypass the variables. Phase 1 has to sweep the
  important ones; the rest can follow.
- **Layout refactor touches many render functions** (nav, player, track rows, album
  header). Do it slot by slot, each with its UI test, so nothing silently disappears.
- **Security**: theme files and uploads are user-controlled input. Typed validation,
  colour whitelist, no URLs in TOML, sanitised SVG, a fixed list of asset names, size
  limits, auth for writing.

---

## 6. Decisions (user, 2026-11-21)

1. **Album styles: the plan proposes them** (the user asked for at least 4 ideas). The set
   below is final for phase 2; **plain** stays as the default.
   1. **Glass**: frosted card (cover-blur technique from 3.2), highlight edge, text inside
      the panel. Pairs with the *ambient* background.
   2. **Floating**: no frame, deep shadow, optional reflection; 3D tilt following the mouse
      (`perspective`), with a light sheen that moves with the tilt.
   3. **Cover wall**: covers edge to edge (gap 0–4 px), title/artist on hover as an overlay
      gradient; the size slider makes it a dense mosaic.
   4. **Vinyl sleeve**: on hover a record slides out of the sleeve. Pure CSS disc with
      grooves (repeating radial gradient) and a label in the cover's average colour; the
      disc spins slowly while that album is playing.
   5. **Spotlight**: each card casts a soft halo in its cover's own colour (sampled once
      per cover, cached), which grows on hover. Colourful without frames; works on any
      theme.
   6. Later/optional: **polaroid** (frame, slight stable rotation) and **list** (dense rows).
   The cover's average colour is needed by vinyl and spotlight (and is already computed for
   Now Playing, `app.js` ~2562): compute it once per album in the client from the
   thumbnail, cache it in memory and `localStorage`. Optional server-side later as part of
   the cover cache.
2. **Appearance profiles on the server** (option B in 3.8): named profiles with theme id +
   layout, each browser picks one, changes sync live. Profiles come **before** layout, since
   layout is stored in them.
3. **In-app theme editor: yes, but at a later stage**: it moves to the last phase. Until
   then themes are TOML files (format documented in `themes/README.md`).
4. **Third-party icon sets are fine.** Bundle **Lucide** (ISC licence) as the second set,
   mapped to Hearth's symbol ids (`web/icons/lucide.svg` built once from the Lucide SVGs,
   licence file in `web/icons/LICENSE-lucide`). Optional more: Tabler (MIT), Phosphor
   (MIT), same mapping approach. Keep the bold/thin variants of Hearth's own set.
   Custom `icons.svg` in theme folders as planned (sanitised).
5. **Fonts: also font files shipped in theme folders**: `themes/<id>/font.woff2` (and
   optionally `font-bold.woff2`), served by the asset route. The server checks the `wOF2`
   magic bytes and the size (≤ 1 MB each); the client registers them with `FontFace` under a
   generated family name (no CSS text from the theme). `[shape] font = "file"` uses it,
   `font-fallback` picks the system stack behind it. Bundled themes only ship fonts under
   the SIL Open Font License (e.g. Inter, Nunito, Fraunces, JetBrains Mono), each with its
   licence file next to it.
6. **"What is shown where" = sidebar, player bar, card info and track columns** (the
   former). Slots for phase "layout": `nav`, `nav.mobile`, `player.*`, `card.info`,
   `tracks.columns`, plus `now.elements` and `start`. Row actions and context menus are
   out of scope for now.
7. **Order: album display first.** Final phase order:
   1. Foundations (format v2, shapes, density, system fonts, plumbing).
   2. Album display (the five styles above, hover, size, album header variants), surfaces
      and backgrounds, theme folders with wallpaper **and font** assets, the performance
      check, new bundled themes.
   3. Appearance profiles (server).
   4. Icons (sprite to file, set loader, Hearth bold/thin, Lucide, custom sanitised sets).
   5. Layout (registry, Settings → Layout, presets), stored in profiles.
   6. In-app theme editor.
8. **Neon Tokyo shows off every phase** (`themes/neon-tokyo.toml`, by Custom, dark, accent
   `#FF3CAC`, accent-2 `#00E5FF`). After each phase, Neon Tokyo gets **variants** that each
   use the new options differently. That needs **theme variants**, built in phase 1:
   - A theme file may declare `[variants.<id>]` tables: `name` plus any of the v2 sections
     (`colors`, `shape`, `surface`, `background`, `cards`, `icons`), which override the base.
     Example:
     ```toml
     [variants.glass]
     name = "Glass"
     surface = { style = "glass", blur = 22, opacity = 0.5 }
     cards = { style = "glass", hover = "glow" }
     background = { style = "ambient", dim = 0.4 }
     ```
   - The server validates variants like the base (same parser) and lists them with the theme;
     ids become `<theme>:<variant>`. The picker shows a theme once, with its variants as
     chips under the card; the chosen variant is what a browser or profile stores.
   - The base keeps today's Neon Tokyo look, so nobody's current choice changes.
   Planned variants per phase (adjust if a phase turns out differently):
   - **Phase 1**: *Compact* (density compact, radius 4, condensed font, font-scale 0.95)
     and *Soft* (radius 18, spacious, rounded font).
   - **Phase 2**: Neon Tokyo becomes a folder theme (`themes/neon-tokyo/theme.toml`) with
     a shipped OFL display font (e.g. Orbitron or Audiowide, licence file included) and an
     original wallpaper. The wallpaper is generated by a script in `tools/`, e.g. an SVG neon
     skyline/grid rendered to WebP, so no third-party art. Variants:
     - *Glass*: glass cards and surfaces, ambient background;
     - *Arcade*: spotlight cards, glow shadows, gradient background in pink→cyan;
     - *Hologram*: floating cards with tilt, sheen and reflection, the shipped font;
     - *Vinyl Bar*: vinyl sleeve cards, warm dim wallpaper;
     - *Night Market*: cover wall, small size, wallpaper background.
   - **Phase 3 (profiles)**: no new theme options. Instead, check that every Neon Tokyo
     variant can be picked per profile and syncs between two clients.
   - **Phase 4 (icons)**: *Thin Lines* (hearth-thin), *Lucide* (Lucide set), and a custom
     `icons.svg` in the Neon Tokyo folder (a few icons redrawn duotone in accent/accent-2) to
     exercise the sanitiser, used by the *Glass* and *Hologram* variants.
   - **Phase 5 (layout)**: themes may *suggest* a layout preset. *Night Market* suggests
     the "Cover wall" preset, *Compact* the "Power user" preset; the UI offers to apply it,
     it's never forced.
   - **Phase 6 (editor)**: every Neon Tokyo variant opens in the editor and "Save as copy"
     works on variants.
   Each phase's tests include a check that all Neon Tokyo variants parse, and its visual
   check takes one emulator screenshot per variant.

---

## As built

### Phase 1 (2026-11-21)
- `src/themes.rs`: the theme file is read as a TOML table; a `LOOK` schema table (word lists,
  number ranges, bools) validates `[shape]`, `[surface]`, `[background]`, `[cards]`,
  `[icons]`; a bad value skips the theme with a log warning. API: `look` (section → key →
  value) and `variants` (fully merged, file order; `toml` has `preserve_order` now).
  Card style names: plain | glass | floating | wall | vinyl | spotlight.
- `safe_value` now also refuses any CSS function except colour functions, so values like
  `url(//host/x)` are no longer accepted (this was possible before).
- Only `[shape]` has visible effects so far; the other sections are validated and set as
  attributes/variables, and their CSS comes in phase 2.
- Client: `LOOK_MAP` (section.key → CSS variable or `data-*` attribute), `lookProps`,
  `applyTheme` clears all look vars/attrs before applying; the stored copy has `attrs` and
  the first-paint script applies them. Picker: `themeItem` with chips (Standard + variants).
- CSS: every `font-size` in px → `calc(Npx * var(--font-scale))`; padding/gap ≥ 3px →
  `calc(Npx * var(--space))` (the search box's left padding is kept fixed for the icon); 999px →
  `var(--radius-pill)`, 6px → `var(--radius-sm)`. Density sets `--space`, `--player`,
  `--sidebar`; `data-pills="match"`; font stacks per `data-font`. Reduced motion,
  transparency and higher contrast override themes with `!important`.
- Neon Tokyo: variants Compact and Soft. Screenshots checked in emulator Chrome.
- Tests: 3 new unit tests (look, variants, bundled themes parse), `themes` UI suite 32 checks.

### Phase 2 (2026-11-21)
- Server: folder themes `themes/<id>/theme.toml`; assets with fixed names (`ASSETS`: wallpaper
  .webp/.jpg/.png/.avif ≤ 8 MB, font.woff2 / font-bold.woff2 ≤ 1 MB), checked by magic bytes
  and size at listing and when served; `assets` in the API; references (`background.image`,
  `font`/`heading-font = "file"`) must point at present assets. Route
  `GET /api/themes/{id}/{asset}`: ETag, `no-cache`, `nosniff`; 404 for anything else.
  New keys: `shape.heading-font`, `shape.font-fallback`, `font = "file"`, `cards.header`.
- Web files are now served with `Cache-Control: no-cache` (ETag revalidation), so updates show
  without Ctrl+Shift+R (Chrome had cached `app.css` heuristically).
- Client (`web/look.css`, new; `app.js`): `CARD_DEFAULTS` (each style's title/hover);
  `lookProps` builds asset URLs from the theme id; `loadThemeFonts` registers "Hearth Theme"
  via `FontFace` (also in the first-paint script); `#backdrop` with two `.bd` layers for the
  ambient cross-fade (`updateBackdrop`, preloads the cover); cover tints (`coverColor`,
  cached in `localStorage["hearth.coverTints"]`, max 1500) as `--tint` on cards; card markup
  `.card > .sleeve > (.disc, .art)`; `markPlayingCards`; one shared pointer listener for
  tilt; per-browser size `hearth.gridSize` → `data-grid-size` (wins over the theme);
  `.head-bg` in album headers.
- Performance (emulator Chrome, software rendering, 100 albums with covers, scripted scroll,
  avg frame ms; plain = 51): first glass 72, floating 67, vinyl 62. Fixes: `content-visibility:
  auto` on grid cards with `overflow-clip-margin` (24px, spotlight 56px) so glows aren't
  clipped; tilt transform only on the hovered card; smaller glass-card shadow; on
  `pointer: coarse` the sidebar/player drop `backdrop-filter` (more opaque instead) and
  reflections are off (Chrome ignores `-webkit-box-reflect: none`; `unset` works). After:
  glass ≈ 59, floating ≈ 54, vinyl ≈ 62, spotlight/wall ≈ 54–56.
- Also fixed: Now Playing margins and the phone player height with density (phase 1
  regressions); the sidebar scrolls in short windows instead of spilling under a see-through
  player bar.
- Themes: Frosted, Gallery, Vinyl Lounge, Studio, Halo (original palettes). Neon Tokyo:
  folder with `tools/neon_wallpaper.py` output and Orbitron (OFL, `LICENSE-font.txt`);
  variants Glass, Arcade, Hologram, Vinyl Bar, Night Market (base unchanged).
- Tests: unit `folder_themes_and_assets`; suites `cardsgui` (29 checks) and `themeassets`.

### Phase 3 (2026-11-21)
- Server `src/appearance.rs`: table `appearance_profiles(id, name, data JSON, updated_at)` in the
  settings DB; `default` always exists (created on first use, can't be removed); ids are slugs
  of the name, names unique (case-insensitive), max 50 profiles, 40 characters. Data keys:
  `theme` (theme or `<theme>:<variant>` id, or null = Hearth's look; needn't exist),
  `seek_style`, `grid_size`; PUT is a patch, null removes `seek_style`/`grid_size`, unknown keys
  are dropped. Events `appearance_changed {profile}` / `appearance_removed {id}`.
- Client: `hearth.profile` (default `default`, `local` = only this browser); `initProfiles` on
  every WebSocket (re)connect; `savePref` from the theme picker, seek bar style (W key, button,
  settings) and the cover size control; `applyProfileData` (unknown theme → keep the current
  look); seeding: keys the profile lacks are filled from this browser's stored choices.
  The layout (phase 5) will be another data key.
- Neon Tokyo check: all 8 looks (base + 7 variants) sync from another device (`profilesgui`).
- Tests: 2 unit tests; suite `profilesgui` (30 checks).

### Phase 4 (2026-11-21)
- The sprite stayed inline in `index.html` (`#icon-sprite`, id added) as Hearth's set and the
  fallback; `refreshIcons` restores it from a snapshot, then scales strokes (bold ×1.3, thin
  ×0.65; `i-flame`, the brand, never changes) or swaps in the symbols of `/icons/lucide.svg` or
  `/api/themes/<id>/icons.svg`. `data-icon-set` on `<html>` = the set in effect.
- Effective set: the browser's / profile's `icon_set` (`hearth.iconSet`; "" = from the theme),
  else the theme's `[icons] set`, else Hearth's. Profile data key `icon_set` (not `custom`).
- Lucide 1.67.0 (npm `lucide-static`, integrity checked): `tools/build_lucide.py` maps 58 ids,
  copies shapes and geometry only, writes `web/icons/lucide.svg` + `LICENSE-lucide`.
- Server: asset `icons.svg` (≤ 256 KB) sanitised by `themes::sanitize_icons` (roxmltree, DTDs
  refused; symbols `i-…`/`z-…` only; elements g/path/circle/ellipse/rect/line/polyline/polygon;
  attribute allow-list with value checks; classes a1/a2/f1/f2/soft) at listing and when served.
  `[icons] set = "custom"` needs the file.
- Neon Tokyo: `icons.svg` (14 original duotone icons), used by Glass and Hologram; variants
  Thin Lines and Lucide.
- Tests: unit `icon_sanitiser_keeps_shapes_only`; suite `iconsgui` (24 checks); `themeassets`
  extended; `tests/ui/lib.mjs` exposes `DOMParser`.

### Phase 5 (2026-11-21)
- No separate `web/layout.js`: the registry lives in `app.js` (`NAV_ITEMS`, `LAYOUT_SLOTS`
  player/card/tracks/now, `START_PAGES`, `LAYOUT_PRESETS`). A layout stores only differences:
  `nav {order, hidden}`, `nav.mobile` (≤ 5 ids; none = all links as before), `player` / `card`
  / `tracks` / `now` (visible items), `start`, `preset` (last preset applied, cleared by hand
  edits). Local copy `hearth.layout`; profile data key `layout`, checked by
  `appearance::check_layout` (unknown ids dropped, Settings never hidden, ≤ 5 phone items).
- `applyLayout`: reorders/hides the static nav links, marks `.nav-extra` + a `#nav-more` link
  (phones only, popover with the rest), `#player[data-hide]`; views read the layout when they
  render (`cardInfo`, album track list, `.np-view[data-hide]`), so a change re-renders. Start
  page used when the app opens without a route. Reordering uses up/down buttons (accessible,
  no drag-and-drop library); the in-place edit mode was left out.
- Themes: `layout-preset` (top level or per variant, inherited); Neon Tokyo Night Market →
  cover-wall, Compact → power. Offered in Settings → Appearance and → Layout ("Apply" / "No
  thanks", remembered per theme in `hearth.layoutSuggestDismissed`).
- Scope per §6.6: row actions and context menus untouched; track columns apply to the album
  page's list.
- Tests: unit `layouts_are_checked`, theme suggestion in `variants_override_the_base`; suite
  `layoutgui` (30 checks); zones tab list updated.

### Phase 6 (2026-11-22)
- Server (`themes.rs`): only `custom-…` ids are writable (`is_custom`; the API returns 403
  for bundled themes); `save` builds the TOML from the request's checked parts
  (`build_toml`: known tokens and look keys only), re-parses it with the assets it will have,
  and only then writes; `from` copies referenced assets (+ `LICENSE-font.txt` with fonts)
  from the source folder; a theme becomes a folder when it needs assets. `set_wallpaper`
  (content type → name, magic check, ≤ 8 MB, replaces other wallpapers, sets
  `background = image`), `delete`, `export`, `import` (single-file themes only, ≤ 64 KB).
  `custom: true` in the API; event `themes_changed`. Body limit 9 MB on the wallpaper route.
  `.gitignore` ignores `themes/custom-*`.
- Client: `themeToolbar` (Customise / Edit theme, Import .toml, Export); `openThemeEditor`
  (side panel; bottom sheet on phones; on ≥ 1100 px the app moves aside); controls generated
  from `LOOK_SCHEMA`/`COLOR_TOKENS` with "Default"/"auto"; `applyTheme(theme, persist=false)`
  for the preview; Cancel restores the active theme; contrast via resolved colours (probe
  element) against WCAG AA (4.5, hints and accent 3).
- Neon Tokyo: all 10 looks open in the editor; Save as copy of Hologram copies wallpaper,
  font (with licence) and icons.
- Tests: unit `editing_custom_themes`; suite `themeeditorgui` (32 checks, on a copy of the
  themes folder).
