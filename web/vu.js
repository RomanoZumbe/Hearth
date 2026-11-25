// Hearth VU meter: a level meter for Now Playing, in four styles (vintage needles, modern LED
// bars, broadcast PPM, neon), left and right separately or combined.
//
// Split like wave.js: *ballistics* (how a meter moves; plain numbers, tested with node) and
// *drawing* (a 2D context). Input is what the server's live analysis sends per frame, about 30
// times a second: per channel the RMS and the peak in dBFS over the last ~33 ms. The meters
// move at display rate between frames.

export const STYLES = [["vintage", "Vintage needles"], ["led", "Modern LED"], ["ppm", "Broadcast PPM"], ["neon", "Neon"]];
export const DEFAULTS = { style: "vintage", channels: "stereo", ref_db: -18, peak_hold: true, light: "bright" };
/** How the meters are lit: bright, a warm incandescent amber, or very warm and dim (an old
 *  receiver at night). */
export const LIGHTS = [["bright", "Bright"], ["warm", "Warm"], ["dim", "Warm and dim"]];
const LIGHT = {
  // the face's backlight (centre → edge), the ink, the edge shade, glass, faceplate, LEDs
  bright: { face: ["#fff6d6", "#f8e2a2", "#e4bd6c", "#a97a35"], ink: "#2b2116", red: "#b3271c", edge: 0.35, glass: 1, plate: 1, led: 1, shadow: "rgba(60,30,0,.22)" },
  warm: { face: ["#ffe7ae", "#f3c46e", "#cf8f3c", "#7d4c1a"], ink: "#2a1a0c", red: "#a8221a", edge: 0.45, glass: 0.75, plate: 0.85, led: 0.8, shadow: "rgba(50,20,0,.28)" },
  dim: { face: ["#c98a45", "#94521c", "#4f290b", "#170a02"], ink: "#1c1008", red: "#7a1810", edge: 0.7, glass: 0.3, plate: 0.5, led: 0.5, shadow: "rgba(20,8,0,.4)" },
};
const lighting = (m) => LIGHT[m.opts.light] || LIGHT.bright;
export const FLOOR_DB = -96;

/** Settings with every key valid. */
export function settings(v = {}) {
  const o = { ...DEFAULTS, ...(v && typeof v === "object" ? v : {}) };
  if (!STYLES.some(([k]) => k === o.style)) o.style = DEFAULTS.style;
  if (o.channels !== "stereo" && o.channels !== "combined") o.channels = DEFAULTS.channels;
  o.ref_db = Number.isFinite(+o.ref_db) ? Math.min(-9, Math.max(-24, Math.round(+o.ref_db))) : DEFAULTS.ref_db;
  o.peak_hold = o.peak_hold !== false;
  if (!LIGHTS.some(([k]) => k === o.light)) o.light = DEFAULTS.light;
  return o;
}

const lin = (db) => Math.pow(10, db / 20);
const dbOf = (x) => (x > 1e-6 ? 20 * Math.log10(x) : FLOOR_DB);

/** Combine channels into one: the power average of the RMS levels, the highest peak. */
export function combine(rms, peak) {
  if (!rms?.length) return { rms: [FLOOR_DB], peak: [FLOOR_DB] };
  const p = rms.reduce((s, d) => s + lin(d) ** 2, 0) / rms.length;
  return { rms: [dbOf(Math.sqrt(p))], peak: [Math.max(...peak)] };
}

// ---------- ballistics ----------
// A VU needle: a damped second-order system on the voltage (IEC 60268-17): a step reaches 99 %
// of its reading in about 300 ms, overshooting by about 1 %.
export const VU_OMEGA = 13.5, VU_ZETA = 0.82;
// PPM (peak programme meter): rises at once to a peak, falls by 20 dB in 1.7 s.
export const PPM_FALL_DB_S = 20 / 1.7;
// LED bars: fast up, 26 dB/s down; the peak marker holds 1.5 s, then falls 20 dB/s.
export const LED_FALL_DB_S = 26, HOLD_S = 1.5, HOLD_FALL_DB_S = 20;
// The needle meter's peak lamp: on past +3 VU (relative to the reference level), for at least 0.4 s.
export const PEAK_LAMP_VU = 3, PEAK_LAMP_S = 0.4;
// Neon: smooth (50 ms up, 300 ms down).
export const NEON_UP_S = 0.05, NEON_DOWN_S = 0.3;

/** One channel's meter state. */
export function channel() { return { pos: 0, vel: 0, db: FLOOR_DB, hold: FLOOR_DB, holdT: 0 }; }

/** A VU needle step: `target` is the voltage relative to 0 VU (1 = 0 VU). Integrated in small
 *  steps so a slow display (a Pi 3 at 30 fps) moves the same way. */
export function stepVu(ch, target, dt) {
  let left = Math.min(dt, 0.25);
  while (left > 0) {
    const h = Math.min(left, 1 / 240);
    const acc = VU_OMEGA * VU_OMEGA * (target - ch.pos) - 2 * VU_ZETA * VU_OMEGA * ch.vel;
    ch.vel += acc * h;
    ch.pos += ch.vel * h;
    left -= h;
  }
  if (ch.pos < 0) { ch.pos = 0; ch.vel = Math.max(0, ch.vel); } // the needle rests on its stop
  return ch.pos;
}

/** A PPM step on dB: up at once, down at its fall rate. */
export function stepPpm(ch, peakDb, dt) {
  ch.db = peakDb >= ch.db ? peakDb : Math.max(peakDb, ch.db - PPM_FALL_DB_S * dt);
  return ch.db;
}

/** An LED bar step (dB), with its peak marker. */
export function stepLed(ch, peakDb, dt) {
  ch.db = peakDb >= ch.db ? peakDb : Math.max(peakDb, ch.db - LED_FALL_DB_S * dt);
  stepHold(ch, peakDb, dt);
  return ch.db;
}

/** The peak marker: jumps to a new peak, holds, then falls. */
export function stepHold(ch, peakDb, dt) {
  if (peakDb >= ch.hold) { ch.hold = peakDb; ch.holdT = 0; }
  else if ((ch.holdT += dt) > HOLD_S) ch.hold = Math.max(peakDb, ch.hold - HOLD_FALL_DB_S * dt);
  return ch.hold;
}

/** A neon step (dB): exponential smoothing, quicker up than down. */
export function stepNeon(ch, rmsDb, dt) {
  const tau = rmsDb > ch.db ? NEON_UP_S : NEON_DOWN_S;
  ch.db += (rmsDb - ch.db) * (1 - Math.exp(-dt / tau));
  return ch.db;
}

/** A meter: the channel states and the settings. */
export function meter(opts) { return { opts: settings(opts), ch: [channel(), channel()] }; }

/** Advance a meter by `dt` seconds towards the latest levels (`null`: silence). */
export function step(m, levels, dt) {
  const o = m.opts;
  let { rms, peak } = levels && levels.rms?.length ? levels : { rms: [FLOOR_DB], peak: [FLOOR_DB] };
  if (o.channels === "combined") ({ rms, peak } = combine(rms, peak));
  else if (rms.length === 1) { rms = [rms[0], rms[0]]; peak = [peak[0], peak[0]]; } // mono on a stereo meter
  const n = o.channels === "combined" ? 1 : 2;
  while (m.ch.length < n) m.ch.push(channel());
  m.ch.length = n;
  for (let i = 0; i < n; i++) {
    const c = m.ch[i];
    if (o.style === "vintage") {
      stepVu(c, lin(rms[i] - o.ref_db), dt);
      // the peak lamp: the level is past the scale's end (+3 VU at the chosen reference); it
      // stays on a moment, like a real one
      c.lamp = rms[i] - o.ref_db > PEAK_LAMP_VU ? PEAK_LAMP_S : Math.max(0, (c.lamp || 0) - dt);
    }
    else if (o.style === "ppm") { stepPpm(c, peak[i], dt); stepHold(c, peak[i], dt); }
    else if (o.style === "led") stepLed(c, peak[i], dt);
    else { stepNeon(c, rms[i] - o.ref_db, dt); stepHold(c, rms[i] - o.ref_db, dt); }
  }
  return m;
}

// ---------- scales ----------
/** VU dial: where a voltage (1 = 0 VU) sits on the arc, 0..1; +3 VU is the end. */
export const vuFraction = (v) => Math.min(1.08, Math.max(0, v / lin(3)));
export const VU_MARKS = [-20, -10, -7, -5, -3, -2, -1, 0, 1, 2, 3];
/** dBFS bars (LED, PPM): -60..0 dBFS, with more room at the top. */
export function barFraction(db, min = -60) {
  if (db <= min) return 0;
  if (db >= 0) return 1;
  return Math.pow((db - min) / -min, 1.6);
}
/** Neon arcs: -30..+6 dB around 0 VU. */
export const neonFraction = (db) => Math.min(1, Math.max(0, (db + 30) / 36));

// ---------- drawing ----------
/** Draw the meter. `colors`: {accent, accent2, text, text2, bg} (CSS colours). `env`:
 *  {makeCanvas(w, h), dpr}: with it, the parts that never move (faceplate, housings, faces,
 *  scales, glass) are drawn once into offscreen canvases and reused, so a Pi 3 only redraws the
 *  needles and lamps each frame. Without it (tests), everything is drawn directly. */
export function draw(ctx, w, h, m, colors, env = {}) {
  ctx.clearRect(0, 0, w, h);
  const o = m.opts;
  if (o.style === "vintage") drawVintage(ctx, w, h, m, env);
  else if (o.style === "led") drawLed(ctx, w, h, m, env);
  else if (o.style === "ppm") drawBars(ctx, w, h, m, colors, false);
  else drawNeon(ctx, w, h, m, colors);
}

/** A layer drawn once per size and reused (or drawn straight onto `ctx` without `env`).
 *  `svg` (optional) makes the layer's photorealistic materials: rendered by the browser
 *  (`env.loadImage`), after which the layer is painted again over that picture; until then
 *  (and in tests) it is drawn in plain canvas strokes. `paint(ctx, picture or null)`. */
function layer(ctx, m, env, name, w, h, paint, svg) {
  if (!env.makeCanvas) { paint(ctx, null); return; }
  const dpr = env.dpr || 1, key = `${m.opts.style}|${m.opts.light}|${env.bleed ? "bleed" : "panel"}|${m.ch.length}|${Math.round(w)}x${Math.round(h)}@${dpr}`;
  m.cache ||= {};
  let c = m.cache[name];
  if (!c || c.key !== key) {
    const cv = env.makeCanvas(Math.max(1, Math.round(w * dpr)), Math.max(1, Math.round(h * dpr)));
    const x = cv.getContext("2d");
    x.scale(dpr, dpr);
    paint(x, null);
    const mine = c = m.cache[name] = { key, cv, real: false };
    if (svg && env.loadImage) {
      env.loadImage(svg(), cv.width, cv.height).then((pic) => {
        if (m.cache[name] !== mine) return; // replaced meanwhile (new size, lighting…)
        x.setTransform(1, 0, 0, 1, 0, 0); x.clearRect(0, 0, cv.width, cv.height); x.setTransform(dpr, 0, 0, dpr, 0, 0);
        paint(x, pic);
        mine.real = true;
      }).catch(() => { /* keep the plain one */ });
    }
  }
  ctx.drawImage(c.cv, 0, 0, w, h);
}

/** A repeatable pseudo-random sequence (grain and brushing look the same on every redraw). */
function rand(seed) { let x = seed >>> 0 || 1; return () => ((x = (x * 1664525 + 1013904223) >>> 0) / 4294967296); }

/** A brushed, dark metal faceplate filling the canvas, like the front of a hi-fi device. */
/** `bleed`: edge to edge (an appliance's screen), without the rounded edge of a panel. */
function faceplate(ctx, w, h, plate = 1, bleed = false) {
  const r = bleed ? 0 : Math.min(18, h * 0.05);
  ctx.save();
  roundRect(ctx, 0.5, 0.5, w - 1, h - 1, r); ctx.clip();
  const g = ctx.createLinearGradient(0, 0, 0, h);
  g.addColorStop(0, "#2a2724"); g.addColorStop(0.5, "#1b1917"); g.addColorStop(1, "#100f0e");
  ctx.fillStyle = g; ctx.fillRect(0, 0, w, h);
  const rnd = rand(7);
  for (let y = 0; y < h; y += 1.5) { // brushing
    ctx.fillStyle = `rgba(255,255,255,${(0.012 + rnd() * 0.03).toFixed(3)})`;
    ctx.fillRect(0, y, w, 0.7);
  }
  const v = ctx.createRadialGradient(w / 2, h * 0.45, Math.min(w, h) * 0.2, w / 2, h / 2, Math.max(w, h) * 0.7);
  v.addColorStop(0, "rgba(0,0,0,0)"); v.addColorStop(1, "rgba(0,0,0,.45)");
  ctx.fillStyle = v; ctx.fillRect(0, 0, w, h);
  if (plate < 1) { ctx.fillStyle = `rgba(0,0,0,${(1 - plate).toFixed(2)})`; ctx.fillRect(0, 0, w, h); }
  ctx.restore();
  if (!bleed) {
    roundRect(ctx, 0.5, 0.5, w - 1, h - 1, r);
    ctx.strokeStyle = "rgba(255,255,255,.08)"; ctx.lineWidth = 1; ctx.stroke();
  }
}

/** A screw head, its slot at an angle. */
function screw(ctx, x, y, r, angle) {
  const g = ctx.createRadialGradient(x - r * 0.3, y - r * 0.3, r * 0.1, x, y, r);
  g.addColorStop(0, "#e9e5dc"); g.addColorStop(0.6, "#9d978c"); g.addColorStop(1, "#4b4741");
  ctx.fillStyle = g; ctx.beginPath(); ctx.arc(x, y, r, 0, Math.PI * 2); ctx.fill();
  ctx.strokeStyle = "rgba(0,0,0,.55)"; ctx.lineWidth = Math.max(0.8, r * 0.28);
  ctx.beginPath(); ctx.moveTo(x - Math.cos(angle) * r * 0.75, y - Math.sin(angle) * r * 0.75);
  ctx.lineTo(x + Math.cos(angle) * r * 0.75, y + Math.sin(angle) * r * 0.75); ctx.stroke();
}

const LABELS = ["L", "R"];

/** Where each needle meter sits: housing and face rectangles, the pivot and the scale. */
function vintageGeometry(w, h, n) {
  const margin = Math.min(w, h) * 0.06;
  const hh = Math.min(h - margin * 2, (w - margin * 2) / (n * 1.5 + (n - 1) * 0.08));
  const hw = hh * 1.5, gap = hh * 0.12;
  const x0 = (w - (hw * n + gap * (n - 1))) / 2, y0 = (h - hh) / 2;
  return Array.from({ length: n }, (_, i) => {
    const hx = x0 + i * (hw + gap), b = hh * 0.075;
    const fx = hx + b, fy = y0 + b, fw = hw - b * 2, fh = hh - b * 2;
    const cx = fx + fw / 2, cy = fy + fh * 1.1, R = fh * 0.8;
    const a0 = -Math.PI / 2 - 0.74, a1 = -Math.PI / 2 + 0.74;
    return { hx, hy: y0, hw, hh, b, fx, fy, fw, fh, cx, cy, R, ang: (f) => a0 + (a1 - a0) * f };
  });
}

function drawVintage(ctx, w, h, m, env) {
  const n = m.ch.length, geo = vintageGeometry(w, h, n);
  // below the needles: faceplate, housings, the lit faces and their scales
  const L = lighting(m);
  const labels = (i) => (n > 1 ? ["LEFT", "RIGHT"][i] : "");
  layer(ctx, m, env, "below", w, h, (x, pic) => {
    if (!pic) { faceplate(x, w, h, L.plate, env.bleed); geo.forEach((g, i) => meterBody(x, g, labels(i), L)); return; }
    x.drawImage(pic, 0, 0, w, h);
    geo.forEach((g, i) => {
      x.save(); roundRect(x, g.fx, g.fy, g.fw, g.fh, g.fh * 0.035); x.clip();
      meterPrint(x, g, labels(i), L); faceShade(x, g, L);
      x.restore();
    });
  }, () => vintageBelowSvg(w, h, geo, L, env.bleed));
  // what moves: the peak lamps and the needles with their shadows
  geo.forEach((g, i) => { lamp(ctx, g, (m.ch[i].lamp || 0) > 0); needle(ctx, g, m.ch[i].pos, L); });
  // above the needles: the shroud over the pivot, the glass
  layer(ctx, m, env, "above", w, h, (x, pic) => { if (pic) x.drawImage(pic, 0, 0, w, h); else geo.forEach((g) => meterGlass(x, g, L)); },
    () => vintageAboveSvg(w, h, geo, L));
}

function meterBody(ctx, g, label, L = LIGHT.bright) {
  const { hx, hy, hw, hh, b, fx, fy, fw, fh, cx, cy, R, ang } = g;
  // the housing: dark, bevelled, with a soft shadow on the faceplate
  ctx.save();
  ctx.shadowColor = "rgba(0,0,0,.6)"; ctx.shadowBlur = hh * 0.08; ctx.shadowOffsetY = hh * 0.03;
  roundRect(ctx, hx, hy, hw, hh, hh * 0.06);
  const hg = ctx.createLinearGradient(0, hy, 0, hy + hh);
  hg.addColorStop(0, "#45403a"); hg.addColorStop(0.08, "#2b2824"); hg.addColorStop(1, "#0f0e0d");
  ctx.fillStyle = hg; ctx.fill();
  ctx.restore();
  roundRect(ctx, hx + 1, hy + 1, hw - 2, hh - 2, hh * 0.06);
  ctx.strokeStyle = "rgba(255,255,255,.1)"; ctx.lineWidth = 1; ctx.stroke();
  for (const [sx, sy, a] of [[hx + b * 0.5, hy + b * 0.5, 0.6], [hx + hw - b * 0.5, hy + b * 0.5, 2.1], [hx + b * 0.5, hy + hh - b * 0.5, 1.2], [hx + hw - b * 0.5, hy + hh - b * 0.5, 2.8]]) screw(ctx, sx, sy, b * 0.26, a);
  // the face, lit from behind by a warm lamp at the bottom
  const fr = fh * 0.035;
  ctx.save();
  roundRect(ctx, fx, fy, fw, fh, fr); ctx.clip();
  const lit = ctx.createRadialGradient(cx, fy + fh * 1.02, fh * 0.05, cx, fy + fh * 0.75, fw * 0.78);
  lit.addColorStop(0, L.face[0]); lit.addColorStop(0.42, L.face[1]); lit.addColorStop(0.78, L.face[2]); lit.addColorStop(1, L.face[3]);
  ctx.fillStyle = lit; ctx.fillRect(fx, fy, fw, fh);
  const rnd = rand(Math.round(fw * 13 + fh)); // the paper's grain
  for (let k = 0, nGrain = Math.min(9000, Math.round(fw * fh / 40)); k < nGrain; k++) {
    ctx.fillStyle = rnd() < 0.5 ? "rgba(90,60,20,.07)" : "rgba(255,255,255,.08)";
    ctx.fillRect(fx + rnd() * fw, fy + rnd() * fh, 1, 1);
  }
  meterPrint(ctx, g, label, L);
  // the face's edges in the housing's shade
  const edge = ctx.createRadialGradient(cx, fy + fh * 0.6, Math.min(fw, fh) * 0.55, cx, fy + fh * 0.6, fw * 0.72);
  edge.addColorStop(0, "rgba(40,20,0,0)"); edge.addColorStop(1, `rgba(30,14,0,${L.edge})`);
  ctx.fillStyle = edge; ctx.fillRect(fx, fy, fw, fh);
  ctx.restore();
  // the recess the face sits in
  roundRect(ctx, fx - 1, fy - 1, fw + 2, fh + 2, fr);
  ctx.strokeStyle = "#050404"; ctx.lineWidth = Math.max(1.5, b * 0.18); ctx.stroke();
}

/** What is printed on a face: the scale, its numbers, the lettering. */
function meterPrint(ctx, g, label, L) {
  const { fx, fy, fw, fh, cx, cy, R, ang } = g;
  // the scale, printed on the face
  const ink = L.ink, red = L.red, t = fh;
  ctx.lineCap = "butt";
  ctx.strokeStyle = red; ctx.lineWidth = t * 0.045;
  ctx.beginPath(); ctx.arc(cx, cy, R + t * 0.022, ang(vuFraction(1)), ang(1)); ctx.stroke();
  ctx.strokeStyle = ink; ctx.lineWidth = Math.max(1, t * 0.008);
  ctx.beginPath(); ctx.arc(cx, cy, R, ang(0), ang(1)); ctx.stroke();
  ctx.textAlign = "center"; ctx.textBaseline = "middle";
  // minor ticks every dB from -10 to +3, and at -15
  for (const d of [-15, -9, -8, -6, -4, 0.5, 1.5, 2.5]) {
    const a = ang(vuFraction(lin(d)));
    ctx.strokeStyle = d > 0 ? red : ink; ctx.lineWidth = Math.max(0.8, t * 0.007);
    ctx.beginPath(); ctx.moveTo(cx + Math.cos(a) * R, cy + Math.sin(a) * R);
    ctx.lineTo(cx + Math.cos(a) * (R + t * 0.04), cy + Math.sin(a) * (R + t * 0.04)); ctx.stroke();
  }
  ctx.font = `600 ${Math.max(8, t * 0.085)}px "Futura", "Century Gothic", "DejaVu Sans Condensed", sans-serif`;
  for (const mk of VU_MARKS) {
    const a = ang(vuFraction(lin(mk))), r2 = mk > 0;
    ctx.strokeStyle = r2 ? red : ink; ctx.lineWidth = Math.max(1, t * 0.013);
    ctx.beginPath(); ctx.moveTo(cx + Math.cos(a) * R, cy + Math.sin(a) * R);
    ctx.lineTo(cx + Math.cos(a) * (R + t * 0.075), cy + Math.sin(a) * (R + t * 0.075)); ctx.stroke();
    ctx.fillStyle = r2 ? red : ink;
    ctx.fillText(mk > 0 ? `+${mk}` : String(Math.abs(mk)), cx + Math.cos(a) * (R + t * 0.14), cy + Math.sin(a) * (R + t * 0.14));
  }
  // the percentage scale inside the arc (100 % = 0 VU)
  ctx.font = `500 ${Math.max(7, t * 0.048)}px "Futura", "Century Gothic", "DejaVu Sans Condensed", sans-serif`;
  for (let pc = 0; pc <= 100; pc += 10) {
    const a = ang(vuFraction(pc / 100));
    ctx.strokeStyle = ink; ctx.lineWidth = Math.max(0.7, t * 0.006);
    ctx.beginPath(); ctx.moveTo(cx + Math.cos(a) * (R - t * 0.012), cy + Math.sin(a) * (R - t * 0.012));
    ctx.lineTo(cx + Math.cos(a) * (R - t * (pc % 50 ? 0.035 : 0.05)), cy + Math.sin(a) * (R - t * (pc % 50 ? 0.035 : 0.05))); ctx.stroke();
    if (pc % 50 === 0) { ctx.fillStyle = ink; ctx.fillText(String(pc), cx + Math.cos(a) * (R - t * 0.1), cy + Math.sin(a) * (R - t * 0.1)); }
  }
  ctx.fillStyle = red; ctx.font = `600 ${Math.max(7, t * 0.05)}px "Futura", "Century Gothic", "DejaVu Sans Condensed", sans-serif`;
  ctx.fillText("+", cx + Math.cos(ang(1)) * (R + t * 0.26), cy + Math.sin(ang(1)) * (R + t * 0.26) + t * 0.02);
  ctx.fillStyle = ink;
  ctx.fillText("−", cx + Math.cos(ang(0)) * (R + t * 0.26), cy + Math.sin(ang(0)) * (R + t * 0.26) + t * 0.02);
  // lettering
  ctx.font = `700 ${Math.max(10, t * 0.17)}px Georgia, "DejaVu Serif", serif`; ctx.fillStyle = ink;
  ctx.fillText("VU", cx, fy + fh * 0.56);
  ctx.font = `600 ${Math.max(6, t * 0.04)}px "Futura", "Century Gothic", "DejaVu Sans", sans-serif`; ctx.fillStyle = "rgba(43,33,22,.75)";
  ctx.fillText("H E A R T H", cx, fy + fh * 0.7);
  if (label) { ctx.textAlign = "left"; ctx.fillText(label, fx + fw * 0.05, fy + fh * 0.92); }
  ctx.textAlign = "right"; ctx.fillText("PEAK", fx + fw * 0.95 - fh * 0.075, fy + fh * 0.92);
}

/** The face's edges in the housing's shade (over the printing too). */
function faceShade(ctx, g, L) {
  const { fx, fy, fw, fh, cx } = g;
  const edge = ctx.createRadialGradient(cx, fy + fh * 0.6, Math.min(fw, fh) * 0.55, cx, fy + fh * 0.6, fw * 0.72);
  edge.addColorStop(0, "rgba(40,20,0,0)"); edge.addColorStop(1, `rgba(30,14,0,${(L.edge * 0.6).toFixed(2)})`);
  ctx.fillStyle = edge; ctx.fillRect(fx, fy, fw, fh);
}

function lamp(ctx, g, on) {
  const { fx, fy, fw, fh } = g, r = fh * 0.032, x = fx + fw * 0.95 - r, y = fy + fh * 0.92;
  ctx.save();
  if (on) {
    const glow = ctx.createRadialGradient(x, y, 0, x, y, r * 5);
    glow.addColorStop(0, "rgba(255,60,30,.55)"); glow.addColorStop(1, "rgba(255,60,30,0)");
    ctx.fillStyle = glow; ctx.beginPath(); ctx.arc(x, y, r * 5, 0, Math.PI * 2); ctx.fill();
  }
  const lg = ctx.createRadialGradient(x - r * 0.3, y - r * 0.3, r * 0.1, x, y, r);
  lg.addColorStop(0, on ? "#ffd9c8" : "#7a2a22"); lg.addColorStop(0.5, on ? "#ff3b1f" : "#4a1410"); lg.addColorStop(1, on ? "#a3140a" : "#250806");
  ctx.fillStyle = lg; ctx.beginPath(); ctx.arc(x, y, r, 0, Math.PI * 2); ctx.fill();
  ctx.strokeStyle = "rgba(0,0,0,.6)"; ctx.lineWidth = Math.max(0.8, r * 0.2); ctx.stroke();
  ctx.restore();
}

function needle(ctx, g, v, L = LIGHT.bright) {
  const { fx, fy, fw, fh, cx, cy, R, ang } = g;
  const a = ang(vuFraction(v)), len = R + fh * 0.07;
  const shape = (ox, oy) => {
    const ux = Math.cos(a), uy = Math.sin(a), px = -uy, py = ux, w0 = fh * 0.011, w1 = fh * 0.0025;
    ctx.beginPath();
    ctx.moveTo(cx + ox + px * w0, cy + oy + py * w0);
    ctx.lineTo(cx + ox + ux * len + px * w1, cy + oy + uy * len + py * w1);
    ctx.lineTo(cx + ox + ux * len - px * w1, cy + oy + uy * len - py * w1);
    ctx.lineTo(cx + ox - px * w0, cy + oy - py * w0);
    ctx.closePath();
  };
  ctx.save();
  roundRect(ctx, fx, fy, fw, fh, fh * 0.035); ctx.clip();
  // the backlight casts the needle's shadow onto the face
  ctx.fillStyle = L.shadow; shape(fh * 0.018, fh * 0.03); ctx.fill();
  ctx.fillStyle = "#16110b"; shape(0, 0); ctx.fill();
  ctx.restore();
}

function meterGlass(ctx, g, L = LIGHT.bright) {
  const { fx, fy, fw, fh, cx } = g;
  ctx.save();
  roundRect(ctx, fx, fy, fw, fh, fh * 0.035); ctx.clip();
  // the shroud over the pivot
  const sw = fw * 0.3, sy = fy + fh * 0.8;
  ctx.beginPath();
  ctx.moveTo(cx - sw / 2, fy + fh + 2);
  ctx.lineTo(cx - sw / 2, sy + fh * 0.06);
  ctx.quadraticCurveTo(cx - sw / 2, sy, cx - sw / 2 + fh * 0.06, sy);
  ctx.lineTo(cx + sw / 2 - fh * 0.06, sy);
  ctx.quadraticCurveTo(cx + sw / 2, sy, cx + sw / 2, sy + fh * 0.06);
  ctx.lineTo(cx + sw / 2, fy + fh + 2);
  ctx.closePath();
  const sg = ctx.createLinearGradient(0, sy, 0, fy + fh);
  sg.addColorStop(0, "#2b2620"); sg.addColorStop(1, "#0d0b09");
  ctx.fillStyle = sg; ctx.fill();
  ctx.strokeStyle = "rgba(255,240,200,.18)"; ctx.lineWidth = 1; ctx.stroke();
  // the glass: a soft reflection across the top and a diagonal sheen
  const top = ctx.createLinearGradient(0, fy, 0, fy + fh * 0.45);
  top.addColorStop(0, `rgba(255,255,255,${(0.28 * L.glass).toFixed(3)})`); top.addColorStop(1, "rgba(255,255,255,0)");
  ctx.fillStyle = top; ctx.fillRect(fx, fy, fw, fh * 0.45);
  const sheen = ctx.createLinearGradient(fx, fy, fx + fw * 0.6, fy + fh);
  sheen.addColorStop(0.35, "rgba(255,255,255,0)"); sheen.addColorStop(0.5, `rgba(255,255,255,${(0.1 * L.glass).toFixed(3)})`); sheen.addColorStop(0.62, "rgba(255,255,255,0)");
  ctx.fillStyle = sheen; ctx.fillRect(fx, fy, fw, fh);
  // the housing's inner shadow on the glass edge
  ctx.strokeStyle = "rgba(0,0,0,.35)"; ctx.lineWidth = fh * 0.03;
  roundRect(ctx, fx, fy, fw, fh, fh * 0.035); ctx.stroke();
  ctx.restore();
}

// ---------- photorealistic materials (SVG with lighting filters) ----------
const f2 = (v) => (Math.round(v * 100) / 100).toString();
const rr = (x, y, w, h, r) => `<rect x="${f2(x)}" y="${f2(y)}" width="${f2(w)}" height="${f2(h)}" rx="${f2(r)}"/>`;

/** Below the needles: an anodized, brushed faceplate; bakelite housings with a specular bevel
 *  and steel screws; faces of aged, fibrous paper lit from behind by warm lamps, sunk into the
 *  housing (inner shadow). The printing is drawn over it by the canvas. */
export function vintageBelowSvg(w, h, geo, L, bleed = false) {
  const plate = Math.max(0.35, L.plate), hh = geo[0]?.hh || h, fh = geo[0]?.fh || h;
  const [f0, f1, f2c, f3] = L.face;
  const defs = `
  <filter id="brushed" x="0" y="0" width="100%" height="100%" color-interpolation-filters="sRGB">
    <feTurbulence type="fractalNoise" baseFrequency="0.0012 0.7" numOctaves="2" seed="5" result="n"/>
    <feColorMatrix in="n" type="saturate" values="0" result="g"/>
    <feComponentTransfer in="g" result="streaks"><feFuncR type="linear" slope="0.55" intercept="0.22"/><feFuncG type="linear" slope="0.55" intercept="0.22"/><feFuncB type="linear" slope="0.55" intercept="0.22"/></feComponentTransfer>
    <feBlend in="SourceGraphic" in2="streaks" mode="overlay" result="b"/>
    <feComposite in="b" in2="SourceAlpha" operator="in"/>
  </filter>
  <filter id="bevel" x="-5%" y="-5%" width="110%" height="115%" color-interpolation-filters="sRGB">
    <feTurbulence type="fractalNoise" baseFrequency="1.2" numOctaves="1" seed="9" result="grain"/>
    <feColorMatrix in="grain" type="matrix" values="0 0 0 0 0  0 0 0 0 0  0 0 0 0 0  0.08 0 0 0 0" result="grainA"/>
    <feComposite in="grainA" in2="SourceAlpha" operator="in" result="grainIn"/>
    <feGaussianBlur in="SourceAlpha" stdDeviation="${f2(hh * 0.025)}" result="blur"/>
    <feSpecularLighting in="blur" surfaceScale="${f2(hh * 0.02)}" specularConstant="0.85" specularExponent="18" lighting-color="#fff2dc" result="spec">
      <feDistantLight azimuth="240" elevation="42"/>
    </feSpecularLighting>
    <feComposite in="spec" in2="SourceAlpha" operator="in" result="specIn"/>
    <feComposite in="SourceGraphic" in2="specIn" operator="arithmetic" k1="0" k2="1" k3="0.5" k4="0" result="lit"/>
    <feMerge result="body"><feMergeNode in="lit"/><feMergeNode in="grainIn"/></feMerge>
    <feGaussianBlur in="SourceAlpha" stdDeviation="${f2(hh * 0.05)}" result="sb"/>
    <feOffset in="sb" dy="${f2(hh * 0.035)}" result="so"/>
    <feFlood flood-color="#000" flood-opacity="0.7"/><feComposite in2="so" operator="in" result="shadow"/>
    <feMerge><feMergeNode in="shadow"/><feMergeNode in="body"/></feMerge>
  </filter>
  <filter id="steel" x="-20%" y="-20%" width="140%" height="140%" color-interpolation-filters="sRGB">
    <feGaussianBlur in="SourceAlpha" stdDeviation="${f2(hh * 0.006)}" result="b"/>
    <feSpecularLighting in="b" surfaceScale="2" specularConstant="1.2" specularExponent="30" lighting-color="#ffffff" result="s"><feDistantLight azimuth="235" elevation="50"/></feSpecularLighting>
    <feComposite in="s" in2="SourceAlpha" operator="in" result="si"/>
    <feComposite in="SourceGraphic" in2="si" operator="arithmetic" k1="0" k2="1" k3="0.8" k4="0"/>
  </filter>
  <filter id="paper" x="0" y="0" width="100%" height="100%" color-interpolation-filters="sRGB">
    <feTurbulence type="fractalNoise" baseFrequency="0.9" numOctaves="2" seed="3" result="grain"/>
    <feTurbulence type="fractalNoise" baseFrequency="0.05 0.11" numOctaves="3" seed="11" result="fibre"/>
    <feTurbulence type="fractalNoise" baseFrequency="0.006" numOctaves="2" seed="21" result="age"/>
    <feColorMatrix in="grain" type="matrix" values="0 0 0 0 0.35  0 0 0 0 0.22  0 0 0 0 0.08  0.11 0 0 0 0" result="grainC"/>
    <feColorMatrix in="fibre" type="matrix" values="0 0 0 0 0.45  0 0 0 0 0.3  0 0 0 0 0.12  0.06 0 0 0 0" result="fibreC"/>
    <feColorMatrix in="age" type="matrix" values="0 0 0 0 0.55  0 0 0 0 0.33  0 0 0 0 0.05  0.18 0 0 0 -0.04" result="ageC"/>
    <feMerge result="paper"><feMergeNode in="SourceGraphic"/><feMergeNode in="ageC"/><feMergeNode in="fibreC"/><feMergeNode in="grainC"/></feMerge>
    <feComposite in="paper" in2="SourceAlpha" operator="in"/>
  </filter>
  <filter id="recess" x="-5%" y="-5%" width="110%" height="110%" color-interpolation-filters="sRGB">
    <feComponentTransfer in="SourceAlpha" result="inv"><feFuncA type="table" tableValues="1 0"/></feComponentTransfer>
    <feGaussianBlur in="inv" stdDeviation="${f2(fh * 0.035)}" result="ib"/>
    <feOffset in="ib" dy="${f2(fh * 0.02)}" result="io"/>
    <feFlood flood-color="#120800" flood-opacity="0.85"/><feComposite in2="io" operator="in" result="sh"/>
    <feComposite in="sh" in2="SourceAlpha" operator="in" result="inner"/>
    <feMerge><feMergeNode in="SourceGraphic"/><feMergeNode in="inner"/></feMerge>
  </filter>
  <linearGradient id="plateG" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#34302c"/><stop offset="0.5" stop-color="#211e1b"/><stop offset="1" stop-color="#141210"/></linearGradient>
  <radialGradient id="plateV" cx="0.5" cy="0.45" r="0.75"><stop offset="0.45" stop-color="#000" stop-opacity="0"/><stop offset="1" stop-color="#000" stop-opacity="0.5"/></radialGradient>
  <linearGradient id="houseG" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#3b3631"/><stop offset="0.12" stop-color="#25221f"/><stop offset="1" stop-color="#0e0d0c"/></linearGradient>
  <radialGradient id="screwG" cx="0.35" cy="0.35" r="0.7"><stop offset="0" stop-color="#f1ede4"/><stop offset="0.55" stop-color="#9a948a"/><stop offset="1" stop-color="#3f3b36"/></radialGradient>`;
  let body = `<rect width="${f2(w)}" height="${f2(h)}" ${bleed ? "" : `rx="${f2(Math.min(18, h * 0.05))}"`} fill="url(#plateG)" filter="url(#brushed)"/>
  <rect width="${f2(w)}" height="${f2(h)}" ${bleed ? "" : `rx="${f2(Math.min(18, h * 0.05))}"`} fill="url(#plateV)"/>`;
  if (plate < 1) body += `<rect width="${f2(w)}" height="${f2(h)}" fill="#000" opacity="${f2(1 - plate)}"/>`;
  geo.forEach((g, i) => {
    const { hx, hy, hw, hh: H, b, fx, fy, fw, fh: F, cx } = g;
    const lampY = fy + F * 1.02;
    body += `
  <defs>
    <radialGradient id="lit${i}" gradientUnits="userSpaceOnUse" cx="${f2(cx)}" cy="${f2(lampY)}" fx="${f2(cx)}" fy="${f2(lampY)}" r="${f2(fw * 0.8)}">
      <stop offset="0" stop-color="${f0}"/><stop offset="0.4" stop-color="${f1}"/><stop offset="0.75" stop-color="${f2c}"/><stop offset="1" stop-color="${f3}"/>
    </radialGradient>
    <radialGradient id="hot${i}" gradientUnits="userSpaceOnUse" cx="${f2(cx)}" cy="${f2(fy + F * 0.95)}" r="${f2(F * 0.75)}">
      <stop offset="0" stop-color="#fff8e0" stop-opacity="${f2(0.35 * (L.glass + 0.3))}"/><stop offset="1" stop-color="#fff8e0" stop-opacity="0"/>
    </radialGradient>
  </defs>
  <g filter="url(#bevel)"><rect x="${f2(hx)}" y="${f2(hy)}" width="${f2(hw)}" height="${f2(H)}" rx="${f2(H * 0.06)}" fill="url(#houseG)"/></g>
  ${[[hx + b * 0.5, hy + b * 0.5, 35], [hx + hw - b * 0.5, hy + b * 0.5, 120], [hx + b * 0.5, hy + H - b * 0.5, 70], [hx + hw - b * 0.5, hy + H - b * 0.5, 160]].map(([sx, sy, a]) =>
    `<g filter="url(#steel)"><circle cx="${f2(sx)}" cy="${f2(sy)}" r="${f2(b * 0.27)}" fill="url(#screwG)"/></g><line x1="${f2(sx - b * 0.2)}" y1="${f2(sy)}" x2="${f2(sx + b * 0.2)}" y2="${f2(sy)}" stroke="#1d1a17" stroke-width="${f2(b * 0.07)}" transform="rotate(${a} ${f2(sx)} ${f2(sy)})"/>`).join("")}
  <rect x="${f2(fx - 1.5)}" y="${f2(fy - 1.5)}" width="${f2(fw + 3)}" height="${f2(F + 3)}" rx="${f2(F * 0.04)}" fill="#050404"/>
  <g filter="url(#recess)">
    <g filter="url(#paper)">${rr(fx, fy, fw, F, F * 0.035).replace("/>", ` fill="url(#lit${i})"/>`)}</g>
    ${rr(fx, fy, fw, F, F * 0.035).replace("/>", ` fill="url(#hot${i})"/>`)}
  </g>`;
  });
  return `<svg xmlns="http://www.w3.org/2000/svg" width="${f2(w)}" height="${f2(h)}" viewBox="0 0 ${f2(w)} ${f2(h)}"><defs>${defs}</defs>${body}</svg>`;
}

/** Above the needles: the black shroud over the pivot (moulded, with a specular edge) and
 *  the glass: a curved reflection, a soft highlight along the top, the bezel's shadow. */
export function vintageAboveSvg(w, h, geo, L) {
  const fh = geo[0]?.fh || h, gl = L.glass;
  let body = "";
  geo.forEach((g, i) => {
    const { fx, fy, fw, fh: F, cx } = g;
    const sw = fw * 0.3, sy = fy + F * 0.8, r = F * 0.06;
    const shroud = `M${f2(cx - sw / 2)} ${f2(fy + F + 2)} L${f2(cx - sw / 2)} ${f2(sy + r)} Q${f2(cx - sw / 2)} ${f2(sy)} ${f2(cx - sw / 2 + r)} ${f2(sy)} L${f2(cx + sw / 2 - r)} ${f2(sy)} Q${f2(cx + sw / 2)} ${f2(sy)} ${f2(cx + sw / 2)} ${f2(sy + r)} L${f2(cx + sw / 2)} ${f2(fy + F + 2)} Z`;
    const band = `M${f2(fx)} ${f2(fy + F * 0.18)} C${f2(fx + fw * 0.3)} ${f2(fy - F * 0.02)} ${f2(fx + fw * 0.7)} ${f2(fy - F * 0.02)} ${f2(fx + fw)} ${f2(fy + F * 0.12)} L${f2(fx + fw)} ${f2(fy)} L${f2(fx)} ${f2(fy)} Z`;
    body += `
  <defs><clipPath id="face${i}">${rr(fx, fy, fw, F, F * 0.035)}</clipPath></defs>
  <g clip-path="url(#face${i})">
    <g filter="url(#moulded)"><path d="${shroud}" fill="url(#shroudG)"/></g>
    <path d="${band}" fill="url(#bandG)" filter="url(#soft)" opacity="${f2(gl)}"/>
    <path d="M${f2(fx + fw * 0.55)} ${f2(fy)} L${f2(fx + fw * 0.68)} ${f2(fy)} L${f2(fx + fw * 0.38)} ${f2(fy + F)} L${f2(fx + fw * 0.25)} ${f2(fy + F)} Z" fill="#fff" opacity="${f2(0.07 * gl)}" filter="url(#soft)"/>
    <ellipse cx="${f2(fx + fw * 0.12)}" cy="${f2(fy + F * 0.12)}" rx="${f2(fw * 0.05)}" ry="${f2(F * 0.03)}" fill="#fff" opacity="${f2(0.35 * gl)}" filter="url(#soft)"/>
    ${rr(fx, fy, fw, F, F * 0.035).replace("/>", ` fill="none" stroke="#000" stroke-opacity="0.45" stroke-width="${f2(F * 0.05)}" filter="url(#soft)"/>`)}
  </g>`;
  });
  const defs = `
  <filter id="soft" x="-10%" y="-10%" width="120%" height="120%"><feGaussianBlur stdDeviation="${f2(fh * 0.012)}"/></filter>
  <filter id="moulded" x="-10%" y="-10%" width="120%" height="120%" color-interpolation-filters="sRGB">
    <feGaussianBlur in="SourceAlpha" stdDeviation="${f2(fh * 0.012)}" result="b"/>
    <feSpecularLighting in="b" surfaceScale="${f2(fh * 0.03)}" specularConstant="0.7" specularExponent="24" lighting-color="#ffe9c8" result="s"><feDistantLight azimuth="250" elevation="55"/></feSpecularLighting>
    <feComposite in="s" in2="SourceAlpha" operator="in" result="si"/>
    <feComposite in="SourceGraphic" in2="si" operator="arithmetic" k1="0" k2="1" k3="0.6" k4="0" result="lit"/>
    <feGaussianBlur in="SourceAlpha" stdDeviation="${f2(fh * 0.02)}" result="sb"/><feOffset in="sb" dy="${f2(-fh * 0.01)}" result="so"/>
    <feFlood flood-color="#000" flood-opacity="0.5"/><feComposite in2="so" operator="in" result="shadow"/>
    <feMerge><feMergeNode in="shadow"/><feMergeNode in="lit"/></feMerge>
  </filter>
  <linearGradient id="shroudG" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#2c2722"/><stop offset="1" stop-color="#0a0907"/></linearGradient>
  <linearGradient id="bandG" x1="0" y1="0" x2="0" y2="1"><stop offset="0" stop-color="#fff" stop-opacity="0.38"/><stop offset="1" stop-color="#fff" stop-opacity="0.04"/></linearGradient>`;
  return `<svg xmlns="http://www.w3.org/2000/svg" width="${f2(w)}" height="${f2(h)}" viewBox="0 0 ${f2(w)} ${f2(h)}"><defs>${defs}</defs>${body}</svg>`;
}

/** LED bars as real hardware: glowing LEDs behind a diffuser, in a dark housing with an
 *  engraved scale, on the faceplate. */
function ledGeometry(w, h, n) {
  const margin = Math.min(w, h) * 0.07;
  const bw = w - margin * 2, bh = Math.min(h - margin * 2, bw * (n > 1 ? 0.32 : 0.2));
  return { x: (w - bw) / 2, y: (h - bh) / 2, w: bw, h: bh, n };
}
const LED_CELLS = 40;
const ledDb = (k) => -60 * (1 - Math.pow((k + 1) / LED_CELLS, 1 / 1.6));
const ledColor = (db) => (db > -3 ? ["#ff3b30", "#320b09"] : db > -12 ? ["#ffb020", "#2e2006"] : ["#3cff6a", "#0b2912"]);

function ledLayout(g) {
  const pad = g.h * 0.12, labelW = g.h * 0.12, scaleH = g.h * 0.2;
  const inner = { x: g.x + pad + labelW, y: g.y + pad, w: g.w - pad * 2 - labelW, h: g.h - pad * 2 - scaleH };
  const rowGap = inner.h * 0.12, rowH = (inner.h - rowGap * (g.n - 1)) / g.n;
  const cg = Math.max(1.5, inner.w * 0.005), cw = (inner.w - cg * (LED_CELLS - 1)) / LED_CELLS;
  return { pad, labelW, scaleH, inner, rowGap, rowH, cg, cw };
}

function drawLed(ctx, w, h, m, env) {
  const g = ledGeometry(w, h, m.ch.length), L = ledLayout(g);
  const lit = lighting(m);
  layer(ctx, m, env, "below", w, h, (x) => { faceplate(x, w, h, lit.plate, env.bleed); ledBody(x, g, L); });
  // the lit LEDs, each glowing through the diffuser
  m.ch.forEach((c, i) => {
    const y = L.inner.y + i * (L.rowH + L.rowGap), f = barFraction(c.db);
    const holdK = m.opts.peak_hold && c.hold > -60 ? Math.max(0, Math.round(barFraction(c.hold) * LED_CELLS) - 1) : -1;
    for (let k = 0; k < LED_CELLS; k++) {
      const on = (k + 1) / LED_CELLS <= f + 1e-9 || k === holdK;
      if (!on) continue;
      const x = L.inner.x + k * (L.cw + L.cg), [col] = ledColor(ledDb(k));
      ctx.globalAlpha = 0.16 * lit.led; ctx.fillStyle = col;
      ctx.fillRect(x - L.cw * 0.18, y - L.rowH * 0.07, L.cw * 1.36, L.rowH * 1.14); // the glow around it
      ctx.globalAlpha = lit.led;
      ctx.fillRect(x, y, L.cw, L.rowH);
      ctx.globalAlpha = 1;
      ctx.fillStyle = "rgba(255,255,255,.22)"; ctx.fillRect(x + L.cw * 0.2, y + L.rowH * 0.08, L.cw * 0.6, L.rowH * 0.18); // the hot spot
    }
  });
  layer(ctx, m, env, "above", w, h, (x) => ledGlass(x, g));
}

function ledBody(ctx, g, L) {
  ctx.save();
  ctx.shadowColor = "rgba(0,0,0,.6)"; ctx.shadowBlur = g.h * 0.08; ctx.shadowOffsetY = g.h * 0.03;
  roundRect(ctx, g.x, g.y, g.w, g.h, g.h * 0.08);
  const hg = ctx.createLinearGradient(0, g.y, 0, g.y + g.h);
  hg.addColorStop(0, "#2e2b28"); hg.addColorStop(1, "#0b0a09");
  ctx.fillStyle = hg; ctx.fill();
  ctx.restore();
  // the dark window behind the LEDs
  const wi = { x: L.inner.x - L.pad * 0.4, y: L.inner.y - L.pad * 0.4, w: L.inner.w + L.pad * 0.8, h: L.inner.h + L.pad * 0.8 };
  roundRect(ctx, wi.x, wi.y, wi.w, wi.h, L.pad * 0.3); ctx.fillStyle = "#050505"; ctx.fill();
  ctx.strokeStyle = "rgba(255,255,255,.06)"; ctx.lineWidth = 1; ctx.stroke();
  // the unlit LEDs
  for (let i = 0; i < g.n; i++) {
    const y = L.inner.y + i * (L.rowH + L.rowGap);
    for (let k = 0; k < LED_CELLS; k++) {
      ctx.fillStyle = ledColor(ledDb(k))[1];
      ctx.fillRect(L.inner.x + k * (L.cw + L.cg), y, L.cw, L.rowH);
    }
    ctx.fillStyle = "#d8d2c6"; ctx.textAlign = "center"; ctx.textBaseline = "middle";
    ctx.font = `700 ${Math.min(18, Math.max(9, L.rowH * 0.45))}px system-ui, sans-serif`;
    if (g.n > 1) ctx.fillText(["L", "R"][i], g.x + L.pad * 0.5 + L.labelW / 2, y + L.rowH / 2);
  }
  // the engraved scale
  ctx.font = `600 ${Math.min(14, Math.max(8, L.scaleH * 0.45))}px system-ui, sans-serif`;
  const sy = L.inner.y + L.inner.h + L.pad * 0.4 + L.scaleH * 0.5;
  for (const d of [-48, -30, -18, -12, -6, -3, 0]) {
    const x = L.inner.x + L.inner.w * barFraction(d);
    ctx.fillStyle = "rgba(0,0,0,.8)"; ctx.fillText(String(d), x + 0.8, sy + 0.8);
    ctx.fillStyle = d > -3 ? "#ff6a5c" : "#cfc8bb"; ctx.fillText(String(d), x, sy);
  }
  ctx.fillStyle = "rgba(207,200,187,.6)"; ctx.textAlign = "center";
  ctx.font = `600 ${Math.min(11, Math.max(7, L.scaleH * 0.32))}px system-ui, sans-serif`;
  ctx.fillText("dBFS", g.x + L.pad * 0.5 + L.labelW / 2, sy);
}

function ledGlass(ctx, g) {
  ctx.save();
  roundRect(ctx, g.x, g.y, g.w, g.h, g.h * 0.08); ctx.clip();
  const top = ctx.createLinearGradient(0, g.y, 0, g.y + g.h * 0.5);
  top.addColorStop(0, "rgba(255,255,255,.12)"); top.addColorStop(1, "rgba(255,255,255,0)");
  ctx.fillStyle = top; ctx.fillRect(g.x, g.y, g.w, g.h * 0.5);
  ctx.restore();
}

function drawBars(ctx, w, h, m, colors, led) {
  const n = m.ch.length, pad = Math.max(4, h * 0.06), labelW = Math.max(14, h * 0.12), scaleH = Math.max(12, h * 0.16);
  const rowGap = Math.max(4, h * 0.05);
  const rowH = Math.min(led ? h * 0.3 : h * 0.18, (h - scaleH - pad * 2 - rowGap * (n - 1)) / n);
  const top = (h - scaleH - (rowH * n + rowGap * (n - 1))) / 2;
  const x0 = labelW + pad, bw = w - x0 - pad * 2 - (led ? 0 : Math.max(32, w * 0.06));
  ctx.textBaseline = "middle"; ctx.font = `600 ${Math.min(16, Math.max(9, rowH * 0.5))}px system-ui, sans-serif`;
  m.ch.forEach((c, i) => {
    const y = top + i * (rowH + rowGap);
    ctx.fillStyle = colors.text2; ctx.textAlign = "center";
    ctx.fillText(n > 1 ? LABELS[i] : "", labelW / 2 + pad / 2, y + rowH / 2);
    const f = barFraction(c.db), hf = barFraction(c.hold);
    if (led) {
      const cells = 40, cg = Math.max(1, bw * 0.004), cw = (bw - cg * (cells - 1)) / cells;
      for (let k = 0; k < cells; k++) {
        const at = (k + 1) / cells, on = at <= f + 1e-9, db = -60 * (1 - Math.pow(at, 1 / 1.6));
        const col = db > -3 ? "#ff3b30" : db > -12 ? "#ffb020" : "#30d158";
        ctx.globalAlpha = on ? 1 : 0.14;
        ctx.fillStyle = col;
        ctx.fillRect(x0 + k * (cw + cg), y, cw, rowH);
      }
      ctx.globalAlpha = 1;
      if (m.opts.peak_hold && c.hold > -60) {
        const k = Math.max(0, Math.round(hf * cells) - 1);
        ctx.fillStyle = c.hold > -0.1 ? "#ff3b30" : "#fff";
        ctx.fillRect(x0 + k * (cw + cg), y, cw, rowH);
      }
    } else {
      ctx.fillStyle = "rgba(127,127,127,.18)"; ctx.fillRect(x0, y, bw, rowH);
      const grad = ctx.createLinearGradient(x0, 0, x0 + bw, 0);
      grad.addColorStop(0, colors.accent); grad.addColorStop(0.85, colors.accent2 || colors.accent); grad.addColorStop(1, "#ff3b30");
      ctx.fillStyle = grad; ctx.fillRect(x0, y, bw * f, rowH);
      if (m.opts.peak_hold && c.hold > -60) { ctx.fillStyle = colors.text; ctx.fillRect(x0 + bw * hf - 1, y - 2, 2, rowH + 4); }
      ctx.fillStyle = colors.text; ctx.textAlign = "right";
      ctx.fillText(c.hold > -60 ? c.hold.toFixed(1) : "–∞", w - pad, y + rowH / 2);
    }
  });
  // scale
  const sy = top + n * rowH + (n - 1) * rowGap + scaleH * 0.6;
  ctx.fillStyle = colors.text2; ctx.textAlign = "center"; ctx.font = `${Math.min(13, Math.max(8, scaleH * 0.6))}px system-ui, sans-serif`;
  for (const d of led ? [-48, -30, -18, -12, -6, -3, 0] : [-60, -40, -30, -20, -12, -6, -3, 0]) ctx.fillText(String(d), x0 + bw * barFraction(d), sy);
}

function drawNeon(ctx, w, h, m, colors) {
  const n = m.ch.length, gap = w * 0.04;
  const size = Math.min((w - gap * (n - 1)) / n, h * 1.7);
  const x0 = (w - (size * n + gap * (n - 1))) / 2;
  m.ch.forEach((c, i) => {
    const cx = x0 + i * (size + gap) + size / 2, cy = h * 0.5 + size * 0.22, R = Math.min(size * 0.42, h * 0.62);
    const a0 = Math.PI * 0.85, a1 = Math.PI * 2.15, f = neonFraction(c.db), hf = neonFraction(c.hold);
    ctx.lineCap = "round";
    ctx.lineWidth = Math.max(3, R * 0.12);
    ctx.strokeStyle = "rgba(127,127,127,.18)";
    ctx.beginPath(); ctx.arc(cx, cy, R, a0, a1); ctx.stroke();
    const grad = ctx.createLinearGradient(cx - R, 0, cx + R, 0);
    grad.addColorStop(0, colors.accent); grad.addColorStop(1, colors.accent2 || colors.accent);
    ctx.strokeStyle = grad; ctx.shadowColor = colors.accent; ctx.shadowBlur = R * 0.25;
    if (f > 0.002) { ctx.beginPath(); ctx.arc(cx, cy, R, a0, a0 + (a1 - a0) * f); ctx.stroke(); }
    ctx.shadowBlur = 0;
    if (m.opts.peak_hold && hf > 0.01) {
      const a = a0 + (a1 - a0) * hf;
      ctx.fillStyle = colors.text;
      ctx.beginPath(); ctx.arc(cx + Math.cos(a) * R, cy + Math.sin(a) * R, ctx.lineWidth * 0.32, 0, Math.PI * 2); ctx.fill();
    }
    ctx.fillStyle = colors.text; ctx.textAlign = "center"; ctx.textBaseline = "middle";
    ctx.font = `700 ${Math.max(10, R * 0.34)}px system-ui, sans-serif`;
    ctx.fillText(c.db > -60 ? `${c.db >= 0 ? "+" : ""}${c.db.toFixed(0)}` : "–", cx, cy - R * 0.05);
    ctx.font = `600 ${Math.max(8, R * 0.16)}px system-ui, sans-serif`; ctx.fillStyle = colors.text2;
    ctx.fillText(n > 1 ? `${LABELS[i]} · dB` : "dB", cx, cy + R * 0.3);
  });
}

function roundRect(ctx, x, y, w, h, r) {
  ctx.beginPath();
  ctx.moveTo(x + r, y); ctx.lineTo(x + w - r, y); ctx.quadraticCurveTo(x + w, y, x + w, y + r);
  ctx.lineTo(x + w, y + h - r); ctx.quadraticCurveTo(x + w, y + h, x + w - r, y + h);
  ctx.lineTo(x + r, y + h); ctx.quadraticCurveTo(x, y + h, x, y + h - r);
  ctx.lineTo(x, y + r); ctx.quadraticCurveTo(x, y, x + r, y);
  ctx.closePath();
}
