# The server part (WebAssembly)

A plugin's server part is a WebAssembly module (`[backend] wasm` in the manifest) that Hearth
runs while the plugin is on, in a sandbox ([Extism](https://extism.org) on wasmtime): no files,
no network, no clock beyond what the host functions below offer. Each host function checks the
permissions the admin approved; a missing permission makes the call return an error, it doesn't
crash the plugin.

The Rust SDK [`crates/hearth-plugin`](../../crates/hearth-plugin) types all of it. Other
languages call the host functions directly (strings in, strings out; an answer starting with
`error: ` is an error).

## Exports Hearth calls

All are optional. Each takes a string and runs on the plugin's own thread, one at a time, in
order.

| Export | When | Input |
|---|---|---|
| `init` | once after it starts (again after a restart) | `""` |
| `on_event` | each server event (needs `events`) | the event as JSON (`{"type": …, …}`) |
| `tick` | a schedule is due | the schedule's name |
| `on_levels` | about 30 times a second for the zone it follows | `{"zone", "l": [rms, peak], "r": [rms, peak]}` in dBFS |
| `on_serial` | a serial port it opened received data, closed or failed | `{"handle", "data" (base64)}`, `{"handle", "closed": why}` or `{"handle", "error": text}` |
| `hook_<name>` | a hook it lists runs ([hooks](#hooks)) | JSON; returns JSON |
| `http` | one of its routes is called ([routes](#routes)) | the request as JSON; returns the response |

In Rust:

```rust
use hearth_plugin::*;

#[plugin_fn]
pub fn init(_: String) -> FnResult<()> { every("refresh", 600)?; Ok(()) }

#[plugin_fn]
pub fn tick(name: String) -> FnResult<()> { info(&format!("{name} is due")); Ok(()) }

#[plugin_fn]
pub fn on_event(input: String) -> FnResult<()> {
    match event(&input)? {
        Event::PlayEnded { play } => { /* play.title, play.counted, … */ }
        Event::ZoneChanged { zone } => { /* zone["state"] */ }
        _ => {}
    }
    Ok(())
}
```

## Host functions

| SDK (Rust) | Host function | Permission | Does |
|---|---|---|---|
| `log`, `info`, `warn`, `error` | `hearth_log(level, text)` | – | a line in Hearth's log and the plugin's log in Settings → Plugins (the last 50 lines) |
| `settings()`, `setting_str`, `setting_bool` | `hearth_settings()` | – | its settings as JSON, defaults filled in |
| `kv::get/set/remove(scope, key, …)` | `hearth_kv_get(scope, key)`, `hearth_kv_set(scope, key, json)` | `storage` | small JSON values: `Scope::Shared` or `Scope::User(id)`, the same values as `hearth.storage` in the web part (64 KB each, 500 per scope) |
| `every(name, secs)`, `cron(name, expr)`, `unschedule(name)` | `hearth_schedule(name, spec)` | – | call `tick(name)` every N seconds (at least 1), or by a cron expression (`m h dom mon dow`, the server's local time); `spec` is `every:<s>`, `cron:<expr>` or `off`; at most 20 schedules |
| `notify(title, body, user)` | `hearth_notify(json)` | `notify` | a toast in the web app, for one person (`user`) or everyone; title up to 120, body up to 500 characters |
| `message(data)` | `hearth_message(json)` | – | JSON (at most 16 KB) to its own web part: `hearth.messages.on` in every browser running the plugin |
| `http::get/post_json/request` | `hearth_http(json)` | `http` | HTTP to the hosts in `[backend] hosts` only; no redirects; 10 s and 4 MB per response; a refused host is an error |
| `get(path)`, `zones::list()` | `hearth_get(path)` | see below | read Hearth's API |
| `zones::control(zone, json)`, `zones::post(zone, what, json)` | `hearth_zone(zone, what, json)` | `zones.control` | post to `/api/zones/<zone>/<what>`: `control`, `queue`, `radio`, `input`, `url` |
| `library::tag/untag/create_tag`, `library::create_playlist/edit_playlist/add_to_playlist`, `library::favorite/unfavorite`, `library::send_raw` | `hearth_library(method, path, json)` | `library.write` | POST/PATCH/DELETE through Hearth's API as the plugin, only on: `/api/tags`, `/api/tags/of/<kind>/<id>[/<tag>]`, `/api/playlists`, `/api/playlists/<id>` (PATCH), `…/tracks`, `…/tracks/<i>`, `…/entries/<uid>`, `…/move`, `…/move_entry`, `/api/favorites[/<kind>/<id>]`; it acts for the household (user 0) with an admin's rights on these routes only, since an admin approved the permission: playlists and favourites it makes are the household's, and the change log names "plugin <id>" |
| `cover_rgb565(album, w, h)` | `hearth_cover({album_id, w, h, fmt})` | `library.read` | an album's cover cropped square and scaled (1–400 px, 150 by default), `rgb565le` or `rgb888` bytes |
| `follow_levels(zone)` | `hearth_levels(zone)` | `audio.spectrum` | deliver that zone's live levels to `on_levels`; `""` stops |
| `serial::…` | `hearth_serial_*` | `devices.serial` | [USB serial devices](#usb-serial-devices-on-bridges) |
| `db::exec`, `db::query` | `hearth_db_exec`, `hearth_db_query` | `storage` | [its database](database.md) |

**Reading Hearth's API** (`hearth_get`): the answer is `{"status", "body"}`. These paths (and
anything below them, or with a query) can be read; everything else is refused:

| Paths | Permission |
|---|---|
| `/api/zones`, `/api/outputs`, `/api/inputs`, `/api/bridges` | `zones.read` |
| `/api/albums`, `/api/artists`, `/api/tracks`, `/api/search`, `/api/query`, `/api/playlists`, `/api/favorites`, `/api/radio`, `/api/tags`, `/api/foryou`, `/api/library/stats` | `library.read` |
| `/api/reports` | `history.read` |
| `/api/suggestions` | `suggest` |
| `/api/plugins/<other>/r/…` (another plugin's routes, GET; never its own) | `plugins.read` |

`plugins::call(method, path, body)` and `plugins::post(path, body)` (`hearth_plugin(method, path,
json)`, `plugins.read`) call another plugin's routes with GET, POST, PUT or DELETE. Changes only
work during a route call of an `act_as_caller` backend: then the person asking makes them, with
their role, as they could from the web app. Never its own routes.

`suggest(&json)` (`hearth_suggest`, `suggest`) files a suggestion into Review → Suggestions:
`{"kind": "metadata", "target": {"kind": "track"|"album", "ids": [...]}, "changes": {"set":
{field: value}}, "reason"}` or `{"kind": "correction", "target": {"output"}, "changes": <the
speaker's correction config>}`. `act_via(name)` (`hearth_act_via`): with `act_as_caller`, names
the tool in "<person> via <name>" for the rest of the route call.

Zone and library calls go through Hearth's own API **as the plugin**: a device called
`plugin <id>`, which follows the rules for users. Permissions, zone limits, party mode and
Spotify's takeover apply exactly as in the web app; a refusal comes back as the status and
error of the answer.

## Events

`on_event` gets the events the web app gets over `/api/ws` (`zone_changed`, `zone_removed`,
`scan_finished`, `playlist_changed`, `plugins_changed`, …), plus two for scrobblers:

- `play_started` and `play_ended`, each with `play`: `id`, `kind` (`library`, `radio`, `stream`,
  `input`), `title`, `artist`, `album`, `album_artist`, `track_id`, `album_id`, `duration_ms`,
  `zone_id`, `zone_name`, `source`, `started`, `user_id`, `user_name` (whose play it is) and
  `along` (who listened along);
- `play_ended` adds `ended`, `heard_ms` and `counted` (the Last.fm rule: at least 30 s heard,
  and half its length or 4 minutes).

The SDK's `Event` types `PlayStarted`, `PlayEnded`, `ZoneChanged`, `ZoneRemoved`, `ScanFinished`
and `PlaylistChanged`; everything else is `Event::Other` (`raw(&input)` gives its JSON).

Events wait in a queue of 256 per plugin. A plugin that can't keep up loses the newest ones
(counted as dropped in Settings → Plugins), never the server's time.

## Hooks

With the `hooks` permission and `hooks = [...]` in `[backend]`, a plugin steps into actions:

| Hook | Gets | May answer (SDK) |
|---|---|---|
| `queue_add` | `{zone, mode, party, user, items}` before something is queued | `hooks::veto(why)`: refused, people see why; `hooks::keep(&[indices])`: only those items, in that order; `hooks::pass()` |
| `track_start`, `track_end` | the play, as in `play_started` / `play_ended` | nothing; Hearth doesn't wait |
| `import` | `{draft}` before a Review draft is filed | a veto, or changes like a draft edit: `{"album", "album_artist", "year", "genre", "tracks": [{"id", "title", "artist"}]}` |
| `scan_track` | `{track, path}` for each track a scan added or changed | `hooks::tags(&["name"])`: tags for the track |
| `search` | `{query}` | `hooks::results(&[(title, subtitle, url)])`: added to `/api/search` as `plugins` (with the plugin's name) and shown on the search page under the plugin's name; `url` is `https://…`, `http://…` or an app page `#/…` (else the result is plain text) |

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

Plugins with the same hook are asked one after another, in the order of their ids, each with
what the one before left. **Hearth waits at most 200 ms** for each: a plugin that is slower,
busy with something else, fails or answers something that isn't JSON is skipped, and the action
goes ahead as if it weren't there. Its log says so. A skipped call still finishes in the
background, under the usual 5 s limit.

## Routes

`routes = "any" | "user" | "admin"` in `[backend]` gives the plugin its own URLs,
`/api/plugins/<id>/r/<path>` (any method), answered by its `http` export. Its web part calls them
with `hearth.backend("<path>", opts)`.

```rust
#[plugin_fn]
pub fn http(input: String) -> FnResult<String> {
    let req = Request::parse(&input)?;   // method, path, query, content_type, body, user, role
    match (req.method.as_str(), req.path.as_str()) {
        ("GET", "/hello") => Ok(respond(200, &json!({ "you": req.user }))),
        _ => Ok(respond(404, &json!({ "error": "no such route" }))),
    }
}
```

- Before the plugin is asked, Hearth checks that it's on, that the person may use it (Users →
  Permissions), and that their role is at least what `routes` names (`any`: whoever may use the
  plugin).
- `req.user` is `{"id", "name"}`, or null for guests and devices; `req.role` is `admin`, `user`,
  `listener` or `device`. `req.param("key")` reads the query, `req.json()` the body.
- Answers: `respond(status, &json)` or `respond_text(status, text)`. Only JSON and plain text
  go out, never pages that would run as Hearth.
- Headers: `req.header("name")` reads these request headers: `Mcp-Session-Id`,
  `MCP-Protocol-Version`, `Accept`, `User-Agent`, `Last-Event-ID`.
  `respond_with(status, Some(&json), &[("allow", "POST")])` sets these response headers:
  `Mcp-Session-Id`, `Allow`, `Cache-Control`. Others are dropped.
- The request body is at most 1 MB; a route has 6 seconds.

### For you rows

With `foryou = true` in `[backend]` (and `routes`), the plugin adds rows to **For you**. Hearth
asks its routes, as the person looking:

- `GET /foryou` → `{"rows": [{"id", "title", "items": [{"id", "title", "subtitle", "kind",
  "covers": [album ids], "count", "minutes"}]}]}`. Item ids use letters, digits and `_ . : -`.
  `kind` is free text; `"radio"` hides shuffle and "Keep as playlist".
- `GET /foryou/<item>/tracks` → `{"tracks": [track ids]}`, optionally with
  `"radio": {...}`: a seed the plugin keeps going.

Hearth lists the rows at `/api/foryou/plugins` (for the web app, Home Assistant and the knob)
and plays an item with `POST /api/foryou/plugins/<id>/<item>/play {"zone", "mode", "shuffle"}`.
It asks the plugin for the tracks and queues them **with the caller's own rights**, so zone
limits and party mode apply as usual. When the answer carries `radio` and the queue was
replaced (not turned into a party request), Hearth then calls the plugin's
`POST /radio/follow {"zone", "seed", "tracks"}`. A plugin that fails or is slow just has no rows.

## USB serial devices on bridges

With `devices.serial` and `[devices] serial = ["303a:1001"]`, the plugin uses matching USB
serial devices plugged into Hearth's bridges. The bridge passes bytes through unchanged and
knows nothing about the device.

| SDK (Rust) | Does |
|---|---|
| `serial::devices()` | the matching devices on all bridges (id `<bridge>/<vvvv:pppp:serial>`, product, bridge, port, who has it open) |
| `serial::open(device, baud)` | open it; returns a handle. One plugin at a time may have a device open |
| `serial::write(handle, &bytes)` | send bytes |
| `serial::set_lines(handle, dtr, rts)` | set DTR / RTS (`None` leaves a line as it is) |
| `serial::close(handle)` | close it |
| `serial::flash(device, &image, offset)` | write firmware to an ESP32-based device through the bridge (the port closes for it) |
| `serial::flash_status(device)` | how a flash goes (state, bytes done, total, message) |

What a port receives arrives at `on_serial`; `serial::message(&input)` turns it into
`{ handle, data, closed, error }`. Ports close when the plugin stops or is restarted, when the
device is unplugged and when its bridge goes. Settings → Plugins lists the devices under the
plugin and shows a flash's progress.

## Limits and faults

- One call (`init`, an event, a tick, a hook, a route) may take **5 seconds**; a plugin may use
  **64 MB** of memory.
- A call that crashes (traps), runs out of time or memory, or a module that can't be loaded,
  is a failure. Hearth starts the plugin afresh (`init` runs again; a failed start is tried
  again after 10 s). **The third failure within ten minutes switches the plugin off**; its last
  error stays in Settings → Plugins until it's switched on again.
- A Rust panic's message goes to the plugin's log (the SDK installs a panic hook).
- The plugin restarts when its module, its permissions or its settings change. Compiled modules
  are cached (`plugin-cache/` next to Hearth's database).
- Hearth built without the `plugins` Cargo feature runs no server parts; web parts still work.
