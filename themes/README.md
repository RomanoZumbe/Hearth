# Hearth themes

Every `*.toml` file in this folder is a theme, and so is every folder with a `theme.toml` in it
(a theme with a wallpaper or fonts, see below). Hearth reads the folder each time the theme list
is opened, so a new theme shows up in **Settings → Appearance** without a restart. The file name
(without `.toml`), or the folder name, is the theme's id.

```toml
name = "My Theme"          # shown in the picker
author = "me"              # optional
variant = "dark"           # "dark" or "light" (form controls, scrollbars)

[colors]
bg         = "#1e1e2e"     # page background            (required)
bg-raised  = "#181825"     # cards, player bar           (required)
bg-sunk    = "#11111b"     # sidebar
bg-hover   = "#313244"     # hover / pressed
line       = "#45475a"     # borders, dividers, slider track
text       = "#cdd6f4"     # main text                   (required)
text-2     = "#bac2de"     # secondary text
text-3     = "#7f849c"     # hints, labels
accent     = "#cba6f7"     # buttons, active items, progress (required)
accent-2   = "#b4befe"     # secondary accent
accent-ink = "#11111b"     # text drawn on the accent colour
accent-soft = "rgba(203, 166, 247, 0.15)"  # tinted backgrounds (default: accent at ~15%)
danger     = "#f38ba8"     # errors
ok         = "#a6e3a1"     # success, "bit-perfect"
shadow     = "0 10px 30px rgba(0,0,0,.45)"  # popover shadow
# Signal path quality colours (optional; defaults: purple, blue, green, amber)
sp-lossless = "#a875ff"
sp-enhanced = "#3fa7ff"
sp-high     = "#3fc07f"
sp-low      = "#e2b33a"
```

Values may be hex colours, CSS colour names or colour functions (`rgb()`, `rgba()`, `hsl()`,
`hwb()`, `lab()`, `lch()`, `oklab()`, `oklch()`, `color-mix()`). Anything else (such as `url()`)
is rejected so a theme can't inject other CSS. Unknown keys are ignored, and missing optional keys
are derived from the required ones.

## Making themes in the app

Settings → Appearance → **Customise** opens the theme editor with a live preview. Bundled
themes are never changed: saving makes a copy named `custom-…` in this folder (as a single
file, or a folder when it has a wallpaper, fonts or icons, which are copied from the source
theme). Themes made in the app can be edited again, removed, and given your own wallpaper.
**Import .toml** adds a theme file; **Export** downloads the active theme's file.

## Look (format v2)

Besides colours, a theme can set its look. All sections and keys are optional; anything left
out keeps Hearth's default, so older themes look as before. Values are checked: words must be
from the lists below and numbers within their range, otherwise the theme is skipped (the server
log says why).

```toml
[shape]
radius = 10            # corners of cards and panels, px, 0–28 (default 10)
radius-small = 6       # corners of buttons and inputs, px, 0–16 (default 6)
pills = "round"        # round | match (pill buttons and chips use radius-small instead)
density = "comfortable" # compact | comfortable | spacious (spacing, player bar, sidebar)
font = "system"        # system | rounded | serif | mono | condensed (fonts already on the device)
font-scale = 1.0       # 0.85–1.25
```

```toml
[shape]                # (continued)
font = "file"          # the theme's own font.woff2 (folder themes), with:
font-fallback = "system" # system | rounded | serif | mono | condensed, while it loads or for missing letters
heading-font = "file"  # headings (titles, section names) in another font: same words as font

[surface]              # sidebar, player bar, popovers, dialogs and the panels in Settings and Zones
style = "solid"        # solid | glass (translucent, blurred) | outline (see-through, lines) | soft (raised)
blur = 18              # px, 0–40, for glass
opacity = 0.62         # 0.2–1, how much of the panel colour covers what's behind it
border = "subtle"      # none | subtle | strong
shadow = "soft"        # none | soft | deep | glow (in the accent colour)
noise = 0.04           # 0–0.15, film grain over the background

[background]           # behind the app (the content area; the panels too when they're see-through)
style = "plain"        # plain | gradient (accent → accent-2) | ambient (the playing cover, blurred) | image
angle = 135            # 0–360, gradient direction
image = "wallpaper.webp" # with style = "image": the wallpaper in the theme's folder
dim = 0.35             # 0–0.9, fades the background towards bg so text stays readable

[cards]                # album cards (playlist and artist tiles follow the style)
style = "plain"        # plain | glass | floating | wall | vinyl | spotlight
title = "below"        # below | overlay | hover | hidden (still read out by screen readers)
hover = "lift"         # none | lift | zoom | tilt | glow
size = "medium"        # small | medium | large (each browser can override it in the Albums view)
cover-radius = 6       # px, 0–50 (50 = round covers)
reflection = false     # mirror under the cover (floating style; Chrome and Safari)
header = "classic"     # album page header: classic | hero (blurred cover banner) | centred
```

Card styles:
- **glass**: a frosted panel tinted with the cover's own colour.
- **floating**: no frame, a deep shadow, an optional reflection; tilts towards the mouse by default.
- **wall**: covers edge to edge, title and artist on the cover when pointed at.
- **vinyl**: a record slides out of the sleeve on hover and spins while its album plays; the label
  takes the cover's colour.
- **spotlight**: each cover glows in its own colour.

Each style brings its own `title` and `hover` defaults, which a theme can change.

```toml
[icons]
set = "hearth"         # hearth | hearth-bold | hearth-thin | lucide | custom (the folder's icons.svg)
```

Each browser (or its appearance profile) can pick another set in Settings → Appearance → Icons;
"From the theme" follows the theme.

```toml
[motion]               # page changes (album → artist, → Now Playing, a sidebar entry)
page = "slide"         # none | fade | slide | rise | zoom (default none)
speed = 260            # ms, 100–800 (default 260)
```

- **fade**: the old page fades out while the new one fades in.
- **slide**: panels slide sideways. Opening a page (an album from the list, or an entry lower in
  the sidebar) brings the new page in from the right; going back, or to an entry higher up, slides
  the other way. Now Playing comes up from below and goes down again.
- **rise**: the new page comes up a little as it fades in.
- **zoom**: the old page grows and fades, the new one comes in from slightly smaller.

Only a change of page animates. A redraw of the same page doesn't, and neither does typing in
the search. The theme editor's **Try it** plays the animation on the current page.

Accessibility settings of the device win over themes: reduced motion turns off animations (page changes too),
reduced transparency turns off see-through surfaces, and higher contrast strengthens text and
borders.

## Theme folders: wallpaper and fonts

A folder `themes/<id>/` with a `theme.toml` may hold these files, and only these:

| File | What | Limit |
|------|------|-------|
| `wallpaper.webp`, `.jpg`, `.png` or `.avif` | used by `[background] image` | 8 MB |
| `font.woff2` | used by `font = "file"` / `heading-font = "file"` | 1 MB |
| `font-bold.woff2` | optional bold cut (otherwise `font.woff2` serves all weights) | 1 MB |
| `icons.svg` | the theme's own icons, used by `[icons] set = "custom"` | 256 KB |

Hearth checks each file's type by its first bytes and its size; anything else in the folder
(licence files, notes) is never served. Themes name these files, never URLs. Only use fonts
whose licence allows redistribution (e.g. the SIL Open Font License) and keep the licence file
next to them. Neon Tokyo is an example: an original wallpaper made by
`tools/neon_wallpaper.py` and Orbitron (OFL) for headings in some variants.

### Own icons (`icons.svg`)

An SVG file with `<symbol>` elements whose ids are Hearth's icon names (`i-play`, `i-album`,
`z-sofa`, …; see `web/index.html` for all of them, or `web/icons/lucide.svg` for a complete
set). Icons the file doesn't have stay Hearth's. Hearth rebuilds the file from allowed parts
only before serving it: shapes (`path`, `circle`, `ellipse`, `rect`, `line`, `polyline`,
`polygon`) and groups (`g`), their geometry, `transform`, and paint (`fill`/`stroke` as
`none`, `currentColor` or a hex colour, widths, caps, joins, opacity). Scripts, styles, links,
images, text, gradients and anything else are dropped. For colours that follow the theme, use
these classes: `a1`/`a2` (stroke in accent / accent-2), `f1`/`f2` (fill in accent /
accent-2) and `soft` (faded). Neon Tokyo's `icons.svg` is an example.

## Suggesting a layout

A theme (or a variant) may suggest one of the layout presets of Settings → Layout. Hearth
offers it when the theme is picked; it's never applied without asking.

```toml
layout-preset = "cover-wall"   # classic | minimal | power | cover-wall
```

## Variants

A theme may come in variants. Each `[variants.<id>]` table has a `name` and overrides any of
`variant`, `[colors]` and the look sections; everything else comes from the theme above it. The
picker shows them as chips under the theme's card. Variant ids use lowercase letters, digits
and dashes; a browser stores the choice as `<theme>:<variant>`.

```toml
[variants.compact]
name = "Compact"
shape = { density = "compact", radius = 4, pills = "match", font = "condensed" }

[variants.paper]
name = "Paper"
variant = "light"
colors = { bg = "#f4efe6", bg-raised = "#fffaf2", text = "#2a2017" }
```

Bundled themes showing the look options: Frosted (glass, ambient background), Gallery (light
cover wall), Vinyl Lounge (vinyl sleeves), Studio (floating covers with reflections), Halo
(spotlight, soft panels) and Neon Tokyo's variants.

The other bundled themes use the published palettes of their projects (Catppuccin, Dracula, Gruvbox,
Nord, Solarized, Tokyo Night, One Dark, Rosé Pine, Everforest, Kanagawa).

## Making wave themes in the app

Settings → Appearance → Wave bar → **Customise** opens the wave theme editor for the wave theme a
place uses: shape, colours and effects, with previews, while Now Playing and the player bar show
the draft live. Bundled wave themes are saved as a copy (`themes/waves/custom-….toml`); own ones
can be saved again or removed. **Import .toml** adds a wave theme file, **Export** downloads one.

## Wave colours and a suggested wave theme

A UI theme can colour the wave bar and suggest a wave theme. Its colours apply wherever the wave
theme uses a token (`accent`, …); a wave theme's own plain colours win, and your colours from
Settings win over both. The suggestion is offered in Settings → Appearance → Wave bar, not applied.

```toml
[wave]
theme = "neon-glow"      # a wave theme id, or <wave>:<variant>
played = "#FF3CAC"       # played, played-2, rest, glow: a colour or a token
played-2 = "#00E5FF"
rest-opacity = 0.4       # 0–1

[variants.arcade]
name = "Arcade"
wave = { theme = "led", played = "#00E5FF" }   # extends the base's [wave]
```

## Wave themes (the seek bar's look)

Wave themes set how the wave bar looks, in Now Playing and in the player bar (each place picks
its own). They live in `themes/waves/`: a file `<id>.toml`, or a folder `<id>/wave.toml` that
may also hold `sprite.png` (≤ 512 KB, a particle shape for sparks). Every key is checked; an
unknown key or a value out of range makes the server skip the file and log why, naming the key.

```toml
name = "Neon Glow"
author = "You"
format = 1

[shape]                  # how the values are drawn
renderer = "mirror-bars" # bars | mirror-bars | blocks | dots | line | area | ribbon
live-renderer = "line"   # for the live wave, if different (same words)
bar-width = 2            # px, 1–12
gap = 1                  # px, 0–8
radius = 1               # px, 0–6 (capped at half the bar width)
height = 0.92            # share of the bar's height, 0.2–1
baseline = "center"      # center | bottom
smooth = 0.6             # line, area, ribbon: 0–1
line-width = 2           # line, ribbon: 0.5–6
center-line = "none"     # none | played | full (a line behind the wave)

[colors]                 # a colour or a UI theme token
played = "accent"        # tokens: accent, accent-2, text, text-2, text-3, line, bg, cover
played-2 = "accent-2"    # gradient end / tint for bright sound
rest = "text-3"
rest-opacity = 0.55      # 0–1
glow = "accent"
gradient = "brightness"  # none | horizontal | vertical | brightness
cover = true             # in Now Playing, accent means the cover's colour

[effects]                # all optional; 0 = off
glow = 6                 # px, 0–20
playhead = "glow"        # none | line | dot | glow
bass-pulse = 0.4         # 0–1, bars swell with the bass
sparks = 0.3             # 0–1, particles from loud peaks at the playhead
particle = "dot"         # dot | star | sprite (needs sprite.png)
trail = 0.5              # 0–1, live wave: earlier traces fade out
shimmer = 0.2            # 0–1, a light sweep along the played part
reflection = 0.25        # 0–1, a faint mirror image below

[variants.soft]          # only the differences
name = "Soft"
effects = { glow = 2, sparks = 0 }
```

Colours are `#rgb`, `#rrggbb` (with alpha: `#rrggbbaa`), `rgb()`, `rgba()`, `hsl()` or `hsla()`
with plain numbers, or one of the tokens; nothing else (no `url()`, no `var()`). With tokens, a
wave theme follows the UI theme; in Now Playing, text tokens are white and `accent`/`cover` is the
cover's colour (unless `cover = false`). Pick one per place in Settings → Appearance → Wave bar.

Bundled: **Hearth** (rounded mirrored bars, glowing live line), **Hearth Line** (thin outline),
**Studio** (flat bars), **LED** (level-meter blocks; variant Amber), **Neon Glow** (glowing bars,
ribbon live wave; variant Soft), **Ink** (filled area), **Vinyl Groove** (ribbon on the bottom
edge). Effects move with the music (bass pulse, sparks) or on their own (shimmer, trails); with
the system setting "reduce motion" only the wave, glow and playhead remain, and touch devices get
fewer sparks, shorter trails and a smaller glow. `reflection` applies to waves on the bottom
baseline.
