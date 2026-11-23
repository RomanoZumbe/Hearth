// Hearth wave bar: wave themes drawn on a canvas (Now Playing and the player bar).
//
// Split in two so it can be tested without a browser: *geometry* (bar rectangles, LED cells,
// dots, line points – plain numbers) and *painting* (a 2D context). A wave theme (from
// /api/waves, validated on the server) gives `shape`, `colors` and `effects`; missing keys
// fall back to Hearth's own look below. Colours are UI theme tokens or plain colours.

/** Hearth's own look: what a wave theme gets for every key it doesn't set. */
export const DEFAULT_LOOK = {
  shape: { renderer: "mirror-bars", "live-renderer": "line", "bar-width": 2, gap: 1, radius: 1, height: 0.92, baseline: "center", smooth: 0.6, "line-width": 1.8, "center-line": "none" },
  colors: { played: "accent", "played-2": "accent-2", rest: "text-3", "rest-opacity": 0.55, glow: "accent", gradient: "brightness", cover: true },
  effects: { glow: 6, playhead: "none", "bass-pulse": 0, sparks: 0, particle: "dot", trail: 0, shimmer: 0, reflection: 0 },
};

export const RENDERERS = ["bars", "mirror-bars", "blocks", "dots", "line", "area", "ribbon"];
const PATH_RENDERERS = new Set(["line", "area", "ribbon"]);

/** A wave theme's look with every key filled in. */
export function fullLook(look = {}) {
  const out = {};
  for (const [sec, vals] of Object.entries(DEFAULT_LOOK)) out[sec] = { ...vals, ...(look[sec] || {}) };
  out.colorsSet = { ...(look.colors || {}) }; // what the wave theme itself sets
  return out;
}

// ---------- colours ----------

/** "#rgb", "#rrggbbaa", "rgb(…)", "rgba(…)", "hsl(…)", "hsla(…)" → [r, g, b, a] (0–255, a 0–1). */
export function parseColor(s) {
  if (typeof s !== "string") return null;
  s = s.trim();
  if (s.startsWith("#")) {
    let h = s.slice(1);
    if (h.length === 3 || h.length === 4) h = [...h].map((c) => c + c).join("");
    if (!/^[0-9a-f]{6}([0-9a-f]{2})?$/i.test(h)) return null;
    const n = (i) => parseInt(h.slice(i, i + 2), 16);
    return [n(0), n(2), n(4), h.length === 8 ? n(6) / 255 : 1];
  }
  const m = s.match(/^(rgba?|hsla?)\(([^)]*)\)$/i);
  if (!m) return null;
  const parts = m[2].split(/[\s,/]+/).filter(Boolean);
  if (parts.length < 3) return null;
  const num = (p, scale) => (p.endsWith("%") ? (parseFloat(p) / 100) * scale : parseFloat(p));
  const a = parts[3] !== undefined ? num(parts[3], 1) : 1;
  if (m[1].toLowerCase().startsWith("rgb")) return [num(parts[0], 255), num(parts[1], 255), num(parts[2], 255), a].map((v, i) => (i < 3 ? Math.round(Math.max(0, Math.min(255, v))) : Math.max(0, Math.min(1, v))));
  // hsl → rgb
  const hue = (((parseFloat(parts[0]) % 360) + 360) % 360) / 360, sat = num(parts[1], 1), lig = num(parts[2], 1);
  const q = lig < 0.5 ? lig * (1 + sat) : lig + sat - lig * sat, p = 2 * lig - q;
  const ch = (t) => {
    t = (t + 1) % 1;
    const v = t < 1 / 6 ? p + (q - p) * 6 * t : t < 1 / 2 ? q : t < 2 / 3 ? p + (q - p) * (2 / 3 - t) * 6 : p;
    return Math.round(v * 255);
  };
  return [ch(hue + 1 / 3), ch(hue), ch(hue - 1 / 3), Math.max(0, Math.min(1, a))];
}

export const rgba = (c, alpha = 1) => `rgba(${c[0]},${c[1]},${c[2]},${+(c[3] ?? 1) * alpha})`;
const mix = (a, b, t) => [0, 1, 2, 3].map((i) => (i < 3 ? Math.round(a[i] + (b[i] - a[i]) * t) : (a[3] ?? 1) + ((b[3] ?? 1) - (a[3] ?? 1)) * t));

/**
 * The colours to paint with. `tokens` maps token names (accent, accent-2, text, text-2, text-3,
 * line, bg, cover) to [r, g, b, a]. Per role, the first that is set wins:
 *   1. `override`: the profile's colours for this wave theme (Settings);
 *   2. a plain colour in the wave theme;
 *   3. `uiWave`: the UI theme's `[wave]` colours (only where the wave theme names a token);
 *   4. the token's value in the UI theme.
 * In Now Playing (`nowPlaying`), `accent` and `cover` mean the cover's colour unless the wave
 * theme sets `colors.cover = false`.
 */
export function resolveColors(look, tokens, { nowPlaying = false, override = {}, uiWave = {} } = {}) {
  const c = look.colors;
  const token = (name) => {
    if (nowPlaying && c.cover !== false && (name === "accent" || name === "cover")) return tokens.cover || tokens.accent;
    return tokens[name === "cover" ? "accent" : name];
  };
  const value = (v) => parseColor(v) || token(v);
  const pick = (role, fallback) => {
    if (override?.[role] != null && value(override[role])) return value(override[role]);
    if (parseColor(c[role])) return parseColor(c[role]);
    if (uiWave?.[role] != null && value(uiWave[role])) return value(uiWave[role]);
    return token(c[role]) || token(fallback) || [200, 200, 200, 1];
  };
  const opacity = override?.["rest-opacity"] ?? (look.colorsSet?.["rest-opacity"] ? c["rest-opacity"] : uiWave?.["rest-opacity"] ?? c["rest-opacity"]);
  return {
    played: pick("played", "accent"),
    played2: pick("played-2", "accent-2"),
    rest: pick("rest", "text-3"),
    restA: opacity ?? 0.55,
    glow: pick("glow", "accent"),
    line: token("line") || [128, 128, 128, 1],
    gradient: c.gradient || "brightness",
  };
}

// ---------- data ----------

/**
 * Bar heights 0..1 for `bars` bars from a track analysis (1000 loudness points, then 1000
 * brightness points). Each bar is the energy average of its points in dB, scaled between the
 * track's quiet passages (5th percentile, 8–30 dB below the top) and its loud ones (98th
 * percentile) with a curve, so verses and choruses stand apart even in loud masters.
 */
const BARS_CACHE = new WeakMap();
export function waveformBars(wf, bars) {
  const hit = BARS_CACHE.get(wf);
  if (hit && hit.bars === bars) return hit;
  const range = wf[0] >= 2 ? 60 : 30; // version 1 stored the peak over 30 dB
  const db = new Float32Array(bars), bright = new Float32Array(bars);
  for (let i = 0; i < bars; i++) {
    const a = Math.floor((i * 1000) / bars), b = Math.max(a + 1, Math.floor(((i + 1) * 1000) / bars));
    let e = 0, br = 0;
    for (let j = a; j < b; j++) { if (wf[1 + j]) e += 10 ** ((((wf[1 + j] / 255) * range - range)) / 10); br += wf[1001 + j]; }
    db[i] = e > 0 ? 10 * Math.log10(e / (b - a)) : -Infinity;
    bright[i] = br / ((b - a) * 255);
  }
  const loud = [...db].filter((d) => d > -Infinity).sort((x, y) => x - y);
  const pct = (q) => (loud.length ? loud[Math.floor((loud.length - 1) * q)] : 0);
  const top = pct(0.98);
  const floor = Math.min(top - 8, Math.max(top - 30, pct(0.05) - 1.5));
  const heights = new Float32Array(bars);
  for (let i = 0; i < bars; i++) heights[i] = db[i] === -Infinity ? 0 : Math.min(1, Math.max(0, (db[i] - floor) / (top - floor)) ** 1.7);
  const r = { bars, heights, bright };
  BARS_CACHE.set(wf, r);
  return r;
}

/** Magnitudes 0..1 per slot from a live trace (signed −1..1): the envelope. */
export function traceEnvelope(trace, slots, gain = 1) {
  const out = new Float32Array(slots);
  const n = trace?.length || 0;
  if (!n) return out;
  for (let i = 0; i < slots; i++) {
    const a = Math.floor((i * n) / slots), b = Math.max(a + 1, Math.floor(((i + 1) * n) / slots));
    let m = 0;
    for (let j = a; j < b && j < n; j++) m = Math.max(m, Math.abs(trace[j]));
    out[i] = Math.min(1, m * gain);
  }
  return out;
}

/** A pleasant made-up waveform for previews (deterministic). */
export function demoBars(bars) {
  const heights = new Float32Array(bars), bright = new Float32Array(bars);
  for (let i = 0; i < bars; i++) {
    const t = i / bars;
    const env = 0.35 + 0.45 * Math.sin(t * Math.PI) + 0.2 * Math.sin(t * 23) * Math.sin(t * 7);
    heights[i] = Math.max(0.08, Math.min(1, env + 0.12 * Math.sin(i * 1.7)));
    bright[i] = 0.5 + 0.5 * Math.sin(t * 11);
  }
  return { bars, heights, bright };
}

// ---------- geometry ----------

/**
 * Rectangles (and cells/dots) for the magnitude renderers. `values` are 0..1 per slot, slots
 * spaced `step` px from 0. Returns items {x, y, w, h, r, i} in canvas px; dots have w = h = 2r.
 */
export function magnitudeGeometry(renderer, values, { w, h, dpr = 1, shape }) {
  const bw = Math.max(1, shape["bar-width"] * dpr), gap = Math.max(0, shape.gap * dpr), step = bw + gap;
  const full = h * shape.height, mid = h / 2, center = renderer === "mirror-bars" || shape.baseline !== "bottom";
  const r = Math.min(shape.radius * dpr, bw / 2);
  const items = [];
  const n = values.length;
  for (let i = 0; i < n; i++) {
    const x = Math.round(i * step);
    if (x >= w) break;
    const v = values[i];
    if (renderer === "blocks") {
      const cell = bw, pitch = cell + Math.max(dpr, gap);
      const span = center ? full / 2 : full;
      const count = Math.max(1, Math.floor(span / pitch));
      const lit = Math.round(v * count);
      for (let k = 0; k < lit; k++) {
        if (center) {
          items.push({ x, y: mid - (k + 1) * pitch + (pitch - cell) / 2, w: bw, h: cell, r, i });
          items.push({ x, y: mid + k * pitch + (pitch - cell) / 2, w: bw, h: cell, r, i });
        } else items.push({ x, y: h - (h - full) / 2 - (k + 1) * pitch, w: bw, h: cell, r, i });
      }
    } else if (renderer === "dots") {
      const dr = bw / 2;
      if (center) {
        const off = Math.max(dr, (v * full) / 2);
        items.push({ x, y: mid - off - dr, w: bw, h: bw, r: dr, i });
        items.push({ x, y: mid + off - dr, w: bw, h: bw, r: dr, i });
      } else items.push({ x, y: h - (h - full) / 2 - Math.max(bw, v * full), w: bw, h: bw, r: dr, i });
    } else {
      const bh = Math.max(2 * dpr, v * full);
      const y = center ? mid - bh / 2 : h - (h - full) / 2 - bh;
      items.push({ x, y, w: bw, h: bh, r: Math.min(r, bh / 2), i });
    }
  }
  return { items, step, slots: Math.max(1, Math.floor(w / step)) };
}

/** Slots that fit for a magnitude renderer. */
export function slotCount(w, dpr, shape) {
  return Math.max(1, Math.floor(w / Math.max(1, (shape["bar-width"] + shape.gap) * dpr)));
}

/**
 * Points for the path renderers. Live: the trace itself (signed). Waveform: the envelope's
 * upper edge (and, around the centre, its mirror for `lower`). Returns {upper, lower?} as
 * arrays of [x, y] in canvas px.
 */
export function pathGeometry(source, values, { w, h, shape }) {
  const mid = h / 2, amp = (h * shape.height) / 2, n = values.length;
  const bottom = shape.baseline === "bottom";
  const xs = (i) => (n === 1 ? 0 : (i / (n - 1)) * w);
  if (source === "live") {
    return { upper: Array.from(values, (v, i) => [xs(i), mid - Math.max(-1, Math.min(1, v)) * amp]) };
  }
  if (bottom) {
    const base = h - (h - h * shape.height) / 2;
    return { upper: Array.from(values, (v, i) => [xs(i), base - v * h * shape.height]), base };
  }
  return { upper: Array.from(values, (v, i) => [xs(i), mid - v * amp]), lower: Array.from(values, (v, i) => [xs(i), mid + v * amp]) };
}

// ---------- music effects ----------

/** Bass and overall level 0..1 from a spectrum frame (band levels in dB, low to high). */
export function musicLevels(bands, rmsDb) {
  if (!bands?.length) return { bass: 0, level: 0 };
  const lows = Math.max(1, Math.round(bands.length / 10));
  let b = 0;
  for (let i = 0; i < lows; i++) b += bands[i];
  const norm = (db, lo, hi) => Math.max(0, Math.min(1, (db - lo) / (hi - lo)));
  let level;
  if (Number.isFinite(rmsDb)) level = norm(rmsDb, -45, -8);
  else { let a = 0; for (const v of bands) a += v; level = norm(a / bands.length, -70, -20); }
  return { bass: norm(b / lows, -55, -10), level };
}

/** Per-place effect state (keep one per canvas). */
export function createFx() {
  return { bass: 0, level: 0, avg: 0, cool: 0, sparks: [], trails: [], t: 0, activity: 0, seed: 12345 };
}

/** Whether a look has effects that move with the music (they need the spectrum stream). */
export const needsMusic = (look) => (look.effects["bass-pulse"] || 0) > 0 || (look.effects.sparks || 0) > 0;
/** Whether a look animates at all (redraw every frame, not ~10× a second). */
export const animates = (look) => needsMusic(look) || (look.effects.shimmer || 0) > 0 || (look.effects.trail || 0) > 0;

const rand = (st) => { st.seed = (st.seed * 1103515245 + 12345) & 0x7fffffff; return st.seed / 0x7fffffff; };

/**
 * Advance a place's effects by `dt` seconds. `input`: {bass, level (0..1), fresh (audio
 * arriving), frac, w, h, dpr, trace (live)}. `opts`: {reduced: no motion at all, light: fewer
 * particles and shorter trails (touch devices)}.
 */
export function stepFx(st, look, input, { reduced = false, light = false } = {}) {
  const fx = look.effects, dt = Math.max(0, Math.min(0.1, input.dt || 0));
  st.activity += ((input.fresh ? 1 : 0) - st.activity) * Math.min(1, dt * (input.fresh ? 8 : 1.5));
  st.reduced = reduced;
  st.light = light;
  if (reduced) { st.bass = 0; st.sparks.length = 0; st.trails.length = 0; return st; }
  const bass = input.fresh ? input.bass || 0 : 0, level = input.fresh ? input.level || 0 : 0;
  st.bass += (bass - st.bass) * Math.min(1, dt * (bass > st.bass ? 14 : 4));
  st.level = level;
  st.t += dt;
  // sparks: thrown off where the music jumps (level well above its recent average)
  st.cool -= dt;
  const rise = level - st.avg;
  st.avg += (level - st.avg) * Math.min(1, dt * 2.5);
  const { w = 0, h = 0, dpr = 1 } = input;
  if ((fx.sparks || 0) > 0 && rise > 0.1 && st.cool <= 0 && w > 0) {
    st.cool = 0.12;
    const n = Math.max(1, Math.round(fx.sparks * (light ? 4 : 10) * Math.min(2, rise * 6)));
    const x = (input.frac || 0) * w, y = h / 2;
    for (let i = 0; i < n; i++) {
      st.sparks.push({ x, y, vx: (rand(st) - 0.5) * 140 * dpr, vy: -(40 + rand(st) * 120) * dpr, life: 0.6 + rand(st) * 0.6, max: 1.2, size: (1 + rand(st) * 1.6) * dpr });
    }
  }
  const cap = light ? 40 : 120;
  if (st.sparks.length > cap) st.sparks.splice(0, st.sparks.length - cap);
  for (const p of st.sparks) { p.x += p.vx * dt; p.y += p.vy * dt; p.vy += 220 * dpr * dt; p.life -= dt; }
  st.sparks = st.sparks.filter((p) => p.life > 0 && p.y < h + 10 * dpr);
  // trails: earlier live traces that fade out behind the current one
  const keep = Math.round((fx.trail || 0) * (light ? 3 : 8));
  if (keep && input.trace?.length) {
    st.trails.push(Float32Array.from(input.trace));
    while (st.trails.length > keep) st.trails.shift();
  } else st.trails.length = 0;
  return st;
}

// ---------- painting ----------

/** A path through the points: straight segments, or (smooth > 0) curves through the
 *  midpoints, as the live wave has always been drawn. */
function smoothPath(ctx, pts, smooth, move = true) {
  if (!pts.length) return;
  let [x0, y0] = pts[0];
  if (move) ctx.moveTo(x0, y0); else ctx.lineTo(x0, y0);
  for (let i = 1; i < pts.length; i++) {
    const [x1, y1] = pts[i];
    if (smooth > 0) ctx.quadraticCurveTo(x0, y0, (x0 + x1) / 2, (y0 + y1) / 2);
    else ctx.lineTo(x1, y1);
    x0 = x1; y0 = y1;
  }
  ctx.lineTo(x0, y0);
}

function rect(ctx, it) {
  if (it.r > 0 && ctx.roundRect) { ctx.beginPath(); ctx.roundRect(it.x, it.y, it.w, it.h, it.r); ctx.fill(); }
  else ctx.fillRect(it.x, it.y, it.w, it.h);
}

/**
 * Draw one frame.
 * - `size`: {w, h, dpr} in canvas px.
 * - `data`: {source: "waveform" | "live", bars(n) → {heights, bright}, trace (signed), gain}.
 * - `frac`: the played share (0..1); `look`: fullLook(); `col`: resolveColors().
 * - `st`: the place's effect state (createFx/stepFx), or null for no effects (previews).
 * Returns what was drawn ({renderer, items}), for tests.
 */
export function paintWave(ctx, size, data, frac, look, col, st = null) {
  const { w, h: fullH, dpr = 1 } = size;
  const shape = look.shape, fx = look.effects;
  ctx.clearRect(0, 0, w, fullH);
  // a reflection below bottom-aligned waves takes the lower part of the canvas
  const reflect = (fx.reflection || 0) > 0 && shape.baseline === "bottom" && st ? fx.reflection : 0;
  const h = reflect ? Math.round(fullH * 0.72) : fullH;
  // the live wave fades out when nothing arrives (paused): no stray flat line
  const fade = data.source === "live" && st ? 0.25 + 0.75 * st.activity : 1;
  if (fade < 1) ctx.globalAlpha = fade;
  // effects that move (none with "reduce motion")
  const moving = !!st && !st.reduced;
  // bass pulse: the wave swells with the bass
  const pulse = moving && (fx["bass-pulse"] || 0) > 0 ? 1 + fx["bass-pulse"] * st.bass * 0.6 : 1;
  const renderer = data.source === "live" ? shape["live-renderer"] || shape.renderer : shape.renderer;
  const split = Math.round(frac * w);
  const mid = h / 2;
  // glow is a blur, costly where the GPU is weak: touch devices get a small one
  const glow = Math.min(fx.glow || 0, st?.light ? 3 : 20) * dpr;
  // the line behind the wave
  const cl = shape["center-line"];
  if (cl === "full" || (cl === "played" && split > 0)) {
    ctx.fillStyle = rgba(col.rest, cl === "full" ? 0.6 : 0.35);
    ctx.fillRect(0, Math.round(mid - dpr / 2), cl === "full" ? w : split, Math.max(1, dpr));
  }
  let drawn;
  if (PATH_RENDERERS.has(renderer)) {
    // values: the live trace, or the waveform's envelope at ~3 px spacing
    let values;
    if (data.source === "live") values = data.trace ? Array.from(data.trace, (v) => v * (data.gain || 1) * pulse) : [0, 0];
    else values = Array.from(data.bars(Math.max(2, Math.floor(w / (3 * dpr)))).heights, (v) => Math.min(1 / shape.height, v * pulse));
    const g = pathGeometry(data.source === "live" ? "live" : "waveform", values, { w, h, shape });
    const outline = (pts) => { ctx.beginPath(); smoothPath(ctx, pts, shape.smooth); };
    const region = () => {
      ctx.beginPath();
      if (g.lower) { smoothPath(ctx, g.upper, shape.smooth); smoothPath(ctx, [...g.lower].reverse(), shape.smooth, false); }
      else { smoothPath(ctx, g.upper, shape.smooth); const base = g.base ?? mid; ctx.lineTo(w, base); ctx.lineTo(0, base); }
      ctx.closePath();
    };
    const lw = shape["line-width"] * dpr;
    const paint = (played) => {
      const c = played ? col.played : col.rest, a = played ? 1 : col.restA;
      let fill = rgba(c, a * (renderer === "line" ? 0 : renderer === "ribbon" ? 0.45 : 0.85));
      if (played && col.gradient === "vertical") {
        const gr = ctx.createLinearGradient(0, 0, 0, h);
        gr.addColorStop(0, rgba(col.played2, 0.9)); gr.addColorStop(0.5, rgba(col.played, 0.85)); gr.addColorStop(1, rgba(col.played2, 0.9));
        fill = gr;
      } else if (played && col.gradient === "horizontal" && split > 0) {
        const gr = ctx.createLinearGradient(0, 0, split, 0);
        gr.addColorStop(0, rgba(col.played, 0.85)); gr.addColorStop(1, rgba(col.played2, 0.85));
        fill = gr;
      } else if (played && renderer === "line" && data.source === "live") {
        const gr = ctx.createLinearGradient(0, 0, 0, h); // the soft fill under Hearth's live line
        gr.addColorStop(0, rgba(c, 0.28)); gr.addColorStop(0.5, rgba(c, 0.04)); gr.addColorStop(1, rgba(c, 0.28));
        fill = gr;
      }
      if (renderer !== "line" || (played && data.source === "live")) {
        region(); ctx.fillStyle = fill; ctx.fill();
      }
      if (renderer !== "area") {
        ctx.strokeStyle = rgba(c, a);
        ctx.lineWidth = played ? lw : Math.max(dpr, lw * 0.8);
        if (played && glow) { ctx.shadowColor = rgba(col.glow, 0.7); ctx.shadowBlur = glow; }
        outline(g.upper); ctx.stroke();
        if (g.lower) { outline(g.lower); ctx.stroke(); }
        if (renderer === "ribbon" && !g.lower) { outline(g.upper.map(([x, y]) => [x, 2 * mid - y])); ctx.stroke(); }
        ctx.shadowBlur = 0;
      }
    };
    ctx.lineJoin = ctx.lineCap = "round";
    if (st?.trails.length && data.source === "live") {
      // older traces first, fainter
      st.trails.forEach((tr, k) => {
        const pts = pathGeometry("live", Array.from(tr, (v) => v * (data.gain || 1)), { w, h, shape }).upper;
        ctx.strokeStyle = rgba(col.played, ((k + 1) / (st.trails.length + 1)) * 0.35);
        ctx.lineWidth = Math.max(dpr, lw * 0.7);
        outline(pts); ctx.stroke();
      });
    }
    ctx.save(); ctx.beginPath(); ctx.rect(0, 0, split, h); ctx.clip(); paint(true); ctx.restore();
    if (split < w) { ctx.save(); ctx.beginPath(); ctx.rect(split, 0, w - split, h); ctx.clip(); paint(false); ctx.restore(); }
    drawn = { renderer, points: g.upper.length };
  } else {
    const slots = slotCount(w, dpr, shape);
    const base = data.source === "live" ? { heights: traceEnvelope(data.trace, slots, data.gain || 1), bright: null } : data.bars(slots);
    const src = pulse === 1 ? base : { heights: Float32Array.from(base.heights, (v) => Math.min(1 / shape.height, v * pulse)), bright: base.bright };
    const geo = magnitudeGeometry(renderer, src.heights, { w, h, dpr, shape });
    const vert = col.gradient === "vertical" ? (() => {
      const gr = ctx.createLinearGradient(0, 0, 0, h);
      gr.addColorStop(0, rgba(col.played2)); gr.addColorStop(0.5, rgba(col.played)); gr.addColorStop(1, rgba(col.played2));
      return gr;
    })() : null;
    let glowing = false;
    for (const it of geo.items) {
      const played = it.x + it.w / 2 <= split;
      if (played) {
        const t = col.gradient === "brightness" ? (src.bright ? src.bright[it.i] * 0.6 : src.heights[it.i] * 0.5)
          : col.gradient === "horizontal" ? (split ? it.x / split : 0) : 0;
        ctx.fillStyle = vert || rgba(mix(col.played, col.played2, t));
        if (glow && !glowing) { ctx.shadowColor = rgba(col.glow, 0.6); ctx.shadowBlur = glow; glowing = true; }
      } else {
        if (glowing) { ctx.shadowBlur = 0; glowing = false; }
        const b = src.bright ? 0.7 + 0.3 * src.bright[it.i] : 1;
        ctx.fillStyle = rgba(col.rest, col.restA * b);
      }
      if (renderer === "dots") { ctx.beginPath(); ctx.arc?.(it.x + it.r, it.y + it.r, it.r, 0, Math.PI * 2); ctx.fill(); }
      else rect(ctx, it);
    }
    ctx.shadowBlur = 0;
    drawn = { renderer, items: geo.items.length };
  }
  // playhead
  if (fx.playhead && fx.playhead !== "none" && frac > 0 && frac < 1) {
    if (fx.playhead === "line") { ctx.fillStyle = rgba(col.played); ctx.fillRect(split - dpr, 0, 2 * dpr, h); }
    else if (fx.playhead === "dot") { ctx.fillStyle = rgba(col.played); ctx.beginPath(); ctx.arc?.(split, mid, 3.5 * dpr, 0, Math.PI * 2); ctx.fill(); }
    else {
      const gr = ctx.createLinearGradient(split - 8 * dpr, 0, split + 8 * dpr, 0);
      gr.addColorStop(0, rgba(col.glow, 0)); gr.addColorStop(0.5, rgba(col.glow, 0.55)); gr.addColorStop(1, rgba(col.glow, 0));
      ctx.fillStyle = gr; ctx.fillRect(split - 8 * dpr, 0, 16 * dpr, h);
    }
  }
  // shimmer: a light sweep along the played part (only over what is drawn there)
  if (moving && (fx.shimmer || 0) > 0 && split > 0) {
    const band = Math.max(30 * dpr, w * 0.12);
    const x = ((st.t * w * 0.3) % (split + 2 * band)) - band;
    ctx.save();
    ctx.beginPath(); ctx.rect(0, 0, split, h); ctx.clip();
    ctx.globalCompositeOperation = "source-atop";
    const gr = ctx.createLinearGradient(x, 0, x + band, 0);
    gr.addColorStop(0, "rgba(255,255,255,0)"); gr.addColorStop(0.5, `rgba(255,255,255,${0.55 * fx.shimmer})`); gr.addColorStop(1, "rgba(255,255,255,0)");
    ctx.fillStyle = gr; ctx.fillRect(x, 0, band, h);
    ctx.restore();
  }
  ctx.globalAlpha = 1;
  // reflection: the wave mirrored below its baseline, fading out
  if (reflect && ctx.canvas && ctx.drawImage) {
    const rh = fullH - h;
    ctx.save();
    ctx.beginPath(); ctx.rect(0, h, w, rh); ctx.clip();
    ctx.globalAlpha = Math.min(1, reflect * 0.9);
    ctx.translate(0, 2 * h); ctx.scale(1, -1);
    ctx.drawImage(ctx.canvas, 0, h - rh, w, rh, 0, h - rh, w, rh);
    ctx.restore();
    ctx.save();
    ctx.globalCompositeOperation = "destination-out";
    const gr = ctx.createLinearGradient(0, h, 0, fullH);
    gr.addColorStop(0, "rgba(0,0,0,0.2)"); gr.addColorStop(1, "rgba(0,0,0,1)");
    ctx.fillStyle = gr; ctx.fillRect(0, h, w, rh);
    ctx.restore();
  }
  // sparks
  if (st?.sparks.length) {
    const shapeOf = fx.particle || "dot";
    for (const p of st.sparks) {
      ctx.fillStyle = rgba(col.glow, Math.max(0, Math.min(1, p.life / 0.6)));
      if (shapeOf === "sprite" && data.sprite?.complete && ctx.drawImage) {
        ctx.globalAlpha = Math.max(0, Math.min(1, p.life / 0.6));
        ctx.drawImage(data.sprite, p.x - p.size * 2, p.y - p.size * 2, p.size * 4, p.size * 4);
        ctx.globalAlpha = 1;
      } else if (shapeOf === "star") {
        const r = p.size * 2;
        ctx.beginPath();
        ctx.moveTo(p.x, p.y - r); ctx.lineTo(p.x + r * 0.3, p.y - r * 0.3); ctx.lineTo(p.x + r, p.y); ctx.lineTo(p.x + r * 0.3, p.y + r * 0.3);
        ctx.lineTo(p.x, p.y + r); ctx.lineTo(p.x - r * 0.3, p.y + r * 0.3); ctx.lineTo(p.x - r, p.y); ctx.lineTo(p.x - r * 0.3, p.y - r * 0.3);
        ctx.closePath(); ctx.fill();
      } else { ctx.beginPath(); ctx.arc?.(p.x, p.y, p.size, 0, Math.PI * 2); ctx.fill(); }
    }
    drawn.sparks = st.sparks.length;
  }
  drawn.pulse = pulse;
  return drawn;
}

/** Resize a canvas to its CSS size × device pixel ratio; returns {w, h, dpr} or null. */
export function fitCanvas(canvas, dpr = (typeof window !== "undefined" && window.devicePixelRatio) || 1) {
  const w = Math.max(1, Math.round(canvas.clientWidth * dpr)), h = Math.max(1, Math.round(canvas.clientHeight * dpr));
  if (canvas.width !== w) canvas.width = w;
  if (canvas.height !== h) canvas.height = h;
  return { w, h, dpr };
}
