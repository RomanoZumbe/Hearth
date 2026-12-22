# Plan: Parallax Now Playing plugin

Status: **phases 1–6 and 8 built** (2026-12-22, branch `parallax`). Tested in a real headless
Chromium (WebGL through SwiftShader, fake camera). Still open: acceptance with a real webcam,
face and hands (phases 2 and 5), and phase 7 (TV), which waits on the TV setup.
Deployed for testing on 2026-12-22 (image `hearth:f1d68a9` on the applicationserver); the plugin is
switched off until an admin switches it on.

## Context
You want a Now Playing view that looks like a **window into a 3D space behind the screen**. The
webcam tracks your head, and the picture follows it as if the screen were glass. It shows the
cover, a wave bar, what plays next and so on. The idea comes from your separate `parallax-cam`
demo (`~/localdev/parallax-cam`: Bevy, YuNet face tracking, off-axis projection at real-world
scale). This plan brings that effect to Hearth's web app.

**Your decisions (2026-12-22):**

| # | Question | Decision |
|---|---|---|
| P1 | Devices | Desktop/laptop browsers, and TVs/big screens. What drives the TV is **still open** (see Open questions). Not the Pi kiosk, not phones |
| P2 | Head position | **Webcam in the browser.** Fallback without a camera or a face: mouse, else a slow drift |
| P3 | Effect | **A real window in WebGL.** A physically correct off-axis projection and an actual 3D scene. Not CSS layers, not a mild layer shift |
| P4 | Integration | **A Hearth plugin** (`plugins/parallax`, like Milkdrop): ships with Hearth, starts switched off, offered as a Now Playing view under Display |
| P5 | Scenes | **Several, switchable:** 1. *Plattenregal/Bühne* (built first), 2. *Schwebende Ebenen* |
| P6 | Wave bar | **Live waterfall + track bar.** Front and bottom: the whole track's waveform as the seek bar, with the played part lit. Above and behind it: a live line (spectrum or oscilloscope) about 30 times a second. Each line moves back in z and fades, *Unknown Pleasures* style |
| P7 | Input | Mouse/touch on 3D objects, keyboard/remote, and **hand gestures** through the webcam |
| P8 | Gestures | Swipe = next/previous, open hand = play/pause, pinch-grab (an Up next sleeve, the wave bar), pinch + up/down = volume. **Each gesture can be switched off on its own** |
| P9 | False triggers | **Arming:** hold an open hand towards the camera for about 0.5 s. A ring and the hand appear in the scene, and only then do gestures count. After a few seconds without a gesture it disarms |
| P10 | Calibration | **Per device, a short wizard:** diagonal in inches (aspect ratio from the browser), camera position (top/bottom, centred), and *C* = "the current head position is the centre". Stored in the browser |
| P11 | Several faces | **The first one keeps control** until it has been gone for a while (about 1.5 s). Then the next face takes over |
| P12 | Camera | **On only while the view is visible, with a switch.** A camera button and an indicator in the view. No frame leaves the browser. Without a face the view eases back to the centre, or follows mouse/drift |
| P13 | Where | `plugins/parallax` in the Hearth repo (this checkout: `~/localdev/hearth`) |
| P14 | Colours | **Follow Hearth's Now Playing colour setting** (`npColors`, C): "From the cover" takes the accent from the cover, "From the theme" uses the theme's `--accent`, `--accent-2`, `--text`, `--bg` (as Ambit and Haven do with Hearth's themes) |
| P15 | Pi kiosk | **Never on a bridge's kiosk screen:** with `hearth.kiosk` set the plugin registers no view, so no appearance profile can send it to a Pi (KellerHifi's Pi 3B+ drops out when Chromium loads the CPU) |
| P16 | Gestures vs. Ambit | Kept as above (pinch + up/down for volume), not Ambit's hold-and-turn knob (Romano 2026-12-22) |

**Already in place:**
- **Visualizer registry** (`web/plugins.js`, [frontend API](../docs/plugins/frontend-api.md#visualizers)):
  `hearth.visualizers.add({ id, name, waveform, create(canvas, feed, opts) })`. The app sizes
  the canvas (DPR capped at 2) and calls `resize` and `frame(dt, t)`. The instance survives track
  changes, and `destroy()` runs when another view is picked. Display, **V** and **W** keep
  working: the app still puts its view buttons on top (`npPluginView`).
- **Milkdrop** (`plugins/milkdrop`) is the template: WebGL2, vendored libraries under
  `web/vendor`, permissions `audio.waveform` + `storage`, `[settings]` in the manifest, a light
  mode.
- **Data:**
  - `hearth.zone()` / `hearth.onZone(fn)`: what plays, the position, the **queue** (Up next).
  - `GET /api/tracks/{id}/waveform`: the whole track's waveform (the app's `np-wf` uses it).
  - `hearth.audio.spectrum/waveform(zoneId)` and `feed.spectrum()/waveform()`: live, timed to
    what the speakers play.
  - Covers: `/api/albums/{id}/art`, or `item.art_url`. Artist pictures: `/api/artists/{id}/image`.
- **Control** through `hearth.api`, with the viewer's rights:
  - `POST /zones/{id}/control` (`play_pause`, `next`, `previous`, `seek`, `jump`);
  - `POST /outputs/{id}/volume`. Zone limits and quiet hours apply as everywhere else.
- **Files:** the plugin's `web/` is served at `/plugins/parallax/web/…`. `.wasm` is served as
  `application/wasm`, and model files (`.task`) as `application/octet-stream`, which `fetch` is
  fine with. The camera needs HTTPS, and Caddy already serves https://hearth.home.romanozumbe.de.
  On `http://…:9330` the plugin explains why the camera is unavailable and falls back to mouse/drift.
- **Plugin code runs with the page's rights** (frontend API), so `getUserMedia` works with no
  change to Hearth's core.

## Design

### Pieces (`plugins/parallax/web/`)
| File | Job |
|---|---|
| `main.js` | `activate(hearth)`: registers the view and the settings tab, wires the zone and audio |
| `track/camera.js` | camera on/off, visibility (Page Visibility + view shown), indicator |
| `track/face.js` | face landmarks → eye position in cm relative to the screen centre (port of `parallax-cam/src/head.rs`) |
| `track/hands.js` | hand landmarks → arming and gestures (P8, P9) |
| `track/filter.js` | One-Euro filter (port of `parallax-cam/src/filter.rs`) |
| `view/projection.js` | off-axis frustum from the eye and the screen rectangle |
| `view/scene-shelf.js`, `view/scene-planes.js` | the two scenes |
| `view/wave.js` | track bar + live waterfall |
| `view/ui3d.js` | text (title, artist, album) and buttons as 3D objects, raycasting |
| `calibrate.js` | the wizard (P10) |
| `vendor/` | three.js (ES module), MediaPipe `tasks-vision` (+ `wasm/`), models |

**Libraries.** I decided these myself; you can override them:
- **three.js**, vendored like butterchurn in Milkdrop. It handles the asymmetric frustum
  (`camera.projectionMatrix.makePerspective(l, r, t, b, near, far)`), raycasting and text
  textures. It is a plugin-local dependency, so the web app stays framework-free.
- **MediaPipe Tasks Vision** (Face Landmarker + Hand Landmarker, Apache-2.0):
  - one WASM runtime for both, with a GPU delegate;
  - iris landmarks give the eye centres more precisely than YuNet's eye points;
  - the hand model is the same family `parallax-cam` uses (palm detection + 21 landmarks).

  Size: about 28 MB (WASM 13.8 MB, face model 3.8 MB, hand model 7.8 MB), loaded only when the camera is switched on.
  The module contracts are in [plugins/parallax/CONTRACTS.md](../plugins/parallax/CONTRACTS.md).

### Tracking and projection
- **Eye position**, as in `head.rs` (pinhole model): distance = `f_px · IPD / ipd_px` with
  IPD = 6.3 cm (a setting) and `f_px` from the camera's FOV. x/y come from the eye midpoint.
  Then the One-Euro filter (`min_cutoff`, `beta` as in `parallax.toml`). Then the camera offset,
  which gives the eye in cm relative to the screen centre.
- **Frustum:** the scene camera sits at the eye and does not rotate. The frustum goes through the
  four screen edges (screen size in cm from calibration). This works in world units of cm, so a
  laptop is a small window and a TV a big one, as in `parallax-cam`.
- **Several faces (P11):** whoever is tracked first keeps control (matched to the face nearest
  their last position). After about 1.5 s without them the next face takes over, with a soft
  blend.
- **No face / no camera:** the eye eases back to the default position (about 60 cm in front of
  the centre; about 250 cm on a TV, from the diagonal). With the mouse over the view: it follows
  the mouse. Otherwise a slow drift, which can be switched off.
- **Rate:** face detection in a worker-free `requestVideoFrameCallback` loop at camera rate
  (about 30 fps). Rendering at display rate with the latest filtered pose. Hands run only every
  2nd frame until armed, then every frame.

### Scenes
Both scenes share the same pieces: cover, title/artist/album, the wave bar, Up next and
controls. Only their placement and the room around them differ. Text and controls sit close to
the screen plane (z ≈ 0 to −3 cm), so they stay sharp and readable. Depth goes to the room.

**1. Plattenregal/Bühne (built first)**
- A shallow box behind the glass (about 40 cm deep at laptop scale, scaled with the screen). The
  back wall shows the blurred cover or the artist picture, with soft light in the cover colour.
- **Cover** as a real sleeve, slightly tilted. Its record slides halfway out and turns while
  playing, and stops on pause.
- **Up next:** the next sleeves stand in a row on a shelf, staggered backwards. *Hover* or a
  *pinch* lifts one; pulling it forward and letting go = `jump`. Their number is a setting
  (1–6, like the app's Up next).
- **Wave bar** on the "floor" in front of the cover (see below).

**2. Schwebende Ebenen**
- No room: dark space in the cover colour. The background (blurred cover) is far back
  (about 2 m), the cover floats in the middle, text and controls are at the front.
- The **waterfall** is the centrepiece: wide, behind the cover and running deep into the scene.
- **Up next:** cards floating at increasing depth, the next one nearest.

Switching scenes: in the view (a button, key **S**) and in the plugin's settings. The choice is
stored per device.

### Wave bar (P6)
- **Track bar:** the whole track's waveform (`/api/tracks/{id}/waveform`, fetched once per
  track). It is a 3D band with the played part lit in the accent colour and the playhead as a
  bright edge. Click/touch/pinch-drag = `seek`. Live streams and tracks without a waveform: a
  plain bar, or none at all for live.
- **Waterfall:** about 30 times a second, the current live line (spectrum bands or oscilloscope:
  a setting) goes in at the front, on the track bar. Older lines move backwards in z (about 120
  lines in a ring buffer), and their opacity and brightness fade with depth. Head movement shows
  the waterfall's depth.
- It is one instanced line mesh (a ring buffer in a texture or a vertex buffer), so 120 lines ×
  128 points stay cheap.
- When nothing plays, the lines run out: the waterfall empties backwards.

### Input (P7, P8, P9)
- **Mouse/touch:** raycasting on the 3D objects: play/pause, next, previous, seek on the track
  bar, an Up next sleeve or card = `jump`, the cover = album details (`#/album/{id}`).
- **Keyboard/remote:** Hearth's own keys stay as they are and the plugin does not handle them
  again: Space = play/pause, Shift+←/→ = previous/next, V, W, F, C. The plugin adds:
  ←/→ = seek ±10 s, ↑/↓ = volume ±5 (the zone's `volume` control), Tab/arrows walk Up next,
  Enter = jump, S = scene, K = camera on/off, Shift+C = centre here (C is Hearth's colours key).
- **Gestures** (each can be switched off on its own, all in the settings):
  - **Arming:** an open hand held towards the camera for about 0.5 s. A ring fills around the
    shown hand skeleton and then the hand is "live". After about 4 s without a gesture it goes
    off again. Keeping the hand open and still (without arming first) does **not** trigger
    play/pause by mistake.
  - **Swipe** left/right (quick lateral movement of the armed hand) = previous/next.
  - **Open hand** held still for about 0.8 s while armed = play/pause.
  - **Pinch grab:**
    - on an Up next sleeve or card: pull forward = `jump`;
    - on the track bar: drag = seek, shown as a preview and applied on release.
  - **Volume:** pinch in empty space plus up/down = volume of the zone's outputs (relative, with
    the zone limits). A volume ring is shown while it is held.
  - Every triggered action is confirmed in the scene (a short flash or label), so a false
    trigger is noticed at once.

### Calibration wizard (P10)
Opens the first time the camera is switched on, and again from the view or the settings:
1. **Screen:** the diagonal in inches (a few presets: 13", 14", 16", 24", 27", 55", 65"; or
   free entry). Width and height in cm follow from the browser's aspect ratio
   (`screen.width/height`).
2. **Camera:** top centre / bottom centre / other (an offset in cm), plus the camera's FOV (a
   preset of 60°, adjustable).
3. **Centre:** sit normally, look at the middle, then *Übernehmen* (= C in `parallax-cam`).
4. **Check:** a test scene (a grid box). Move your head: does the box stay put in space? A
   slider for the strength (1.0 = physically correct).

Stored in `localStorage` per browser (`parallax.calibration`), like Hearth's per-browser
display choices. It is **not** in the appearance profile, because screens differ.

### Settings
- **Manifest `[settings]`** (the same for everyone, admin):
  - which gestures are allowed at all;
  - the waterfall source (spectrum/oscilloscope);
  - light mode (auto/on/off: half the waterfall lines, lower DPR).
- **Per device** (`localStorage`): calibration, scene, camera on/off, the user's own gesture
  switches (only within what the admin allows), drift on/off, strength.

Permissions in the manifest: `audio.spectrum`, `audio.waveform`, `storage`.

### Privacy (P12)
- The camera starts only when the view is visible **and** the camera switch is on. It stops on
  another view, a hidden tab, `destroy()`, or the switch.
- A camera icon in the view shows that it is running. Switching it off is one click or **K**.
- Frames are only analysed in the browser. Nothing is recorded, stored or sent, and there is no
  telemetry. Only the calibration (numbers) is stored, in the browser.

## Phases

| # | What | Done when |
|---|---|---|
| 1 | **Skeleton:** plugin package, view registered, three.js scene with off-axis projection, **mouse** as the eye; *Plattenregal/Bühne* with cover, text, controls (click), the track bar with seek | Picked under Display, it plays/pauses/skips/seeks with the mouse; moving the mouse shows depth |
| 2 | **Face tracking:** camera switch and indicator, Face Landmarker, eye position + One-Euro, calibration wizard, the rules for several faces, fallback to the centre/mouse/drift | On the laptop the box stays put in space when you move your head (wizard done); the camera goes off when you leave the view |
| 3 | **Wave waterfall** + Up next sleeves (click = jump), record animation, cover colour | The waterfall runs deep into the scene in time with the music; a click on a sleeve jumps there |
| 4 | **Keyboard/remote** (incl. focus ring through `hearth.ui` for screens without a pointer) | Everything in the view works without a mouse |
| 5 | **Hand gestures:** Hand Landmarker, arming, swipe, open hand, pinch grab, volume; each one can be switched off; confirmation in the scene | Armed: swipe skips, open hand pauses, a sleeve pulled forward plays, pinch up/down changes the volume; unarmed (coffee cup, hand at the head) nothing happens in 10 minutes of normal sitting |
| 6 | **Second scene** *Schwebende Ebenen* + scene switch (S) | Both scenes work and switch without a reload |
| 7 | **TV:** distance range 1.5–4 m (higher camera resolution, IPD-based distance at small face sizes), remote navigation, presets for big diagonals | Depends on the open TV setup; acceptance on the real TV |
| 8 | **Docs:** `plugins/parallax/README.md`, a mention in `docs/plugins.md` / the plugin list, CHANGELOG | |

## As built (2026-12-22)
- **Modules** as in [CONTRACTS.md](../plugins/parallax/CONTRACTS.md). Four were built in parallel
  against it and wired up in `web/main.js`. Their extensions to the contract are documented at the
  top of each module. Among them:
  - `recenter()` returns the new calibration (Shift+C saves it);
  - pinch events carry `purpose` (`any` / `grab` / `volume`) and `dz` (cm towards the viewer);
  - the scenes export `waveSize(screen)`.
- **The window:** the canvas's place on the physical screen comes from `screen`, `screenX/Y` and
  the browser's toolbar height (`view/projection.js`). It is exact in full screen and close in a
  window. The eye from the tracker is moved into the canvas's frame before the off-axis
  frustum is applied.
- **Grabbing a sleeve:** pull the pinched hand about 8 cm towards you, then let go; letting go
  earlier puts it back.
- **Up next:** with repeat "all" it goes on at the top of the queue.
- **Buttons live in the scene** (3D: transport, camera, scene, calibrate). There is no DOM
  button bar. The camera button is in the accent colour while the camera runs. A ring over the
  hand shows arming, and short labels confirm each action.
- **Hearth's own Now Playing rebuilds its view box on every new track:** the plugin's overlays
  follow the canvas, and the calibration is a dialog over the page.
- **One fix in the app:** `npPluginView` printed "null" below a plugin view when no plugin fills
  the `now.overlay` slot. Milkdrop always does, so it never showed before.
- **Tests:**
  - `parallaxjs`: the modules' pure helpers, 365 checks;
  - `parallaxgui`: the plugin in the web app (jsdom);
  - `parallaxe2e`: the real view in headless Chromium. It loads the plugin, renders, follows the
    mouse, clicks the 3D next button, checks the volume key, switches the scene, starts the
    camera (MediaPipe loads, the calibration opens), and checks Space and that there are no JS
    errors. `tests/e2e/browser.mjs` got the options `webgl` and `fakeCamera` for it.
- **Not done in phase 4:** `hearth.ui.focus` (the app's focus ring). Tab/Shift+Tab walk the
  scene's buttons and the next tracks through the scene's own hover highlight instead, and
  Enter activates.
- **Known rough edges (scenes):**
  - at large head offsets (more than about 8 cm off centre) the record can slip behind the
    artist line;
  - light themes give mid-grey walls;
  - there is no elapsed/total time in the scene.

## Open questions
- **TV setup (P1):** what drives the TV? A PC/HTPC with a browser and a webcam works as planned.
  A Fire TV or Android TV would need another route (e.g. the Android app, or a separate machine
  that sends the pose), which is not part of this plan. This decides phase 7.
- **Tracking at TV distance:** at 3 m a face is only about 40 px wide in 720p. The Face
  Landmarker may need 1080p from the camera and a crop around the last face. To be measured in
  phase 7.
- **Light mode:** whether a cheaper rendering is needed on weaker laptops shows in phase 3.

## Risks
- **Text in WebGL:** sharpness at a DPR of 2. Canvas textures at twice the size, or SDF text if
  needed.
- **False gestures:** mitigated by arming, per-gesture switches and a visible confirmation, and
  verified in the phase 5 acceptance test.
- **Size:** about 28 MB of models and WASM, loaded only once the camera is on and cached by the
  browser.
