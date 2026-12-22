// UI test "parallaxgui" (plan/parallax.md): the Parallax plugin (plugins/parallax) in the web
// app. The plugin sits in the server's plugins folder; it's approved and switched on, the app
// loads it, and "Parallax" becomes a Now Playing view. jsdom has no WebGL: the view says so
// (the real rendering is checked in a real Chromium by tests/e2e/parallax.mjs). Checked here:
// the pure helpers of main.js, projection.js and colors.js; the view offered and chosen; its
// Settings tab with the admin's gesture switches; Hearth's own keys left to the app; never on
// a kiosk screen; switching the plugin off removes the view. Silent: a null output.
import "./lib.mjs";
import { pathToFileURL } from "node:url";

const ROOT = process.argv[3];
const PLUG = `${ROOT}/plugins/parallax/web`;
const call = async (path, method = "GET", body) => {
  const r = await nativeFetch(`${BASE}/api${path}`, { method, headers: { "content-type": "application/json", ...authHeaders }, body: body ? JSON.stringify(body) : undefined });
  const t = await r.text();
  return { status: r.status, json: t ? JSON.parse(t) : null };
};
const until = async (cond, ms = 6000) => { for (let t = 0; t < ms; t += 50) { if (await cond()) return true; await sleep(50); } return !!(await cond()); };

// ---- pure helpers
const M = await import(`${PLUG}/main.js`);
const P = await import(`${PLUG}/view/projection.js`);
const C = await import(`${PLUG}/colors.js`);
const zone = { index: 1, queue: [{ title: "a" }, { title: "b" }, { title: "c" }, { title: "d" }], outputs: [{ volume: 40 }, { volume: 61 }] };
check("upNext: what follows the current item, with its queue index", JSON.stringify(M.upNext(zone, 2).map((i) => [i.title, i.queueIndex])) === '[["c",2],["d",3]]' && M.upNext(zone, 9).length === 2 && M.upNext({ queue: [] }, 3).length === 0 && M.upNext(null, 3).length === 0);
check("upNext: with repeat all it goes on at the top, never the current one twice", JSON.stringify(M.upNext({ ...zone, index: 2, repeat: "all" }, 5).map((i) => i.queueIndex)) === "[3,0,1]" && M.upNext({ ...zone, index: 3 }, 3).length === 0);
check("upNext: nothing playing yet starts at the top", M.upNext({ index: null, queue: [{ title: "x" }] }, 3)[0]?.queueIndex === 0);
check("zoneVolume: the mean of the outputs, as the app shows it", M.zoneVolume(zone) === 51 && M.zoneVolume({ outputs: [] }) === 0);
check("livePosition: moves on while playing, stands still on pause", M.livePosition({ ms: 1000, at: 0 }, true, 500) === 1500 && M.livePosition({ ms: 1000, at: 0 }, false, 500) === 1000 && M.livePosition(null, true, 9) === 0);
check("pinchVolume: up is louder, clamped to 0–100", M.pinchVolume(50, 4) === 60 && M.pinchVolume(50, -40) === 0 && M.pinchVolume(95, 10) === 100);
check("sleeveLift: pulled about 8 cm towards you is all the way out", M.sleeveLift(0) === 0 && M.sleeveLift(4) === 0.5 && M.sleeveLift(20) === 1 && M.sleeveLift(-3) === 0);
check("gesturesEnabled: the admin's switch wins over the device's", JSON.stringify(M.gesturesEnabled({ gesture_volume: false }, { gestures: { swipe: false } })) === JSON.stringify({ swipe: false, palm: true, pinch: true, volume: false }));
check("lightMode: on, off, or by the device", M.lightMode("on") && !M.lightMode("off") && M.lightMode("auto", { deviceMemory: 1 }) && !M.lightMode("auto", { deviceMemory: 8, hardwareConcurrency: 8 }));
const key = (k, o = {}) => M.keyAction({ key: k, shiftKey: false, ctrlKey: false, metaKey: false, altKey: false, target: null, ...o });
check("keys: Hearth's own stay with the app (Space, Shift+←/→, C)", key(" ") === null && key("ArrowLeft", { shiftKey: true }) === null && key("ArrowRight", { shiftKey: true }) === null && key("c") === null && key("v") === null && key("w") === null && key("f") === null);
check("keys: ←/→ seek, ↑/↓ volume, S scene, K camera, Shift+C centre", key("ArrowLeft").seek === -10000 && key("ArrowRight").seek === 10000 && key("ArrowUp").volume === 5 && key("ArrowDown").volume === -5 && key("s") === "scene" && key("K") === "camera" && key("C", { shiftKey: true }) === "recenter");
check("keys: never while typing or with Ctrl", key("s", { target: { closest: () => ({}) } }) === null && key("s", { ctrlKey: true }) === null);
check("coverUrl: the service's picture, else the album's art", M.coverUrl({ art_url: "http://x/y.jpg", album_id: 3 }) === "http://x/y.jpg" && M.coverUrl({ album_id: 3 }) === "/api/albums/3/art" && M.coverUrl({}) === null);
const f = P.frustum({ x: 0, y: 0, z: 60 }, { widthCm: 30, heightCm: 20 }, 1);
check("frustum: centred eye → symmetric, through the window's edges", Math.abs(f.left + 0.25) < 1e-9 && Math.abs(f.right - 0.25) < 1e-9 && Math.abs(f.top - 1 / 6) < 1e-9 && Math.abs(f.bottom + 1 / 6) < 1e-9);
const g = P.frustum({ x: 10, y: -5, z: 30 }, { widthCm: 30, heightCm: 20 }, 3);
check("frustum: an eye to the right and low → skewed the other way", Math.abs(g.left + 2.5) < 1e-9 && Math.abs(g.right - 0.5) < 1e-9 && Math.abs(g.top - 1.5) < 1e-9 && Math.abs(g.bottom + 0.5) < 1e-9);
const win = P.windowRect({ left: 0, top: 100, width: 960, height: 540 }, { width: 1920, height: 1080, left: 0, top: 0 }, { widthCm: 60 });
check("windowRect: the canvas's size and place on the screen in cm", Math.abs(win.widthCm - 30) < 1e-9 && Math.abs(win.heightCm - 16.875) < 1e-9 && Math.abs(win.offsetCm.x + 15) < 1e-9 && Math.abs(win.offsetCm.y - (540 - 370) / 32) < 1e-9);
check("eyeInWindow: the tracker's eye relative to the window", JSON.stringify(P.eyeInWindow({ x: 0, y: 0, z: 50 }, { offsetCm: { x: -15, y: 5 } })) === '{"x":15,"y":-5,"z":50}');
const px = (r, g2, b, n) => Array.from({ length: n }, () => [r, g2, b, 255]).flat();
check("accentOf: the cover's saturated pixels, null for a grey cover", C.accentOf(px(200, 40, 40, 20)) === "rgb(200,40,40)" && C.accentOf(px(120, 120, 120, 30)) === null);

// ---- a kiosk screen never gets the view (P15)
{
  let added = 0;
  M.activate({ kiosk: { output: "x", bridge: "y" }, ui: {}, settings: { values: () => ({}), tab() { added++; } }, visualizers: { add() { added++; } } });
  check("never on a bridge's kiosk screen: nothing registered", added === 0);
  M.deactivate();
}

// node can't import modules over http: fetch the plugin's file as the browser would and import
// its text, with import.meta.url pointing where the browser would have it; the plugin's own
// relative imports go to the files on disk
w.hearthImport = async (u) => {
  const url = new URL(u, BASE);
  const r = await nativeFetch(url);
  if (!r.ok) throw new Error(`${u}: ${r.status}`);
  const dir = pathToFileURL(`${PLUG}/`).href;
  const src = (await r.text()).replaceAll("import.meta.url", JSON.stringify(url.href))
    .replace(/(from\s+|import\()(["'])\.\//g, (_, a, q) => `${a}${q}${dir}`);
  return import(`data:text/javascript;base64,${Buffer.from(src).toString("base64")}`);
};

// ---- on
const listed = (await call("/plugins")).json.plugins.find((p) => p.id === "parallax");
check("Parallax is in the plugins folder, off, asking for the live audio and storage", listed && listed.enabled === false && [...listed.missing].sort().join() === "audio.spectrum,audio.waveform,storage", JSON.stringify(listed));
check("…approved and switched on", (await call("/plugins/parallax", "PUT", { approve: ["audio.spectrum", "audio.waveform", "storage"], enabled: true })).status === 200);

const nullZone = (await api("/zones")).find((z) => z.outputs.some((o) => o.kind === "null"));
w.localStorage.setItem("hearth.zone", nullZone.id);
w.history.replaceState(null, "", "/");
await import(`${WEB}/app.js`);
check("the app loads it", await until(() => w.hearthPlugins?.owners().includes("parallax")), w.hearthPlugins?.error("parallax"));

const album = (await api("/albums"))[0];
await call(`/zones/${nullZone.id}/queue`, "POST", { album_id: album.id, mode: "replace" });
await go("#/now"); await sleep(600);
$(".np-view-btns .np-display-btn").click(); await sleep(300);
const opt = $('.popover.display-panel .seg.dp-view [data-value="parallax:parallax"]');
check("Parallax is a Now Playing view", !!opt && text(opt) === "Parallax");
opt?.click(); await sleep(200);
$(".backdrop")?.click(); await sleep(100);
check("…chosen: the plugin view with its canvas", await until(() => $(".np-view")?.dataset.display === "plugin" && !!$('.np-viz[data-viz="parallax:parallax"] canvas')));
check("…without WebGL 2 it says so", await until(() => /needs WebGL 2/.test(text($(".plx-note")))), text($(".np-viz")));
check("…and is not offered as a background (it is a view of its own)", !$('.popover.display-panel .seg.dp-background [data-value="parallax:parallax"]'));

// Space stays Hearth's play/pause (sent once, not again by the plugin)
const sent = [];
const origFetch = globalThis.fetch;
globalThis.fetch = (u, init) => { if (/\/control$/.test(String(u)) && init?.body) sent.push(JSON.parse(init.body).action); return origFetch(u, init); };
w.fetch = globalThis.fetch;
w.document.dispatchEvent(new w.KeyboardEvent("keydown", { key: " ", bubbles: true }));
await sleep(300);
check("Space is Hearth's play/pause, sent once", sent.filter((a) => a === "play_pause").length === 1, JSON.stringify(sent));
globalThis.fetch = origFetch; w.fetch = origFetch;

// ---- Settings: this device's gestures, within the admin's switches
check("the admin switches the volume gesture off for everyone", (await call("/plugins/parallax", "PUT", { settings: { gesture_volume: false } })).status === 200);
await until(() => w.hearthPlugins?.owners().includes("parallax"));
await go("#/settings/p-parallax-main"); await sleep(800);
const tab = () => $(".plugin-tab") || $('[data-plugin="parallax"]');
check("Settings has Parallax's page: gestures and drift for this device", await until(() => /Gestures on this device/.test(text(tab())) && /Drift slowly/.test(text(tab()))), w.location.hash + " " + text(tab()).slice(0, 200));
check("…the gesture the admin switched off is shown off for everyone", /volume \(switched off for everyone\)/.test(text(tab())));
const swipeBox = [...(tab()?.querySelectorAll("label") || [])].find((l) => /Swipe/.test(text(l)))?.querySelector("input");
swipeBox && (swipeBox.checked = false, swipeBox.dispatchEvent(new w.Event("change")));
check("…a device's own choice is kept in this browser", JSON.parse(w.localStorage.getItem("parallax.device") || "{}").gestures?.swipe === false);

// ---- off
check("switched off", (await call("/plugins/parallax", "PUT", { enabled: false })).status === 200);
check("…the view is gone from the app", await until(() => !w.hearthPlugins?.owners().includes("parallax")));

check("no JS errors", errors.length === 0, errors.join(" | "));
console.log(JSON.stringify({ failures }));
process.exit(0);
