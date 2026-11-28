# Plan: Spotify Connect plugin

Status: **planned** (2026-11-28)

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

3. **Devices: browser, sink, input.**
   - The device manager: per-zone devices, Chromium start/stop/restart, null sinks, the
     protected live input, crash backoff, memory warnings.
   - The player page served by the plugin, and its WebSocket to Hearth.
   - **Tests:**
     - a fake player page instead of the SDK (it plays a generated tone into the sink);
     - a fake browser binary;
     - the input appears, the zone plays it on the silent fake devices;
     - recording it is refused.

4. **State, metadata, controls, volume.**
   - `player_state_changed` → zone snapshot, Now Playing, player bar, upcoming queue, plays
     history.
   - Hearth controls → the page.
   - The zone switches when Spotify starts, and Spotify is paused when Hearth plays something
     else.
   - Volume mirroring, behind the setting.
   - **Tests:** API and UI suites with the fake page (state shown, controls round-trip, the
     switch-over, volume mirrored on fake devices only, never real speakers).

5. **Play from Hearth.**
   - "Play on <zone>" and "Move here" through the Web API.
   - Spotify playlists and the user's library in Hearth.
   - Links play through devices.
   - **Tests:** fake Web API asserts the device id and URIs; UI buttons.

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
