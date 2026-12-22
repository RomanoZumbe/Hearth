// "parallaxe2e" (plan/parallax.md): the Parallax view in a real headless Chromium (Docker,
// image hearth-shot) with WebGL through SwiftShader and Chromium's fake camera. On a server
// with one silent output and the plugin in its plugins folder:
//   1. switch the plugin on, play an album, pick Parallax under Display;
//   2. three.js renders frames; the mouse moves the eye; a click on the 3D "next" button skips;
//   3. ↑ raises the zone's volume, ←/→ seek, S switches the scene (and the choice is kept);
//   4. K starts the camera: MediaPipe's Face Landmarker loads from the plugin's own files
//      (no face in the fake picture: the view keeps following the mouse/drift); K stops it;
//   5. Space stays Hearth's play/pause; no JS errors or failed requests along the way.
// Screenshots of both scenes go to LOGDIR.
//   HEARTH_URL=… node tests/e2e/parallax.mjs LOGDIR
import { Browser, sleep, reporter, apiClient, counted } from "./browser.mjs";

const BASE = process.env.HEARTH_URL || "http://127.0.0.1:9350";
const OUT = process.argv[2] || ".";
const { check, done } = reporter();
const api = apiClient(BASE);
const until = async (fn, ms = 8000) => { for (let t = 0; t < ms; t += 150) { if (await fn()) return true; await sleep(150); } return !!(await fn()); };

check("the plugin is approved and switched on", (await api("/plugins/parallax", { method: "PUT", body: { approve: ["audio.spectrum", "audio.waveform", "storage"], enabled: true } })).status === 200);
const zones = (await api("/zones")).body;
const zone = zones.find((z) => z.outputs.some((o) => o.kind === "null")) || zones[0];
const albums = (await api("/albums")).body;
const album = albums.find((a) => (a.track_count || a.tracks || 3) >= 3) || albums[0];
check("an album plays in the zone, repeated (the test tracks are a few seconds long)", (await api(`/zones/${zone.id}/queue`, { method: "POST", body: { album_id: album.id, mode: "replace" } })).status < 300
  && (await api(`/zones/${zone.id}/control`, { method: "POST", body: { action: "repeat", mode: "all" } })).status < 300);
const zoneNow = async () => (await api("/zones")).body.find((z) => z.id === zone.id);

let b;
try { b = await Browser.start({ webgl: true, fakeCamera: true }); } catch (e) { check("the browser starts", false, e.message); done(); }
const p = await b.open(`${BASE}/`, { settle: 2500, width: 1280, height: 800 });
await p.eval(`localStorage.setItem("hearth.zone", ${JSON.stringify(zone.id)})`);
await p.hash("#/now", 1500);
const cv = `document.querySelector('.np-viz[data-viz="parallax:parallax"] canvas')`;
const ds = (k) => p.eval(`${cv}?.dataset.${k} || ""`);

// ---- 1. pick the view
try {
  await p.click(".np-view-btns .np-display-btn");
  await p.click('.popover.display-panel .seg.dp-view [data-value="parallax:parallax"]');
  await p.key("Escape");
} catch (e) { check(`Display → Parallax: ${e.message}`, false); }
check("1. Parallax is the Now Playing view, with its canvas", await p.until(`!!${cv}`));
check("…WebGL 2 works here (no 'needs WebGL' note)", !(await p.eval(`!!document.querySelector(".plx-note")`)));

// ---- 2. rendering, the mouse, a 3D click
check("2. three.js renders frames", await until(async () => +(await ds("plxFrames")) > 30, 15000), await ds("plxFrames"));
check("…the shelf scene first", (await ds("plxScene")) === "shelf");
await p.screenshot(`${OUT}/parallax-shelf.png`);
const box = await p.eval(`(() => { const r = ${cv}.getBoundingClientRect(); return { x: r.left, y: r.top, w: r.width, h: r.height }; })()`);
await p.send("Input.dispatchMouseEvent", { type: "mouseMoved", x: box.x + box.w * 0.85, y: box.y + box.h * 0.2 });
check("…the mouse moves the eye (no camera yet)", await until(async () => (await ds("plxSource")) === "mouse"), await ds("plxSource"));
await p.screenshot(`${OUT}/parallax-shelf-mouse.png`);
const before = await zoneNow();
const at = await p.eval(`${cv}.plxWhere("next")`);
check("…the scene has a 3D 'next' button on the canvas", !!at && at.x > box.x && at.x < box.x + box.w && at.y > box.y && at.y < box.y + box.h, JSON.stringify(at));
if (at) for (const type of ["mouseMoved", "mousePressed", "mouseReleased"]) await p.send("Input.dispatchMouseEvent", { type, x: at.x, y: at.y, button: "left", clickCount: 1 });
const nextOf = (i, n) => (i + 1) % n;
check("…a click on it skips to the next track", await until(async () => { const z = await zoneNow(); return z.index === nextOf(before.index ?? 0, before.queue.length) || z.index === nextOf((before.index ?? 0) + 1, before.queue.length); }, 3000), JSON.stringify({ before: before.index, now: (await zoneNow()).index }));
check("…and no stray text below the canvas", !(await p.eval(`/\bnull\b/.test(document.querySelector(".np-view")?.innerText || "")`)));

// ---- 3. keys
const vol0 = Math.round((await zoneNow()).outputs.reduce((a, o) => a + o.volume, 0) / (await zoneNow()).outputs.length);
await p.key("ArrowUp", "ArrowUp");
check("3. ↑ raises the zone's volume by 5", await until(async () => { const z = await zoneNow(); return Math.round(z.outputs.reduce((a, o) => a + o.volume, 0) / z.outputs.length) === Math.min(100, vol0 + 5); }), String(vol0));
await p.key("s", "KeyS");
check("…S switches to the floating planes", await until(async () => (await ds("plxScene")) === "planes"));
check("…and the choice is kept in this browser", (await p.eval(`localStorage.getItem("parallax.scene")`)) === '"planes"');
await sleep(1200);
await p.screenshot(`${OUT}/parallax-planes.png`);

// ---- 4. the camera (Chromium's fake picture: no face)
await p.key("k", "KeyK");
check("4. K switches the camera on", await until(async () => (await ds("plxCamera")) === "on", 10000), await ds("plxCamera"));
check("…the calibration opens on first use", await p.until(`!!document.querySelector(".plx-cal")`, 6000), await p.eval(`JSON.stringify({ cal: localStorage.getItem("parallax.calibration"), cam: localStorage.getItem("parallax.camera"), host: !!document.querySelector(".np-viz") })`));
await p.key("Escape");
check("…Escape closes it", await p.until(`!document.querySelector(".plx-cal")`, 3000));
check("…MediaPipe's face model loads from the plugin's files (GPU or CPU)", await until(async () => /^(GPU|CPU)$/.test(await ds("plxFace")), 30000), await ds("plxFace"));
check("…while the wizard covers the view and no face is seen, the view drifts", (await ds("plxSource")) === "drift" || (await ds("plxSource")) === "mouse", await ds("plxSource"));
await p.send("Input.dispatchMouseEvent", { type: "mouseMoved", x: box.x + box.w * 0.2, y: box.y + box.h * 0.6 });
check("…no face in the picture: the mouse moves the view again", await until(async () => (await ds("plxSource")) === "mouse"), await ds("plxSource"));
await p.key("k", "KeyK");
check("…K switches it off again", await until(async () => (await ds("plxCamera")) === "off"));

// ---- 5. Space stays Hearth's
const st0 = (await zoneNow()).state;
await p.key(" ", "Space");
check("5. Space is Hearth's play/pause (toggled once)", await until(async () => (await zoneNow()).state !== st0), `${st0} → ${(await zoneNow()).state}`);

// MediaPipe's WASM writes its start-up notes to console.error: not faults
const problems = counted(p.problems, BASE).filter((x) => !(x.kind === "console" && /^(INFO|W\d+|I\d+)[: ]|XNNPACK|TensorFlow Lite/.test(x.text)));
check("no JS errors or failed requests", problems.length === 0, JSON.stringify(problems.slice(0, 6)));
await p.close();
b.stop();
done();
