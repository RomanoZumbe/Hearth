// The parallax plugin's head tracking (plugins/parallax/web/track, calib.js): the pure parts,
// imported from disk, without a server, a camera or a browser. Run: node tests/ui/parallax-track.mjs
import { fileURLToPath } from "node:url";
import { dirname, join } from "node:path";

const WEB = join(dirname(fileURLToPath(import.meta.url)), "../../plugins/parallax/web");
const F = await import(join(WEB, "track/filter.js"));
const C = await import(join(WEB, "calib.js"));
const T = await import(join(WEB, "track/face.js"));
const V = await import(join(WEB, "track/vision.js"));
const K = await import(join(WEB, "track/camera.js"));
const W = await import(join(WEB, "calibrate.js"));

let failed = 0, passed = 0;
function check(name, ok) {
  if (ok) { passed++; console.log(`ok   ${name}`); } else { failed++; console.log(`FAIL ${name}`); }
}
const near = (a, b, eps = 1e-6) => Math.abs(a - b) <= eps;

// ---- One-Euro
{
  const f = new F.OneEuro();
  check("OneEuro: the first sample passes through", f.filter(5, 0) === 5);
  // jitter at rest is smoothed
  let out = [];
  for (let i = 1; i <= 60; i++) out.push(f.filter(5 + (i % 2 ? 0.01 : -0.01), i / 30));
  const spread = Math.max(...out.slice(30)) - Math.min(...out.slice(30));
  check("OneEuro: jitter at rest is damped (well below the input's 0.02)", spread < 0.01);
  // a step is followed: converges
  const g = new F.OneEuro();
  g.filter(0, 0); let y = 0;
  for (let i = 1; i <= 30; i++) y = g.filter(10, i / 30);
  check("OneEuro: follows a step within a second", near(y, 10, 0.1));
  // higher beta = less lag
  const slow = new F.OneEuro({ beta: 0 }), fast = new F.OneEuro({ beta: 4 });
  slow.filter(0, 0); fast.filter(0, 0);
  const a = slow.filter(1, 1 / 30), b = fast.filter(1, 1 / 30);
  check("OneEuro: beta lowers the lag on fast moves", b > a && a > 0 && b < 1);
  g.reset();
  check("OneEuro: reset starts again", g.filter(-3, 2) === -3);
  check("OneEuro: a repeated time stamp gives no NaN", Number.isFinite(g.filter(-2, 2)));
  check("alpha: between 0 and 1, growing with the cutoff", F.alpha(1, 1 / 30) > 0 && F.alpha(1, 1 / 30) < F.alpha(5, 1 / 30) && F.alpha(5, 1 / 30) < 1);

  const f3 = new F.OneEuro3();
  const p0 = f3.filter({ x: 1, y: 2, z: 3 }, 0);
  check("OneEuro3: the first sample passes through (a copy)", p0.x === 1 && p0.y === 2 && p0.z === 3);
  let p;
  for (let i = 1; i <= 30; i++) p = f3.filter({ x: 2, y: 2, z: 3 }, i / 30);
  check("OneEuro3: follows on each axis, the others stay", near(p.x, 2, 0.05) && near(p.y, 2) && near(p.z, 3));
  // one cutoff from the whole vector's speed: moving on x also speeds up y's response
  const solo = new F.OneEuro3(), both = new F.OneEuro3();
  solo.filter({ x: 0, y: 0, z: 0 }, 0); both.filter({ x: 0, y: 0, z: 0 }, 0);
  const s1 = solo.filter({ x: 0, y: 0.01, z: 0 }, 1 / 30), b1 = both.filter({ x: 0.1, y: 0.01, z: 0 }, 1 / 30);
  check("OneEuro3: the cutoff comes from the vector's speed (as filter.rs)", b1.y > s1.y);
}

// ---- calibration
{
  const s = C.screenFromDiagonal(14, 16 / 9);
  check("screenFromDiagonal: 14″ 16:9 = 31.0 × 17.4 cm", near(s.widthCm, 30.99, 0.01) && near(s.heightCm, 17.43, 0.01));
  check("screenFromDiagonal: the diagonal comes out again", near(Math.hypot(s.widthCm, s.heightCm), 14 * 2.54));
  const t = C.screenFromDiagonal(65, 16 / 9);
  check("screenFromDiagonal: 65″ TV = 143.9 × 80.9 cm", near(t.widthCm, 143.9, 0.1) && near(t.heightCm, 80.9, 0.1));
  const sq = C.screenFromDiagonal(10, 1);
  check("screenFromDiagonal: square, and a bad aspect falls back to 16:9", near(sq.widthCm, sq.heightCm) && near(C.screenFromDiagonal(14, 0).widthCm, s.widthCm));
  check("screenAspect: from screen.width/height, 16:9 without one", near(C.screenAspect({ width: 1440, height: 900 }), 1.6) && near(C.screenAspect(undefined), 16 / 9));

  check("DEFAULTS: as in CONTRACTS.md", C.DEFAULTS.diagonalIn === 14 && C.DEFAULTS.camera === "top" && C.DEFAULTS.hfovDeg === 60 && C.DEFAULTS.ipdCm === 6.3 && C.DEFAULTS.centre.z === 60 && C.DEFAULTS.strength === 1 && C.DEFAULTS.done === false && near(C.DEFAULTS.widthCm, s.widthCm));

  const store = () => { const m = new Map(); return { getItem: (k) => (m.has(k) ? m.get(k) : null), setItem: (k, v) => m.set(k, String(v)), map: m }; };
  const st = store();
  const d = C.loadCalib(st);
  check("loadCalib: defaults without a stored one", d.diagonalIn === 14 && d.camera === "top" && d.done === false && d.centre.z === 60 && d.trimCm.x === 0);
  d.diagonalIn = 27; Object.assign(d, C.screenFromDiagonal(27, 16 / 9)); d.camera = "bottom"; d.strength = 0.8; d.done = true; d.centre = { x: 1, y: -2, z: 70 };
  C.saveCalib(d, st);
  check("saveCalib: under parallax.calibration", st.map.has("parallax.calibration"));
  const e = C.loadCalib(st);
  check("loadCalib: what was saved comes back", e.diagonalIn === 27 && e.camera === "bottom" && e.strength === 0.8 && e.done === true && e.centre.y === -2 && near(e.widthCm, d.widthCm));
  st.setItem("parallax.calibration", JSON.stringify({ diagonalIn: 55, camera: "sideways", hfovDeg: "x", cameraOffsetCm: { y: 3 } }));
  const p = C.loadCalib(st);
  check("loadCalib: fills in and repairs a partial one", p.diagonalIn === 55 && p.camera === "top" && p.hfovDeg === 60 && p.cameraOffsetCm.y === 3 && p.cameraOffsetCm.x === 0 && near(p.widthCm, C.screenFromDiagonal(55, 16 / 9).widthCm));
  check("loadCalib: the centre's distance follows the screen size when unset", p.centre.z > 200);
  st.setItem("parallax.calibration", "{not json");
  check("loadCalib: broken JSON gives the defaults", C.loadCalib(st).diagonalIn === 14);
  check("loadCalib: a storage that throws gives the defaults", C.loadCalib({ getItem() { throw new Error("denied"); } }).diagonalIn === 14);
  check("saveCalib: a storage that throws is no error", C.saveCalib(d, { setItem() { throw new Error("full"); } }) === false);

  check("defaultEye: about 60 cm on a laptop, 2-3 m on a TV", near(C.defaultEye(C.normalizeCalib({})).z, 60, 1e-6) && C.defaultEye(C.normalizeCalib({ diagonalIn: 65 })).z > 250 && C.defaultEye(C.normalizeCalib({ diagonalIn: 65 })).z < 300);
  check("defaultEye: the calibrated centre once done", (() => { const r = C.defaultEye(C.normalizeCalib({ done: true, centre: { x: 2, y: 3, z: 70 } })); return r.x === 2 && r.y === 3 && r.z === 70; })());
  const cal = C.normalizeCalib({});
  check("cameraPosition: top / bottom edge plus the offset, other = the offset", near(C.cameraPosition(cal).y, cal.heightCm / 2) && near(C.cameraPosition({ ...cal, camera: "bottom", cameraOffsetCm: { x: 1, y: -1, z: 0 } }).y, -cal.heightCm / 2 - 1) && C.cameraPosition({ ...cal, camera: "other", cameraOffsetCm: { x: 5, y: 4, z: 0 } }).y === 4);
}

// ---- eye from landmarks
// Synthetic landmarks: only the iris centres matter. A 1280×720 frame, hfov 60° -> f = 640/tan 30° = 1108.5 px.
const W_ = 1280, H_ = 720;
const face = (mx, my, ipdPx, extra = {}) => {
  const lm = Array.from({ length: 478 }, () => ({ x: mx / W_, y: my / H_, z: 0 }));
  lm[468] = { x: (mx - ipdPx / 2) / W_, y: my / H_, z: 0 };
  lm[473] = { x: (mx + ipdPx / 2) / W_, y: my / H_, z: 0 };
  Object.assign(lm, extra);
  return lm;
};
{
  const cal = C.normalizeCalib({ camera: "other" });     // camera at the screen centre
  const f = 640 / Math.tan(Math.PI / 6);
  const ipdPx = f * 6.3 / 60;                            // a head 60 cm away
  const e = T.eyeFromLandmarks(face(640, 360, ipdPx), W_, H_, cal);
  check("eyeFromLandmarks: distance = f·ipd/ipd_px (60 cm)", near(e.z, 60, 1e-6) && near(e.x, 0) && near(e.y, 0));
  const r = T.eyeFromLandmarks(face(640 + 100, 360, ipdPx), W_, H_, cal);
  check("eyeFromLandmarks: right in the image = the viewer's left (mirrored x)", near(r.x, -100 * 60 / f, 1e-6) && r.x < 0);
  const u = T.eyeFromLandmarks(face(640, 360 - 80, ipdPx), W_, H_, cal);
  check("eyeFromLandmarks: up in the image = up (+y)", near(u.y, 80 * 60 / f, 1e-6));
  const top = T.eyeFromLandmarks(face(640, 360, ipdPx), W_, H_, C.normalizeCalib({ camera: "top", cameraOffsetCm: { x: 0, y: 0.5, z: 0 } }));
  check("eyeFromLandmarks: a camera on the top edge lifts the eye by half the height + offset", near(top.y, cal.heightCm / 2 + 0.5, 1e-6));
  const bot = T.eyeFromLandmarks(face(640, 360, ipdPx), W_, H_, C.normalizeCalib({ camera: "bottom" }));
  check("eyeFromLandmarks: bottom edge", near(bot.y, -cal.heightCm / 2, 1e-6));
  const far = T.eyeFromLandmarks(face(640, 360, ipdPx / 2), W_, H_, cal);
  check("eyeFromLandmarks: half the eye distance in pixels = twice as far", near(far.z, 120, 1e-6));
  const wide = T.eyeFromLandmarks(face(640, 360, ipdPx), W_, H_, C.normalizeCalib({ camera: "other", hfovDeg: 90 }));
  check("eyeFromLandmarks: the FOV sets the focal length", near(wide.z, 640 * 6.3 / ipdPx, 1e-6));
  check("eyeFromLandmarks: no landmarks, or eyes on one spot = null", T.eyeFromLandmarks(null, W_, H_, cal) === null && T.eyeFromLandmarks(face(640, 360, 0), W_, H_, cal) === null);
  const noIris = face(640, 360, ipdPx).slice(0, 468);
  noIris[33] = { x: (640 - ipdPx / 2 - 10) / W_, y: 0.5 }; noIris[133] = { x: (640 - ipdPx / 2 + 10) / W_, y: 0.5 };
  noIris[362] = { x: (640 + ipdPx / 2 - 10) / W_, y: 0.5 }; noIris[263] = { x: (640 + ipdPx / 2 + 10) / W_, y: 0.5 };
  check("eyeFromLandmarks: without irises the eye corners stand in", near(T.eyeFromLandmarks(noIris, W_, H_, cal).z, 60, 1e-6));

  const c2 = C.normalizeCalib({ centre: { x: 0, y: 0, z: 60 }, strength: 0.5, trimCm: { x: 2, y: 0 } });
  const a = T.applyCalib({ x: 8, y: 4, z: 80 }, c2);
  check("applyCalib: trim on x/y, strength scales the offset from the centre", near(a.x, 5) && near(a.y, 2) && near(a.z, 70));
  check("applyCalib: strength 1 is the measured eye", (() => { const b = T.applyCalib({ x: 8, y: 4, z: 80 }, C.normalizeCalib({})); return near(b.x, 8) && near(b.y, 4) && near(b.z, 80); })());
}

// ---- P11: the first face keeps control
{
  const A = { x: 0.3, y: 0.5, size: 0.2 }, B = { x: 0.75, y: 0.5, size: 0.3 };
  let r = T.pickFace([A, B], null, 0);
  check("pickFace: at first the largest face", r.index === 1);
  r = T.pickFace([B], null, 0); let st = r.state;
  r = T.pickFace([A, { ...B, x: 0.72 }], st, 0.1);
  check("pickFace: the first face keeps control when another one comes", r.index === 1 && r.state.id === st.id);
  st = r.state;
  r = T.pickFace([{ ...B, x: 0.7 }, A], st, 0.2);
  check("pickFace: followed by position, not by list order", r.index === 0);
  st = r.state;
  r = T.pickFace([A], st, 0.3);
  check("pickFace: while it is missing nobody else takes over", r.index === -1 && r.state.id === st.id);
  r = T.pickFace([A], st, 1.6);
  check("pickFace: still nobody before ~1.5 s", r.index === -1);
  r = T.pickFace([{ ...B, x: 0.68 }, A], st, 1.0);
  check("pickFace: it comes back within the time and keeps control", r.index === 0 && r.state.id === st.id && r.state.lastSeen === 1.0);
  r = T.pickFace([A], st, 1.8);
  check("pickFace: after ~1.5 s the next face takes over (a new id, since = now)", r.index === 0 && r.state.id === st.id + 1 && r.state.since === 1.8);
  check("pickFace: no faces keeps the state", T.pickFace([], st, 3).index === -1 && T.pickFace([], st, 3).state === st);
  check("pickFace: takes landmark arrays", T.pickFace([face(300, 360, 50), face(900, 360, 120)], null, 0).index === 1);
}

// ---- the head state: filter, fallbacks, blending, recenter
{
  const cal = C.normalizeCalib({ camera: "other", drift: true });
  const f = 640 / Math.tan(Math.PI / 6);
  const at60 = face(640, 360, f * 6.3 / 60);
  const hs = T.createHeadState({ calib: cal });
  let p = hs.pose(0);
  check("head: without a face it drifts", p.source === "drift" && !p.tracked && p.faces === 0);
  const d1 = hs.pose(5).eye, d2 = hs.pose(10).eye;
  check("head: the drift moves a few cm around the rest", Math.hypot(d1.x - d2.x, d1.y - d2.y) > 0.5 && Math.abs(d1.x) < 6 && near(d1.z, C.defaultEye(cal).z));
  hs.pointer(1, 0);
  p = hs.pose(10.1);
  check("head: the mouse takes over, easing (not a jump)", p.source === "mouse" && p.eye.x < 0.6 * cal.widthCm - 1);
  p = hs.pose(10.8);
  check("head: … and gets there after ~0.6 s", near(p.eye.x, 0.6 * cal.widthCm, 1e-6));
  hs.pointer(null);
  for (let i = 0; i <= 30; i++) hs.observe([at60], W_, H_, 11 + i / 30);
  hs.pose(11.5); p = hs.pose(12.1);
  check("head: a face = source camera, tracked, at the measured eye", p.source === "camera" && p.tracked && p.faces === 1 && near(p.eye.z, 60, 0.01) && near(p.eye.x, 0, 0.01));
  const hs2 = T.createHeadState({ calib: C.normalizeCalib({ camera: "other", drift: false }) });
  hs2.pose(0);
  hs2.observe([face(640, 360, f * 6.3 / 90)], W_, H_, 0.1);
  hs2.pose(0.1); const mid = hs2.pose(0.35).eye.z, rest = C.defaultEye(cal).z, end = hs2.pose(0.6).eye.z;
  check("head: a face blends in over ~0.5 s", rest === 60 && mid > 65 && mid < 85 && near(end, 90, 1e-6));
  p = hs.pose(12.5);
  check("head: a lost face holds briefly", p.source === "camera");
  p = hs.pose(13);
  check("head: then the fallback (drift)", p.source === "drift" && !p.tracked);
  const hs3 = T.createHeadState({ calib: C.normalizeCalib({ camera: "other", drift: false }) });
  check("head: drift off and no mouse = the resting eye", (() => { const q = hs3.pose(0); return q.source === "rest" && near(q.eye.z, rest); })());
  check("head: recenter without a face = null", hs3.recenter(0) === null);
  const left = face(640 + 120, 360, f * 6.3 / 70);
  for (let i = 0; i <= 30; i++) hs3.observe([left], W_, H_, i / 30);
  hs3.pose(0.5); const before = hs3.pose(1.1).eye;
  check("head: an off-centre head is off-centre", before.x < -3 && near(before.z, 70, 0.05));
  const nc = hs3.recenter(1.05);
  for (let i = 31; i <= 60; i++) hs3.observe([left], W_, H_, i / 30);
  hs3.pose(1.5); const after = hs3.pose(2.1).eye;
  check("recenter: the current position maps to the centre on x/y, z stays measured", near(after.x, 0, 0.05) && near(after.y, 0, 0.05) && near(after.z, 70, 0.05));
  check("recenter: returns the calibration to save (trim + centre distance)", nc && near(nc.trimCm.x, -before.x, 0.05) && near(nc.centre.z, 70, 0.05));
  hs3.setCalib({ ...nc, strength: 0 });
  hs3.observe([left], W_, H_, 2.2); hs3.pose(2.2); check("strength 0 = no parallax", near(hs3.pose(2.25).eye.x, nc.centre.x, 1e-6));
}

// ---- the rest loads, and helpers that need no browser
{
  check("vision: models and the explicit SIMD fileset", V.MODELS.face.href.endsWith("vendor/models/face_landmarker.task") && V.MODELS.hand.href.endsWith("vendor/models/hand_landmarker.task"));
  const fs = await V.loadVision();
  check("vision: loadVision is a singleton with both paths", fs === (await V.loadVision()) && fs.wasmLoaderPath.endsWith("wasm/vision_wasm_internal.js") && fs.wasmBinaryPath.endsWith("wasm/vision_wasm_internal.wasm"));
  let n = 5; const clk = V.videoClock(() => n);
  check("vision: videoClock never repeats a time stamp", clk() === 5 && clk() === 6 && (n = 100, clk() === 100));
  let calls = 0;
  const Fake = { async createFromOptions(_fs, o) { calls++; if (o.baseOptions.delegate === "GPU") throw new Error("no GPU"); return { o }; } };
  const task = await V.createTask(Fake, V.MODELS.face, { runningMode: "VIDEO" });
  check("vision: createTask falls back from GPU to CPU", calls === 2 && task.parallaxDelegate === "CPU" && task.o.runningMode === "VIDEO" && task.o.baseOptions.modelAssetPath.endsWith(".task"));
  check("camera: insecure context explained", K.cameraAvailable({ isSecureContext: false }).reason === "insecure");
  check("camera: no getUserMedia = unsupported", K.cameraAvailable({ isSecureContext: true, navigator: {} }).reason === "unsupported");
  check("camera: available", K.cameraAvailable({ isSecureContext: true, navigator: { mediaDevices: { getUserMedia() {} } } }).ok);
  check("calibrate: the presets", W.PRESETS.join() === "13,14,16,24,27,55,65" && typeof W.openCalibration === "function");
}

console.log(`\n${passed} passed, ${failed} failed`);
console.log(JSON.stringify({ failures: failed }));
process.exit(failed ? 1 : 0);
