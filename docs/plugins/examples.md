# Examples

The plugins in this repository, from small to large. Each is a working plugin you can copy into
the plugins folder (build the Rust ones first with
[`tools/build_wasm_plugins.sh`](../../tools/build_wasm_plugins.sh)).

| Plugin | Shows |
|---|---|
| [`examples/plugins/links`](../../examples/plugins/links) | web part only: a page with a nav link, a player bar button, a track action, per-person storage, a settings form |
| [`examples/plugins/listenbrainz`](../../examples/plugins/listenbrainz) | a server part: `play_ended` events, HTTP to one host, each person's token from their stored values, a retry schedule; a Settings tab where each person enters their token |
| [`examples/plugins/ratings`](../../examples/plugins/ratings) | its own database (a migration) joined with Hearth's albums, routes for reading and rating (only people may rate), stars on the album page (a slot) |
| [`plugins/milkdrop`](../../plugins/milkdrop) | a Now Playing visualizer with the live waveform (view and background mode), vendored libraries, uploads kept in shared storage, keyboard controls |
| [`plugins/knob`](../../plugins/knob) | a device plugin: USB serial devices on bridges, a binary protocol ([`PROTOCOL.md`](../../plugins/knob/firmware/PROTOCOL.md)), zone control and levels, covers as RGB565, firmware updates, messages to its web part, focus navigation on a kiosk screen |

The test plugins in [`tests/plugins`](../../tests/plugins) (`wasmtest`, `hooktest`) misbehave
on purpose (slow hooks, crashes, refused hosts) and show what Hearth does then.

## Links

[`examples/plugins/links`](../../examples/plugins/links): a `plugin.toml` with a settings form
and `storage`, and `web/main.js`. A good starting point for a web-only plugin: copy the folder,
change the id (and the folder's name), and switch it on in Settings → Plugins.

## ListenBrainz

[`examples/plugins/listenbrainz`](../../examples/plugins/listenbrainz) submits plays to
ListenBrainz. The server part listens for `play_started` (playing now) and `play_ended` (counted
plays), reads the person's token from `Scope::User(id)` (what the web part's Settings page saved
with `hearth.storage.user`), posts with `http::post_json` to `api.listenbrainz.org` (the only
host in `[backend] hosts`), and keeps failed submissions to retry every 10 minutes (`every`).

## Ratings

[`examples/plugins/ratings`](../../examples/plugins/ratings) rates albums: `migrations/001-ratings.sql`
creates its table, `db::query` joins it with `hearth.albums`, the `http` export answers
`/api/plugins/ratings/r/…` (`routes = "any"`, but only people with an id may rate), and the web
part puts stars on album pages through the `album.actions` slot, calling `hearth.backend`.

## Milkdrop

[`plugins/milkdrop`](../../plugins/milkdrop) is web-only: it registers a visualizer with
`waveform: true` and `background: true`, feeds butterchurn with `feed.waveform()`, keeps
uploaded presets in shared storage and favourites per person, and adds a section to Settings → Appearance for
uploads. Its README lists the vendored libraries and their licences.

## Knob

[`plugins/knob`](../../plugins/knob) drives the CrowPanel rotary display (see
[the knob](../knob.md)): the Rust server part opens the knob through `serial::open`, speaks its
framed protocol (the `proto/` crate), follows a zone with `hearth_get` and `follow_levels`,
sends covers made with `cover_rgb565`, turns knob turns into `zones::control` volume steps,
flashes firmware with `serial::flash`, and in kiosk mode sends `message(…)` to its web part,
which moves `hearth.ui.focus` on the bridge's screen.
