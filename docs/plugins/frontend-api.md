# The web part: the `hearth` object

`web/main.js` (or the module named in `[frontend] entry`) exports `activate(hearth)`, which may
be `async`, and optionally `deactivate()`. `hearth` is the plugin's whole view of the web app;
the app's own internals and page structure are not part of the API and can change.

Everything a plugin registers is removed when it's switched off, when its settings change
(it's then started again), and when the person loses the right to use it. Errors thrown by
`activate` or by any callback are caught: the plugin's part is left out and the error is shown
in Settings → Plugins. A plugin's code runs with the page's rights, like Hearth's own.

## Overview

| | |
|---|---|
| `hearth.version` | `1` |
| `hearth.plugin.id` | the plugin's id |
| `hearth.routes.add(name, opts)` | a page |
| `hearth.slots.add(slot, render)` | content in a fixed place |
| `hearth.visualizers.add(v)` | a Now Playing view or background |
| `hearth.menus.track(item)` | an action on track rows |
| `hearth.settings.values()` / `.tab(opts)` | its settings; its own Settings page (or a section of one of Hearth's) |
| `hearth.events.on(type, fn)` | server events |
| `hearth.messages.on(fn)` | messages from its own server part |
| `hearth.zone()` / `hearth.onZone(fn)` | the selected zone |
| `hearth.audio` | live spectrum and waveform streams |
| `hearth.storage` | small values kept on the server |
| `hearth.api(path, opts)` / `hearth.backend(path, opts)` | Hearth's API; its own routes |
| `hearth.kiosk` | on a bridge's screen: which one |
| `hearth.ui` | the app's helpers, and a focus ring for screens without a pointer |

Every `add`/`on` returns a function that removes what it added.

## Pages

```js
hearth.routes.add("page", { title: "Links", icon: "link", nav: true, render(view, arg) { … } });
```

- The page lives at `#/p/<id>/<name>`; anything after it is `arg` (`#/p/links/page/42` → `"42"`).
- `name` is lowercase letters, digits and dashes.
- `nav: true` adds a link to the nav, after Hearth's own (under More on phones).
- `render(view, arg)` fills `view`, an empty element. It may be `async`.
- `icon` is a name from the app's icon set (`hearth.ui.icon` draws one).

## Slots

```js
hearth.slots.add("album.actions", (ctx) => h("button", { class: "btn small" }, "Rate"));
```

`render(ctx)` returns a node (or nothing) and is called each time the place is drawn.

| Slot | Where | `ctx` |
|---|---|---|
| `player.buttons` | the player bar | `{ zone, item }` |
| `now.actions` | the buttons in Now Playing | `{ zone, item }` |
| `now.panel` | a panel in Now Playing | `{ zone, item }` |
| `now.overlay` | over Now Playing | `{ zone, item }` |
| `album.actions` | an album page's buttons | `{ album, tracks }` |
| `artist.actions` | an artist page's buttons | `{ artist: { id, name }, albums }` |
| `queue.actions` | the queue page's header | `{ zone }` |
| `zone.panel` | the zone panel | `{ zone }` |
| `foryou.rows` | under the rows on **For you** (the start page) | `{}` |
| `correction.actions` | the buttons of a speaker's correction (on its page in Settings → Speakers) | `{ output }` (its id) |
| `sonos.pair.actions` | a Sonos stereo pair's speaker levels (Settings → Sonos) | `{ output }` (the pair's id) |

`item` is what the zone plays (as in the zone's `now_playing`).

## Visualizers

```js
hearth.visualizers.add({
  id: "bars", name: "Bars",
  waveform: false,      // true: wants feed.waveform() (needs audio.waveform)
  background: true,     // also offered as the Now Playing background
  create(canvas, feed, opts) {
    const g = canvas.getContext("2d");
    return {
      frame(dt, t) { const s = feed.spectrum(); /* draw */ },
      resize(w, h) {},
      destroy() {},
    };
  },
});
```

- A visualizer is offered under Display in Now Playing (and for appearance profiles), as
  `<plugin id>:<id>`.
- `create` gets a full-size canvas; the app sizes it (including the device pixel ratio) and
  calls `resize(w, h)`, then `frame(dt, t)` on every animation frame. The canvas and the
  instance survive track changes; `destroy()` runs when another view is picked.
- `opts.mode` is `"view"`, or `"background"` when it runs behind the usual Now Playing view.
  Leave out controls of your own in background mode.

`feed`:

| | Returns |
|---|---|
| `spectrum()` | `{ centers, bands, live }`: band centre frequencies and levels, or `null` |
| `levels()` | per channel RMS and peak in dBFS, or `null` while nothing comes in |
| `wave()` | the zone's waveform overview (as drawn in the seek bar), or `null` |
| `waveform()` | with `waveform: true` and `audio.waveform`: `{ left, right, rate, live }`, where `left`/`right` are `Uint8Array`s of the newest 1024 samples per channel (128 is silence, like a Web Audio analyser's byte time-domain data); else `null` |
| `zone()` / `item()` | the zone and what it plays |

All of it is timed to when the audio is heard on the speakers, not when it was decoded. The
server only sends the waveform while such a view is shown, about 30 times a second.

## Track actions

```js
hearth.menus.track({
  label: "Add to my list", icon: "plus",
  when: (track) => track.duration_ms > 60000,   // optional: show it only on some rows
  run(track) { /* track.id, .title, .artist, .album, .album_id, .duration_ms */ },
});
```

- `run(track)` gets the row's track: `id`, `title`, `artist`, `album`, `album_id`,
  `duration_ms` (only `id` on rows that don't say more).
- `when(track)`, if given, decides per row whether the action shows; a `when` that throws hides
  the action, and the error shows in Settings → Plugins.

## Settings

- `hearth.settings.values()`: the plugin's settings from its manifest, with defaults filled in.
- `hearth.settings.tab({ title, render(box), id, need, group, page })`: the plugin's settings.
  By default a page of its own under **Home and add-ons**. `group` puts the page in another of
  Settings' groups: `"you"`, `"speakers"`, `"listening"`, `"library"`, `"home"` or `"household"`.
  `page` puts it into one of Hearth's own pages as a section instead (its title as the heading),
  e.g. `page: "appearance"`; where that page doesn't show (the person may not see it), it keeps
  a page of its own. Something per speaker belongs on the speaker's page through the
  `correction.actions` slot.
  `render` fills `box`, may be `async`, and is called when the tab opens. `id` (default
  `"main"`) tells several tabs apart; `need` names an ability (e.g. `"settings"`) the person
  must have to see it.

## Events and messages

- `hearth.events.on(type, fn)`: `fn(event)` for each server event of that type (`"*"` for all),
  after the app has handled it. The types are the ones of the web app's WebSocket `/api/ws`:
  `zone_changed`, `scan_finished`, `playlist_changed`, `plugins_changed`, `serial_changed`, …
- `hearth.messages.on(fn)`: `fn(data)` for each message the plugin's own server part sends with
  `message(data)`. Every browser running the plugin gets every message, so put into it whom
  it's for.

## Zone

- `hearth.zone()`: the zone selected in this browser (its state as in `/api/zones`), or `null`.
- `hearth.onZone(fn)`: `fn(zone)` now and whenever the selected zone, its state or what it
  plays changes.

## Live audio

`hearth.audio` is `null` unless the plugin has `audio.spectrum` or `audio.waveform`:

```js
for await (const frame of hearth.audio.spectrum(zone.id)) {
  // { bands, levels, … } about 30 times a second; `break` stops it
}
```

`hearth.audio.waveform(zoneId)` (with `audio.waveform`) gives the same frames with the raw
samples. On the wire this is the WebSocket `/api/zones/{id}/spectrum` (`?pcm=1` for the
waveform: each frame gets `pcm`, base64 of the left then the right block, and `pcm_samples`).

## Storage

`hearth.storage` is `null` unless the plugin has `storage`.

```js
await hearth.storage.user.set("favourites", ["a", "b"]);
const favs = await hearth.storage.user.get("favourites");
```

- `user`: the viewer's own values; `shared`: the plugin's, the same for everyone.
- `get(key)`, `set(key, value)`, `delete(key)`, `keys()`. Values are JSON, at most 64 KB each,
  500 keys per scope. Keys: letters, digits, `.`, `-`, `_`, at most 100.
- Only admins may change shared values, or also users when the manifest says
  `[storage] shared_writes = "user"` ([manifest](manifest.md#storage)); listeners and guests may
  read them.
- The server part sees the same values (`kv::…` with `Scope::Shared` / `Scope::User(id)`).

## API

- `hearth.api(path, opts)`: Hearth's API with the viewer's rights. `path` is below `/api`
  (`"/albums"`); `opts` like `{ method: "POST", body: {…} }`. Returns the parsed JSON, and throws
  with the server's message on errors.
- `hearth.backend(path, opts)`: the plugin's own routes, `/api/plugins/<id>/r/<path>` (see
  [routes](backend.md#routes)).

## Kiosk

`hearth.kiosk` is `{ output, bridge }` on a bridge's screen (the Pi kiosk): the output whose
zone the screen shows, and the bridge. Everywhere else it is `null`.

## UI helpers

| | |
|---|---|
| `h(tag, attrs, ...children)` | builds an element; `on…` attributes are listeners, `class`, `style` (object), `data-…` as usual |
| `icon(name)` | an icon from the app's set |
| `toast(text)` | a short message |
| `modal(…)`, `menu(…)` | the app's dialog and popup menu |
| `render()` | redraw the current page |
| `focus` | a focus ring for screens without a pointer (below) |

`hearth.ui.focus` moves a visible ring through what can be clicked on the page, for a knob or a
remote: `start({ root })`, `move(n)` (± items), `activate()` (a click), `back()` (the previous
page), `stop()`, `active()`, `current()`. One plugin at a time has it; starting takes it over.
Using it counts as using the screen, so a kiosk stays on the page.
