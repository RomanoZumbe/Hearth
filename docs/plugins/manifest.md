# The manifest (`plugin.toml`)

Unknown keys are refused, so a typo shows up as an error in Settings → Plugins.

```toml
id = "ratings"
name = "Ratings"
version = "1.0.0"
hearth = 1
description = "Rate albums"
permissions = ["storage", "library.read"]

[frontend]
entry = "web/main.js"

[backend]
wasm = "plugin.wasm"
hosts = ["api.example.org"]
hooks = ["queue_add"]
routes = "user"

[devices]
serial = ["303a:1001"]

[settings]
stars = { kind = "num", label = "Most stars", min = 3, max = 10, default = 5 }
```

## Top level

| Key | Required | Rules |
|---|---|---|
| `id` | yes | lowercase letters, digits and dashes, at most 41, not starting with a dash, not `core`; the plugin's folder has this name |
| `name` | yes | 1 to 80 characters |
| `version` | yes | like `1.0.0` |
| `hearth` | yes | the plugin API version it was written for: `1` |
| `description` | no | at most 500 characters |
| `permissions` | no | names from the table below |

## Permissions

| Permission | Allows |
|---|---|
| `storage` | its own small values (`hearth.storage`, `kv::…`) and its own database |
| `library.read` | reading the library through `hearth_get` and covers; reading Hearth's library tables from its database |
| `history.read` | reading the listening history (`plays`) from its database |
| `zones.read` | reading zones, outputs, inputs and bridges through `hearth_get` |
| `zones.control` | telling zones what to do (`hearth_zone`) |
| `audio.spectrum` | a zone's live spectrum (web part) and levels (server part) |
| `audio.waveform` | a zone's live waveform (web part) |
| `events` | server events at `on_event` |
| `hooks` | the synchronous hooks listed in `[backend] hooks` |
| `http` | HTTP to the hosts in `[backend] hosts` |
| `notify` | toasts in the web app |
| `devices.serial` | the USB devices in `[devices] serial`, on bridges, and updating their firmware |
| `library.write` | tag albums, artists and tracks, make and change playlists, add and remove favourites, through Hearth's API (`library::…`; not deleting tags or playlists, not metadata) |
| `audio.capture` | record from a live input for a short time (`capture::start/take`; room correction measuring) |
| `outputs.test_signal` | play a test signal on an idle speaker, under Hearth's level cap (`test_signal::play/stop`) |
| `outputs.correction` | read and replace a speaker's room correction and filter (`correction::get/put/fir`), and a Sonos stereo pair's speaker levels (`pair_levels::get/set`) |
| `suggest` | file suggestions into Review → Suggestions (`suggest(json)`) and read them; nothing changes until a person accepts one |
| `plugins.read` | use other plugins' routes (`get("/api/plugins/<other>/r/…")`; changes with `plugins::call` only with `act_as_caller`), as the person asking |

`act_as_caller = true` in `[backend]` (only with `routes`): while the plugin answers one of its
routes, its zone, library, suggestion and plugin calls run **as the person asking**, with their
role, permissions and zone limits, instead of as the plugin. `act_via("Claude")` adds "via
Claude" to their name in the activity feed and the change log. The AI tools plugin uses this.

The web part reaches Hearth's API with the viewer's own rights (`hearth.api`), whatever
permissions the plugin has. Permissions limit what the server part, storage and the live
audio feeds may do.

## `[frontend]`

| Key | Rules |
|---|---|
| `entry` | a `.js` or `.mjs` file under `web/`; everything the browser loads lives under `web/` |

## `[backend]`

| Key | Rules |
|---|---|
| `wasm` | a `.wasm` file in the plugin folder |
| `hosts` | host names the server part's HTTP may reach (needs `http`); `"*.example.org"` allows subdomains |
| `hooks` | any of `queue_add`, `track_start`, `track_end`, `import`, `scan_track`, `search` (needs `hooks`); see [hooks](backend.md#hooks) |
| `routes` | `"any"`, `"user"` or `"admin"`: it answers `/api/plugins/<id>/r/…`, and who may call them; see [routes](backend.md#routes) |
| `foryou` | `true`: it adds rows to **For you** (needs `routes`); its routes answer `GET /foryou` and `GET /foryou/<item>/tracks`, see [For you rows](backend.md#for-you-rows) |

Hooks and routes need a `wasm` module.

## `[devices]`

| Key | Rules |
|---|---|
| `serial` | USB ids `vvvv:pppp` in hex, or `vvvv:*` for any product of a vendor; at most 16; needs `devices.serial` |

Bridges offer the matching USB serial devices to the plugin once it's on; see
[serial devices](backend.md#usb-serial-devices-on-bridges).

## `[storage]`

| Key | Rules |
|---|---|
| `shared_writes` | who may change the plugin's **shared** values from the web app: `"admin"` (the default) or `"user"` (users and admins). Listeners, guests and devices never may. |

Shared values are the same for everyone, so by default only admins change them through the API
(`hearth.storage.shared.set/delete`). Ask for `"user"` only when everyday users should, e.g. a
shared shopping list. Per-person values (`hearth.storage.user`) are always the person's own, and
the plugin's server part writes any scope itself.

## `[settings]`

Each key is a setting; the web app builds a form from them in the plugin's row. Values reach
the web part (`hearth.settings.values()`) and the server part (`settings()`), with defaults
filled in. Keys are letters, digits and `_`, at most 40.

| `kind` | Keys | Default when none is given |
|---|---|---|
| `text` (also when `kind` is left out) | `label`, `default`, `max` (length, 1–10 000, 500 if not given), `lines` (more than 1: a multi-line field, up to 20) | `""` |
| `num` | `label`, `default`, `min`, `max` | 0, kept within `min`…`max` |
| `bool` | `label`, `default` | `false` |
| `choice` | `label`, `default`, `options`: words, or `[value, label]` pairs (1 to 50) | the first option |

`label` is at most 120 characters and defaults to the key. Changing a setting restarts the
plugin's server part.
