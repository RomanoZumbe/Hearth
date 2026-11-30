// UI test "foryougui" (multi-user phase 6): "For you" on a person's start page, and a device
// following whoever is logged in (zone, appearance profile). The same kind of fixture as
// tests/api/foryou.py, written into the database. jsdom can't reload: after a login the test
// asks the app what a reload would show (window.hearthMe).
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
const until = async (cond, ms = 5000) => { for (let t = 0; t < ms; t += 50) { if (await cond()) return true; await sleep(50); } return !!(await cond()); };
const login = async (name, password) => {
  for (const k of Object.keys(jar)) delete jar[k];
  await fetch("/api/login", { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ name, password }) });
  w.document.querySelector(".login-screen")?.remove();
  await w.hearthMe(); await sleep(400);
};

const admin = (await call("/setup", { method: "POST", body: { name: "Admin", password: "admin-pass-1" } })).cookie;
await call("/users", { method: "POST", body: { name: "Uma", role: "user", password: "uma-pass-1" }, cookie: admin });
const uma = (await call("/login", { method: "POST", body: { name: "Uma", password: "uma-pass-1" } })).cookie;
const uid = (await call("/users", { cookie: admin })).json.find((u) => u.name === "Uma").id;
const albums = Object.fromEntries((await call("/albums", { cookie: admin })).json.map((a) => [a.title, a]));
const artists = Object.fromEntries((await call("/artists", { cookie: admin })).json.map((a) => [a.name, a]));
await call("/favorites", { method: "POST", body: { kind: "artist", id: artists["Test Band"].id }, cookie: uma });
const db = new DatabaseSync(process.env.HEARTH_DB);
const track = (album) => db.prepare("SELECT id, title, artist FROM tracks WHERE album_id = ? LIMIT 1").get(album);
const ins = db.prepare("INSERT INTO plays(kind, started, ended, played_ms, counted, track_id, title, artist, album, album_id, zone_name, outputs, user_id, user_name) VALUES ('library', ?, ?, 200000, 1, ?, ?, ?, 'x', ?, 'Living', '[]', ?, 'Uma')");
const now = Date.now();
const play = (t, album) => { const tr = track(album); ins.run(t, t + 200000, tr.id, tr.title, tr.artist, album, uid); };
for (let i = 0; i < 3; i++) play(now - 40 * 86400000 + i * 300000, albums.Compressed.id);
play(now - 7200000, albums["Long Tones"].id); play(now - 3600000, albums["Long Tones"].id);
db.prepare("UPDATE tracks SET genre = 'Ambient' WHERE album_id IN (?, ?)").run(albums["First Light"].id, albums.Sync.id);
const born = Math.floor(now / 1000) - 10 * 86400;
db.prepare("INSERT OR REPLACE INTO meta(key, value) VALUES ('library_born', ?)").run(String(born));
db.prepare("UPDATE albums SET added_at = ?").run(born - 86400);
db.prepare("UPDATE albums SET added_at = ? WHERE id = ?").run(Math.floor(now / 1000) - 86400, albums["Long Tones"].id);
db.close();

await import(fileUrl(`${WEB}/app.js`));
await sleep(800);
check("a guest's start page: no For you", await until(() => !!$(".view .grid")) && !$(".for-you .fy-row"));
await login("Uma", "uma-pass-1");
await go("#/albums"); await sleep(1200);
const row = (k) => $(`.for-you .fy-row[data-row="${k}"]`);
const titles = (k) => [...(row(k)?.querySelectorAll(".card") || [])].map((c) => c.getAttribute("aria-label") || text(c.querySelector(".card-title, .meta b, .title") || c));
check("Uma's start page: For you, above her albums", await until(() => !!row("recent")) && /For you/.test(text($(".for-you .fy-title"))) && $(".for-you").nextElementSibling?.classList.contains("view-head"));
check("…recently played, played a lot not lately, more like her favourites, new from artists she likes", ["recent", "lately", "like", "new"].every((k) => row(k)?.querySelectorAll(".card").length >= 1),
  ["recent", "lately", "like", "new"].map((k) => row(k)?.querySelectorAll(".card").length));
check("…the suggestion says why", /Like Test Band/.test(text(row("like"))) && /Sync/.test(text(row("like"))));
check("…the new album: Long Tones", /Long Tones/.test(text(row("new"))));

// the zone follows her
const zones = (await call("/zones", { cookie: admin })).json;
const z2 = zones.find((z) => z.name === "Virtual Output 1");
w.document.querySelector(".zone-btn").click(); await sleep(200);
[...$$(".zone-panel .zp-main")].find((b) => /Virtual Output 1/.test(text(b)))?.click(); await sleep(500);
w.document.querySelector(".backdrop")?.click(); await sleep(100);
check("picking a zone remembers it for her", await until(async () => (await call("/me", { cookie: uma })).json.prefs?.zone === z2.id));
w.localStorage.removeItem("hearth.zone");
await call("/me/prefs", { method: "PUT", body: { profile: "default" }, cookie: uma });
w.localStorage.setItem("hearth.profile", "local");
await w.hearthMe(); await sleep(500);
check("another device (nothing stored): it follows her zone", w.localStorage.getItem("hearth.zone") === z2.id && /Virtual Output 1/.test(text($(".zone-btn"))));
check("…and her appearance profile", w.localStorage.getItem("hearth.profile") === "default");

check("no JS errors", errors.length === 0, errors.join(" | "));
console.log(JSON.stringify({ failures }));
process.exit(0);
