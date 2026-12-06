// UI test "milkdropgui" (plugins plan, phase 3): the Milkdrop plugin (plugins/milkdrop) and the
// waveform feed. The plugin sits in the server's plugins folder; it's approved and switched on,
// the app loads it, and "Milkdrop" becomes a Now Playing view. WebGL 2 and butterchurn are
// stand-ins here (jsdom has no WebGL); everything else is real: the server's live analysis
// sends the raw waveform (?pcm=1) while the view is shown and the plugin hands it to
// "butterchurn"; presets load and change (buttons, keys, by themselves), favourites and the
// zone's pinned preset are kept in the plugin's storage; Settings → Milkdrop converts an
// uploaded .milk (the real converter) and keeps .json presets, listing files that fail.
// Without WebGL 2 the view says so. Switching the plugin off removes the view.
// The pure helpers of the plugin are checked first. Silent: the zone plays on a null output.
import "./lib.mjs";
import { createRequire } from "node:module";

const ROOT = process.argv[3];
const PLUG = `${ROOT}/plugins/milkdrop/web`;
const call = async (path, method = "GET", body) => {
  const r = await nativeFetch(`${BASE}/api${path}`, { method, headers: { "content-type": "application/json", ...authHeaders }, body: body ? JSON.stringify(body) : undefined });
  const t = await r.text();
  return { status: r.status, json: t ? JSON.parse(t) : null };
};
const until = async (cond, ms = 6000) => { for (let t = 0; t < ms; t += 50) { if (await cond()) return true; await sleep(50); } return !!(await cond()); };

// ---- the plugin's pure helpers (the module itself, imported from disk)
const M = await import(`${PLUG}/main.js`);
check("presetName: from a file name", M.presetName("packs/Geiss - Reaction  Diffusion 2.milk") === "Geiss - Reaction Diffusion 2" && M.presetName("x.json") === "x" && M.presetName("") === "Untitled");
check("isPreset: needs baseVals, strings for equations", M.isPreset({ baseVals: {}, frame_eqs_str: "" }) && !M.isPreset({}) && !M.isPreset({ baseVals: {}, frame_eqs_str: 3 }) && !M.isPreset(null));
const names = ["a", "b", "c"];
check("pickNext: in order, wrapping, both ways", M.pickNext(names, "c", { step: 1 }) === "a" && M.pickNext(names, "a", { step: -1 }) === "c" && M.pickNext(names, null, { step: 1 }) === "a");
check("pickNext: random never repeats the current one", Array.from({ length: 50 }, (_, i) => M.pickNext(names, "b", { random: true, rand: () => (i % 10) / 10 })).every((n) => n !== "b"));
const lv = M.audioLevels({ left: Uint8Array.from([0, 255]), right: Uint8Array.from([255, 255]) }, 4);
check("audioLevels: newest samples at the end, mono is the mean, silence elsewhere", [...lv.timeByteArrayL].join() === "128,128,0,255" && [...lv.timeByteArrayR].join() === "128,128,255,255" && [...lv.timeByteArray].join() === "128,128,127,255");
check("audioLevels: silence without a waveform", M.audioLevels(null, 8).timeByteArray.every((b) => b === 128));
check("storageKey: only letters, digits and . - _, stable, different texts differ", /^p\.[A-Za-z0-9.-]+$/.test(M.storageKey("p", "Geiss – Réaction: 2/3")) && M.storageKey("p", "a b") === M.storageKey("p", "a b") && M.storageKey("p", "a b") !== M.storageKey("p", "a-b") && M.storageKey("zone", "x".repeat(300)).length < 100);
check("lightMode: on, off, or by the device's memory", M.lightMode("on") && !M.lightMode("off") && M.lightMode("auto", { deviceMemory: 1 }) && !M.lightMode("auto", { deviceMemory: 4 }) && !M.lightMode("auto", {}));

// ---- stand-ins: WebGL 2 and butterchurn (the converter is the real one)
let webgl = true;
const gl = { getExtension: () => ({ loseContext() {} }) };
// (only Milkdrop's canvas: the app's own canvases keep jsdom's "no context")
const nativeGetContext = w.HTMLCanvasElement.prototype.getContext;
w.HTMLCanvasElement.prototype.getContext = function (kind, ...rest) {
  if (kind === "webgl2" && this.classList.contains("np-viz-canvas")) return webgl ? gl : null;
  return kind === "webgl2" ? null : nativeGetContext.call(this, kind, ...rest);
};
const BC = { created: 0, rate: 0, loaded: [], renders: 0, loud: 0, sizes: [] };
globalThis.butterchurn = {
  createVisualizer(ctx, canvas, opts) {
    BC.created++; BC.rate = ctx.sampleRate; BC.opts = opts;
    return {
      loadPreset(p, blend) { BC.loaded.push({ p, blend }); },
      render({ audioLevels }) {
        BC.renders++;
        if (audioLevels.timeByteArrayL.some((b) => b !== 128)) BC.loud++;
        BC.lenOk = audioLevels.timeByteArrayL.length === 1024 && audioLevels.timeByteArrayR.length === 1024;
      },
      setRendererSize(wd, ht) { BC.sizes.push([wd, ht]); },
    };
  },
};
globalThis.milkdropPresetConverter = createRequire(import.meta.url)(`${PLUG}/vendor/milkdrop-preset-converter-0.1.2.min.js`);
// the spectrum sockets the app opens
const sockets = [];
const WS = globalThis.WebSocket;
globalThis.WebSocket = class extends WS { constructor(u) { super(u); sockets.push(u); } };
// node can't import modules over http: fetch the plugin's file as the browser would and import
// its text, with import.meta.url pointing where the browser would have it
w.hearthImport = async (u) => {
  const url = new URL(u, BASE);
  const r = await nativeFetch(url);
  if (!r.ok) throw new Error(`${u}: ${r.status}`);
  const src = (await r.text()).replaceAll("import.meta.url", JSON.stringify(url.href));
  return import(`data:text/javascript;base64,${Buffer.from(src).toString("base64")}`);
};

// ---- on
const listed = (await call("/plugins")).json.plugins.find((p) => p.id === "milkdrop");
check("Milkdrop is in the plugins folder, off, asking for the waveform and storage", listed && listed.enabled === false && [...listed.missing].sort().join() === "audio.waveform,storage", JSON.stringify(listed));
check("…approved and switched on", (await call("/plugins/milkdrop", "PUT", { approve: ["audio.waveform", "storage"], enabled: true })).status === 200);

const nullZone = (await api("/zones")).find((z) => z.outputs.some((o) => o.kind === "null"));
w.localStorage.setItem("hearth.zone", nullZone.id);
w.history.replaceState(null, "", "/");
await import(fileUrl(`${WEB}/app.js`));
check("the app loads it", await until(() => w.hearthPlugins?.owners().includes("milkdrop")), w.hearthPlugins?.error("milkdrop"));

const album = (await api("/albums"))[0];
await call(`/zones/${nullZone.id}/queue`, "POST", { album_id: album.id, mode: "replace" });
await go("#/now"); await sleep(600);
$(".np-view-btns .np-display-btn").click(); await sleep(300);
const opt = $('.popover.display-panel .seg.dp-view [data-value="milkdrop:milkdrop"]');
check("Milkdrop is a Now Playing view", !!opt && text(opt) === "Milkdrop");
opt.click(); await sleep(200);
$(".backdrop")?.click(); await sleep(100);
check("…chosen: the plugin view with its canvas", await until(() => $(".np-view")?.dataset.display === "plugin" && !!$('.np-viz[data-viz="milkdrop:milkdrop"] canvas')));
check("…the app asks the server for the raw waveform", await until(() => sockets.some((u) => /\/spectrum\?pcm=1$/.test(u))), sockets.join(" "));
check("…butterchurn is made with the zone's sample rate", await until(() => BC.created === 1) && BC.rate > 0, JSON.stringify(BC.rate));
check("…and gets a preset of Hearth's own at once", await until(() => BC.loaded.length >= 1) && M.isPreset(BC.loaded[0].p) && BC.loaded[0].blend === 0);
check("…frames with the music's waveform, 1024 samples per channel", await until(() => BC.loud > 3, 8000) && BC.lenOk, JSON.stringify({ renders: BC.renders, loud: BC.loud }));

// ---- the controls
const ctl = () => $(".md-controls");
const label = () => text($(".md-controls .md-name"));
check("the controls show over the view, with the preset's name", await until(() => ctl() && !ctl().hidden && /^Hearth - /.test(label())), label());
const first = label();
$(".md-controls .md-next").click();
check("next: another preset, blended", await until(() => label() !== first && BC.loaded.length >= 2) && BC.loaded.at(-1).blend > 0, label());
const second = label();
w.document.dispatchEvent(new w.KeyboardEvent("keydown", { key: "[", bubbles: true }));
check("[ goes back", await until(() => label() === first), label());
w.document.dispatchEvent(new w.KeyboardEvent("keydown", { key: "]", bubbles: true }));
check("] goes forward", await until(() => label() === second), label());
$(".md-controls .md-random").click();
check("random: never the one shown", await until(() => BC.loaded.length >= 5) && label() !== second);

$(".md-controls .md-star").click();
const fav = label();
check("a favourite is kept for this person", await until(async () => ((await call("/plugins/milkdrop/storage/user/favorites")).json?.value || []).includes(fav)) && $(".md-controls .md-star").classList.contains("on"));
$(".md-controls .md-pin").click();
check("…and a preset pinned to the zone (shared)", await until(async () => (await call(`/plugins/milkdrop/storage/shared/${M.storageKey("zone", nullZone.id)}`)).json?.value === fav));

// ---- changing by itself (new settings restart the plugin: it starts again with the pinned preset)
const c0 = BC.created;
check("presets change by themselves after the set time", (await call("/plugins/milkdrop", "PUT", { settings: { preset_seconds: 5, blend_seconds: 1 } })).status === 200);
check("…new settings reach the view (the plugin starts again, on the zone's pinned preset)", await until(() => BC.created > c0 && label() === fav, 6000), `${BC.created} ${label()}`);
await sleep(500);
const n0 = BC.loaded.length;
check("…a new preset within the time, blended as set", await until(() => BC.loaded.length > n0, 9000) && BC.loaded.at(-1).blend === 1, String(BC.loaded.length - n0));

// ---- Settings → Appearance → Milkdrop (its own address lands there): uploading
await go("#/settings/p-milkdrop-main"); await sleep(800);
check("Settings → Appearance has Milkdrop as a section, listing the presets that come with it", await until(() => w.location.hash === "#/settings/appearance" && !!$('.plugin-section[data-plugin="milkdrop"]') && $$(".md-preset-row").length === 3) && text($(".plugin-tab")).includes("WebGL 2"), w.location.hash);
check("…and no page of its own", !$('.settings-nav a[data-page="p-milkdrop-main"]'));
const milk = readFileSync(`${ROOT}/tests/fixtures/test-preset.milk`, "utf8");
const json = readFileSync(`${PLUG}/presets/turntable.json`, "utf8");
const file = (name, body) => ({ name, text: async () => body });
const input = $('.plugin-tab input[type="file"]');
Object.defineProperty(input, "files", { value: [file("My Own - Spiral.milk", milk), file("Copied.json", json), file("Broken.json", "{nope"), file("Empty.json", "{}")], configurable: true });
input.dispatchEvent(new w.Event("change"));
check("…a .milk is converted and a .json kept", await until(() => /Added 2 presets/.test(text($(".md-upload-status")))), text($(".md-upload-status")));
check("…files that fail are listed, not fatal", $$(".md-failed li").length === 2 && /Broken/.test(text($(".md-failed"))) && /Empty: not a Milkdrop preset/.test(text($(".md-failed"))), text($(".md-failed")));
const idx = async () => ((await call("/plugins/milkdrop/storage/shared/presets")).json?.value || []);
const stored = await idx();
check("…kept in the plugin's shared storage, with an index", stored.map(([n]) => n).sort().join() === "Copied,My Own - Spiral" && stored.every(([n, k]) => k === M.storageKey("p", n)), JSON.stringify(stored));
check("…the converted preset is a butterchurn preset", M.isPreset((await call(`/plugins/milkdrop/storage/shared/${M.storageKey("p", "My Own - Spiral")}`)).json.value));
check("…the list shows 5", await until(() => $$(".md-preset-row").length === 5));
$('.md-preset-row[data-preset="Copied"] .md-remove').click();
check("…an uploaded one can be removed", await until(async () => $$(".md-preset-row").length === 4 && !(await idx()).some(([n]) => n === "Copied")) && (await call(`/plugins/milkdrop/storage/shared/${M.storageKey("p", "Copied")}`)).json.value === null);

// ---- the zone's pinned preset when the view opens again; no WebGL 2
await go("#/albums"); await sleep(300);
const c1 = BC.created, before = BC.loaded.length;
await go("#/now"); await sleep(300);
check("opening the view again starts with the zone's pinned preset", await until(() => BC.created === c1 + 1 && BC.loaded.length > before && label() === fav), label());
await go("#/albums"); await sleep(300);
webgl = false;
const c2 = BC.created;
await go("#/now"); await sleep(600);
check("without WebGL 2: no butterchurn, the view says why", BC.created === c2 && $(".np-view")?.dataset.display === "plugin" && $(".md-controls").hidden && /needs WebGL 2/.test(text($(".np-viz .md-nogl"))), text($(".md-nogl")));
webgl = true;

// ---- behind the usual Now Playing (background mode)
await go("#/now"); await sleep(600);
$(".np-view-btns .np-display-btn").click(); await sleep(300);
$('.popover.display-panel .seg.dp-view [data-value="cover"]').click(); await sleep(400);
const bgOpt = $('.popover.display-panel .seg.dp-background [data-value="milkdrop:milkdrop"]');
check("Milkdrop is offered as the Now Playing background", !!bgOpt && text(bgOpt) === "Milkdrop");
const c3 = BC.created;
bgOpt.click(); await sleep(300);
check("…the spectrum choice goes away while a visualizer is the background", !$(".popover.display-panel .seg.dp-spectrum"));
$(".backdrop")?.click(); await sleep(100);
check("…the usual view stays, with Milkdrop's canvas behind it", await until(() => $(".np-view")?.dataset.display === "cover" && $(".np-view")?.dataset.background === "viz" && !!$('.np-viz-bg[data-viz="milkdrop:milkdrop"] canvas') && !!$(".np-title")), JSON.stringify({ display: $(".np-view")?.dataset.display, bg: $(".np-view")?.dataset.background, viz: !!$(".np-viz-bg"), title: !!$(".np-title"), empty: !!$(".np-empty"), stored: w.localStorage.getItem("hearth.npBackground") }));
check("…butterchurn runs there, fed with the waveform", await until(() => BC.created > c3 && sockets.at(-1) && /pcm=1/.test(sockets.at(-1))), sockets.at(-1));
check("…its own control bar stays hidden", !ctl() || ctl().hidden);
const bgN = BC.loaded.length;
w.document.dispatchEvent(new w.KeyboardEvent("keydown", { key: "]", bubbles: true }));
check("…the keys still change the preset", await until(() => BC.loaded.length > bgN));
check("…kept in the appearance profile", w.localStorage.getItem("hearth.npBackground") === "milkdrop:milkdrop");
const c4 = BC.created;
await control2("next"); await sleep(800);
check("…a new track keeps the same visualizer running (no restart)", BC.created === c4 && !!$(".np-viz-bg canvas"), String(BC.created - c4));
$(".np-view-btns .np-display-btn").click(); await sleep(300);
$('.popover.display-panel .seg.dp-background [data-value="cover"]').click(); await sleep(300);
$(".backdrop")?.click(); await sleep(100);
check("…back to the cover: no visualizer behind, the spectrum again", await until(() => !$(".np-viz-bg") && $(".np-view")?.dataset.background !== "viz" && !!$(".np-spectrum")));

// ---- off
check("switching the plugin off", (await call("/plugins/milkdrop", "PUT", { enabled: false })).status === 200);
check("…removes the view (the usual one meanwhile)", await until(() => !w.hearthPlugins.owners().includes("milkdrop") && $(".np-view")?.dataset.display !== "plugin"), $(".np-view")?.dataset.display);
check("…and the frames no longer carry the waveform", await until(() => sockets.at(-1) && !/pcm=1/.test(sockets.at(-1))), sockets.at(-1));

await control2("stop");
check("no JS errors", errors.length === 0, errors.join(" | "));
console.log(JSON.stringify({ failures }));
process.exit(0);
