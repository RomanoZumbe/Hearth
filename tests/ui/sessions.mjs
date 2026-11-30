// UI test "sessionsgui" (multi-user phase 10): shared listening in the web app. The player bar's
// "I'm listening" button joins and leaves; the people listening show as avatars in the player
// bar, Now Playing and the zone panel (someone joining elsewhere appears live); History marks
// a play you listened along to.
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
await call("/users", { method: "POST", body: { name: "Uma", role: "user", password: "uma-pass-1" }, cookie: admin });
await call("/users", { method: "POST", body: { name: "Leo", role: "user", password: "leo-pass-1" }, cookie: admin });
const uma = (await call("/login", { method: "POST", body: { name: "Uma", password: "uma-pass-1" } })).cookie;
const outs = (await call("/outputs", { cookie: admin })).json.sort((a, b) => a.name.localeCompare(b.name));
const zone = (await call("/zones", { cookie: admin })).json.find((z) => z.outputs.some((o) => o.id === outs[0].id));
w.localStorage.setItem("hearth.zone", zone.id);
const album = (await call("/albums", { cookie: admin })).json.find((a) => a.title === "Long Tones");
await call(`/zones/${zone.id}/queue`, { method: "POST", body: { album_id: album.id, mode: "replace" }, cookie: uma });
check("starting the album made Uma a listener there", await until(async () => ((await call(`/zones/${zone.id}`, { cookie: admin })).json.session?.members || []).map((m) => m.name).join() === "Uma"));
await call(`/zones/${zone.id}/listen`, { method: "DELETE", cookie: uma }); // (she steps out, for what follows)
await import(fileUrl(`${WEB}/app.js`));
await sleep(800);
await login("Leo", "leo-pass-1");
await go("#/albums"); await sleep(300);

const barBtn = () => $('.player .session-strip [data-action="listen"]');
const members = async () => ((await call(`/zones/${zone.id}`, { cookie: admin })).json.session?.members || []).map((m) => m.name);
check("the player bar offers 'I'm listening'", !!barBtn() && /I'm listening/.test(text(barBtn())) && barBtn().getAttribute("aria-pressed") === "false");
barBtn().click();
check("…joining: on the server, the button says so, his avatar shows", await until(async () => (await members()).join() === "Leo") && await until(() => /Listening/.test(text(barBtn())) && barBtn().getAttribute("aria-pressed") === "true" && $$(".player .session-people .avatar").length === 1));
await call(`/zones/${zone.id}/listen`, { method: "POST", cookie: uma });
check("Uma joins elsewhere: two avatars, live", await until(() => $$(".player .session-people .avatar").length === 2) && /Leo \(host/.test($(".player .session-people").title), $(".player .session-people")?.title);
await go("#/now"); await sleep(600);
check("Now Playing shows who is listening", $$(".np-session .session-people .avatar").length === 2);
await go("#/albums"); await sleep(300);
$(".player .zone-btn, .player .zc-more")?.click(); await sleep(400);
check("the zone panel too", $$(`.zp-zone[data-zone="${zone.id}"] .session-people .avatar`).length === 2);
w.document.querySelector(".backdrop")?.click(); await sleep(200);

// a play he listened along to
await sleep(2500);
await call(`/zones/${zone.id}/control`, { method: "POST", body: { action: "stop" }, cookie: admin });
await sleep(800);
await go("#/history"); await sleep(1200);
const row = () => $$(".play-row").find((r) => /Long Tones/.test(text(r)));
check("History: the play, marked 'listened along'", await until(() => !!row() && /listened along/.test(text(row())), 6000), row() && text(row()));

await go("#/albums"); await sleep(300);
barBtn().click();
check("leaving: in a stopped zone the button goes away", await until(async () => (await members()).join() === "Uma") && await until(() => !barBtn()));
await call(`/zones/${zone.id}/queue`, { method: "POST", body: { album_id: album.id, mode: "replace" }, cookie: uma });
check("…and is back while something plays there", await until(() => !!barBtn() && /I'm listening/.test(text(barBtn()))));
const lq = await call(`/zones/${zone.id}/queue`, { method: "POST", body: { track_ids: [(await call(`/albums/${album.id}`, { cookie: admin })).json.tracks[0].id], mode: "append" }, cookie: cookieHeader() });
check("adding a track makes Leo a listener: the button says Listening", lq.status === 200 && await until(() => /Listening/.test(text(barBtn())) && barBtn().getAttribute("aria-pressed") === "true"));
await call(`/zones/${zone.id}/control`, { method: "POST", body: { action: "stop" }, cookie: admin });
check("no JS errors", errors.length === 0, errors.join(" | "));
console.log(JSON.stringify({ failures }));
process.exit(0);
