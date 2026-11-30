// UI test "layoutgui": Settings → Layout. Sidebar order and visibility (Settings always shown),
// the phone bar with "More", player bar controls, album card lines, track list columns, Now
// Playing parts, the start page, presets, a theme's suggested preset (offered, not forced),
// reset, and the layout following the appearance profile between devices.
import "./lib.mjs";

w.FontFace = class { constructor(f, s, d) { Object.assign(this, { family: f, source: s, desc: d }); } load() { return Promise.resolve(this); } };
globalThis.FontFace = w.FontFace;
Object.defineProperty(w.document, "fonts", { value: { add() {}, delete() {} } });
w.Image = class { set src(v) { setTimeout(() => this.onload?.(), 5); } };
globalThis.Image = w.Image;
w.confirm = () => true;

// a saved layout from earlier: start on the Queue page
w.localStorage.setItem("hearth.layout", JSON.stringify({ start: "queue" }));
w.history.replaceState(null, "", "/");
const nullZone = (await api("/zones")).find((z) => z.name === "Virtual Output 1");
w.localStorage.setItem("hearth.zone", nullZone.id);
await import(fileUrl(`${WEB}/app.js`));
await sleep(1200);
const until = async (cond, ms = 3000) => { for (let t = 0; t < ms && !cond(); t += 50) await sleep(50); return cond(); };
const profile = async () => (await (await nativeFetch(`${BASE}/api/appearance/profiles/default`, { headers: authHeaders })).json()).data;
const navIds = () => $$("#nav a[data-route]").filter((a) => !a.hidden).map((a) => a.dataset.route);
const row = (slot, item) => $(`.layout-list[data-slot="${slot}"] .device-row[data-item="${item}"]`);
const toggle = async (slot, item) => { const i = row(slot, item).querySelector('input[type="checkbox"]'); i.checked = !i.checked; i.dispatchEvent(new w.Event("change")); await sleep(250); };

check("start page from the layout", w.location.hash === "#/queue", w.location.hash);
check("the saved layout went to the profile", (await profile()).layout?.start === "queue");

await go("#/settings/layout"); await sleep(500);
check("Settings → Layout tab", text($(".tabs a.active")) === "Layout" && !!$('.layout-list[data-slot="nav"]'));
check("presets offered", ["classic", "minimal", "power", "cover-wall"].every((p) => $(`.layout-preset[data-preset="${p}"]`)));

// sidebar: order and visibility
row("nav", "queue").querySelector('button[title="Move up"]').click(); await sleep(250);
check("Move up reorders the sidebar", navIds().indexOf("queue") === navIds().indexOf("history") - 1, navIds().join());
await toggle("nav", "radio");
check("hiding a link", !navIds().includes("radio") && $('#nav a[data-route="radio"]').hidden);
check("Settings can't be hidden", row("nav", "settings").querySelector("input").disabled);
let d = await profile();
check("saved to the profile", d.layout.nav.hidden.includes("radio") && d.layout.nav.order.indexOf("queue") < d.layout.nav.order.indexOf("history"), JSON.stringify(d.layout.nav));

// phone bar: up to five, rest under More
for (const id of ["albums", "search", "queue", "zones", "settings"]) { $(`.layout-chips .chip-toggle[data-item="${id}"]`).click(); await sleep(150); }
check("five chosen: the others can't be added", $(`.layout-chips .chip-toggle[data-item="artists"]`).disabled);
check("links outside the bar are marked for phones", $('#nav a[data-route="artists"]').classList.contains("nav-extra") && !$('#nav a[data-route="albums"]').classList.contains("nav-extra"));
const more = $("#nav-more");
check("a More link", !!more && more.parentElement.id === "nav");
more.click(); await sleep(200);
const moreItems = $$(".popover a.pi").map((a) => a.getAttribute("href"));
check("More lists the rest (not hidden ones)", moreItems.includes("#/artists") && moreItems.includes("#/eq") && !moreItems.includes("#/radio") && !moreItems.includes("#/albums"), moreItems.join());
w.document.querySelector(".backdrop")?.click(); await sleep(100);

// player bar
await toggle("player", "shuffle");
await toggle("player", "volume");
check("player bar controls hidden", $("#player").dataset.hide === "shuffle volume", $("#player").dataset.hide);

// album cards
await toggle("card", "year");
await toggle("card", "tracks");
await go("#/albums"); await sleep(500);
const albums = await api("/albums");
const fl = albums.find((a) => a.title === "First Light");
let card = $(`.card[data-album="${fl.id}"]`);
check("card lines follow the layout (year off, tracks on)", text(card.querySelector(".s")) === `${fl.artist} · ${fl.track_count} tracks`, text(card.querySelector(".s")));

// track list
await go("#/settings/layout"); await sleep(400);
await toggle("tracks", "num");
await toggle("tracks", "quality");
await go(`#/album/${fl.id}`); await sleep(500);
const tr = $(".tracks tbody tr[data-track]");
check("track number hidden", tr.querySelector("td.num").hidden);
check("quality shown", /^\d+(\/\d+(\.\d)?)?$/.test(text(tr.querySelector(".tq"))), text(tr.querySelector(".tq")));

// now playing parts
await go("#/settings/layout"); await sleep(400);
await toggle("now", "spectrum");
await nativeFetch(`${BASE}/api/zones/${nullZone.id}/queue`, { method: "POST", headers: { "content-type": "application/json", ...authHeaders }, body: JSON.stringify({ album_id: fl.id, mode: "replace" }) });
await sleep(800);
await go("#/now"); await sleep(600);
check("Now Playing: spectrum hidden", $(".np-view")?.dataset.hide === "spectrum", $(".np-view")?.dataset.hide);
await control2("stop");

// start page
await go("#/settings/layout"); await sleep(400);
const sp = $('select[aria-label="Start page"]');
sp.value = "artists"; sp.dispatchEvent(new w.Event("change")); await sleep(300);
check("start page saved", (await profile()).layout.start === "artists");

// presets
$('.layout-preset[data-preset="minimal"]').click(); await sleep(400);
d = await profile();
check("Minimal preset applied and saved", d.layout.preset === "minimal" && !navIds().includes("tags") && $("#player").dataset.hide.includes("shuffle"), navIds().join());
check("…preset marked", $('.layout-preset[data-preset="minimal"]').classList.contains("on"));
await toggle("player", "shuffle");
check("editing by hand clears the preset mark", !(await profile()).layout.preset && !$('.layout-preset.on'));
$('.layout-preset[data-preset="power"]').click(); await sleep(400);
await go(`#/album/${fl.id}`); await sleep(500);
check("Power user: all track columns", !$(".tracks td.num").hidden && !!$(".tracks .tq") && !!$(".tracks .sub"));

// a theme's suggestion: Night Market suggests Cover wall; offered, not applied
await go("#/settings/appearance"); await sleep(500);
await pickLook("Neon Tokyo", "Night Market"); await sleep(600);
const sug = $(".layout-suggest");
check("theme suggests a layout", sug && text(sug).includes("Cover wall"), text(sug));
check("…not applied by itself", (await profile()).layout.preset === "power");
[...sug.querySelectorAll("button")].find((b) => text(b) === "Apply").click(); await sleep(500);
check("Apply: Cover wall", (await profile()).layout.preset === "cover-wall" && !$(".layout-suggest"));
await go("#/albums"); await sleep(500);
card = $(`.card[data-album="${fl.id}"]`);
check("cover wall: no lines under the covers, title kept for screen readers", !card.querySelector(".s") && card.querySelector(".t").classList.contains("sr-only"));
// Compact suggests Power user; No thanks hides the offer
await go("#/settings/appearance"); await sleep(500);
await pickLook("Neon Tokyo", "Compact"); await sleep(700);
[...$(".layout-suggest").querySelectorAll("button")].find((b) => text(b) === "No thanks").click(); await sleep(200);
await go("#/albums"); await go("#/settings/appearance"); await sleep(500);
check("No thanks: not offered again for this theme", !$(".layout-suggest") && (await profile()).layout.preset === "cover-wall");

// another device changes the profile's layout
await nativeFetch(`${BASE}/api/appearance/profiles/default`, { method: "PUT", headers: { "content-type": "application/json", ...authHeaders }, body: JSON.stringify({ data: { layout: { nav: { hidden: ["eq", "zones"] }, player: ["cover", "zone"] } } }) });
check("layout from another device applies live", await until(() => !navIds().includes("eq") && !navIds().includes("zones") && $("#player").dataset.hide === "shuffle repeat signal volume"), `${navIds().join()} | ${$("#player").dataset.hide}`);

// reset
await go("#/settings/layout"); await sleep(400);
[...$$("button")].find((b) => text(b) === "Reset to Hearth's layout").click(); await sleep(400);
check("reset: everything back", navIds().length === 13 && $("#player").dataset.hide === "" && JSON.stringify((await profile()).layout) === "{}", navIds().join());
// nothing chosen for phones, thirteen links: the first five in the bar, the rest under More
const extra = $$("#nav a.nav-extra").map((a) => a.dataset.route);
check("…phones: the first five, the rest under More", !!$("#nav-more") && extra.join() === "review,playlists,tags,history,queue,zones,eq,settings", extra.join());

check("no JS errors", errors.length === 0, errors.join("\n"));
console.log(JSON.stringify({ failures }));
process.exit(0);
