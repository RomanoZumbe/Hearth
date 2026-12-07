# Writing plugins

These guides are for people who write Hearth plugins. Installing and managing plugins
(Settings → Plugins, built-in parts, safe mode, Milkdrop) is in [the plugins page](../plugins.md).

A plugin is a folder with a `plugin.toml` and any of:
- a **web part**: an ES module the web app loads in every browser that may use the plugin. It
  adds pages, buttons, Now Playing views, Settings pages and track actions through the `hearth`
  object;
- a **server part**: a WebAssembly module Hearth runs in a sandbox. It gets events and
  schedules, keeps data, talks to the internet hosts it names, controls zones, reads the
  library, steps into actions (hooks), answers its own API routes, and uses USB devices on
  bridges;
- a **database** of its own, with migrations, that can join Hearth's library read-only.

Each thing a plugin may do is a permission that an admin approves when switching it on.

| Guide | What's in it |
|---|---|
| [Getting started](getting-started.md) | a minimal web plugin, then a minimal Rust server part; building, installing |
| [The manifest](manifest.md) | every `plugin.toml` key, the permissions, settings kinds, devices, hooks, routes |
| [The web part](frontend-api.md) | the `hearth` object (API version 1) |
| [The server part](backend.md) | exports, host functions, events, hooks, routes, limits, the Rust SDK |
| [Its database](database.md) | its own SQLite file, migrations, reading Hearth's library |
| [Examples](examples.md) | the plugins in this repository and what each shows |

The plugin API version is **1** (`hearth = 1` in the manifest, `hearth.version` in the web
part). A plugin written for another version is shown as incompatible and not loaded.
