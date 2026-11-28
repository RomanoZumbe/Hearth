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
| `hearth.visualizers.add({ id, name, create(canvas, feed) })` | a Now Playing view; `create` returns `{ frame(dt, t), resize(w, h), destroy() }`; `feed` has `spectrum()`, `levels()`, `wave()`, `zone()`, `item()` |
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
