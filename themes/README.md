# Hearth themes

Every `*.toml` file in this folder is a theme. Hearth reads the folder each time the theme list
is opened, so a new file shows up in **Settings → Appearance** without a restart. The file name
(without `.toml`) is the theme's id.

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

Planned and already accepted (they take effect in later versions): `[surface]` (style solid |
glass | outline | soft, blur, opacity, border, shadow, noise), `[background]` (style plain |
gradient | ambient | image, angle, image, dim), `[cards]` (style plain | glass | floating | wall
| vinyl | spotlight, title, hover, size, cover-radius, reflection) and `[icons]` (set).

Accessibility settings of the device win over themes: reduced motion turns off animations,
reduced transparency turns off see-through surfaces, and higher contrast strengthens text and
borders.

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

The bundled themes use the published palettes of their projects (Catppuccin, Dracula, Gruvbox,
Nord, Solarized, Tokyo Night, One Dark, Rosé Pine, Everforest, Kanagawa).
