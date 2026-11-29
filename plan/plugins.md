# Plan: Plugins

Status: **all phases done** (2026-11-29; phase 5 finished with hooks and routes, phase 6 plugin databases, phase 7 built-in plugins, phase 8 the author guides)

## Context
You want to add functionality to Hearth as plugins:

- **Frontend:** new pages with nav links, buttons in the player bar, things in Now Playing and
  elsewhere. One plugin you want is a player for **old Winamp visualizations** (Milkdrop
  presets).
- **Backend:** event hooks, new features, scheduled jobs, new API routes.
- **Database:** plugins store their own data and read Hearth's existing data.

We also check which existing features would make sense as plugins.

**Your decisions (2026-11-28):**
- **Backend plugins run as WebAssembly** inside the server, in a sandbox. They get only the
  permissions they declare and an admin approved.
- **Installing:** admins only, by putting a plugin into the plugins folder or uploading a
  `.zip` in Settings → Plugins. No online catalogue for now.
- **Existing features** become **built-in plugins**: they stay compiled into Hearth but
  register through the same extension points, so they can be switched off. They are not
  rewritten as WASM or JS packages.

**Already in place:**
- **Web app:** one module (`web/app.js`, ~10k lines). Its views are a fixed map in
  `render()`, the nav is fixed in `index.html`, and Now Playing and the player bar are built
  by `renderNow` and `renderPlayer`. Small helpers are `h()`, `icon()`, `api()`, toasts and
  modals. There are no extension points yet: phase 1 adds them.
- **Visualizations:**
  - the VU meter (`web/vu.js`) and the wave displays (`web/wave.js`) are drawn on a canvas;
  - the server's live analysis (`src/analyzer.rs`, WS `/api/zones/{id}/spectrum`) sends
    spectrum bands and levels about 30 times a second, timed to when the audio is heard;
  - there is no waveform (PCM) feed yet, and Milkdrop needs one.
- **Events:** `src/events.rs` has a typed `Event` enum on a tokio broadcast channel, pushed to
  browsers over `/api/ws`. Plugins can subscribe to it the same way.
- **Database:** SQLite (rusqlite) with schema upgrades in `src/library/mod.rs`, and a
  settings/kv store (`src/settings.rs`).
- **Extensible already:** UI and wave themes are *data-only* TOML files checked against a
  schema (`src/themefile.rs`). Streaming services sit behind a `Provider` trait
  (`src/services/mod.rs`).
- **Users and permissions** (`src/users.rs`, `src/permissions.rs`): roles and a permission
  matrix. Plugin pages and routes plug into it.

## Design

### A plugin package
A folder or `.zip` with a manifest. Everything except the manifest is optional:

```
milkdrop/
  plugin.toml          # manifest
  web/main.js          # frontend entry (ES module), plus its assets
  plugin.wasm          # backend
  migrations/001.sql   # its own database tables
```

```toml
id = "milkdrop"                 # [a-z0-9-], unique
name = "Milkdrop visualizations"
version = "1.0.0"
hearth = 1                      # plugin API version it was written for
description = "Plays Winamp Milkdrop presets in Now Playing"
permissions = ["audio.waveform", "storage"]
[frontend]
entry = "web/main.js"
[backend]
wasm = "plugin.wasm"
hosts = ["api.listenbrainz.org"]          # outbound HTTP allowed only here
[settings]                                # typed like theme files: an admin form is built from it
preset_seconds = { kind = "num", min = 5, max = 300, default = 30, label = "Seconds per preset" }
```

- **Where plugins live:**
  - `plugins_dir` in `hearth.toml`, default `plugins/`;
  - uploads are unpacked there;
  - built-in plugins have no folder.
- **State:** what is installed, enabled, which permissions were approved, and settings values
  are kept in the database (`plugins` table).
- **Updates:** a new version that asks for more permissions stays disabled until an admin
  approves them.
- **Compatibility:** `hearth = N` must be an API version the server supports. Otherwise the
  plugin is shown as incompatible and not loaded.

### Permissions
Declared in the manifest and approved by an admin on install. Hearth enforces them in the
host functions, so a WASM plugin can't reach anything else.

| Permission | Allows |
|---|---|
| `storage` | its own database and key–value store |
| `library.read` | reading artists, albums, tracks, tags, playlists, favourites (API and read-only SQL) |
| `history.read` | reading the listening history (`plays`) |
| `library.write` | editing metadata, tags, playlists through Hearth's normal functions |
| `zones.read` / `zones.control` | seeing zones / play, pause, skip, queue, volume |
| `audio.spectrum` / `audio.waveform` | the live analysis feeds of a zone |
| `events` | receiving server events |
| `hooks` | synchronous hooks that may change or veto actions |
| `http` | outbound HTTP to the hosts in `[backend] hosts` |
| `notify` | toasts and notifications to users |
| `audio.capture` | recording from an input (e.g. a measurement mic on a bridge), only while the plugin's own wizard runs |
| `outputs.test_signal` | playing test signals (sweeps, pink noise) on an output, always under Hearth's hard volume cap, which is enforced in the core |

Users, sessions, passwords, credentials and settings are never readable by plugins.

### Frontend API
A plugin's `web/main.js` exports `activate(hearth)`.
- **Loading:** after login, the web app loads the entries of the enabled plugins with
  `import()` from `/plugins/<id>/web/...`.
- **The `hearth` object is the stable, versioned API.** Plugins must not reach into app.js
  internals or depend on its DOM structure.

| API | What it does |
|---|---|
| `hearth.routes.add(name, { title, icon, nav, render(view, arg) })` | a new page at `#/p/<id>/<name>`, optionally with a nav link |
| `hearth.slots.add(slot, render)` | content in a fixed place (see slots below) |
| `hearth.visualizers.add({ id, name, create(canvas, feed) })` | a visualization choosable in Now Playing, next to the VU meter and waves |
| `hearth.audio.spectrum(zone)` / `.waveform(zone)` | live feeds (async iterators), timed to what is heard |
| `hearth.events.on(type, fn)` | server events (the same ones `/api/ws` carries) |
| `hearth.api(path, opts)` | Hearth's API with the viewer's own rights |
| `hearth.backend(path, opts)` | the plugin's own backend routes |
| `hearth.zone()` / `hearth.onZone(fn)` | the selected zone |
| `hearth.settings()` | the plugin's settings (read) |
| `hearth.storage.user` / `.shared` | small JSON values per user / shared (works without a backend) |
| `hearth.ui.{h, icon, toast, modal, menu}` | the app's own helpers, so plugins look native |

- **Slots, a fixed list:**
  - `player.buttons`: the bottom bar;
  - `now.actions`, `now.panel` and `now.overlay`: Now Playing;
  - `album.actions` and `artist.actions`;
  - `track.menu`: the track context menu;
  - `queue.actions`;
  - `zone.panel`;
  - `settings.tab`: the plugin's own settings page, besides the generated form;
  - `nav`.
- **Trust:** frontend plugin code runs with the page's rights, the same as Hearth's own code,
  because a browser can't sandbox a module inside the page. That is why only admins install
  plugins and approve them.
  - A plugin page can choose to run in a sandboxed `<iframe>`, talking to the `hearth` object
    by `postMessage`. This is meant for untrusted or heavy pages.
- **Safe mode:** `#/?noplugins` loads the app without plugins, so a broken plugin can always be
  switched off. A plugin that throws in `activate` is skipped, and Settings → Plugins shows
  the error.
- **Removal:** what a plugin added (routes, slot content, visualizers, event handlers) is
  removed when it is disabled. No reload is needed.

### Backend (WebAssembly)
- **Runtime: Extism** (BSD-3) on wasmtime.
  - Plugins can be written in Rust, Go, AssemblyScript, Zig, C#, JS or Python (Extism PDKs).
  - Extism has host functions, memory limits, timeouts and allowed HTTP hosts built in, and it
    runs on arm64 (the Pi).
  - It is behind a `plugins` Cargo feature, on by default. Compiled modules are cached on disk,
    so starting a Pi stays quick.
- **What a plugin exports (all optional):**
  - `init`;
  - `on_event(json)`: asynchronous; delivered in order per plugin, through a bounded queue
    that drops and counts events on lag;
  - `hook_<name>(json) -> json`;
  - `http(request) -> response`;
  - `tick(name)`: for schedules declared at init.
- **Host functions** (each checked against the approved permissions):
  - `log`;
  - `settings_get`;
  - `kv_get` / `kv_set`;
  - `db_exec` / `db_query`;
  - `library_query`: search syntax as in the app → JSON;
  - `library_get`;
  - `zones_list` / `zone_command`;
  - `notify`;
  - `schedule(every | cron)`;
  - `http_request`: Extism's allowed hosts.
- **Hooks:** synchronous, with a time limit (default 200 ms) and a fuel limit. A hook that
  fails or runs out of time is skipped, so the action goes ahead as if the plugin weren't
  there, and the failure is logged. The first set:
  - `queue_add`: change or veto items before they are queued;
  - `track_start` / `track_end`: can't veto;
  - `import`: change a draft's metadata before it is filed;
  - `scan_track`: add tags after a file is read;
  - `search`: add results from the plugin's own sources.
- **Routes:**
  - `/api/plugins/<id>/...` goes to the plugin's `http` export.
  - The core checks the login first. The manifest says which role a route needs (default:
    any logged-in user). The plugin is told the user's id and role.
- **Faults:** a plugin that crashes (traps) three times within ten minutes is disabled, with
  its last error shown in Settings → Plugins. Memory per plugin is capped (default 64 MB).

### Database
- **Its own database:** every plugin with `storage` gets its own SQLite file
  (`<data>/plugins/<id>.db`).
  - Hearth runs the plugin's `migrations/NNN.sql` in order and records how far it got.
  - The plugin uses this file through `db_exec`/`db_query`.
  - A separate file keeps plugins from touching Hearth's tables and makes uninstalling clean.
- **Hearth's data:**
  - With `library.read` / `history.read`, Hearth's database is attached **read-only**
    (`mode=ro`) to the plugin's connection as schema `hearth`.
  - A SQLite **authorizer** (rusqlite `hooks` feature) allows only `SELECT` on a whitelist of
    tables and columns: artists, albums, tracks, track_artists, tags, playlists,
    playlist_tracks, favorites, plays, origins.
  - Users, sessions, settings, kv and credentials are refused.
  - So a plugin can join its own tables with Hearth's, e.g. its own ratings with tracks.
- **Writing Hearth's data** goes only through host functions (`library.write`), so metadata
  write-back, events and permissions stay correct.
- **Frontend-only plugins:** they store small JSON values through
  `/api/plugins/<id>/storage/{user|shared}/<key>`, which is kept in Hearth's database. They
  need no WASM.
- **Uninstalling** asks whether to keep the plugin's data. Disabling always keeps it.

### Audio processing stages and importers (added 2026-11-28)
- **The per-output DSP chain** (room correction plan, phases 1–2) has **stage slots**:
  - content EQ → headroom → *correction stages* → *speaker setup* → clip detection;
  - built-in stages are Rust and register in a stage registry: parametric EQ, FIR, crossover,
    level, delay, polarity;
  - each stage reports its latency, so group sync counts it.
- **WASM stages are not in this plan.** If wanted later, they'd get an `audio.process`
  permission with a per-block time budget. A stage that misses its budget would be bypassed,
  never allowed to stall the audio.
- **Importers:** a small registry of file importers (filters, impulse responses). The room
  correction plugin registers REW, Equalizer APO, AutoEQ and FIR `.cfg`. Other plugins can add
  formats.

### Settings → Plugins (admins)
- **The list:** installed plugins, built-in ones included, each with its version, an on/off
  switch, its permissions and the last error.
- **Install and update:**
  - **Upload `.zip`** shows the manifest and asks to approve the permissions.
  - The zip is checked: size limit, no paths outside its folder, the manifest is valid.
- **Per plugin:**
  - a generated settings form (typed like theme files), plus the plugin's own `settings.tab`
    if it has one;
  - its log (the last lines from `log`);
  - Remove.
- **Roles:**
  - Each plugin page or route can be allowed per role in Users → Permissions. The matrix gets a
    `plugin:<id>` row.
  - Listeners see plugin pages only when allowed.

### The Milkdrop plugin (Winamp visualizations)
- **Renderer:** butterchurn (MIT), a WebGL implementation of Milkdrop 2, running in a
  Now Playing visualizer. Full window with `F`, and it works in the Pi kiosk where WebGL is
  available.
- **Audio:** butterchurn normally reads a Web Audio analyser. Hearth's browser usually doesn't
  play the audio itself, so the plugin feeds butterchurn's `audioLevels` from the new server
  waveform feed. The feed is timed to when the audio is heard, so the visuals follow the
  speakers.
- **Presets:**
  - It ships butterchurn's converted preset pack.
  - Admins upload `.milk` files or packs on its settings page, saved in the plugin's storage.
    They are converted to butterchurn's format in the browser (milkdrop-preset-converter,
    MIT). The licence and how well it works get checked in that phase; presets that fail are
    listed, not fatal.
- **Viewer controls:** next/previous/random preset, auto-change every N seconds (with a blend),
  favourites per user, and a preset per zone.
- **Light mode:** Pi 3 / `deviceMemory ≤ 1` gets a lower resolution and frame rate.
- **Later, not in this plan:** classic Winamp AVS presets via webvs (MIT), which supports only
  part of AVS. That can be a second plugin.

### Existing features as built-in plugins
Built-in plugins register through the same frontend registries and backend extension points,
and can be switched off in Settings → Plugins. Switching one off hides its pages, buttons and
settings and stops its background work. Its data stays.

| Feature | Built-in plugin? | Why |
|---|---|---|
| VU meter (`vu.js`), wave displays (`wave.js`) | **yes**, visualizers | they fit the visualizer registry exactly, and they test it with Milkdrop |
| Party mode (`party.rs`) | **yes** | optional zone behaviour, hooks into queue_add |
| Alarms (`alarms.rs`) | **yes** | a self-contained page and scheduler |
| Listening reports / stats (`library/reports.rs`) | **yes** | a page over history, nothing depends on it |
| For You (`library/foryou.rs`) | **yes** | a page plus suggestions |
| Recognition: AcoustID, now-playing of inputs (`acoustid.rs`, `recognize.rs`) | **yes** | optional online service with its own key |
| MusicBrainz fill, genre lookup, artist info (`mbfill.rs`, `genres.rs`, `info.rs`) | **yes**, metadata sources | online lookups; some users want none |
| Streaming services: TIDAL, Spotify, radio (`services/`) | **yes**, providers | already behind the `Provider` trait, one plugin each |
| Outputs: Cast, Sonos/UPnP, MPD, Snapcast (`cast.rs`, `upnp.rs`, `mpd.rs`, `snapcast.rs`) | **yes**, output types | switching off discovery of kinds you don't own saves work and noise |
| Recording, CD ripping, Review (`recorder.rs`, `ripper.rs`, `drafts.rs`) | **yes**, one plugin | a separate workflow; Review stays as the shared inbox |
| Room correction: measuring, targets, importing (see `plan/roomcorrection.md`) | **yes** | an optional tool you use now and then; the DSP chain it configures stays core |
| Kiosk mode | no | part of the web app and the Pi image |
| Library, search, zones, queue, playback, bridges, users, themes, settings | **no, core** | everything else builds on them |

- **Themes stay data-only files**, which is safer than code.
- **Theme packs:** a plugin may contain `themes/` and `waves/` folders, which are installed
  like uploaded theme files.

## Phases (each committed when you say so)

0. **Housekeeping.** Save this plan as `plan/plugins.md`.

1. **Frontend extension points (no plugins yet).**
   - Registries in the web app: routes and the nav built from them, slots, visualizers,
     settings tabs, track menu items.
   - `render()`, the nav, `renderPlayer`, `renderNow`, album/artist pages and the track menu
     use the registries.
   - The VU meter and the waves move into the visualizer registry, as the first built-ins.
   - The `hearth` API object is defined (version 1) and documented in code.
   - **Tests:** all existing UI suites unchanged and passing; a new jsdom suite registers a
     test route, slot content and a visualizer, and removes them.

   **Done, as built:**
   - **Registries** in `web/plugins.js`: routes, slots, visualizers, settings tabs, track menu
     items, event and zone listeners, all tagged with their owner. `removeOwner` takes
     everything of a plugin away at once. Errors are kept per owner and never break a page.
   - **The `hearth` object v1:** `routes.add`, `slots.add`, `visualizers.add`,
     `menus.track({ label, icon, run })`, `settings.tab({ title, render })`, `events.on`,
     `zone`/`onZone`, `api`, `backend`, `ui`, plus `settings.values()` and `storage` from
     phase 2. Track menu items and Settings tabs have their own calls instead of the
     `track.menu` and `settings.tab` slots, because they need a label or title.
   - **In the app:**
     - plugin pages live at `#/p/<plugin>/<name>/<rest>`;
     - their nav links come after the app's own (under More on phones);
     - slots sit in the player bar, Now Playing (actions, panel, overlay), the album and artist
       actions, the queue head and the zone panel (the selected zone);
     - track rows get plugin actions, which read the track id from the row when clicked.
   - **Visualizers:** Now Playing's views come from the registry. "Now Playing" and the VU
     meter are the built-in entries. A plugin's view gets a canvas filling the view and a
     feed (spectrum, levels, live wave, zone, item); its instance survives track changes.
     Appearance profiles accept `plugin:view` ids.
   - **Decision:** the wave displays stay wave themes. They are seek-bar looks, not Now
     Playing views, so they didn't move into the visualizer registry.
   - **Tests:** `pluginpointsgui` (jsdom) registers a page, slots, a menu item, a tab, a
     visualizer and an event handler, then removes them; a plugin that throws, and a throwing
     slot. The existing UI suites run unchanged.

2. **Plugin packages and Settings → Plugins (frontend plugins).**
   - `plugin.toml` parsing and checks, `plugins_dir`, the `plugins` table, enable/disable.
   - Zip upload with permission approval; plugin files served at `/plugins/<id>/`.
   - The loader in the web app, safe mode, errors shown.
   - Per-user and shared storage for frontend-only plugins, and the generated settings form.
   - Plugin pages in the permission matrix.
   - Example: `examples/plugins/links` (a page of links and a player bar button).
   - **Tests:** API suite (install, bad zips, permissions, storage, roles) and UI suite
     (the example plugin appears, is disabled, safe mode).

   **Done, as built:**
   - **Server** (`src/plugins.rs`):
     - manifests are checked: id, version, API version, known permissions, a frontend entry
       under `web/`, backend fields, typed settings `text`/`num`/`bool`/`choice` in file order;
     - `plugins_dir` (default `plugins/`) holds one folder per plugin, named by its id;
     - the `plugins` and `plugin_storage` tables;
     - `/api/plugins` (admins: list, upload, change, remove) and `/api/plugins/active` (what
       the viewer runs);
     - files are served from `web/` at `/plugins/<id>/…`, only while the plugin is on;
     - the `plugins_changed` event.
   - **Zips:** read by a small reader (stored and deflated entries, using `flate2`, which was
     already a dependency of dependencies). No zip64, no encryption, no links, no paths
     outside the plugin, at most 30 MB zipped and 60 MB unpacked. A zipped folder is
     unwrapped. An update that asks for more permissions is switched off until they are
     approved.
   - **Web app:**
     - the loader imports each active plugin's entry (with `?v=<version>`) and reloads on
       `plugins_changed`;
     - safe mode with `#/?noplugins` or `?noplugins`, kept for the browser tab;
     - Settings → Plugins (admins): switch on with an approval dialog, who may use it, the
       generated settings form, upload, remove (keeping or deleting its data);
     - Users → Permissions shows a row per plugin.
   - **Storage:** JSON values of up to 64 KB, 500 keys per scope.
     - **Your own values:** people who are logged in (and everyone before there are users);
       guests and devices have none.
     - **Shared values:** everyone allowed to use the plugin can read them; only users and
       admins can change them.
   - **Decision:** who may use a plugin is kept per plugin. Users are allowed by default,
     listeners and guests not; admins always are. This is kept in the `plugins` table rather
     than as new abilities in the permission matrix, so the matrix's stored format didn't
     change.
   - **Example:** `examples/plugins/links`: a page of links from its settings with a nav
     link, a player bar button, a track action, and per-person storage.
   - **Tests:** unit tests (manifests, zips, install/approve/store); `plugins` (API: install,
     bad zips, approval, files, storage, roles, removal); `pluginsgui` and `pluginsafegui`
     (UI). `docs/plugins.md` is a first guide.

3. **Waveform feed and the Milkdrop plugin.**
   - The analyzer sends a downsampled waveform (e.g. 576 samples per channel, as Winamp did)
     alongside the spectrum, only while someone watches, timed to when it is heard.
   - `hearth.audio.waveform`.
   - `plugins/milkdrop` (shipped with Hearth, off by default): butterchurn, preset packs,
     `.milk` upload and conversion, controls, favourites, kiosk/full-window, light mode.
   - **Tests:** a unit test of the feed's framing; a UI test with jsdom that stubs WebGL
     (the plugin loads, gets frames, changes presets). Rendering itself is checked by
     screenshot in a real headless browser where available.

   **Done, as built:**
   - **The waveform feed** (`src/analyzer.rs`, `src/api.rs`):
     - `/api/zones/{id}/spectrum?pcm=1` adds `pcm` to each frame: base64 of the newest
       **1024** samples per channel, left block then right, as bytes with 128 as silence.
       That is what butterchurn reads (its analyser's `fftSize`), so it gets exactly what a
       Web Audio analyser would give it. The plan's "576 samples" was Winamp's own size.
     - The stereo samples are kept only while a `?pcm=1` listener is connected
       (`listen_pcm`); other spectrum clients get the same small frames as before.
     - The frames are timed to when the audio is heard, like the spectrum.
   - **The web app** (`web/app.js`, `web/plugins.js`):
     - `visualizers.add({ …, waveform: true })` makes the app connect with `?pcm=1` while that
       view is shown;
     - `feed.waveform()` returns `{ left, right, rate, live }`;
     - `hearth.audio.spectrum(zoneId)` / `.waveform(zoneId)` are async iterators.
     - Both are only for plugins with the `audio.spectrum` / `audio.waveform` permission.
   - **`plugins/milkdrop`:** it comes with Hearth, sits in the default plugins folder, and is
     off until an admin switches it on.
     - **Libraries:** butterchurn 2.6.7 and milkdrop-preset-converter 0.1.2, both MIT,
       vendored unchanged with their licences. butterchurn gets a stand-in AudioContext that
       only knows the sample rate, so nothing plays or records in the browser.
     - **Controls** (over the view): previous, next, random (also `[`, `]`, `\`); favourites
       per person; changing by itself on or off; favourites only; a preset pinned to the zone
       (shared).
     - **Settings:** seconds per preset, blend, random order, light mode (half resolution and
       half the frame rate; automatic for `deviceMemory ≤ 1`).
     - **Uploads:** Settings → Milkdrop converts `.milk` in the browser and keeps `.json`
       presets in the plugin's shared storage, with an index and hashed keys, because keys
       allow only letters, digits and `.-_`. Files that fail are listed.
     - **No WebGL 2:** the view says so instead.
     - **Docs:** `docs/plugins.md` (Milkdrop and the live waveform).
   - **Presets and licences, as found:**
     - butterchurn, butterchurn-presets and milkdrop-preset-converter (with everything it
       bundles: hlslparser-js, milkdrop-eel-parser, milkdrop-preset-utils, lodash,
       babel-runtime) are all MIT.
     - The *presets* in butterchurn-presets were written by many Milkdrop authors over the
       years, and mostly carry no licence of their own. The MIT file covers the collection,
       not clearly each author's work.
     - At first no community presets were shipped. **You decided on 2026-11-28 to ship the
       community pack by default:** butterchurn-presets 2.4.7 (base, Extra, Extra2, MD1),
       vendored unchanged with its licence. It loads in the background, and a setting
       ("Include the Milkdrop community presets", on by default) can switch it off.
   - **Tests:**
     - **Unit:** `analyzer::pcm_frames_only_when_asked_left_then_right` covers no pcm without a
       pcm listener, the left and right blocks, mono copied, and small frames again after.
     - **`milkdropgui` (jsdom, WebGL and butterchurn stubbed, the real converter):**
       - the plugin's helpers;
       - approve, switch on and load;
       - Milkdrop as a view, with the `?pcm=1` socket and real waveform frames reaching
         butterchurn (1024 samples, not silent);
       - preset changes by button, key, random and timer;
       - favourite and pin in storage;
       - the zone's pinned preset on reopening;
       - uploads (a `.milk` converted, a `.json` kept, broken files listed) and removal;
       - the note without WebGL 2;
       - switching off removes the view and the `pcm` socket.
     - **Not checked:** rendering itself. No headless browser with WebGL is installed here,
       and none was added. Check it on a real screen.

4. **WASM runtime.**
   - Extism in the server (`plugins` feature): loading, the module cache, memory and time
     limits, the fault counter, `init`, `on_event`.
   - Host functions `log`, `settings_get`, `kv_*`, `schedule`, `http_request` (allowed
     hosts), `notify`.
   - A crate `crates/hearth-plugin` (Rust PDK: types for events, requests and host calls).
   - Example: `examples/plugins/listenbrainz`, which submits plays to ListenBrainz from
     `track_end` events with a per-user token setting.
   - **Tests:** test plugins built to `wasm32-unknown-unknown` in the test container:
     events arrive, limits trip, a crashing plugin is disabled, outbound HTTP to a host not
     listed is refused (against a local fake server).

   **Done, as built (2026-11-28):**
   - **Runtime** (`src/wasmhost.rs`, Cargo feature `plugins`, on by default): Extism 1.41 on
     wasmtime 49.
     - One thread per backend with its own instance, started for plugins that are on with a
       `[backend] wasm` module, restarted when the module, permissions or settings change
       (`Plugins::backends` fingerprint), stopped when switched off or removed.
     - Exports `init`, `on_event` (needs `events`), `tick(name)`; all optional.
     - Events: a bounded queue of 256 per backend, in order; when full, new events are dropped
       and counted (shown in Settings → Plugins).
     - Limits: 5 s per call (Extism timeout), 64 MB memory. A failed call (trap, timeout, out of
       memory, a failed start) throws the instance away and starts afresh (`init` again); the
       third failure within 10 minutes switches the plugin off, with the error kept
       (`backend_error` column) and shown until it is switched on again.
     - Compiled modules are cached on disk (`plugin-cache/` next to the database, a wasmtime
       cache config written there).
   - **Host functions** (namespace `extism:host/user`, strings in and out): `hearth_log`,
     `hearth_settings`, `hearth_kv_get` / `hearth_kv_set` (`storage`; scopes `shared` and
     `u:<id>`, the same table and limits as the web part's storage), `hearth_schedule`
     (`every:<s>`, `cron:<m h dom mon dow>` with a small cron parser, `off`; 20 per backend),
     `hearth_notify` (`notify`; a new `plugin_notice` event the web app shows as a toast), and
     `hearth_http` (`http`).
     - **Decision:** HTTP is Hearth's own host function (ureq, already a dependency), not
       Extism's `http_request`: Extism's traps the plugin on a host that isn't allowed, so a
       refused request would count as a failure and could switch the plugin off. Ours answers an
       error instead, matches hosts exactly or `*.domain`, follows no redirects, and limits a
       response to 10 s and 4 MB. Extism's filesystem and HTTP features are left out.
     - Missing permissions answer `error: …` (the SDK turns that into an `Err`) instead of
       trapping.
     - Phase 5's zone/library access and the device functions (`devices.serial`, knob plan) go
       into `host_functions` the same way.
   - **New events** for plugins (also on `/api/ws`): `play_started` / `play_ended` from the
     play tracker (`crate::plays::play_info`: title, artist, album, ids, length, zone, whose
     play and who listened along, start; `play_ended` adds `ended`, `heard_ms`, `counted`), and
     `plugin_notice`.
   - **Settings → Plugins** shows a backend's state (running, events, calls, dropped), its log
     (last 50 lines: its own lines, HTTP refusals, errors) and its last error. A panic's message
     reaches the log (the SDK installs a panic hook).
   - **SDK:** `crates/hearth-plugin` (extism-pdk 1.4): `info`/`warn`/`error`, `settings()`,
     `kv::{get, set, remove}` with `Scope::{Shared, User(id)}`, `every`/`cron`/`unschedule`,
     `notify`, `http::{get, post_json, request}`, typed `Event` (plays, zone changes, scans,
     playlists, `Other`) and `Play`. Not part of the server's workspace (`exclude`).
   - **Building plugins:** `tools/build_wasm_plugins.sh` compiles in Docker (`tools/wasm/`,
     Debian trixie + Rust 1.98.1 with `wasm32-unknown-unknown`); nothing is installed on the
     host. The built `plugin.wasm` files are not committed (`.gitignore`); the test suite builds
     them.
   - **Example:** `examples/plugins/listenbrainz`: counted plays submitted with the token of the
     person whose play it was (their own stored value "token", entered on the plugin's Settings
     tab), or the admin's token setting for plays without a person; "playing now"; radio
     optional; failed submissions kept per person (at most 100) and sent again every 10 minutes
     as an import. (The plan said `track_end` events; they are called `play_ended`.)
   - **Tests:** unit tests (cron expressions, schedule specs, scopes and keys, host matching,
     short errors); the `wasmplugins` suite (only where Docker works, like `layoutshots`)
     builds the test plugin (`tests/plugins/wasmtest`) and the example, and checks init, ticks,
     events with plays, restarts on settings, HTTP allowed and refused (never reached), refusals
     not counted as failures, notifications, a call stopped after 5 s, too much memory, three
     traps switching it off with the error and the panic message in the log, a trapping `init`,
     switching on again, and ListenBrainz against `tests/fakes/fake_http.py` (listens with
     token and metadata, playing now, the count, a failed submission kept).
     - **Run:** `wasmplugins` (32 checks), `plugins` (45) and `pluginsgui` (16) and the unit
       tests (186) pass. No full `tests/run.sh` for this phase: you asked to skip it until the
       plugin system and the knob plugin work end to end.
     - **Not tested:** dropped events (the queue overflowing) and the retry tick of the
       ListenBrainz example (10 minutes); per-person tokens are only tested through the
       admin's token (the test server has no users).
   - **Licences:** Extism and its crates BSD-3-Clause, wasmtime/cranelift Apache-2.0 WITH
     LLVM-exception, the rest MIT/Apache; nothing GPL in the build. (wasmtime's default
     features would pull in `ittapi`, GPL-2.0 OR BSD-3; they are left out.)
   - **Size and build time** (2026-11-28, this machine, busy with other test runs):
     - x86-64 server, stripped: 25.9 MB without the feature, 43.8 MB with it (+17.8 MB).
     - arm64 server, stripped (`tools/build_arm64.sh`, which works with the feature): 36.8 MB,
       against 21.6 MB for the current arm64 build without it (+15 MB). The bridge is
       unchanged (2.8 MB).
     - A clean release build without the feature took 4 min 6 s; building wasmtime/cranelift
       and the server after switching the feature on took 8 min 28 s; a clean arm64 cross-build
       with it took 6 min 54 s.
     - A Hearth without plugin backends: `cargo build --release --no-default-features`
       (plugins then still install and run their web part).

5. **Hooks, routes and control.**
   - The hooks `queue_add`, `track_start`/`track_end`, `import`, `scan_track` and `search`,
     with time limits and fail-open.
   - Plugin routes `/api/plugins/<id>/…` with role checks.
   - Host functions `library_query`, `library_get`, `zones_list`, `zone_command`
     (`zones.control`; never volume changes from tests).
   - **Tests:**
     - a hook vetoes and changes queue items;
     - a slow hook is skipped;
     - routes respect roles;
     - zone commands only on the fake devices.
   - **Done, as built (2026-11-28, the parts the knob plugin needs; fast-tracked):**
     - **Through Hearth's own API.** Zone and library calls are internal requests through the
       API router (`changelog::call`) as a device principal "plugin <id>", so permissions,
       zone limits, party mode and the Spotify takeover apply exactly as for the web app.
     - **Host functions** (`src/wasmhost.rs`):
       - `hearth_get(path)`: GETs from an allowlist (`READ_PATHS`): zones, outputs, inputs,
         bridges (`zones.read`); albums, artists, tracks, search, query, playlists, favourites,
         radio, tags, For you (`library.read`). Anything else is refused.
       - `hearth_zone(zone, what, body)` (`zones.control`): POST to `control`, `queue`,
         `radio`, `input` or `url` of a zone.
       - `hearth_cover` (`library.read`): an album's cover cropped square and scaled
         (≤ 400 px) as RGB565 or RGB888; decoded server-side with the `image` crate (JPEG and
         PNG only, MIT/Apache, part of the `plugins` feature).
       - `hearth_levels(zone)` (`audio.spectrum`): the zone's live levels pushed to the export
         `on_levels` (~30/s, one feed per backend, dropped when the backend is busy).
       - `hearth_serial_devices/open/write/set/close/flash/flash_status` (`devices.serial`):
         knob phase 3's interface, scoped to the plugin. What a port receives is pushed to
         the export `on_serial` by a reader thread per port.
     - **Pushed calls** share the backend's queue with events (`Job::Call`), so a backend
       handles one thing at a time. Ports and level feeds end with the instance (a failure,
       a restart, the plugin switched off).
     - **SDK** (`crates/hearth-plugin`): `get`, `zones::{list, post, control}`,
       `cover_rgb565`, `follow_levels`/`levels`, `serial::*`, `b64`.
     - **Deferred then:** the synchronous hooks and plugin HTTP routes (done below).
     - **Tests:** `wasmplugins` checks every new call is refused without its permission (not
       a trap) and that paths outside the allowlist are refused; the knob plugin's suite
       (`knob`) exercises them end to end. Targeted suites only, no full run (the user's
       fast-track rule until the knob plugin works end to end).
   - **Done, as built (2026-11-28, the rest: hooks and routes):**
     - **Manifest:** `[backend] hooks = [...]` (needs the `hooks` permission; unknown hooks are
       refused) and `routes = "any" | "user" | "admin"`. Settings → Plugins lists both.
     - **Synchronous calls** (`src/wasmhost.rs`): a `Job::Request` in the backend's own queue
       with a reply channel; `Host::request` waits at most the given time. A busy backend
       (queue full) or a slower one counts as no answer; the call itself still runs (bounded by
       the 5 s call limit, which counts as a failure only when it traps). Hooks are exports
       `hook_<name>`; `src/hooks.rs` is how the rest of Hearth calls them (no-ops without the
       `plugins` feature).
     - **Hooks**, each plugin in id order with what the one before left, 200 ms each,
       fail-open (skipped and noted in the plugin's log):
       - `queue_add` (`api::zone_queue`, after the items are built, before party requests):
         `{"veto"}` → 409 with the plugin named; `{"keep": [indices]}` keeps those items.
       - `track_start` / `track_end` (`plays.rs`, next to the events): only tell, not waited
         for (dropped when the backend is busy).
       - `import` (`draftsapi::import`, before filing): a veto, or a draft edit applied with
         `Library::edit_draft` (track ids checked against the draft there).
       - `scan_track` (after a scan, outside its transaction; `ScanStats::changed` collects
         the tracks added or changed): `{"tags": [names]}` → `tag_item("track", …)`, at most
         20 tags per answer and 20 000 tracks per scan.
       - `search` (`/api/search`): `{"results": [{title, subtitle, url}]}` → `plugins` in the
         answer; links only `http(s)://` or `#/`, 20 per plugin. *Not shown in the web app's
         search page yet* (the API has them).
     - **Routes:** `/api/plugins/<id>/r/{*rest}` (any method; `/r/` so a plugin's paths can't
       collide with `storage`). Checked first: plugin on and approved, has routes, the person may
       use it (`may_use`), the role `routes` asks for. The plugin gets `{method, path, query,
       content_type, body, user: {id, name} | null, role}` and answers `{status, content_type,
       body}`; only JSON or plain text go out (anything else is sent as text, `nosniff`), the
       body at most 1 MB, 6 s. `hearth.backend(path)` in the web part now calls
       `/api/plugins/<id>/r/<path>`.
     - **SDK:** `hooks::{pass, veto, keep, tags, results}`, `Request` (`parse`, `user_id`,
       `json`, `param`), `respond`, `respond_text`.
     - **Tests:** the `wasmhooks` suite with `tests/plugins/hooktest` (below).

6. **Plugin databases.**
   - A database file per plugin, with migrations.
   - `db_exec`/`db_query`.
   - Hearth's database attached read-only, with the authorizer whitelist.
   - Uninstall keeps or removes the data.
   - Example: `examples/plugins/ratings`, its own star ratings joined with tracks, a column
     on album pages via a slot.
   - **Tests:**
     - reading tracks works;
     - reading users, settings or kv is refused;
     - writing to `hearth.*` is refused;
     - migrations run once and in order.
   - **Done, as built (2026-11-28):**
     - **Where:** `<data>/plugin-data/<id>.db` next to Hearth's database, not `plugins/`
       (the default `plugins_dir` is `plugins/` in the same folder, and plugin folders and data
       files shouldn't mix). Only with `storage`; opened when the backend instance starts, so a
       failing migration shows as the backend's error.
     - **Migrations:** `migrations/NNN-name.sql`, each in a transaction, recorded in
       `_hearth_migrations`; two files with one number, or a name without one, are refused.
     - **Hearth's database** is attached read-only (`file:…?mode=ro`) as `hearth` with
       `library.read` or `history.read`, behind a rusqlite authorizer (`hooks` feature):
       reads in `hearth` only from `artists, albums, tracks, track_artists, tags, tag_links,
       tag_categories, playlists, playlist_tracks, favorites, origins` (and `plays` with
       `history.read`); every write, DDL or pragma on `hearth` refused; `ATTACH`/`DETACH`
       always refused (Hearth's own attach runs with the authorizer lifted for that one
       statement); pragmas on its own database only `table_info`, `table_xinfo`, `index_list`,
       `index_info`, `foreign_keys`, `foreign_key_list`, `user_version`; `load_extension`
       refused. A connection whose authorizer can't be set isn't handed to the plugin.
     - **Limits:** 2 s per statement (progress handler), 256 MiB per database
       (`max_page_count`), 10 000 rows per query.
     - **Host functions:** `hearth_db_exec(sql, params)` (one statement) and
       `hearth_db_query(sql, params)`; params a JSON array (`{"b64": …}` for blobs). SDK:
       `db::exec`, `db::query` (`Rows::objects`).
     - **Uninstall:** without keeping data, the database file (and its `-wal`/`-shm`) goes
       with the stored values; keeping data leaves both.
     - **Example `examples/plugins/ratings`:** album ratings per person (its own table, joined
       with `hearth.albums`/`hearth.tracks`), routes `GET/PUT /album/<id>` and `GET /top` (only
       people rate), stars on the album page via the `album.actions` slot. Rated per album, not
       per track (simpler to show on the album page).
     - **Tests:** suite `wasmhooks` (`tests/api/wasmhooks.py`, `tests/plugins/hooktest`):
       routes and roles, the database rules above, every hook (veto, keep, slow skipped,
       track_start/end, import renaming an album, scan_track tagging a changed track, search
       results), ratings joined and rated by two people, removal keeping or dropping data.

7. **Built-in plugins.**
   - The features in the table register through the extension points and get their entry in
     Settings → Plugins.
   - Switching one off hides its UI and stops its tasks; switching it back on restores it.
   - Defaults stay as today: everything on.
   - **Tests:** each built-in switched off and on in the API and UI suites, then the full
     `tests/run.sh`.
   - **Done, as built (2026-11-29):**
     - **What they are:** `src/builtins.rs` lists Hearth's own optional features. They are
       compiled in (no folder, no WASM) and only made switchable. This is not the way new
       features get built: features you ask for *as plugins* are real plugin packages (a WASM
       backend and a web part), like the knob.
     - **State:** a `plugins` row with `enabled = 0` for one that is off (no row: on), read once
       at startup (`builtins::load`, read-only) and changed with `PUT /api/plugins/core.<x>`
       `{enabled}` (admins). `GET /api/plugins` lists them under `builtins`;
       `/api/plugins/active` tells the web app `builtins_off`.
     - **Switched off:**
       - its routes answer 409 "… is switched off (Settings → Plugins)", from the auth guard
         (`builtins::blocked_by`);
       - the web app hides its parts (nav page, Settings tab, buttons, views) and redraws when
         it changes, without a reload;
       - background work stops at once where the feature checks while running, or from the
         next start for parts started once at startup (marked "restart").
     - **The built-ins and what switching them off does:**

       | Built-in | Off at once | From the next start |
       |---|---|---|
       | `core.party` Party mode | routes; queueing never becomes a request; the zone shows no party; the button is hidden | – |
       | `core.alarms` Alarms | routes; no alarm fires (they stay saved); the Settings tab is hidden | – |
       | `core.reports` Listening reports | routes; History shows only "Played" | – |
       | `core.foryou` For you | routes; the row above the albums is gone | – |
       | `core.recognition` Recognition | routes (`/api/recognition`, input recognition) | AcoustID lookups |
       | `core.metadata` Online metadata | MusicBrainz and artist/album info routes; "Fill from MusicBrainz" hidden | the genre lookup |
       | `core.radio` Internet radio | routes; the Radio page leaves the nav | – |
       | `core.tidal` TIDAL | routes; not among the services, search or links | – |
       | `core.spotify` Spotify | routes; not among the services | its Connect devices |
       | `core.recording` Recording, CD ripping and Review | routes; record buttons, Review page and the Import tab are hidden | the CD ripper |
       | `core.upnp` Sonos and UPnP | the Sonos routes and tab | discovery |
       | `core.cast` Google Cast | – | discovery |
       | `core.mpd` MPD players | – | discovery |
       | `core.snapcast` Snapcast clients | – | the Snapcast server |
       | `core.homeassistant` Home Assistant players | routes; the Settings tab is hidden | the HA connection (the HA plan's plugin registration) |
       | `core.vu` VU meter | the VU view leaves Now Playing | – |

     - **Not a built-in:**
       - room correction measuring: part B of the room correction plan isn't built yet, so
         it gets its entry when it is;
       - the correction chain itself stays core.
     - **Tests:** `builtins` (API) switches each one off and on through a route of it, plus
       party mode, TIDAL among the services and the on/off-only rule. `builtinsgui` covers the
       switches in Settings → Plugins, the Radio page, the Alarms tab, the VU view, History's
       reports tabs and the party button, all coming back live. Unit tests cover the route
       owners and loading.

8. **Documentation.**
   - `docs/plugins/`: a guide for plugin authors, the manifest, permissions, the frontend
     API, hooks and host functions, the database, building a Rust plugin, and the examples.
   - Settings → Plugins links to it.
   - **Done, as built (2026-11-29):** `docs/plugins/` with `README.md` (index),
     `getting-started.md`, `manifest.md`, `frontend-api.md`, `backend.md`, `database.md` and
     `examples.md`, written from the code (`src/plugins.rs`, `src/wasmhost.rs`, `src/hooks.rs`,
     `web/plugins.js`, `crates/hearth-plugin`). `docs/plugins.md` keeps the user side
     (installing, built-ins, USB devices, Milkdrop, safe mode) and links to the guides; the docs
     index lists both. Settings → Plugins has a "Writing plugins" link to the guides on GitHub.
     All relative links and anchors in `docs/` and the README were checked by a script.

## Critical files
- **New:**
  - `src/plugins/` (manifest, manager, wasm runtime, host functions, db, routes);
  - `crates/hearth-plugin/`;
  - `web/plugins.js` (registries, loader, the `hearth` object);
  - `plugins/milkdrop/`;
  - `examples/plugins/*`;
  - `tests/api/plugins.py`, `tests/ui/plugins.mjs`, `tests/ui/milkdrop.mjs`.
- **Changed:**
  - `web/app.js` (registries in render, nav, player, Now Playing, menus; VU and waves as
    visualizers);
  - `src/analyzer.rs` (waveform);
  - `src/api.rs` (plugin routes, files, storage);
  - `src/events.rs` (fan-out to plugins);
  - `src/zone/*` and `src/drafts.rs` (hook call sites);
  - `src/permissions.rs` (plugin rows);
  - `src/config.rs` (`plugins_dir`);
  - `Cargo.toml` (extism, rusqlite `hooks`).

## Verification
- **Tests:** unit and suite tests per phase, as listed. The full `tests/run.sh` after each
  phase, and the server restarted after builds.
- **Silent only:** WASM test plugins only drive the fake devices. No real speakers, and no
  volume changes.
- **Pi:** the arm64 build is checked to still build and run with the `plugins` feature (qemu,
  `bridgearm64`-style).
- **Milkdrop:** checked by you on a real screen. I check it with headless screenshots.
