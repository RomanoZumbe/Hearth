// UI test "mixesgui" (automatic playlists, phases 2–5): the Mixes plugin's rows on "For you"
// (Hearth's `foryou.rows`), playing and keeping a mix, the smart playlist editor, "Radio" on an
// album page and "More / Less like this" on Now Playing while a radio plays. Plays are seeded
// into the database; the zone is a silent virtual output.
import "./lib.mjs";
import { DatabaseSync } from "node:sqlite";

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
const until = async (cond, ms = 8000) => { for (let t = 0; t < ms; t += 50) { if (await cond()) return true; await sleep(50); } return !!(await cond()); };
w.hearthImport = async (u) => {
  const url = new URL(u, BASE);
  const r = await nativeFetch(url, { headers: { cookie: cookieHeader() } });
  if (!r.ok) throw new Error(`${u}: ${r.status}`);
  const src = (await r.text()).replaceAll("import.meta.url", JSON.stringify(url.href));
  return import(`data:text/javascript;base64,${Buffer.from(src).toString("base64")}`);
};

const admin = (await call("/setup", { method: "POST", body: { name: "Admin", password: "admin-pass-1" } })).cookie;
await call("/users", { method: "POST", body: { name: "Uma", role: "user", password: "uma-pass-1" }, cookie: admin });
const uid = (await call("/users", { cookie: admin })).json.find((u) => u.name === "Uma").id;
const listed = (await call("/plugins", { cookie: admin })).json.plugins.find((p) => p.id === "mixes");
check("the Mixes plugin approved and switched on", (await call("/plugins/mixes", { method: "PUT", body: { approve: listed.permissions.map((p) => p.id), enabled: true }, cookie: admin })).status === 200);
await until(async () => (await call("/plugins/mixes/r/smart", { cookie: admin })).status === 200);

const albums = Object.fromEntries((await call("/albums", { cookie: admin })).json.map((a) => [a.title, a]));
const db = new DatabaseSync(process.env.HEARTH_DB);
const jazz = db.prepare("SELECT id, title, artist FROM tracks WHERE album_id = ?").all(albums["Blue Hour 1"].id);
const ins = db.prepare("INSERT INTO plays(kind, started, ended, played_ms, counted, track_id, title, artist, album, album_id, zone_name, outputs, user_id, user_name) VALUES ('library', ?, ?, 2000, 1, ?, ?, ?, 'x', ?, 'Living', '[]', ?, 'Uma')");
const now = Date.now();
jazz.forEach((t, i) => { for (let k = 1; k <= 3; k++) ins.run(now - k * 86400000 - i * 60000, now - k * 86400000 - i * 60000 + 2000, t.id, t.title, t.artist, albums["Blue Hour 1"].id, uid); });
db.close();

// logged in before the app starts, so it loads the plugins for Uma
await fetch("/api/login", { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ name: "Uma", password: "uma-pass-1" }) });
await import(fileUrl(`${WEB}/app.js`));
await sleep(1500);
await go("#/albums"); await sleep(1200);

const row = (k) => $(`.for-you .fy-plugin-row[data-row="mixes:${k}"]`);
check("For you shows the plugin's rows", await until(() => !!row("mixes") && !!row("moods")), [...$$(".for-you .fy-row")].map((r) => r.dataset.row));
const card = (k, item) => row(k)?.querySelector(`.fy-plugin-card[data-item="${item}"]`);
check("…On repeat with a cover mosaic, a title and its subtitle", !!card("mixes", "mix-onrepeat")?.querySelector(".fy-mosaic") && text(card("mixes", "mix-onrepeat").querySelector(".card-title")) === "On repeat");
check("…the moods", ["calm", "focus", "energetic", "party"].every((m) => !!card("moods", `mix-mood-${m}`)));
check("the plugin's bar (foryou.rows): new smart playlist, manage, new mixes", !!$(".for-you .mx-bar .mx-new-smart") && !!$(".for-you .mx-bar .mx-manage") && !!$(".for-you .mx-bar .mx-refresh"));

const zoneId = (await call("/zones", { cookie: admin })).json[0].id;
const queue = async () => (await call(`/zones/${zoneId}`, { cookie: admin })).json.queue.map((q) => q.track_id);
const tracks = (await call("/foryou/plugins/mixes/mix-onrepeat/tracks", { cookie: jar.hearth_session ? `hearth_session=${jar.hearth_session}` : undefined })).json.tracks;
card("mixes", "mix-onrepeat").querySelector(".play-fab").click();
check("the play button plays the mix in the zone", await until(async () => JSON.stringify(await queue()) === JSON.stringify(tracks)), [await queue(), tracks]);
await call(`/zones/${zoneId}/control`, { method: "POST", body: { action: "stop" }, cookie: admin });

w.prompt = () => "Kept jazz";
card("mixes", "mix-onrepeat").querySelector('[data-action="keep"]').click();
check("Keep as playlist saves its tracks as a playlist of yours", await until(async () => {
  const pl = (await call("/playlists", { cookie: `hearth_session=${jar.hearth_session}` })).json.find((p) => p.name === "Kept jazz");
  return pl && pl.tracks === tracks.length || pl?.track_count === tracks.length || (pl && (await call(`/playlists/${pl.id}`, { cookie: `hearth_session=${jar.hearth_session}` })).json.tracks.length === tracks.length);
}));

$(".for-you .mx-new-smart").click();
check("the smart playlist editor opens", await until(() => !!$(".mx-editor")));
const set = (sel, v) => { const el = $(`.mx-editor ${sel}`); el.value = v; el.dispatchEvent(new w.Event("input")); };
set(".mx-name", "Party time");
set(".mx-query", "genre:house");
check("…its preview counts what the search finds", await until(() => /10 tracks/.test(text($(".mx-editor .mx-preview") || {}))), text($(".mx-editor .mx-preview") || {}));
set(".mx-query", "year:");
set(".mx-query", "genre:house");
$(".mx-editor .mx-save").click();
check("…saved, it's on For you", await until(() => !!row("smart")?.querySelector(".fy-plugin-card")), [...$$(".for-you .fy-row")].map((r) => r.dataset.row));

await go(`#/album/${albums["Night Floor 1"].id}`); await sleep(800);
check("an album page has Radio", await until(() => !!$(".mx-radio-album")));
$(".mx-radio-album").click();
check("…which starts a radio in the zone (ten tracks like the album)", await until(async () => (await queue()).length === 10), await queue());
check("…that follows the zone", (await call(`/plugins/mixes/r/radio/${zoneId}`, { cookie: `hearth_session=${jar.hearth_session}` })).json.active === true);
await go("#/now"); await sleep(1000);
check("Now Playing offers More / Less like this while a radio plays", await until(() => !!$(".mx-steer .mx-more") && !!$(".mx-steer .mx-less"), 25000));
$(".mx-steer .mx-less").click();
check("…Less like this steers it", await until(async () => (await call(`/plugins/mixes/r/radio/${zoneId}`, { cookie: `hearth_session=${jar.hearth_session}` })).json.disliked?.length === 1));
await call(`/zones/${zoneId}/control`, { method: "POST", body: { action: "stop" }, cookie: admin });

check("no JS errors", errors.length === 0, errors.join(" | "));
console.log(JSON.stringify({ failures }));
process.exit(0);
