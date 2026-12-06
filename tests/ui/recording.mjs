// UI test "recordinggui" (ripping and recording plan, phase 2): the record button. On the Inputs
// page an input gets a record button; recording shows a REC badge with the running time
// (and the tracks so far), the draft shows live in Review; a zone playing the input shows the
// badge in the player bar and on Now Playing; clicking it stops, the recording is cut and waits
// in Review. Settings → Recording and ripping has the recording limits. Listeners have no record button. The
// input plays a generated WAV (never to a speaker; the zone is a virtual output).
import "./lib.mjs";

const call = async (path, { method = "GET", body, cookie } = {}) => {
  const r = await nativeFetch(`${BASE}/api${path}`, { method, headers: { "content-type": "application/json", ...(cookie ? { cookie } : {}) }, body: body ? JSON.stringify(body) : undefined });
  const t = await r.text();
  return { status: r.status, json: t ? JSON.parse(t) : null, cookie: (r.headers.getSetCookie?.() || []).map((c) => c.split(";")[0]).find((c) => c.startsWith("hearth_session=")) };
};
const until = async (cond, ms = 6000) => { for (let t = 0; t < ms; t += 50) { if (await cond()) return true; await sleep(50); } return !!(await cond()); };
const hidden = (el) => !el || w.getComputedStyle(el).display === "none";

await call("/recognition", { method: "PUT", body: { silence_ms: 800 } });
const inp = (await call("/inputs")).json.find((i) => i.kind === "system");
const zone = (await call("/zones")).json.find((z) => z.name === "Virtual Output 1");
w.localStorage.setItem("hearth.zone", zone.id);
await import(fileUrl(`${WEB}/app.js`));
await sleep(900);
await go("#/inputs"); await sleep(700);
const li = () => $(`.station-list li[data-input="${inp.id}"]`);
check("Inputs: a record button on the input", !!li()?.querySelector(".rec-btn") && /Record/.test(li().querySelector(".rec-btn").title));
li().querySelector(".rec-btn").click();
check("recording: a toast, the REC badge with the running time", await until(() => /Recording/.test(toastText())) && await until(() => !!li()?.querySelector(".rec-badge")) && /REC/.test(text(li().querySelector(".rec-badge"))), toastText());
await sleep(2500);
check("…the time runs", await until(() => { const t = text(li()?.querySelector(".rec-time")); return t && t !== "0:00"; }), text(li()?.querySelector(".rec-time")));
check("…tracks so far", await until(() => /· [12]/.test(text(li()?.querySelector(".rec-badge"))), 4000), text(li()?.querySelector(".rec-badge")));
check("…the input is live (its dot)", await until(() => !!li()?.querySelector(".rec-dot")));

await go("#/review"); await sleep(600);
check("Review: the recording shows as it happens", /Recording ·/.test(text($(".rv-card"))) && /Recording…/.test(text($(".rv-card .rv-state"))), text($(".rv-card")));

// a zone plays the input: the badge in the player bar and on Now Playing
await call(`/zones/${zone.id}/input`, { method: "POST", body: { id: inp.id } });
check("the player bar shows it while the zone plays the input", await until(() => !!$(".player .rec-slot.in-bar .rec-badge"), 6000));
await go("#/now"); await sleep(700);
check("…and Now Playing", await until(() => !!$(".rec-slot.np-rec .rec-badge")));
await until(async () => ((await call("/recordings")).json[0]?.elapsed_ms || 0) > 4500, 6000);
$(".player .rec-slot.in-bar .rec-badge").click();
check("clicking the badge stops it: cut into tracks, then in Review", await until(() => /being cut into tracks/.test(toastText())) && await until(async () => (await call("/recordings")).json.length === 0, 10000), toastText());
check("…the record button is back", await until(() => !!$(".player .rec-slot.in-bar .rec-btn")));
await call(`/zones/${zone.id}/control`, { method: "POST", body: { action: "stop" } });
const d = (await call("/drafts")).json.drafts[0];
check("…the draft: ready, two tracks from the silences", await until(async () => { const x = (await call(`/drafts/${d.id}`)).json; return x.state === "ready" && x.tracks.length === 2; }, 8000), JSON.stringify((await call(`/drafts/${d.id}`)).json.tracks));
await go("#/review"); await sleep(600);
check("…Review lists it as ready", /2 tracks/.test(text($(".rv-card"))) && /Ready/.test(text($(".rv-card .rv-state"))), text($(".rv-card")));

// settings
await go("#/settings/import"); await sleep(700);
const box = $("#recording-settings");
const [sil, max] = box ? [...box.querySelectorAll("input")] : [];
check("Settings → Recording and ripping: the recording limits (10 minutes, 4 hours)", sil?.value === "10" && max?.value === "4");
sil.value = "5"; max.value = "2";
[...box.querySelectorAll("button")].find((b) => text(b) === "Save").click();
check("…saved", await until(async () => { const r = (await call("/settings/recording")).json; return r.silence_stop_s === 300 && r.max_s === 7200; }));

// a listener
const admin = (await call("/setup", { method: "POST", body: { name: "Admin", password: "admin-pass-1" } })).cookie;
await call("/users", { method: "POST", body: { name: "Leo", role: "listener", password: "leo-pass-1" }, cookie: admin });
const leo = (await call("/login", { method: "POST", body: { name: "Leo", password: "leo-pass-1" } })).cookie;
const f0 = globalThis.fetch;
globalThis.fetch = (url, init = {}) => f0(url, { ...init, headers: { ...(init.headers || {}), cookie: leo } });
w.document.querySelector(".login-screen")?.remove();
await w.hearthMe(); await sleep(400);
await go("#/inputs"); await sleep(700);
check("a listener: no record button", hidden(li()?.querySelector(".rec-btn")));

check("no JS errors", errors.length === 0, errors.join(" | "));
console.log(JSON.stringify({ failures }));
process.exit(0);
