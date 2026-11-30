// UI test "collabgui" (multi-user phase 3): a listener in the queue and in someone's
// collaborative playlist; changes by another person show up live. jsdom can't reload: after a
// login the test asks the app what a reload would show (window.hearthMe).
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
const key = (el, k) => el.dispatchEvent(new w.KeyboardEvent("keydown", { key: k, bubbles: true }));
const login = async (name, password) => {
  for (const k of Object.keys(jar)) delete jar[k];
  await fetch("/api/login", { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ name, password }) });
  w.document.querySelector(".login-screen")?.remove();
  await w.hearthMe(); await sleep(400);
};
w.confirm = () => true;

const admin = (await call("/setup", { method: "POST", body: { name: "Admin", password: "admin-pass-1" } })).cookie;
await call("/users", { method: "POST", body: { name: "Uma", role: "user", password: "uma-pass-1" }, cookie: admin });
await call("/users", { method: "POST", body: { name: "Leo", role: "listener", password: "leo-pass-1" }, cookie: admin });
const uma = (await call("/login", { method: "POST", body: { name: "Uma", password: "uma-pass-1" } })).cookie;
const leoId = (await call("/users", { cookie: admin })).json.find((u) => u.name === "Leo").id;
const zone = (await call("/zones", { cookie: admin })).json.find((z) => z.name === "Virtual Output 1");
w.localStorage.setItem("hearth.zone", zone.id);
const albums = (await call("/albums", { cookie: admin })).json;
const long = albums.find((a) => a.title === "Long Tones"), first = albums.find((a) => a.title === "First Light");
await call(`/zones/${zone.id}/queue`, { method: "POST", body: { album_id: long.id, mode: "replace" }, cookie: uma });
await import(fileUrl(`${WEB}/app.js`));
await sleep(800);
await login("Leo", "leo-pass-1");
await fetch(`/api/zones/${zone.id}/queue`, { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ album_id: first.id, mode: "append" }) });

// ---- the queue as a listener
await go("#/queue"); await sleep(900);
const rows = () => $$(".queue-list li");
const z = async () => (await call(`/zones/${zone.id}`, { cookie: admin })).json;
let q = (await z()).queue;
const isLeos = (i) => q[i]?.added_by === leoId;
check("each row says who added it", /added by Uma/.test(text(rows()[0])) && /added by Leo/.test(text(rows().at(-1))), text(rows().at(-1)));
check("grips and remove buttons only on what Leo queued", rows().every((r, i) => !!r.querySelector(".drag-handle") === isLeos(i) && !!r.querySelector("[title='Remove']") === isLeos(i)),
  rows().map((r, i) => [!!r.querySelector(".drag-handle"), isLeos(i)]));
const last = rows().at(-1), lastUid = q.at(-1).uid;
key(last.querySelector(".drag-handle"), "ArrowUp");
check("moving his own item: by its id, on the server", await until(async () => (await z()).queue.at(-2).uid === lastUid), (await z()).queue.map((x) => x.uid));
await call(`/zones/${zone.id}/queue`, { method: "POST", body: { track_ids: [(await call(`/albums/${first.id}`, { cookie: admin })).json.tracks[0].id], mode: "append" }, cookie: uma });
check("someone else adds: it shows here at once", await until(() => rows().length === q.length + 1 && /added by Uma/.test(text(rows().at(-1)))), rows().length);
q = (await z()).queue;
const mineRow = rows().findIndex((r, i) => isLeos(i));
rows()[mineRow].querySelector("[title='Remove']").click();
check("removing his own item", await until(async () => (await z()).queue.length === q.length - 1));
await call(`/zones/${zone.id}/control`, { method: "POST", body: { action: "stop" }, cookie: admin });

// ---- playlists
const tracks = (await call(`/albums/${long.id}`, { cookie: admin })).json.tracks.map((t) => t.id);
const mix = (await call("/playlists", { method: "POST", body: { name: "Party", track_ids: tracks, visibility: "collaborative" }, cookie: uma })).json.id;
const secret = (await call("/playlists", { method: "POST", body: { name: "Secret", visibility: "private" }, cookie: uma })).json.id;
await go("#/playlists"); await sleep(700);
check("the playlists: others' private ones aren't there; collaborative is marked, with its owner", !/Secret/.test(text($(".view"))) && /Party/.test(text($(".view"))) && /Collaborative/.test(text($(".view"))) && /Uma's/.test(text($(".view"))));
await fetch(`/api/playlists/${mix}/tracks`, { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ track_ids: [tracks[0]] }) });
await go(`#/playlist/${mix}`); await sleep(800);
const prow = () => $$(".pl-tracks tr");
check("Leo's view of Uma's collaborative playlist: whose it is, no visibility switch, no rename", /Uma's/.test(text($(".album-meta"))) && !$(".pl-visibility .seg") && /Collaborative/.test(text($(".pl-visibility")))
  && ![...$$(".album-meta button")].some((b) => text(b) === "Rename"));
check("grips and remove only on the entry he added", prow().length === 4 && prow().every((r, i) => !!r.querySelector(".drag-handle") === (i === 3) && !!r.querySelector("[title='Remove from playlist']") === (i === 3)),
  prow().map((r) => !!r.querySelector(".drag-handle")));
check("…and it says he added it", /added by Leo/.test(text(prow()[3])));
await call(`/playlists/${mix}/tracks`, { method: "POST", body: { track_ids: [tracks[1]] }, cookie: uma });
check("Uma adds a track elsewhere: it shows here at once", await until(() => prow().length === 5 && /added by Uma/.test(text(prow()[4]))));
key(prow()[3].querySelector(".drag-handle"), "ArrowUp");
check("Leo moves his entry up", await until(async () => (await call(`/playlists/${mix}`, { cookie: uma })).json.tracks[2].added_by === leoId));
const picker = async () => { $$(".album-meta button").find((b) => /playlist/i.test(b.title || text(b)))?.click(); await sleep(300); };
await go(`#/album/${first.id}`); await sleep(700);
await picker();
const offered = $$(".popover .pi").map((b) => text(b));
check("“Add to playlist” offers only playlists he may add to; no new playlist for a listener", offered.some((t) => /Party/.test(t)) && !offered.some((t) => /Secret/.test(t)) && w.getComputedStyle($(".popover .pfoot")).display === "none", offered);
w.document.querySelector(".backdrop")?.click(); await sleep(100);

// ---- as the owner
await login("Uma", "uma-pass-1");
await go(`#/playlist/${mix}`); await sleep(800);
check("the owner: the visibility switch and rename", !!$(".pl-visibility .seg") && [...$$(".album-meta button")].some((b) => text(b) === "Rename") && $(".pl-visibility .seg button.on")?.dataset.vis === "collaborative");
$('.pl-visibility [data-vis="private"]').click(); await sleep(800);
check("…making it private", (await call(`/playlists/${mix}`, { cookie: uma })).json.playlist.visibility === "private" && (await call(`/playlists/${mix}`, { cookie: admin })).status === 404);
check("…grips on every entry for the owner", await until(() => prow().length === 5 && prow().every((r) => !!r.querySelector(".drag-handle"))));

check("no JS errors", errors.length === 0, errors.join(" | "));
console.log(JSON.stringify({ failures }));
process.exit(0);
