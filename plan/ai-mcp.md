# Plan: AI through MCP (Hearth as an MCP server plugin)

Status: **phases 1–5 done** (2026-11-29); `start_radio` added (2026-11-30). See "Done, as
built" at the end. Open: linked-app pairing as a login alternative, a UI test for Settings → AI
tools.

## Context
From your list of ideas (cluster D), AI integration:
- asking in plain language and having Hearth do it;
- voice;
- library tidying;
- a room EQ advisor.

**Your decisions (2026-11-29):**
- **All of these, but in an external tool.**
  - Hearth doesn't embed an AI model. It offers its abilities over the **Model Context
    Protocol (MCP)**.
  - Any MCP client can use them: Claude Desktop, Claude Code, Home Assistant's Assist (its
    MCP client integration), other assistants.
- **The provider is the user's choice,** made in their MCP client (Claude, a local model, …).
  Hearth needs no AI key and sends nothing to any AI service itself.
- **A real plugin:** `plugins/mcp/`, a WASM backend with its own settings and permissions an
  admin approves. It can be switched off completely.

**Already in place:**
- **Plugin system (phases 1–8):**
  - WASM backends with host functions:
    - `hearth_get` over a whitelist of read paths: zones, library, search, playlists,
      favourites, radio, tags, For You;
    - `hearth_zone` for control/queue/radio/input/url;
    - `library.write` (being added: tags, playlists);
    - covers, levels, events, storage;
  - **plugin HTTP routes** (`/api/plugins/<id>/r/…`): Hearth checks the login and role
    first, and the plugin gets user and role. Answers are JSON or text, the body at most
    1 MB, 6 s per request.
  - its own database.
- **Logins for apps:**
  - API tokens (`Authorization: Bearer`, acting as their user and role);
  - **linked apps** (HA phase 1: a pairing code, approved by an admin, a token issued).
- **Permissions and zone limits** apply to everything that goes through Hearth's API.
- **Announcements** (HA phase 4): spoken answers through HA's TTS reach Hearth zones.
- **The Review inbox:** drafts, metadata editing with undo in the change log (multi-user
  phase 11).
- **Room correction:** correction chain readable through `GET /api/outputs/{id}/correction`;
  measurements in the room correction plugin's database.
- **Reports** over the listening history (`/api/reports/*`).

## Design

### The MCP server
- **Transport:** MCP **Streamable HTTP** at `https://<hearth>/api/plugins/mcp/r/mcp`.
  - The client POSTs JSON-RPC messages; the plugin answers with JSON (the spec allows a JSON
    response instead of SSE for request/response).
  - `GET` (server-initiated streams) answers 405, which the spec allows; notifications aren't
    needed.
  - Protocol version: the current MCP revision at build time, negotiated in `initialize`.
- **Plugin routes need two small core additions:**
  - request headers passed to the plugin (`Mcp-Session-Id`, `MCP-Protocol-Version`,
    `Accept`);
  - response headers settable (`Mcp-Session-Id`), from a short allowed list.

  The 6 s route limit stays; long tool work, like evaluating a big search, has to fit or
  answer in parts.
- **Logging in:**
  - **A Hearth API token** as `Authorization: Bearer`, which is what most MCP clients support.
    Settings → AI (MCP) shows the server URL and a **"Connect an AI tool"** button that creates
    a token for a chosen person, shown once, plus ready-made config snippets for Claude
    Desktop, Claude Code and Home Assistant.
  - Linked-app pairing as an alternative.
  - The token acts as that person, with their role, permissions and zone limits.
- **For clients that only speak stdio:** a tiny subcommand, `hearth mcp-stdio --url … --token-file …`,
  in the server binary, proxies stdin/stdout to the HTTP endpoint. This suits Claude Desktop
  configs on the same machine or LAN.
- **Reachability:** on the LAN by default. Clients in the cloud (claude.ai connectors) need
  Hearth reachable from the internet; the docs explain the trade-offs and suggest a VPN or
  tunnel. Hearth doesn't open anything by itself.

### Tools (what the AI can do)
- **Each tool is described for the model, with strict JSON schemas, and runs through Hearth's
  normal API as the token's person.** Permissions and zone limits always apply.
- **Listening and control** (`zones.read`, `zones.control`):
  - `list_zones`;
  - `now_playing`;
  - `play` (search text or ids → a zone, with replace/next/add);
  - `control` (play, pause, next, previous, seek, shuffle, repeat);
  - `set_volume` (relative or absolute, within zone limits);
  - `group_zones`, `ungroup`;
  - `start_radio` (from track, album or artist, through the Mixes plugin's radio; only
    offered while that plugin is on);
  - `announce` (text → spoken on a zone, only if a TTS source exists; otherwise the tool
    isn't offered).
- **Library and search** (`library.read`):
  - `search` (Hearth's search language; the tool description teaches the syntax, including
    sound fields once they exist);
  - `get_album`, `get_artist`, `get_track`;
  - `library_stats`;
  - `listening_report` (top artists/albums/tracks per period, per person);
  - `for_you` (mixes, smart lists).
- **Playlists** (`library.write`):
  - `create_playlist` (from track ids or a search);
  - `add_to_playlist`;
  - `create_smart_playlist` (once that exists).
- **Library tidying, as suggestions only:**
  - `suggest_metadata_fixes` (the AI proposes changes: artist name variants, album artists,
    genres, compilations, typos) and `list_suggestions`.
  - Suggestions land in a new **Review → Suggestions** list. You see before and after per
    field, and accept or reject per item. Accepting uses the normal metadata edit, so file
    write-back and undo in the change log apply.
  - **The AI never edits metadata directly.**
- **Room EQ advisor** (read-only by default):
  - `get_room_correction` (a speaker's chain, bands, setup, the last measurements and their
    curves, summarised);
  - `explain_measurement`, which returns the data in a compact, model-friendly form (smoothed
    response at 1/3 octave, room modes found, deviation from the target).
  - The AI's advice (target, bands, placement) can be filed as a **correction suggestion**,
    which you apply on the Correction page.
  - **Room correction measurements need a read path:** the room correction plugin gets a
    small read-only route that the MCP plugin may call, through a new core rule letting one
    plugin call another plugin's routes with the token's rights. Or the core exposes
    "measurement summaries". Phase 1 decides which is cleaner.
- **Admin switches** in Settings → AI (MCP), per group:
  - **Listening & control:** on.
  - **Library & search:** on.
  - **Playlists:** on.
  - **Suggestions (tidying, room EQ):** on.
  - **Direct changes without review: off**, and kept off in this plan.

### Resources and prompts (MCP extras)
- **Resources:**
  - `hearth://library/summary` (counts, genres, top artists);
  - `hearth://zones` (current zones and what plays);
  - `hearth://search-syntax` (the search language reference, so the AI writes good queries).
- **Prompts** (ready-made starting points in clients that show them):
  - "Make a playlist for …";
  - "Tidy my library: find inconsistent artist names";
  - "Explain my room measurement for <speaker>".

### Voice
- **Through Home Assistant:**
  1. HA's Assist uses an AI conversation agent the user picks, with Hearth's MCP server added
     through HA's MCP client integration.
  2. "Play some jazz in the kitchen" goes to the agent, which calls Hearth's tools.
  3. Spoken answers come back through HA's TTS, played on Hearth zones as announcements (HA
     phase 4).
- **On phones:** the Android app could offer a "talk to your assistant" shortcut to the
  user's assistant app. That's optional and noted for later.
- **No speech recognition is built into Hearth.**

### Safety and privacy
- **No outgoing AI traffic from Hearth;** the client decides what goes where.
- **What a client sees:** only what the token's person may see, and only through the tools.
  No raw database access, no files.
- **Logging:** every tool call that changes something is logged in the activity feed and
  change log as "<person> via <client name>" (the client name from `initialize`), with undo
  where Hearth already has undo.
- **Rate limit:** per token, e.g. 60 tool calls per minute, so a runaway agent loop can't flood
  the server or the speakers.
- **Volume:** changes are capped by zone limits. Optionally there's a cap for AI-driven
  volume (e.g. never above 60 %), on by default.

## Phases (each committed when you say so)

0. **Housekeeping.** Save this plan as `plan/ai-mcp.md`.

1. **Core groundwork.**
   - Plugin routes: request headers in, an allowed list of response headers out.
   - Calling another plugin's route with the token's rights, or core measurement summaries
     for room correction (whichever is cleaner, decided here).
   - **Review → Suggestions:** suggestions are stored, shown, and accepted or rejected through
     the normal edit path with undo. Also correction suggestions.
   - **Tests:** API suites for headers, suggestions (accept, reject, undo) and permissions.

2. **The MCP plugin: protocol and read tools.**
   - `plugins/mcp/` (Rust/WASM).
   - JSON-RPC over Streamable HTTP: `initialize`, `tools/list`, `tools/call`, `resources/*`,
     `prompts/*`, `ping`; sessions.
   - The listening & control and library & search tools; resources; prompts.
   - Settings → AI (MCP): the URL, "Connect an AI tool" (a token plus snippets), group
     switches.
   - **Tests:**
     - a scripted MCP client: initialize, list, every tool with valid and invalid input,
       permissions per role, zone limits, the rate limit, silent fake devices only;
     - an official MCP conformance or inspector run if available offline. Otherwise our own
       protocol tests against the spec's examples.

3. **Writing tools.**
   - Playlists (create, add, smart once it exists).
   - Metadata suggestions and correction suggestions into Review.
   - The AI volume cap.
   - Activity and change log entries "via <client>".
   - **Tests:** suggestions created by tools appear in Review and nothing changes until
     accepted; playlists created; logging; the volume cap.

4. **`hearth mcp-stdio`, and clients.**
   - The stdio proxy subcommand.
   - Config snippets for Claude Desktop, Claude Code and HA, generated in Settings.
   - **Tests:** the proxy round-trips a scripted session.
   - **Real checks with your clients** (Claude Desktop/Code, HA Assist) are yours. I check
     with a local scripted client and, if you like, with Claude Code on this machine as an MCP
     client.

5. **Documentation.** `docs/ai-mcp.md` (what it can do, connecting each client, voice through
   HA, safety and privacy, reaching Hearth from outside), plus the plugin docs and README.
   Docs-after-plans.

## Critical files
- **New:**
  - `plugins/mcp/` (`plugin.toml`, Rust backend, `web/` for Settings → AI);
  - `src/suggestions.rs` (Review suggestions);
  - `src/bin/` or `src/main.rs` (the `mcp-stdio` subcommand);
  - `tests/api/mcp.py`, `tests/ui/mcpsettings.mjs`, `tests/fakes/mcp_client.py`.
- **Changed:**
  - `src/plugins.rs` and `src/wasmhost.rs` (route headers, cross-plugin route calls,
    whitelist additions);
  - `src/api.rs` (suggestions);
  - `web/app.js` (Review → Suggestions);
  - `plugins/roomcorrection` (its read route);
  - docs.

## Verification
- **Tests:** unit and suite tests per phase, plus the full `tests/run.sh`; CI on every push.
  The MCP protocol is tested with a scripted client. No AI service is called in tests.
- **Silent only:** tools play only on silent fake devices in tests.
- **The real check is yours:**
  - connect your AI tool of choice;
  - ask it to play something, make a playlist, and tidy a few artist names (then review the
    suggestions);
  - try HA voice if you use Assist.

## Done, as built (2026-11-29)

**Decisions:**
- **MCP revision 2025-06-18** (2025-03-26 accepted too; any other request gets 2025-06-18).
  Streamable HTTP with JSON answers only: notifications and client responses get 202, `GET` and
  `DELETE` 405 with `Allow: POST`, batches are refused (2025-06-18 dropped them). Sessions: an
  `Mcp-Session-Id` from `initialize`, used only to remember the client's name for "via".
- **Room correction data: cross-plugin route reads, not core summaries.** A new permission
  `plugins.read` lets a plugin `GET /api/plugins/<other>/r/…` through Hearth's API, as
  whoever it acts for (so the other plugin's `routes` role applies; the room correction
  plugin's routes are admin-only, so only admins' AI tools see measurements). Never its own
  routes (that would wait on itself). Generic, and the measurements stay with the plugin.
- **Acting as the token's person: `act_as_caller = true`** in `[backend]` (with `routes`
  only). During an `http` call, zone, library, suggestion and plugin calls run as the person
  asking, not as the plugin's device, so role, permissions and zone limits apply and playlists
  are theirs. `act_via("<client>")` suffixes their name ("Ann via Claude Desktop") in the
  activity feed, the change log and suggestion sources.
- **Suggestions:** anyone logged in may file (it's the safe way to propose); listing and
  deciding need the metadata ability. Accepting replays the edit through Hearth's own API as
  the person accepting (`PATCH /api/tracks/meta`, `PATCH /api/albums/{id}/meta`,
  `PUT /api/outputs/{id}/correction`), so it's logged and undoable; a refused edit leaves it
  open with the error.
- **No `announce` tool:** Hearth's announcements take an audio URL and there's no TTS.
- **Rate limit** per person, counted per minute window advanced by the plugin's own schedule;
  the **AI volume cap** applies on top of the person's zone limits.
- Tool schemas are strict (`additionalProperties: false`), and the plugin enforces unknown and
  missing arguments itself too, since clients don't always validate.

**Built:**
- Phase 1: route request headers in (`mcp-session-id`, `mcp-protocol-version`, `accept`,
  `user-agent`, `last-event-id`) and an allowed list out (`mcp-session-id`, `allow`,
  `cache-control`); SDK `req.header()`, `respond_with()`, `act_via()`, `suggest()`; host reads of
  `/api/library/stats`, `/api/reports`, `/api/suggestions`; group/ungroup zone actions;
  `src/suggestions.rs` + `src/library/suggestions.rs` (table, validation, before values);
  `suggestions_changed` event; Review → Suggestions in the web app (before → after per field,
  accept, reject, "All" history). Suite `suggestions`.
- Phase 2: `plugins/mcp` (Rust/WASM): initialize, ping, tools/list|call, resources/list|read
  (`hearth://search-syntax`, `hearth://library/summary`, `hearth://zones`), prompts
  (`make_playlist`, `tidy_artists`, `explain_room`); control tools (`list_zones`,
  `now_playing`, `play`, `control`, `set_volume`, `group_zones`, `ungroup_zone`) and library
  tools (`search`, `get_album`, `get_artist`, `library_stats`, `listening_report`, `for_you`);
  Settings → AI tools (address, "Connect: make a token for me", snippets per client); group
  switches in the plugin's settings.
- Phase 3: `list_playlists`, `create_playlist`, `add_to_playlist`, `suggest_metadata_fixes`,
  `list_suggestions`, `get_room_correction`, `suggest_correction`; volume cap; rate limit;
  "via <client>".
- Phase 4: `hearth mcp-stdio --url … [--token-file …]` (or `HEARTH_TOKEN`), one JSON-RPC line
  in, one out; keeps the session id; SSE `data:` lines unwrapped; HTTP errors become JSON-RPC
  errors for that id. Snippets for Claude Code, Claude Desktop, Home Assistant (`?key=`).
- Phase 5: `docs/ai-mcp.md`, plugin docs (`suggest`, `plugins.read`, `act_as_caller`, route
  headers, new reads), docs index.
- Tests: `tests/fakes/mcp_client.py`, suite `mcp` (Docker, builds the plugin), suite
  `suggestions`. No AI service is called; one silent virtual speaker.

**`start_radio` (2026-11-30):**
- **Through the Mixes plugin's routes, as the person:** `GET /radio/seed` for the first batch
  (the existing `plugins.read` read), the queue replaced through `hearth_zone` (zone limits,
  party mode), then `POST /radio/follow` so Mixes keeps it topped up. The same steps as Hearth's
  own `/api/foryou/plugins/mixes/radio-…/play`.
- **Core:** a new host function `hearth_plugin(method, path, body)` (SDK `plugins::call`,
  `plugins::post`) under the same `plugins.read` permission (no new permission, so nobody has
  to approve the AI tools plugin again). GET works anywhere; POST, PUT and DELETE only during a
  route call of an `act_as_caller` backend, so it's always the person asking, with their role.
  The permission's text now says "use" instead of "read".
- **Offered only when the Mixes plugin answers this person** (on, and allowed for their role):
  `GET /radio/-` is asked once per request. Off or not installed: not in `tools/list`, and a
  call says the tool is unknown or switched off. Part of the listening and control group.
- **Arguments:** `zone` and exactly one of `track_id`, `album_id`, `artist_id`. It always
  replaces the queue (a radio follows only a replaced queue).
- **Roles:** Mixes keeps a radio going only for users and admins, so the tool refuses other
  roles before anything changes ("use play instead"). In party mode the first batch becomes a
  request and the radio doesn't follow, as in the web app.
- **Tests:** suite `mcp` now builds `plugins/mixes` too: not offered while Mixes is off; on, a
  radio from a track (queue starts with it, Mixes follows the zone with that seed) and from an
  album; exactly one seed; a user's radio; a listener allowed to use both plugins is refused
  and nothing changes; Mixes switched off, the tool is gone again.
