// UI test "activitygui" (multi-user phase 8): avatars and the activity feed. Pictures on
// "added by" in the queue; Settings → Account: adding the picture is offered, removing it; the
// Activity page (admins: a person filter; live updates; a zone filter); "your song is up next"
// when what you queued plays next.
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
const call = async (path, { method = "GET", body, cookie, raw, type = "application/json" } = {}) => {
  const r = await nativeFetch(`${BASE}/api${path}`, { method, headers: { "content-type": type, ...(cookie ? { cookie } : {}) }, body: raw ?? (body ? JSON.stringify(body) : undefined) });
  const t = await r.text();
  return { status: r.status, json: t ? JSON.parse(t) : null, cookie: (r.headers.getSetCookie?.() || []).map((c) => c.split(";")[0]).find((c) => c.startsWith("hearth_session=")) };
};
const until = async (cond, ms = 5000) => { for (let t = 0; t < ms; t += 50) { if (await cond()) return true; await sleep(50); } return !!(await cond()); };
const hidden = (el) => !el || el.hidden || w.getComputedStyle(el).display === "none";
const login = async (name, password) => {
  for (const k of Object.keys(jar)) delete jar[k];
  await fetch("/api/login", { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ name, password }) });
  w.document.querySelector(".login-screen")?.remove();
  await w.hearthMe(); await sleep(400);
};
const PNG = Buffer.from("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==", "base64");

const admin = (await call("/setup", { method: "POST", body: { name: "Admin", password: "admin-pass-1" } })).cookie;
const leoId = (await call("/users", { method: "POST", body: { name: "Leo", role: "listener", password: "leo-pass-1" }, cookie: admin })).json.id;
const leo = (await call("/login", { method: "POST", body: { name: "Leo", password: "leo-pass-1" } })).cookie;
await call("/me/avatar", { method: "PUT", raw: PNG, type: "image/png", cookie: leo });
const zone = (await call("/zones", { cookie: admin })).json[0];
w.localStorage.setItem("hearth.zone", zone.id);
const albums = (await call("/albums", { cookie: admin })).json;
const long = albums.find((a) => a.title === "Long Tones"), other = albums.find((a) => a.title !== "Long Tones");
const tracks = (await call(`/albums/${other.id}`, { cookie: admin })).json.tracks;
await call(`/zones/${zone.id}/queue`, { method: "POST", body: { album_id: long.id, mode: "replace" }, cookie: admin });
await call(`/zones/${zone.id}/queue`, { method: "POST", body: { track_ids: [tracks[0].id], mode: "append" }, cookie: leo });
await import(fileUrl(`${WEB}/app.js`));
await sleep(800);
await login("Admin", "admin-pass-1");

// ---- avatars on "added by"
const nav = () => $('#nav a[data-route="activity"]');
check("the nav has Activity (accounts on)", !hidden(nav()));
await go("#/queue"); await sleep(700);
const leoRow = () => $$(".queue-list li").find((li) => /Leo/.test(text(li.querySelector(".q-by"))));
check("the queue: Leo's item shows his picture and name", !!leoRow() && !!leoRow().querySelector(".q-by .avatar.pic img[src*='/api/users/']"), leoRow() && leoRow().querySelector(".q-by")?.outerHTML);

// ---- the feed
await go("#/activity"); await sleep(800);
const rows = () => $$(".act-row");
check("Activity: newest first, who and what", rows().length >= 2 && /Leo added "/.test(text(rows()[0])) && rows().some((r) => /Admin played/.test(text(r))), rows().map(text));
check("…with the zone, and a picture for Leo", /in /.test(text(rows()[0])) && !!rows()[0].querySelector(".avatar.pic"));
check("…admins filter by person and zone", !!$('.act-filters select[aria-label="Person"]') && !!$('.act-filters select[aria-label="Zone"]'));
await call(`/zones/${zone.id}/control`, { method: "POST", body: { action: "next" }, cookie: admin });
check("live: a skip shows up without reloading", await until(() => /Admin skipped/.test(text(rows()[0]))), rows().map(text).slice(0, 2));
const sel = $('.act-filters select[aria-label="Person"]');
sel.value = String(leoId); sel.dispatchEvent(new w.Event("change", { bubbles: true }));
check("filtering by Leo", await until(() => rows().length >= 1 && rows().every((r) => /^Leo /.test(text(r.querySelector(".act-text"))))), rows().map(text));

// ---- a listener: their account, the feed, up next
await login("Leo", "leo-pass-1");
await go("#/activity"); await sleep(700);
check("a listener sees the zones' activity, without a person filter", rows().length >= 2 && !$('.act-filters select[aria-label="Person"]'));
await go("#/settings/account"); await sleep(700);
check("Settings → Account: change or remove the picture", !!$('[data-action="pick-avatar"]') && /Change picture/.test(text($('[data-action="pick-avatar"]'))) && !!$('[data-action="remove-avatar"]'));
check("…and the up-next switch, on", !!$('input[aria-label="Tell me when my song is up next"]')?.checked);
w.confirm = () => true;
$('[data-action="remove-avatar"]').click();
check("removing the picture", await until(async () => (await call("/people", { cookie: admin })).json.find((p) => p.id === leoId).avatar === null) && await until(() => /Add a picture/.test(text($('[data-action="pick-avatar"]')))));
await go("#/albums"); await sleep(300);
await call(`/zones/${zone.id}/queue`, { method: "POST", body: { album_id: long.id, mode: "replace" }, cookie: admin });
await until(async () => (await call(`/zones/${zone.id}`, { cookie: admin })).json.state === "playing");
await call(`/zones/${zone.id}/queue`, { method: "POST", body: { track_ids: [tracks[1].id], mode: "next" }, cookie: leo });
check("your song is up next: said", await until(() => /Your song is up next/.test(toastText()) && toastText().includes(tracks[1].title)), toastText());
// a queue Leo filled alone (nobody else's songs, no party, nobody else listening): not said
// (a listener may only add, so Leo becomes a user to replace the queue)
await call(`/users/${leoId}`, { method: "PATCH", body: { role: "user" }, cookie: admin });
await call(`/zones/${zone.id}/control`, { method: "POST", body: { action: "stop" }, cookie: admin });
await call(`/zones/${zone.id}/queue`, { method: "DELETE", cookie: admin });
// (stopping takes a moment; a user may not replace what's playing)
await until(async () => (await call(`/zones/${zone.id}`, { cookie: admin })).json.state !== "playing");
const rq = await call(`/zones/${zone.id}/queue`, { method: "POST", body: { album_id: long.id, mode: "replace" }, cookie: leo });
check("…Leo (now a user) replaces the queue", rq.status === 200, JSON.stringify(rq.json));
await until(async () => (await call(`/zones/${zone.id}`, { cookie: leo })).json.state === "playing");
await call(`/zones/${zone.id}/listen`, { method: "DELETE", cookie: admin }); // the admin isn't listening here any more
await until(async () => !((await call(`/zones/${zone.id}`, { cookie: leo })).json.session?.members || []).some((m) => m.id !== leoId));
await call(`/zones/${zone.id}/queue`, { method: "POST", body: { track_ids: [tracks[0].id], mode: "next" }, cookie: leo });
await sleep(2500);
check("…not in a zone only Leo filled", !(/Your song is up next/.test(toastText()) && toastText().includes(tracks[0].title)), toastText());

await call(`/zones/${zone.id}/control`, { method: "POST", body: { action: "stop" }, cookie: admin });
check("no JS errors", errors.length === 0, errors.join(" | "));
console.log(JSON.stringify({ failures }));
process.exit(0);
