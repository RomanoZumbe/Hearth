// Head tracking: face landmarks -> the viewer's eye in cm relative to the screen centre, a port
// of parallax-cam's src/head.rs (pinhole model) with MediaPipe's Face Landmarker in place of
// YuNet: the iris centres (landmarks 468 and 473) give the eyes. Then the One-Euro filter,
// the calibration's correction and strength, the "first face keeps control" rule (P11), and a
// fallback without a face: the mouse, a slow drift, or the resting position (P2, P12).
// Frames are only analysed here; nothing is stored or sent.
//
// Axes and units as in CONTRACTS.md: cm, origin at the screen centre, +x right, +y up,
// +z towards the viewer. Times in seconds.

import { OneEuro3 } from "./filter.js";
import { cameraPosition, defaultEye, normalizeCalib } from "../calib.js";

export const IRIS = [468, 473];            // the iris centres (right and left eye)
const CORNERS = [[33, 133], [362, 263]];   // eye corners, for landmark sets without irises
export const HOLD_S = 0.5;                 // a lost face holds its last position this long
export const KEEP_S = 1.5;                 // P11: the first face keeps control this long while gone
export const SWITCH_BLEND_S = 0.5;         // blend when another face takes over (or one comes back)
export const FALLBACK_BLEND_S = 0.6;       // ease to the mouse / drift / rest
export const DRIFT_PERIOD_S = 20;

// ---------- pure helpers ----------

const lerp = (a, b, k) => a + (b - a) * k;
const lerp3 = (a, b, k) => ({ x: lerp(a.x, b.x, k), y: lerp(a.y, b.y, k), z: lerp(a.z, b.z, k) });
const smooth = (k) => { const c = Math.min(1, Math.max(0, k)); return c * c * (3 - 2 * c); };

/** The eyes in pixels: their midpoint and their distance, or null without usable points. */
export function eyePixels(lm, videoW, videoH) {
  if (!lm || !videoW || !videoH) return null;
  const at = (i) => lm[i] && Number.isFinite(lm[i].x) && Number.isFinite(lm[i].y) ? { x: lm[i].x * videoW, y: lm[i].y * videoH } : null;
  let a = at(IRIS[0]), b = at(IRIS[1]);
  if (!a || !b) {
    const mid = ([i, j]) => { const p = at(i), q = at(j); return p && q ? { x: (p.x + q.x) / 2, y: (p.y + q.y) / 2 } : null; };
    a = mid(CORNERS[0]); b = mid(CORNERS[1]);
  }
  if (!a || !b) return null;
  const dist = Math.hypot(a.x - b.x, a.y - b.y);
  if (!(dist >= 1)) return null;
  return { mid: { x: (a.x + b.x) / 2, y: (a.y + b.y) / 2 }, dist };
}

/** Normalised face landmarks -> the eye midpoint in cm relative to the screen centre (raw:
 *  before the filter, the recenter correction and the strength). Pinhole model as in head.rs:
 *  distance = f_px * ipd / ipd_px, x/y from the eye midpoint, mirrored in x because the camera
 *  looks at the viewer; then the camera's own position is added. */
export function eyeFromLandmarks(lm, videoW, videoH, calib) {
  const e = eyePixels(lm, videoW, videoH);
  if (!e) return null;
  const c = calib || normalizeCalib({});
  const f = (videoW / 2) / Math.tan((c.hfovDeg * Math.PI / 180) / 2);
  const z = f * c.ipdCm / e.dist;
  const cx = e.mid.x - videoW / 2, cy = e.mid.y - videoH / 2;
  const cam = cameraPosition(c);
  return { x: cam.x - cx * z / f, y: cam.y - cy * z / f, z: cam.z + z };
}

/** A face's place and size in the image (normalised 0..1), for matching it between frames. */
export function faceSummary(lm) {
  if (lm && Number.isFinite(lm.x) && Number.isFinite(lm.y)) return { x: lm.x, y: lm.y, size: lm.size || 0 };
  let x0 = Infinity, y0 = Infinity, x1 = -Infinity, y1 = -Infinity;
  for (const p of lm || []) { if (p.x < x0) x0 = p.x; if (p.x > x1) x1 = p.x; if (p.y < y0) y0 = p.y; if (p.y > y1) y1 = p.y; }
  if (!(x1 >= x0)) return null;
  return { x: (x0 + x1) / 2, y: (y0 + y1) / 2, size: Math.max(x1 - x0, y1 - y0) };
}

/** P11: which face controls the view. `faces` are landmark arrays (or {x, y, size}); `state`
 *  is the previous call's (null at first). The face in control is followed to the nearest
 *  face of each frame; while it is missing nobody else takes over until it has been gone for
 *  `keepS`; then the largest face does. `state.since` changes whenever control changes hands
 *  (for the blend). index -1 = no face in control in this frame. */
export function pickFace(faces, state, t, { keepS = KEEP_S, match = 0.15, matchSpeed = 0.3 } = {}) {
  const sums = (faces || []).map(faceSummary);
  const valid = sums.map((s, i) => (s ? i : -1)).filter((i) => i >= 0);
  if (!valid.length) return { index: -1, state: state || null };
  if (state && state.lastSeen != null) {
    let best = -1, bestD = Infinity;
    for (const i of valid) { const d = Math.hypot(sums[i].x - state.x, sums[i].y - state.y); if (d < bestD) { bestD = d; best = i; } }
    const gone = Math.max(0, t - state.lastSeen);
    // (a face that was gone for a moment may have moved a little further)
    const tol = Math.max(match, 0.75 * (state.size || 0)) + Math.min(0.15, matchSpeed * gone);
    if (best >= 0 && bestD <= tol) return { index: best, state: { ...state, x: sums[best].x, y: sums[best].y, size: sums[best].size, lastSeen: t } };
    if (gone < keepS) return { index: -1, state };
  }
  let big = valid[0];
  for (const i of valid) if (sums[i].size > sums[big].size) big = i;
  return { index: big, state: { id: (state?.id || 0) + 1, x: sums[big].x, y: sums[big].y, size: sums[big].size, lastSeen: t, since: t } };
}

/** The measured eye with the calibration applied: the recenter correction on x/y, then
 *  `strength` scales the offset from the centre (1.0 = physically correct). */
export function applyCalib(eye, calib) {
  const c = calib, tr = c.trimCm || { x: 0, y: 0 }, ctr = c.centre, s = c.strength;
  const e = { x: eye.x + tr.x, y: eye.y + tr.y, z: eye.z };
  return { x: ctr.x + (e.x - ctr.x) * s, y: ctr.y + (e.y - ctr.y) * s, z: Math.max(5, ctr.z + (e.z - ctr.z) * s) };
}

/** The mouse as the eye: -1..1 across the view (y up) moves the head over most of the screen. */
export function mouseEye(nx, ny, calib) {
  const rest = defaultEye(calib);
  return { x: rest.x + nx * 0.6 * calib.widthCm, y: rest.y + ny * 0.6 * calib.heightCm, z: rest.z };
}

/** The slow drift: a small Lissajous figure (3:2) around the resting eye, a few cm on a
 *  laptop, scaled with the screen. */
export function driftEye(t, calib) {
  const rest = defaultEye(calib), w = 2 * Math.PI * t / DRIFT_PERIOD_S;
  return { x: rest.x + Math.max(2, 0.12 * calib.widthCm) * Math.sin(w), y: rest.y + Math.max(1.5, 0.12 * calib.heightCm) * Math.sin(1.5 * w + 0.7), z: rest.z };
}

/** The tracking logic without a camera: feed it the detector's faces with `observe`, read the
 *  eye with `pose`. Times in seconds on one clock. */
export function createHeadState({ calib, minCutoff = 1.0, beta = 4.0 } = {}) {
  let c = normalizeCalib(calib || {});
  // The filter works in metres, so minCutoff/beta mean what they mean in parallax.toml.
  const filter = new OneEuro3({ minCutoff, beta });
  let pick = null, seenAt = -Infinity, eye = null, faces = 0, facesAt = -Infinity;
  let ptr = null, out = null, blend = null;

  return {
    observe(faceLandmarks, videoW, videoH, t) {
      faces = (faceLandmarks || []).length; facesAt = t;
      const prevId = pick?.id;
      const r = pickFace(faceLandmarks, pick, t);
      pick = r.state;
      if (r.index < 0) return;
      const raw = eyeFromLandmarks(faceLandmarks[r.index], videoW, videoH, c);
      if (!raw) return;
      if (pick.id !== prevId || t - seenAt > HOLD_S) filter.reset();   // another face, or back after a gap
      const m = filter.filter({ x: raw.x / 100, y: raw.y / 100, z: raw.z / 100 }, t);
      eye = { x: m.x * 100, y: m.y * 100, z: m.z * 100 };
      seenAt = t;
    },
    pose(t) {
      const tracked = eye != null && t - seenAt <= HOLD_S;
      let target, source, key;
      if (tracked) { target = applyCalib(eye, c); source = "camera"; key = "camera:" + (pick?.id ?? 0); }
      else if (ptr) { target = mouseEye(ptr.x, ptr.y, c); source = "mouse"; key = source; }
      else if (c.drift !== false) { target = driftEye(t, c); source = "drift"; key = source; }
      else { target = defaultEye(c); source = "rest"; key = source; }
      if (!blend || blend.key !== key) blend = { key, from: out || target, start: t, dur: source === "camera" ? SWITCH_BLEND_S : FALLBACK_BLEND_S };
      out = lerp3(blend.from, target, smooth((t - blend.start) / blend.dur));
      return { eye: { ...out }, tracked, faces: t - facesAt <= HOLD_S ? faces : 0, source };
    },
    /** The current head position becomes the centre (Shift+C, the wizard's "Use this
     *  position"): x/y get a correction, the distance is kept as measured. Returns the new
     *  calibration (save it), or null while no face is tracked. */
    recenter(t = seenAt) {
      if (!eye || t - seenAt > HOLD_S) return null;
      c = { ...c, trimCm: { x: c.centre.x - eye.x, y: c.centre.y - eye.y }, centre: { ...c.centre, z: eye.z } };
      return structuredClone(c);
    },
    setCalib(next) { c = normalizeCalib(next || {}); },
    get calib() { return structuredClone(c); },
    pointer(x, y) { ptr = x == null || y == null || !Number.isFinite(x) || !Number.isFinite(y) ? null : { x: Math.max(-1, Math.min(1, x)), y: Math.max(-1, Math.min(1, y)) }; },
    /** The filtered eye before calibration (for the wizard's readout), or null. */
    measured(t) { return eye && t - seenAt <= HOLD_S ? { ...eye } : null; },
  };
}

// ---------- live ----------

/** The face tracker on a camera from camera.js. start() switches the camera on if needed and
 *  loads the Face Landmarker; stop() ends the detection loop (the camera is the caller's to
 *  stop: the hand tracker may share it). */
export function createFaceTracker({ camera, calib } = {}) {
  const head = createHeadState({ calib });
  const clock = () => performance.now() / 1000;
  let landmarker = null, loading = null, wanted = false, token = 0, errors = 0, error = null;
  let stamp = null;

  async function load() {
    const { loadTasks, createTask, MODELS, videoClock } = await import("./vision.js");
    const { FaceLandmarker } = await loadTasks();
    const task = await createTask(FaceLandmarker, MODELS.face, { runningMode: "VIDEO", numFaces: 3, outputFaceBlendshapes: false, outputFacialTransformationMatrixes: false });
    stamp = videoClock();
    return task;
  }

  function detect(video) {
    if (!landmarker || !video.videoWidth || video.readyState < 2) return;
    try {
      const r = landmarker.detectForVideo(video, stamp());
      head.observe(r?.faceLandmarks || [], video.videoWidth, video.videoHeight, clock());
      errors = 0;
    } catch (e) {
      error = e;
      if (++errors > 30) { console.error("parallax face tracking stopped", e); halt(); }
    }
  }

  function loop(video) {
    const my = ++token;
    if (!video) return;
    let lastTime = -1;
    const rvfc = typeof video.requestVideoFrameCallback === "function";
    const next = () => {
      if (my !== token) return;
      if (rvfc) video.requestVideoFrameCallback(() => { if (my !== token) return; detect(video); next(); });
      else requestAnimationFrame(() => {
        if (my !== token) return;
        if (video.currentTime !== lastTime) { lastTime = video.currentTime; detect(video); } // camera rate at most
        next();
      });
    };
    next();
  }
  const halt = () => { token++; };

  const unsub = camera?.onChange?.((running) => {
    if (running && wanted && landmarker) loop(camera.video);
    else if (!running) halt();
  });

  return {
    async start() {
      wanted = true; error = null;
      if (!camera.running) await camera.start();
      if (!landmarker) {
        loading ||= load().finally(() => { loading = null; });
        const task = await loading;
        landmarker ||= task;
        if (landmarker !== task) task.close?.();
      }
      if (wanted && camera.running && camera.video) loop(camera.video);
    },
    stop() { wanted = false; halt(); },
    pose(_t) { return head.pose(clock()); },
    recenter() { return head.recenter(clock()); },
    setCalib(c) { head.setCalib(c); },
    pointer(x, y) { head.pointer(x, y); },
    measured() { return head.measured(clock()); },
    get calib() { return head.calib; },
    get error() { return error; },
    get delegate() { return landmarker?.parallaxDelegate || null; },
    destroy() { wanted = false; halt(); unsub?.(); try { landmarker?.close?.(); } catch {} landmarker = null; },
  };
}
