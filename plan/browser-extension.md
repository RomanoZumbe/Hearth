# Plan: Browser extension "Play this tab in a zone"

Status: phases 1–8 built and tested (2026-12-14); open: Firefox signing (your AMO key) and a
check with real YouTube in Firefox (Vivaldi checked by you on 2026-12-14: works).

**How it turned out (differences from the plan):**
- No new `latency_ms` field: the popup takes the zone's delay from its outputs' `latency_ms`.
- Firefox runs as Manifest V2 with a persistent background page (an MV3 event page could be
  suspended while it holds the connection). Chromium is MV3 with an offscreen document.
- Audio is tapped with a ScriptProcessorNode (worklets would load under the page's CSP), and
  resampled by the extension's own `Framer` (`browser/src/framer.js`).
- Page buttons only react to trusted clicks: a page's own scripts can't start sending.
- Real-browser tests without Playwright: `tests/ui/extension.mjs` drives Chrome for Testing over
  the DevTools protocol (`--disable-audio-output`, a fake YouTube page via
  `--host-resolver-rules`), `tests/ui/extension-firefox.mjs` drives Firefox over Marionette
  (`media.cubeb.force_mock_context`: no audio device at all). Both skip without the browser
  (`HEARTH_CHROME`, `HEARTH_FIREFOX`), so CI runs only the protocol test (`browserext`).

## Context
You want the sound of YouTube videos, and ideally of any streaming site, to play in a Hearth
zone you choose, from an extension for Chromium and Firefox.

**Already in place, so the server needs little:**
- **Capture-only endpoints**: a Hello with `capture: true, playback: false` makes a live input
  (`src/endpoint.rs`). The Android app's "Share this phone's audio" works this way: the server
  sends `CaptureStart {rate, channels}` when a zone plays the input, and the client answers with
  20 ms blocks of s16 PCM (`CaptureData`, HEP 11) and what's playing (`InputMeta`, HEP 28).
- **HEP over WebSocket**: `/api/endpoint` (`browser_endpoint` in `src/api.rs`) is how the web app
  becomes a speaker. The extension uses the same socket.
- **Linked apps** (`src/links.rs`): an app asks, an admin approves it in Hearth by comparing a
  code, and the app gets a token that acts as that person. The extension logs in this way, so
  no password is typed into it. The token goes in as `?key=` on the socket and `Bearer` on REST.
- **Playing an input**: `POST /api/zones/{id}/input`. The history attribution (`added_by`) and
  clock-drift correction already work for it.

## How it captures

| | Chromium (Chrome, Edge, Brave) | Firefox |
|---|---|---|
| **Whole tab** (toolbar button, right-click menu) | `chrome.tabCapture` → offscreen document | not available (Firefox has no tab capture) |
| **Media on the page** (button on the page) | content script: the page's `<video>`/`<audio>` through Web Audio | the same |

- **Whole tab** catches everything the tab plays, including Web Audio and players without a media
  element. Chrome mutes the tab locally while it's captured.
- **Media on the page** works on YouTube, Twitch, Vimeo, SoundCloud, podcast players and most
  others. The element is routed into the extension and not to the speakers, so it doesn't play
  twice.
- **Won't work: DRM-protected video** (Netflix, Disney+, Prime Video, Spotify's web player,
  YouTube Movies). The browser hands out silence there. The extension tells you so instead of
  sending silence.
- Audio is resampled in an AudioWorklet to the rate the server asks for (48 kHz stereo),
  converted to s16 and sent in 20 ms blocks.

## Lip sync (a real limit)
The video keeps playing in the browser, but the sound arrives at the zone after its delay:
about 1 s on Hearth's own speakers and bridges, 2–3 s on Sonos.

- **Fine:** music videos, podcasts, talks, livestreams in the background.
- **Not good:** watching someone speak.

Delaying the picture isn't possible from an extension. The popup states the delay of the chosen
zone.

## UI
- **Toolbar popup:**
  - connection state;
  - zone picker, remembering the last zone;
  - *Play this tab in <zone>* / *Stop*;
  - the zone's volume;
  - what's being sent (title from the page);
  - a hint when the page has DRM.
- **Right-click menu:** *Play in Hearth ▸ <zone>*, on every page.
- **Button on the page:** a small "▶ Hearth" chip next to playing media. It appears on hover over
  the video, on every site, and can be switched off per site in the options. On YouTube it sits in
  the player's control bar.
- **Options:**
  - Hearth address;
  - linking (shows the code to compare);
  - this browser's name in Hearth, e.g. "Firefox (Laptop)";
  - the sites where the button may appear.
- **One input per browser:** the input's id is stable, so the history and Inputs page group it.
  Starting on another tab moves the input there. Its name in Hearth is "<browser name>", and Now
  Playing shows the video's title, channel and thumbnail via `navigator.mediaSession` (fallback:
  the page title and og:image).
- **Stopping:** the zone stops (Hearth sends `CaptureStop`), you press Stop, or the tab is closed
  or navigates away. In each case the tab's local sound comes back.

## Phases

1. **Server**
   - `Hello.kind: "browser-tab"`:
     - the input is named "<name>" (not "… system audio");
     - it gets its own icon on the Inputs page and in Now Playing;
     - the endpoint gets a short grace period after reconnects (the tab changes).
   - Link requests can carry an app name ("Hearth for Firefox"), shown in the approval.
   - `/api/zones` reports each zone's expected delay (`latency_ms`) for the popup.
   - API test: a Python client acts as the extension. It links, opens the socket and plays its
     input in a zone with null outputs (silent). It checks the input, CaptureStart/Stop, the
     metadata in the zone snapshot and history attribution to the linked person.
2. **Extension core** (`browser/`, plain JavaScript, no framework, MV3 for both browsers):
   - background script: linking, zone list, socket, start/stop;
   - capture and send pipeline (AudioWorklet, resampler, framing);
   - unit tests in Node for resampling and framing.
3. **Chromium tab capture**: offscreen document, toolbar popup, right-click menu.
4. **Page button and media-element capture** (both browsers), YouTube control-bar button, DRM
   detection, metadata.
5. **Firefox specifics**: background page instead of service worker, `browser_specific_settings`.
6. **Packaging and release**:
   - `tools/build_extension.sh` builds `hearth-browser-chromium-<ver>.zip` and
     `hearth-browser-firefox-<ver>.xpi`;
   - the release workflow attaches both;
   - version follows Hearth's.
7. **Tests in real browsers**: a Playwright script loads the unpacked extension into Chromium
   and Firefox, plays a local test page with a tone (not YouTube, so CI needs no network), and
   checks that the samples arrive at the server. Everything is silent: null outputs only.
8. **Docs**:
   - `docs/browser-extension.md`;
   - a row in `docs/inputs.md`;
   - `api.md`, README, CHANGELOG;
   - rc.8.

## Open points (your part, later)
- **Firefox installs only signed add-ons** (except Developer Edition/Nightly with signing switched
  off, or "Load temporary add-on" until restart). Self-distributed signing ("unlisted") needs
  your addons.mozilla.org account: an API key as a GitHub secret, then CI signs it. Until then the
  .xpi is unsigned.
- **Chromium:** load the unpacked extension (developer mode) or publish it in the Chrome Web Store
  (paid developer account, review). The zip is ready for both.
