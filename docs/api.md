# HTTP API

The web app talks to the server over a REST API under `/api` and a WebSocket at `/api/ws`. You
can use the same API from scripts: with accounts, make an API token in Settings → Account and
send it as `Authorization: Bearer <token>`; with only a shared key, send the key the same way.

The tables list every route the server registers (a check in CI, `tools/check_api_docs.py`,
keeps them in step with the code). Request and answer shapes are only sketched; the web app's
code (`web/app.js`) and the server's handlers (`src/api.rs` and the `*api.rs` files) are the
full reference. The API is version 0 and may change.

**Who may call what:** reading is open to everyone let in, except what only admins may see
(people, devices, access, the matrix, Home Assistant's settings, Review). Every write needs the
ability the [permission table](users.md#settings--users-and-roles-admins) gives it; a write route not in
that table needs admin. A refusal answers 403 with `{error, need}`.

## Server, setup and accounts

| Method | Path | Body / query |
|---|---|---|
| GET | `/api/status` | name, id, version, library counts; without a login only what a client needs to log in |
| GET | `/api/app` · `/app/hearth.apk` | the Android app's version and download |
| POST | `/api/setup` | `{name, password, pin?}`: the first admin (only while there are no accounts) |
| GET | `/api/setup/state` | the first-run wizard's state: done or not, the name, how many folders and tracks |
| POST | `/api/setup/done` | close the wizard |
| PUT | `/api/setup/name` | `{name}`: the server's name |
| GET / PUT / DELETE | `/api/library/folders` | music folders (PUT/DELETE `{path}`: add or remove one kept in the database) |
| GET | `/api/library/browse` | `?path=`: the folder browser (within `HEARTH_BROWSE_ROOTS`) |
| POST | `/api/login`, `/api/logout` | `{name, password}` or `{pin}` (home network) or `{key}`; sets the session cookie. With FreeIPA the password is checked there first ([users](users.md#freeipa)); 403 with `ipa: true` when FreeIPA refuses (groups, locked), 503 when a linked person's FreeIPA can't be reached. Logging out pauses single sign-on in that browser (cookie `hearth_sso`) |
| GET | `/api/login/sso` | single sign-on: without `Authorization: Negotiate <ticket>` 401 with `WWW-Authenticate: Negotiate`; with a Kerberos ticket logs its person in (session cookie, mutual-authentication token in `WWW-Authenticate`); 404 when not set up |
| GET / PATCH | `/api/me` | who you are and what you may do (`can`), `ipa` / `sso` / `sso_paused` (FreeIPA logins, single sign-on, paused here); PATCH changes your colour, password (not for FreeIPA people), PIN, up-next switch |
| GET | `/api/me/sessions` · DELETE `/api/me/sessions/{id}` | where you're logged in; log one out |
| POST | `/api/me/tokens` | `{label}`: a new API token (shown once) |
| POST | `/api/me/device` | `{label}`: a device token for this app (the Android app) |
| PUT | `/api/me/prefs` | `{zone?, profile?}`: your default zone and appearance profile |
| PUT / DELETE | `/api/me/avatar` | your picture; GET / PUT / DELETE `/api/users/{id}/avatar`: anyone's (changing it: admins) |
| GET / POST | `/api/users` | people (admins); POST `{name, role, password, pin?}` |
| PATCH / DELETE | `/api/users/{id}` | role, password, PIN, disabled / remove |
| GET / DELETE | `/api/users/{id}/sessions` | someone's logins; end them all |
| GET / POST | `/api/devices` | device tokens (admins); POST `{label}` |
| DELETE | `/api/devices/{id}` | revoke a device token |
| GET / PUT | `/api/settings/access` | `{guests}`: guests may listen without logging in; GET also `ipa` (FreeIPA server, groups, realm, `sso`, hourly `check`) |
| GET / PUT | `/api/permissions` | the ability matrix for users and listeners (admins) |
| GET | `/api/people` | everyone with an account, for pictures and names |
| GET / PUT | `/api/updates` | the update notice: newest release, steps for this install, bridge builds; PUT `{enabled}` (admins) |
| POST | `/api/updates/check` | check for a new release now (admins) |

## Library

| Method | Path | Body / query |
|---|---|---|
| GET | `/api/library/stats` | |
| POST | `/api/library/scan` | start a rescan (409 while one runs) |
| GET | `/api/artists`, `/api/albums` | `?q=`, `?artist_id=` |
| GET | `/api/artists/{id}`, `/api/artists/{id}/info`, `/api/artists/{id}/news`, `/api/artists/{id}/appearances` | an artist, its online info, news, albums it appears on |
| GET | `/api/albums/{id}`, `/api/albums/{id}/details`, `/api/albums/{id}/info` | an album with its tracks; file details; online info |
| GET / DELETE | `/api/albums/{id}/art` | the cover; DELETE removes a wrong downloaded one (never refetched) |
| GET / PUT / DELETE | `/api/artists/{id}/image` | the artist's picture; PUT uploads one (≤ 5 MB); DELETE removes a wrong downloaded one |
| GET | `/api/tracks/{id}`, `/api/tracks/{id}/details`, `/api/tracks/{id}/waveform` | a track, its file details, its waveform |
| GET | `/api/tracks/{id}/file` | the original file (range requests, `ETag`); for people, not guests or devices (the Android app's own player) |
| POST | `/api/offline/resolve` | `{albums?, playlists?, tracks?}` (ids): library tracks as the phone keeps them, with size, `version` (changes with the file), `file` and `art` |
| GET | `/api/search?q=` | `&plugins_only=true`: only the results plugins add (their `search` hook) |
| GET | `/api/query?q=` | tracks matching a [search expression](search.md) (`&limit=`) |
| GET | `/api/foryou` | the start page's For you rows for this person |
| GET | `/api/foryou/plugins` | rows plugins add to For you; GET `/api/foryou/plugins/{id}/{item}/tracks` lists one; POST `/api/foryou/plugins/{id}/{item}/play` plays it as you |
| GET / POST | `/api/favorites` | your favourites (with `spotify`: Spotify tracks hearted in Hearth); POST `{kind, id}`, or `{kind: "spotify", item, remove?}` for a Spotify track (`item`: uri, title, artist, album, cover, duration_ms) |
| DELETE | `/api/favorites/{kind}/{id}` | |
| GET / POST | `/api/playlists` | playlists you can see; POST `{name, track_ids?, from_zone?, visibility?}` (from_zone: save a queue) |
| GET / PATCH / DELETE | `/api/playlists/{id}` | one playlist; PATCH name or visibility |
| POST | `/api/playlists/{id}/tracks` | `{track_ids?, album_id?, spotify_items?, spotify?: {kind, id}, from_zone?, position?}`; a playlist's Spotify entries come back with `spotify` (and `id` 0) |
| DELETE | `/api/playlists/{id}/tracks/{index}`, `/api/playlists/{id}/entries/{uid}` | remove by position or by entry id |
| POST | `/api/playlists/{id}/move`, `/api/playlists/{id}/move_entry` | `{from, to}` / `{uid, after?}` |
| GET / POST / DELETE | `/api/library/linked`, `/api/library/linked/{albums\|artists}[/{svc}/{id}]` | streaming items linked into the collection |
| GET | `/stream/{file}` | audio streams for network speakers (random ids, open without login) |

## Metadata, covers, tags

| Method | Path | Body / query |
|---|---|---|
| GET / PATCH | `/api/tracks/{id}/meta` | a track's tags and Hearth's edits |
| PATCH | `/api/tracks/meta` | several tracks at once |
| POST | `/api/tracks/meta/list` | `{ids}`: the tags of several tracks |
| POST | `/api/tracks/write/plan`, `/api/tracks/write` | what writing edits to the files would change; do it `{ids, album_id?, cover, replace_cover}` |
| PATCH | `/api/albums/{id}/meta` | album fields |
| GET | `/api/musicbrainz/releases`, `/api/musicbrainz/releases/{id}` | `?q=`: MusicBrainz releases for filling tags |
| PUT / DELETE | `/api/albums/{id}/cover` | upload a cover (≤ 10 MB) / restore the previous one |
| GET | `/api/albums/{id}/cover/search` | covers from the online sources; thumbnails at GET `/api/covers/search/{token}/{n}/thumb` |
| POST | `/api/albums/{id}/cover/pick` | `{token, n}`: use a search result |
| GET | `/api/covers/versions`, `/api/covers/sources` | kept cover versions; which online sources are on |
| PUT | `/api/settings/discogs` | `{token}`: the Discogs token for cover searches |
| GET / POST | `/api/tags` | tags; POST `{name, category_id, color?, …}` |
| GET / POST | `/api/tags/categories` | categories |
| PATCH / DELETE | `/api/tags/categories/{id}` | |
| GET / PATCH / DELETE | `/api/tags/{id}` | a tag with its items; change; delete |
| POST | `/api/tags/{id}/merge` | `{into}` |
| GET / PUT / DELETE | `/api/tags/{id}/image` | a tag's picture (≤ 5 MB) |
| GET / POST | `/api/tags/of/{kind}/{id}` | tags of an album, track or artist; POST adds one |
| DELETE | `/api/tags/of/{kind}/{id}/{tag}` | |
| GET / POST | `/api/suggestions` | suggestions waiting in Review (metadata ability); POST files one (anyone logged in) |
| POST | `/api/suggestions/{id}/accept`, `/api/suggestions/{id}/reject` | accept as a normal edit (logged, undoable) or reject |

## Zones and playback

| Method | Path | Body / query |
|---|---|---|
| GET | `/api/zones`, `/api/zones/{id}` | the zone state; `position_at_ms` (Unix ms) says when `position_ms` was true, so a playing zone's position now is `position_ms + (now − position_at_ms)` |
| POST | `/api/zones/{id}/queue` | `{album_id?, track_ids?, playlist_id?, tag_id?, query?, spotify?: {kind: album\|playlist\|track\|liked, id}, spotify_items?, mode: replace\|next\|append, start?}`; Spotify tracks become queue entries with `source: "spotify"` and a `uri`, played through a Spotify device |
| DELETE | `/api/zones/{id}/queue[/{index}]` | clear, or remove one by position |
| POST | `/api/zones/{id}/queue/move` | `{from, to}` |
| DELETE | `/api/zones/{id}/queue/item/{uid}` | remove by item id (whoever added it, or those who may reorder) |
| POST | `/api/zones/{id}/queue/move_item` | `{uid, after?}` |
| POST | `/api/zones/{id}/control` | `{action: play\|pause\|play_pause\|stop\|next\|previous}`, `{action:"jump",index}`, `{action:"seek",position_ms}`, `{action:"repeat",mode}`, `{action:"shuffle",enabled}`, `{action:"volume",volume}` |
| POST | `/api/zones/{id}/group` | `{zones:[…]}` or `{outputs:[…]}` |
| POST | `/api/zones/{id}/ungroup` | |
| POST | `/api/zones/{id}/split` | `{output}` |
| POST | `/api/zones/{id}/transfer` | `{to}` |
| POST | `/api/zones/{id}/name` | `{name}`: custom zone name (`""` resets) |
| POST | `/api/zones/{id}/icon` | `{icon}` (`null` resets) |
| POST | `/api/zones/{id}/sleep` | `{minutes?, seconds?, end_of_track}`: the sleep timer (nothing set: off) |
| POST | `/api/zones/{id}/url` | `{url, title?, artist?, art_url?, mode, history?}`: play an address; `history: false` keeps it out of the history, reports and the activity feed (a film's sound from Haven; the queue item shows `no_history`) |
| POST | `/api/zones/{id}/snapshot`, `/api/zones/{id}/restore` | save what the zone plays, and bring it back (Home Assistant's announcements) |
| GET | `/api/zones/{id}/sync` | per output: `clock` (`hearth`, `measured`, `device`), `calibrated_ms`, and for MPD/Sonos while they play `measured` (`method`, `delay_ms`, `drift_ppm`, `accuracy_ms`, `samples`, `span_s`, `stream_start_unix_ms`) |
| GET | `/api/zones/{id}/spectrum` | the live spectrum for the EQ page |
| POST | `/api/zones/{id}/announce` | `{url, volume?, mode?: duck\|pause, chime?}`: play an announcement (TTS, a chime) on top of the music or alone; the music comes back afterwards. http(s) on the local network only, ≤ 10 MB, ≤ 5 min. Answers `{starts_at_ms, duration_ms, mode}`; the zone shows `announcing` while it plays |
| GET / PUT | `/api/zones/{id}/announce/settings` | the zone's announcement defaults `{mode, duck_db, chime, volume}`, plus `max_volume` (PUT: admins) |
| PUT | `/api/zones/{id}/party` | party mode on or off and its rules ([party mode](users.md#party-mode)) |
| DELETE | `/api/zones/{id}/party/requests/{rid}` | take back or skip a request |
| POST | `/api/zones/{id}/party/requests/{rid}/vote`, `/api/zones/{id}/party/requests/{rid}/approve` | vote (again: take it back); approve |
| POST / DELETE | `/api/zones/{id}/listen` | say you're listening in a zone / leave ([shared listening](users.md#shared-listening)) |
| GET / PUT | `/api/settings/playback` | ReplayGain mode and preamp |
| GET / POST | `/api/alarms` | alarms; POST `{id?, enabled, time, days, outputs, source, volume, fade_s}` |
| DELETE | `/api/alarms/{id}` | |
| POST | `/api/alarms/{id}/test` | ring it now |
| GET (WebSocket) | `/api/ws` | sends full zone state on connect, then `zone_changed`, `zone_removed`, `position`, `scan_*` |

## Speakers, devices and bridges

| Method | Path | Body / query |
|---|---|---|
| GET | `/api/outputs` | all devices incl. hidden ones (`enabled`, `zone_id`) |
| POST | `/api/outputs/{id}/enabled` | `{enabled}`: hide/show a device (persisted) |
| POST | `/api/outputs/{id}/volume` | `{volume}` \| `{delta}` \| `{muted}` |
| POST | `/api/outputs/{id}/range` | `{min?, max?}`: the volume range the slider covers |
| PUT | `/api/outputs/{id}/name` | `{name}`: rename an output everywhere (empty: the device's own name) |
| GET / PUT | `/api/outputs/{id}/buffer` | `{mode, ms?}`: the speaker's buffer ([buffer per speaker](speakers.md#buffer-per-speaker)) |
| POST / DELETE | `/api/outputs/{id}/calibration` | start a phone calibration (the signal to play) / forget the result; POST `/api/outputs/{id}/calibration/result` sends the phone's report |
| POST / DELETE | `/api/outputs/{id}/sync-offset` | `{ms}`: fine-tuning by ear / back to 0 |
| GET / PUT / DELETE | `/api/outputs/{id}/eq` | the speaker's EQ |
| GET / PUT / DELETE | `/api/outputs/{id}/correction` | a speaker's correction chain (headroom, bands per channel, speaker setup); DELETE resets it ([correction](room-correction.md)) |
| PUT / DELETE | `/api/outputs/{id}/correction/fir` | upload a WAV/FLAC impulse response for the convolution stage (≤ 16 MB), or remove it |
| POST / DELETE | `/api/outputs/{id}/test-tone` | the level test signal (pink noise): confirmed level, at most −20 dBFS and 30 s, idle ungrouped speaker only |
| GET / POST | `/api/eq/presets` | EQ presets; POST makes one |
| GET / PATCH / DELETE | `/api/eq/presets/{id}` | |
| GET / PUT / DELETE | `/api/eq/assignments` | EQ for an album or a track on a speaker, yours or the household's (`{album_id?, track_id?, output_id, preset_id?, eq?, mode?}`) |
| GET | `/api/eq/assignments/track/{id}` | which EQ applies to a track |
| GET | `/api/sonos/household` | Sonos players and stereo pairs (all households) |
| POST | `/api/sonos/pair` | `{left, right}` output ids: bond two identical speakers |
| PUT | `/api/sonos/pair/levels` | `{output, left, right}`: how loud each speaker of a stereo pair plays under the pair's volume (0–100 each; the household lists them as `levels`) |
| POST | `/api/sonos/separate` | `{output}`: split a stereo pair |
| GET / PUT | `/api/settings/snapcast` | Snapcast server: `{enabled, port, codec: flac\|pcm, announce}` (PUT: any of them); GET adds `running`, `announced`, `error` and the connected `clients` |
| GET | `/api/endpoint` | the browser-speaker page's connection details |
| GET | `/api/bridges` | bridges (connected or remembered) with their cards and inputs, plus `server` (this server's own devices) |
| PUT / DELETE | `/api/bridges/{id}` | `{name}` (empty: the name it reports) / forget a bridge that isn't connected |
| PUT | `/api/bridges/{id}/devices/{dev}` | `{enabled?, name?, format?, device_volume?}` for a card (`format`: f32, s24, s16, flac; `device_volume`: use the card's own mixer) or input; `server` = this server's devices |
| PUT | `/api/bridges/{id}/display` | the bridge's screen: `{on?, output?, rotate?, brightness?, sleep_minutes?, appliance?, view?}` |
| PUT | `/api/bridges/{id}/controls` | `{enabled}`: buttons, knob and remote |
| POST | `/api/bridges/{id}/power` | `{action: restart\|shutdown}` |
| POST | `/api/bridges/{id}/update` | update the bridge to the build the server offers |
| GET | `/api/bridge-builds` · `/bridge/{arch}/hearth-bridge` | bridge builds offered as updates; the download |
| GET | `/api/serial` | USB serial devices on bridges and firmware updates (admins); GET `/serial/flash/{file}` serves a firmware image to a bridge |

## Inputs, recording, ripping, Review

| Method | Path | Body / query |
|---|---|---|
| GET | `/api/inputs` | live inputs (`kind: system\|input\|browser`, rate, bits, `active` = recording, `blocked_zones`); `?all=true` adds this server's inputs that are off |
| POST | `/api/inputs/{id}/enabled`, `/api/inputs/{id}/name` | `{enabled}` / `{name}` (empty: the device's name) for this server's audio inputs |
| POST | `/api/zones/{id}/input` | `{id}`: play a live input in a zone now; the queue stays (it goes in before the track being heard, which resumes where it was; a live item being heard is swapped) |
| GET | `/api/inputs/{id}/art` | the cover of what plays on an input |
| GET / PUT | `/api/recognition` | `{key?, silence_db?, silence_ms?}`: the AcoustID key and silence detection |
| PUT | `/api/inputs/{id}/recognition` | recognition on or off for an input |
| GET / POST | `/api/media` | physical media (records, tapes, CDs) |
| DELETE | `/api/media/{id}` | |
| PUT | `/api/inputs/{id}/media`, `/api/inputs/{id}/medium` | `{default?, allowed}`: which media an input plays / `{medium}`: what's on it now |
| GET / DELETE | `/api/history` | recently heard on inputs; DELETE clears it |
| GET / DELETE | `/api/history/{id}` | one entry; GET `/api/history/{id}/art` its cover |
| GET / PUT | `/api/history/settings` | `{days}`: how long it's kept |
| POST / DELETE | `/api/inputs/{id}/record` | start / stop recording an input |
| GET | `/api/recordings` | recordings running now |
| GET / PUT | `/api/settings/recording` | `{silence_stop_s, max_s}` |
| GET | `/api/rips` | CD drives and their discs |
| POST | `/api/rips/{id}/rip`, `/api/rips/{id}/cancel`, `/api/rips/{id}/eject` | |
| GET / PUT | `/api/settings/ripping` | `{off, review, eject, secure, offset?}` |
| GET / PUT | `/api/settings/import` | `{music_dir?, pattern, folder_cover}` |
| GET | `/api/drafts` | Review: recordings and rips waiting to be imported |
| GET / PUT / DELETE | `/api/drafts/{id}` | one draft; edit its tags; discard it |
| GET / PUT / DELETE | `/api/drafts/{id}/cover` | its cover; GET `/api/drafts/{id}/cover/search` and POST `/api/drafts/{id}/cover/pick` as for albums |
| POST | `/api/drafts/{id}/musicbrainz` | fill its tags from a MusicBrainz release |
| POST | `/api/drafts/{id}/import` | import it into the music folder |
| GET | `/api/drafts/{id}/waveform`, `/api/drafts/{id}/trim` | the recording editor's waveform and trim suggestions |
| PUT | `/api/drafts/{id}/parts` | the recording editor's track boundaries |
| POST | `/api/drafts/{id}/recut` | cut a recording again whose cut failed (state `problem`, no tracks): in the background, state `cutting`, from the kept plan or the silences |
| GET | `/api/drafts/{id}/tracks/{track}/audio`, `/api/drafts/{id}/session/audio` | listen to a track or the whole recording |
| POST | `/api/drafts/{id}/play` | play a draft in a zone |

## History and reports

| Method | Path | Body / query |
|---|---|---|
| GET / DELETE | `/api/plays` | your plays (admins: everyone's); DELETE a time range |
| GET / DELETE | `/api/plays/{id}` | one play; GET `/api/plays/{id}/art` its cover |
| GET / PUT | `/api/plays/settings` | what counts as a play, how long they're kept |
| POST | `/api/me/plays` | `{device, plays: [{track_id, started, played_ms}]}`: what the phone's own player played (also hours later), into your history |
| GET | `/api/reports/{kind}` | reports (top artists, albums, tracks, by time, year in review, people) |
| GET | `/api/activity` | the activity feed |
| GET | `/api/changelog` · POST `/api/changelog/{id}/undo` | admins' changes, and undoing one ([change log](users.md#change-log)) |
| PUT | `/api/changelog/settings` | `{days}`: how long entries are kept |
| GET / PUT | `/api/zone-limits` | limits per speaker for roles or people (admins) ([zone limits](users.md#zone-limits)) |

## Appearance

| Method | Path | Body / query |
|---|---|---|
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

## Streaming, radio and Spotify

| Method | Path | Body / query |
|---|---|---|
| GET | `/api/services` | the streaming services' status (Spotify included) |
| POST / DELETE | `/api/services/tidal` | TIDAL `{client_id, client_secret, country}` (validated; secret never returned) / remove |
| GET | `/api/services/{svc}/search?q=`, `/albums/{id}`, `/artists/{id}` | catalog |
| POST | `/api/zones/{id}/play_service` | `{service, kind: album\|track, id, start}`: TIDAL on Sonos zones only |
| GET | `/api/radio/search?q=` | Radio Browser directory |
| GET / POST / DELETE | `/api/radio/stations[/{uuid}]` | favourite stations |
| POST | `/api/zones/{id}/radio` | station object: plays through Hearth on any zone |
| GET / PUT | `/api/spotify` | the Spotify account (no tokens) and its devices; PUT `{client_id}` |
| GET | `/api/spotify/login?origin=` · `/api/spotify/callback` | starts the account login (PKCE): redirects to Spotify; the callback finishes it |
| DELETE | `/api/spotify/account` | log out of Spotify |
| PUT | `/api/spotify/devices` | `[{output, name}]`: which speakers appear in the Spotify app (at most 8) |
| PUT | `/api/spotify/options` | Partial update of `{volume_follows, allow_recording, listener}`; `listener` (a user id or null) is whose history Spotify's plays go into, and setting it gives them the earlier unowned ones |
| GET (WebSocket) | `/api/spotify/devices/{id}/socket?key=` | a device's player page (its secret key only) |
| GET | `/api/spotify/library`, `/api/spotify/playlists/{id}` | the account's saved albums and playlists |
| GET | `/api/spotify/saved` | the Spotify account's library as Hearth mirrors it: `albums` (with `added_at`), `artists`, `playlists`, and the sync `state` (`synced_at`, `syncing`, `error`, counts); empty without a connected account |
| POST | `/api/spotify/sync` | read the Spotify library again now (Sync now) |
| GET | `/api/spotify/check` | Check access (admins): every Web API call the library needs, tried read-only (`checks`: name, path, ok, result), the granted scopes and those still `missing_scopes` (also in GET `/api/spotify`; log in again for them) |
| POST | `/api/zones/{id}/spotify/play`, `/api/zones/{id}/spotify/transfer` | play Spotify items on a zone's Spotify device / move Spotify playback there |

## Home Assistant and linked apps

| Method | Path | Body / query |
|---|---|---|
| GET / POST | `/api/links` | linked apps: an app asks for access (POST, no login), admins list requests and links ([Home Assistant](home-assistant.md#linking)) |
| GET / DELETE | `/api/links/{id}` | the app polls for its token / an admin denies; POST `/api/links/{id}/approve` approves; DELETE `/api/linked/{id}` unlinks |
| GET / PUT | `/api/homeassistant` | Home Assistant's address and token (the token is never returned), plus PUT `/api/homeassistant/outputs` (which players) and POST `/api/homeassistant/test` (admins) |


### Browser extension

The [browser extension](browser-extension.md) links like any app (POST `/api/links` with
`app: "Hearth for Firefox"` or `"Hearth for Chromium"`), then opens the WebSocket
`/api/endpoint?key=<token>` and speaks the endpoint protocol (one message per frame, see
`crates/hearth-core/src/proto.rs`). Its Hello says `capture: true, playback: false,
kind: "browser-tab"`: it becomes the live input `ep:<id>` of kind `browser`, named after the
Hello's `name`. It plays that input with POST `/api/zones/{id}/input`, sends `CaptureData`
between `CaptureStart` and `CaptureStop` and what plays as `InputMeta`, and pings every 5 s.

## Plugins

| Method | Path | Body / query |
|---|---|---|
| GET / POST | `/api/plugins` | installed plugins and built-ins (admins); POST uploads a plugin `.zip` |
| PUT / DELETE | `/api/plugins/{id}` | switch on or off, approve permissions, settings, who may use it / remove it (`?keep_data=true` keeps its data) |
| GET | `/api/plugins/active` | the plugins this person's web app loads |
| GET | `/api/plugins/{id}/storage/{user\|shared}` | a plugin's stored keys |
| GET / PUT / DELETE | `/api/plugins/{id}/storage/{user\|shared}/{key}` | a plugin's small JSON values |
| any | `/api/plugins/{id}/r`, `/api/plugins/{id}/r/{path}` | a plugin's own routes, answered by its server part ([writing plugins](plugins/backend.md)); the ones of the plugins that come with Hearth are below |
| GET | `/plugins/{id}/{path}` | a plugin's web files |

## Plugin routes

The routes the plugins that come with Hearth answer (while they're switched on). Who may call
them is set by the plugin's `routes` rule ([manifest](plugins/manifest.md)).

| Plugin | Method | Path | What it does |
|---|---|---|---|
| `mixes` | GET | `/api/plugins/mixes/r/foryou` | your mixes for For you |
| `mixes` | GET | `/api/plugins/mixes/r/foryou/{item}/tracks` | one mix's tracks |
| `mixes` | POST | `/api/plugins/mixes/r/refresh` | make your mixes again |
| `mixes` | GET / POST | `/api/plugins/mixes/r/smart` | smart playlists you can see; POST makes one `{name, query, sort, limit_count?, limit_minutes?, shared}` |
| `mixes` | POST | `/api/plugins/mixes/r/smart/preview` | how many tracks a smart playlist would have, with a sample |
| `mixes` | GET / PUT / DELETE | `/api/plugins/mixes/r/smart/{id}` | one smart playlist; change or delete (owner or admin) |
| `mixes` | GET | `/api/plugins/mixes/r/smart/{id}/tracks` | its tracks now |
| `mixes` | GET | `/api/plugins/mixes/r/radio/seed` | what a radio would start from |
| `mixes` | POST | `/api/plugins/mixes/r/radio/follow`, `/api/plugins/mixes/r/radio/stop`, `/api/plugins/mixes/r/radio/steer` | start a radio on a zone, stop it, steer it (More / Less like this) |
| `mixes` | GET | `/api/plugins/mixes/r/radio/{zone}` | the radio on a zone |
| `roomcorrection` | GET | `/api/plugins/roomcorrection/r/info`, `/api/plugins/roomcorrection/r/sweep` | the measuring settings; the sweep signal |
| `roomcorrection` | POST | `/api/plugins/roomcorrection/r/measure` | start a measurement |
| `roomcorrection` | POST | `/api/plugins/roomcorrection/r/measure/{id}/part`, `/api/plugins/roomcorrection/r/measure/{id}/analyse` | a recorded part (a browser microphone); analyse it |
| `roomcorrection` | POST | `/api/plugins/roomcorrection/r/upload/{token}/part` | a part of a recording uploaded in pieces |
| `roomcorrection` | GET | `/api/plugins/roomcorrection/r/measurements` | measurements |
| `roomcorrection` | GET / DELETE | `/api/plugins/roomcorrection/r/measurements/{id}` | one measurement |
| `roomcorrection` | POST | `/api/plugins/roomcorrection/r/fit`, `/api/plugins/roomcorrection/r/apply` | fit a correction towards a target; apply it to the speaker |
| `roomcorrection` | GET / PUT / DELETE | `/api/plugins/roomcorrection/r/calibration` | the microphone's calibration file |
| `roomcorrection` | POST | `/api/plugins/roomcorrection/r/import/text`, `/api/plugins/roomcorrection/r/import/fir` | import filters (REW and others; a FIR) |
| `roomcorrection` | GET | `/api/plugins/roomcorrection/r/pair` | `?output=`: whether the speaker is a Sonos stereo pair, its speaker levels |
| `roomcorrection` | PUT | `/api/plugins/roomcorrection/r/pair/levels` | `{output, left, right}`: the pair's speaker levels (0–100) |
| `roomcorrection` | POST | `/api/plugins/roomcorrection/r/levels/compare`, `/api/plugins/roomcorrection/r/levels/next` | matching a pair's sides: each side's level from two measurements; the next levels to try |
| `knob` | POST | `/api/plugins/knob/r/flash` | update the knob's firmware |
| `mcp` | POST | `/api/plugins/mcp/r/mcp` | the MCP server (JSON-RPC) for AI tools ([AI tools](ai-mcp.md)) |
