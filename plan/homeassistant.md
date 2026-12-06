# Plan: Home Assistant integration

Status: **all phases done** (1–6, 2026-11-28); the built-in plugin registration came with plugins phase 7 (2026-11-29)

## Context
You want Hearth and Home Assistant (HA) to work together. You postponed this earlier and are
picking it up now.

**Your decisions (2026-11-28):**
- **HA controls Hearth:**
  - each zone is a `media_player` in HA;
  - Hearth's library is in HA's media browser;
  - services, sensors and events for automations.
- **Announcements and TTS:** HA can play announcements and TTS on Hearth zones. The music ducks
  or pauses, then continues.
- **HA players as Hearth outputs:** `media_player` entities that only HA can reach become
  Hearth outputs, and Hearth sends them its stream.
- **Delivery:** a **custom integration** (Python), kept in this repo and installable through
  HACS. No MQTT.
- **Not wanted:** Hearth reacting to HA, such as amplifier power or doorbell ducking. That
  could be a plugin later.

**Already in place:**
- **API and live events:**
  - the REST API (`src/api.rs`);
  - the WebSocket `/api/ws`, which pushes zone changes, positions, scans, drafts and rips
    (`src/events.rs`);
  - this covers almost everything a `media_player` needs.
- **API tokens** (`src/auth.rs`): Settings → Account creates named tokens ("e.g. Home
  Assistant"), sent as `Authorization: Bearer`. They act with their user's role and
  permissions (`src/permissions.rs`).
- **mDNS:** the `mdns_sd` crate is already used to find Cast and MPD devices. Hearth doesn't
  announce itself over mDNS yet. Bridges find it over UDP 9332, which HA doesn't speak.
- **Streams:** zone audio as an HTTP live stream (`src/stream.rs`), already used for MPD and
  UPnP outputs. Outputs that buffer on their own (UPnP, MPD) aren't sample-synced, and HA
  players would be the same.
- **Zones and grouping** (`src/zone/`): grouping, queue, shuffle/repeat, sources (library,
  radio, live inputs, playlists).

## Design

### Hearth announces itself
- **mDNS:** Hearth announces `_hearth._tcp.local.` with its port, the HTTPS port, its version
  and a stable server id (TXT records). HA's integration lists it in `zeroconf`, so HA offers
  "Hearth found".
- **Setting:** `mdns_announce = true` in `hearth.toml`, on by default.

### The HA integration (`custom_components/hearth/`)
- **Where:** at the **repository root** with a `hacs.json`, because HACS installs only from
  there. It is Python and follows HA's integration rules: config flow, `DataUpdateCoordinator`
  with push, translations, diagnostics.
- **Setting up:**
  - discovered over mDNS, or the address entered by hand;
  - the login is a **link request**: HA asks Hearth for access, an admin approves it in
    Hearth (a toast and Settings → Account → Linked apps), and Hearth issues a token for HA;
  - pasting an existing API token works too;
  - the token is stored in HA's config entry, and reauth runs if it's revoked.
- **Live updates:** one WebSocket connection to `/api/ws` (`iot_class: local_push`). It
  reconnects with backoff, and the entities show "unavailable" while Hearth is away.
- **Entities:**

| Entity | What it does |
|---|---|
| `media_player.<zone>` (one per zone) | play, pause, stop, next/previous, seek, volume set/step/mute, shuffle, repeat, source (live inputs, radio favourites), **grouping** (`join`/`unjoin`, `group_members`), now playing (title, artist, album, cover, position, length), **browse media**, **play media** with enqueue modes, **announce** |
| `sensor.hearth_library` | tracks, albums, artists (attributes); state = tracks |
| `binary_sensor.hearth_scanning` | a library scan is running |
| `sensor.hearth_review` | drafts waiting in Review (recordings, rips) |
| `sensor.hearth_<drive>_rip` | a CD drive's state and progress (when there are drives) |
| `switch.<zone>_party_mode` | party mode on a zone |

- **Stable ids:** a zone's entity follows its *home output*, so grouping and ungrouping don't
  create new entities. A grouped zone shows its members in `group_members`. **Phase 1 checks**
  that zone ids are stable across restarts and grouping, and adds such an id if needed.
- **Covers:** HA fetches covers through the integration with the token
  (`media_image_remotely_accessible = False`), so they don't need to be public.
- **Media browser:** Albums, Artists, Playlists, Tags, Radio, Live inputs, Favourites, For you.
  It pages, and has thumbnails.
  - `play_media` takes `hearth://album/<id>`, `…/track/<id>`, `…/playlist/<id>`,
    `…/radio/<id>`, `…/input/<id>` and plain HTTP(S) URLs.
  - Enqueue modes: `play` / `replace` / `next` / `add` map onto the queue API.
  - HA's other media sources (local media, radio browser) work too, because they arrive as
    URLs.
- **Services:**
  - `hearth.play_search`: play the best match of a search, in Hearth's search syntax;
  - `hearth.set_party_mode`;
  - `hearth.snapshot` / `hearth.restore`: save and restore a zone's queue, position and
    volume, for automations.
- **Events on HA's bus:**
  - `hearth_track_started` / `hearth_track_ended` (zone, track);
  - `hearth_draft_added`;
  - `hearth_rip_finished`.

  They can be used as automation triggers.
- **Permissions:** the HA token acts as its user. With a "user" or "listener" role, HA can do
  only what that role allows, including the multi-user zone limits (phases 7–11). The setup
  hint recommends an admin-approved link with the user role.

### Announcements and TTS
- **In Hearth's player:** an **announcement layer**.
  - `POST /api/zones/{id}/announce {url, volume?, mode?}` fetches the audio (MP3, WAV, FLAC,
    OGG: whatever HA's TTS produces), decodes it and plays it **on top of** the zone's audio.
  - The music **ducks** (default −20 dB, set per zone) or **pauses** and then continues.
  - An optional short chime plays first.
- **Volume:**
  - per zone, absolute or relative to the music, **capped** (`announce_max_volume`, default
    60%);
  - a zone that is off or idle plays it at the announcement volume and goes back afterwards.
- **Several zones:** an announcement to several zones (or a group) starts at the same moment
  on all of Hearth's own outputs, using the same reference clock as group sync. Outputs that
  buffer on their own (UPnP, MPD, Cast, HA players) start as soon as they can.
- **Where it goes in the chain:** after the content EQ, before room correction and the speaker
  setup when those exist. So announcements are corrected too, but album EQ doesn't colour them.
- **Safety:**
  - only callers with the zone-control right;
  - URLs only `http(s)`, with a size and length limit (e.g. 10 MB / 5 min);
  - Hearth's own address and private ranges only for HA's URL (HA serves TTS on the LAN);
  - announcements are never recorded or counted as plays.
- **The HA side:** `media_player.play_media` with `announce: true`
  (`MediaPlayerEntityFeature.MEDIA_ANNOUNCE`). So `tts.speak`, Assist responses and
  automations with "announce" just work on Hearth zones.

### HA media players as Hearth outputs
- **Settings → Home Assistant:**
  - HA's address and a **long-lived access token**, kept in the settings database, never in
    `hearth.toml` or logs;
  - "Test connection";
  - a list of HA's `media_player` entities to use as outputs. **None are on by default.**
  - The list leaves out Hearth's own zones (integration `hearth`). It marks entities Hearth
    already drives natively (Sonos, Cast, DLNA, MPD) as "already available directly".
- **Output kind `ha`:** like the MPD and UPnP outputs.
  - **Playing:** Hearth tells HA `media_player.play_media` with the zone's stream URL.
  - **Volume:** `volume_set` / `volume_mute`.
  - **State:** HA's WebSocket API (`subscribe_entities`). When someone else takes the player
    over, Hearth sees it, and the output leaves the zone.
- **Stream format:** FLAC or WAV first, as for MPD/UPnP. If a common player (e.g. Alexa
  Media, some TVs) only takes MP3/AAC, that is noted, and an encoder is decided separately.
  No GPL/LGPL encoder is added without asking.
- **Sync:** not sample-synced. The latency is measured or set like for MPD/UPnP (group sync
  part B), so groups line up roughly.
- **Silent tests:** tests use a fake HA WebSocket server. A real HA player is never driven by
  tests.

### And the plugin system
- **Built-in plugin:** the Hearth side (Settings → Home Assistant, the `ha` output kind, link
  requests) registers as a built-in plugin once the plugin system exists (plugins plan, phase
  7), so it can be switched off.
- **Core:** the announcement layer and mDNS stay core, because zones and other apps use them
  too.

## Phases (each committed when you say so)

0. **Housekeeping.** Save this plan as `plan/homeassistant.md`.

1. **Hearth groundwork.**
   - The mDNS announcement.
   - Stable zone ids for HA (checked; added if needed).
   - Link requests: request, approve, a token issued, Settings → Account → Linked apps.
   - Play-a-URL on a zone.
   - API gaps found while mapping `media_player` features (enqueue modes, browse paging,
     snapshot/restore).
   - **Tests:** API suite (link flow, approval, revocation, play URL, snapshot/restore) and a
     unit test of the mDNS TXT records.

   **Done, as built (2026-11-28):**
   - **mDNS** (`src/announce.rs`): `_hearth._tcp` with TXT `id` (a stable server id, made once
     and kept in the settings database), `version`, `api` = 1 and `https_port`. Config
     `mdns_announce` (default on); the test servers set it off. `/api/status` also gives `id`
     and `server_name`, also before logging in.
   - **Stable ids:** zone ids (`zone-N`) change with restarts and grouping, so every zone
     snapshot now has `home`, its first speaker's output id, which survives grouping and
     ungrouping. The integration makes a media player per *speaker* (as HA does for Sonos)
     and follows its zone through `home` and the zone's outputs.
   - **Link requests** (`src/links.rs`): `POST /api/links` (no login) gives an id, a poll
     secret and a six-digit code; `GET /api/links/{id}?poll=` says pending, approved (the token,
     handed out once), denied or expired (10 minutes). Admins list them (`GET /api/links`),
     approve one for a person (`POST /api/links/{id}/approve {user_id}`), deny it, and unlink
     an app (`DELETE /api/linked/{id}`). The token is a session of kind `link`, acting as that
     person with their role and zone limits. At most 10 requests wait, 3 per address. A
     `links_changed` event toasts admins wherever they are.
   - **Where (your call, conservative):** Linked apps sits in **Settings → Users and roles** next to
     devices and permissions, because only admins approve links. The plan said Settings →
     Account.
   - **Only with users:** a server without users has no link requests (409): it's open, or the
     integration asks for the access key.
   - **Play an address:** `POST /api/zones/{id}/url {url, title?, mode}`, http(s) only, plays
     or queues (replace, next, append) an audio file or stream; the title defaults to the
     file name.
   - **Save and restore:** `POST /api/zones/{id}/snapshot` keeps the zone's queue, track,
     position, play state, shuffle, repeat and speaker volumes in memory (by its home speaker);
     `POST /api/zones/{id}/restore` puts them back, within the person's rights and limits.
   - **Gaps checked:** enqueue modes already existed (replace, next, append). Paging the
     browser is done in the integration (long lists split by first letter), so the API stayed
     as it is.
   - **Tests:** `links` (36 checks), `linksgui` (the Linked apps page), unit tests for the TXT
     records, the server id and link codes.

2. **The integration: setup and players.**
   - `custom_components/hearth/` with `manifest.json` (zeroconf), config flow (discovered or
     manual; link request or token), reauth, the WebSocket coordinator.
   - `media_player` per zone: controls, now playing, covers, grouping, sources.
   - `hacs.json`.
   - **Tests:**
     - `pytest-homeassistant-custom-component` in the test container against a real test
       Hearth server (silent fake devices);
     - config flow, entities appear, controls round-trip, grouping, reconnect.

   **Done, as built (2026-11-28):**
   - **Where:** `custom_components/hearth/` at the repository root, with `hacs.json`, so HACS
     installs it from this repository. Tested with Home Assistant **2026.10.4**.
   - **Setting up:** found over mDNS (asks to confirm; the server's id is the entry's unique
     id, so a new address only updates it) or entered by hand (host, port, HTTPS). Then:
     - a server **with users**: a menu, **Link** (the progress step shows the code; Home
       Assistant polls until an admin approves or denies it in Hearth, or 10 minutes pass) or
       **Enter an API token**;
     - a server with only an **access key**: the key;
     - an **open** server: nothing.
   - **Is a token still good?** Checked with `/api/me` (a person, a device or the key),
     because a wrong token from the home network still gets in as a guest when guests are on.
     A token that stops working starts **reauth** (the same login choices; the entry reloads
     with the new token).
   - **Live updates:** one WebSocket (`local_push`): zone changes, positions (only jumps
     update the state), speakers, scans, drafts, CD drives, inputs. It reconnects with backoff
     (2 s to 60 s) and reads everything again; meanwhile the entities are unavailable. A small
     ping every 30 s notices a dead connection.
   - **A media player per speaker**, not per zone (your call, conservative): zones come and
     go with grouping, speakers don't, as with Sonos in Home Assistant.
     - Its own **volume and mute**; the **zone's** state, now playing (title, artist, album,
       length, position; what a live input's source reports; a radio stream's song), queue
       length, shuffle, repeat.
     - **Covers** are fetched through the integration with the token (they need a login).
     - **Sources:** live inputs and saved radio stations ("Radio: …").
     - **Grouping:** `join` groups the speakers in Hearth, `unjoin` splits one off;
       `group_members` lists the zone's speakers.
     - Each speaker is its own device, under the server's device.
   - **Tests:** suites `ha` (the server without users) and `halogin` (with users), in Home
     Assistant's own test harness (`tests/ha`, pinned in `tests/ha/requirements.txt`; the
     runner sets up `tests/ha/.venv` with uv on first use and skips, saying so, when it can't).
     They cover setup by hand and by discovery, entities and devices, every control, grouping,
     sources, track events, reconnecting, linking, a denied link, tokens, reauth and a login
     refused at startup. Silent virtual outputs only.

3. **Media browser, play media, services, sensors, events.**
   - The browse tree and `play_media` with enqueue modes.
   - `hearth.*` services, the sensors and switches, events on HA's bus, diagnostics.
   - **Tests:** browse paging, playing each kind of item, every service, events fired on fake
     zone changes.

   **Done, as built (2026-11-28):**
   - **Media browser:** Albums, Artists, Playlists, Tags, Radio, Live inputs, Favourites, For
     you (recently added, played lately, you might like, new to you), plus Home Assistant's own
     media sources when they are loaded. Albums and artists are split by first letter when
     there are more than 200. Covers come through the integration.
   - **Play media:** `hearth://album|track|playlist|tag|artist|radio|input/<id>`,
     `hearth://search/<query>` (Hearth's search syntax), plain http(s) addresses and media
     sources (resolved to an address). An artist plays their albums, then their tracks on
     other albums. Enqueue: play and replace replace the queue, next plays next, add goes to
     the end.
   - **Services:** `hearth.play_search` (query, enqueue), `hearth.set_party_mode`,
     `hearth.snapshot` and `hearth.restore` (saved in Hearth, by the zone's home speaker).
   - **Sensors and switches:** Library (tracks; albums, artists, hours as attributes), Drafts in
     Review, one per CD drive (state, album, track, progress), Scanning library, and Party mode
     per speaker (for its zone).
   - **Events:** `hearth_track_started` / `hearth_track_ended` (zone, home speaker, entity,
     title, artist, album, track id), `hearth_draft_added` (count), `hearth_rip_finished`
     (drive, album, draft id).
   - **Diagnostics:** the server's status, zones, speakers, drafts, drives and input names,
     without the token.
   - **Not yet:** announcements (`announce: true`) belong to phase 4, so the players don't
     claim that feature.
   - **Tests:** in the `ha` suite: browsing (letters, covers, playlists, For you), playing each
     kind of item with the enqueue modes, every service, the party switch, the scanning sensor,
     a test draft (count and event), diagnostics.

4. **Announcements.**
   - The announcement layer in the player: duck or pause, then continue; chime; volume and cap;
     several zones together.
   - `POST /api/zones/{id}/announce`.
   - `announce: true` in the integration.
   - **Tests:**
     - **Unit:** the mixer and ducking levels, measured digitally on the null output.
     - **API suite:** announce while playing, idle and grouped; limits; refused URLs.
     - **HA suite:** `tts`-style `play_media` with `announce`.
     - Silent fake devices only.

   **Done, as built (2026-11-28):**
   - **`src/announcements.rs`** (`src/announce.rs` was already the mDNS announcement): the
     clip (mono, 48 kHz), fetching (http/https, ≤ 10 MB, ≤ 5 min, local addresses only unless
     `announce_allow_public`), decoding (`Decoder::open_bytes`), the chime, ducking and mixing,
     the per-output gain, shared start times, per-zone settings (`announce_zones` in the
     settings database, by the zone's home speaker).
   - **The player:** `Cmd::Announce`. While playing in duck mode, each output mixes the clip
     in after the content EQ and before the room correction chain (`write_to`), at its play
     time; an output that buffers far ahead (Sonos, MPD) starts it at its first chunk written
     after the request. A zone that plays nothing, or pause mode, plays it alone (silence with
     the clip, the zone stays stopped/paused and its queue untouched), then the music goes on.
     Several requests queue up; anything that changes playback ends an announcement played
     alone. The zone shows `announcing` (mode, end, pending) meanwhile.
   - **API:** `POST /api/zones/{id}/announce`, `GET/PUT /api/zones/{id}/announce/settings`;
     the announce route needs the Control ability, honours view-only zones and quiet hours,
     and its volume never exceeds the person's zone limit. Config: `announce_max_volume`
     (60), `announce_allow_public` (false).
   - **Integration:** `MEDIA_ANNOUNCE` advertised; `play_media` with `announce: true`
     resolves media sources (TTS) and calls the announce route; an optional
     `extra.volume` (0–1 or 0–100).
   - **Tests:** `announcements::tests` (ducking levels and ramps, mixing, later starts,
     local addresses, WAV decoding, chime, shared starts); suite `announce` (levels read
     from the virtual outputs through a test-only `GET /api/test/levels/{output}` with
     `HEARTH_TEST_LEVELS=1`: duck depth, the cap at 60, pause and resume, an idle zone,
     two in a row, grouped speakers together, two zones sharing a start, refusals,
     settings and the chime); HA `test_announce.py`.
   - **Decisions (conservative):**
     - Speakers with their own volume (Sonos, MPD, Cast, hardware volume) play an
       announcement at most as loud as they're set: Hearth never turns a device up.
     - A muted speaker stays silent for announcements.
     - Only addresses on this machine and the LAN by default (HA serves TTS there).
     - "Relative" volume means the speaker's current volume (capped); there is no
       separate relative-dB setting.
     - A zone playing a speaker's own service (TIDAL on Sonos) skips announcements:
       Hearth isn't in that audio path.
     - Idle zones in several rooms start as soon as each can (Hearth's own outputs in
       one zone are sample-aligned; across idle zones they share the start time asked).
     - The per-zone settings have an API but no page yet; the web UI comes with phase 6.

5. **HA players as outputs.**
   - Settings → Home Assistant (address, token, test, entity picker).
   - The `ha` output kind: play the stream, volume, state, taken-over detection.
   - Hearth's own and native devices filtered out.
   - **Tests:** a fake HA WebSocket/REST server (entities, `play_media` calls asserted, state
     changes), the output in a zone, a takeover.

   **Done, as built (2026-11-28):**
   - **`src/homeassistant.rs`:** HA's address, token and chosen players in the settings
     database (`kv` key `homeassistant`); the token is never returned by the API or logged.
     One blocking WebSocket client (tungstenite, TLS through rustls with the webpki roots)
     per server: `auth`, `config/entity_registry/list` (which integration each player
     belongs to), `subscribe_entities` (full states, then diffs), `get_config`, a ping every
     30 s. Reconnects with a growing pause (2 → 60 s); after 30 s without HA its players leave
     Hearth until it's back.
   - **Output kind `ha` (`src/output/ha.rs`):** a live 16-bit WAV stream (up to 48 kHz,
     resampled above), `media_player.play_media` with it (`media_content_type: music`),
     `media_stop` on stop, `volume_mute` + `volume_set` for the volume. Volume and mute
     changed in HA are taken over (`note_device_level`). Position reports
     (`media_position` + `media_position_updated_at`) feed devsync like MPD's; the output
     can be calibrated like MPD/UPnP.
   - **Takeovers:** once the player confirmed it plays Hearth's stream, another
     `media_content_id` or the state `off`/`unavailable` lets it go: the next write fails, so
     the zone drops the output, and Hearth doesn't send it back.
   - **The list:** Hearth's own entities (integration `hearth`) are never listed or used;
     Sonos, Cast, DLNA, MPD and UPnP players are marked as "already available directly"
     but can still be chosen. None are on by default.
   - **API:** `GET/PUT /api/homeassistant` (address, token; an empty token disconnects),
     `POST /api/homeassistant/test`, `PUT /api/homeassistant/outputs`. All, reading
     included, need the Settings ability (the handler checks; the permission layer marks
     the prefix dynamic). Event `home_assistant_changed`.
   - **Web:** Settings → Home Assistant (address, token, Test connection, Save, Remove
     token, status, the player list with checkboxes); "Home Assistant players" in Settings →
     Devices; health and the network-speaker note treat `ha` like MPD.
   - **Tests:** `tests/fakes/fake_ha.py` (REST and WebSocket on one port, three players:
     one of HA's own, a Sonos, Hearth's own; it fetches the stream it is told to play and
     counts what arrives; controls for a takeover, a volume change, switching off) and the
     `haoutputs` suite: setup, a wrong token, the list, the output, play_media with the
     stream, 16-bit ≤ 48 kHz audio arriving, volume and mute both ways, stop, the takeover,
     switching off, the token never in the API or the log. `permissions` checks that reading
     the settings is refused to users; unit tests for addresses, entity diffs and storage.
   - **Decisions for you:** no MP3/AAC encoder (players that only take those can't play yet;
     adding one is your call, and no GPL/LGPL encoder without asking); `https://` needs a
     publicly signed certificate (self-signed ones are refused; use `http://` on the LAN);
     players Hearth drives natively stay choosable, only marked.

6. **Documentation and plugin registration.**
   - `docs/home-assistant.md`: install via HACS, setup, entities, automations and TTS
     examples, outputs.
   - README feature list.
   - Registered as a built-in plugin if the plugin system is in by then.

   **Done, as built (2026-11-28):** `docs/home-assistant.md` (installing through HACS,
   linking, entities, media browser, services, events, announcements and TTS with two
   automation examples, HA's players as Hearth speakers with their limits); linked from the
   docs index, the README (feature list and docs table) and `docs/speakers.md`. **Deferred:**
   the built-in plugin registration waits for plugins plan phase 7 (built-in plugins), which
   isn't built yet.

## Critical files
- **New:**
  - `custom_components/hearth/` (`__init__`, `config_flow`, `coordinator`, `media_player`,
    `browse_media`, `sensor`, `binary_sensor`, `switch`, `services.yaml`, `strings.json`,
    `diagnostics`);
  - `hacs.json`;
  - `src/homeassistant.rs` (HA client for outputs);
  - `src/output/ha.rs`;
  - `src/announce.rs`;
  - `tests/api/announce.py`, `tests/api/links.py`, `tests/ha/` (pytest), `tests/fakes/fake_ha.py`.
- **Changed:**
  - `src/main.rs` / `src/config.rs` (mDNS announce);
  - `src/auth.rs` (link requests);
  - `src/zone/player.rs` (announcement layer, play URL);
  - `src/api.rs`;
  - `src/output/mod.rs` (kind `ha`);
  - `web/app.js` (Linked apps, Settings → Home Assistant, announce settings per zone);
  - `tests/run.sh` (HA suites).

## Verification
- **Tests:** suites per phase as listed, plus the full `tests/run.sh` after each phase. The
  HA tests run in the test container with HA's test harness, so no real HA instance is used.
  Silent fake devices only: no real speakers, and no volume changes on them.
- **The real check is yours:** install via HACS in your HA, link it, then try the zones, the
  media browser, a TTS announcement, and an HA-only player as an output.
- **After the last phase:** check and update the docs and README (docs-after-plans).
