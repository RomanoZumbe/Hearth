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

Values may be hex colours, `rgb()`/`rgba()`/`hsl()` or CSS colour names. Anything else is
rejected so a theme can't inject other CSS. Unknown keys are ignored, and missing optional keys
are derived from the required ones.

The bundled themes use the published palettes of their projects (Catppuccin, Dracula, Gruvbox,
Nord, Solarized, Tokyo Night, One Dark, Rosé Pine, Everforest, Kanagawa).
