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
| `web/vendor/milkdrop-preset-converter-0.1.2.min.js` | milkdrop-preset-converter 0.1.2, unchanged from npm (converts uploaded `.milk` files in the browser) | MIT, `web/vendor/LICENSE-milkdrop-preset-converter`; it bundles hlslparser-js, milkdrop-eel-parser, milkdrop-preset-utils, lodash and babel-runtime, all MIT |

## Why no preset packs come with it

The well-known packs (for example `butterchurn-presets`) are conversions of presets made by
the Milkdrop community over two decades. The npm package carries an MIT licence for the
collection, but the presets themselves were written by many different authors who mostly
never stated a licence. Hearth only ships what it may clearly redistribute, so it comes with
its own three presets. Admins add more on the plugin's Settings tab (`.milk` or butterchurn
`.json` files) from packs they have chosen to use.

## Updating butterchurn

Download the new version from npm into an empty folder, copy `lib/butterchurn.min.js` here
under its versioned name and update `BUTTERCHURN` in `web/main.js`.
