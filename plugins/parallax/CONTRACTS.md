# Parallax plugin: module contracts (internal)

The interfaces between the plugin's modules, so they can be built in parallel. The plan is
[plan/parallax.md](../../plan/parallax.md). Every module is an ES module under `web/`, imports
only its siblings and `vendor/` by relative URL (`new URL("…", import.meta.url)`), and exports
its **pure helpers** separately so `tests/ui/parallax.mjs` can test them in Node/jsdom without
WebGL or a camera, like `tests/ui/milkdrop.mjs` does.

**Units:**
- Lengths are in **centimetres** in world space, with the origin at the **centre of the
  screen**: +x is right, +y is up, +z is towards the viewer. The screen is the plane z = 0, and
  the scene lives at z < 0 (behind the glass). Text and controls sit at z ≈ 0 to −3.
- Times are in seconds (`t`, `dt`) unless a name ends in `Ms`.

**three.js** is imported as `import * as THREE from "../vendor/three-0.188.0/three.module.js"`
(adjust the relative path). Modules that need three take it as an argument, `create…(THREE, …)`,
so tests can pass a stand-in.

## Owners
| File | Owner |
|---|---|
| `web/main.js`, `web/view/projection.js`, `web/colors.js`, `plugin.toml`, `README.md` | integrator |
| `web/track/filter.js`, `vision.js`, `camera.js`, `face.js`, `web/calib.js`, `web/calibrate.js` | tracking |
| `web/track/hands.js` | gestures |
| `web/view/wave.js` | wave |
| `web/view/ui3d.js`, `web/view/scene-shelf.js`, `web/view/scene-planes.js` | scenes |

Don't edit another owner's files. If you need something from another owner, write it down
in your report: what you need and why.

## `colors.js` (integrator)
`currentColors(rootEl) → { accent, accent2, text, text2, bg, fromCover: bool }`. Values are CSS
colour strings. It follows `document.documentElement.dataset.npColors`:
- `"cover"`: the accent comes from the cover (`coverAccent(img)`, as in the app's
  `npCoverColor`);
- `"theme"`: everything comes from the theme's `--accent`, `--accent-2`, `--text`, `--text-2`,
  `--bg`.

Scenes and the wave only take colours through `setColors(colors)`.

## `track/filter.js` (tracking)
```js
export class OneEuro { constructor({ minCutoff = 1.0, beta = 4.0, dCutoff = 1.0 } = {}); filter(x, t); reset(); }
export class OneEuro3 { /* same, on {x,y,z} */ filter(v, t) → {x,y,z}; reset(); }
```
A port of `~/localdev/parallax-cam/src/filter.rs`.

## `calib.js` (tracking)
```js
export const DEFAULTS = { diagonalIn: 14, widthCm, heightCm, camera: "top", cameraOffsetCm: {x:0,y:0,z:0},
  hfovDeg: 60, ipdCm: 6.3, centre: {x:0,y:0,z:60}, strength: 1.0, done: false };
export function screenFromDiagonal(inches, aspect) → { widthCm, heightCm }
export function loadCalib(storage = localStorage) → calib        // key "parallax.calibration", defaults filled in
export function saveCalib(calib, storage = localStorage)
export function defaultEye(calib) → {x,y,z}                       // the resting eye: about 60 cm on a laptop, more on big screens
```

## `track/vision.js` (tracking)
```js
export async function loadVision() → WasmFileset                  // once; vendor/tasks-vision-1.5.0/wasm, SIMD build only
export async function loadTasks() → { FaceLandmarker, HandLandmarker, FilesetResolver }   // dynamic import of vision_bundle.mjs
export const MODELS = { face: URL, hand: URL }                     // vendor/models/*.task
```
Nothing is loaded until the camera is switched on.

## `track/camera.js` (tracking)
```js
export function cameraAvailable() → { ok: bool, reason: "insecure" | "unsupported" | null }
export function createCamera({ width = 1280, height = 720 } = {}) → {
  start(): Promise<HTMLVideoElement>, stop(), running: bool, video: HTMLVideoElement | null,
  onChange(fn) → unsubscribe        // fn(running)
}
```

## `track/face.js` (tracking)
```js
// pure
export function eyeFromLandmarks(lm, videoW, videoH, calib) → {x,y,z} | null   // lm: normalised face landmarks; iris centres 468/473
export function pickFace(faces, state, t) → { index, state }                    // P11: the first stays until gone ~1.5 s
// live
export function createFaceTracker({ camera, calib }) → {
  start(): Promise<void>, stop(),
  pose(t) → { eye: {x,y,z}, tracked: bool, faces: number, source: "camera" | "mouse" | "drift" | "rest" },
  recenter(),                   // the current head position becomes calib.centre
  setCalib(calib), pointer(xNorm, yNorm | null),   // mouse fallback: -1..1, null = gone
  destroy()
}
```
`pose()` always returns an eye. Without a face it eases (about 0.6 s) to the mouse when one is
given, else to a slow drift (when `calib.drift !== false`), else to `defaultEye`.

## `track/hands.js` (gestures)
```js
// pure
export function isOpenPalm(lm) → bool; export function pinchAmount(lm) → number /* cm-ish */;
export function detectSwipe(history /* [{x,t}] */) → -1 | 0 | 1;
export function createGestureMachine(enabled) → { step(frame, t) → events[] }     // arming, P8/P9, tested with scripted frames
// live
export function createHandTracker({ camera, enabled }) → {
  start(), stop(), setEnabled({ swipe, palm, pinch, volume }),
  update(t) → { armed: bool, armProgress: 0..1, hand: [{x,y,z}] | null /* screen cm, mirrored */, pinch: bool },
  onGesture(fn) → unsubscribe, destroy()
}
```
Gesture events: `{ type: "armed" }`, `{ type: "disarmed" }`, `{ type: "swipe", dir: -1|1 }`,
`{ type: "palm" }`, `{ type: "pinch-start", at: {x,y} }`, `{ type: "pinch-move", at: {x,y}, dy }`,
`{ type: "pinch-end", at: {x,y} }`. The integrator turns them into actions: the target under
`at` decides between grabbing a sleeve, seeking and volume (empty space).

## `view/projection.js` (integrator)
`frustum(eye, screen, near) → {left,right,top,bottom}` (pure). `applyOffAxis(camera, eye, screen, near, far)`.

## `view/wave.js` (wave)
```js
// pure
export function parseWaveform(buf /* ArrayBuffer 2001 bytes: version, 1000 peaks, 1000 brightness */) → { peaks: Float32Array, bright: Float32Array } | null
export function resample(arr, n) → Float32Array
export function liveLine(spectrumOrWave, n, mode /* "spectrum" | "scope" */) → Float32Array 0..1
// live
export function createWave(THREE, { widthCm, heightCm, depthCm = 40, lines = 120, points = 128, light = false }) → {
  group: THREE.Group,         // the integrator places it; origin = front-left-bottom of the track bar
  setTrack(wave | null), setProgress(f /* 0..1 */, live: bool),
  pushLive(line /* Float32Array 0..1 */), setColors(colors), update(dt, t),
  hit(raycaster) → f | null,  // the seek position under the ray, or null
  setPreview(f | null),       // drag-to-seek preview
  dispose()
}
```

## `view/ui3d.js` and scenes (scenes)
```js
// ui3d.js
export function textTexture(THREE, text, { font, size, color, maxWidthPx }) → THREE.CanvasTexture
export function createButton(THREE, { icon: "play"|"pause"|"next"|"prev"|"camera"|"scene"|"calibrate", sizeCm }) → THREE.Mesh  // userData.action
// scene-shelf.js and scene-planes.js export the same shape:
export function createScene(THREE, { screen /* {widthCm,heightCm} */, wave /* from createWave */, light }) → {
  group: THREE.Group, name,
  layout(screen),                              // on resize/calibration
  setItem(item /* hearth zone.now_playing */, coverTexture | null),
  setUpNext(items /* queue after index, max n */, textures),
  setPlaying(bool), setColors(colors), setBackground(texture | null),
  targets() → THREE.Object3D[],                // with userData.action: "play_pause"|"next"|"previous"|"album"|{jump:index}|"seek"
  hover(obj | null), lift(obj, amount 0..1),   // Up next grab feedback
  update(dt, t), dispose()
}
```
The scene owns where things are; the wave's group gets placed by the scene in `layout`.
