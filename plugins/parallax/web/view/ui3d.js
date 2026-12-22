// Text, buttons and the shared 3D pieces of the parallax scenes (CONTRACTS.md, "view/ui3d.js").
// Lengths are centimetres (origin at the screen's centre, the screen is z = 0, the scene z < 0).
// Everything that needs three takes it as an argument, so tests can run in Node; the pure
// helpers (text wrapping, hues, damping) come first.

// ---------- pure helpers ----------

export const clamp = (x, a, b) => (x < a ? a : x > b ? b : x);
/** Frame-rate independent easing of `x` towards `target` (rate in 1/s). */
export const damp = (x, target, rate, dt) => x + (target - x) * (1 - Math.exp(-rate * dt));

/**
 * Greedy word wrap into at most `maxLines` lines no wider than `maxWidth` (in the units of
 * `measure(text)`). A word that doesn't fit a line on its own is broken by characters. What
 * doesn't fit the last line is cut with an ellipsis.
 */
export function wrapText(measure, text, maxWidth, maxLines = 1) {
  const words = String(text ?? "").trim().split(/\s+/).filter(Boolean);
  if (!words.length) return [];
  const fits = (s) => measure(s) <= maxWidth;
  const lines = [];
  let line = "";
  let i = 0;
  while (i < words.length) {
    const w = words[i];
    const next = line ? `${line} ${w}` : w;
    if (fits(next)) { line = next; i++; continue; }
    if (!line) {
      // one word wider than the line: break it by characters
      let k = 1;
      while (k < w.length && fits(w.slice(0, k + 1))) k++;
      lines.push(w.slice(0, k));
      words[i] = w.slice(k);
    } else {
      lines.push(line);
      line = "";
    }
    if (lines.length === maxLines) break;
  }
  if (line && lines.length < maxLines) lines.push(line);
  if (i < words.length && lines.length) {
    // more text than lines: the last line takes what's left and ends in an ellipsis
    const last = lines.length - 1;
    let t = `${lines[last]} ${words.slice(i).join(" ")}`;
    while (t && !fits(`${t.trimEnd()}…`)) t = t.slice(0, -1);
    lines[last] = `${t.trimEnd()}…`;
  }
  return lines;
}

/** A stable hue (0–359) for a string, for placeholder covers. */
export function hueOf(s) {
  let h = 2166136261;
  for (const ch of String(s ?? "")) { h ^= ch.codePointAt(0); h = Math.imul(h, 16777619); }
  return ((h >>> 0) % 360);
}

/** The first letter or digit of a title, upper case ("♪" when there is none). */
export function initialOf(s) {
  const m = String(s ?? "").match(/[\p{L}\p{N}]/u);
  return m ? m[0].toLocaleUpperCase() : "♪";
}

/** The action a button with this icon triggers. */
export const ICON_ACTIONS = { play: "play_pause", pause: "play_pause", next: "next", prev: "previous", camera: "camera", scene: "scene", calibrate: "calibrate" };

/**
 * Text resolution: canvas pixels per cm so text stays sharp at the device pixel ratio (capped
 * at 2), with headroom for a head that comes closer, and canvases no wider than 2048 px.
 */
export function pxPerCm(screen, widestCm = 0, win = globalThis) {
  const dpr = Math.min(2, win?.devicePixelRatio || 1);
  const hPx = win?.innerHeight || 900;
  let p = clamp((hPx * dpr) / Math.max(1, screen.heightCm) * 1.25, 12, 160);
  if (widestCm > 0) p = Math.min(p, 2040 / widestCm);
  return p;
}

/** The fonts from Hearth's CSS (`--font-heading`, `--font`), else sans-serif. */
export function fonts(doc = globalThis.document) {
  let body = "", heading = "";
  try {
    const cs = doc && globalThis.getComputedStyle ? globalThis.getComputedStyle(doc.documentElement) : null;
    body = cs?.getPropertyValue("--font")?.trim() || "";
    heading = cs?.getPropertyValue("--font-heading")?.trim() || "";
  } catch { /* no CSS here */ }
  body = body || "system-ui, -apple-system, 'Segoe UI', Roboto, sans-serif";
  return { body, heading: heading || body };
}

// ---------- canvases ----------

/** A canvas: a DOM one when there is a document, else an OffscreenCanvas, else null. */
export function makeCanvas(w, h) {
  w = Math.max(1, Math.ceil(w)); h = Math.max(1, Math.ceil(h));
  const d = globalThis.document;
  if (d?.createElement) { const c = d.createElement("canvas"); c.width = w; c.height = h; return c; }
  if (typeof OffscreenCanvas !== "undefined") return new OffscreenCanvas(w, h);
  return null;
}

let scratch = null;
function measurer(font) {
  if (!scratch) scratch = makeCanvas(8, 8)?.getContext("2d") || null;
  if (!scratch) return (s) => s.length * 0.55 * (parseFloat(font.match(/(\d+(?:\.\d+)?)px/)?.[1]) || 16);
  scratch.font = font;
  return (s) => scratch.measureText(s).width;
}

function canvasTexture(THREE, canvas, srgb = true) {
  const t = new THREE.CanvasTexture(canvas);
  if (srgb) t.colorSpace = THREE.SRGBColorSpace;
  t.anisotropy = 4;
  return t;
}

/**
 * Text on a canvas texture. Glyphs are drawn in `color` (white by default: tint them with the
 * material's colour). `userData` says how big it came out: `{ lines, widthPx, heightPx, pad,
 * size, lineHeight }`.
 */
export function textTexture(THREE, text, { font = "sans-serif", size = 48, weight = 400, color = "#fff", maxWidthPx = 1024, lines = 1, lineHeight = 1.2, letterSpacing = 0, shadow = false } = {}) {
  size = Math.max(4, Math.round(size));
  const spec = `${weight} ${size}px ${font}`;
  const measure = measurer(spec);
  const ls = letterSpacing * size;
  const m = ls ? (s) => measure(s) + ls * s.length : measure;
  const pad = Math.ceil(size * (shadow ? 0.3 : 0.15));
  const rows = wrapText(m, text, Math.max(size, maxWidthPx - 2 * pad), lines);
  const widest = rows.reduce((a, r) => Math.max(a, m(r)), 0);
  const widthPx = Math.ceil(Math.min(maxWidthPx, widest + 2 * pad)) || 1;
  const heightPx = Math.ceil(Math.max(1, rows.length) * size * lineHeight + 2 * pad);
  const canvas = makeCanvas(widthPx, heightPx);
  const g = canvas?.getContext("2d");
  if (g) {
    g.clearRect(0, 0, widthPx, heightPx);
    g.font = spec;
    g.fillStyle = color;
    g.textBaseline = "top";
    if (ls && "letterSpacing" in g) g.letterSpacing = `${ls}px`;
    // like .np-info's text-shadow: keeps text readable over a busy scene (dark themes)
    if (shadow) { g.shadowColor = "rgba(0,0,0,.55)"; g.shadowBlur = size * 0.22; g.shadowOffsetY = size * 0.04; }
    rows.forEach((r, i) => g.fillText(r, pad, pad + i * size * lineHeight + ((lineHeight - 1) * size) / 2));
  }
  const tex = canvasTexture(THREE, canvas || { width: 1, height: 1 });
  tex.userData = { lines: rows.length, widthPx, heightPx, pad, size, lineHeight, text: rows.join("\n") };
  return tex;
}

/** A square placeholder cover: a gradient on the title's hue with its initial. */
export function placeholderTexture(THREE, title, size = 256) {
  const c = makeCanvas(size, size);
  const g = c?.getContext("2d");
  if (g) {
    const h = hueOf(title);
    const grad = g.createLinearGradient(0, 0, size, size);
    grad.addColorStop(0, `hsl(${h} 45% 38%)`);
    grad.addColorStop(1, `hsl(${(h + 40) % 360} 50% 18%)`);
    g.fillStyle = grad;
    g.fillRect(0, 0, size, size);
    g.fillStyle = "rgba(255,255,255,.85)";
    g.font = `800 ${Math.round(size * 0.42)}px system-ui, sans-serif`;
    g.textAlign = "center";
    g.textBaseline = "middle";
    g.fillText(initialOf(title), size / 2, size / 2 + size * 0.02);
  }
  return canvasTexture(THREE, c || { width: 1, height: 1 });
}

/**
 * A blurred, saturated copy of a texture's picture on a small canvas, for back walls. Null
 * when the texture has no drawable picture (yet). `veil`: a CSS colour painted over it.
 */
export function blurredTexture(THREE, src, size = 128, veil = null) {
  const img = src?.image;
  const w = img?.naturalWidth || img?.videoWidth || img?.width;
  if (!w) return null;
  const c = makeCanvas(size, size), small = makeCanvas(20, 20);
  const g = c?.getContext("2d"), gs = small?.getContext("2d");
  if (!g || !gs || typeof g.drawImage !== "function") return null;
  try {
    // down to 20 px and back up is a cheap blur everywhere; ctx.filter adds a real one
    gs.imageSmoothingEnabled = true;
    gs.drawImage(img, 0, 0, 20, 20);
    g.imageSmoothingEnabled = true;
    if ("imageSmoothingQuality" in g) g.imageSmoothingQuality = "high";
    if ("filter" in g) g.filter = `blur(${Math.round(size / 18)}px) saturate(1.4)`;
    const m = size * 0.12;
    g.drawImage(small, -m, -m, size + 2 * m, size + 2 * m);
    if ("filter" in g) g.filter = "none";
    // a light theme washes the picture out, so dark text stays readable over it
    if (veil) { g.fillStyle = veil; g.fillRect(0, 0, size, size); }
  } catch { return null; }
  return canvasTexture(THREE, c);
}

/** A vinyl record: black with grooves, track gaps and a rim. */
export function recordTexture(THREE, size = 512) {
  const c = makeCanvas(size, size);
  const g = c?.getContext("2d");
  if (g) {
    const r0 = size / 2;
    g.fillStyle = "#0b0b0d";
    g.beginPath(); g.arc(r0, r0, r0, 0, Math.PI * 2); g.fill();
    let seed = 7;
    const rnd = () => ((seed = (seed * 16807) % 2147483647) / 2147483647);
    const gaps = [0.52, 0.63, 0.74, 0.86];
    for (let r = r0 * 0.36; r < r0 * 0.97; r += 1.6) {
      const f = r / r0;
      const gap = gaps.some((x) => Math.abs(f - x) < 0.008);
      g.strokeStyle = gap ? "rgba(0,0,0,.9)" : `rgba(255,255,255,${0.025 + rnd() * 0.05})`;
      g.lineWidth = gap ? 2.2 : 0.9;
      g.beginPath(); g.arc(r0, r0, r, 0, Math.PI * 2); g.stroke();
    }
    g.strokeStyle = "rgba(255,255,255,.16)";
    g.lineWidth = 2;
    g.beginPath(); g.arc(r0, r0, r0 - 2, 0, Math.PI * 2); g.stroke();
  }
  return canvasTexture(THREE, c || { width: 1, height: 1 });
}

/** The record's sheen: two soft wedges of light that stay put while the record turns. */
export function sheenTexture(THREE, size = 256) {
  const c = makeCanvas(size, size);
  const g = c?.getContext("2d");
  if (g) {
    const r0 = size / 2;
    for (const a of [-0.9, Math.PI - 0.9]) {
      const grad = g.createRadialGradient(r0, r0, r0 * 0.35, r0, r0, r0);
      grad.addColorStop(0, "rgba(255,255,255,0)");
      grad.addColorStop(0.5, "rgba(255,255,255,.10)");
      grad.addColorStop(1, "rgba(255,255,255,.02)");
      g.fillStyle = grad;
      g.beginPath(); g.moveTo(r0, r0); g.arc(r0, r0, r0 * 0.98, a, a + 0.55); g.closePath(); g.fill();
    }
  }
  return canvasTexture(THREE, c || { width: 1, height: 1 });
}

/** One grid cell for walls: a mid-grey tile with a light line on two edges (repeat it). */
export function gridTexture(THREE, size = 128) {
  const c = makeCanvas(size, size);
  const g = c?.getContext("2d");
  if (g) {
    g.fillStyle = "#7a7a7a"; g.fillRect(0, 0, size, size);
    g.fillStyle = "#d8d8d8"; g.fillRect(0, 0, size, 2); g.fillRect(0, 0, 2, size);
  }
  const t = canvasTexture(THREE, c || { width: 1, height: 1 });
  t.wrapS = t.wrapT = THREE.RepeatWrapping;
  t.anisotropy = 8;
  return t;
}

/** A round soft spot (glows, dust). */
export function glowTexture(THREE, size = 128) {
  const c = makeCanvas(size, size);
  const g = c?.getContext("2d");
  if (g) {
    const r0 = size / 2;
    const grad = g.createRadialGradient(r0, r0, 0, r0, r0, r0);
    grad.addColorStop(0, "rgba(255,255,255,1)");
    grad.addColorStop(0.35, "rgba(255,255,255,.45)");
    grad.addColorStop(1, "rgba(255,255,255,0)");
    g.fillStyle = grad; g.fillRect(0, 0, size, size);
  }
  return canvasTexture(THREE, c || { width: 1, height: 1 });
}

// ---------- colours ----------

const colorCache = new Map();
/** A CSS colour string (any syntax the browser knows) → THREE.Color, or the fallback. */
export function cssToColor(THREE, css, fallback = "#ffffff", out = new THREE.Color()) {
  const s = String(css ?? "").trim();
  if (!s) return out.set(fallback);
  if (colorCache.has(s)) return out.setHex(colorCache.get(s), THREE.SRGBColorSpace);
  let hex = null;
  if (/^#[0-9a-f]{3}([0-9a-f]{3})?$/i.test(s)) hex = new THREE.Color().setStyle(s).getHex();
  else {
    // let the browser parse it (oklch, color-mix, …) by painting a pixel
    try {
      const g = makeCanvas(1, 1)?.getContext("2d", { willReadFrequently: true });
      if (g?.getImageData) {
        g.fillStyle = "#000"; g.fillStyle = s; g.fillRect(0, 0, 1, 1);
        const d = g.getImageData(0, 0, 1, 1).data;
        if (d && d.length >= 3 && typeof d[0] === "number") hex = (d[0] << 16) | (d[1] << 8) | d[2];
      }
    } catch { /* fall through */ }
    if (hex == null && /^(rgb|hsl)a?\(/i.test(s)) { try { hex = new THREE.Color().setStyle(s).getHex(); } catch { /* bad */ } }
  }
  if (hex == null) return out.set(fallback);
  colorCache.set(s, hex);
  return out.setHex(hex, THREE.SRGBColorSpace);
}

/** The scene palette from `setColors(colors)` (P14) as THREE colours. */
export function palette(THREE, colors = {}) {
  const C = (v, f) => cssToColor(THREE, v, f);
  const bg = C(colors.bg, "#101014");
  const p = {
    accent: C(colors.accent, "#7aa2ff"), accent2: C(colors.accent2 || colors.accent, "#b08cff"),
    text: C(colors.text, "#ffffff"), text2: C(colors.text2, "#c8c8d0"), bg,
    light: bg.getHSL({ h: 0, s: 0, l: 0 }).l > 0.55, fromCover: !!colors.fromCover,
  };
  // the room keeps to the dark side for a dark theme, the light side for a light one
  return p;
}

// ---------- disposal ----------

/** Collects geometries, materials and textures to free them in one go. */
export function createBin() {
  const items = new Set();
  return {
    add(x) { if (x) items.add(x); return x; },
    drop(x) { if (x && items.delete(x)) x.dispose?.(); },
    dispose() { for (const x of items) { try { x.dispose?.(); } catch { /* gone */ } } items.clear(); },
    get size() { return items.size; },
  };
}

const noRaycast = () => {};
/** Makes a decoration invisible to raycasting (so a hit lands on its button or sleeve). */
export const decor = (obj) => { obj.raycast = noRaycast; return obj; };

// ---------- text planes ----------

/**
 * A text plane anchored at its top-left: `group` sits where the first line's top-left corner
 * should be. `set(text, opts, lineCm, ppc)` redraws it; it returns the height in cm.
 */
export function createTextPlane(THREE, bin, geo) {
  const group = new THREE.Group();
  const mat = bin.add(new THREE.MeshBasicMaterial({ transparent: true, depthWrite: false, toneMapped: false, opacity: 1 }));
  const mesh = decor(new THREE.Mesh(geo, mat));
  mesh.visible = false;
  mesh.renderOrder = 2;
  group.add(mesh);
  let tex = null, key = "";
  const self = {
    group, mesh, mat, heightCm: 0, widthCm: 0, lines: 0,
    set(text, opts, lineCm, ppc) {
      const k = `${text}|${JSON.stringify(opts)}|${lineCm.toFixed(3)}|${ppc.toFixed(2)}`;
      if (k === key) return self.heightCm;
      key = k;
      if (tex) { bin.drop(tex); tex = null; }
      if (!text) { mesh.visible = false; self.heightCm = 0; self.widthCm = 0; self.lines = 0; return 0; }
      const lh = opts.lineHeight || 1.2;
      tex = bin.add(textTexture(THREE, text, { ...opts, size: (lineCm * ppc) / lh, maxWidthPx: (opts.maxWidthCm || 20) * ppc }));
      const u = tex.userData;
      const cmPerPx = lineCm / (u.size * lh);
      mat.map = tex; mat.needsUpdate = true;
      mesh.scale.set(u.widthPx * cmPerPx, u.heightPx * cmPerPx, 1);
      mesh.position.set(-u.pad * cmPerPx, u.pad * cmPerPx, 0);
      mesh.visible = true;
      self.lines = u.lines;
      self.heightCm = u.lines * lineCm;
      self.widthCm = (u.widthPx - 2 * u.pad) * cmPerPx;
      return self.heightCm;
    },
    setColor(c, opacity = 1) { mat.color.copy(c); mat.opacity = opacity; },
  };
  return self;
}

/** A unit plane whose origin is its top-left corner (for text). */
export function topLeftPlane(THREE) {
  const g = new THREE.PlaneGeometry(1, 1);
  g.translate(0.5, -0.5, 0);
  return g;
}

// ---------- buttons ----------

function drawIcon(g, name, s) {
  g.clearRect(0, 0, s, s);
  g.fillStyle = "#fff"; g.strokeStyle = "#fff";
  g.lineJoin = "round"; g.lineCap = "round";
  const u = s / 24; // a 24-unit grid, like an SVG icon
  const P = (pts) => { g.beginPath(); pts.forEach(([x, y], i) => (i ? g.lineTo(x * u, y * u) : g.moveTo(x * u, y * u))); g.closePath(); g.fill(); };
  const R = (x, y, w, h) => g.fillRect(x * u, y * u, w * u, h * u);
  g.lineWidth = 1.8 * u;
  switch (name) {
    case "play": P([[8, 5], [19, 12], [8, 19]]); break;
    case "pause": R(6.5, 5, 4, 14); R(13.5, 5, 4, 14); break;
    case "next": P([[5, 5], [15, 12], [5, 19]]); R(16, 5, 3, 14); break;
    case "prev": P([[19, 5], [9, 12], [19, 19]]); R(5, 5, 3, 14); break;
    case "camera":
      g.beginPath(); g.roundRect ? g.roundRect(3 * u, 7 * u, 13 * u, 10 * u, 2 * u) : g.rect(3 * u, 7 * u, 13 * u, 10 * u); g.stroke();
      P([[16, 10.5], [21, 7.5], [21, 16.5], [16, 13.5]]);
      break;
    case "scene":
      g.beginPath(); g.moveTo(12 * u, 3 * u); g.lineTo(21 * u, 7.5 * u); g.lineTo(12 * u, 12 * u); g.lineTo(3 * u, 7.5 * u); g.closePath(); g.stroke();
      g.beginPath(); g.moveTo(3 * u, 12 * u); g.lineTo(12 * u, 16.5 * u); g.lineTo(21 * u, 12 * u); g.stroke();
      g.beginPath(); g.moveTo(3 * u, 16.5 * u); g.lineTo(12 * u, 21 * u); g.lineTo(21 * u, 16.5 * u); g.stroke();
      break;
    case "calibrate":
      g.beginPath(); g.arc(12 * u, 12 * u, 6.5 * u, 0, Math.PI * 2); g.stroke();
      g.beginPath();
      for (const [a, b, c, d] of [[12, 2, 12, 7], [12, 17, 12, 22], [2, 12, 7, 12], [17, 12, 22, 12]]) { g.moveTo(a * u, b * u); g.lineTo(c * u, d * u); }
      g.stroke();
      g.beginPath(); g.arc(12 * u, 12 * u, 1.4 * u, 0, Math.PI * 2); g.fill();
      break;
    default: break;
  }
}

/**
 * A round button: a disc with an icon. `userData.action` is what it does (ICON_ACTIONS);
 * `userData.button` has `setIcon(name)`, `setColors(fg, bg)`, `setHover(bool)`,
 * `update(dt)` and `dispose()`. `primary` = the filled play button.
 */
export function createButton(THREE, { icon, sizeCm = 2, primary = false, segments = 40 } = {}) {
  const geo = new THREE.CircleGeometry(sizeCm / 2, segments);
  const mat = new THREE.MeshBasicMaterial({ color: 0xffffff, transparent: true, opacity: primary ? 1 : 0.16, depthWrite: false, toneMapped: false });
  const disc = new THREE.Mesh(geo, mat);
  disc.renderOrder = 2;
  const px = 128;
  const canvas = makeCanvas(px, px);
  const tex = canvasTexture(THREE, canvas || { width: 1, height: 1 }, false);
  const igeo = new THREE.PlaneGeometry(sizeCm * 0.56, sizeCm * 0.56);
  const imat = new THREE.MeshBasicMaterial({ map: tex, transparent: true, depthWrite: false, toneMapped: false, color: primary ? 0x111111 : 0xffffff });
  const iconMesh = decor(new THREE.Mesh(igeo, imat));
  iconMesh.position.z = 0.02;
  iconMesh.renderOrder = 3;
  disc.add(iconMesh);
  let name = null, hover = false, h = 0;
  const base = { opacity: mat.opacity };
  const btn = {
    icon: icon, primary, sizeCm, base: 1,
    setIcon(n) {
      if (n === name) return;
      name = n; btn.icon = n;
      const g = canvas?.getContext("2d");
      if (g) drawIcon(g, n, px);
      tex.needsUpdate = true;
      disc.userData.action = ICON_ACTIONS[n] ?? n;
    },
    setColors(fg, bg) {
      // primary: a disc in the text colour with the icon in the background colour
      if (primary) { mat.color.copy(fg); imat.color.copy(bg); } else { mat.color.copy(fg); imat.color.copy(fg); }
    },
    setHover(v) { hover = !!v; },
    update(dt) {
      h = damp(h, hover ? 1 : 0, 14, dt);
      const s = (1 + 0.12 * h) * btn.base;
      disc.scale.set(s, s, 1);
      mat.opacity = primary ? 1 : base.opacity + 0.2 * h;
    },
    dispose() { geo.dispose(); mat.dispose(); tex.dispose(); igeo.dispose(); imat.dispose(); },
  };
  disc.userData.button = btn;
  btn.setIcon(icon);
  return disc;
}

// ---------- the record sleeve and the record ----------

/**
 * A sleeve: a thin box (edges) with the cover on its front. `front` is the raycast target;
 * the group's origin is the sleeve's centre. Shared unit geometries come from `geos`.
 */
export function createSleeve(THREE, bin, geos, edgeMat, title = "") {
  const group = new THREE.Group();
  const box = decor(new THREE.Mesh(geos.box, edgeMat));
  const mat = bin.add(new THREE.MeshBasicMaterial({ color: 0xffffff, toneMapped: false }));
  const front = new THREE.Mesh(geos.plane, mat);
  group.add(box, front);
  let own = null;
  const sl = {
    group, front, box, mat, size: 1, thick: 0.05,
    setSize(size, thick = size * 0.03) {
      sl.size = size; sl.thick = thick;
      box.scale.set(size, size, thick);
      front.scale.set(size, size, 1);
      front.position.z = thick / 2 + 0.01;
    },
    setTexture(tex, t = title) {
      if (own) { bin.drop(own); own = null; }
      if (!tex) own = bin.add(placeholderTexture(THREE, t));
      mat.map = tex || own; mat.needsUpdate = true;
    },
  };
  sl.setSize(1);
  return sl;
}

/** A record: the disc with its grooves (turns), the label (the cover) and a still sheen. */
export function createRecord(THREE, bin, { segments = 64 } = {}) {
  const group = new THREE.Group();
  const spin = new THREE.Group();
  const discGeo = bin.add(new THREE.CircleGeometry(0.5, segments));
  const discMat = bin.add(new THREE.MeshBasicMaterial({ map: bin.add(recordTexture(THREE)), toneMapped: false }));
  const disc = decor(new THREE.Mesh(discGeo, discMat));
  const labelGeo = bin.add(new THREE.CircleGeometry(0.17, Math.max(24, segments / 2)));
  const labelMat = bin.add(new THREE.MeshBasicMaterial({ color: 0xffffff, toneMapped: false }));
  const label = decor(new THREE.Mesh(labelGeo, labelMat));
  label.position.z = 0.002;
  const holeMat = bin.add(new THREE.MeshBasicMaterial({ color: 0x050505 }));
  const hole = decor(new THREE.Mesh(bin.add(new THREE.CircleGeometry(0.012, 12)), holeMat));
  hole.position.z = 0.003;
  spin.add(disc, label, hole);
  const sheenMat = bin.add(new THREE.MeshBasicMaterial({ map: bin.add(sheenTexture(THREE)), transparent: true, depthWrite: false, blending: THREE.AdditiveBlending, toneMapped: false }));
  const sheen = decor(new THREE.Mesh(discGeo, sheenMat));
  sheen.position.z = 0.004;
  group.add(spin, sheen);
  let omega = 0, playing = false;
  return {
    group, spin, labelMat,
    setLabel(tex) { labelMat.map = tex; labelMat.needsUpdate = true; },
    setPlaying(p) { playing = !!p; },
    get speed() { return omega; },
    update(dt) {
      // 33⅓ rpm, easing in and to a stop like a platter
      omega = damp(omega, playing ? (33.333 / 60) * Math.PI * 2 : 0, playing ? 2.2 : 1.4, dt);
      spin.rotation.z -= omega * dt;
    },
  };
}

// ---------- the front: text and controls ----------

/**
 * Title, artist, album and the controls near the glass, shared by both scenes. The scene
 * calls `layout(cfg)` with where things go (cm): `{ x, yTop, z, width, titleCm, artistCm,
 * albumCm, controlsY, playCm, btnCm, small: { x, y, z, sizeCm } }`.
 */
export function createFront(THREE, bin, { screen, segments = 40 } = {}) {
  const group = new THREE.Group();
  const geo = bin.add(topLeftPlane(THREE));
  const title = createTextPlane(THREE, bin, geo);
  const artist = createTextPlane(THREE, bin, geo);
  const album = createTextPlane(THREE, bin, geo);
  const label = createTextPlane(THREE, bin, geo); // Up next: what's hovered / next
  group.add(title.group, artist.group, album.group, label.group);
  const buttons = {};
  const mk = (icon, primary) => { const b = createButton(THREE, { icon, sizeCm: 1, primary, segments }); buttons[icon === "play" ? "play" : icon] = b; group.add(b); return b; };
  mk("prev"); mk("play", true); mk("next"); mk("camera"); mk("scene"); mk("calibrate");
  const all = Object.values(buttons);
  let cfg = null, item = null, scr = screen, labelText = "", pal = null;
  const font = fonts();

  function drawText() {
    if (!cfg) return;
    const ppc = pxPerCm(scr, cfg.width);
    let y = cfg.yTop;
    const put = (tp, text, lineCm, opts, gapAfter) => {
      const hgt = tp.set(text || "", { ...opts, shadow: !pal?.light, maxWidthCm: cfg.width }, lineCm, ppc);
      tp.group.position.set(cfg.x, y, cfg.z);
      if (hgt) y -= hgt + gapAfter;
    };
    put(title, item?.title || (item ? "" : "Nothing playing"), cfg.titleCm, { font: font.heading, weight: 700, lines: 2, lineHeight: 1.12 }, cfg.titleCm * 0.25);
    put(artist, item?.artist, cfg.artistCm, { font: font.body, weight: 600, lines: 1 }, cfg.artistCm * 0.1);
    put(album, item?.album, cfg.albumCm, { font: font.body, weight: 400, lines: 1 }, 0);
    self.textBottom = y;
    label.set(labelText, { font: font.body, weight: 700, lines: 1, shadow: !pal?.light, maxWidthCm: cfg.labelWidth || cfg.width }, cfg.labelCm || cfg.albumCm * 0.8, ppc);
    if (cfg.label) label.group.position.set(cfg.label.x, cfg.label.y, cfg.label.z);
  }

  const self = {
    group, buttons, textBottom: 0,
    layout(c, screenNow) {
      cfg = c; scr = screenNow || scr;
      const { playCm, btnCm } = c;
      const gap = btnCm * 0.45;
      // the discs are unit size: each button is scaled to its size
      buttons.prev.userData.button.base = btnCm; buttons.next.userData.button.base = btnCm; buttons.play.userData.button.base = playCm;
      let x = c.x + btnCm / 2;
      buttons.prev.position.set(x, c.controlsY, c.z);
      x += btnCm / 2 + gap + playCm / 2;
      buttons.play.position.set(x, c.controlsY, c.z);
      x += playCm / 2 + gap + btnCm / 2;
      buttons.next.position.set(x, c.controlsY, c.z);
      const s = c.small;
      ["calibrate", "scene", "camera"].forEach((k, i) => {
        buttons[k].userData.button.base = s.sizeCm;
        buttons[k].position.set(s.x - i * s.sizeCm * 1.35, s.y, s.z);
      });
      drawText();
    },
    setItem(it) { item = it || null; drawText(); },
    setLabel(text) { if (text === labelText) return; labelText = text || ""; drawText(); },
    setPlaying(p) { buttons.play.userData.button.setIcon(p ? "pause" : "play"); },
    setColors(p) {
      const redraw = !pal || pal.light !== p.light;
      pal = p;
      if (redraw) drawText();
      title.setColor(p.text, 1); artist.setColor(p.text, 0.9); album.setColor(p.text2, 0.85); label.setColor(p.text2, 0.8);
      for (const b of all) b.userData.button.setColors(p.text, p.bg);
    },
    get palette() { return pal; },
    targets: () => all,
    hover(obj) { for (const b of all) b.userData.button.setHover(b === obj); },
    update(dt) {
      for (const b of all) b.userData.button.update(dt);
    },
    dispose() { for (const b of all) b.userData.button.dispose(); },
  };
  return self;
}

// ---------- Up next ----------

/** Where `targets()` sleeves map back to their slot (hover, lift). */
export function slotOf(slots, obj) {
  for (let o = obj; o; o = o.parent) {
    const s = slots.find((x) => x.sleeve.front === o || x.sleeve.group === o);
    if (s) return s;
  }
  return null;
}

/**
 * Up to `max` sleeves (or cards) for what plays next. Placement comes from the scene through
 * `place(i, { x, y, z, size, rotY, thick })`; hover and lift ease each one towards the viewer
 * by `liftTo(slot, amount)` from the scene.
 */
export function createUpNext(THREE, bin, geos, edgeMat, { max = 6 } = {}) {
  const group = new THREE.Group();
  const slots = [];
  for (let i = 0; i < max; i++) {
    const sleeve = createSleeve(THREE, bin, geos, edgeMat);
    sleeve.group.visible = false;
    group.add(sleeve.group);
    slots.push({ i, sleeve, item: null, base: { x: 0, y: 0, z: 0, size: 1, rotY: 0 }, hover: false, lift: 0, liftTarget: 0, h: 0, l: 0 });
  }
  let count = 0;
  return {
    group, slots,
    get count() { return count; },
    setItems(items, textures = []) {
      count = Math.min(max, items?.length || 0);
      slots.forEach((s, i) => {
        const it = i < count ? items[i] : null;
        const same = s.item && it && s.item.title === it.title && s.item.queueIndex === it.queueIndex && s.tex === (textures[i] || null);
        s.item = it;
        s.sleeve.group.visible = !!it;
        s.sleeve.front.userData.action = it ? { jump: Number.isInteger(it.queueIndex) ? it.queueIndex : i } : null;
        if (it && !same) { s.tex = textures[i] || null; s.sleeve.setTexture(s.tex, it.title); }
        if (!it) { s.hover = false; s.liftTarget = 0; }
      });
    },
    place(i, p) {
      const s = slots[i];
      Object.assign(s.base, p);
      s.sleeve.setSize(p.size, p.thick ?? p.size * 0.03);
    },
    targets() { return slots.slice(0, count).map((s) => s.sleeve.front); },
    hover(obj) { const t = slotOf(slots, obj); for (const s of slots) s.hover = s === t; return t; },
    lift(obj, a) { const s = slotOf(slots, obj); if (s) s.liftTarget = clamp(a || 0, 0, 1); return s; },
    hovered() { return slots.find((s) => s.hover && s.item) || null; },
    /** Eases hover/lift; `pose(slot, h, l)` sets the sleeve's transform from them. */
    update(dt, pose) {
      for (let i = 0; i < count; i++) {
        const s = slots[i];
        s.h = damp(s.h, s.hover ? 1 : 0, 12, dt);
        s.l = damp(s.l, s.liftTarget, 10, dt);
        pose(s, s.h, s.l);
      }
    },
  };
}

/** Shared unit geometries for sleeves (a 1×1×1 box, a 1×1 plane). */
export function unitGeos(THREE, bin) {
  return { box: bin.add(new THREE.BoxGeometry(1, 1, 1)), plane: bin.add(new THREE.PlaneGeometry(1, 1)) };
}

/** "Up next · Title — Artist" for the label over the Up next row. */
export function upNextLabel(item, hovered) {
  if (!item) return "";
  const who = item.artist ? ` — ${item.artist}` : "";
  return `${hovered ? "" : "UP NEXT  ·  "}${item.title || "Untitled"}${who}`;
}
