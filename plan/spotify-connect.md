# Plan: Spotify Connect plugin

Status: phases 2–5 done (2026-11-28, built and tested against fakes); phase 1 (the real check
with your Spotify app and account) still to do; phases 6–7 planned.

## Context
You want Hearth to be a **player target in the Spotify app**: pick "Hearth – Living Room" in
Spotify's device list, and the music plays on that Hearth zone, with all its speakers in sync.
This replaces Hearth's current Spotify implementation.

**Your decisions (2026-11-28):**
- **Spotify's official Web Playback SDK**, not librespot. You looked at Volumio, which runs
  librespot forks (vollibrespot, now go-librespot), and chose the official way.
- **Everything goes through Hearth.** Sonos speakers get Spotify through Hearth's stream like
  any other output, so mixed groups (Sonos plus bridges) stay in sync. The current path, where
  Sonos plays Spotify links with its own account, is removed.
- **It is a built-in plugin** (see `plan/plugins.md`). It needs a browser process and audio
  capture, which a WASM plugin can't do.

**Already in place:**
- **Spotify today** (`src/services/spotify.rs`):
  - catalog search and browsing with *client credentials* (no user login);
  - albums and artists can be added as links;
  - playback only on Sonos, which streams with the account linked in the Sonos app.
  - Hearth's own outputs can't play Spotify at all.
- **Live inputs** (`src/capture.rs`): capture system audio through `pw-record`/`parec`, with
  reference-clock timestamps and clock-drift correction (`Slip`). Any zone can play them, in
  sync across bridges, Sonos, Cast, Snapcast and so on.
- **Now Playing from another source** (`src/recognize.rs`): a zone playing an input shows its
  title, artist, album and cover like a library track (`recognized` in the zone snapshot), and
  plays are counted in the history.
- **Chromium:** it already runs headless for screenshots, and in the Pi kiosk (Cage +
  Chromium). Raspberry Pi OS ships Widevine for Chromium on arm64 (`libwidevinecdm0`). The
  Web Playback SDK needs Widevine, because Spotify's streams are DRM-protected.
- **HTTPS:** `https_listen` with a self-signed certificate, for the OAuth redirect.

**Spotify's rules (as of 2026):**
- Development-mode apps:
  - the app owner needs **Premium**;
  - at most **5 users** per app;
  - up to 25 client IDs per developer.
- Every listener needs Premium for the Web Playback SDK. Each household registers its own free
  Spotify developer app and enters the client ID in Hearth, as with today's credentials.
- Not allowed by Spotify's terms: recording or keeping Spotify audio. Hearth must never record
  a Spotify input, and never analyse it into files.

## Design

### Pieces
```
Spotify app ──(Connect)──> Spotify cloud ──> Web Playback SDK in hidden Chromium ("Hearth – Kitchen")
                                                     │ audio → private sink (PipeWire/Pulse null sink)
                                                     ▼
                                 Hearth live input "Spotify – Kitchen" ──> zone Kitchen ──> speakers
                                                     ▲
                       player page ⇄ WebSocket ⇄ Hearth (state, metadata, controls, token)
```

- **A Spotify device per zone.**
  - Settings → Spotify lists which zones appear in Spotify and under which name. The default is
    "Hearth – <zone>".
  - Each device is a **hidden Chromium** (`--headless=new`, its own temporary profile in
    `/run` or tmp) that opens Hearth's player page
    `/plugins/spotify/player.html?device=<id>`.
  - On that page the SDK creates a Connect device with that name.
  - Devices start with Hearth and stay online, because Spotify lists only online devices.
  - A device that crashes is restarted with backoff, and its errors show in Settings →
    Spotify.
  - Memory is about 150–250 MB per device. Settings warns on small machines: a Pi 3 gets one
    device, a Pi 4/5 a few.
- **Audio path.** Each device's Chromium sends its sound to its own **null sink**:
  - PipeWire: `pw-cli`/`pactl load-module module-null-sink`;
  - PulseAudio: the same with `pactl`;
  - systems without either (the Pi image): `snd-aloop` as the fallback.

  Hearth captures that sink's monitor as a **live input** (`spotify:<device>`), reusing the
  capture code, timestamps and drift correction. Spotify's volume is kept at 100% inside the
  page, so the full signal is captured. See volume below.
- **Zone behaviour.**
  - When a Spotify device starts playing, its zone switches to the Spotify input, as if you
    picked it, and the previous source stops.
  - When a zone is grouped, the group plays it.
  - When Hearth starts something else on that zone, the page pauses Spotify, so two sources
    never play at once.
  - The input is marked `protected`: no recording, no CD-ripping style capture, and no audio
    analysis files. The plays history still counts plays, which is metadata only.
- **Metadata and controls (no MPRIS, no AcoustID).**
  - The page forwards the SDK's `player_state_changed` to Hearth: track, artists, album,
    cover, length, position, paused, shuffle and repeat, and the next tracks.
  - Hearth shows them in Now Playing and the player bar like any library track, with a
    Spotify badge and "Open in Spotify" links.
  - Hearth's controls go back to the page: play/pause, next, previous, seek, shuffle, repeat.
    Its queue view shows Spotify's upcoming tracks, read-only.
- **Volume.**
  - The Spotify app's volume slider changes the **zone's** volume, through Hearth's normal
    volume code and limits. Hearth's volume changes are reported back to Spotify, so both
    sliders agree. Done by keeping the SDK's own volume at 100% and mirroring.
  - Setting "Spotify controls the zone volume", default on. When off, the slider is ignored.
- **Latency.** Capture plus Hearth's buffer add roughly 0.3–1 s between the SDK and the
  speakers. Seeking and pause feel slightly delayed, and the position shown is corrected by
  that delay.

### Login (OAuth)
- **Settings → Spotify:**
  - enter your app's **client ID**;
  - **Connect your Spotify account**, using the Authorization Code flow with PKCE, so no client
    secret is needed;
  - the redirect is `https://<hearth>:9443/api/spotify/callback`, registered in your Spotify
    developer app. Hearth shows the exact URL to copy.
- **Tokens:** the refresh token is kept in the settings database, never in hearth.toml or
  logs. Hearth refreshes the access token and hands short-lived tokens to the player pages over
  their local WebSocket.
- **Accounts:** one Spotify account per Hearth server for now. That account is what plays on
  every Hearth device. Per-user Spotify accounts can come with multi-user phases 7–11.
- **Scopes:** `streaming user-read-email user-read-private user-read-playback-state
  user-modify-playback-state`, plus library scopes for browsing (below).

### Browsing and starting from Hearth (replacing today's Spotify service)
- **Search and browsing:** the Spotify catalog uses the **user's token** instead of client
  credentials, within the dev-mode limits. Albums, artists, playlists and the user's library
  (saved albums, playlists).
- **Play on <zone>:** for a Spotify album, playlist or track in Hearth, Hearth calls the Web
  API: start playback on that zone's Spotify device (`/me/player/play?device_id=…`). The
  Spotify app shows it playing there too. "Move here" transfers what plays on the phone to a
  zone.
- **Links:** existing album and artist links stay, and play through the zone's device.
- **Removed:**
  - the client-credentials provider;
  - the Sonos-native Spotify playback (UPnP `x-sonos-spotify` URIs, the text in Settings).

  The `listening.md` feature stays: reading what Sonos plays when someone uses Spotify in the
  Sonos app itself. That is observing, not Hearth playing.
- **Phase 1 check:** after the February 2026 dev-mode changes, check that every Web API
  endpoint used (player, search, library) still works for dev-mode apps. If one doesn't,
  Hearth drops that feature, and the Connect device still works.

### Bridges (later phase)
A bridge can also host a Spotify device. Its Chromium plays into the bridge's system audio
capture, which already exists for bridge inputs. This lets a Pi with a DAC appear in Spotify
even when the server is small. It is the last phase, optional.

## Phases (each committed when you say so)

0. **Housekeeping.** Save this plan as `plan/spotify-connect.md`.

1. **Spike: one device by hand.**
   - On this machine: headless Chromium with Widevine opens a minimal SDK page, appears in
     the Spotify app, and its audio goes into a null sink and is captured.
   - Measure the latency, memory, and Pi 4 arm64 behaviour (Chromium + `libwidevinecdm0`
     under the Pi image, or qemu where practical).
   - Check the Web API endpoints in dev mode.
   - **Needs you:** your developer app client ID and a Premium login in the browser once. I
     never see or store your password: you log in on Spotify's page yourself.
   - The result is written into this plan. If Widevine in headless mode doesn't work on a
     platform, plan B is a hidden *non-headless* Chromium under a virtual display (Xvfb or
     cage headless). That plan B is decided here.

2. **Login and settings.**
   - Settings → Spotify: client ID, the PKCE login, token refresh and storage, and the redirect
     URL shown.
   - The browsing provider switched to the user token.
   - Client credentials and the Sonos-native path removed.
   - **Tests:** a fake Spotify accounts/API server for the OAuth flow, token refresh and
     search; old settings migrated (the client ID kept, the secret dropped).

   **Done, as built (2026-11-28):**
   - **Account** (`src/spotify/account.rs`): the client ID (alphanumeric, ≤ 64) and the login
     with Authorization Code + PKCE (S256, 64-character verifier, no client secret). Kept in
     the settings database (kv `spotify_account`): client ID, refresh token, the user (`/me`:
     id, name, product, country) and the granted scopes. Access tokens live in memory and are
     refreshed a minute before they run out or when the API answers 401; a refresh token
     Spotify rotates replaces the stored one; `invalid_grant` says to connect again. A new
     client ID drops the login.
   - **Login routes** (`src/spotify/web.rs`): `GET /api/spotify/login?origin=` (admins) checks
     that `origin` matches the request's Host and builds the redirect
     `<origin>/api/spotify/callback`; plain http is refused unless it is a loopback address
     (Spotify's rule), with a hint to use `https_listen`. The callback is an open route
     (no cookie comes with a navigation from Spotify's site), checked by the one-time `state`
     (10 minutes). Errors (declined, unknown state, Spotify refusing the user in dev mode)
     are kept and shown on the settings card. `DELETE /api/spotify/account` logs out.
   - **Settings card:** the client ID, the Redirect URI to register (from the page's own
     address, with a Copy button and a warning on plain-http LAN addresses), *Connect your
     Spotify account*, who is logged in (Premium or not), Disconnect.
   - **Catalog:** `services::spotify` reads with the account's token and `market=from_token`.
     `/api/services` still lists Spotify (set up = logged in); `POST /api/services/spotify`
     is refused with a pointer to the login.
   - **Migration:** an old client-credentials setup gives its client ID to the account; the
     secret and the old row are removed at the first start.
   - **Removed:** the Sonos-native Spotify path (`x-sonos-spotify` enqueue specs; the service
     numbers 2311/3079). `play_service` with Spotify answers that Hearth's Spotify devices
     play it; the web app's Play on a Spotify album says to pick the device in the Spotify app.
   - **Tests:** unit tests (PKCE against RFC 7636's example, redirect addresses, migration,
     client ID changes); `spotify` (API, 26 checks) against the fake accounts server, which
     checks the PKCE verifier and rotates refresh tokens; `services` (UI) logs in through the
     fake and checks the card.

3. **Devices: browser, sink, input.**
   - The device manager: per-zone devices, Chromium start/stop/restart, null sinks, the
     protected live input, crash backoff, memory warnings.
   - The player page served by the plugin, and its WebSocket to Hearth.
   - **Tests:**
     - a fake player page instead of the SDK (it plays a generated tone into the sink);
     - a fake browser binary;
     - the input appears, the zone plays it on the silent fake devices;
     - recording it is refused.

   **Done, as built (2026-11-28), against fakes; phase 1 is still to do:**
   - **Which devices:** Settings → Streaming and radio → Spotify → *Speakers in the Spotify app* lists
     every zone with a switch and a name (default "Hearth – <zone>"), at most 8. A device is
     anchored to the zone's first **output id** (kv `spotify_devices`), because zone ids change
     when speakers are grouped; which zone plays it is phase 4.
   - **Browser:** `src/spotify/devices.rs` starts each device with `sh -c` from
     `spotify_browser` in hearth.toml (placeholders `{url}`, `{profile}`, `{sink}`, `{alsa}`).
     The default is Chromium headless from the PATH (`--headless=new`, autoplay allowed, own
     profile under `<data>/spotify-browser/<device>`). A virtual display is only a different
     template (`xvfb-run -a chromium … {url}`), so phase 1 can switch without code changes.
     The browser dies with Hearth (`PR_SET_PDEATHSIG`). When it stops it is started again
     after 1, 2, 4 … 60 s (back to 1 s after a minute of running); the error says when.
   - **Sound:** `spotify_audio = "pulse"` (default) makes a null sink per device with
     `pactl load-module module-null-sink` (`spotify_pactl`), the browser plays into it
     (`PULSE_SINK`) and `parec` captures its monitor; sinks a crashed run left behind are
     removed at the first start. `"alsa-loopback"` is the fallback for systems without
     PipeWire/PulseAudio: device N plays to `hw:Loopback,0,N` (`--alsa-output-device`) and
     `arecord` captures `hw:Loopback,1,N`; `snd-aloop` must be loaded (not tested on hardware
     yet). `spotify_capture` replaces the capture command.
   - **Input:** `spotify:<device>`, "Spotify (<name>)", a protected live input
     (`capture::Source::protected`): the recorder refuses it and the web app shows no record
     button for it. Any zone can play it today by picking it as an input.
   - **Player page:** `web/spotify/player.html` + `player.js`, opened at
     `http://127.0.0.1:<port>/spotify/player.html?device=…&key=…` (a secure context for EME).
     It talks to `/api/spotify/devices/{id}/socket?key=…` (open route, checked by the
     device's random key, made new at every start and never logged): Hearth sends
     `{type:"init", name, sdk, token}` and answers `{type:"token"}`; the page reports
     `ready`/`not_ready` with Spotify's device id and the SDK's errors (shown on the device:
     login refused, Premium needed, no Widevine). A newer page connection replaces an older
     one. The SDK's address can be overridden with `HEARTH_SPOTIFY_SDK`.
   - **Lifecycle:** devices run only while the account is connected (logging out stops them,
     logging in starts them); a renamed device restarts after the old one has cleaned up.
     State changes send `spotify_changed` events, so the settings card follows them.
   - **Tests:** `spotifydevices` (API, 28 checks) and `spotifygui` (UI, 11 checks) with a fake browser
     (`tests/fakes/fake_browser.mjs`, which does what the page with the SDK would and plays a
     quiet tone into its sink file), a fake pactl and a fake capture, so nothing reaches the
     desktop's sound system; zones play on virtual outputs. `spotifygui` also runs the real
     `player.js` in jsdom with a stand-in for the SDK.
   - **For phase 1 to verify:** that Chromium headless (or under Xvfb) gets Widevine and
     plays into `PULSE_SINK`; the right flags; memory per device; latency through the sink;
     the Pi (arm64 Chromium + `libwidevinecdm0`, PipeWire or `snd-aloop` on the image). This
     machine has no Chromium installed.

4. **State, metadata, controls, volume.**
   - `player_state_changed` → zone snapshot, Now Playing, player bar, upcoming queue, plays
     history.
   - Hearth controls → the page.
   - The zone switches when Spotify starts, and Spotify is paused when Hearth plays something
     else.
   - Volume mirroring, behind the setting.
   - **Tests:** API and UI suites with the fake page (state shown, controls round-trip, the
     switch-over, volume mirrored on fake devices only, never real speakers).

   **Done, as built (2026-11-28), against fakes (phases 4 and 5 share one commit):**
   - **Which zone (decided here):** the zone that holds the device's speaker right now, so it
     follows grouping (`src/spotify/playback.rs`).
   - **State:** the page forwards the SDK's `player_state_changed` made small
     (`compact()` in `web/spotify/player.js`: paused, position, shuffle, repeat, track, next
     tracks). Hearth passes the track to `crate::recognize` for the device's input (Now
     Playing, player bar, the plays history), and keeps the upcoming tracks, shuffle and
     repeat for the zone snapshot (`spotify`).
   - **Switch-over:** Spotify starts → that zone switches to the input; paused in the app →
     the zone pauses; the zone plays something else, or is paused or stopped by anyone →
     Spotify is paused. Guards of 4 s after either side changed the state keep them from
     fighting while a command is on its way.
   - **Controls:** play/pause, next, previous and seek on such a zone go to the page
     (`{type:"cmd"}`); shuffle and repeat through the Web API (`src/spotify/webapi.rs`).
   - **Volume:** the page polls the SDK's volume (what the app's slider set, 2×/s). The capture
     multiplies by 1/volume, so the music reaches Hearth at full level. With "Spotify controls
     the zone volume" (kv `spotify_options`, on by default) the zone's outputs follow the
     slider and Hearth's changes go back to it (`setVolume`); off, the slider changes nothing.
     **Decided here:** when Spotify takes over a zone, the zone's volume wins (it is sent to the
     slider), so nothing starts loud.
   - **Web app:** a green "Spotify" pill instead of LIVE, shuffle/repeat/seek usable, the queue
     page shows Spotify's upcoming tracks read-only.
   - **Tests:** `spotifyplay` (API) and `spotifyplaygui` (UI). The fake browser now plays like
     the SDK (three tracks, commands applied, the tone scaled by the volume and silent while
     paused) and reads "the Spotify app" from a control file.
   - **For phase 1 to verify:** that `player_state_changed` arrives in a headless browser; the
     SDK's `getVolume` really follows the app's slider; the delay between Spotify's pause and
     silence at the speakers (the guards assume < 4 s).

5. **Play from Hearth.**
   - "Play on <zone>" and "Move here" through the Web API.
   - Spotify playlists and the user's library in Hearth.
   - Links play through devices.
   - **Tests:** fake Web API asserts the device id and URIs; UI buttons.

   **Done, as built (2026-11-28), against fakes:**
   - **Routes:** `POST /api/zones/{id}/spotify/play` (`{kind: album|playlist|artist|track, id,
     start}` → `PUT /me/player/play?device_id=…` with a context and offset, or the track's
     URI), `POST /api/zones/{id}/spotify/transfer` (Move here: `PUT /me/player`), `GET
     /api/spotify/library` (playlists and saved albums, up to 200 each), `GET
     /api/spotify/playlists/{id}` (up to 300 tracks). The zone's device must be ready; a zone
     without one gets a 409 saying how to add one. The zone switches to the input at once.
   - **Web app:** Play on Spotify albums, tracks and links starts them on the current zone's
     device; "Your Spotify" (`#/spotify`, linked from Playlists) with the playlists, saved
     albums and Move here; a playlist page with Play and "play from here".
   - **Tests:** in `spotifyplay` and `spotifyplaygui`; the fake Web API logs PUTs with their
     bodies and has playlists and saved albums.
   - **For phase 1 to verify:** that development-mode apps may still call `/me/player/*`,
     `/me/playlists`, `/playlists/{id}/tracks` and `/me/albums` (the February 2026 changes).

6. **As a built-in plugin.**
   - When the plugin system (plugins plan, phases 1–2) exists: register the Spotify pages,
     settings tab and Now Playing badge through the extension points.
   - Switching the plugin off stops all devices and hides Spotify everywhere.
   - If this plan runs first, phase 6 waits and Spotify works as a normal module until then.

7. **Bridges (optional).**
   - A bridge hosts a Spotify device through its own capture.
   - New HEP messages for device start/stop and state.
   - Pi image packages: chromium headless and `libwidevinecdm0`.

## Critical files
- **New:**
  - `src/spotify/` (oauth, device manager, sinks, player-page socket, Web API client);
  - `web/plugins/spotify/player.html` and its JS;
  - `tests/api/spotify.py`, `tests/ui/spotify.mjs`;
  - fakes in `tests/fakes/` (accounts/API server, player page, browser).
- **Changed:**
  - `src/services/spotify.rs` (user token, or removed into `src/spotify/`);
  - `src/services/mod.rs`;
  - `src/upnp.rs` (Sonos-native Spotify removed);
  - `src/capture.rs` (sink monitors as inputs, `protected`);
  - `src/recorder.rs` (refuse protected inputs);
  - `src/zone/*` (switch-over, metadata, volume mirroring);
  - `src/recognize.rs` / zone snapshot;
  - `web/app.js` (Settings → Spotify, badges, Play on zone);
  - `tools/pi-image` (packages, phase 7).

## Verification
- **Tests:** API and UI suites with fakes, so CI needs no Spotify account and no DRM. All
  playback in tests goes to silent fake devices: no real speakers, no volume changes on them.
- **The real check is yours, with your Premium account:**
  - pick a Hearth device in the Spotify app;
  - check sync in a group with Sonos and bridges;
  - check that both volume sliders agree.

  I do the headless parts (devices appear, audio is captured into a silent sink) only with
  your OK, because it plays your Spotify account.
- **Full `tests/run.sh`** after each phase. The server is restarted after builds, once the
  music share is mounted again.
