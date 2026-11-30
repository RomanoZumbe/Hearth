// UI test "partygui" (multi-user phase 5): party mode on the queue page. A listener's Play is
// a request (and says so), waits for approval, shows up approved; requests take turns with
// vote buttons; the listener has no settings. An admin switches auto-approve and who approves,
// and ends the party. jsdom can't reload: after a login the test asks the app what a reload
// would show (window.hearthMe).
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

const admin = (await call("/setup", { method: "POST", body: { name: "Admin", password: "admin-pass-1" } })).cookie;
for (const n of ["Leo", "Lu"]) await call("/users", { method: "POST", body: { name: n, role: "listener", password: `${n.toLowerCase()}-pass-1` }, cookie: admin });
const lu = (await call("/login", { method: "POST", body: { name: "Lu", password: "lu-pass-1" } })).cookie;
const zone = (await call("/zones", { cookie: admin })).json.find((z) => z.name === "Virtual Output 1");
w.localStorage.setItem("hearth.zone", zone.id);
const albums = (await call("/albums", { cookie: admin })).json;
const long = albums.find((a) => a.title === "Long Tones"), first = albums.find((a) => a.title === "First Light");
const firstTracks = (await call(`/albums/${first.id}`, { cookie: admin })).json.tracks;
await call(`/zones/${zone.id}/queue`, { method: "POST", body: { album_id: long.id, mode: "replace" }, cookie: admin });
await call(`/zones/${zone.id}/party`, { method: "PUT", body: { on: true }, cookie: admin });
await import(fileUrl(`${WEB}/app.js`));
await sleep(800);
await login("Leo", "leo-pass-1");
const z = async () => (await call(`/zones/${zone.id}`, { cookie: admin })).json;
const panel = () => $(".party-panel");

// ---- a listener
await go("#/queue"); await sleep(900);
check("the queue page shows party mode, without settings for a listener", !!panel() && /wait for approval/.test(text(panel())) && !panel().querySelector(".party-settings") && !$('[data-action="party-on"]'));
await go(`#/album/${first.id}`); await sleep(700);
[...$$(".album-meta button")].find((b) => text(b) === "Play").click(); await sleep(900);
check("Play is a request, and says it waits for approval", /Requested: it waits for approval/.test(toastText()) && (await z()).party.pending.length === 1 && (await z()).queue[0].album === "Long Tones", toastText());
await go("#/queue"); await sleep(700);
const pend = () => $$(".party-list.pending .party-req");
check("…shown as waiting, asked by him, his to take back, no Approve for him", pend().length === 1 && /asked by Leo/.test(text(pend()[0])) && !!pend()[0].querySelector('[data-action="drop"]') && !pend()[0].querySelector('[data-action="approve"]'));
const rid = (await z()).party.pending[0].id;
await call(`/zones/${zone.id}/party/requests/${rid}/approve`, { method: "POST", cookie: admin });
check("an admin approves elsewhere: here it leaves the waiting list and is the next track", await until(async () => pend().length === 0 && (await z()).queue[1]?.album === "First Light")
  && await until(() => /added by Leo/.test(text($$(".queue-list li")[1]))));
await call(`/zones/${zone.id}/party`, { method: "PUT", body: { on: true, auto_approve: true }, cookie: admin });
for (const t of firstTracks.slice(0, 2)) await call(`/zones/${zone.id}/queue`, { method: "POST", body: { track_ids: [t.id], mode: "append" }, cookie: lu });
const up = () => $$(".party-list.upcoming .party-req");
check("Lu's requests, in turn, with vote buttons", await until(() => up().length === 2) && up().every((r) => /asked by Lu/.test(text(r)) && r.querySelector(".party-vote")));
up()[1].querySelector(".party-vote").click();
check("voting: counted, and his button shows it", await until(async () => (await z()).party.upcoming.some((r) => r.votes === 1)) && await until(() => up().some((r) => r.querySelector(".party-vote.on") && /1$/.test(text(r.querySelector(".party-vote"))))));
check("…no drop button on others' requests for a listener", up().every((r) => !r.querySelector('[data-action="drop"]')));

// ---- an admin
await login("Admin", "admin-pass-1");
await go("#/queue"); await sleep(800);
check("an admin: the settings", !!panel().querySelector(".party-settings") && panel().querySelector(".party-auto input").checked);
const auto = panel().querySelector(".party-auto input");
auto.checked = false; auto.dispatchEvent(new w.Event("change", { bubbles: true })); await sleep(700);
check("…auto-approve off", (await z()).party.auto_approve === false);
panel().querySelector('[data-key="approvers"] [data-value="users"]').click(); await sleep(700);
check("…users may approve too", (await z()).party.approvers === "users");
panel().querySelector('[data-action="party-off"]').click(); await sleep(900);
check("…ending the party: gone, and the Party mode button is back", !(await z()).party && await until(() => !panel() && !!$('[data-action="party-on"]')));
await call(`/zones/${zone.id}/control`, { method: "POST", body: { action: "stop" }, cookie: admin });

check("no JS errors", errors.length === 0, errors.join(" | "));
console.log(JSON.stringify({ failures }));
process.exit(0);
