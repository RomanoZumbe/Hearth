// UI test "permissionsgui" (multi-user phase 2): the web app follows what the role may do. A
// listener: editing, settings, the Equalizer and rescans are hidden; skip, seek and volume are
// dimmed and can't be used; only the allowed Settings tabs; Play on a busy zone adds to the
// queue (and says why); the queue can't be reordered. An admin: Settings → Users and roles →
// Permissions changes the matrix, and back to the defaults. jsdom can't reload: the test asks
// the app what a reload would show (window.hearthMe).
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
const hidden = (el) => !el || w.getComputedStyle(el).display === "none";
const dimmed = (el) => !!el && w.getComputedStyle(el).pointerEvents === "none";
const tabs = () => $$(".tabs a").map((a) => text(a));
const login = async (name, password) => {
  for (const k of Object.keys(jar)) delete jar[k];
  await fetch("/api/login", { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ name, password }) });
  w.document.querySelector(".login-screen")?.remove();
  await w.hearthMe(); await sleep(400);
};

const admin = (await call("/setup", { method: "POST", body: { name: "Admin", password: "admin-pass-1" } })).cookie;
await call("/users", { method: "POST", body: { name: "Leo", role: "listener", password: "leo-pass-1" }, cookie: admin });
const zone = (await call("/zones", { cookie: admin })).json.find((z) => z.name === "Virtual Output 1");
w.localStorage.setItem("hearth.zone", zone.id);
const albums = (await call("/albums", { cookie: admin })).json;
const long = albums.find((a) => a.title === "Long Tones"), other = albums.find((a) => a.title === "First Light");
await call(`/zones/${zone.id}/queue`, { method: "POST", body: { album_id: long.id, mode: "replace" }, cookie: admin });
await import(fileUrl(`${WEB}/app.js`));
await sleep(800);
await login("Leo", "leo-pass-1");

// ---- a listener
check("logged in as Leo, a listener", text($("#user-btn .ub-name")) === "Leo");
check("the Equalizer and rescanning are hidden", hidden($('#nav a[data-route="eq"]')) && hidden($("#rescan")));
check("skip, seek and volume are dimmed and can't be used; play/pause can", dimmed($(".player button[title='Next']")) && dimmed($(".player .seek input")) && dimmed($(".player input[aria-label='Zone volume']")) && !dimmed($(".player button.play")));
await go(`#/album/${other.id}`); await sleep(700);
check("album page: no editing, no tags, no adding to playlists; favourites stay", hidden($(".album-edit-btn")) && hidden($(".cover-change")) && hidden($(".tag-line .tchip.add")) && !hidden($(".album-meta .fav-btn")),
  [hidden($(".album-edit-btn")), hidden($(".cover-change")), hidden($(".tag-line .tchip.add")), hidden($(".album-meta .fav-btn"))]);
const before = (await call(`/zones/${zone.id}`, { cookie: admin })).json.queue.length;
[...$$(".album-meta button")].find((b) => text(b) === "Play").click(); await sleep(900);
const after = (await call(`/zones/${zone.id}`, { cookie: admin })).json;
check("Play on a busy zone adds to the queue instead, and says why", after.queue.length > before && after.queue[0].album === "Long Tones" && /only admins replace/.test(toastText()), [before, after.queue.length, toastText()]);
await go("#/queue"); await sleep(600);
// (phase 3: what he queued himself he may move and remove; others' items not)
const qItems = (await call(`/zones/${zone.id}`, { cookie: admin })).json.queue;
const own = (i) => qItems[i]?.added_by_name === "Leo";
check("the queue: grips and remove only on what he queued, no Clear", $$(".queue-list li").every((li, i) => !!li.querySelector(".drag-handle") === own(i) && !!li.querySelector("[title='Remove']") === own(i))
  && qItems.some((q) => q.added_by_name === "Leo") && ![...$$(".view-head button")].some((b) => text(b) === "Clear"));
await go("#/settings"); await sleep(500);
check("Settings: only what a listener may use", tabs().join() === "Account,This device,About and updates", tabs().join());

// ---- an admin
await login("Admin", "admin-pass-1");
check("an admin sees everything", !hidden($('#nav a[data-route="eq"]')) && !dimmed($(".player button[title='Next']")));
await go("#/settings/users"); await sleep(900);
const box = $(".permissions");
check("Settings → Users and roles → Permissions: abilities by role", !!box && box.querySelectorAll("tbody tr").length === 18 && box.querySelector('[data-role="listener"][data-cap="play"]').checked && !box.querySelector('[data-role="listener"][data-cap="control"]').checked);
const cb = box.querySelector('[data-role="listener"][data-cap="control"]');
cb.checked = true; cb.dispatchEvent(new w.Event("change", { bubbles: true })); await sleep(800);
check("ticking a box saves it", (await call("/permissions", { cookie: admin })).json.matrix.listener.includes("control"));
check("…and offers the way back to the defaults", await until(() => !!$('.permissions [data-action="reset-permissions"]')));
$('.permissions [data-action="reset-permissions"]').click(); await sleep(800);
check("back to the defaults", !(await call("/permissions", { cookie: admin })).json.matrix.listener.includes("control") && !$('.permissions [data-action="reset-permissions"]'));

await call(`/zones/${zone.id}/control`, { method: "POST", body: { action: "stop" }, cookie: admin });
check("no JS errors", errors.length === 0, errors.join(" | "));
console.log(JSON.stringify({ failures }));
process.exit(0);
