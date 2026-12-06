// UI test "zonelimitsgui" (multi-user phase 7): Settings → Users and roles → Zone limits (adding a limit,
// changing it, removing it), and what a listener sees: a speaker they may only look at (the
// player bar dimmed, "View only"), the highest volume (the slider stops there), quiet hours
// (no playing: play dimmed, the hint says until when; pausing still works).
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
const change = (el, v) => { if (el.type === "checkbox") el.checked = v; else el.value = v; el.dispatchEvent(new w.Event("change", { bubbles: true })); };
const rules = async () => (await call("/zone-limits", { cookie: admin })).json.rules;
const pad = (n) => String(n).padStart(2, "0");
const hm = (d) => `${pad(d.getHours())}:${pad(d.getMinutes())}`;

const admin = (await call("/setup", { method: "POST", body: { name: "Admin", password: "admin-pass-1" } })).cookie;
const leoId = (await call("/users", { method: "POST", body: { name: "Leo", role: "listener", password: "leo-pass-1" }, cookie: admin })).json.id;
const outs = (await call("/outputs", { cookie: admin })).json.filter((o) => o.kind === "null").sort((a, b) => a.name.localeCompare(b.name));
const zone = (await call("/zones", { cookie: admin })).json.find((z) => z.outputs.some((o) => o.id === outs[0].id));
w.localStorage.setItem("hearth.zone", zone.id);
const albums = (await call("/albums", { cookie: admin })).json;
const long = albums.find((a) => a.title === "Long Tones");
await import(fileUrl(`${WEB}/app.js`));
await sleep(800);
await login("Admin", "admin-pass-1");

// ---- the editor
await go("#/settings/users"); await sleep(900);
const box = () => $(".zone-limits");
check("Settings → Users and roles → Zone limits: none yet", !!box() && /No limits/.test(text(box())));
box().querySelector('[data-action="add-rule"]').click();
check("adding a limit saves a rule for listeners on a speaker", await until(async () => { const r = await rules(); return r.length === 1 && r[0].who === "role:listener" && outs.some((o) => o.id === r[0].output) && r[0].control === true; }));
await until(() => !!box().querySelector("tbody tr"));
const row = () => box().querySelector("tbody tr");
const f = (k) => row().querySelector(`[data-field="${k}"]`);
check("…the person list offers Leo, not the admin", [...f("who").options].some((o) => o.value === `user:${leoId}`) && ![...f("who").options].some((o) => o.textContent === "Admin"));
change(f("who"), `user:${leoId}`);
await until(async () => (await rules())[0]?.who === `user:${leoId}`);
change(f("max_volume"), "40");
check("…for Leo, the highest volume 40", await until(async () => { const r = (await rules())[0]; return r.who === `user:${leoId}` && r.max_volume === 40; }));
change(f("from"), "20:00"); await sleep(300); change(f("to"), "07:00"); await sleep(300);
change(f("no_play"), true);
check("…quiet hours 20:00–07:00 without playing", await until(async () => { const q = (await rules())[0].quiet; return q && q.from === "20:00" && q.to === "07:00" && q.no_play === true; }));
change(f("control"), false);
check("…and view only", await until(async () => (await rules())[0].control === false));
row().querySelector('[data-action="remove-rule"]').click();
check("removing it", await until(async () => (await rules()).length === 0) && await until(() => /No limits/.test(text(box()))));

// ---- a listener: view only
await call("/zone-limits", { method: "PUT", body: { rules: [{ who: "role:listener", output: outs[0].id, control: false }] }, cookie: admin });
await call(`/zones/${zone.id}/queue`, { method: "POST", body: { album_id: long.id, mode: "replace" }, cookie: admin });
await login("Leo", "leo-pass-1");
await go("#/albums"); await sleep(400);
check("view only: the player bar says so, its controls are off", $("#player").classList.contains("zone-view-only") && text($(".zone-limit")) === "View only" && $(".player button.play").disabled && $(".player input[aria-label='Zone volume']").disabled, [$("#player").className, text($(".zone-limit")), $(".player button.play").disabled, (await call("/me", { cookie: cookieHeader() })).json.limits]);

// ---- the highest volume (listeners may change the volume for this part)
const perm = (await call("/permissions", { cookie: admin })).json.matrix;
await call("/permissions", { method: "PUT", body: { user: perm.user, listener: [...perm.listener, "control"] }, cookie: admin });
await call(`/zones/${zone.id}/control`, { method: "POST", body: { action: "volume", volume: 20 }, cookie: admin });
await call("/zone-limits", { method: "PUT", body: { rules: [{ who: "role:listener", output: outs[0].id, max_volume: 40 }] }, cookie: admin });
await w.hearthMe(); await sleep(500);
check("the highest volume: not dimmed, the hint says how high", !$("#player").classList.contains("zone-view-only") && /volume up to 40/i.test(text($(".zone-limit"))), text($(".zone-limit")));
const slider = $(".player input[aria-label='Zone volume']");
slider.value = "80"; slider.dispatchEvent(new w.Event("input", { bubbles: true }));
check("the slider stops at 40", slider.value === "40");
check("…and the zone is at 40", await until(async () => (await call(`/zones/${zone.id}`, { cookie: admin })).json.outputs[0].volume === 40));

// ---- quiet hours around now, without playing
const now = new Date();
const quiet = { from: hm(new Date(now - 3600e3)), to: hm(new Date(+now + 3600e3)), max_volume: 20, no_play: true };
await call("/zone-limits", { method: "PUT", body: { rules: [{ who: "role:listener", output: outs[0].id, max_volume: 40, quiet }] }, cookie: admin });
await w.hearthMe(); await sleep(500);
check("quiet hours: the hint says until when, and no playing", text($(".zone-limit")).includes(`Quiet hours until ${quiet.to}: no playing`), text($(".zone-limit")));
check("…while it plays, pause still works; skipping doesn't", !$(".player button.play").disabled && $(".player button[title='Next']").disabled);
$(".player button.play").click();
check("…pausing", await until(async () => (await call(`/zones/${zone.id}`, { cookie: admin })).json.state === "paused"));
await sleep(400);
check("…paused, play is dimmed", $(".player button.play").disabled);

await call("/zone-limits", { method: "PUT", body: { rules: [] }, cookie: admin });
await call("/permissions", { method: "PUT", body: perm, cookie: admin });
await call(`/zones/${zone.id}/control`, { method: "POST", body: { action: "stop" }, cookie: admin });
check("no JS errors", errors.length === 0, errors.join(" | "));
console.log(JSON.stringify({ failures }));
process.exit(0);
