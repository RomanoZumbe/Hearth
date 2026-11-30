// UI test "eqowngui" (multi-user phase 9): per-user album and track EQ in the web app. A user's
// EQ window offers only "for me" and marks theirs; a listener has no EQ buttons; an admin
// chooses "for everyone" (the default) or "for me" and doesn't see others' own; the chip in the
// player bar names whose EQ applies to the playing item ("Uma's Warm"); the Equalizer page
// offers the choice too.
import "./lib.mjs";

const jar = {};
const cookieHeader = () => Object.entries(jar).map(([k, v]) => `${k}=${v}`).join("; ");
globalThis.fetch = async (url, init = {}) => {
  const headers = { ...(init.headers || {}) };
  if (cookieHeader()) headers.cookie = cookieHeader();
  const r = await nativeFetch(new URL(url, BASE), { ...init, headers });
  for (const sc of r.headers.getSetCookie?.() || []) {
    const [k, v] = sc.split(";")[0].split("=");
    if (v && !/Max-Age=0/.test(sc)) jar[k] = v; else delete jar[k];
  }
  return r;
};
const call = async (path, { method = "GET", body, cookie } = {}) => {
  const r = await nativeFetch(`${BASE}/api${path}`, { method, headers: { "content-type": "application/json", ...(cookie ? { cookie } : {}) }, body: body ? JSON.stringify(body) : undefined });
  const t = await r.text();
  return { status: r.status, json: t ? JSON.parse(t) : null, cookie: (r.headers.getSetCookie?.() || []).map((c) => c.split(";")[0]).find((c) => c.startsWith("hearth_session=")) };
};
const until = async (cond, ms = 5000) => { for (let t = 0; t < ms; t += 50) { if (await cond()) return true; await sleep(50); } return !!(await cond()); };
const login = async (name, password) => {
  for (const k of Object.keys(jar)) delete jar[k];
  await fetch("/api/login", { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ name, password }) });
  w.document.querySelector(".login-screen")?.remove();
  await w.hearthMe(); await sleep(400);
};
const m = () => $(".modal.eq-assign");
const btn = (root, label) => [...root.querySelectorAll("button")].find((b) => text(b).trim() === label);

const admin = (await call("/setup", { method: "POST", body: { name: "Admin", password: "admin-pass-1" } })).cookie;
const umaId = (await call("/users", { method: "POST", body: { name: "Uma", role: "user", password: "uma-pass-1" }, cookie: admin })).json.id;
await call("/users", { method: "POST", body: { name: "Leo", role: "listener", password: "leo-pass-1" }, cookie: admin });
const uma = (await call("/login", { method: "POST", body: { name: "Uma", password: "uma-pass-1" } })).cookie;
const outs = (await call("/outputs", { cookie: admin })).json.sort((a, b) => a.name.localeCompare(b.name));
const [o1, o2] = outs;
const z1 = (await call("/zones", { cookie: admin })).json.find((z) => z.outputs.some((o) => o.id === o1.id));
w.localStorage.setItem("hearth.zone", z1.id);
const album = (await call("/albums", { cookie: admin })).json.find((a) => a.title === "First Light");
await import(fileUrl(`${WEB}/app.js`));
await sleep(800);

// ---- a listener: no EQ buttons
await login("Leo", "leo-pass-1");
await go(`#/album/${album.id}`); await sleep(800);
check("a listener: no EQ buttons on the album page", !$(".album-eq-btn") && !$$(".tracks button[title='EQ for this track…']").length);

// ---- a user: only for herself
await login("Uma", "uma-pass-1");
await go(`#/album/${album.id}`); await sleep(800);
check("a user: the EQ buttons", !!$(".album-eq-btn") && $$("button[title='EQ for this track…']").length > 0);
$(".album-eq-btn").click();
await until(() => !!m()?.querySelector(".ea-form"));
const forSel = () => m().querySelector('select[data-field="for"]');
check("…the window: only 'for me'", !!forSel() && [...forSel().options].map((o) => o.value).join() === "me");
const [spk, pick] = m().querySelectorAll(".ea-form select");
spk.value = o1.id; pick.value = "b:Warm"; pick.dispatchEvent(new w.Event("change"));
btn(m(), "Set EQ").click();
check("…set: hers", await until(async () => { const l = (await call(`/eq/assignments?album_id=${album.id}`, { cookie: uma })).json; return l.length === 1 && l[0].owner === umaId && l[0].label === "Warm"; }));
await sleep(300);
check("…the album page: 'your Warm'", await until(() => /your Warm/.test(text($(".eq-assign-chips")))), text($(".eq-assign-chips")));
$(".album-eq-btn").click();
await until(() => !!m()?.querySelector(".ea-row"));
check("…the window marks it as hers", text(m().querySelector(".ea-row .ea-whose")) === "yours");
btn(m(), "Cancel").click(); await sleep(200);

// ---- the chip while her item plays
await call(`/zones/${z1.id}/queue`, { method: "POST", body: { album_id: album.id, mode: "replace" }, cookie: uma });
check("the player bar's chip names whose EQ it is", await until(() => /Uma's Warm/.test(text($(".player .eq-item-chip"))), 6000), text($(".player .eq-item-chip")));

// ---- an admin: for everyone or for themselves
await login("Admin", "admin-pass-1");
await go(`#/album/${album.id}`); await sleep(800);
$(".album-eq-btn").click();
await until(() => !!m()?.querySelector(".ea-form"));
check("an admin: 'for everyone' (the default) or 'for me'", [...forSel().options].map((o) => o.value).join() === "me,everyone" && forSel().value === "everyone");
check("…others' own EQ isn't listed", !m().querySelector(".ea-row"));
const [spk2, pick2] = m().querySelectorAll(".ea-form select");
spk2.value = o2.id; pick2.value = "b:Bass boost"; pick2.dispatchEvent(new w.Event("change"));
btn(m(), "Set EQ").click();
check("…set for everyone: the household's", await until(async () => { const l = (await call(`/eq/assignments?album_id=${album.id}`, { cookie: admin })).json; return l.length === 1 && !l[0].owner && l[0].output_id === o2.id; }));
const uList = (await call(`/eq/assignments?album_id=${album.id}`, { cookie: uma })).json;
check("Uma now sees both: hers and everyone's", uList.length === 2);

// ---- the Equalizer page
await go(`#/eq/${encodeURIComponent(o1.id)}`); await sleep(900);
[...$$(".eq-target")].find((b) => b.dataset.target === "album")?.click(); await sleep(900);
const eqFor = $('.eq-target-info select[data-field="for"]');
check("the Equalizer page: the album's EQ for everyone or for me", !!eqFor && [...eqFor.options].map((o) => o.value).join() === "everyone,me" && eqFor.value === "everyone");

await call(`/zones/${z1.id}/control`, { method: "POST", body: { action: "stop" }, cookie: admin });
check("no JS errors", errors.length === 0, errors.join(" | "));
console.log(JSON.stringify({ failures }));
process.exit(0);
