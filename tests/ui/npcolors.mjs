// UI test "npcolorsgui" (UI plan phase 2): Now Playing colours from the cover or the theme.
// Settings → Appearance and the palette button / C key in Now Playing switch it; it is saved
// in the appearance profile and follows changes made on another device.
import "./lib.mjs";

w.FontFace = class { constructor(f, s, d) { Object.assign(this, { family: f, source: s, desc: d }); } load() { return Promise.resolve(this); } };
globalThis.FontFace = w.FontFace;
Object.defineProperty(w.document, "fonts", { value: { add() {}, delete() {} } });
const nullZone = (await api("/zones")).find((z) => z.outputs.some((o) => o.kind === "null"));
w.localStorage.setItem("hearth.zone", nullZone.id);
w.history.replaceState(null, "", "/");
await import(`${WEB}/app.js`);
await sleep(1500);
const until = async (cond, ms = 4000) => { for (let t = 0; t < ms && !cond(); t += 50) await sleep(50); return cond(); };
const untilAsync = async (cond, ms = 5000) => { for (let t = 0; t < ms; t += 100) { if (await cond()) return true; await sleep(100); } return false; };
const profile = async () => (await (await nativeFetch(`${BASE}/api/appearance/profiles/default`, { headers: authHeaders })).json()).data;
const putProfile = (data) => nativeFetch(`${BASE}/api/appearance/profiles/default`, { method: "PUT", headers: { "content-type": "application/json", ...authHeaders }, body: JSON.stringify({ data }) });
const mode = () => w.document.documentElement.dataset.npColors;

// something to show
const album = (await api("/albums"))[0];
await nativeFetch(`${BASE}/api/zones/${nullZone.id}/queue`, { method: "POST", headers: { "content-type": "application/json", ...authHeaders }, body: JSON.stringify({ album_id: album.id, mode: "replace" }) });

check("from the cover by default", mode() === "cover");
await go("#/now"); await sleep(800);
const btn = () => $(".np-view-btns .np-colors-btn");
check("Now Playing: a colours button", !!btn() && btn().getAttribute("aria-pressed") === "false", btn()?.outerHTML.slice(0, 120));
btn().click();
check("…switches to the theme's colours", await until(() => mode() === "theme" && btn()?.getAttribute("aria-pressed") === "true"));
check("…saved in the profile", await untilAsync(async () => (await profile()).np_colors === "theme"));
check("…the blurred cover isn't set behind", await until(() => !$(".np-bg")?.style.backgroundImage));
w.document.dispatchEvent(new w.KeyboardEvent("keydown", { key: "c", bubbles: true }));
check("C switches back", await until(() => mode() === "cover"));
check("…the cover behind again", await until(() => ($(".np-bg")?.style.backgroundImage || "").includes(`/api/albums/${album.id}/art`)), $(".np-bg")?.style.backgroundImage);

await go("#/settings/appearance"); await sleep(1200);
const seg = () => $(".seg.np-colors");
check("Settings → Appearance: Now Playing colours", !!seg() && text($$(".section-title").find((t) => text(t) === "Now Playing colours")) === "Now Playing colours");
seg().querySelector('button[data-value="theme"]').click();
check("…choosing the theme", await until(() => mode() === "theme" && seg().querySelector('button[data-value="theme"]').classList.contains("on")));
check("…saved", await untilAsync(async () => (await profile()).np_colors === "theme"));

// another device on the same profile changes it: this one follows
await putProfile({ np_colors: "cover" });
check("a change made elsewhere arrives", await until(() => mode() === "cover", 8000), mode());
check("…the setting shows it", await until(() => seg()?.querySelector('button[data-value="cover"]')?.classList.contains("on")));
const bad = await putProfile({ np_colors: "rainbow" });
check("the server refuses other values", bad.status === 400, bad.status);

await nativeFetch(`${BASE}/api/zones/${nullZone.id}/control`, { method: "POST", headers: { "content-type": "application/json", ...authHeaders }, body: JSON.stringify({ action: "stop" }) });
check("no JS errors", errors.length === 0, errors.join("\n"));
console.log(JSON.stringify({ failures }));
process.exit(0);
