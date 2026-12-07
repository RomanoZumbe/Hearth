// "e2ecrawl" (finalization plan, phase 3): every page and every Settings tab of the web app in a
// real headless Chromium (Docker, image hearth-shot), as each kind of visitor: no accounts yet
// ("open"), then an admin, a user, a listener and a guest. A page fails on a JS exception or
// console error, a request that fails or is answered with an error, the error screen
// ("Something went wrong"), or an empty view. Something plays on a silent virtual output so the
// Now Playing, queue and zone views have content. Screenshots of failing pages go to LOGDIR.
//   HEARTH_URL=http://127.0.0.1:9350 node tests/e2e/crawl.mjs LOGDIR
import { writeFileSync } from "node:fs";
import { Browser, sleep, reporter, apiClient, login, counted } from "./browser.mjs";

const BASE = process.env.HEARTH_URL || "http://127.0.0.1:9350";
const OUT = process.argv[2] || ".";
const { check, done } = reporter();
const api = apiClient(BASE);

// what counts as a problem: browser.mjs's counted() (normal 404s for missing pictures and
// requests to other hosts left out)
const expected = (p) => counted([p], BASE).length === 0;
const report = {};

let b;
try { b = await Browser.start(); } catch (e) { check("the browser starts", false, e.message); done(); }

// ---- something to look at: a silent zone playing, a playlist, a tag, a favourite
const outputs = (await api("/outputs")).body;
const nulls = outputs.filter((o) => o.kind === "null");
const albums = (await api("/albums")).body;
const artists = (await api("/artists")).body;
const zid = nulls[0].zone_id;
await api(`/zones/${zid}/queue`, { method: "POST", body: { album_id: albums[0].id, mode: "replace" } });
for (let i = 0; i < 40 && (await api(`/zones/${zid}`)).body.state !== "playing"; i++) await sleep(250);
check("something plays on a virtual output", (await api(`/zones/${zid}`)).body.state === "playing");
// the plugins in the plugins folder switched on: their pages and Settings tabs are crawled too
const plugins = (await api("/plugins")).body?.plugins?.filter((x) => !x.builtin) || [];
for (const pl of plugins) await api(`/plugins/${pl.id}`, { method: "PUT", body: { approve: (pl.permissions || []).map((x) => x.id ?? x), enabled: true } });
check(`the plugins switched on (${plugins.map((x) => x.id).join(", ") || "none"})`, (await api("/plugins")).body?.plugins?.filter((x) => !x.builtin).every((x) => x.enabled));

/** The pages to visit: the sidebar's links as this visitor sees them, the detail pages, and
 * every Settings tab the visitor has. */
async function pagesFor(p, extra) {
  const nav = await p.eval(`[...document.querySelectorAll("#nav a[href^='#/'], .bottom-nav a[href^='#/']")].map((a) => a.getAttribute("href"))`) || [];
  const fixed = ["#/albums", "#/artists", "#/search", "#/search/tone", "#/radio", "#/inputs", "#/queue", "#/zones", "#/eq", "#/now",
    "#/playlists", "#/tags", "#/history/played", "#/history/year", "#/history/people", `#/album/${albums[0].id}`, `#/artist/${artists[0].id}`, ...extra];
  const pages = [...new Set([...nav, ...fixed])];
  await p.hash("#/settings", 1500);
  const tabs = await p.eval(`[...document.querySelectorAll("nav.tabs a[href^='#/settings/']")].map((a) => a.getAttribute("href"))`) || [];
  return { pages, tabs };
}

async function visit(p, who, h, settle = 1500) {
  const before = p.problems.length;
  await p.hash(h, settle);
  // the view has settled: no spinner left
  await p.until(`!document.querySelector("#view .loading, #view .spinner")`, 4000);
  const state = await p.eval(`(() => {
    const v = document.querySelector("#view");
    const h2 = v?.querySelector(".empty h2");
    // a value printed as text by mistake (replaceChildren and append turn null into "null")
    const leaked = [];
    for (const root of [v, document.querySelector("#player")].filter(Boolean)) {
      const w = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
      for (let n; (n = w.nextNode()); ) if (/^\\s*(null|undefined|NaN|\\[object Object\\])\\s*$/.test(n.nodeValue)) leaked.push(n.nodeValue.trim() + " in " + (n.parentElement?.className || n.parentElement?.tagName || "?"));
    }
    return { error: h2 && /Something went wrong/.test(h2.textContent) ? v.textContent.slice(0, 200) : leaked.length ? "shows " + leaked.slice(0, 3).join(", ") : null,
      empty: !v || v.children.length === 0, login: !!document.querySelector(".login-screen"), hash: location.hash };
  })()`).catch((e) => ({ error: e.message }));
  const problems = p.problems.slice(before).filter((x) => !expected(x));
  const ok = !state.error && !state.empty && !state.login && problems.length === 0;
  if (!ok) await p.screenshot(`${OUT}/e2ecrawl-${who}-${h.replace(/[^a-z0-9]+/gi, "_")}.png`);
  return { ok, state, problems };
}

async function crawl(who, cookie, extra = []) {
  const p = await b.open(`${BASE}/#/albums`, { cookie, settle: 3000 });
  const start = p.problems.filter((x) => !expected(x));
  check(`${who}: the app starts without errors`, start.length === 0 && !(await p.eval(`!!document.querySelector(".login-screen")`)), start.slice(0, 5));
  const { pages, tabs } = await pagesFor(p, extra);
  const bad = [];
  for (const h of [...pages, ...tabs]) {
    const r = await visit(p, who, h);
    if (!r.ok) bad.push({ page: h, ...r.state, problems: r.problems.slice(0, 4) });
  }
  report[who] = { pages, tabs, bad };
  writeFileSync(`${OUT}/e2ecrawl-report.json`, JSON.stringify(report, null, 1));
  check(`${who}: ${pages.length} pages and ${tabs.length} Settings tabs render (${tabs.map((t) => t.split("/").pop()).join(", ")})`, bad.length === 0,
    bad.map((x) => `${x.page}: ${x.error || (x.empty && "empty") || (x.login && "login screen") || ""} ${x.problems.map((q) => `${q.kind} ${q.status || ""} ${q.method || ""} ${(q.url || "").replace(BASE, "")} ${q.text || ""}`).join("; ")}`).join(" | "));
  await p.close();
  return tabs.map((t) => t.split("/").pop());
}

// ---- no accounts yet: everyone may do everything
const openTabs = await crawl("open", null, ["#/review", "#/review/suggestions", "#/setup"]);
check("open: the admin tabs are there (Devices, Plugins, About)", ["devices", "plugins", "about"].every((t) => openTabs.includes(t)), openTabs);

// ---- accounts: an admin, a user, a listener; guests may listen without logging in
const setup = await fetch(BASE + "/api/setup", { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ name: "Ada", password: "ada-pass-1" }) });
const admin = (setup.headers.get("set-cookie") || "").split(";")[0];
check("the first admin is made", setup.ok && !!admin);
await api("/users", { method: "POST", cookie: admin, body: { name: "Uma", role: "user", password: "uma-pass-1" } });
await api("/users", { method: "POST", cookie: admin, body: { name: "Leo", role: "listener", password: "leo-pass-1" } });
const user = await login(BASE, "Uma", "uma-pass-1");
const listener = await login(BASE, "Leo", "leo-pass-1");
const pl = (await api("/playlists", { method: "POST", cookie: admin, body: { name: "Crawl list", track_ids: [], visibility: "shared" } })).body;
const tag = (await api("/tags", { method: "POST", cookie: admin, body: { name: "Crawl tag", category_id: (await api("/tags/categories", { cookie: admin })).body[0]?.id } })).body;
const extra = [`#/playlist/${pl?.id}`, tag?.id ? `#/tag/${tag.id}` : "#/tags", "#/activity"];

const adminTabs = await crawl("admin", admin, [...extra, "#/review", "#/review/suggestions", "#/setup"]);
check("admin: Users, Change log, Plugins, Devices are there", ["users", "changelog", "plugins", "devices", "account"].every((t) => adminTabs.includes(t)), adminTabs);
const userTabs = await crawl("user", user, extra);
check("user: appearance, alarms and account, no admin tabs", ["appearance", "alarms", "account"].every((t) => userTabs.includes(t)) && !["users", "devices", "plugins", "changelog"].some((t) => userTabs.includes(t)), userTabs);
const listenerTabs = await crawl("listener", listener, extra);
check("listener: no tabs that need abilities they lack", !["appearance", "alarms", "devices", "users"].some((t) => listenerTabs.includes(t)) && listenerTabs.includes("account"), listenerTabs);
const guestTabs = await crawl("guest", null, extra.filter((x) => x !== "#/activity"));
check("guest: This device only among the settings, no account", guestTabs.includes("device") && !guestTabs.includes("account") && !guestTabs.includes("devices"), guestTabs);

b.stop();
done();
