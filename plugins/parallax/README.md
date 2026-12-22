# Parallax plugin

Now Playing as a window into a 3D space behind the screen. The webcam follows your head in the
browser, and an off-axis projection keeps the scene fixed in space, as if the screen were glass:
the cover, a wave waterfall running into the depth, Up next, and hand gestures. Without a camera
the view follows the mouse or drifts slowly. Plan and decisions:
[plan/parallax.md](../../plan/parallax.md). Module interfaces: [CONTRACTS.md](CONTRACTS.md).

It comes with Hearth and starts switched off. An admin switches it on in **Settings → Plugins**,
and then **Parallax** is a Now Playing view under Display (or **V**). It is never offered on a
bridge's kiosk screen.

**The camera:**
- It needs Hearth's https address. Browsers only allow the camera on secure pages.
- It runs only while the view is shown and its camera switch is on (**K**).
- Frames are analysed in the browser and never stored or sent.
- The first time it is switched on, a short calibration asks for the screen's diagonal and the
  camera's position.

## What's in here

| Path | What | Licence |
|---|---|---|
| `web/main.js` | the view: loading, zone, input, gestures → actions | MIT (Hearth) |
| `web/view/` | projection, scenes, 3D UI, wave waterfall | MIT (Hearth) |
| `web/track/` | camera, face and hand tracking, One-Euro filter | MIT (Hearth) |
| `web/calib.js`, `web/calibrate.js`, `web/colors.js` | calibration, the wizard, colours | MIT (Hearth) |
| `web/vendor/three-0.188.0/` | three.js 0.188.0 (`build/three.module.js`, `three.core.js`), unchanged from npm | MIT, `LICENSE-three` |
| `web/vendor/tasks-vision-1.5.0/` | MediaPipe Tasks Vision 1.5.0 (`vision_bundle.mjs`, `wasm/vision_wasm_internal.*`, the SIMD build only), from npm; only the source map comment removed | Apache-2.0, `LICENSE`, `NOTICE` |
| `web/vendor/models/face_landmarker.task` | MediaPipe Face Landmarker (float16, v1), sha256 `64184e22…0bc9ff` | Apache-2.0 |
| `web/vendor/models/hand_landmarker.task` | MediaPipe Hand Landmarker (float16, v1), sha256 `fbc2a300…cde1` | Apache-2.0 |

The models come from `storage.googleapis.com/mediapipe-models/{face,hand}_landmarker/…/float16/1/`.

## Updating the libraries

Download the new version into an empty folder (`npm pack three @mediapipe/tasks-vision`) and
copy the files listed above into a new versioned folder. Then change the paths in `web/main.js`
and `web/track/vision.js`, and remove the old folder.
