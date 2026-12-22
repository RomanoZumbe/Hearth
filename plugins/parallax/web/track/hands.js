// Hand gestures for the Parallax view (plan/parallax.md P7–P9): MediaPipe's Hand Landmarker
// in the browser → arming, swipe, open hand, pinch (grab / volume). All gesture logic lives in
// a pure state machine (`createGestureMachine`) that is fed one frame at a time, so it can be
// tested with scripted landmark sets (tests/ui/parallax-hands.mjs). The live tracker only runs
// the model and feeds the machine.
//
// Units: the machine measures movement in real centimetres in front of the camera (from the
// model's metric world landmarks against the hand's size in the image), so the thresholds are
// the same on a laptop and a TV. `at` is the hand on the screen rectangle (screen cm, origin
// at the centre, +x right, +y up, mirrored: the camera faces the viewer).
//
// Rules (P9): nothing fires until the hand is armed: an open palm towards the camera, fingers
// up, held still for ARM_HOLD. Armed, it disarms after DISARM_AFTER without a gesture, or when
// the hand is gone for LOST_DISARM. Each gesture resets the disarm timer.
// - swipe: ≥ SWIPE_CM sideways within SWIPE_WINDOW, mostly horizontal → { type: "swipe", dir }
//   (+1 = towards the screen's right), then a cooldown.
// - palm: an open hand held still for PALM_HOLD → { type: "palm" }. Not the arming hold
//   itself: after arming (and after every swipe or palm) the hand must first close or move
//   PALM_RELEASE_CM away, so "arm and keep holding" never pauses by mistake.
// - pinch: thumb tip ↔ index tip below PINCH_ON_CM (2 frames) starts, above PINCH_OFF_CM
//   (2 frames) or the hand gone ends: pinch-start / pinch-move { dy, dz } / pinch-end. dy is the
//   real vertical movement since the start in cm (+ = up), dz the movement towards the viewer.
//   Every pinch event carries `purpose`:
//     "any"    pinch and volume on: the integrator picks by the target under `at`;
//     "grab"   only pinch on: grab a sleeve or the track bar, never volume;
//     "volume" only volume on: always volume, whatever is under `at`;
//   both off: no pinch events at all. While pinching, swipe and palm are suppressed.

/** Thresholds (seconds, cm). Pass overrides as createGestureMachine(enabled, { thresholds }). */
export const THRESHOLDS = {
  armHold: 0.5,          // open palm held still this long → armed
  stillCm: 3.0,          // "still": the smoothed hand stays within this over STILL_WINDOW
  stillWindow: 0.3,
  disarmAfter: 4.0,      // armed, no gesture this long → disarmed
  lostGrace: 0.3,        // hand missing shorter than this: nothing changes
  lostDisarm: 1.0,       // hand missing longer than this: disarmed
  swipeCm: 15,
  swipeWindow: 0.35,
  swipeRatio: 0.5,       // |dy| ≤ ratio · |dx|
  swipeCooldown: 0.8,
  palmHold: 0.8,
  palmCooldown: 1.0,
  palmReleaseCm: 6,
  pinchOnCm: 3.0,        // parallax.toml pinch_cm
  pinchOffCm: 4.5,
  debounce: 2,           // frames a changed hand shape / pinch must persist
  glitchCm: 30,          // a jump this big within one frame is ignored once
};

const FINGERS = [[5, 6, 7, 8], [9, 10, 11, 12], [13, 14, 15, 16], [17, 18, 19, 20]];
const PALM = [0, 5, 9, 13, 17];

// ---------------------------------------------------------------- pure helpers

const d2 = (a, b, aspect) => Math.hypot(a.x - b.x, (a.y - b.y) / aspect);
const d3 = (a, b) => Math.hypot(a.x - b.x, a.y - b.y, (a.z || 0) - (b.z || 0));

/** An open palm towards the camera: all four fingers straight and extended, fingers pointing
 *  up (within ~50°), the palm roughly frontal (its width not foreshortened by a side view),
 *  the thumb not touching the index tip.
 *  `lm`: the 21 normalised image landmarks; `aspect`: video width / height. */
export function isOpenPalm(lm, aspect = 16 / 9) {
  if (!lm || lm.length < 21) return false;
  const palmLen = d2(lm[0], lm[9], aspect);
  if (!(palmLen > 1e-4)) return false;
  // fingers up: the wrist → middle MCP direction against the image's up (y grows downwards)
  if ((lm[0].y - lm[9].y) / aspect / palmLen < Math.cos(50 * Math.PI / 180)) return false;
  // frontal: index MCP ↔ pinky MCP vs the palm length (≈ 0.65 frontal, < 0.42 beyond ~55°)
  if (d2(lm[5], lm[17], aspect) / palmLen < 0.42) return false;
  // thumb away from the index tip: an "OK" sign or a pinch is no open palm
  if (d2(lm[4], lm[8], aspect) / palmLen < 0.35) return false;
  for (const [mcp, pip, dip, tip] of FINGERS) {
    const path = d2(lm[mcp], lm[pip], aspect) + d2(lm[pip], lm[dip], aspect) + d2(lm[dip], lm[tip], aspect);
    const chord = d2(lm[mcp], lm[tip], aspect);
    if (chord < 0.85 * path) return false;                                  // bent
    if (chord < 0.45 * palmLen) return false;                               // curled or pointing at the camera
    if (d2(lm[0], lm[tip], aspect) < 1.1 * d2(lm[0], lm[pip], aspect)) return false;  // folded back
  }
  return true;
}

/** Thumb tip ↔ index tip in cm, from the metric world landmarks (metres). Infinity without. */
export function pinchAmount(world) {
  if (!world || world.length < 21) return Infinity;
  return d3(world[4], world[8]) * 100;
}

/** A swipe in `history` ([{x, y?, t}] in cm, oldest first): the newest point is ≥ swipeCm
 *  sideways from a point no older than swipeWindow, and mostly horizontal. → -1 | 0 | 1. */
export function detectSwipe(history, th = THRESHOLDS) {
  const n = history?.length || 0;
  if (n < 2) return 0;
  const last = history[n - 1];
  for (let i = n - 2; i >= 0 && last.t - history[i].t <= th.swipeWindow; i--) {
    const dx = last.x - history[i].x, dy = (last.y ?? 0) - (history[i].y ?? 0);
    if (Math.abs(dx) >= th.swipeCm && Math.abs(dy) <= th.swipeRatio * Math.abs(dx)) return Math.sign(dx);
  }
  return 0;
}

/** The hand in real cm in front of the camera, from image + world landmarks: `pos` = palm
 *  centre {x, y} (mirrored, +x = the viewer's right, +y up), `depth` = distance to the camera,
 *  `cmPerUnit` = cm per image width at the hand. The scale takes the least foreshortened palm
 *  segment, so a turned hand does not seem farther away. null if the hand is degenerate. */
export function handMetrics(lm, world, aspect = 16 / 9, hfovDeg = 60) {
  if (!lm || lm.length < 21 || !world || world.length < 21) return null;
  let cmPerUnit = Infinity;
  for (const [a, b] of [[0, 5], [0, 9], [0, 17], [5, 17]]) {
    const img = d2(lm[a], lm[b], aspect);
    if (img > 1e-4) cmPerUnit = Math.min(cmPerUnit, d3(world[a], world[b]) * 100 / img);
  }
  if (!Number.isFinite(cmPerUnit)) return null;
  let u = 0, v = 0;
  for (const i of PALM) { u += lm[i].x; v += lm[i].y; }
  u /= PALM.length; v /= PALM.length;
  return {
    pos: { x: (0.5 - u) * cmPerUnit, y: (0.5 - v) / aspect * cmPerUnit },
    depth: cmPerUnit / (2 * Math.tan(hfovDeg * Math.PI / 360)),
    cmPerUnit,
  };
}

/** A normalised image point → the screen rectangle (cm, centre origin, mirrored). The central
 *  part of the image (without `margin` on each side) spans the whole screen, so its edges are
 *  reachable; clamped to the screen. */
export function imageToScreen(p, screen, margin = 0.1) {
  const span = 1 - 2 * margin;
  const clamp = (x) => Math.max(-0.5, Math.min(0.5, x));
  return { x: clamp((0.5 - p.x) / span) * screen.widthCm, y: clamp((0.5 - p.y) / span) * screen.heightCm };
}

/** The point the hand aims with: between thumb tip and index tip. */
export function pinchPoint(lm) {
  return { x: (lm[4].x + lm[8].x) / 2, y: (lm[4].y + lm[8].y) / 2 };
}

/** The most prominent hand (largest palm in the image) of a result's landmark lists, or -1. */
export function pickHand(hands, aspect = 16 / 9) {
  let best = -1, size = 0;
  (hands || []).forEach((lm, i) => {
    const s = lm?.length >= 21 ? d2(lm[0], lm[9], aspect) + d2(lm[5], lm[17], aspect) : 0;
    if (s > size) { size = s; best = i; }
  });
  return best;
}

/** A small One-Euro filter on {x, y[, z]} (kept here so the gestures need no other module). */
function euro({ minCutoff = 1.5, beta = 0.05, dCutoff = 1.0 } = {}) {
  const a = (c, dt) => 1 / (1 + 1 / (2 * Math.PI * c * dt));
  let prev = null, dprev = null, tprev = 0;
  return {
    reset() { prev = null; },
    filter(v, t) {
      if (!prev || t <= tprev) { prev = { ...v }; dprev = Object.fromEntries(Object.keys(v).map((k) => [k, 0])); tprev = t; return { ...v }; }
      const dt = t - tprev; tprev = t;
      const speed = Math.hypot(...Object.keys(v).map((k) => (v[k] - prev[k]) / dt));
      const ad = a(dCutoff, dt);
      const out = {};
      for (const k of Object.keys(v)) {
        dprev[k] += ad * ((v[k] - prev[k]) / dt - dprev[k]);
        out[k] = prev[k] + a(minCutoff + beta * speed, dt) * (v[k] - prev[k]);
      }
      prev = out;
      return { ...out };
    },
  };
}

const dist = (a, b) => Math.hypot(a.x - b.x, a.y - b.y);

/** The gesture state machine. `enabled` = { swipe, palm, pinch, volume } (missing = on).
 *  step(frame, t) → events; frame = { lm, world, at: {x, y}, aspect? } or null (no hand).
 *  opts: { aspect = 16/9, hfovDeg = 60, thresholds }. */
export function createGestureMachine(enabled = {}, opts = {}) {
  const th = { ...THRESHOLDS, ...(opts.thresholds || {}) };
  const hfov = opts.hfovDeg ?? 60;
  let on = norm(enabled);
  const posF = euro({ minCutoff: 1.5, beta: 0.05 });
  const atF = euro({ minCutoff: 1.5, beta: 0.05 });
  let scale = 0;                       // EMA of cm per image width
  let armed = false, armStart = null, lastGesture = 0;
  let lastSeen = -Infinity, lastRaw = null, pending = null;
  let open = false, openFlip = 0;
  let trail = [], hist = [];
  let cooldownUntil = -Infinity;
  let palmReady = false, palmStart = null, palmAnchor = null;
  let pinching = false, pinchFlip = 0, pinchStart = null, purpose = null;
  let pos = null, at = null, depth = 0, lastT = 0;

  function norm(e) {
    return { swipe: e?.swipe !== false, palm: e?.palm !== false, pinch: e?.pinch !== false, volume: e?.volume !== false };
  }
  const anyOn = () => on.swipe || on.palm || on.pinch || on.volume;
  const pinchPurpose = () => (on.pinch && on.volume ? "any" : on.pinch ? "grab" : on.volume ? "volume" : null);

  function endPinch(events) {
    if (!pinching) return;
    pinching = false; pinchFlip = 0;
    events.push({ type: "pinch-end", at: { ...(at || { x: 0, y: 0 }) }, purpose });
  }
  function disarm(events) {
    endPinch(events);
    if (armed) events.push({ type: "disarmed" });
    armed = false; armStart = null; palmStart = null; hist = [];
  }
  function lost(t, events) {
    const lostFor = t - lastSeen;
    if (lostFor > th.lostGrace) {
      armStart = null; palmStart = null; endPinch(events);
      trail = []; hist = []; open = false; openFlip = 0;
    }
    if (armed && (lostFor > th.lostDisarm || t - lastGesture > th.disarmAfter)) disarm(events);
    return events;
  }

  function step(frame, t) {
    const events = [];
    lastT = t;
    if (armed && !anyOn()) disarm(events);
    if (pinching && !pinchPurpose()) endPinch(events);
    const aspect = frame?.aspect || opts.aspect || 16 / 9;
    const m = frame?.lm ? handMetrics(frame.lm, frame.world, aspect, hfov) : null;
    if (!m) return lost(t, events);

    // back after a while: start the filters afresh
    if (t - lastSeen > th.lostGrace) { posF.reset(); atF.reset(); scale = 0; lastRaw = null; pending = null; }
    scale = scale ? scale + 0.3 * (m.cmPerUnit - scale) : m.cmPerUnit;
    const raw = { x: m.pos.x * scale / m.cmPerUnit, y: m.pos.y * scale / m.cmPerUnit };
    // single-frame glitches: a jump is accepted only if the next frame confirms it
    if (lastRaw && dist(raw, lastRaw) > th.glitchCm) {
      if (!(pending && dist(raw, pending) < th.glitchCm / 3)) { pending = raw; return lost(t, events); }
      posF.reset(); atF.reset(); trail = []; hist = [];
    }
    pending = null; lastRaw = raw; lastSeen = t;
    depth = scale / (2 * Math.tan(hfov * Math.PI / 360));
    pos = posF.filter(raw, t);
    at = frame.at ? atF.filter(frame.at, t) : at;

    trail.push({ x: pos.x, y: pos.y, t });
    while (trail.length && t - trail[0].t > th.stillWindow) trail.shift();
    hist.push({ x: raw.x, y: raw.y, t });
    while (hist.length && t - hist[0].t > th.swipeWindow + 0.1) hist.shift();
    const still = trail.every((p) => dist(p, pos) <= th.stillCm);

    const openNow = isOpenPalm(frame.lm, aspect);
    if (openNow !== open) { if (++openFlip >= th.debounce) { open = openNow; openFlip = 0; } } else openFlip = 0;
    const openStill = open && still;

    if (!armed) {
      if (anyOn() && openStill) {
        armStart ??= t;
        if (t - armStart >= th.armHold) {
          armed = true; armStart = null; lastGesture = t;
          palmReady = false; palmAnchor = { ...pos }; palmStart = null; hist = [];
          events.push({ type: "armed" });
        }
      } else armStart = null;
      return events;
    }

    // ---- armed
    const amount = pinchAmount(frame.world);
    if (pinchPurpose() || pinching) {
      if (!pinching) {
        if (amount < th.pinchOnCm) {
          if (++pinchFlip >= th.debounce) {
            pinching = true; pinchFlip = 0; purpose = pinchPurpose(); lastGesture = t;
            pinchStart = { y: pos.y, depth };
            palmStart = null; hist = [];
            events.push({ type: "pinch-start", at: { ...at }, purpose });
          }
        } else pinchFlip = 0;
      } else {
        if (amount > th.pinchOffCm) { if (++pinchFlip >= th.debounce) endPinch(events); } else pinchFlip = 0;
        if (pinching) {
          lastGesture = t;
          events.push({ type: "pinch-move", at: { ...at }, dy: pos.y - pinchStart.y, dz: depth - pinchStart.depth, purpose });
        } else {
          lastGesture = t; palmReady = false; palmAnchor = { ...pos };
        }
      }
    }
    if (pinching) return events;

    if (!palmReady && (!open || dist(pos, palmAnchor) > th.palmReleaseCm)) palmReady = true;

    if (on.swipe && t >= cooldownUntil) {
      const dir = detectSwipe(hist, th);
      if (dir) {
        events.push({ type: "swipe", dir });
        cooldownUntil = t + th.swipeCooldown; lastGesture = t; hist = [];
        palmStart = null; palmReady = false; palmAnchor = { ...pos };
        return events;
      }
    }
    if (on.palm && palmReady && t >= cooldownUntil && openStill) {
      palmStart ??= t;
      if (t - palmStart >= th.palmHold) {
        events.push({ type: "palm" });
        cooldownUntil = t + th.palmCooldown; lastGesture = t;
        palmStart = null; palmReady = false; palmAnchor = { ...pos };
        return events;
      }
    } else palmStart = null;

    if (palmStart == null && t - lastGesture > th.disarmAfter) disarm(events);
    return events;
  }

  return {
    step,
    /** Ends everything (camera off, view hidden): pinch-end and disarmed if needed. */
    reset() {
      const events = [];
      disarm(events);
      lastSeen = -Infinity; trail = []; hist = []; open = false; openFlip = 0; pos = null;
      return events;
    },
    setEnabled(e) { on = norm(e); },
    enabled: () => ({ ...on }),
    state() {
      return {
        armed,
        armProgress: armed ? 1 : armStart == null ? 0 : Math.min(1, (lastT - armStart) / th.armHold),
        palmProgress: palmStart == null ? 0 : Math.min(1, (lastT - palmStart) / th.palmHold),
        pinch: pinching,
        open,
        present: lastT - lastSeen <= th.lostGrace,   // a hand is (still) there
        pos: pos && { ...pos },   // real cm in front of the camera (mirrored)
        depth,                    // cm to the camera
        at: at && { ...at },      // screen cm
      };
    },
  };
}

// ---------------------------------------------------------------- live tracker

/** The live hand tracker. `camera` from createCamera() (started by whoever owns it), `screen`
 *  = { widthCm, heightCm } (setScreen on calibration), `hfovDeg` = the camera's FOV.
 *  update(t) → { armed, armProgress, palmProgress, hand, pinch }: `hand` = the 21 joints in
 *  screen cm (mirrored; z = cm in front of the screen, i.e. the distance to the camera). */
export function createHandTracker({ camera, enabled = {}, screen = { widthCm: 31, heightCm: 17.4 }, hfovDeg = 60 } = {}) {
  const machine = createGestureMachine(enabled, { hfovDeg });
  const listeners = new Set();
  let task = null, loading = null, running = false, frameNo = 0, handle = null, viaRaf = false;
  let clock = null, hand = null, lastProcessed = 0, unsubCam = null;
  const now = () => performance.now() / 1000;

  const emit = (events) => {
    for (const ev of events) for (const fn of listeners) { try { fn(ev); } catch (e) { console.error("parallax hands:", e); } }
  };

  async function load() {
    const vision = await import("./vision.js");
    const { HandLandmarker } = await vision.loadTasks();
    clock = vision.videoClock();
    return vision.createTask(HandLandmarker, vision.MODELS.hand, {
      runningMode: "VIDEO", numHands: 1,
      minHandDetectionConfidence: 0.6, minHandPresenceConfidence: 0.6, minTrackingConfidence: 0.5,
    });
  }

  function schedule() {
    if (!running) return;
    const v = camera?.video;
    if (v?.requestVideoFrameCallback) { viaRaf = false; handle = v.requestVideoFrameCallback(tick); } else { viaRaf = true; handle = requestAnimationFrame(tick); }
  }
  function cancel() {
    if (handle == null) return;
    if (viaRaf) cancelAnimationFrame(handle); else camera?.video?.cancelVideoFrameCallback?.(handle);
    handle = null;
  }
  function tick() {
    handle = null;
    if (!running) return;
    try { process(); } catch (e) { console.error("parallax hands:", e); }
    schedule();
  }
  function process() {
    const v = camera?.video;
    if (!task || !v || v.readyState < 2 || !v.videoWidth) return;
    frameNo++;
    if (!machine.state().armed && frameNo % 2) return;   // unarmed: every 2nd frame
    const ms = clock();
    const res = task.detectForVideo(v, ms);
    const aspect = v.videoWidth / v.videoHeight, t = ms / 1000;
    lastProcessed = now();
    const i = pickHand(res?.landmarks, aspect);
    if (i < 0) {
      emit(machine.step(null, t));
      if (!machine.state().present) hand = null;
      return;
    }
    const lm = res.landmarks[i], world = res.worldLandmarks?.[i];
    emit(machine.step({ lm, world, at: imageToScreen(pinchPoint(lm), screen), aspect }, t));
    const st = machine.state();
    hand = lm.map((p, j) => {
      const s = imageToScreen(p, screen);
      return { x: s.x, y: s.y, z: st.depth + (world?.[j]?.z || 0) * 100 };
    });
  }

  return {
    async start() {
      if (running) return;
      running = true;
      if (!task) {
        try { task = await (loading ||= load()); } catch (e) { loading = null; running = false; throw e; }
        if (!running) return;
      }
      unsubCam ||= camera?.onChange?.((on) => { if (!on) { emit(machine.reset()); hand = null; } else if (running && handle == null) schedule(); });
      schedule();
    },
    stop() {
      running = false; cancel(); hand = null;
      emit(machine.reset());
    },
    setEnabled(e) { machine.setEnabled(e); },
    setScreen(s) { if (s?.widthCm > 0 && s?.heightCm > 0) screen = { widthCm: s.widthCm, heightCm: s.heightCm }; },
    update() {
      // the video stalled (camera gone, tab throttled): count it as no hand
      if (running && lastProcessed && now() - lastProcessed > 0.5) { emit(machine.step(null, clock ? clock() / 1000 : now())); lastProcessed = now(); if (!machine.state().present) hand = null; }
      const st = machine.state();
      return { armed: st.armed, armProgress: st.armProgress, palmProgress: st.palmProgress, hand, pinch: st.pinch };
    },
    onGesture(fn) { listeners.add(fn); return () => listeners.delete(fn); },
    get delegate() { return task?.parallaxDelegate || null; },
    destroy() {
      this.stop();
      unsubCam?.(); unsubCam = null;
      listeners.clear();
      try { task?.close?.(); } catch {}
      task = null; loading = null;
    },
  };
}
