# Plan: UI features (phone album page, VU meter, Now Playing colours, zone control layout, Inputs view, tag extras)

Status: **all phases done (0–5)** (2026-11-25). Self-contained.

## Context
You asked for:
- a VU meter as a display option in Now Playing, in several styles;
- Now Playing colours switchable between the album cover and the theme;
- layout options for the zone control in the bottom bar;
- radio and other inputs in separate views;
- images, icons, a description and more on tags;
- (added) a phone layout fix for the album page: one column at the top;
- (added) a fix for expanded Now Playing, whose cover overlaps the side menu (seen on the Pi's
  1920×480 bar display, and at 1280×800 too), and a layout for very wide, short screens.

**Your decisions (2026-11-25):**
- **VU styles:** vintage needles, modern LED bars, broadcast PPM, and neon/glow. Every style
  shows the left and right channel separately by default, with a combined (mono) option.
- **VU place:** a switchable display in Now Playing (cover / VU meter / cover + VU),
  remembered per device and per appearance profile.
- **Zone control:** configurable like the other layout options: you switch each part on or
  off, plus other sensible options.
- **Tags:** image, icon, description and links.

**Already in place:**
- **Live analysis:** the spectrum WebSocket `/api/zones/{id}/spectrum` sends per frame
  `bands`, `peak_db`, `rms_db` (one level for both channels) and `wave`.
  `src/analyzer.rs` mixes the channels down.
- **Now Playing:** `renderNow` with the layout slot `now` (background, glow, quality,
  waveform, spectrum). `npCoverColor` takes the colour from the cover image. Expanded mode
  and kiosk mode exist.
- **Layout system:** `LAYOUT_SLOTS` (player, card, tracks, now) with on/off parts and presets,
  stored per appearance profile. The player bar's `zone` part is the zone button
  (`P.zoneBtn` → `openZonePanel`).
- **Radio:** `renderRadio` shows live inputs (`liveInputsSection`) above internet radio.
  Several help texts say "Radio → Live inputs".
- **Album page:** `.album-head` is a row: the cover (150 px on phones) next to
  `.album-meta` (kicker, title, artist, facts, tags, actions, the Cover Art Archive note),
  then the track table. The row wraps on phones only when it runs out of space, so the
  cover and the information end up side by side. Playlists (`renderPlaylist`), artists and
  tags use the same `.album-head`.
- **Tags:** tables `tag_categories`, `tags` (name, category, colour, genre), `tag_links`;
  API under `/api/tags`; a tag page (`#/tag/{id}`) and tag chips.

## Phases (each committed when you say so)

0. **Phone album page: one column** (a quick fix, first).
   - On phones (the existing `max-width: 760px` breakpoint) the top of the album page is one
     column:
     1. the cover, centred, as wide as the screen allows (up to about 320 px);
     2. below it, the general information;
     3. then the tracks.
   - **The information is collapsible.** Title, artist and the Play button (with the other
     actions as icon buttons) always stay visible, so the collapsed state isn't empty. A
     "Details" toggle opens the year, track count, length, format and quality, the tags,
     the full action buttons and the Cover Art Archive note.
   - Collapsed by default on phones; the choice is remembered per device. Larger screens
     keep today's layout and show everything.
   - Playlists and tags use the same header, so they get the same one-column layout and
     toggle (their own information goes into the collapsible part).
   - **Tests:** a jsdom suite at phone width: the order (cover, information, tracks), the
     toggle, the remembered state, what stays visible when collapsed, desktop unchanged. A
     check that the phone stylesheet stacks `.album-head` in one column.

0b. **Expanded Now Playing covers the whole window; very wide, short screens** (quick fix).
   - **Found on the Pi** (headless Chromium screenshots of the kiosk page at 1920×480 and at
     1280×800): in expanded mode the side menu, top bar and player bar stay visible through
     the view. The cover is drawn on top of the menu items, and on the short screen the
     player bar overlaps the transport controls.
   - **Fix:** expanded mode (kiosk, and `F` / the expand button on any device) covers the
     whole window with an opaque layer. The menu, top bar and player bar are hidden and take
     no clicks. The view's own controls (collapse, fullscreen, wave) stay, and Esc / the
     collapse button bring the shell back. In kiosk mode, a touch shows the menu as an
     overlay for the idle time (as planned in phase 2 of the Pi image).
   - **Layout by aspect ratio:** for wide, short windows (ratio ≥ 2.5:1 or height ≤ 560 px,
     e.g. 1920×480 bar displays), the cover is sized to the height (minus a margin), the text
     column takes the rest, and the title scales with the height (`clamp` on `vh`) and
     wraps to at most two lines. The waveform and controls sit in one row under the title,
     and the quality chips, zone chip and wave fit in without scrolling. Tall, narrow windows
     (480×1920, portrait phones) stack the cover over the text, sized to the width.
   - **Zone chip:** long names are cut with an ellipsis. Together with the naming item below,
     it shows "KellerHifi" instead of "KELLERHIFI · SND_RPI_HIFIBERRY_DAC, HIFIBERRY DAC HIFI
     PCM5102A-HIFI-0".
   - **Card names (small, server/bridge):**
     - a bridge whose only card *switched on* is the one playing is named just by the bridge
       (today the count includes cards that are off, like HDMI);
     - ALSA's raw card names get a readable form where ALSA has one (the card's long name,
       e.g. "HiFiBerry DAC").
   - **Tests:**
     - screenshot checks with a headless Chromium container (`hearth-shot`, Debian with
       Chromium, run with `--network host` against a test server) at 1920×480, 480×1920,
       1280×800 and 390×844. The check compares element boxes from the page
       (`getBoundingClientRect` dumped by a small script), not pixels: the cover doesn't
       intersect the menu, the controls don't overlap the player bar, nothing scrolls;
     - a jsdom check that expanded mode marks the shell hidden;
     - unit tests for the naming rule.

1. **Inputs get their own view** (small, and it unblocks the nav changes).
   - New route `#/inputs` ("Inputs"): every live input (bridge and server audio inputs,
     system sound, phone audio), with play-in-zone, as `liveInputsSection` does today.
     Settings → Speakers links there.
   - Radio shows only internet radio (favourites, search), plus a small "Live inputs →"
     link while any exist.
   - Nav: a new item `inputs` with its own icon in `NAV_ITEMS`, the start pages, the
     phone's bottom bar choices and the layout presets (Minimal hides it). Existing nav
     settings stay valid: a stored nav without `inputs` gets it after `radio`.
   - The texts that say "Radio → Live inputs" (web, Android, settings help) say "Inputs".
   - **Tests:** a jsdom suite (route, nav item, Radio without inputs, start page);
     existing suites updated (`inputsgui`, `librarygui`).

2. **Now Playing colours: cover or theme.**
   - Setting "Now Playing colours": **from the cover** (today) or **from the theme**. It is
     stored per appearance profile, with a quick switch in the Now Playing view menu that
     also applies per device.
   - From the theme, the accent, glow, progress and chips use the theme's tokens
     (`--accent`, `--bg`, …) instead of `npCoverColor`. The artist picture behind stays a
     separate layout part.
   - Kiosk and expanded mode follow the same setting.
   - **Tests:** a UI suite: both modes, the switch persists, theme tokens applied.

3. **VU meter.**
   - **Server:** the analyzer adds per-channel levels to each frame: `ch_peak_db` and
     `ch_rms_db` (arrays, one entry per channel; a mono source sends one). The old fields
     stay, so older clients keep working. Rust unit test: a left-only tone shows on the
     left only.
   - **Display modes** in Now Playing: cover / VU / cover + VU. A display button cycles
     them (and the `V` key). The choice is per device, with a default in the appearance
     profile. In expanded and kiosk mode the meter can fill the view.
   - **Styles** (`web/vu.js`, canvas, like `wave.js`):
     - **Vintage:** two analog dials (−20…+3 VU), cream face, needle with VU ballistics
       (300 ms integration, slight overshoot), warm backlight; theme-independent.
     - **Modern LED:** segmented bars, green/amber/red, peak hold (1.5 s), clip marker.
     - **Broadcast PPM:** dBFS scale −60…0, fast attack (10 ms), slow return
       (about 20 dB per 1.7 s), thin bars, peak readout.
     - **Neon:** glowing arcs or bars in the theme's accent colours, with soft trails.
   - **Options:** channels stereo (L/R, the default) or combined; reference level (0 VU =
     −18 dBFS by default, adjustable −24…−9); peak hold on/off.
   - **Data:** uses the existing live spectrum connection (one per zone, shared with the
     scope and spectrum). The meter animates at display rate, interpolating between
     frames; light mode (Pi 3, `deviceMemory ≤ 1`) caps at 30 fps.
   - **Tests:** pure-function tests for the ballistics in Node (VU rise time, PPM decay,
     peak hold); a jsdom suite for the mode switch, style and channel settings saved, and
     drawing from a fake spectrum feed.

4. **Zone control layout.**
   - A new layout slot `zone` ("Zone control"), configured like the others:
     - **Parts** to switch on/off: zone icon, zone name, the chevron/panel button, the
       track playing there, a playing pulse, the group size ("+2"), its volume (a mini
       slider or the level as text).
     - **Style:** `button` (today), `chips` (every zone side by side; tap to switch,
       long-press for the panel; option: only zones that are playing), or `compact`
       (icon with a badge).
     - **Width:** auto, narrow, wide (truncates the name or track text).
   - The phone bottom bar gets its own entry (`zone.mobile`), as the nav already has.
   - Presets: Classic = button with icon and name; Minimal = compact.
   - **Tests:** a jsdom suite covering each style, parts toggled, chips switching zones,
     settings per profile.

5. **Tag extras: image, icon, description, links.**
   - **Schema** (migration): `tags` gets `icon TEXT`, `description TEXT`, `links TEXT`
     (JSON `[{name, url}]`, http/https only, at most 10) and `image_updated INTEGER`.
     Images are stored as files in the data folder (`tag-images/<id>.<ext>`), scaled
     server-side to at most 1600 px. Categories get `icon` too (optional).
   - **API:**
     - `PATCH /api/tags/{id}` accepts `icon`, `description` (≤ 10 000 characters) and
       `links`;
     - `PUT /api/tags/{id}/image` (upload: JPEG, PNG, WebP; ≤ 10 MB) and `DELETE`;
     - `GET /api/tags/{id}/image` (cached, ETag);
     - tag lists include `icon` and `has_image`.
   - **Web:**
     - the tag page gets a header with the image (or colour plus icon), the description
       and the links;
     - an "Edit tag" dialog with icon picker, image upload (drag and drop), description
       and links;
     - the icon on tag chips, in the tag list and in pickers; tiles with the image in the
       tag overview.
     - Descriptions use a small, safe formatting: paragraphs, **bold**, *italic*, and
       links (http/https only). Everything is escaped and never inserted as HTML.
   - Merging tags keeps the target's extras and takes the source's where the target has
     none. Deleting a tag deletes its image.
   - **Tests:** an API suite (fields, validation, upload, scaling, ETag, merge, delete); a UI
     suite (edit dialog, header, chips with icons, that the formatting can't inject HTML).

## Critical files
- `src/analyzer.rs` (per-channel levels), `src/api.rs` (spectrum frame, tag image routes),
  `src/library/tags.rs` (schema, extras, merge).
- `web/app.js` (Inputs view, nav, Now Playing modes and colours, zone layout slot, tag page
  and editor), new `web/vu.js`, `web/app.css`, `web/look.css`.
- Android help texts mentioning "Radio → Live inputs".

## Verification
- Unit tests (Rust analyzer, Node ballistics), new jsdom suites per phase, API suite for
  tags. `tests/run.sh` passes after each phase.
- Silent audio only: the VU tests use the fake spectrum feed or null outputs.
- The server is restarted after Rust builds.
