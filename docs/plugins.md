# Plugins

> **Work in progress.** Plugins can add to the **web app** (pages, buttons, Now Playing
> views, Settings tabs, small values they keep) and run a **server part** in WebAssembly
> (events, schedules, storage, notifications, HTTP to the hosts they name). Hooks, zone and
> library access, and plugin databases come later (see [`plan/plugins.md`](../plan/plugins.md)).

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

A plugin's **server part** (if it has one) runs while the plugin is on. Its row shows whether
it runs and how many events it handled, its log, and its last error. A server part that fails
three times within ten minutes (it crashes, takes longer than 5 seconds for one thing, or uses
more than 64 MB) is switched off; switch it on again once the problem is fixed.

## Built into Hearth

Settings → Plugins also lists **Built into Hearth**: parts of Hearth you can switch off when you
don't use them. They are always there, but not plugins you install:
- party mode, alarms, listening reports, For you;
- recognition, online metadata;
- internet radio, TIDAL, Spotify;
- recording, CD ripping and Review;
- Sonos/UPnP, Google Cast, MPD, Snapcast and Home Assistant players;
- the VU meter.

Switched off, a part's pages, tabs and buttons disappear for everyone, its API answers "switched
off", and its background work stops. What it saved (alarms, drafts, stations, settings) stays,
and everything is back when you switch it on again. Parts that start together with Hearth say
so: speaker discovery, the CD ripper, Spotify devices, AcoustID and the genre lookup only stop
or start fully after Hearth restarts. Everything is on unless you switch it off.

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
| `hearth.visualizers.add({ id, name, waveform, background, create(canvas, feed, opts) })` | a Now Playing view; `create` returns `{ frame(dt, t), resize(w, h), destroy() }`; `feed` has `spectrum()`, `levels()`, `wave()`, `zone()`, `item()`, and `waveform()` (see below). With `background: true` it is also offered as the Now Playing *background*, behind the usual view; `opts.mode` is then `"background"` (otherwise `"view"`), so it can leave out its own controls |
| `hearth.audio.spectrum(zoneId)` / `.waveform(zoneId)` | a zone's live analysis as an async iterator of frames (`for await … of`, `break` stops it); needs `audio.spectrum` / `audio.waveform` |
| `hearth.menus.track({ label, icon, run(track) })` | an action on track rows (`track.id`) |
| `hearth.settings.values()` / `hearth.settings.tab({ title, render(box) })` | its settings; its own Settings tab |
| `hearth.storage.user` / `.shared` | `get(key)`, `set(key, value)`, `delete(key)`, `keys()`: JSON values (64 KB each), needs `storage` |
| `hearth.events.on(type, fn)` | server events (`zone_changed`, `scan_finished`, …) |
| `hearth.messages.on(fn)` | messages from the plugin's own server part (`message(data)` in the SDK): `fn(data)`. Every browser running the plugin gets every message, so put in it whom it's for |
| `hearth.kiosk` | on a bridge's screen (the Pi kiosk): `{ output, bridge }` of that screen; elsewhere `null` |
| `hearth.zone()` / `hearth.onZone(fn)` | the selected zone |
| `hearth.api(path, opts)` | Hearth's API with the viewer's rights |
| `hearth.ui.{ h, icon, toast, modal, menu }` | the app's own helpers |
| `hearth.ui.focus` | a highlighted ring moved through what can be clicked on the page, for screens without a pointer (a knob, a remote): `start()`, `move(n)` (±items), `activate()` (a click), `back()` (the previous page), `stop()`, `active()`, `current()`. One at a time; it counts as using the screen, so a kiosk stays on the page |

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

## Writing a server part (WebAssembly)

A plugin can have a server part: a WebAssembly module Hearth runs in a sandbox. It can only do
what the functions below offer, and each checks the permissions the admin approved.

```toml
permissions = ["events", "storage", "http"]

[backend]
wasm = "plugin.wasm"                 # in the plugin's folder
hosts = ["api.listenbrainz.org"]     # the only hosts its HTTP may reach (with "http")
```

It is built with [Extism](https://extism.org)'s plug-in kit, so any language Extism supports
works (Rust, Go, AssemblyScript, Zig, C#, JavaScript, …). For Rust, Hearth's SDK
[`crates/hearth-plugin`](../crates/hearth-plugin) has everything typed:

```rust
use hearth_plugin::*;

#[plugin_fn]
pub fn init(_: String) -> FnResult<()> {        // once, when it starts
    every("refresh", 600)?;                     // tick("refresh") every 10 minutes
    Ok(())
}

#[plugin_fn]
pub fn on_event(input: String) -> FnResult<()> { // each server event, in order ("events")
    if let Event::PlayEnded { play } = event(&input)? {
        if play.counted == Some(true) {
            let n = kv::get(Scope::Shared, "plays")?.as_i64().unwrap_or(0);
            kv::set(Scope::Shared, "plays", &n.into())?;
        }
    }
    Ok(())
}

#[plugin_fn]
pub fn tick(name: String) -> FnResult<()> { Ok(()) }   // a schedule is due
```

Build it for `wasm32-unknown-unknown` (`cargo build --release --target
wasm32-unknown-unknown`, `crate-type = ["cdylib"]`) and copy the `.wasm` file into the plugin
as `plugin.wasm`. [`tools/build_wasm_plugins.sh`](../tools/build_wasm_plugins.sh) does that in
Docker for the example plugins, or for the folders you give it.

| SDK (Rust) | host function | permission | does |
|---|---|---|---|
| `info`, `warn`, `error`, `log` | `hearth_log(level, text)` | – | a line in Hearth's log and the plugin's log in Settings → Plugins |
| `settings()`, `setting_str`, `setting_bool` | `hearth_settings()` | – | the plugin's settings (JSON, defaults filled in) |
| `kv::get/set/remove(scope, key, …)` | `hearth_kv_get/set` | `storage` | small JSON values: `Scope::Shared`, or `Scope::User(id)`, a person's own (what the web part keeps with `hearth.storage.user`) |
| `every(name, secs)`, `cron(name, expr)`, `unschedule` | `hearth_schedule(name, spec)` | – | call `tick(name)` every N seconds, or by a cron expression (`m h dom mon dow`, the server's local time) |
| `notify(title, body, user)` | `hearth_notify(json)` | `notify` | a toast in the web app, for one person or everyone |
| `message(data)` | `hearth_message(json)` | none | JSON (at most 16 KB) to the plugin's own web part: `hearth.messages.on` in every browser running it |
| `http::get/post_json/request` | `hearth_http(json)` | `http` | HTTP, only to the hosts in `[backend] hosts` (`"*.example.org"` for subdomains); no redirects, 10 s and 4 MB per response; a refused request is an error, not a crash |
| `get(path)`, `zones::list()` | `hearth_get(path)` | `zones.read` / `library.read` | read Hearth's API: `/api/zones`, `/api/outputs`, `/api/inputs`, `/api/bridges` (`zones.read`); `/api/albums`, `/api/artists`, `/api/tracks`, `/api/search`, `/api/query`, `/api/playlists`, `/api/favorites`, `/api/radio`, `/api/tags`, `/api/foryou` (`library.read`); nothing else |
| `zones::control(zone, json)`, `zones::post(zone, what, json)` | `hearth_zone(zone, what, json)` | `zones.control` | tell a zone what to do: `control` (play, pause, next, volume …), `queue`, `radio`, `input`, `url`; zone limits and party mode apply |
| `cover_rgb565(album, w, h)` | `hearth_cover(json)` | `library.read` | an album's cover cropped square and scaled (up to 400 px), as RGB565 bytes |
| `follow_levels(zone)` | `hearth_levels(zone)` | `audio.spectrum` | a zone's live levels arrive at the export `on_levels` (~30 a second); `""` stops |
| `serial::devices/open/write/set_lines/close/flash/flash_status` | `hearth_serial_*` | `devices.serial` | the USB devices the plugin declares, on bridges; what a port receives arrives at the export `on_serial` |

Zone and library calls are made through Hearth's own API **as the plugin** (a device, so it
follows the users' rules), so permissions, zone limits, party mode and Spotify behave exactly as
in the web app. A device plugin built on all this: the [rotary knob](knob.md) (`plugins/knob`).

**Events** are the ones the web app gets over `/api/ws` (`zone_changed`, `scan_finished`,
`playlist_changed`, …) plus two for scrobblers: `play_started` and `play_ended` with the play
(title, artist, album, album artist, track and album id, length, zone, whose play it was and who
listened along, when it started); `play_ended` adds `ended`, `heard_ms` and `counted` (the
Last.fm rule: at least 30 s, and half its length or 4 minutes).

**Limits:** one call (an event, a tick, `init`) may take 5 seconds; a server part may use
64 MB. A server part that can't keep up loses the newest events (shown as dropped), never the
server's time. After a failure Hearth starts it afresh (`init` runs again).

### Hooks: changing or stopping actions

With the `hooks` permission, a server part can step into some of Hearth's actions. It lists them
in its manifest and exports `hook_<name>`:

```toml
permissions = ["hooks"]

[backend]
wasm = "plugin.wasm"
hooks = ["queue_add", "search"]
```

```rust
#[plugin_fn]
pub fn hook_queue_add(input: String) -> FnResult<String> {
    let q: Value = serde_json::from_str(&input)?;
    if q["items"].as_array().map_or(0, |a| a.len()) > 500 {
        return Ok(hooks::veto("that's a lot at once"));
    }
    Ok(hooks::pass())
}
```

| hook | gets | may answer |
|---|---|---|
| `queue_add` | `{zone, mode, party, user, items}` before something is queued | `hooks::veto(why)` (refused, people see why), `hooks::keep(&[indices])` (only those items, in that order) |
| `track_start`, `track_end` | the play (as the `play_started` / `play_ended` events) | nothing: they only tell |
| `import` | `{draft}` before a Review draft is filed | a veto, or changes like a draft edit: `{"album": …, "album_artist": …, "year": …, "genre": …, "tracks": [{"id", "title", "artist"}]}` |
| `scan_track` | `{track, path}` for each track a scan added or changed | `hooks::tags(&["name"])`: tags for the track |
| `search` | `{query}` | `hooks::results(&[(title, subtitle, url)])`: added to `/api/search` as `plugins` |

Several plugins with the same hook are asked one after the other (by id), each with what the one
before left. **Hearth waits at most 200 ms** for each: a plugin that is slower, busy, fails or
answers nonsense is skipped and the action goes ahead as if it weren't there. The plugin's log
says so.

### Routes: the plugin's own API

`routes` in `[backend]` gives the plugin URLs of its own, `/api/plugins/<id>/r/<path>`, answered
by its export `http`. Its web part reaches them with `hearth.backend("<path>", opts)`.

```toml
[backend]
wasm = "plugin.wasm"
routes = "user"          # who may call them: "any" (whoever may use the plugin), "user", "admin"
```

```rust
#[plugin_fn]
pub fn http(input: String) -> FnResult<String> {
    let req = Request::parse(&input)?;          // method, path, query, body, user, role
    match (req.method.as_str(), req.path.as_str()) {
        ("GET", "/hello") => Ok(respond(200, &json!({ "you": req.user }))),
        _ => Ok(respond(404, &json!({ "error": "no such route" }))),
    }
}
```

Hearth checks first that the plugin is on and that the person may use it (Users → Permissions)
with the role `routes` asks for; the plugin is told who asks (`user`: id and name, or null for
guests and devices) and their role. Answers are JSON or plain text (never pages that would run as
Hearth), the request body at most 1 MB, and a route has 6 seconds.

### Its own database

With `storage`, a server part gets its own SQLite database, `plugin-data/<id>.db` next to
Hearth's. Its `migrations/` folder holds SQL files named by number (`001-init.sql`,
`002-…`); each runs once, in order, when the server part starts.

With `library.read`, **Hearth's library is attached read-only** as `hearth`, so the plugin's
tables can be joined with it:

```rust
let rows = db::query(
    "SELECT a.title, avg(r.stars) FROM ratings r JOIN hearth.albums a ON a.id = r.album_id GROUP BY a.id",
    &[],
)?;
db::exec("INSERT INTO ratings (user_id, album_id, stars) VALUES (?1, ?2, ?3)", &[json!(user), json!(album), json!(4)])?;
```

| SDK (Rust) | host function | permission | does |
|---|---|---|---|
| `db::exec(sql, params)` | `hearth_db_exec(sql, params)` | `storage` | one statement → rows changed, the last id |
| `db::query(sql, params)` | `hearth_db_query(sql, params)` | `storage` | → columns and rows (at most 10 000; blobs as `{"b64": …}`) |

What it can read of Hearth's: `artists`, `albums`, `tracks`, `track_artists`, `tags`,
`tag_links`, `tag_categories`, `playlists`, `playlist_tracks`, `favorites`, `origins`, and with
`history.read` also `plays`. **Users, sessions, settings, keys and credentials can't be read,**
nothing of Hearth's can be written or dropped, and `ATTACH`, `DETACH` and pragmas on Hearth's
database are refused. A statement may run 2 seconds; the database may grow to 256 MB.

Removing a plugin in Settings → Plugins asks whether to keep its data: its stored values and its
database go, or stay for when it is installed again.

The example [`examples/plugins/ratings`](../examples/plugins/ratings) rates albums: its own
table (a migration), joined with album titles from Hearth's library, routes for reading and
rating (only people can rate), and stars on the album page (a slot).

The example [`examples/plugins/listenbrainz`](../examples/plugins/listenbrainz) submits plays
to ListenBrainz: a server part (events, each person's token from their own stored value, HTTP,
a retry schedule) and a web part (a Settings tab where each person enters their token).

### Measuring speakers

Three permissions let a plugin measure and correct speakers; Hearth's core keeps the limits,
whatever the plugin asks:

| SDK (Rust) | host function | permission | does |
|---|---|---|---|
| `test_signal::play(output, channel, level_db, confirm, samples)` | `hearth_test_signal` | `outputs.test_signal` | play the plugin's signal (mono, 48 kHz) on one speaker: only confirmed, scaled to at most −20 dBFS RMS, faded, at most 30 s, on a speaker alone in an idle zone |
| `test_signal::stop(output)` | `hearth_test_signal_stop` | `outputs.test_signal` | stop it |
| `capture::start(input, seconds)`, `capture::take(handle)` | `hearth_capture`, `hearth_capture_take` | `audio.capture` | record a live input (at most 40 s, mono, one at a time, never a protected input) |
| `correction::get/put/fir(output, …)` | `hearth_correction` | `outputs.correction` | read or replace a speaker's correction, install an impulse response |

A plugin can also add a button to the Correction page with the `correction.actions` slot (it
gets `{output}`). The Room correction plugin ([`plugins/roomcorrection`](../plugins/roomcorrection),
see [measuring](room-correction.md#measuring-and-correcting-the-room-correction-plugin)) uses
all of this; its signal processing is a plain Rust crate (`plugins/roomcorrection/dsp`).

## Milkdrop

Milkdrop draws Winamp's Milkdrop presets in Now Playing. It comes with Hearth, in
[`plugins/milkdrop`](../plugins/milkdrop), and starts switched off.

**Switching it on.** In Settings → Plugins, switch Milkdrop on. That approves what it asks for:
the live waveform, and storage for presets and favourites. Then open Now Playing, press the
Display button and pick **Milkdrop** as the view. A screen with its own appearance profile
(a Pi kiosk, for example) can use it as its view too, and **F** shows it full window.

**Behind Now Playing.** Milkdrop can also be the *background* of the usual Now Playing view
(Display button → Background → Milkdrop): it runs full size behind the cover, titles and
controls, a little dimmed, instead of the blurred cover and the spectrum strip. Its control bar
is hidden there; `[`, `]` and `\` still change the preset. Light mode applies as in the view.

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
