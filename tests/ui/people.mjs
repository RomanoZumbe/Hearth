// UI test "peoplegui" (multi-user phase 4): History per person. A person sees only their own
// plays (no person filter, no People tab); an admin picks Everyone or someone, and the People
// tab compares them. The same fixture as tests/api/people.py, written into the database.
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
const tabs = () => $$(".history-tabs a").map((a) => text(a));
const change = (el, v) => { el.value = v; el.dispatchEvent(new w.Event("change", { bubbles: true })); };

const admin = (await call("/setup", { method: "POST", body: { name: "Admin", password: "admin-pass-1" } })).cookie;
const ids = {};
for (const [name, role] of [["Uma", "user"], ["Leo", "listener"], ["Vic", "user"]]) ids[name] = (await call("/users", { method: "POST", body: { name, role, password: `${name.toLowerCase()}-pass-1` }, cookie: admin })).json.id;
const db = new DatabaseSync(process.env.HEARTH_DB);
const ins = db.prepare("INSERT INTO plays(kind, started, ended, played_ms, counted, title, artist, album, zone_id, zone_name, outputs, user_id, user_name) VALUES ('library', ?, ?, ?, 1, ?, ?, 'Album', ?, ?, '[]', ?, ?)");
let t = Date.now() - 3 * 3600000;
for (const [who, artist, secs, zone, n] of [["Uma", "Artist A", 200, "Living", 4], ["Uma", "Artist B", 100, "Living", 2], ["Leo", "Artist A", 100, "Kitchen", 3], ["Leo", "Artist C", 100, "Kitchen", 1], ["Vic", "Artist D", 100, "Living", 2], [null, "Artist A", 60, "Kitchen", 1]]) {
  for (let i = 0; i < n; i++) { ins.run(t, t + secs * 1000, secs * 1000, `${who || "Guest"} song ${i}`, artist, `z-${zone}`, zone, who ? ids[who] : null, who); t += secs * 1000 + 1000; }
}
db.close();
w.localStorage.setItem("hearth.reports", JSON.stringify({ period: "all" }));

await import(fileUrl(`${WEB}/app.js`));
await sleep(800);

// ---- a person
await login("Uma", "uma-pass-1");
await go("#/history/played"); await sleep(900);
const rows = () => $$(".plays .play-row");
check("Uma's History: only her own six plays", await until(() => rows().length === 6) && rows().every((r) => /Uma song/.test(text(r))), rows().length);
check("…no person filter, no People tab", !$(".person-filter") && !tabs().includes("People"), tabs().join());
await go("#/history/overview"); await sleep(1200);
check("her overview counts her plays", /Plays\s*6(?!\d)/.test(text($(".stat-tiles") || $(".view"))), text($(".stat-tiles") || { textContent: "" }).slice(0, 120));

// ---- an admin
await login("Admin", "admin-pass-1");
await go("#/history/played"); await sleep(900);
const pf = () => $(".plays-tools .person-filter");
check("an admin: a person filter (Me, Everyone, each person) and the People tab", await until(() => pf() && pf().options.length === 5) && [...pf().options].map((o) => o.textContent).join() === "Me,Everyone,Leo,Uma,Vic" && tabs().includes("People"),
  pf() && [...pf().options].map((o) => o.textContent));
change(pf(), "all"); await sleep(900);
check("Everyone: all thirteen plays, each with whose it is", await until(() => rows().length === 13) && rows().some((r) => /· Leo/.test(text(r))) && rows().some((r) => /a guest/.test(text(r))), rows().length);
change(pf(), String(ids.Leo)); await sleep(900);
check("Leo: his four", await until(() => rows().length === 4) && rows().every((r) => /Leo song/.test(text(r))));
change(pf(), "me"); await sleep(300);

await go("#/history/people"); await sleep(1500);
const card = (title) => $$(".people-report .viz-card").find((c) => text(c.querySelector("h3")) === title);
check("People: who listens how much, by time", await until(() => !!card("Who listens how much")) && card("Who listens how much").querySelectorAll(".ppl-row").length === 4
  && [...card("Who listens how much").querySelectorAll(".ppl-name")].map((n) => text(n)).join() === "Uma,Leo,Vic,Guests and before accounts");
check("…top artists side by side", [...card("Top artists, side by side").querySelectorAll(".ppl-top")].length === 4 && /Artist A\s*4/.test(text(card("Top artists, side by side").querySelector(`.ppl-top[data-user="${ids.Uma}"]`))));
check("…shared favourites: Artist A, Leo and Uma", /Artist A/.test(text(card("Shared favourites"))) && /2 people · 7 plays · Leo, Uma/.test(text(card("Shared favourites"))));
check("…how alike the two who listen most are: 85%", text(card("How alike").querySelector(".ppl-pct")) === "85%" && /Both listen to.*Artist A/.test(text(card("How alike"))), text(card("How alike")));
change(card("How alike").querySelectorAll("select")[1], String(ids.Vic)); await sleep(1300);
check("…Uma and Vic: nothing in common", await until(() => text(card("How alike")?.querySelector(".ppl-pct")) === "0%") && /No artist in common/.test(text(card("How alike"))));
check("…who starts what where", [...card("Who starts what where").querySelectorAll("thead th")].map((th) => text(th)).filter(Boolean).sort().join() === "Kitchen,Living"
  && /Uma\s*6\s*0|Uma\s*0\s*6/.test(text(card("Who starts what where").querySelector(`tr[data-user="${ids.Uma}"]`))));

check("no JS errors", errors.length === 0, errors.join(" | "));
console.log(JSON.stringify({ failures }));
process.exit(0);
