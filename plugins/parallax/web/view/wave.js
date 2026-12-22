// Parallax: the wave bar and the live waterfall (plan/parallax.md P6, "Wave bar").
//
// * Track bar: the whole track's waveform (GET /api/tracks/{id}/waveform) as a row of 3D
//   mirror bars at the front. The played part is lit in the accent colour (mixed towards
//   accent-2 by the track's brightness, like web/wave.js "gradient: brightness"), the rest is
//   dimmed text-2. The playhead is a bright edge; `setPreview` shows a drag-to-seek marker.
// * Waterfall: about 30 live lines a second (spectrum or oscilloscope) go in at the front, on
//   top of the track bar, and move back in z over `depthCm`, fading with depth. Each line is a
//   filled area in the background colour with a thin line on top, so it hides the lines behind
//   it (Unknown Pleasures). One instanced draw call: the lines live in a ring buffer in an RG8
//   DataTexture (R = value, G = "line present"), and the vertex shader reads its row.
//
// Units: centimetres. The group's origin is the front-left-bottom of the track bar: x runs
// 0..widthCm, y up, the waterfall goes back to z = −depthCm. `heightCm` is the height of the
// whole piece at the front: the track bar takes the lower 30 %, live lines rise up to the rest.
//
// three.js comes in as an argument (createWave(THREE, …)), so the pure helpers below load and
// test in Node without it.

// ---------- pure helpers ----------

export const WAVEFORM_BYTES = 2001;
export const WAVEFORM_POINTS = 1000;

/**
 * The track analysis blob: version byte, 1000 level bytes, 1000 brightness bytes (see
 * src/analysis.rs). Version 1 stored the peak over −30…0 dBFS, version ≥ 2 the loudness (RMS)
 * over −60…0 dBFS (as web/wave.js reads it). Returns `peaks` (byte / 255: a dB scale, 0 =
 * silence), `bright` (0..1), `version` and `range` (dB covered by peaks 0..1), or null.
 */
export function parseWaveform(buf) {
  if (!buf) return null;
  let b;
  if (buf instanceof Uint8Array) b = buf;
  else if (buf instanceof ArrayBuffer) b = new Uint8Array(buf);
  else if (ArrayBuffer.isView(buf)) b = new Uint8Array(buf.buffer, buf.byteOffset, buf.byteLength);
  else return null;
  if (b.length !== WAVEFORM_BYTES) return null;
  const version = b[0];
  if (version < 1) return null;
  const peaks = new Float32Array(WAVEFORM_POINTS), bright = new Float32Array(WAVEFORM_POINTS);
  for (let i = 0; i < WAVEFORM_POINTS; i++) {
    peaks[i] = b[1 + i] / 255;
    bright[i] = b[1 + WAVEFORM_POINTS + i] / 255;
  }
  return { version, range: version >= 2 ? 60 : 30, peaks, bright };
}

/**
 * Bar heights 0..1 and brightness for `n` bars from parseWaveform()'s result, the way the
 * app's seek bar does it (web/wave.js waveformBars): energy average per bar in dB, scaled
 * between the quiet passages (5th percentile, 8–30 dB below the top) and the loud ones (98th
 * percentile) with a curve, so verses and choruses stand apart even in loud masters.
 */
export function trackBars(wave, n) {
  const heights = new Float32Array(n), bright = new Float32Array(n);
  if (!wave?.peaks?.length || n <= 0) return { heights, bright };
  const len = wave.peaks.length, range = wave.range || 60;
  const db = new Float32Array(n);
  for (let i = 0; i < n; i++) {
    const a = Math.floor((i * len) / n), b = Math.max(a + 1, Math.floor(((i + 1) * len) / n));
    let e = 0, br = 0;
    for (let j = a; j < b; j++) {
      const p = wave.peaks[j];
      if (p > 0) e += 10 ** ((p * range - range) / 10);
      br += wave.bright ? wave.bright[j] : 0;
    }
    db[i] = e > 0 ? 10 * Math.log10(e / (b - a)) : -Infinity;
    bright[i] = br / (b - a);
  }
  const loud = [...db].filter((d) => d > -Infinity).sort((x, y) => x - y);
  const pct = (q) => (loud.length ? loud[Math.floor((loud.length - 1) * q)] : 0);
  const top = pct(0.98);
  const floor = Math.min(top - 8, Math.max(top - 30, pct(0.05) - 1.5));
  for (let i = 0; i < n; i++) heights[i] = db[i] === -Infinity ? 0 : Math.min(1, Math.max(0, (db[i] - floor) / (top - floor)) ** 1.7);
  return { heights, bright };
}

/**
 * `src` (array-like) resampled into `dst` without allocating. Fewer points: each output is the
 * average of the inputs in its share of the range. More points: linear interpolation, with
 * the first and last value kept exactly. Same length: a copy.
 */
export function resampleInto(src, dst) {
  const m = src?.length || 0, n = dst.length;
  if (!n) return dst;
  if (!m) { dst.fill(0); return dst; }
  if (m === n) { for (let i = 0; i < n; i++) dst[i] = src[i]; return dst; }
  if (m > n) {
    for (let i = 0; i < n; i++) {
      const a = (i * m) / n, b = ((i + 1) * m) / n;
      let s = 0;
      // fractional bin edges: partial weights at both ends
      for (let j = Math.floor(a); j < Math.ceil(b); j++) {
        const w = Math.min(b, j + 1) - Math.max(a, j);
        s += src[j] * w;
      }
      dst[i] = s / (b - a);
    }
    return dst;
  }
  if (m === 1) { dst.fill(src[0]); return dst; }
  for (let i = 0; i < n; i++) {
    const p = (i * (m - 1)) / (n - 1), j = Math.min(m - 2, Math.floor(p)), f = p - j;
    dst[i] = src[j] + (src[j + 1] - src[j]) * f;
  }
  return dst;
}

/** `arr` resampled to `n` points (see resampleInto). */
export function resample(arr, n) {
  return resampleInto(arr, new Float32Array(Math.max(0, n | 0)));
}

/** Spectrum levels: dBFS from LIVE_DB_LO (nothing) to LIVE_DB_HI (full line). */
export const LIVE_DB_LO = -80, LIVE_DB_HI = -12;

/**
 * One live line, `n` values 0..1, or null without data.
 * - "spectrum": `{ bands, centers? }` from feed.spectrum() (or a hearth.audio.spectrum frame:
 *   `bands`, or `levels`). Bands are dBFS, low to high (Hearth's analyser: 72 log-spaced bands,
 *   20 Hz–20 kHz, floor −96); they map from −80…−12 dB to 0..1. Values that are all within
 *   0..1 are taken as already normalised. With `centers`, the n points are spaced evenly in
 *   log frequency between the first and last centre (the same as the band index for Hearth's
 *   log-spaced bands; it straightens out linearly spaced FFT bins).
 * - "scope": `{ left, right }` Uint8Arrays (128 = silence) from feed.waveform(). The line is
 *   the signed waveform (the mean of both channels) with 0.5 as the centre line, so silence is
 *   a flat line at half height and full scale spans 0..1: it reads as an oscilloscope, which
 *   is what the setting says. It starts at a rising zero crossing in the first half so lines
 *   line up, and covers half the buffer (~10 ms at 48 kHz) averaged into n points.
 */
export function liveLine(src, n, mode = "spectrum") {
  n = n | 0;
  if (!src || n <= 0) return null;
  const out = new Float32Array(n);
  if (mode === "scope") {
    const L = src.left, R = src.right || src.left;
    const len = Math.min(L?.length || 0, R?.length || 0);
    if (!len) return null;
    const mono = (i) => (L[i] + R[i]) / 2;
    let start = 0;
    for (let i = 1; i < len >> 1; i++) if (mono(i - 1) < 128 && mono(i) >= 128) { start = i; break; }
    const span = Math.max(1, Math.min(len - start, len >> 1));
    for (let k = 0; k < n; k++) {
      const a = start + Math.floor((k * span) / n), b = Math.max(a + 1, start + Math.floor(((k + 1) * span) / n));
      let s = 0;
      for (let j = a; j < b; j++) s += mono(j);
      const v = 0.5 + (s / (b - a) - 128) / 255;
      out[k] = v < 0 ? 0 : v > 1 ? 1 : v;
    }
    return out;
  }
  const bands = src.bands || src.levels;
  const m = bands?.length || 0;
  if (!m) return null;
  let linear = true;
  for (let i = 0; i < m; i++) if (!(bands[i] >= 0 && bands[i] <= 1)) { linear = false; break; }
  const norm = (v) => {
    if (!Number.isFinite(v)) return 0;
    const x = linear ? v : (v - LIVE_DB_LO) / (LIVE_DB_HI - LIVE_DB_LO);
    return x < 0 ? 0 : x > 1 ? 1 : x;
  };
  const c = src.centers;
  if (c && c.length === m && m > 1 && c[0] > 0 && c[m - 1] > c[0]) {
    // fractional band index for each point, evenly spaced in log frequency
    const l0 = Math.log(c[0]), l1 = Math.log(c[m - 1]);
    let j = 0;
    for (let k = 0; k < n; k++) {
      const lf = n === 1 ? l0 : l0 + ((l1 - l0) * k) / (n - 1);
      while (j < m - 2 && Math.log(c[j + 1]) < lf) j++;
      const a = Math.log(c[j]), b = Math.log(c[j + 1]);
      const f = b > a ? Math.min(1, Math.max(0, (lf - a) / (b - a))) : 0;
      out[k] = norm(bands[j]) * (1 - f) + norm(bands[j + 1]) * f;
    }
    return out;
  }
  const tmp = new Float32Array(m);
  for (let i = 0; i < m; i++) tmp[i] = norm(bands[i]);
  return resampleInto(tmp, out);
}

/**
 * A CSS colour as [r, g, b, a] (0..1, sRGB), or null. Hex (#rgb, #rgba, #rrggbb, #rrggbbaa)
 * and rgb()/rgba() in both syntaxes are parsed here; anything else (names, hsl(), oklch(),
 * color-mix()) goes through a 2D canvas in the browser, which turns it into hex or rgba().
 */
export function cssColor(str) {
  if (typeof str !== "string") return null;
  const s = str.trim().toLowerCase();
  let m = /^#([0-9a-f]{3,8})$/.exec(s);
  if (m) {
    const h = m[1];
    if (h.length === 3 || h.length === 4) {
      const v = [...h].map((c) => parseInt(c + c, 16) / 255);
      return [v[0], v[1], v[2], h.length === 4 ? v[3] : 1];
    }
    if (h.length === 6 || h.length === 8) {
      const v = [0, 2, 4, 6].map((i) => (i < h.length ? parseInt(h.slice(i, i + 2), 16) / 255 : 1));
      return v;
    }
    return null;
  }
  m = /^rgba?\(\s*([^)]*)\)$/.exec(s);
  if (m) {
    const parts = m[1].split(/[\s,/]+/).filter(Boolean);
    if (parts.length < 3) return null;
    const ch = (p) => (p.endsWith("%") ? parseFloat(p) / 100 : parseFloat(p) / 255);
    const al = (p) => (p === undefined ? 1 : p.endsWith("%") ? parseFloat(p) / 100 : parseFloat(p));
    const v = [ch(parts[0]), ch(parts[1]), ch(parts[2]), al(parts[3])];
    if (v.some((x) => !Number.isFinite(x))) return null;
    return v.map((x) => Math.min(1, Math.max(0, x)));
  }
  if (typeof document !== "undefined" && document.createElement) {
    try {
      const ctx = (cssColor.ctx ||= document.createElement("canvas").getContext("2d"));
      if (!ctx) return null;
      ctx.fillStyle = "#000000";
      ctx.fillStyle = str;
      const got = ctx.fillStyle;
      return got && got !== str ? cssColor(got) : null;
    } catch { return null; }
  }
  return null;
}

// ---------- live ----------

const DEFAULT_COLORS = { accent: "#e8a33d", accent2: "#f2c46d", text: "#f2efe8", text2: "#a8a39a", bg: "#14110f" };
const BAR_SHARE = 0.3;     // the track bar's share of heightCm
const MIN_BAR = 0.12;      // the shortest bar (and the plain bar), share of the bar height
const PLAIN_BAR = 0.18;    // setTrack(null) / live: a thin plain bar
const REST_ALPHA = 0.5;
const GAP_S = 0.5;         // no live line for this long: the waterfall runs out
const MIN_PUSH_S = 1 / 45; // pushes closer together than this replace the newest line

const TRACK_VS = /* glsl */ `
attribute vec3 aBar;      // u (bar centre 0..1), height 0..1, brightness 0..1
attribute float aShade;
uniform float uBarH, uMinH, uPlain;
varying vec3 vBar;
varying float vShade;
void main() {
  float h = mix(uMinH + (1.0 - uMinH) * aBar.y, ${PLAIN_BAR.toFixed(3)}, uPlain);
  vec3 p = position;
  p.y = uBarH * 0.5 * (1.0 + position.y * h);
  vBar = aBar; vShade = aShade;
  gl_Position = projectionMatrix * modelViewMatrix * vec4(p, 1.0);
}`;
const TRACK_FS = /* glsl */ `
uniform vec3 uAccent, uAccent2, uRest;
uniform float uProgress, uPreview, uRestA;
varying vec3 vBar;
varying float vShade;
void main() {
  float u = vBar.x, br = vBar.z;
  vec4 c;
  if (u <= uProgress) c = vec4(mix(uAccent, uAccent2, br * 0.6), 1.0);
  else c = vec4(uRest, uRestA * (0.7 + 0.3 * br));
  // drag preview: the part between the playhead and the preview lights up halfway
  if (uPreview >= 0.0 && ((u > uProgress && u <= uPreview) || (u <= uProgress && u > uPreview)))
    c = vec4(mix(c.rgb, uAccent, 0.5), mix(c.a, 1.0, 0.5));
  c.rgb *= vShade;
  gl_FragColor = c;
  #include <colorspace_fragment>
}`;

const FALL_VS = /* glsl */ `
attribute float aJ;       // point index 0..points-1
attribute float aKind;    // 0 base, 1 fill top, 2 line bottom, 3 line top
attribute float aIdx;     // instance: 0 = the oldest line drawn
uniform sampler2D uData;
uniform float uHead, uLines, uCount, uFrac, uPoints, uWidth, uAmp, uDepth, uBase, uLineW;
varying float vAge, vAlpha, vLine;
void main() {
  float age = uCount - 1.0 - aIdx;            // 0 = newest
  float row = mod(uHead - age + uLines, uLines);
  vec2 d = texture2D(uData, vec2((aJ + 0.5) / uPoints, (row + 0.5) / uLines)).rg;
  float a = (age + uFrac) / uLines;           // depth share 0..1
  if (d.g < 0.5 || a >= 1.0) { gl_Position = vec4(2.0, 2.0, 2.0, 1.0); vAlpha = 0.0; vAge = 1.0; vLine = 0.0; return; }
  float top = uBase + d.r * uAmp;
  float y = aKind < 0.5 ? uBase : (aKind < 2.5 ? top : top + uLineW);
  vec3 p = vec3(aJ / (uPoints - 1.0) * uWidth, y, -a * uDepth);
  vAge = a;
  float f = 1.0 - a;
  vAlpha = f * f;
  vLine = aKind > 1.5 ? 1.0 : 0.0;
  gl_Position = projectionMatrix * modelViewMatrix * vec4(p, 1.0);
}`;
const FALL_FS = /* glsl */ `
uniform vec3 uAccent, uText, uBg;
uniform float uFill;
varying float vAge, vAlpha, vLine;
void main() {
  if (vAlpha < 0.004) discard;
  vec4 c;
  if (vLine > 0.5) {
    vec3 col = mix(uAccent, uText, smoothstep(0.0, 0.35, vAge));
    col = mix(col, uBg, vAge * 0.55);         // brightness fades with depth too
    c = vec4(col, vAlpha);
  } else c = vec4(uBg, uFill * vAlpha);
  gl_FragColor = c;
  #include <colorspace_fragment>
}`;

/** A box with its own material: the playhead and the preview marker. */
function marker(THREE, w, h, d, color, opacity) {
  const m = new THREE.Mesh(new THREE.BoxGeometry(w, h, d), new THREE.MeshBasicMaterial({ color, transparent: opacity < 1, opacity, depthWrite: opacity >= 1 }));
  m.visible = false;
  m.raycast = () => {};
  return m;
}

export function createWave(THREE, { widthCm, heightCm, depthCm = 40, lines, points = 128, light = false, bars } = {}) {
  const W = Math.max(1, +widthCm || 30), H = Math.max(0.5, +heightCm || 6), D = Math.max(1, +depthCm || 40);
  const L = Math.max(2, (lines ?? (light ? 60 : 120)) | 0);
  const P = Math.max(2, points | 0);
  const N = Math.max(8, (bars ?? (light ? 120 : 200)) | 0);
  const barH = H * BAR_SHARE, amp = H - barH, thick = Math.min(1.2, Math.max(0.3, barH * 0.35));

  const group = new THREE.Group();
  group.name = "parallax-wave";
  const col = { accent: new THREE.Color(), accent2: new THREE.Color(), text: new THREE.Color(), text2: new THREE.Color(), bg: new THREE.Color() };
  const setCol = (c, css) => {
    const v = cssColor(css);
    if (v) c.setRGB(v[0], v[1], v[2], THREE.SRGBColorSpace);
    return !!v;
  };
  for (const k in col) setCol(col[k], DEFAULT_COLORS[k]);

  // ---- track bar: N mirror bars, 5 faces each (front, top, bottom, left, right)
  const FACES = 5, VPB = FACES * 4;
  const pos = new Float32Array(N * VPB * 3), shade = new Float32Array(N * VPB), barAttr = new Float32Array(N * VPB * 3);
  const idx = new (N * VPB > 65535 ? Uint32Array : Uint16Array)(N * FACES * 6);
  const gapX = (W / N) * 0.18;
  for (let i = 0; i < N; i++) {
    const x0 = (i * W) / N + gapX / 2, x1 = ((i + 1) * W) / N - gapX / 2, z0 = 0, z1 = -thick;
    // y is −1 (bottom) or +1 (top) here; the vertex shader scales it by the bar's height
    const faces = [
      [[x0, -1, z0], [x1, -1, z0], [x1, 1, z0], [x0, 1, z0], 1.0],   // front
      [[x0, 1, z0], [x1, 1, z0], [x1, 1, z1], [x0, 1, z1], 1.2],     // top
      [[x0, -1, z1], [x1, -1, z1], [x1, -1, z0], [x0, -1, z0], 0.55], // bottom
      [[x0, -1, z1], [x0, -1, z0], [x0, 1, z0], [x0, 1, z1], 0.75],  // left
      [[x1, -1, z0], [x1, -1, z1], [x1, 1, z1], [x1, 1, z0], 0.75],  // right
    ];
    faces.forEach((f, fi) => {
      const v0 = i * VPB + fi * 4;
      for (let k = 0; k < 4; k++) {
        pos.set(f[k], (v0 + k) * 3);
        shade[v0 + k] = f[4];
        barAttr[(v0 + k) * 3] = (i + 0.5) / N;
      }
      idx.set([v0, v0 + 1, v0 + 2, v0, v0 + 2, v0 + 3], (i * FACES + fi) * 6);
    });
  }
  const trackGeo = new THREE.BufferGeometry();
  trackGeo.setAttribute("position", new THREE.BufferAttribute(pos, 3));
  trackGeo.setAttribute("aShade", new THREE.BufferAttribute(shade, 1));
  const barBuf = new THREE.BufferAttribute(barAttr, 3);
  trackGeo.setAttribute("aBar", barBuf);
  trackGeo.setIndex(new THREE.BufferAttribute(idx, 1));
  trackGeo.boundingSphere = new THREE.Sphere(new THREE.Vector3(W / 2, barH / 2, -thick / 2), Math.hypot(W / 2, barH / 2, thick));
  const trackU = {
    uBarH: { value: barH }, uMinH: { value: MIN_BAR }, uPlain: { value: 1 },
    uAccent: { value: col.accent }, uAccent2: { value: col.accent2 }, uRest: { value: col.text2 },
    uProgress: { value: -1 }, uPreview: { value: -1 }, uRestA: { value: REST_ALPHA },
  };
  const trackMat = new THREE.ShaderMaterial({ uniforms: trackU, vertexShader: TRACK_VS, fragmentShader: TRACK_FS, transparent: true, depthWrite: true, toneMapped: false });
  const track = new THREE.Mesh(trackGeo, trackMat);
  track.name = "wave-track";
  track.raycast = () => {};
  group.add(track);

  const playhead = marker(THREE, Math.max(0.12, W / 400), barH * 1.25, thick * 1.4, 0xffffff, 1);
  playhead.name = "wave-playhead";
  const preview = marker(THREE, Math.max(0.1, W / 500), barH * 1.5, thick * 1.6, 0xffffff, 0.8);
  preview.name = "wave-preview";
  group.add(playhead, preview);

  // the seek target: an invisible plane over the bar (a little taller, for fingers)
  const hitMesh = new THREE.Mesh(new THREE.PlaneGeometry(W, barH * 2), new THREE.MeshBasicMaterial({ visible: false }));
  hitMesh.position.set(W / 2, barH / 2, 0.05);
  hitMesh.name = "wave-hit";
  hitMesh.userData.action = "seek";
  group.add(hitMesh);

  // ---- waterfall: ring buffer texture (P × L, RG8) + one instanced strip mesh
  const data = new Uint8Array(P * L * 2);
  const tex = new THREE.DataTexture(data, P, L, THREE.RGFormat, THREE.UnsignedByteType);
  tex.minFilter = tex.magFilter = THREE.NearestFilter;
  tex.generateMipmaps = false;
  tex.unpackAlignment = 1;
  tex.needsUpdate = true;
  const fallGeo = new THREE.InstancedBufferGeometry();
  const aJ = new Float32Array(P * 4), aKind = new Float32Array(P * 4);
  for (let j = 0; j < P; j++) for (let k = 0; k < 4; k++) { aJ[j * 4 + k] = j; aKind[j * 4 + k] = k; }
  const fIdx = new Uint16Array((P - 1) * 12);
  for (let j = 0; j < P - 1; j++) {
    const a = j * 4, b = (j + 1) * 4;
    fIdx.set([a, a + 1, b + 1, a, b + 1, b, a + 2, a + 3, b + 3, a + 2, b + 3, b + 2], j * 12);
  }
  // three needs a position attribute for the vertex count; the shader builds the real one
  fallGeo.setAttribute("position", new THREE.BufferAttribute(new Float32Array(P * 4 * 3), 3));
  fallGeo.setAttribute("aJ", new THREE.BufferAttribute(aJ, 1));
  fallGeo.setAttribute("aKind", new THREE.BufferAttribute(aKind, 1));
  fallGeo.setAttribute("aIdx", new THREE.InstancedBufferAttribute(Float32Array.from({ length: L }, (_, i) => i), 1));
  fallGeo.setIndex(new THREE.BufferAttribute(fIdx, 1));
  fallGeo.instanceCount = 0;
  const fallU = {
    uData: { value: tex }, uHead: { value: 0 }, uLines: { value: L }, uCount: { value: 0 }, uFrac: { value: 0 },
    uPoints: { value: P }, uWidth: { value: W }, uAmp: { value: amp }, uDepth: { value: D },
    uBase: { value: barH * 1.08 }, uLineW: { value: Math.max(0.06, amp * 0.025) },
    uAccent: { value: col.accent }, uText: { value: col.text }, uBg: { value: col.bg }, uFill: { value: 0.94 },
  };
  const fallMat = new THREE.ShaderMaterial({ uniforms: fallU, vertexShader: FALL_VS, fragmentShader: FALL_FS, transparent: true, depthWrite: true, side: THREE.DoubleSide, toneMapped: false });
  const fall = new THREE.Mesh(fallGeo, fallMat);
  fall.name = "wave-waterfall";
  fall.frustumCulled = false; // the vertex shader places everything
  fall.raycast = () => {};
  fall.visible = false;
  group.add(fall);

  // ring state
  const st = {
    clock: 0, head: L - 1, count: 0, lastPush: -1e9, interval: 1 / 30, emptyRun: L,
    progress: 0, live: false, hasTrack: false, previewF: null,
  };
  const hits = [];
  const v3 = new THREE.Vector3(), white = new THREE.Color(1, 1, 1);

  function advance() {
    st.head = (st.head + 1) % L;
    st.count = Math.min(L, st.count + 1);
    return st.head * P * 2;
  }
  function writeRow(off, line) {
    const m = line.length;
    for (let j = 0; j < P; j++) {
      // nearest/linear pick from the line without allocating (lines are usually P long)
      let v;
      if (m === P) v = line[j];
      else { const p = (j * (m - 1)) / (P - 1), a = Math.floor(p), f = p - a; v = a + 1 < m ? line[a] * (1 - f) + line[a + 1] * f : line[m - 1]; }
      v = v > 0 ? (v < 1 ? v : 1) : 0;
      data[off + j * 2] = Math.round(v * 255);
      data[off + j * 2 + 1] = 255;
    }
    tex.needsUpdate = true;
  }
  function pushEmpty() {
    const off = advance();
    for (let j = 0; j < P; j++) { data[off + j * 2] = 0; data[off + j * 2 + 1] = 0; }
    tex.needsUpdate = true;
    st.emptyRun++;
    if (st.emptyRun >= L) st.count = 0; // all gone: nothing to draw
  }
  function placeMarkers() {
    const showHead = !st.live; // also on the plain bar of a track without a waveform
    playhead.visible = showHead;
    playhead.position.set(st.progress * W, barH / 2, -thick / 2);
    const pv = st.previewF;
    preview.visible = pv !== null && !st.live;
    if (preview.visible) preview.position.set(pv * W, barH / 2, -thick / 2);
    trackU.uProgress.value = st.live ? -1 : st.progress;
    trackU.uPreview.value = pv === null || st.live ? -1 : pv;
    trackU.uPlain.value = st.hasTrack && !st.live ? 0 : 1;
  }
  function playheadColor() {
    playhead.material.color.copy(col.accent).lerp(white, 0.55);
    preview.material.color.copy(col.text);
  }
  playheadColor();

  return {
    group,
    /** The whole track's waveform (parseWaveform()'s result, or the raw 2001 bytes), or null for a plain bar. */
    setTrack(wave) {
      const w = wave instanceof ArrayBuffer || ArrayBuffer.isView(wave) ? parseWaveform(wave) : wave;
      const ok = !!w?.peaks?.length;
      const { heights, bright } = ok ? trackBars(w, N) : { heights: null, bright: null };
      for (let i = 0; i < N; i++) for (let k = 0; k < VPB; k++) {
        const o = (i * VPB + k) * 3;
        barAttr[o + 1] = ok ? heights[i] : 0;
        barAttr[o + 2] = ok ? bright[i] : 0;
      }
      barBuf.needsUpdate = true;
      st.hasTrack = ok;
      placeMarkers();
    },
    /** The played share 0..1; `live` (a stream): a plain bar without a playhead. */
    setProgress(f, live = false) {
      st.live = !!live;
      st.progress = Number.isFinite(f) ? Math.min(1, Math.max(0, f)) : 0;
      placeMarkers();
    },
    /** A new live line (0..1, any length; resampled to `points`). */
    pushLive(line) {
      if (!line?.length) return;
      const recent = st.clock - st.lastPush;
      let off;
      if (st.count > 0 && st.emptyRun === 0 && recent < MIN_PUSH_S) off = st.head * P * 2; // replace the newest
      else {
        if (recent > 0.005 && recent < 0.3) st.interval = st.interval * 0.8 + recent * 0.2;
        off = advance();
        st.lastPush = st.clock;
      }
      st.emptyRun = 0;
      writeRow(off, line);
    },
    setColors(c = {}) {
      for (const k in col) if (c[k] != null) setCol(col[k], c[k]);
      playheadColor();
    },
    update(dt /*, t */) {
      if (!(dt > 0)) dt = 0;
      st.clock += Math.min(dt, 0.25);
      // no live line for a while: empty lines go in at the same pace, so the rest run out backwards
      // (lines hold still through a short dropout, then move on at the push rate)
      if (st.count > 0 && st.emptyRun === 0 && st.clock - st.lastPush > GAP_S) { pushEmpty(); st.lastPush = st.clock; }
      while (st.count > 0 && st.emptyRun > 0 && st.clock - st.lastPush >= st.interval) { pushEmpty(); st.lastPush += st.interval; }
      const frac = st.count ? Math.min(1, Math.max(0, (st.clock - st.lastPush) / st.interval)) : 0;
      fallU.uHead.value = st.head;
      fallU.uCount.value = st.count;
      fallU.uFrac.value = frac;
      fallGeo.instanceCount = st.count;
      fall.visible = st.count > 0;
    },
    /** The seek position 0..1 under the ray, or null. */
    hit(raycaster) {
      if (st.live || !raycaster) return null;
      hits.length = 0;
      raycaster.intersectObject(hitMesh, false, hits);
      if (!hits.length) return null;
      hitMesh.worldToLocal(v3.copy(hits[0].point));
      return Math.min(1, Math.max(0, (v3.x + W / 2) / W));
    },
    /** The drag-to-seek preview 0..1, or null to hide it. */
    setPreview(f) {
      st.previewF = f === null || f === undefined || !Number.isFinite(f) ? null : Math.min(1, Math.max(0, f));
      placeMarkers();
    },
    /** For tests and the integrator: the hit target, the bar's height and the ring's state. */
    get hitTarget() { return hitMesh; },
    get barHeightCm() { return barH; },
    get stats() { return { count: st.count, head: st.head, lines: L, points: P, bars: N, frac: fallU.uFrac.value, interval: st.interval }; },
    dispose() {
      for (const m of [track, fall, playhead, preview, hitMesh]) { m.geometry.dispose(); m.material.dispose(); }
      tex.dispose();
      group.removeFromParent?.();
      group.clear?.();
    },
  };
}
