// Parallax plugin: the wave bar and live waterfall (plugins/parallax/web/view/wave.js). No
// server and no WebGL: the pure helpers are checked with made-up data, then createWave runs
// with the real three.js (vendored) without rendering: geometry, ring buffer, run-out, colours,
// seek hits and dispose.
//
//   node tests/ui/parallax-wave.mjs
import { fileURLToPath } from "node:url";

const ROOT = fileURLToPath(new URL("../..", import.meta.url));
const PLUG = `${ROOT}/plugins/parallax/web`;
let failed = 0, passed = 0;
const check = (name, ok, extra = "") => {
  if (ok) { passed++; console.log(`ok   ${name}`); } else { failed++; console.log(`FAIL ${name}${extra ? ` (${extra})` : ""}`); }
};
const near = (a, b, e = 1e-4) => Math.abs(a - b) <= e;

const M = await import(`${PLUG}/view/wave.js`);

// ---- parseWaveform
const blob = new Uint8Array(2001);
blob[0] = 2;
for (let i = 0; i < 1000; i++) { blob[1 + i] = i < 500 ? 255 : 0; blob[1001 + i] = i % 2 ? 255 : 51; }
const pw = M.parseWaveform(blob.buffer);
check("parseWaveform: 2001 bytes → 1000 levels and 1000 brightness values", pw && pw.peaks.length === 1000 && pw.bright.length === 1000);
check("parseWaveform: version byte and its dB range (1: 30 dB, ≥2: 60 dB)", pw.version === 2 && pw.range === 60 && M.parseWaveform(Uint8Array.from(blob, (b, i) => (i === 0 ? 1 : b))).range === 30);
check("parseWaveform: bytes scale to 0..1", pw.peaks[0] === 1 && pw.peaks[999] === 0 && near(pw.bright[0], 0.2) && pw.bright[1] === 1);
check("parseWaveform: wrong size, version 0 or no data → null", M.parseWaveform(new ArrayBuffer(2000)) === null && M.parseWaveform(new Uint8Array(2002)) === null && M.parseWaveform(new Uint8Array(2001)) === null && M.parseWaveform(null) === null && M.parseWaveform("x") === null);
check("parseWaveform: a Uint8Array view into a bigger buffer", (() => { const big = new Uint8Array(3000); big.set(blob, 500); return M.parseWaveform(big.subarray(500, 2501))?.peaks[0] === 1; })());

// ---- trackBars
const tb = M.trackBars(pw, 100);
check("trackBars: n bars, loud half high, silent half zero", tb.heights.length === 100 && tb.heights[10] > 0.9 && tb.heights[90] === 0);
check("trackBars: brightness per bar is the mean", near(tb.bright[0], 0.6, 1e-3));
check("trackBars: no waveform → zeros", M.trackBars(null, 8).heights.every((h) => h === 0));

// ---- resample
const up = M.resample([0, 10], 5);
check("resample: up, linear, endpoints kept", up.length === 5 && [...up].join() === "0,2.5,5,7.5,10");
const down = M.resample([1, 3, 5, 7, 9, 11], 3);
check("resample: down, bin averages", down.length === 3 && [...down].join() === "2,6,10");
const frac = M.resample([0, 0, 3, 3, 3], 2);
check("resample: down with fractional bins (weighted)", near(frac[0], (0 + 0 + 0.5 * 3) / 2.5) && near(frac[1], 3));
check("resample: same length copies, constant stays constant", [...M.resample([4, 5, 6], 3)].join() === "4,5,6" && M.resample(new Float32Array(1000).fill(0.3), 128).every((v) => near(v, 0.3)));
check("resample: empty input → zeros, n = 0 → empty, one value → filled", M.resample([], 4).join() === "0,0,0,0" && M.resample([1, 2], 0).length === 0 && M.resample([7], 3).join() === "7,7,7");

// ---- liveLine: spectrum
const db = Float32Array.from({ length: 72 }, (_, i) => -96 + i); // −96 … −25 dBFS
const sl = M.liveLine({ bands: db }, 128, "spectrum");
check("liveLine spectrum: n points, 0..1", sl.length === 128 && sl.every((v) => v >= 0 && v <= 1));
check("liveLine spectrum: dB below the floor → 0, rising bands rise", sl[0] === 0 && sl[127] > sl[100] && near(sl[127], (-25 - M.LIVE_DB_LO) / (M.LIVE_DB_HI - M.LIVE_DB_LO)));
check("liveLine spectrum: silence (−96 dB everywhere) is a flat zero line", M.liveLine({ bands: new Float32Array(72).fill(-96) }, 64).every((v) => v === 0));
check("liveLine spectrum: loud bands clamp at 1", M.liveLine({ bands: [-5, -3, -1] }, 4).every((v) => v === 1));
check("liveLine spectrum: `levels` works like `bands`, 0..1 values are kept", [...M.liveLine({ levels: [0, 0.5, 1] }, 3)].join() === "0,0.5,1");
const edges = Array.from({ length: 73 }, (_, i) => 20 * 1000 ** (i / 72));
const centers = edges.slice(0, -1).map((lo, i) => Math.sqrt(lo * edges[i + 1]));
const withC = M.liveLine({ bands: db, centers }, 72);
check("liveLine spectrum: log-spaced centres keep the bands as they are", withC.every((v, i) => near(v, M.liveLine({ bands: [db[i]] }, 1)[0], 1e-3)));
const linC = Array.from({ length: 64 }, (_, i) => (i + 1) * 300); // linear FFT bins
const lin = M.liveLine({ bands: Float32Array.from(linC, (f) => (f < 1000 ? -20 : -90)), centers: linC }, 32);
check("liveLine spectrum: linear bins are spread in log frequency (lows get more room)", lin.slice(0, 4).every((v) => v > 0.8) && lin[31] === 0);
check("liveLine spectrum: null, no bands, n = 0 → null", M.liveLine(null, 8) === null && M.liveLine({}, 8) === null && M.liveLine({ bands: [] }, 8) === null && M.liveLine({ bands: db }, 0) === null);
check("liveLine spectrum: NaN/−Infinity bands → 0", (() => { const x = M.liveLine({ bands: [NaN, -Infinity, -12] }, 3); return x[0] === 0 && x[1] === 0 && x[2] === 1; })());

// ---- liveLine: scope
const silence = { left: new Uint8Array(1024).fill(128), right: new Uint8Array(1024).fill(128) };
const sc0 = M.liveLine(silence, 128, "scope");
check("liveLine scope: silence is a flat line at 0.5", sc0.length === 128 && sc0.every((v) => v === 0.5));
const sine = Uint8Array.from({ length: 1024 }, (_, i) => Math.round(128 + 127 * Math.sin((i - 37) / 16)));
const sc = M.liveLine({ left: sine, right: sine }, 64, "scope");
check("liveLine scope: a sine spans around 0.5, within 0..1", Math.max(...sc) > 0.9 && Math.min(...sc) < 0.1 && sc.every((v) => v >= 0 && v <= 1));
check("liveLine scope: starts at a rising zero crossing", sc[0] >= 0.5 && sc[0] < 0.7 && sc[2] > sc[0]);
const lr = M.liveLine({ left: new Uint8Array(256).fill(255), right: new Uint8Array(256).fill(1) }, 8, "scope");
check("liveLine scope: mono is the mean of both channels", lr.every((v) => near(v, 0.5, 1e-9)));
check("liveLine scope: one channel only works too", M.liveLine({ left: new Uint8Array(64).fill(255) }, 4, "scope").every((v) => near(v, 1, 0.01)));
check("liveLine scope: null or empty → null", M.liveLine(null, 8, "scope") === null && M.liveLine({ left: new Uint8Array(0), right: new Uint8Array(0) }, 8, "scope") === null);

// ---- cssColor
check("cssColor: hex forms", M.cssColor("#fff").join() === "1,1,1,1" && M.cssColor("#00000080")[3] === 128 / 255 && M.cssColor("#ff8000").slice(0, 3).map((v) => Math.round(v * 255)).join() === "255,128,0");
check("cssColor: rgb()/rgba(), comma and space syntax", M.cssColor("rgb(255, 0, 0)").join() === "1,0,0,1" && M.cssColor("rgba(0 255 0 / 50%)").join() === "0,1,0,0.5");
check("cssColor: rubbish → null (no DOM here)", M.cssColor("nope") === null && M.cssColor(null) === null && M.cssColor("#12") === null);

// ---- createWave with the real three.js, no renderer
const THREE = await import(`${PLUG}/vendor/three-0.188.0/three.module.js`);
const wave = M.createWave(THREE, { widthCm: 30, heightCm: 6, depthCm: 40 });
const s0 = wave.stats;
check("createWave: a group, 120 lines × 128 points by default, 60 lines in light mode", wave.group instanceof THREE.Group && s0.lines === 120 && s0.points === 128 && M.createWave(THREE, { widthCm: 10, heightCm: 3, light: true }).stats.lines === 60);
const fall = wave.group.getObjectByName("wave-waterfall"), track = wave.group.getObjectByName("wave-track");
check("createWave: one instanced waterfall mesh and one track bar mesh", fall?.geometry instanceof THREE.InstancedBufferGeometry && track?.isMesh && fall.material.isShaderMaterial);
check("waterfall: empty at first (no instances, hidden)", (wave.update(0.016, 0), fall.geometry.instanceCount === 0 && !fall.visible));
const line = new Float32Array(128).fill(0.5);
const tex = fall.material.uniforms.uData.value;
const ver0 = tex.version;
wave.pushLive(line); wave.update(1 / 30, 0);
check("pushLive: one line drawn, texture flagged for upload", fall.geometry.instanceCount === 1 && fall.visible && tex.version > ver0);
const row = wave.stats.head;
check("pushLive: the row holds the values and the 'present' flag", tex.image.data[row * 128 * 2] === 128 && tex.image.data[row * 128 * 2 + 1] === 255);
for (let i = 0; i < 200; i++) { wave.pushLive(line); wave.update(1 / 30, 0); }
check("ring buffer: count stops at the number of lines, the head wraps", wave.stats.count === 120 && wave.stats.head >= 0 && wave.stats.head < 120);
check("ring buffer: the push interval is learned (~1/30 s)", near(wave.stats.interval, 1 / 30, 0.003));
wave.pushLive(line); wave.update(1 / 60, 0);
check("update: smooth scroll between pushes (0 < frac < 1)", wave.stats.frac > 0.3 && wave.stats.frac < 0.7, wave.stats.frac);
wave.update(1 / 30, 0);
const h0 = wave.stats.head;
wave.pushLive(line); wave.pushLive(line);
check("pushLive: two pushes in the same frame replace the newest line", wave.stats.head === (h0 + 1) % 120);
// short lines are resampled into the row
wave.update(1 / 30, 0); wave.pushLive(Float32Array.of(0, 1));
const r2 = wave.stats.head * 256;
check("pushLive: other lengths are resampled (0 → 1 across the row)", tex.image.data[r2] === 0 && tex.image.data[r2 + 127 * 2] === 255 && tex.image.data[r2 + 64 * 2] > 100);
// run-out: no data for > 0.5 s, then the lines leave at the back
wave.update(0.3, 0);
check("run-out: a short gap holds the lines", wave.stats.count === 120 && fall.visible);
let steps = 0;
while (fall.geometry.instanceCount > 0 && steps < 1000) { wave.update(1 / 60, 0); steps++; }
check("run-out: after the gap the waterfall empties within ~4 s (120 lines at 30/s)", fall.geometry.instanceCount === 0 && !fall.visible && steps / 60 > 3 && steps / 60 < 5.5, `${(steps / 60).toFixed(2)} s`);
wave.pushLive(line); wave.update(1 / 30, 0);
check("run-out: new data starts again from one line", fall.geometry.instanceCount === 1);

// track bar
const bar = track.geometry.getAttribute("aBar");
wave.setTrack(pw);
check("setTrack: bar heights from the waveform (first half loud, second silent)", bar.array[1] > 0.9 && bar.array[(bar.count - 1) * 3 + 1] === 0 && track.material.uniforms.uPlain.value === 0);
wave.setTrack(blob.buffer);
check("setTrack: the raw 2001 bytes work too", bar.array[1] > 0.9);
wave.setProgress(0.25);
const ph = wave.group.getObjectByName("wave-playhead");
check("setProgress: played share and playhead at 25 %", track.material.uniforms.uProgress.value === 0.25 && ph.visible && near(ph.position.x, 7.5));
wave.setProgress(0.5, true);
check("setProgress live: plain bar, no playhead, nothing lit", !ph.visible && track.material.uniforms.uPlain.value === 1 && track.material.uniforms.uProgress.value === -1);
wave.setProgress(2);
check("setProgress: clamped to 0..1", track.material.uniforms.uProgress.value === 1);
wave.setTrack(null);
check("setTrack(null): plain bar", track.material.uniforms.uPlain.value === 1 && bar.array[1] === 0);

// seek: a ray from the viewer through the bar
wave.group.position.set(-15, -10, -1.5);
wave.group.updateMatrixWorld(true);
const ray = new THREE.Raycaster();
const aim = (xWorld, yWorld) => { ray.set(new THREE.Vector3(0, 0, 60), new THREE.Vector3(xWorld, yWorld, -1.5).sub(new THREE.Vector3(0, 0, 60)).normalize()); return wave.hit(ray); };
const barMid = -10 + wave.barHeightCm / 2;
check("hit: the seek position under the ray (left end, middle, right end)", near(aim(-15, barMid), 0, 0.01) && near(aim(0, barMid), 0.5, 0.01) && near(aim(14.7, barMid), 0.99, 0.01));
check("hit: off the bar → null", aim(0, 10) === null && aim(40, barMid) === null);
wave.setProgress(0.5, true);
check("hit: no seeking on a live stream", aim(0, barMid) === null);
wave.setProgress(0.2);
wave.setPreview(0.6);
const pv = wave.group.getObjectByName("wave-preview");
check("setPreview: marker at 60 %, preview uniform set", pv.visible && near(pv.position.x, 18) && track.material.uniforms.uPreview.value === 0.6);
wave.setPreview(null);
check("setPreview(null): hidden", !pv.visible && track.material.uniforms.uPreview.value === -1);

// colours
wave.setColors({ accent: "#ff0000", bg: "rgb(0, 0, 255)", text2: "garbage" });
const U = fall.material.uniforms;
check("setColors: CSS strings into the shared uniforms (linear), bad ones ignored", U.uAccent.value.r === 1 && U.uAccent.value.g === 0 && U.uBg.value.b === 1 && track.material.uniforms.uAccent.value === U.uAccent.value && track.material.uniforms.uRest.value.r > 0);

// raycasting the whole group only finds the hit plane
wave.setProgress(0.2);
ray.set(new THREE.Vector3(3, barMid, 60), new THREE.Vector3(0, 0, -1));
const all = ray.intersectObject(wave.group, true);
check("raycast on the group: only the seek target answers (userData.action = seek)", all.length === 1 && all[0].object.userData.action === "seek");

// no allocation in the hot path: pushLive/update reuse their buffers
const dataRef = tex.image.data;
for (let i = 0; i < 50; i++) { wave.pushLive(line); wave.update(1 / 30, 0); }
check("ring buffer: the same texture buffer throughout", tex.image.data === dataRef && fall.material.uniforms.uData.value === tex);

// dispose
let disposed = 0;
for (const o of [fall, track]) { o.geometry.addEventListener("dispose", () => disposed++); o.material.addEventListener("dispose", () => disposed++); }
tex.addEventListener("dispose", () => disposed++);
const parent = new THREE.Group(); parent.add(wave.group);
wave.dispose();
check("dispose: geometries, materials and the texture freed, the group detached", disposed === 5 && !wave.group.parent);

// shaders parse at least as strings with the expected uniforms
check("shaders: the waterfall reads its ring row and fades with depth", /uHead/.test(fall.material.vertexShader) && /vAlpha/.test(fall.material.fragmentShader));

console.log(`\n${passed} passed, ${failed} failed`);
console.log(JSON.stringify({ failures: failed }));
process.exit(failed ? 1 : 0);
