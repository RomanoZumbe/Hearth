// UI test "zonectlgui" (UI plan phase 4): the zone control in the player bar, set up under
// Settings → Layout → Zone control: its parts, the button / chips / compact styles, the width,
// chips that switch zones (and open the zone panel when held), only playing zones, presets,
// all kept in the appearance profile's layout.
import "./lib.mjs";

w.FontFace = class { constructor(f, s, d) { Object.assign(this, { family: f, source: s, desc: d }); } load() { return Promise.resolve(this); } };
globalThis.FontFace = w.FontFace;
Object.defineProperty(w.document, "fonts", { value: { add() {}, delete() {} } });
const zones = await api("/zones");
const z1 = zones.find((z) => z.name === "Virtual Output 1"), z2 = zones.find((z) => z.name === "Virtual Output 2");
w.localStorage.setItem("hearth.zone", z1.id);
w.history.replaceState(null, "", "/");
await import(fileUrl(`${WEB}/app.js`));
await sleep(1500);
const until = async (cond, ms = 4000) => { for (let t = 0; t < ms && !cond(); t += 50) await sleep(50); return cond(); };
const untilAsync = async (cond, ms = 5000) => { for (let t = 0; t < ms; t += 100) { if (await cond()) return true; await sleep(100); } return false; };
const profile = async () => (await (await nativeFetch(`${BASE}/api/appearance/profiles/default`, { headers: authHeaders })).json()).data;
const post = (p, b) => nativeFetch(BASE + "/api" + p, { method: "POST", headers: { "content-type": "application/json", ...authHeaders }, body: JSON.stringify(b) });
const ctl = () => $("#player .zone-ctl");
const row = (item) => $(`.layout-list[data-slot="zone"] .device-row[data-item="${item}"]`);
const toggle = async (item) => { const i = row(item).querySelector('input[type="checkbox"]'); i.checked = !i.checked; i.dispatchEvent(new w.Event("change")); await sleep(300); };
const opt = (key, value) => $(`.zone-layout .seg[data-key="${key}"] [data-value="${value}"]`);

// the default: a button with icon, name and arrow
check("default: a button with the zone's icon, name and arrow", await until(() => !!ctl()?.querySelector(".zone-btn")) && text(ctl().querySelector(".zn")) === "Virtual Output 1" && !!ctl().querySelector(".zone-icon") && !ctl().querySelector(".zc-track"));
await go("#/settings/layout"); await sleep(600);
check("Settings → Layout: a Zone control section with its parts", !!row("track") && !!row("pulse") && !!row("group") && !!row("volume") && text($$(".section-title").find((t) => text(t) === "Zone control")) === "Zone control");
check("…and its style, phone style and width", !!opt("zone.style", "chips") && !!opt("zone.mobile", "compact") && !!opt("zone.width", "wide"));

// parts: what plays there, a pulse, the volume
const album = (await api("/albums"))[0];
await post(`/zones/${z1.id}/queue`, { album_id: album.id, mode: "replace" });
await toggle("track"); await toggle("pulse"); await toggle("volume");
check("parts switched on: what plays there", await until(() => text(ctl().querySelector(".zc-track")).length > 0, 6000), text(ctl()));
check("…a pulse while it plays", await until(() => !!ctl().querySelector(".zc-pulse")));
check("…its volume", /^\d+$/.test(text(ctl().querySelector(".zc-vol"))));
check("…saved in the profile's layout", await untilAsync(async () => ((await profile()).layout?.zone || []).join() === "icon,name,chevron,track,pulse,volume"), (await profile()).layout);
await toggle("name");
check("name off: the button still says which zone (title), icon shown", !ctl().querySelector(".zn") && /Virtual Output 1/.test(ctl().querySelector(".zone-btn").title));
await toggle("name");

// chips: every zone, tap to switch, hold for the zone panel
opt("zone.style", "chips").click(); await sleep(300);
check("chips: every zone side by side", await until(() => ctl()?.querySelectorAll(".zc-chip").length === zones.length), ctl()?.querySelectorAll(".zc-chip").length);
check("…the selected one marked", ctl().querySelector(`.zc-chip[data-zone="${z1.id}"]`)?.classList.contains("on"));
ctl().querySelector(`.zc-chip[data-zone="${z2.id}"]`).click();
check("…tap: that zone is selected", await until(() => w.localStorage.getItem("hearth.zone") === z2.id && ctl().querySelector(`.zc-chip[data-zone="${z2.id}"]`)?.classList.contains("on")));
const held = ctl().querySelector(`.zc-chip[data-zone="${z1.id}"]`);
held.dispatchEvent(new w.Event("pointerdown")); await sleep(700); held.dispatchEvent(new w.Event("pointerup"));
check("…hold: the zone panel", await until(() => !!$(".popover.zone-panel")));
check("…without switching zones", w.localStorage.getItem("hearth.zone") === z2.id);
w.document.querySelector(".backdrop")?.click(); await sleep(150);
const only = $(".zone-layout .zl-check input");
only.checked = true; only.dispatchEvent(new w.Event("change")); await sleep(300);
check("only playing zones: the playing one and the selected one", await until(() => [...ctl().querySelectorAll(".zc-chip")].map((c) => c.dataset.zone).sort().join() === [z1.id, z2.id].sort().join()), [...ctl().querySelectorAll(".zc-chip")].map((c) => c.dataset.zone));
only.checked = false; only.dispatchEvent(new w.Event("change")); await sleep(300);

// compact: the icon, with a badge for a group
opt("zone.style", "compact").click(); await sleep(300);
check("compact: only the icon", await until(() => !!ctl().querySelector(".zone-btn.compact")) && !ctl().querySelector(".zc-text") && text(ctl().querySelector(".zn.sr-only")).length > 0);
await toggle("group");
await post(`/zones/${z2.id}/group`, { zones: [zones.find((z) => z.name === "Virtual Output 3").id] });
check("…a badge with the group's size", await until(() => text(ctl().querySelector(".zc-badge")) === "2", 6000), text(ctl()));
const grouped = (await api("/zones")).find((z) => z.outputs.length === 2);
await post(`/zones/${grouped.id}/ungroup`, {});

// width and phones
opt("zone.width", "wide").click(); await sleep(300);
check("width: wide", ctl().classList.contains("zc-w-wide"));
opt("zone.mobile", "chips").click(); await sleep(300);
check("on phones: a style of its own, saved", await untilAsync(async () => (await profile()).layout?.["zone.mobile"] === "chips"));
check("…not used on this (wide) screen", !!ctl().querySelector(".zone-btn.compact"));
check("everything saved", await untilAsync(async () => { const l = (await profile()).layout || {}; return l["zone.style"] === "compact" && l["zone.width"] === "wide"; }));

// presets
$('.layout-preset[data-preset="minimal"]').click(); await sleep(400);
check("Minimal preset: the compact zone control", await until(() => !!ctl().querySelector(".zone-btn.compact")));
$('.layout-preset[data-preset="classic"]').click(); await sleep(400);
check("Classic preset: the button again", await until(() => !!ctl().querySelector(".zone-btn:not(.compact)") && !!ctl().querySelector(".zn")));
check("…the server refuses unknown styles", (await nativeFetch(`${BASE}/api/appearance/profiles/default`, { method: "PUT", headers: { "content-type": "application/json", ...authHeaders }, body: JSON.stringify({ data: { layout: { "zone.style": "list" } } }) })).status === 400);

// the zone panel: what it shows and how
await go("#/settings/layout"); await sleep(600);
const prow = (item) => $(`.layout-list[data-slot="zonepanel"] .device-row[data-item="${item}"]`);
const ptoggle = async (item) => { const i = prow(item).querySelector('input[type="checkbox"]'); i.checked = !i.checked; i.dispatchEvent(new w.Event("change")); await sleep(300); };
const popt = (key, value) => $(`.zone-panel-layout .seg[data-key="${key}"] [data-value="${value}"]`);
check("Settings → Layout: a Zone panel section", !!prow("cover") && !!prow("volume") && !!prow("speakers") && !!prow("actions") && !!popt("zonepanel.style", "tiles") && !!popt("zonepanel.sort", "playing"));
const openPanel = async () => { w.document.querySelector(".backdrop")?.click(); await sleep(100); ctl().querySelector(".zone-btn, .zc-more").click(); await sleep(300); return $(".popover.zone-panel"); };
let pp = await openPanel();
check("default panel: a list with what plays, volume sliders, actions, All zones", !!pp && !pp.querySelector(".zp-tiles") && pp.querySelectorAll('.zp-vol input[type="range"]').length === zones.length && !!pp.querySelector(".zp-actions") && !!pp.querySelector(".pfoot"));
popt("zonepanel.style", "tiles").click(); await sleep(200);
pp = await openPanel();
check("tiles: a grid of zones", !!pp.querySelector(".zp-tiles") && pp.classList.contains("zp-style-tiles"));
popt("zonepanel.style", "compact").click(); await sleep(200);
pp = await openPanel();
check("compact: one line per zone, no sliders, the volume as a number", !pp.querySelector('input[type="range"]') && pp.querySelectorAll(".zp-main .zp-num").length === zones.length);
popt("zonepanel.style", "list").click(); await sleep(200);
await ptoggle("volume"); await ptoggle("actions"); await ptoggle("all"); await ptoggle("cover");
await post(`/zones/${z2.id}/queue`, { album_id: album.id, mode: "replace" });
await sleep(600);
pp = await openPanel();
check("parts off: no sliders, no actions, no All zones link", !pp.querySelector('input[type="range"]') && !pp.querySelector(".zp-actions") && !pp.querySelector(".pfoot"));
check("…cover on: the album instead of the zone icon where something plays", await until(() => !!$(".popover.zone-panel .zp-cover")));
popt("zonepanel.sort", "playing").click(); await sleep(200);
pp = await openPanel();
const order = [...pp.querySelectorAll(".zp-zone")].map((r) => r.dataset.zone);
check("playing first", order[0] === z2.id || order[0] === z1.id, order);
popt("zonepanel.width", "wide").click(); await sleep(200);
pp = await openPanel();
check("wide", pp.classList.contains("zp-wide"));
check("…all of it saved in the profile's layout", await untilAsync(async () => {
  const l = (await profile()).layout || {};
  return l["zonepanel.sort"] === "playing" && l["zonepanel.width"] === "wide" && (l.zonepanel || []).join() === "playing,cover,speakers";
}), JSON.stringify((await profile()).layout));
// which actions: only sleep and EQ
await ptoggle("actions");
const chip = (k) => $(`.layout-chips[data-slot="zonepanel.actions"] .chip-toggle[data-item="${k}"]`);
check("actions: all offered by default", ["group", "transfer", "ungroup", "sleep", "edit", "eq"].every((k) => chip(k)?.classList.contains("on")));
for (const k of ["group", "transfer", "ungroup", "edit"]) { chip(k).click(); await sleep(150); }
pp = await openPanel();
const acts = () => [...($(".popover.zone-panel")?.querySelectorAll(".zp-actions [data-action]") || [])].map((b) => b.dataset.action);
check("…only the chosen ones in the panel", await until(() => acts().join() === "sleep,eq"), acts());
check("…saved", await untilAsync(async () => ((await profile()).layout?.["zonepanel.actions"] || []).join() === "sleep,eq"));
// the action buttons: icons only, text only (labels in spans, names as tooltips)
w.document.querySelector(".backdrop")?.click(); await sleep(100);
popt("zonepanel.labels", "icons").click(); await sleep(200);
pp = await openPanel();
check("action buttons as icons: the panel says so, names as tooltips", pp.classList.contains("zp-labels-icons") && [...pp.querySelectorAll(".zp-actions .btn")].every((b) => b.title && b.querySelector(".zpa-label") && b.querySelector("svg")));
popt("zonepanel.labels", "text").click(); await sleep(200);
pp = await openPanel();
check("…as text", pp.classList.contains("zp-labels-text"));
check("…saved", await untilAsync(async () => (await profile()).layout?.["zonepanel.labels"] === "text"));
// the covers stay the same elements across redraws (no flicker)
const coverBefore = $(".popover.zone-panel .zp-cover");
await post(`/outputs/${zones.find((z) => z.id === z2.id)?.outputs[0].id}/volume`, { volume: 41 });
await sleep(600);
check("covers aren't recreated when the panel redraws", !coverBefore || $(".popover.zone-panel .zp-cover") === coverBefore);
w.document.querySelector(".backdrop")?.click(); await sleep(100);
for (const k of ["sleep", "eq"]) { chip(k).click(); await sleep(150); }
pp = await openPanel();
check("…none chosen: no actions row", !$(".popover.zone-panel .zp-actions"));
w.document.querySelector(".backdrop")?.click(); await sleep(100);
// the Zones page: its covers stay the same elements across redraws too
await go("#/zones"); await sleep(700);
const zcard = () => [...$$(".zone-card")].find((c) => c.querySelector(".zone-np .art img"));
const zArt = zcard()?.querySelector(".zone-np .art");
check("Zones page: a playing zone shows its cover", !!zArt);
await post(`/outputs/${zones.find((z) => z.id === z2.id)?.outputs[0].id}/volume`, { volume: 43 });
await sleep(700);
check("…the page redrew (volume) but kept the same cover element (no flicker)", !!zArt && zArt.isConnected && zcard()?.querySelector(".zone-np .art") === zArt);
// the Queue page: the same for its rows
await go("#/queue"); await sleep(700);
const qArts = [...$$(".queue-list li .art")];
const qText = $(".queue-list") && text($(".queue-list"));
check("Queue page: rows with covers", qArts.length > 0, $$(".queue-list li").length);
for (const z of zones.filter((z) => z.id === z1.id || z.id === z2.id)) await post(`/outputs/${z.outputs[0].id}/volume`, { volume: 44 });
await sleep(800);
const qNow = [...$$(".queue-list li .art")];
check("…the page redrew but kept every cover element (no flicker)", qArts.length > 0 && qNow.length === qArts.length && qNow.every((a, i) => a === qArts[i]) && text($(".queue-list")) === qText);
await go("#/"); await sleep(300);
// the player bar: its cover stays the same element while the cover is the same
const barArt = () => $("#player .np .art");
const pArt = barArt();
for (const z of zones.filter((z) => z.id === z1.id || z.id === z2.id)) await post(`/outputs/${z.outputs[0].id}/volume`, { volume: 46 });
await sleep(800);
check("player bar: redrawn (volume), the same cover element (no flicker)", !!pArt?.dataset.art && barArt() === pArt, pArt?.outerHTML.slice(0, 120));
const other = (await api("/albums")).find((a) => a.id !== album.id);
if (other) {
  const sel = w.localStorage.getItem("hearth.zone");
  await post(`/zones/${sel}/queue`, { album_id: other.id, mode: "replace" });
  check("…another album: the new cover", await until(() => barArt() !== pArt && barArt()?.dataset.art === `album:${other.id}`, 6000), barArt()?.dataset.art);
  await post(`/zones/${sel}/queue`, { album_id: album.id, mode: "replace" });
}

await post(`/zones/${z2.id}/control`, { action: "stop" });

await post(`/zones/${z1.id}/control`, { action: "stop" });
check("no JS errors", errors.length === 0, errors.join("\n"));
console.log(JSON.stringify({ failures }));
process.exit(0);
