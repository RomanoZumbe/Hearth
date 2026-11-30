// UI test "vugui" (UI plan phase 3): the VU meter in Now Playing. The display button and V switch
// between the usual view and one with only the VU meter; Settings → Appearance sets the display and the meter's style,
// channels, reference and peak hold; everything is kept in the appearance profile and follows
// changes made on another device.
import "./lib.mjs";

w.FontFace = class { constructor(f, s, d) { Object.assign(this, { family: f, source: s, desc: d }); } load() { return Promise.resolve(this); } };
globalThis.FontFace = w.FontFace;
Object.defineProperty(w.document, "fonts", { value: { add() {}, delete() {} } });
const nullZone = (await api("/zones")).find((z) => z.outputs.some((o) => o.kind === "null"));
w.localStorage.setItem("hearth.zone", nullZone.id);
w.history.replaceState(null, "", "/");
await import(fileUrl(`${WEB}/app.js`));
await sleep(1500);
const until = async (cond, ms = 4000) => { for (let t = 0; t < ms && !cond(); t += 50) await sleep(50); return cond(); };
const untilAsync = async (cond, ms = 5000) => { for (let t = 0; t < ms; t += 100) { if (await cond()) return true; await sleep(100); } return false; };
const profile = async () => (await (await nativeFetch(`${BASE}/api/appearance/profiles/default`, { headers: authHeaders })).json()).data;
const putProfile = (data) => nativeFetch(`${BASE}/api/appearance/profiles/default`, { method: "PUT", headers: { "content-type": "application/json", ...authHeaders }, body: JSON.stringify({ data }) });
const display = () => $(".np-view")?.dataset.display;

const album = (await api("/albums"))[0];
await nativeFetch(`${BASE}/api/zones/${nullZone.id}/queue`, { method: "POST", headers: { "content-type": "application/json", ...authHeaders }, body: JSON.stringify({ album_id: album.id, mode: "replace" }) });
await go("#/now"); await sleep(800);
check("the cover by default, no meter", display() === "cover" && !!$(".np-cover") && !$(".np-vu"));
const btn = () => $(".np-view-btns .np-display-btn");
const panel = () => $(".popover.display-panel");
check("a Display button", !!btn());
btn().click(); await sleep(400);
check("…opens the Display panel: this device and the other screens", !!panel() && text(panel()).includes("This device") && text(panel()).includes("Other screens"));
check("…the meter's options only once the VU view is chosen", !panel().querySelector(".seg.dp-style"));
panel().querySelector('.seg.dp-view [data-value="vu"]').click();
check("…the VU view: only the meter", await until(() => display() === "vu" && !!$(".np-vu .np-vu-canvas") && !$(".np-cover") && !$(".np-info") && !$(".np-spectrum")));
check("…the panel shows the meter's style, lighting and channels", await until(() => !!panel()?.querySelector(".seg.dp-style") && !!panel().querySelector(".seg.dp-light") && !!panel().querySelector(".seg.dp-channels")));
const where = () => [panel()?.style.left, panel()?.style.top].join();
const before = where();
panel().querySelector('.seg.dp-style [data-value="led"]').click();
await sleep(400);
check("…choosing another meter keeps the panel open", !!panel(), [before, where()]);
panel().querySelector('.seg.dp-style [data-value="vintage"]').click(); await sleep(300);
panel().querySelector('.seg.dp-light [data-value="dim"]').click();
check("…lighting saved", await untilAsync(async () => (await profile()).vu?.light === "dim"));
check("…saved in the profile", await untilAsync(async () => (await profile()).np_display === "vu"));
check("…no other screens here", text(panel()?.querySelector(".dp-screens")).includes("No other screens"));
panel().querySelector('.seg.dp-view [data-value="cover"]').click(); await sleep(400);
check("the usual view: right side and spectrum in the panel", await until(() => !!panel()?.querySelector(".seg.dp-side") && !!panel().querySelector(".seg.dp-spectrum")));
panel().querySelector('.seg.dp-side [data-value="next"]').click(); await sleep(300);
check("Up next: how many, 1 to 6", await until(() => [...(panel()?.querySelectorAll(".seg.dp-next button") || [])].map((b) => b.dataset.value).join() === "1,2,3,4,5,6"));
panel().querySelector('.seg.dp-next [data-value="2"]').click(); await sleep(300);
check("…saved", await untilAsync(async () => (await profile()).np_next === 2));
panel().querySelector('.seg.dp-side [data-value="clock"]').click(); await sleep(300);
panel().querySelector('.seg.dp-spectrum [data-value="behind"]').click(); await sleep(300);
check("…saved in the profile", await untilAsync(async () => { const p = await profile(); return p.np_side === "clock" && p.np_spectrum === "behind"; }));
check("…the view knows them", $(".np-view")?.dataset.side === "clock" && $(".np-view")?.dataset.spectrum === "behind" && !!$(".np-side .np-clock-time"));
panel().querySelector('.seg.dp-side [data-value="none"]').click(); await sleep(300);
panel().querySelector('.seg.dp-spectrum [data-value="bottom"]').click(); await sleep(300);
panel().querySelector('.seg.dp-view [data-value="vu"]').click(); await sleep(400);
w.document.querySelector(".backdrop")?.click(); await sleep(200);
check("the view buttons stay in the VU view", !!btn() && !!$(".np-view-btns .np-expand"));
btn().click(); await sleep(400);
panel().querySelector('.seg.dp-view [data-value="cover"]').click();
check("…and back to the usual view, without a meter", await until(() => display() === "cover" && !!$(".np-cover") && !!$(".np-info") && !$(".np-vu")));
w.document.querySelector(".backdrop")?.click(); await sleep(200);
w.document.dispatchEvent(new w.KeyboardEvent("keydown", { key: "v", bubbles: true }));
check("V: the VU view", await until(() => display() === "vu" && !!$(".np-vu")));
w.document.dispatchEvent(new w.KeyboardEvent("keydown", { key: "v", bubbles: true }));
check("…V again: back", await until(() => display() === "cover" && !$(".np-vu")));

await go("#/settings/appearance"); await sleep(1200);
const seg = (cls) => $(`.seg.${cls}`);
check("Settings: two views", [...seg("np-display").querySelectorAll("button")].map((b) => b.dataset.value).join() === "cover,vu");
check("…style, channels, reference, peak hold", !!seg("np-display") && !!seg("vu-style") && !!seg("vu-channels") && !!$(".vu-ref") && $$(".vu-opt input[type=checkbox]").length === 1);
check("…lighting: bright, warm, warm and dim", [...seg("vu-light").querySelectorAll("button")].map((b) => b.dataset.value).join() === "bright,warm,dim");
check("…four styles", [...seg("vu-style").querySelectorAll("button")].map((b) => b.dataset.value).join() === "vintage,led,ppm,neon");
seg("vu-style").querySelector('[data-value="neon"]').click();
seg("vu-channels").querySelector('[data-value="combined"]').click();
const ref = $(".vu-ref"); ref.value = "-20"; ref.dispatchEvent(new w.Event("change"));
const hold = $(".vu-opt input[type=checkbox]"); hold.checked = false; hold.dispatchEvent(new w.Event("change"));
seg("np-display").querySelector('[data-value="vu"]').click();
check("…saved in the profile", await untilAsync(async () => {
  const p = await profile();
  const v = p.vu || {};
  return p.np_display === "vu" && v.style === "neon" && v.channels === "combined" && v.ref_db === -20 && v.peak_hold === false;
}), JSON.stringify(await profile()));
await go("#/now"); await sleep(600);
check("Now Playing follows: the meter, in neon", display() === "vu" && $(".np-vu")?.dataset.style === "neon");

// another device changes it
await putProfile({ vu: { style: "led" } });
check("a change made elsewhere arrives", await until(() => display() === "vu" && $(".np-vu")?.dataset.style === "led", 8000), [display(), $(".np-vu")?.dataset.style, w.localStorage.getItem("hearth.vu"), JSON.stringify((await profile()).vu)]);
await putProfile({ np_display: "cover" });
check("…back to the usual view from elsewhere", await until(() => display() === "cover", 8000));
const bad = await putProfile({ vu: { style: "plasma" } });
check("the server refuses unknown styles", bad.status === 400, bad.status);

await nativeFetch(`${BASE}/api/zones/${nullZone.id}/control`, { method: "POST", headers: { "content-type": "application/json", ...authHeaders }, body: JSON.stringify({ action: "stop" }) });
check("no JS errors", errors.length === 0, errors.join("\n"));
console.log(JSON.stringify({ failures }));
process.exit(0);
