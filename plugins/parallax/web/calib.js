// Parallax calibration (P10): the screen's physical size, where the camera sits, its field of
// view, the viewer's usual head position and the effect's strength. Kept per browser in
// localStorage ("parallax.calibration"), never in the appearance profile: screens differ.
// Lengths in cm, origin at the screen centre, +x right, +y up, +z towards the viewer.

export const KEY = "parallax.calibration";

/** Width and height in cm of a screen with this diagonal (inches) and aspect ratio (w/h). */
export function screenFromDiagonal(inches, aspect = 16 / 9) {
  const a = Number.isFinite(aspect) && aspect > 0 ? aspect : 16 / 9;
  const d = (Number(inches) || 0) * 2.54;
  const heightCm = d / Math.sqrt(1 + a * a);
  return { widthCm: heightCm * a, heightCm };
}

/** The browser's screen aspect ratio (16:9 when there is no screen, as in Node). */
export function screenAspect(scr = globalThis.screen) {
  const w = Number(scr?.width), h = Number(scr?.height);
  return w > 0 && h > 0 ? w / h : 16 / 9;
}

const base = screenFromDiagonal(14, 16 / 9);
export const DEFAULTS = Object.freeze({
  diagonalIn: 14,
  widthCm: base.widthCm,
  heightCm: base.heightCm,
  camera: "top",                          // "top" | "bottom" (centred on that edge) | "other"
  cameraOffsetCm: Object.freeze({ x: 0, y: 0, z: 0 }), // added to the edge position; "other": from the centre
  hfovDeg: 60,
  ipdCm: 6.3,
  centre: Object.freeze({ x: 0, y: 0, z: 60 }), // the usual head position (set by "use this position")
  trimCm: Object.freeze({ x: 0, y: 0 }),  // correction from recenter(): raw head + trim = centre
  strength: 1.0,                          // 1.0 = physically correct
  drift: true,                            // without a face or mouse: a slow drift
  done: false,                            // the wizard has been finished once
});

const num = (v, d, lo = -Infinity, hi = Infinity) => {
  const n = Number(v);
  return Number.isFinite(n) && n >= lo && n <= hi ? n : d;
};
const vec = (v, d, keys) => Object.fromEntries(keys.map((k) => [k, num(v?.[k], d[k])]));

/** A complete calibration from a partial one: every field checked, defaults filled in. */
export function normalizeCalib(raw = {}, aspect = screenAspect()) {
  const r = raw && typeof raw === "object" ? raw : {};
  const diagonalIn = num(r.diagonalIn, DEFAULTS.diagonalIn, 1, 400);
  let widthCm = num(r.widthCm, NaN, 1, 2000), heightCm = num(r.heightCm, NaN, 1, 2000);
  if (!Number.isFinite(widthCm) || !Number.isFinite(heightCm)) ({ widthCm, heightCm } = screenFromDiagonal(diagonalIn, aspect));
  const camera = ["top", "bottom", "other"].includes(r.camera) ? r.camera : DEFAULTS.camera;
  return {
    diagonalIn, widthCm, heightCm, camera,
    cameraOffsetCm: vec(r.cameraOffsetCm, DEFAULTS.cameraOffsetCm, ["x", "y", "z"]),
    hfovDeg: num(r.hfovDeg, DEFAULTS.hfovDeg, 10, 170),
    ipdCm: num(r.ipdCm, DEFAULTS.ipdCm, 4, 9),
    centre: { ...vec(r.centre, DEFAULTS.centre, ["x", "y"]), z: num(r.centre?.z, defaultDistance(diagonalIn), 10, 1000) },
    trimCm: vec(r.trimCm, DEFAULTS.trimCm, ["x", "y"]),
    strength: num(r.strength, DEFAULTS.strength, 0, 3),
    drift: r.drift !== false,
    done: r.done === true,
  };
}

/** The stored calibration, defaults filled in (defaults when there is none or it is broken). */
export function loadCalib(storage = globalThis.localStorage) {
  let raw = null;
  try { raw = JSON.parse(storage?.getItem(KEY) || "null"); } catch { raw = null; }
  return normalizeCalib(raw);
}

export function saveCalib(calib, storage = globalThis.localStorage) {
  try { storage?.setItem(KEY, JSON.stringify(normalizeCalib(calib))); return true; } catch { return false; }
}

/** The usual viewing distance for a screen size: about 60 cm on a laptop, 2-3 m on a TV. */
export function defaultDistance(diagonalIn) {
  return Math.min(400, Math.max(50, (Number(diagonalIn) || 14) * 60 / 14));  // 14″: 60 cm, 65″: 2.8 m
}

/** The resting eye: the calibrated centre once the wizard ran, else straight in front at the
 *  usual distance for the screen's size. */
export function defaultEye(calib) {
  const c = calib || DEFAULTS;
  if (c.done && c.centre) return { x: c.centre.x, y: c.centre.y, z: c.centre.z };
  return { x: 0, y: 0, z: defaultDistance(c.diagonalIn) };
}

/** Where the camera lens sits, in cm from the screen centre. */
export function cameraPosition(calib) {
  const c = calib || DEFAULTS;
  const o = c.cameraOffsetCm || {};
  const edge = c.camera === "top" ? c.heightCm / 2 : c.camera === "bottom" ? -c.heightCm / 2 : 0;
  return { x: o.x || 0, y: edge + (o.y || 0), z: o.z || 0 };
}
