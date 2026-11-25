// Test "vujs" (UI plan phase 3): the VU meter's ballistics and drawing (web/vu.js), without a
// browser: how each style moves, combining channels, settings, and that every style draws.
import * as Vu from "../../web/vu.js";

let failures = 0;
const check = (name, cond, info = "") => { if (!cond) failures++; console.log(cond ? "PASS" : "FAIL", name, cond ? "" : JSON.stringify(info)); };
const near = (a, b, tol) => Math.abs(a - b) <= tol;

// VU needle: 0 → 0 VU step reaches 99 % in about 300 ms, overshoots about 1 %
{
  const c = Vu.channel();
  let t = 0, t99 = null, max = 0;
  while (t < 1.5) { Vu.stepVu(c, 1, 1 / 240); t += 1 / 240; if (t99 === null && c.pos >= 0.99) t99 = t; max = Math.max(max, c.pos); }
  check("VU needle: 99 % after about 300 ms", t99 !== null && t99 >= 0.25 && t99 <= 0.35, t99);
  check("…overshoots about 1 %", max > 1.003 && max < 1.03, max);
  check("…settles on the reading", near(c.pos, 1, 0.002), c.pos);
  const slow = Vu.channel(), fast = Vu.channel();
  for (let i = 0; i < 9; i++) Vu.stepVu(slow, 1, 1 / 30);
  for (let i = 0; i < 72; i++) Vu.stepVu(fast, 1, 1 / 240);
  check("…moves the same at 30 fps (a Pi 3) as at 240", near(slow.pos, fast.pos, 1e-9), [slow.pos, fast.pos]);
  const rest = Vu.channel();
  Vu.stepVu(rest, 0, 0.5);
  check("…rests on its stop, never below", rest.pos === 0);
}

// PPM: up at once, down 20 dB in 1.7 s
{
  const c = Vu.channel();
  Vu.stepPpm(c, -6, 1 / 60);
  check("PPM: rises to a peak at once", c.db === -6);
  for (let t = 0; t < 1.7 - 1e-9; t += 0.01) Vu.stepPpm(c, -96, 0.01);
  check("…falls 20 dB in 1.7 s", near(c.db, -26, 0.15), c.db);
}

// LED: fast fall, peak marker holds 1.5 s then falls
{
  const c = Vu.channel();
  Vu.stepLed(c, -3, 0.01);
  for (let i = 0; i < 145; i++) Vu.stepLed(c, -40, 0.01);
  check("LED: the bar falls quickly (37 dB in 1.45 s)", c.db === -40, c.db);
  check("…the peak marker still holds after 1.45 s", c.hold === -3, c.hold);
  for (let i = 0; i < 60; i++) Vu.stepLed(c, -40, 0.01);
  check("…and falls after 1.5 s", c.hold < -3 && c.hold > -40, c.hold);
}

// neon: quicker up than down
{
  const up = Vu.channel(), down = { ...Vu.channel(), db: 0 };
  Vu.stepNeon(up, 0, 0.05); Vu.stepNeon(down, -96, 0.05);
  check("neon: 63 % of a rise in 50 ms", near((up.db + 96) / 96, 0.632, 0.01), up.db);
  check("…slower down", (0 - down.db) / 96 < 0.2, down.db);
}

// channels and settings
{
  const both = Vu.combine([-20, -20], [-10, -4]);
  check("combined: power average of the RMS, highest peak", near(both.rms[0], -20, 1e-9) && both.peak[0] === -4, both);
  check("…one loud channel counts half the power (-3 dB)", near(Vu.combine([-10, -96], [-10, -96]).rms[0], -13.01, 0.05));
  const m = Vu.meter({ style: "led" });
  Vu.step(m, { rms: [-12], peak: [-6] }, 0.05);
  check("a mono source on a stereo meter: both sides", m.ch.length === 2 && m.ch[0].db === -6 && m.ch[1].db === -6, m.ch);
  const c = Vu.meter({ channels: "combined", style: "ppm" });
  Vu.step(c, { rms: [-20, -30], peak: [-9, -3] }, 0.05);
  check("combined meter: one channel with the highest peak", c.ch.length === 1 && c.ch[0].db === -3, c.ch);
  const v = Vu.meter({ style: "vintage", ref_db: -18 });
  for (let i = 0; i < 200; i++) Vu.step(v, { rms: [-18, -24], peak: [-12, -18] }, 1 / 60);
  check("vintage: -18 dBFS reads 0 VU at the -18 reference, -24 reads -6 VU", near(v.ch[0].pos, 1, 0.01) && near(v.ch[1].pos, Math.pow(10, -6 / 20), 0.01), v.ch.map((x) => x.pos));
  for (let i = 0; i < 90; i++) Vu.step(v, null, 1 / 30);
  check("no signal: the needles fall back within 3 s", v.ch.every((x) => x.pos < 0.01), v.ch.map((x) => x.pos));
  const s = Vu.settings({ style: "plasma", channels: "both", ref_db: -40, peak_hold: false });
  check("settings: unknown values back to the defaults, reference clamped", s.style === "vintage" && s.channels === "stereo" && s.ref_db === -24 && s.peak_hold === false, s);
  check("scales: +3 VU at the end, 0 VU at 71 %", near(Vu.vuFraction(Math.pow(10, 3 / 20)), 1, 1e-9) && near(Vu.vuFraction(1), 0.708, 0.001));
  check("…dBFS bars: 0 at the top, -60 at the bottom", Vu.barFraction(0) === 1 && Vu.barFraction(-60) === 0 && Vu.barFraction(-6) > 0.8);
}

// every style draws, stereo and combined (a recording 2D context)
{
  const calls = [];
  const grad = { addColorStop() {} };
  const ctx = new Proxy({}, {
    get: (t, k) => (k in t ? t[k] : typeof k === "string" && /^create/.test(k) ? () => grad : (...a) => calls.push(k)),
    set: (t, k, v) => { t[k] = v; return true; },
  });
  const colors = { accent: "#e8743b", accent2: "#f39a5e", text: "#fff", text2: "#ccc", bg: "#111" };
  let ok = true;
  for (const [style] of Vu.STYLES) for (const channels of ["stereo", "combined"]) {
    const m = Vu.meter({ style, channels });
    Vu.step(m, { rms: [-14, -20], peak: [-8, -12] }, 0.3);
    calls.length = 0;
    try { Vu.draw(ctx, 640, 200, m, colors); } catch (e) { ok = false; console.log(style, channels, e.message); }
    if (!calls.includes("fill") && !calls.includes("fillRect") && !calls.includes("stroke")) ok = false;
  }
  check("every style draws, stereo and combined", ok);
}

// the needle meter's peak lamp
{
  const m = Vu.meter({ style: "vintage", ref_db: -18 });
  Vu.step(m, { rms: [-14, -20], peak: [-1, -1] }, 0.02);
  check("peak lamp: on past +3 VU (here -15 dBFS), only on that side", m.ch[0].lamp > 0 && !m.ch[1].lamp, m.ch.map((c) => c.lamp));
  check("…a peak near 0 dBFS alone doesn't light it", !m.ch[1].lamp);
  for (let i = 0; i < 15; i++) Vu.step(m, { rms: [-20, -20], peak: [-10, -10] }, 0.02);
  check("…stays on a moment", m.ch[0].lamp > 0, m.ch[0].lamp);
  for (let i = 0; i < 15; i++) Vu.step(m, { rms: [-20, -20], peak: [-10, -10] }, 0.02);
  check("…then goes out", m.ch[0].lamp === 0, m.ch[0].lamp);
  const loud = Vu.meter({ style: "vintage", ref_db: -9 });
  Vu.step(loud, { rms: [-10, -10], peak: [-0.2, -0.2] }, 0.02);
  check("…follows the reference: a loud master at 0 VU = -9 dBFS stays dark", !loud.ch[0].lamp && !loud.ch[1].lamp);
}

// the parts that don't move are drawn once per size and reused
{
  let made = 0;
  const noop = () => {};
  const grad = { addColorStop: noop };
  const mock = () => new Proxy({}, { get: (t, k) => (k in t ? t[k] : typeof k === "string" && /^create/.test(k) ? () => grad : noop), set: (t, k, v) => { t[k] = v; return true; } });
  const env = { dpr: 2, makeCanvas: (w, h) => { made++; return { width: w, height: h, getContext: () => mock() }; } };
  const draws = [];
  const ctx = new Proxy({}, { get: (t, k) => (k in t ? t[k] : typeof k === "string" && /^create/.test(k) ? () => grad : (...a) => { if (k === "drawImage") draws.push(a); }), set: (t, k, v) => { t[k] = v; return true; } });
  for (const style of ["vintage", "led"]) {
    made = 0; draws.length = 0;
    const m = Vu.meter({ style });
    for (let i = 0; i < 5; i++) { Vu.step(m, { rms: [-14, -20], peak: [-8, -12] }, 1 / 30); Vu.draw(ctx, 800, 260, m, {}, env); }
    check(`${style}: the fixed layers are made once for five frames`, made === 2, made);
    check(`…and drawn every frame`, draws.length === 10, draws.length);
    Vu.draw(ctx, 1000, 260, m, {}, env);
    check(`…made again for a new size`, made === 4, made);
  }
}

// lighting: bright, warm, dim; part of the cached layers' key
{
  check("three lightings", Vu.LIGHTS.map(([k]) => k).join() === "bright,warm,dim");
  check("…unknown lighting: bright", Vu.settings({ light: "disco" }).light === "bright" && Vu.settings({ light: "dim" }).light === "dim");
  let made = 0;
  const noop = () => {};
  const grad = { addColorStop: noop };
  const mock = () => new Proxy({}, { get: (t, k) => (k in t ? t[k] : typeof k === "string" && /^create/.test(k) ? () => grad : noop), set: (t, k, v) => { t[k] = v; return true; } });
  const env = { dpr: 1, makeCanvas: () => { made++; return { getContext: () => mock() }; } };
  const m = Vu.meter({ style: "vintage", light: "bright" });
  Vu.draw(mock(), 800, 260, m, {}, env);
  m.opts = Vu.settings({ ...m.opts, light: "dim" });
  Vu.draw(mock(), 800, 260, m, {}, env);
  check("…another lighting redraws the fixed layers", made === 4, made);
}

// photorealistic materials: well-formed SVG, painted over the plain layer once rendered
{
  const { createRequire } = await import("node:module");
  const { JSDOM } = createRequire(import.meta.url)("jsdom");
  const parse = (svg) => new new JSDOM("").window.DOMParser().parseFromString(svg, "image/svg+xml");
  const geo = [{ hx: 10, hy: 10, hw: 300, hh: 200, b: 15, fx: 25, fy: 25, fw: 270, fh: 170, cx: 160, cy: 212, R: 136 }];
  for (const light of ["bright", "dim"]) {
    const L = { face: ["#fff", "#eee", "#ddd", "#ccc"], plate: light === "dim" ? 0.5 : 1, glass: 1 };
    const below = parse(Vu.vintageBelowSvg(640, 240, geo, L, true)), above = parse(Vu.vintageAboveSvg(640, 240, geo, L));
    check(`${light}: the materials are well-formed SVG`, !below.querySelector("parsererror") && !above.querySelector("parsererror"));
    check(`…with their lighting filters`, ["brushed", "bevel", "steel", "paper", "recess"].every((id) => below.getElementById(id)) && ["soft", "moulded"].every((id) => above.getElementById(id)));
  }
  let pictures = 0, resolve;
  const noop = () => {};
  const grad = { addColorStop: noop };
  const drawn = [];
  const mock = () => new Proxy({}, { get: (t, k) => (k in t ? t[k] : typeof k === "string" && /^create/.test(k) ? () => grad : (...a) => { if (k === "drawImage") drawn.push(a[0]); }), set: (t, k, v) => { t[k] = v; return true; } });
  const pic = { picture: true };
  const env = { dpr: 1, makeCanvas: () => ({ width: 800, height: 260, getContext: () => mock() }), loadImage: () => { pictures++; return new Promise((r) => { resolve = r; }); } };
  const m = Vu.meter({ style: "vintage" });
  Vu.draw(mock(), 800, 260, m, {}, env);
  check("materials: rendered once per layer, plain canvas until then", pictures === 2 && !m.cache.below.real);
  resolve(pic); await new Promise((r) => setTimeout(r, 0));
  check("…then the layer is painted again over the picture", m.cache.above.real === true && drawn.includes(pic));
}

console.log(JSON.stringify({ failures }));
