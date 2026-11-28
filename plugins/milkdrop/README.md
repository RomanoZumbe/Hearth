# Milkdrop plugin

Winamp's Milkdrop visualizations in Hearth's Now Playing. Drawn by
[butterchurn](https://github.com/jberg/butterchurn) (WebGL 2) and fed with the zone's live
waveform from the server, so the picture follows what the speakers play.

See [docs/plugins.md](../../docs/plugins.md#milkdrop) for how to switch it on and use it.

## What's in here

| Path | What | Licence |
|---|---|---|
| `web/main.js` | the plugin | MIT (Hearth) |
| `web/presets/*.json` | three presets made for Hearth (Ember Tunnel, Northern Lights, Turntable) | MIT (Hearth) |
| `web/vendor/butterchurn-2.6.7.min.js` | butterchurn 2.6.7, unchanged from npm | MIT, `web/vendor/LICENSE-butterchurn` |
| `web/vendor/presets/*.min.js` | butterchurn-presets 2.4.7 (base, Extra, Extra2, MD1), unchanged from npm | MIT for the collection, `web/vendor/presets/LICENSE-butterchurn-presets`; presets by many Milkdrop authors |
| `web/vendor/milkdrop-preset-converter-0.1.2.min.js` | milkdrop-preset-converter 0.1.2, unchanged from npm (converts uploaded `.milk` files in the browser) | MIT, `web/vendor/LICENSE-milkdrop-preset-converter`; it bundles hlslparser-js, milkdrop-eel-parser, milkdrop-preset-utils, lodash and babel-runtime, all MIT |

## The community presets

The Milkdrop community packs come with the plugin and are on by default (setting "Include the
Milkdrop community presets"): `web/vendor/presets/` holds butterchurn-presets 2.4.7 (the base,
Extra, Extra2 and MD1 packs), unchanged, with its licence file. The npm package is MIT for the
collection; the presets themselves were written by many Milkdrop authors over two decades. They
load in the background when Milkdrop starts. Admins can still add more on the plugin's Settings
tab (`.milk` or butterchurn JSON).

## Updating butterchurn

Download the new version from npm into an empty folder, copy `lib/butterchurn.min.js` here
under its versioned name and update `BUTTERCHURN` in `web/main.js`.
