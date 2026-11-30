// UI test "profilesgui": appearance profiles. This browser (jsdom) and a second device (the
// API, as another client would call it) share a profile: choices made here are saved to it,
// changes from the other device apply here live (every Neon Tokyo variant), a profile without
// choices takes this browser's, new/rename/remove, "only this browser", a removed profile falls
// back to Default, and bad values are refused.
import "./lib.mjs";

w.FontFace = class { constructor(f, s, d) { Object.assign(this, { family: f, source: s, desc: d }); } load() { return Promise.resolve(this); } };
globalThis.FontFace = w.FontFace;
Object.defineProperty(w.document, "fonts", { value: { add() {}, delete() {} } });
w.Image = class { set src(v) { setTimeout(() => this.onload?.(), 5); } };
globalThis.Image = w.Image;
let promptAnswer = null;
w.prompt = () => promptAnswer;
w.confirm = () => true;

const root = w.document.documentElement;
const P = (p) => `${BASE}/api/appearance/profiles${p}`;
const put = (id, body) => nativeFetch(P(`/${id}`), { method: "PUT", headers: { "content-type": "application/json", ...authHeaders }, body: JSON.stringify(body) });
const profile = async (id) => (await nativeFetch(P(`/${id}`), { headers: authHeaders })).json();
const until = async (cond, ms = 4000) => { for (let t = 0; t < ms && !cond(); t += 100) await sleep(100); return cond(); };

// ---- this browser chose Nord and the plain seek bar before profiles existed
const themes = await api("/themes");
const nord = themes.find((t) => t.id === "nord");
w.localStorage.setItem("hearth.theme", JSON.stringify({ id: "nord", variant: nord.variant, vars: { bg: nord.colors.bg }, attrs: {} }));
w.localStorage.setItem("hearth.seekStyle", "plain");
const before = (await api("/appearance/profiles"));
check("a Default profile exists, with nothing chosen yet", before.length === 1 && before[0].id === "default" && Object.keys(before[0].data).length === 0, JSON.stringify(before));

await import(fileUrl(`${WEB}/app.js`));
await sleep(1500);
let d = await profile("default");
check("the empty profile takes this browser's choices (nothing changes on upgrade)", d.data.theme === "nord" && d.data.wave?.now?.source === "plain" && d.data.wave?.bar?.source === "plain" && !("grid_size" in d.data), JSON.stringify(d.data));
check("follows Default by default", (w.localStorage.getItem("hearth.profile") ?? "default") === "default");

// ---- choices made here are saved to the profile
await go("#/settings/appearance"); await sleep(600);
const sel = () => $('select[aria-label="Appearance profile"]');
check("profile picker: Default + Only this browser", [...sel().options].map((o) => o.textContent).join() === "Default,Only this browser" && sel().value === "default");
const pickVariant = async (name) => {
  await pickLook("Neon Tokyo", name);
  await sleep(500);
};
await pickVariant("Glass");
d = await profile("default");
check("picking a variant saves it to the profile", d.data.theme === "neon-tokyo:glass", d.data.theme);
w.document.dispatchEvent(new w.KeyboardEvent("keydown", { key: "w", bubbles: true })); await sleep(400);
d = await profile("default");
check("the W key's wave bar choice too (the player bar here)", d.data.wave?.bar?.source === "waveform" && d.data.wave?.now?.source === "plain", JSON.stringify(d.data.wave));
await go("#/albums"); await sleep(500);
[...$$(".seg.grid-size button")].find((b) => text(b) === "S").click(); await sleep(400);
d = await profile("default");
check("…and the cover size", d.data.grid_size === "small", d.data.grid_size);

// ---- the other device changes the profile: this browser follows live, every Neon Tokyo variant
const neon = themes.find((t) => t.id === "neon-tokyo");
let synced = 0;
for (const v of [{ id: "neon-tokyo" }, ...neon.variants]) {
  await put("default", { data: { theme: v.id } });
  const ok = await until(() => JSON.parse(w.localStorage.getItem("hearth.theme") || "{}").id === v.id);
  const want = v.look?.cards?.style;
  if (ok && (want ? root.dataset.card === want : !root.dataset.card)) synced++;
  else check(`variant ${v.id} synced`, false, `${JSON.parse(w.localStorage.getItem("hearth.theme") || "{}").id} card=${root.dataset.card}`);
}
check(`every Neon Tokyo look syncs from another device (${synced}/${neon.variants.length + 1})`, synced === neon.variants.length + 1);
await put("default", { data: { wave: { now: { source: "live" }, bar: { source: "live" } }, grid_size: "large" } });
check("wave bar and cover size follow too", await until(() => (JSON.parse(w.localStorage.getItem("hearth.wave") || "{}").bar?.source === "live") && root.dataset.gridSize === "large"));
check("…and the size control shows it", $$(".seg.grid-size button").find((b) => b.classList.contains("on")) && text($(".seg.grid-size button.on")) === "L");
await put("default", { data: { theme: null } });
check("theme null = Hearth's own look", await until(() => !w.localStorage.getItem("hearth.theme") && !root.dataset.theme));
await put("default", { data: { theme: "not-installed" } });
await sleep(800);
check("an unknown theme keeps the current look", !w.localStorage.getItem("hearth.theme") && errors.length === 0);

// ---- a second profile
await go("#/settings/appearance"); await sleep(500);
promptAnswer = "Phone";
[...$$(".profile-row button")].find((b) => text(b).includes("New profile")).click();
await until(() => w.localStorage.getItem("hearth.profile") === "phone");
const phone = await profile("phone");
check("New profile: created, copied from the current one, and followed", phone.name === "Phone" && phone.data.wave?.bar?.source === "live" && w.localStorage.getItem("hearth.profile") === "phone", JSON.stringify(phone));
await sleep(400);
check("picker lists it", [...sel().options].map((o) => o.textContent).join() === "Default,Phone,Only this browser" && sel().value === "phone");
await put("default", { data: { theme: "dracula" } });
await sleep(800);
check("changes to another profile don't touch this browser", !w.localStorage.getItem("hearth.theme"));
await put("phone", { data: { theme: "neon-tokyo:night-market" } });
check("changes to its own profile do", await until(() => root.dataset.card === "wall"));
promptAnswer = "My phone";
[...$$(".profile-row button")].find((b) => text(b) === "Rename").click();
check("Rename", await until(() => [...sel().options].some((o) => o.textContent === "My phone")) && (await profile("phone")).name === "My phone");

// ---- switching profiles applies the other one
sel().value = "default";
sel().dispatchEvent(new w.Event("change"));
check("switching to Default applies its theme", await until(() => JSON.parse(w.localStorage.getItem("hearth.theme") || "{}").id === "dracula" && w.localStorage.getItem("hearth.profile") === "default"));

// ---- only this browser
await sleep(300);
sel().value = "local";
sel().dispatchEvent(new w.Event("change"));
await sleep(300);
$$(".theme-card").find((c) => text(c).includes("Gruvbox Dark")).click(); await sleep(500);
check("Only this browser: choices stay local", JSON.parse(w.localStorage.getItem("hearth.theme")).id === "gruvbox-dark" && (await profile("default")).data.theme === "dracula");
await put("default", { data: { theme: "nord" } });
await sleep(800);
check("…and profile changes don't arrive", JSON.parse(w.localStorage.getItem("hearth.theme")).id === "gruvbox-dark");

// ---- a removed profile: its devices go back to Default
sel().value = "phone";
sel().dispatchEvent(new w.Event("change"));
await until(() => root.dataset.card === "wall");
await nativeFetch(P("/phone"), { method: "DELETE", headers: authHeaders });
check("profile removed elsewhere → back to Default and its look", await until(() => w.localStorage.getItem("hearth.profile") === "default" && JSON.parse(w.localStorage.getItem("hearth.theme") || "{}").id === "nord"));
check("…and gone from the picker", await until(() => sel() && ![...sel().options].some((o) => o.value === "phone")));
check("Default can't be removed (no button)", ![...$$(".profile-row button")].some((b) => text(b) === "Remove"));

// ---- the API refuses bad input
const bad = async (path, method, body) => (await nativeFetch(P(path), { method, headers: { "content-type": "application/json", ...authHeaders }, body: JSON.stringify(body) })).status;
check("bad theme id refused", (await bad("/default", "PUT", { data: { theme: "../x" } })) === 400);
check("bad seek style refused", (await bad("/default", "PUT", { data: { seek_style: "fancy" } })) === 400);
check("bad wave bar refused", (await bad("/default", "PUT", { data: { wave: { side: { source: "live" } } } })) === 400 && (await bad("/default", "PUT", { data: { wave: { now: { source: "fancy" } } } })) === 400);
check("empty name refused", (await bad("", "POST", { name: "  " })) === 400);
check("duplicate name refused", (await bad("", "POST", { name: "default" })) === 400);
check("deleting Default refused", (await nativeFetch(P("/default"), { method: "DELETE", headers: authHeaders })).status === 400);
check("unknown profile → 404", (await bad("/nope", "PUT", { name: "x" })) === 404);

check("no JS errors", errors.length === 0, errors.join("\n"));
console.log(JSON.stringify({ failures }));
process.exit(0);
