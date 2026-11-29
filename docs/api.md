# HTTP API

The web app talks to the server over a REST API under `/api` and a WebSocket at `/api/ws`. You
can use the same API from scripts: with accounts, make an API token in Settings → Account and
send it as `Authorization: Bearer <token>`; with only a shared key, send the key the same way.

The table lists the main routes. It isn't complete: the web app's code (`web/app.js`) and the
server's routes (`src/api.rs` and the `*api.rs` files) are the full reference. The API is
version 0 and may change.

| Method | Path | Body / query |
|---|---|---|
| GET | `/api/status`, `/api/library/stats` | |
| POST | `/api/library/scan` | |
| GET | `/api/artists`, `/api/albums` | `?q=`, `?artist_id=` |
| GET | `/api/albums/{id}`, `/api/albums/{id}/art`, `/api/tracks/{id}` | |
| GET / DELETE | `/api/albums/{id}/art`, `/api/artists/{id}/image` | DELETE removes a wrong downloaded image (never refetched) |
| GET, POST | `/api/waves` | wave themes (look per `shape`/`colors`/`effects`, variants); save own `{id?, name, look}` |
| POST / DELETE / GET | `/api/waves/import`, `/api/waves/{id}`, `/api/waves/{id}/export`, `/api/waves/{id}/{asset}` | import TOML, remove own, download, sprite |
| GET | `/api/themes` | themes from the themes folder (with looks, variants and asset names) |
| POST | `/api/themes` | save a theme made in the app (`{id?, name, variant, colors, look, layout_preset?, from?}`); bundled themes are refused |
| POST | `/api/themes/import` | add a theme from TOML text |
| DELETE | `/api/themes/{id}` | remove a theme made in the app |
| GET | `/api/themes/{id}/export` | download a theme's TOML file |
| PUT | `/api/themes/{id}/wallpaper` | upload a wallpaper (WebP/JPEG/PNG/AVIF, ≤ 8 MB) for a theme made in the app |
| GET | `/api/themes/{id}/{asset}` | a folder theme's wallpaper or font (fixed names, checked) |
| GET, POST | `/api/appearance/profiles` | appearance profiles (`default` always exists); create `{name, from?}` |
| GET, PUT, DELETE | `/api/appearance/profiles/{id}` | one profile; PUT `{name?, data?}` changes only the given keys (`theme`, `seek_style`, `grid_size`, `icon_set`, `layout`) |
| GET / POST / DELETE | `/api/services`, `/api/services/tidal` | status (Spotify included); TIDAL `{client_id, client_secret, country}` (validated; secret never returned) |
| GET / PUT | `/api/spotify` | the Spotify account (no tokens) and its devices; PUT `{client_id}` |
| GET | `/api/spotify/login?origin=` | starts the account login (PKCE): redirects to Spotify; `/api/spotify/callback` finishes it |
| DELETE | `/api/spotify/account` | log out of Spotify |
| PUT | `/api/spotify/devices` | `[{output, name}]`: which speakers appear in the Spotify app (at most 8) |
| GET (WebSocket) | `/api/spotify/devices/{id}/socket?key=` | a device's player page (its secret key only) |
| GET | `/api/services/{svc}/search?q=`, `/albums/{id}`, `/artists/{id}` | catalog |
| GET / POST / DELETE | `/api/library/linked`, `/api/library/linked/{albums\|artists}[/{svc}/{id}]` | streaming items linked into the collection |
| POST | `/api/zones/{id}/play_service` | `{service, kind: album\|track, id, start}`: TIDAL on Sonos zones only |
| GET | `/api/radio/search?q=` | Radio Browser directory |
| GET | `/api/inputs` | live inputs (`kind: system\|input`, rate, bits, `active` = recording, `blocked_zones`); `?all=true` adds this server's inputs that are off |
| PUT | `/api/outputs/{id}/name` | `{name}`: rename an output everywhere (empty: the device's own name) |
| POST | `/api/inputs/{id}/enabled`, `/api/inputs/{id}/name` | `{enabled}` / `{name}` (empty: the device's name) for this server's audio inputs |
| POST | `/api/zones/{id}/input` | `{id}`: play a live input in a zone |
| GET | `/api/bridges` | bridges (connected or remembered) with their cards and inputs, plus `server` (this server's own devices) |
| PUT / DELETE | `/api/bridges/{id}` | `{name}` (empty: the name it reports) / forget a bridge that isn't connected |
| PUT | `/api/bridges/{id}/devices/{dev}` | `{enabled?, name?, format?, device_volume?}` for a card (`format`: f32, s24, s16, flac; `device_volume`: use the card's own mixer) or input; `server` = this server's devices |
| GET | `/api/zones/{id}/sync` | per output: `clock` (`hearth`, `measured`, `device`), `calibrated_ms`, and for MPD/Sonos while they play `measured` (`method`, `delay_ms`, `drift_ppm`, `accuracy_ms`, `samples`, `span_s`, `stream_start_unix_ms`) |
| GET / PUT | `/api/settings/snapcast` | Snapcast server: `{enabled, port, codec: flac\|pcm, announce}` (PUT: any of them); GET adds `running`, `announced`, `error` and the connected `clients` |
| GET / POST / DELETE | `/api/radio/stations[/{uuid}]` | favourite stations |
| POST | `/api/zones/{id}/radio` | station object: plays through Hearth on any zone |
| POST | `/api/zones/{id}/name` | `{name}`: custom zone name (`""` resets) |
| GET | `/api/search?q=` | `&plugins_only=true`: only the results plugins add (their `search` hook) |
| GET | `/api/outputs` | all devices incl. hidden ones (`enabled`, `zone_id`) |
| POST | `/api/outputs/{id}/enabled` | `{enabled}`: hide/show a device (persisted) |
| POST | `/api/outputs/{id}/volume` | `{volume}` \| `{delta}` \| `{muted}` |
| GET | `/api/sonos/household` | Sonos players and stereo pairs (all households) |
| POST | `/api/sonos/pair` | `{left, right}` output ids: bond two identical speakers |
| POST | `/api/sonos/separate` | `{output}`: split a stereo pair |
| GET | `/api/zones`, `/api/zones/{id}` | |
| POST | `/api/zones/{id}/queue` | `{album_id?, track_ids?, mode: replace\|next\|append, start?}` |
| DELETE | `/api/zones/{id}/queue[/{index}]` | |
| POST | `/api/zones/{id}/announce` | `{url, volume?, mode?: duck\|pause, chime?}`: play an announcement (TTS, a chime) on top of the music or alone; the music comes back afterwards. http(s) on the local network only, ≤ 10 MB, ≤ 5 min. Answers `{starts_at_ms, duration_ms, mode}`; the zone shows `announcing` while it plays |
| GET / PUT | `/api/zones/{id}/announce/settings` | the zone's announcement defaults `{mode, duck_db, chime, volume}`, plus `max_volume` (PUT: admins) |
| POST | `/api/zones/{id}/control` | `{action: play\|pause\|play_pause\|stop\|next\|previous}`, `{action:"jump",index}`, `{action:"seek",position_ms}`, `{action:"repeat",mode}`, `{action:"shuffle",enabled}`, `{action:"volume",volume}` |
| POST | `/api/zones/{id}/group` | `{zones:[…]}` or `{outputs:[…]}` |
| POST | `/api/zones/{id}/ungroup` | |
| POST | `/api/zones/{id}/split` | `{output}` |
| POST | `/api/zones/{id}/transfer` | `{to}` |
| GET / PUT / DELETE | `/api/outputs/{id}/correction` | a speaker's correction chain (headroom, bands per channel, speaker setup); DELETE resets it ([correction](room-correction.md)) |
| PUT / DELETE | `/api/outputs/{id}/correction/fir` | upload a WAV/FLAC impulse response for the convolution stage (≤ 16 MB), or remove it |
| POST / DELETE | `/api/outputs/{id}/test-tone` | the level test signal (pink noise): confirmed level, at most −20 dBFS and 30 s, idle ungrouped speaker only |
| POST / DELETE | `/api/zones/{id}/listen` | say you're listening in a zone / leave ([shared listening](users.md#shared-listening)) |
| GET / PUT | `/api/zone-limits` | limits per speaker for roles or people (admins) ([zone limits](users.md#zone-limits)) |
| GET | `/api/activity` | the activity feed |
| GET | `/api/changelog` · POST `/api/changelog/{id}/undo` | admins' changes, and undoing one ([change log](users.md#change-log)) |
| PUT / DELETE | `/api/me/avatar` | your picture; `/api/users/{id}/avatar` reads anyone's (admins may change it) |
| GET / POST | `/api/links` | linked apps: an app asks for access (POST, no login), admins list requests and links ([Home Assistant](home-assistant.md#linking)) |
| GET / DELETE | `/api/links/{id}` | the app polls for its token / an admin denies; POST `/api/links/{id}/approve` approves; DELETE `/api/linked/{id}` unlinks |
| GET / PUT | `/api/homeassistant` | Home Assistant's address and token (the token is never returned), plus `/api/homeassistant/outputs` (PUT: which players) and `/api/homeassistant/test` (admins) |
| GET / POST | `/api/plugins` | installed plugins and built-ins (admins); POST uploads a plugin `.zip` |
| PUT / DELETE | `/api/plugins/{id}` | switch on or off, approve permissions, settings, who may use it / remove it (`?keep_data=true` keeps its data) |
| GET | `/api/plugins/active` | the plugins this person's web app loads |
| GET / PUT / DELETE | `/api/plugins/{id}/storage/{user\|shared}/{key}` | a plugin's small JSON values |
| any | `/api/plugins/{id}/r/{path}` | a plugin's own routes, answered by its server part ([writing plugins](plugins/backend.md)) |
| GET | `/api/serial` | USB serial devices on bridges and firmware updates (admins) |
| WS | `/api/ws` | sends full zone state on connect, then `zone_changed`, `zone_removed`, `position`, `scan_*` |
