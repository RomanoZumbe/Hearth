# Plugins

> **Work in progress.** Plugins can add to the **web app** so far: pages, buttons, Now
> Playing views, Settings tabs, and small values they keep. Server parts (WebAssembly), hooks
> and plugin databases come later (see [`plan/plugins.md`](../plan/plugins.md)).

## Installing a plugin (admins)

1. Put the plugin's folder into the plugins folder (`plugins_dir` in `hearth.toml`, `plugins/`
   by default). The folder must be named like the plugin's id. Or open **Settings → Plugins**
   and **Upload .zip**.
2. In **Settings → Plugins**, switch it on. Hearth asks you to approve what it asks for (for
   example "keep its own data").
3. Choose **who may use it**: admins always, users by default, listeners if you tick them. The
   same choice is in **Settings → Users → Permissions**.

A plugin's **Settings** (in its row) are a form built from what the plugin declares. **Remove**
deletes its files, and its stored values unless you keep them.

An update that asks for more permissions stays switched off until you approve them again.

**Safe mode:** if a plugin breaks the app, open Hearth with `#/?noplugins` at the end of the
address. Plugins stay off in that browser tab, so you can switch the broken one off.

Plugins run in everyone's browser with the same rights as Hearth's own page. Install only
plugins you trust.

## Writing a plugin

A plugin is a folder:

```
links/
  plugin.toml
  web/main.js
```

`plugin.toml`:

```toml
id = "links"                 # lowercase letters, digits, dashes; the folder's name
name = "Links"
version = "1.0.0"
hearth = 1                   # the plugin API version
description = "A page of links"
permissions = ["storage"]

[frontend]
entry = "web/main.js"        # everything the browser loads lives under web/

[settings]
title = { kind = "text", label = "Page title", default = "Links", max = 40 }
count = { kind = "num", label = "How many", min = 1, max = 9, default = 3 }
style = { kind = "choice", options = [["list", "List"], ["grid", "Grid"]], default = "list" }
show  = { kind = "bool", label = "Show it", default = true }
```

Settings kinds: `text` (`max` length, `lines` for a multi-line field), `num` (`min`, `max`),
`bool`, `choice` (`options`: words or `[value, label]` pairs).

`web/main.js` exports `activate(hearth)` (and optionally `deactivate()`):

```js
export function activate(hearth) {
  const { h } = hearth.ui;
  hearth.routes.add("page", { title: "Links", icon: "link", nav: true,
    render: (view) => view.append(h("h1", {}, hearth.settings.values().title)) });
  hearth.slots.add("player.buttons", () => h("a", { class: "icon-btn sm", href: "#/p/links/page" }, hearth.ui.icon("link")));
}
```

### The `hearth` object (API version 1)

| | |
|---|---|
| `hearth.routes.add(name, { title, icon, nav, render(view, arg) })` | a page at `#/p/<id>/<name>[/<arg>]`, with a nav link when `nav` |
| `hearth.slots.add(slot, render(ctx))` | content in `player.buttons`, `now.actions`, `now.panel`, `now.overlay`, `album.actions`, `artist.actions`, `queue.actions`, `zone.panel` |
| `hearth.visualizers.add({ id, name, waveform, create(canvas, feed) })` | a Now Playing view; `create` returns `{ frame(dt, t), resize(w, h), destroy() }`; `feed` has `spectrum()`, `levels()`, `wave()`, `zone()`, `item()`, and `waveform()` (see below) |
| `hearth.audio.spectrum(zoneId)` / `.waveform(zoneId)` | a zone's live analysis as an async iterator of frames (`for await … of`, `break` stops it); needs `audio.spectrum` / `audio.waveform` |
| `hearth.menus.track({ label, icon, run(track) })` | an action on track rows (`track.id`) |
| `hearth.settings.values()` / `hearth.settings.tab({ title, render(box) })` | its settings; its own Settings tab |
| `hearth.storage.user` / `.shared` | `get(key)`, `set(key, value)`, `delete(key)`, `keys()`: JSON values (64 KB each), needs `storage` |
| `hearth.events.on(type, fn)` | server events (`zone_changed`, `scan_finished`, …) |
| `hearth.zone()` / `hearth.onZone(fn)` | the selected zone |
| `hearth.api(path, opts)` | Hearth's API with the viewer's rights |
| `hearth.ui.{ h, icon, toast, modal, menu }` | the app's own helpers |

Everything a plugin adds is removed when it is switched off. A plugin that throws in
`activate` is left out, and its error appears in Settings → Plugins.

The example in [`examples/plugins/links`](../examples/plugins/links) uses all of this.

### The live waveform

A visualizer registered with `waveform: true` by a plugin that has the `audio.waveform`
permission gets the raw waveform of what the zone plays: `feed.waveform()` returns
`{ left, right, rate, live }`, where `left` and `right` are `Uint8Array`s of the newest 1024
samples per channel (128 is silence, the same as a Web Audio analyser's byte time-domain data),
or `null`. The server only sends it while such a view is shown, about 30 times a second, timed
to when the audio is heard on the speakers (not when it was decoded). The same frames come
from `hearth.audio.waveform(zoneId)`.

On the wire this is the spectrum WebSocket `/api/zones/{id}/spectrum?pcm=1`: each frame gets
`pcm` (base64: the left block, then the right block) and `pcm_samples` (1024).

### USB serial devices on bridges

A plugin can use USB serial devices plugged into a bridge (for example an ESP32-based knob with
a screen). It names their USB ids in its manifest and asks for the `devices.serial` permission:

```toml
permissions = ["devices.serial"]

[devices]
serial = ["303a:1001"]   # vendor:product in hex; "303a:*" for any product of a vendor
```

**How it works:**
- **Offering:** once an admin approves the permission and switches the plugin on, every bridge
  offers the matching devices it has. Settings → Plugins lists them under the plugin, with the
  bridge and the port.
- **Using a device:** the plugin opens it, sets the speed and the DTR/RTS lines, and exchanges
  bytes with it. The bridge passes them through unchanged and doesn't know what the device is.
- **Firmware:** an ESP32-based device can get new firmware. The bridge flashes it through the
  chip's boot ROM, and Settings → Plugins shows the progress.
- **When it's available to plugins:** this needs the plugins' server part (WASM, a later phase).
  Until then the server's serial interface exists, but only the test suite uses it.

## Milkdrop

Milkdrop draws Winamp's Milkdrop presets in Now Playing. It comes with Hearth, in
[`plugins/milkdrop`](../plugins/milkdrop), and starts switched off.

**Switching it on.** In Settings → Plugins, switch Milkdrop on. That approves what it asks for:
the live waveform, and storage for presets and favourites. Then open Now Playing, press the
Display button and pick **Milkdrop** as the view. A screen with its own appearance profile
(a Pi kiosk, for example) can use it as its view too, and **F** shows it full window.

**What you see.** butterchurn, a WebGL 2 version of Milkdrop 2, draws the preset with the
zone's waveform. Because the waveform comes from the server timed to the speakers, the picture
follows what you hear, even when the browser isn't playing anything itself. When nothing plays,
the presets keep moving without music. A device without WebGL 2 shows a short note instead.

**Controls.** Over the picture, while Milkdrop is the view:

| | |
|---|---|
| ◀ / ▶, or `[` / `]` | previous / next preset |
| Shuffle, or `\` | a random preset |
| Heart | add the preset to your favourites (per person) |
| Shuffle (second) | presets change by themselves, or stay |
| List | only your favourites |
| Speaker | always start this zone with this preset (for everyone); again to unpin |

**Settings** (Settings → Plugins → Milkdrop): change presets by themselves, seconds per preset,
blend time, random order, and light mode. Light mode draws at half the resolution and half the
frame rate. "Automatic" turns it on for devices with 1 GB of memory or less, such as a Pi 3.

**Presets.** Three presets made for Hearth come with it, plus the Milkdrop community packs
(butterchurn-presets: the base, Extra, Extra2 and MD1 packs), which load in the background
when Milkdrop starts. Switch the community packs off in the plugin's settings ("Include the
Milkdrop community presets"). Add more on the **Milkdrop** tab in
Settings: `.milk` files (Milkdrop 1 and 2), converted in the browser, or butterchurn `.json`
files. Files that can't be used are listed with the reason; the rest are added. Uploaded presets
are kept on the server for everyone, up to a few hundred (each at most 64 KB once converted).
More packs are around the web.

**Licences.** butterchurn 2.6.7, milkdrop-preset-converter 0.1.2 and butterchurn-presets 2.4.7
are MIT and come unchanged in `plugins/milkdrop/web/vendor/` with their licence files. The
community presets were written by many Milkdrop authors; the MIT licence covers the collection.
The three Hearth presets are Hearth's own (MIT).
