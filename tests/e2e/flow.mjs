// "e2eflow" (finalization plan, phase 3): the main flows end to end in a real headless Chromium
// (Docker, image hearth-shot), with real mouse clicks and typing, on a fresh server with no
// config file and two silent virtual outputs:
//   1. the first-run wizard (admin account, music folder, name, speakers, phones, done);
//   2. log out and log in again;  3. browse to an album;  4. play it on a virtual speaker;
//   5. group the two speakers;  6. change the EQ;  7. make a playlist;  8. open Review;
//   9. switch a plugin on (Milkdrop);  10. log out.
// Each step is checked through the API as well. No JS errors or failed requests along the way.
//   HEARTH_URL=… node tests/e2e/flow.mjs MUSICROOT LOGDIR
import { realpathSync } from "node:fs";
import { Browser, sleep, reporter, apiClient, login, counted } from "./browser.mjs";

const BASE = process.env.HEARTH_URL || "http://127.0.0.1:9350";
const ROOTDIR = realpathSync(process.argv[2]);
const OUT = process.argv[3] || ".";
const { check, done } = reporter();
const api = apiClient(BASE);
const until = async (fn, ms = 8000) => { for (let t = 0; t < ms; t += 150) { if (await fn()) return true; await sleep(150); } return !!(await fn()); };

let b;
try { b = await Browser.start(); } catch (e) { check("the browser starts", false, e.message); done(); }
const p = await b.open(`${BASE}/`, { settle: 3000 });
const step = () => p.eval(`document.querySelector(".setup-body")?.dataset.step`);
const fail = async (what) => { await p.screenshot(`${OUT}/e2eflow-${what}.png`); };
const attempt = async (what, fn) => { try { return await fn(); } catch (e) { await fail(what); check(`${what}: ${e.message}`, false); return null; } };

// ---- 1. the first-run wizard
check("1. a fresh server opens the setup wizard", await p.until(`location.hash === "#/setup" && !!document.querySelector(".setup-view")`), await p.eval("location.hash"));
await attempt("wizard", async () => {
  await p.type('[data-field="name"]', "Ada");
  await p.type('[data-field="password"]', "ada-pass-1");
  await p.click('[data-action="create-admin"]');
  check("…the admin account is made, on to the music", await p.until(`document.querySelector(".setup-body")?.dataset.step === "music"`) && (await api("/status")).body.users === true);
  await p.until(`!!document.querySelector('.folder-dir[data-path="${ROOTDIR}"]')`);
  await p.click(`.folder-dir[data-path="${ROOTDIR}"]`);
  await p.until(`!!document.querySelector('.folder-dir[data-path="${ROOTDIR}/basic"]')`);
  await p.click(`.folder-dir[data-path="${ROOTDIR}/basic"]`);
  await p.until(`!!document.querySelector('.folder-here [data-action="add-folder"]')`);
  await p.click('.folder-here [data-action="add-folder"]');
  check("…a music folder picked in the folder browser", await p.until(`!!document.querySelector('.folder-row[data-path="${ROOTDIR}/basic"]')`));
  await p.click('.setup-nav [data-action="next"]');
  check("…the name step", (await step()) === "name");
  await p.type('[data-field="server-name"]', "Flow Den");
  await p.click('[data-action="save-name"]');
  await p.click('.setup-nav [data-action="next"]');
  check("…the speakers found: the two virtual outputs", (await step()) === "speakers" && await p.until(`document.querySelectorAll(".setup-speakers [data-output]").length === 2`));
  await p.click('.setup-nav [data-action="next"]');
  await p.click('.setup-nav [data-action="next"]');
  check("…phones & apps, then done", (await step()) === "done");
  await p.click('.setup-nav [data-action="finish"]');
  check("…start listening: the albums, the setup is finished", await p.until(`location.hash === "#/albums" && document.querySelectorAll("#view .card").length > 0`, 12000));
});
const adminCookie = await login(BASE, "Ada", "ada-pass-1");
const st = (await api("/setup/state", { cookie: adminCookie })).body;
check("…saved on the server: done, the name, the folder", st?.done === true && st?.name === "Flow Den" && (await api("/library/folders", { cookie: adminCookie })).body?.folders?.some?.((f) => f.path.endsWith("/basic")), st);

// ---- 2. log out, log in
const me = () => p.eval(`fetch("/api/me").then((r) => r.json())`);
await attempt("login", async () => {
  await p.click("#user-btn");
  await p.click('.user-menu [data-action="logout"]');
  await sleep(2500);
  check("2. logged out: a guest now (guests may listen at home)", (await me()).who?.kind !== "user", await me());
  await p.click("#user-btn");
  await p.click('.user-menu [data-action="login"]');
  await p.until(`!!document.querySelector(".login-screen")`);
  await p.type('.login-screen input[name="username"]', "Ada");
  await p.type('.login-screen input[name="password"]', "ada-pass-1");
  await p.click('.login-screen button[type="submit"]');
  await sleep(3000);
  const m = await me();
  check("…logged in again with name and password", m.who?.kind === "user" && m.who.user?.name === "Ada", m.who);
});

// ---- 3. browse, 4. play
const albums = (await api("/albums", { cookie: adminCookie })).body;
const album = albums.find((a) => a.track_count > 1) || albums[0];
await attempt("play", async () => {
  await p.hash("#/albums", 1500);
  await p.click(`#view .card[data-album="${album.id}"]`);
  check("3. an album opens from the albums", await p.until(`location.hash === "#/album/${album.id}" && document.querySelectorAll("#view tr[data-track]").length === ${album.track_count}`), await p.eval("location.hash"));
  await p.clickText("#view .btn.primary", "Play");
  const playing = await until(async () => (await api("/zones", { cookie: adminCookie })).body.some((z) => z.state === "playing" && z.now_playing?.album_id === album.id));
  check("4. Play: the album plays on a virtual speaker", playing, (await api("/zones", { cookie: adminCookie })).body.map((z) => [z.name, z.state]));
  // the player bar now holds the Listening button too: nothing in its right part overlaps (the
  // zone button ran under the volume), and the page doesn't scroll sideways, at several widths
  await p.until(`!!document.querySelector("#player .right .zone-btn")`);
  const bad = [];
  for (const width of [1440, 1280, 1100, 900]) {
    await p.send("Emulation.setDeviceMetricsOverride", { width, height: 860, deviceScaleFactor: 1, mobile: false });
    await sleep(500);
    const r = await p.eval(`(() => {
      const kids = [...document.querySelectorAll("#player .right > *, #player .right .zone-btn")].filter((e) => e.getClientRects().length && getComputedStyle(e).visibility !== "hidden");
      const box = (e) => e.getBoundingClientRect(), name = (e) => e.className || e.tagName;
      const hits = [];
      for (let i = 0; i < kids.length; i++) for (let j = i + 1; j < kids.length; j++) {
        const a = box(kids[i]), b = box(kids[j]);
        if (kids[i].contains(kids[j]) || kids[j].contains(kids[i]) || !a.width || !b.width) continue;
        if (a.left < b.right - 1 && b.left < a.right - 1 && a.top < b.bottom - 1 && b.top < a.bottom - 1) hits.push(name(kids[i]) + " / " + name(kids[j]));
      }
      return { scroll: document.documentElement.scrollWidth - innerWidth, hits };
    })()`);
    if (r.scroll > 0 || r.hits.length) bad.push({ width, ...r });
  }
  await p.send("Emulation.setDeviceMetricsOverride", { width: 1280, height: 860, deviceScaleFactor: 1, mobile: false });
  check("…the player bar's right part doesn't overlap and the page doesn't scroll sideways (1440–900 px)", bad.length === 0, bad);
});

// ---- 5. group the two speakers
await attempt("group", async () => {
  await p.click(".zone-btn");
  await p.until(`!!document.querySelector(".zone-panel .zp-actions")`);
  await p.eval(`(() => { const row = [...document.querySelectorAll(".zone-panel .zp-zone")].find((r) => r.querySelector(".zp-actions")); [...row.querySelectorAll("button")].find((b) => b.textContent.trim() === "Group").setAttribute("data-e2e", "group"); })()`);
  await p.click('[data-e2e="group"]');
  await p.eval(`(() => { const l = [...document.querySelectorAll(".zone-panel label.pi")].find((x) => !x.querySelector("input").checked); l.setAttribute("data-e2e", "other"); })()`);
  await p.click('[data-e2e="other"]');
  await p.clickText(".zone-panel button", "Apply");
  const grouped = await until(async () => (await api("/zones", { cookie: adminCookie })).body.some((z) => z.outputs.length === 2));
  check("5. the two speakers grouped in the zone panel", grouped, (await api("/zones", { cookie: adminCookie })).body.map((z) => z.outputs.length));
  await p.key("Escape");
});

// ---- 6. change the EQ
await attempt("eq", async () => {
  await p.hash("#/eq", 2000);
  await p.until(`document.querySelectorAll(".eq-presets button").length > 0`);
  await p.clickText(".eq-presets button", "Bass boost");
  const outs = (await api("/outputs", { cookie: adminCookie })).body.filter((o) => o.kind === "null");
  const eqs = async () => Promise.all(outs.map(async (o) => (await api(`/outputs/${encodeURIComponent(o.id)}/eq`, { cookie: adminCookie })).body?.eq));
  check("6. the EQ page: a preset saved for the speaker", await until(async () => (await eqs()).some((e) => e?.bands?.[0]?.kind === "low_shelf" && e.bands[0].gain_db === 6)), await eqs());
});

// ---- 7. make a playlist
await attempt("playlist", async () => {
  await p.hash("#/playlists", 1500);
  p.dialogs.push("Flow list");
  await p.clickText("#view button", "New playlist");
  const made = await until(async () => (await api("/playlists", { cookie: adminCookie })).body.some((x) => x.name === "Flow list"));
  const pl = (await api("/playlists", { cookie: adminCookie })).body.find((x) => x.name === "Flow list");
  check("7. a new playlist, opened", made && await p.until(`location.hash === "#/playlist/${pl?.id}"`), await p.eval("location.hash"));
});

// ---- 8. open Review
await attempt("review", async () => {
  await p.hash("#/review", 2000);
  const h1 = await p.eval(`document.querySelector("#view h1")?.textContent`);
  const err = await p.eval(`/Something went wrong/.test(document.querySelector("#view")?.textContent || "")`);
  check("8. Review opens", h1 === "Review" && !err, h1);
});

// ---- 9. switch a plugin on
await attempt("plugin", async () => {
  await p.hash("#/settings/plugins", 2000);
  await p.until(`!!document.querySelector('.plugin-row[data-plugin="milkdrop"] .switch')`);
  await p.click('.plugin-row[data-plugin="milkdrop"] .switch');
  if (await p.until(`!!document.querySelector('.modal.plugin-approve [data-action="approve-plugin"]')`, 3000)) await p.click('.modal.plugin-approve [data-action="approve-plugin"]');
  const on = await until(async () => (await api("/plugins", { cookie: adminCookie })).body.plugins.find((x) => x.id === "milkdrop")?.enabled === true);
  check("9. Milkdrop switched on in Settings → Plugins (permissions approved)", on);
  check("…and loaded in the page", await p.until(`(window.hearthPlugins?.owners?.() || []).includes("milkdrop")`, 6000), await p.eval(`window.hearthPlugins?.owners?.()`));
});

// ---- 10. log out
const beforeLogout = p.problems.length;
await attempt("logout", async () => {
  await p.click("#user-btn");
  await p.click('.user-menu [data-action="logout"]');
  await sleep(2500);
  const m = await me();
  check("10. logged out", m.who?.kind !== "user" && !m.user, m);
});

// while logging out, the old page may still ask for something with the ended login (401/403)
// before it reloads: not a fault
const problems = counted(p.problems.filter((x, i) => !(i >= beforeLogout && x.kind === "http" && (x.status === 401 || x.status === 403))), BASE);
check("no JS errors or failed requests along the way", problems.length === 0, problems.slice(0, 8));
await p.close();
b.stop();
done();
