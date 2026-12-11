# Appearance

Hearth's look is yours to change: themes, the layout of every part of the app, icons, the
wave bar and the VU meters. Everything here lives in **Settings → Appearance** and
**Settings → Layout**.

![Settings → Appearance](images/settings-appearance.png)

## Themes

Hearth comes with about 30 themes: Hearth Light and Dark, Catppuccin, Dracula, Gruvbox, Nord,
Solarized, Tokyo Night, Rosé Pine, Kanagawa, Everforest, terminal greens and oranges, and
designed looks such as Frosted, Gallery, Vinyl Lounge, Studio, Halo, Synthwave Underground and
Neon Tokyo. **System (Hearth)** follows your device's light or dark setting.

Some themes come in **variants** (chips under the theme), for example Neon Tokyo's Compact and
Soft.

A few looks:

| Hearth Dark | Gallery (light) |
|---|---|
| ![Hearth Dark](images/album-classic.png) | ![Gallery](images/album-light.png) |

Beyond colours, a theme can set:

- **shape:** corner radius, pill buttons, density, fonts and font size;
- **album cards:** glass, floating with tilt and reflection, cover wall, vinyl sleeve (the
  record spins while the album plays), spotlight in the cover's colour; title placement, hover
  effects, cover radius;
- **album header:** hero or centred;
- **surfaces** for the sidebar, player, popovers and panels: glass, outline, soft;
- **background:** a gradient, *ambient* (the playing cover, cross-fading), or a wallpaper;
- **page changes:** none, fade, sliding panels (back slides the other way, Now Playing comes up
  from below), rise or zoom, at a speed of its own;
- a **font** and a **wallpaper** of its own (folder themes), and its own **icons**;
- a suggested **layout** and **wave theme**, offered but never applied by themselves.

Your device's settings for reduced motion, transparency and higher contrast always win over a
theme.

Themes are TOML files in the `themes/` folder; drop a file in and it appears.
[`themes/README.md`](../themes/README.md) describes the format.

## Making your own theme

**Customise** opens the theme editor beside the page, with a live preview:

![The theme editor](images/theme-editor.png)

- every colour (a picker or any CSS colour; optional ones can stay "auto");
- light or dark, and every look option above (page changes with a **Try it** button);
- the suggested layout;
- a **contrast check** against WCAG AA for text, hints and buttons.

Bundled themes are saved as a copy (`custom-…`, with the original's wallpaper, font and
icons). Your own themes can be saved, removed and given an uploaded wallpaper (WebP, JPEG, PNG
or AVIF up to 8 MB). **Import .toml** adds a theme file; **Export** downloads any theme.

## Appearance profiles

A profile holds a whole look: theme, icons, layout, wave bar, cover size, Now Playing and VU
settings. Each browser follows one profile, or keeps its look to itself ("Only this browser").

- Make one per kind of device, for example *Desktop* and *Phone*, or one for the kitchen
  tablet.
- Changes reach every device on the same profile right away.
- With [accounts](users.md), a device follows the profile of whoever is logged in.

## Icons

Settings → Appearance → Icons: Hearth's own icons, bold and thin versions of them,
[Lucide](https://lucide.dev), or the theme's own set. Icons a set lacks stay Hearth's.

## Layout

![Settings → Layout](images/settings-layout.png)

Settings → Layout decides what is shown where:

- **Presets:** Classic (Hearth as it comes), Minimal (fewer controls and links, covers with
  titles only), Power user (everything, with quality details), Cover wall (covers without text,
  the albums page as start page).
- **Sidebar:** order and which links show (Settings always stays).
- **Phone bottom bar:** up to five links; the rest go under *More*.
- **Player bar:** which controls show.
- **Zone control:** a button (icon and name), chips (every zone side by side; tap to switch,
  long-press for the panel), or compact (an icon with a badge); which parts show; width.
- **Album cards:** the lines under covers (artist, year, tracks, length).
- **Track lists:** columns (number, artist, quality, tags, duration).
- **Now Playing:** which parts show (glow, quality, waveform, spectrum, side panel).
- **Start page.**

## The wave bar

The seek bar in the player bar and on Now Playing can show:

- **Waveform:** the track's shape, from the background analysis;
- **Live wave:** what's playing right now;
- **Plain:** a simple line.

Each place has its own choice (`W` switches the one you're looking at). Its look comes from a
**wave theme**: Hearth, Hearth Line, Studio, LED, Neon Glow, Ink and Vinyl Groove, drawn as
bars, mirrored bars, LED blocks, dots, a line, an area or a ribbon, with glow, a playhead and
music effects (a bass pulse, sparks on loud peaks, trails, shimmer, reflection). Effects are
off with "reduce motion" and lighter on touch devices.

The wave theme editor (Settings → Appearance → Wave bar) changes any wave theme with a live
preview in both places and saves your own. Wave themes are TOML files too (`themes/waves/`).

## Now Playing

- **Colours:** from the cover or from the theme (`C` on Now Playing).
- **Display:** the cover or VU meters (`V`), with the VU style, channels, reference level and
  peak hold ([playback](playback.md#now-playing)).
- **Side panel:** nothing, up next, the album's tracks, a clock or VU meters.

![Now Playing in the Gallery theme](images/now-playing-light.png)

## Phones

On a phone the sidebar becomes a bottom bar and album pages stack into one column, with the
details folded away:

| Album | Now Playing |
|---|---|
| ![Album on a phone](images/phone-album.png) | ![Now Playing on a phone](images/phone-now.png) |
