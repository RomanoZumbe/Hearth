// UI test "changeloggui" (multi-user phase 11): Settings → Change log for admins (not for
// users): the entries with who and what, details with before and after, the area filter, Undo
// (and the entry marked undone), how long entries are kept.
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
const tabs = () => $$(".tabs a").map((a) => text(a));

const admin = (await call("/setup", { method: "POST", body: { name: "Admin", password: "admin-pass-1" } })).cookie;
await call("/users", { method: "POST", body: { name: "Uma", role: "user", password: "uma-pass-1" }, cookie: admin });
const album = (await call("/albums", { cookie: admin })).json.find((a) => a.title === "First Light");
const t0 = (await call(`/albums/${album.id}`, { cookie: admin })).json.tracks[0];
await call(`/tracks/${t0.id}/meta`, { method: "PATCH", body: { set: { title: "Dawn" } }, cookie: admin });
await call("/settings/playback", { method: "PUT", body: { replaygain: { mode: "album", preamp_db: 0 } }, cookie: admin });
await import(fileUrl(`${WEB}/app.js`));
await sleep(800);

await login("Uma", "uma-pass-1");
await go("#/settings"); await sleep(500);
check("a user has no Change log tab", !tabs().includes("Change log"), tabs().join());

await login("Admin", "admin-pass-1");
await go("#/settings/changelog"); await sleep(900);
const rows = () => $$(".cl-row");
check("an admin: Settings → Change log, newest first", tabs().includes("Change log") && rows().length >= 3 && /Admin changed the playback settings/.test(text(rows()[0])) && rows().some((r) => /edited "Dawn" \(title\)/.test(text(r))), rows().map(text).slice(0, 3));
check("…linked to where it happened", rows()[0].querySelector(".cl-text a[href='#/settings/playback']") && rows().find((r) => /Dawn/.test(text(r))).querySelector(`a[href="#/album/${album.id}"]`));
rows()[0].querySelector(".cl-more").click();
check("details: before and after", !rows()[0].querySelector(".cl-details").hidden && /Before:.*"off"/.test(text(rows()[0].querySelector(".cl-details"))) && /After:.*"album"/.test(text(rows()[0].querySelector(".cl-details"))));
check("adding a person: no Undo", !rows().find((r) => /added Uma/.test(text(r))).querySelector('[data-action="undo"]'));
const sel = $('.changelog select[aria-label="Kind"]');
sel.value = "metadata"; sel.dispatchEvent(new w.Event("change", { bubbles: true }));
check("the filter: only metadata", await until(() => rows().length === 1 && rows()[0].dataset.area === "metadata"));
rows()[0].querySelector('[data-action="undo"]').click();
check("Undo: the title is back", await until(async () => (await call(`/tracks/${t0.id}/meta`, { cookie: admin })).json.current.title === t0.title));
check("…the entry says it was undone, without the button", await until(() => rows().some((r) => r.classList.contains("undone") && /undone by Admin/.test(text(r)) && !r.querySelector('[data-action="undo"]'))));
const days = $('.changelog input[aria-label="Days to keep"]');
check("kept for 365 days", days.value === "365");
days.value = "400"; $('[data-action="save-days"]').click();
check("…changed to 400", await until(async () => (await call("/changelog", { cookie: admin })).json.days === 400));

check("no JS errors", errors.length === 0, errors.join(" | "));
console.log(JSON.stringify({ failures }));
process.exit(0);
