// Suite "extensiongui": the browser extension in a real Chromium (headless, muted, its sound
// cards out of reach), driven over the DevTools protocol. It links in the settings page (an admin
// approves it over the API), plays a test page's tone into the zone of a fake MPD speaker from
// the button on the video (real, trusted clicks), and checks the level that arrives, Now Playing
// from the page's media session, the browser's input, then Stop from the page's menu. Last, the
// whole-tab capture of the toolbar popup, when this Chromium lets a test press the toolbar button.
// Nothing is audible: --disable-audio-output (a fake output device; --mute-audio would also mute
// the tab capture), no PulseAudio/PipeWire/ALSA, and the speaker is a fake.
// Skipped (passing) when no Chromium is found: HEARTH_CHROME or Playwright's Chrome for Testing.
import { spawn, execFileSync } from "node:child_process";
import { existsSync, mkdtempSync, readFileSync, readdirSync, writeFileSync, rmSync } from "node:fs";
import { createServer } from "node:http";
import { tmpdir, homedir } from "node:os";
import { join, dirname } from "node:path";
import { fileURLToPath } from "node:url";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "../..");
const B = process.env.HEARTH_URL || "http://127.0.0.1:9350";
const FAKE = process.argv[2];
const SERVER_LOG = process.argv[3]; // the server's log: audio it had to fill in
let failures = 0;
const check = (name, cond, info = "") => { if (!cond) failures++; console.log(cond ? "PASS" : "FAIL", name, cond ? "" : typeof info === "string" ? info : JSON.stringify(info)); };
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const FS = 2 ** 23;

function findChrome() {
  if (process.env.HEARTH_CHROME) return process.env.HEARTH_CHROME;
  const base = join(homedir(), ".cache/ms-playwright");
  if (!existsSync(base)) return null;
  const dirs = readdirSync(base).filter((d) => /^chromium-\d+$/.test(d)).sort((a, b) => +b.split("-")[1] - +a.split("-")[1]);
  for (const d of dirs) {
    const c = join(base, d, "chrome-linux64/chrome");
    if (existsSync(c)) return c;
  }
  return null;
}
const CHROME = findChrome();
if (!CHROME) {
  console.log("SKIP no Chromium (set HEARTH_CHROME)");
  console.log("ALL PASSED");
  process.exit(0);
}

async function req(path, { method = "GET", body, cookie } = {}) {
  const headers = { "content-type": "application/json" };
  if (cookie) headers.cookie = cookie;
  const r = await fetch(B + path, { method, headers, body: body === undefined ? undefined : JSON.stringify(body) });
  const t = await r.text();
  let j = null;
  try { j = t ? JSON.parse(t) : null; } catch { j = t; }
  return { status: r.status, body: j, headers: r.headers };
}
async function wait(fn, ms = 10000) {
  for (let t = 0; t < ms; t += 200) {
    const v = await fn().catch(() => null);
    if (v) return v;
    await sleep(200);
  }
  return fn().catch(() => null);
}
const fake = () => JSON.parse(readFileSync(FAKE, "utf8"));

// ---- the extension, a test page with a tone, the browser
const work = mkdtempSync(join(tmpdir(), "hearth-ext-"));
execFileSync("python3", [join(ROOT, "browser/build.py"), join(work, "ext")], { stdio: "ignore" });
execFileSync("ffmpeg", ["-loglevel", "quiet", "-f", "lavfi", "-i", "aevalsrc=0.25*sin(2*PI*1000*t)|0.25*sin(2*PI*1000*t):s=44100", "-t", "60", "-c:a", "pcm_s16le", join(work, "tone.wav")]);
writeFileSync(join(work, "page.html"), `<!doctype html><meta charset="utf-8"><title>Tone page</title>
<body style="margin:0;background:#222"><video id="v" src="tone.wav" loop autoplay style="display:block;margin:40px;width:640px;height:360px;background:#000"></video>
<script>navigator.mediaSession.metadata = new MediaMetadata({ title: "Test Tone", artist: "Hearth Tests" });</script>`);
const site = createServer((rq, rs) => {
  const f = join(work, rq.url.split("?")[0].replace(/^\/+/, "") || "page.html");
  if (!existsSync(f) || !f.startsWith(work)) { rs.writeHead(404); rs.end(); return; }
  // YouTube's own rules for its pages: scripts only by nonce, Trusted Types (the tap's worklet
  // has to load anyway)
  const csp = { "content-security-policy": "require-trusted-types-for 'script'; script-src 'nonce-fake' 'strict-dynamic'; object-src 'none'; base-uri 'self'" };
  rs.writeHead(200, { "content-type": f.endsWith(".wav") ? "audio/wav" : "text/html", ...(rq.url.startsWith("/watch") ? csp : {}) });
  rs.end(readFileSync(f));
});
await new Promise((r) => site.listen(0, "127.0.0.1", r));
const PAGE = `http://127.0.0.1:${site.address().port}/page.html`;

// A stand-in for a YouTube watch page (its player's control bar, title and channel), served over
// HTTPS with a throwaway certificate: the browser maps www.youtube.com here.
execFileSync("openssl", ["req", "-x509", "-newkey", "rsa:2048", "-nodes", "-subj", "/CN=www.youtube.com", "-days", "1", "-keyout", join(work, "key.pem"), "-out", join(work, "cert.pem")], { stdio: "ignore" });
writeFileSync(join(work, "watch.html"), `<!doctype html><meta charset="utf-8"><title>Fake Video Title - YouTube</title>
<body style="margin:0;background:#111;color:#eee"><div class="html5-video-player" style="position:relative;width:640px;margin:40px">
<video src="tone.wav" loop autoplay style="display:block;width:640px;height:360px;background:#000"></video>
<div class="ytp-chrome-bottom" style="height:40px;display:flex;justify-content:flex-end"><div class="ytp-right-controls" style="display:flex"><button class="ytp-settings-button">S</button></div></div></div>
<h1 class="ytd-watch-metadata">Fake Video Title</h1><ytd-channel-name><a href="#">Fake Channel</a></ytd-channel-name>`);
const { createServer: createHttps } = await import("node:https");
const yt = createHttps({ key: readFileSync(join(work, "key.pem")), cert: readFileSync(join(work, "cert.pem")) }, (rq, rs) => {
  const name = rq.url.startsWith("/watch") ? "watch.html" : rq.url.split("?")[0].replace(/^\/+/, "");
  const f = join(work, name);
  if (!name || !existsSync(f)) { rs.writeHead(404); rs.end(); return; }
  // YouTube's own rules for its pages: scripts only by nonce, Trusted Types (the tap's worklet
  // has to load anyway)
  const csp = { "content-security-policy": "require-trusted-types-for 'script'; script-src 'nonce-fake' 'strict-dynamic'; object-src 'none'; base-uri 'self'" };
  rs.writeHead(200, { "content-type": f.endsWith(".wav") ? "audio/wav" : "text/html", ...(rq.url.startsWith("/watch") ? csp : {}) });
  rs.end(readFileSync(f));
});
await new Promise((r) => yt.listen(0, "127.0.0.1", r));
const YT = `https://www.youtube.com:${yt.address().port}/watch?v=abcdefghijk`;

const profile = join(work, "profile");
const chrome = spawn(CHROME, [
  "--headless=new", "--disable-audio-output", "--no-first-run", "--no-default-browser-check", "--autoplay-policy=no-user-gesture-required",
  `--user-data-dir=${profile}`, "--remote-debugging-port=0", "--enable-unsafe-extension-debugging",
  `--load-extension=${join(work, "ext/chromium")}`, `--disable-extensions-except=${join(work, "ext/chromium")}`, "--window-size=1100,800",
  `--host-resolver-rules=MAP www.youtube.com 127.0.0.1`, "--ignore-certificate-errors", "about:blank",
], { env: { ...process.env, PULSE_SERVER: "unix:/nonexistent", PIPEWIRE_REMOTE: "/nonexistent", ALSA_CONFIG_PATH: "/nonexistent" }, stdio: "ignore" });
const portFile = join(profile, "DevToolsActivePort");
await wait(async () => existsSync(portFile) && readFileSync(portFile, "utf8").includes("\n"), 15000);
const [port, path] = readFileSync(portFile, "utf8").trim().split("\n");

// ---- a small DevTools client
const ws = new WebSocket(`ws://127.0.0.1:${port}${path}`);
await new Promise((r, j) => { ws.onopen = r; ws.onerror = j; });
let nextId = 1;
const pending = new Map();
ws.onmessage = (m) => {
  const d = JSON.parse(m.data);
  if (d.id && pending.has(d.id)) { pending.get(d.id)(d); pending.delete(d.id); }
};
const cdp = (method, params = {}, sessionId) => new Promise((res, rej) => {
  const id = nextId++;
  pending.set(id, (d) => (d.error ? rej(new Error(`${method}: ${d.error.message}`)) : res(d.result)));
  ws.send(JSON.stringify({ id, method, params, sessionId }));
});
const attach = async (targetId) => (await cdp("Target.attachToTarget", { targetId, flatten: true })).sessionId;
const evaluate = async (session, expression) => {
  const r = await cdp("Runtime.evaluate", { expression, awaitPromise: true, returnByValue: true, userGesture: true }, session);
  if (r.exceptionDetails) throw new Error(r.exceptionDetails.exception?.description || r.exceptionDetails.text);
  return r.result.value;
};
const click = async (session, x, y) => {
  await cdp("Input.dispatchMouseEvent", { type: "mouseMoved", x, y }, session);
  await cdp("Input.dispatchMouseEvent", { type: "mousePressed", x, y, button: "left", clickCount: 1 }, session);
  await cdp("Input.dispatchMouseEvent", { type: "mouseReleased", x, y, button: "left", clickCount: 1 }, session);
};
const openTab = async (url) => {
  const { targetId } = await cdp("Target.createTarget", { url });
  return { targetId, session: await attach(targetId) };
};

try {
  // ---- the extension is there
  const ext = await wait(async () => {
    const { targetInfos } = await cdp("Target.getTargets");
    for (const t of targetInfos.filter((x) => x.type === "service_worker" && x.url.endsWith("/background.js"))) {
      const s = await attach(t.targetId);
      if ((await evaluate(s, "chrome.runtime.getManifest().name")) === "Hearth") return { id: new URL(t.url).host, sw: s };
    }
    return null;
  }, 15000);
  check("the extension loads", ext, "no service worker named Hearth");

  // ---- linking in the settings page
  const setup = await req("/api/setup", { method: "POST", body: { name: "Admin", password: "admin-pass-1" } });
  const admin = setup.headers.get("set-cookie")?.split(";")[0];
  const opt = await openTab(`chrome-extension://${ext.id}/options.html`);
  await wait(async () => (await evaluate(opt.session, "document.readyState")) === "complete");
  await sleep(300);
  const name = await evaluate(opt.session, "document.getElementById('name').value");
  check("it names itself after browser and system", / on Linux$/.test(name), name);
  await evaluate(opt.session, `document.getElementById('server').value = ${JSON.stringify(B)}; document.getElementById('link').click(); true`);
  const code = await wait(async () => (await evaluate(opt.session, "document.getElementById('pending').hidden ? '' : document.getElementById('code').textContent")) || null);
  check("the settings page shows the code to compare", /^\d{6}$/.test(code || ""), code);
  const ask = (await req("/api/links", { cookie: admin })).body.pending.find((p) => p.code === code);
  check("Hearth shows the request as the browser", ask?.app === "Hearth for Chromium" && ask?.name === name, ask);
  await req(`/api/links/${ask.id}/approve`, { method: "POST", body: {}, cookie: admin });
  const linked = await wait(async () => (await evaluate(opt.session, "document.getElementById('linked').hidden ? '' : document.getElementById('linked-text').textContent")) || null);
  check("approved: the settings page says linked as Admin", /Linked as Admin/.test(linked || ""), linked);

  // ---- the page, its video playing
  const page = await openTab(PAGE);
  await cdp("Page.enable", {}, page.session);
  await cdp("Page.bringToFront", {}, page.session);
  const playing = await wait(async () => evaluate(page.session, "(() => { const v = document.getElementById('v'); return !v.paused && v.currentTime > 0.3; })()"));
  check("the test page plays its tone (muted browser)", playing);
  const mpd = await wait(async () => (await req("/api/outputs", { cookie: admin })).body.find((o) => o.kind === "mpd"), 15000);
  const zone = (await req("/api/zones", { cookie: admin })).body.find((z) => z.outputs.some((o) => o.id === mpd.id));

  // the chip appears on the video under the pointer
  const rect = await evaluate(page.session, "(() => { const r = document.getElementById('v').getBoundingClientRect(); return { x: r.left, y: r.top, w: r.width, h: r.height }; })()");
  await cdp("Input.dispatchMouseEvent", { type: "mouseMoved", x: rect.x + rect.w / 2, y: rect.y + rect.h / 2 }, page.session);
  const chipJs = "(() => { const c = document.querySelector('hearth-button')?.shadowRoot?.querySelector('.chip'); if (!c || c.style.display !== 'flex') return null; const r = c.getBoundingClientRect(); return { x: r.left + r.width / 2, y: r.top + r.height / 2, text: c.textContent }; })()";
  let chip = await wait(async () => evaluate(page.session, chipJs), 4000);
  check("a “Play in Hearth” chip shows on the video", chip?.text === "Play in Hearth", chip);
  await click(page.session, chip.x, chip.y);
  const itemJs = (label) => `(() => { const m = document.querySelector('hearth-button').shadowRoot.querySelector('.menu'); if (m.style.display !== 'block') return null; const b = [...m.querySelectorAll('button')].find((x) => x.textContent.includes(${JSON.stringify(label)})); if (!b) return null; const r = b.getBoundingClientRect(); return { x: r.left + r.width / 2, y: r.top + r.height / 2, text: b.textContent }; })()`;
  const item = await wait(async () => evaluate(page.session, itemJs(zone.name)), 6000);
  check("its menu lists the zones", item, await evaluate(page.session, "document.querySelector('hearth-button').shadowRoot.querySelector('.menu').textContent"));

  // a script on the page can't start it (only a person's click counts)
  await evaluate(page.session, "document.querySelector('hearth-button').shadowRoot.querySelector('.menu button:last-of-type').click(); true");
  await sleep(1500);
  check("a click by the page's own script does nothing", !(await req("/api/inputs", { cookie: admin })).body.some((i) => i.kind === "browser"));

  const n0 = fake().streams.length;
  await click(page.session, item.x, item.y);
  const input = await wait(async () => (await req("/api/inputs", { cookie: admin })).body.find((i) => i.kind === "browser"));
  check("the browser's input appears under its name", input?.name === name && input?.id.startsWith("ep:browser-"), input);
  const st = await wait(async () => { const s = fake().streams.at(-1); return fake().streams.length > n0 && s?.first_sound_s != null && s.bytes > (s.first_sound_s + 1) * 288000 + 200000 ? s : null; }, 15000);
  check("the video's sound reaches the speaker", st, fake().streams.slice(-1));
  if (st) check("…at the level the page plays it (¼ full scale)", 0.2 * FS < st.peak && st.peak < 0.28 * FS, st.peak / FS);
  const tap1 = (await evaluate(opt.session, "chrome.runtime.sendMessage({ type: 'popup-state' })"))?.session?.tap;
  check("…taken on the audio thread (a worklet), not the page's", tap1 === "worklet", tap1);
  const z = await wait(async () => { const x = (await req(`/api/zones/${zone.id}`, { cookie: admin })).body; return x.recognized?.title ? x : null; });
  check("Now Playing shows the page's title and artist", z?.recognized?.title === "Test Tone" && z?.recognized?.artist === "Hearth Tests", z?.recognized);
  check("…played by the person who linked the browser", z?.now_playing?.added_by_name === "Admin", z?.now_playing);
  const still = await evaluate(page.session, "(() => { const v = document.getElementById('v'); return !v.paused; })()");
  check("the video keeps playing in the page", still);

  // ---- Stop from the page's menu (a track waits in the queue behind the tab: it must not start)
  const alb = (await req("/api/albums", { cookie: admin })).body[0];
  await req(`/api/zones/${zone.id}/queue`, { method: "POST", body: { album_id: alb.id, mode: "append" }, cookie: admin });
  await cdp("Input.dispatchMouseEvent", { type: "mouseMoved", x: rect.x + rect.w / 2 + 5, y: rect.y + rect.h / 2 }, page.session);
  chip = await wait(async () => evaluate(page.session, chipJs), 4000);
  check("the chip says where it plays", chip?.text === `In Hearth: ${zone.name}`, chip);
  await click(page.session, chip.x, chip.y);
  const stopItem = await wait(async () => evaluate(page.session, itemJs("Stop playing in")), 6000);
  check("its menu offers Stop", stopItem);
  await click(page.session, stopItem.x, stopItem.y);
  check("Stop: the zone stops", await wait(async () => (await req(`/api/zones/${zone.id}`, { cookie: admin })).body.state === "stopped"));
  await sleep(1500);
  const afterStop = (await req(`/api/zones/${zone.id}`, { cookie: admin })).body;
  check("…and stays stopped: the queued track doesn't start", afterStop.state === "stopped" && afterStop.queue.length > 0 && !afterStop.queue.some((q) => q.source === "capture"), [afterStop.state, afterStop.queue.map((q) => q.source)]);
  await req(`/api/zones/${zone.id}/queue`, { method: "DELETE", cookie: admin });
  check("…and the browser's input goes away", await wait(async () => !(await req("/api/inputs", { cookie: admin })).body.some((i) => i.kind === "browser")));

  // ---- YouTube: the flame in the player's control bar, title and channel from the page
  const ytTab = await openTab(YT);
  await cdp("Page.bringToFront", {}, ytTab.session);
  await wait(async () => evaluate(ytTab.session, "(() => { const v = document.querySelector('video'); return !v.paused && v.currentTime > 0.3; })()"));
  const ytBtn = await wait(async () => evaluate(ytTab.session, "(() => { const b = document.querySelector('.ytp-right-controls .hearth-yt-button'); if (!b) return null; const r = b.getBoundingClientRect(); return { x: r.left + r.width / 2, y: r.top + r.height / 2, first: b === b.parentElement.firstElementChild }; })()"), 6000);
  check("YouTube: the flame sits in the player's control bar", ytBtn?.first, ytBtn);
  check("…and no chip on the video there", !(await evaluate(ytTab.session, "!!document.querySelector('hearth-button')")));
  await click(ytTab.session, ytBtn.x, ytBtn.y);
  const ytItem = await wait(async () => evaluate(ytTab.session, itemJs(zone.name)), 6000);
  check("…its menu lists the zones", ytItem);
  const n2 = fake().streams.length;
  await click(ytTab.session, ytItem.x, ytItem.y);
  const yz = await wait(async () => { const x = (await req(`/api/zones/${zone.id}`, { cookie: admin })).body; return x.recognized?.title === "Fake Video Title" ? x : null; }, 12000);
  check("…Now Playing shows the video's title and channel", yz?.recognized?.artist === "Fake Channel", yz?.recognized || (await req(`/api/zones/${zone.id}`, { cookie: admin })).body.recognized);
  const st3 = await wait(async () => { const s = fake().streams.at(-1); return fake().streams.length > n2 && s?.first_sound_s != null && s.bytes > (s.first_sound_s + 1) * 288000 + 200000 ? s : null; }, 15000);
  check("…and its sound reaches the speaker", st3 && 0.2 * FS < st3.peak && st3.peak < 0.28 * FS, st3 && st3.peak / FS);
  const tapKind = (await evaluate(opt.session, "chrome.runtime.sendMessage({ type: 'popup-state' })"))?.session?.tap;
  check("…taken on the audio thread (a worklet, despite the page's script rules)", tapKind === "worklet", tapKind);
  const marked = await evaluate(ytTab.session, "document.querySelector('.hearth-yt-button').title");
  check("…the flame says where it plays", marked === `Playing in Hearth: ${zone.name}`, marked);
  // YouTube loading the next video keeps the page's thread busy; the worklet's blocks wait
  // meanwhile and arrive all at once. The server takes the whole burst: nothing dropped, no gap to fill (which it would do seconds later, after
  // stuttering).
  const lostLines = () => (SERVER_LOG ? readFileSync(SERVER_LOG, "utf8").split("\n").filter((l) => l.includes("lost on the way") || l.includes("fell behind")).length : 0);
  const lost0 = lostLines();
  await evaluate(ytTab.session, "(() => { const t = Date.now(); while (Date.now() - t < 1500); return true; })()");
  const b0 = fake().streams.at(-1).bytes;
  await sleep(6000);
  check("…a busy page (the next video loading) loses no sound on the way", lostLines() === lost0, `${lostLines() - lost0} drop(s) or gap(s) in the server's log`);
  check("…and the sound keeps coming", fake().streams.at(-1).bytes - b0 > 4 * 288000, fake().streams.at(-1).bytes - b0);
  // ---- the playing tab: a flame for its icon; its toolbar button pauses and goes on
  const iconJs = "(() => { const l = document.querySelector('link[data-hearth-icon]'); return l ? decodeURIComponent(l.getAttribute('href')) : null; })()";
  const icon = await evaluate(ytTab.session, iconJs);
  check("…the tab's icon becomes the flame", icon?.startsWith("data:image/svg+xml") && icon.includes("#e8743b"), icon);
  const ytId = await evaluate(ext.sw, "chrome.tabs.query({ url: 'https://www.youtube.com/*' }).then((t) => t[0].id)");
  const actionOf = (tabId) => evaluate(ext.sw, `Promise.all([chrome.action.getPopup({ tabId: ${tabId} }), chrome.action.getTitle({ tabId: ${tabId} }), chrome.action.getBadgeText({ tabId: ${tabId} })]).then(([popup, title, badge]) => ({ popup, title, badge }))`);
  let act = await actionOf(ytId);
  check("…its toolbar button pauses instead of opening the popup", act.popup === "" && /Click to pause/.test(act.title), act);
  const ytTabTarget = async () => (await cdp("Target.getTargets", { filter: [{ type: "tab" }] })).targetInfos.find((t) => t.url.startsWith("https://www.youtube.com:"));
  const press = async () => { const t = await ytTabTarget(); await cdp("Extensions.triggerAction", { id: ext.id, targetId: t?.targetId || ytTab.targetId }); };
  let pressed = true;
  try { await press(); } catch (e) { pressed = false; console.log(`SKIP pressing the toolbar button: ${e.message}`); }
  if (pressed) {
    const paused = await wait(async () => evaluate(ytTab.session, "document.querySelector('video').paused"), 5000);
    check("…a click on it pauses the video", paused);
    act = await wait(async () => { const a = await actionOf(ytId); return a.badge === "II" ? a : null; }, 5000) || (await actionOf(ytId));
    check("…it says paused, and the flame goes grey", act.badge === "II" && /Click to go on/.test(act.title) && (await wait(async () => (await evaluate(ytTab.session, iconJs))?.includes("#8a7a6c"), 4000)), act);
    await press();
    check("…another click: it goes on", await wait(async () => evaluate(ytTab.session, "!document.querySelector('video').paused"), 5000));
    check("…and the flame is lit again", await wait(async () => (await evaluate(ytTab.session, iconJs))?.includes("#e8743b"), 4000));
  }
  // ---- the right-click menu moves the tab to another zone, without starting over
  const other = (await req("/api/zones", { cookie: admin })).body.find((x) => x.id !== zone.id && x.outputs.length);
  if (other) {
    const inputsBefore = (await req("/api/inputs", { cookie: admin })).body.filter((i) => i.kind === "browser").map((i) => i.id);
    const mv = await evaluate(opt.session, `chrome.runtime.sendMessage({ type: "move", zone: ${JSON.stringify(other.id)} })`);
    const moved = await wait(async () => { const a = (await req(`/api/zones/${other.id}`, { cookie: admin })).body; const b = (await req(`/api/zones/${zone.id}`, { cookie: admin })).body; return a.input?.startsWith("ep:browser-") && b.input !== a.input ? { a: a.input, b: b.input } : null; }, 8000);
    check("Move: the tab plays in the other zone, and leaves the first", mv?.ok && moved, { mv, moved });
    const inputsAfter = (await req("/api/inputs", { cookie: admin })).body.filter((i) => i.kind === "browser").map((i) => i.id);
    check("…on the same connection (not started over)", JSON.stringify(inputsBefore) === JSON.stringify(inputsAfter), { inputsBefore, inputsAfter });
    act = await actionOf(ytId);
    check("…the toolbar button names the new zone", act.title.includes(other.name), act);
    const ps = await evaluate(opt.session, "chrome.runtime.sendMessage({ type: 'popup-state' })");
    check("…the right-click menu (with the toolbar button's own) is built", ps && ps.menuError === null, ps?.menuError);
  } else console.log("SKIP move: no second zone");
  await evaluate(opt.session, "chrome.runtime.sendMessage({ type: 'stop' })");
  check("…Stop ends it", await wait(async () => !(await req("/api/inputs", { cookie: admin })).body.some((i) => i.kind === "browser")));
  check("…the tab's own icon comes back", await wait(async () => (await evaluate(ytTab.session, iconJs)) === null, 4000));
  act = await actionOf(ytId);
  check("…and its toolbar button opens the popup again", act.popup.endsWith("popup.html") && act.title === "Play in Hearth", act);
  await cdp("Target.closeTarget", { targetId: ytTab.targetId });

  // ---- the toolbar popup: whole-tab capture (needs Extensions.triggerAction to press the button)
  let popup = null;
  try {
    // a fresh tab (the first one's video still runs through the page button's audio graph)
    await cdp("Target.closeTarget", { targetId: page.targetId });
    const fresh = await openTab(`${PAGE}?fresh`);
    await cdp("Page.bringToFront", {}, fresh.session);
    await wait(async () => evaluate(fresh.session, "(() => { const v = document.getElementById('v'); return !v.paused && v.currentTime > 0.3; })()"));
    // the action wants the tab, not the page inside it
    const { targetInfos: tabs } = await cdp("Target.getTargets", { filter: [{ type: "tab" }] });
    const tabTarget = tabs.find((t) => t.url === `${PAGE}?fresh`);
    await cdp("Extensions.triggerAction", { id: ext.id, targetId: tabTarget?.targetId || fresh.targetId });
    popup = await wait(async () => (await cdp("Target.getTargets")).targetInfos.find((t) => t.url.startsWith(`chrome-extension://${ext.id}/popup.html`)), 5000);
  } catch (e) {
    console.log(`SKIP toolbar popup: ${e.message}`);
  }
  if (popup) {
    const ps = await attach(popup.targetId);
    const btn = await wait(async () => evaluate(ps, "(() => { const b = document.querySelector('#go-row .btn.primary'); return b && !b.disabled ? b.textContent : null; })()"), 8000);
    check("the popup offers to play the tab", /^Play in /.test(btn || ""), btn);
    await evaluate(ps, `(() => { const r = [...document.querySelectorAll('input[name=zone]')].find((x) => x.value === ${JSON.stringify(zone.id)}); r.click(); document.querySelector('#go-row .btn.primary').click(); return true; })()`);
    const n1 = fake().streams.length;
    const st2 = await wait(async () => { const s = fake().streams.at(-1); return fake().streams.length > n1 && s?.first_sound_s != null && s.bytes > (s.first_sound_s + 1) * 288000 + 200000 ? s : null; }, 15000);
    check("whole tab: its sound reaches the speaker", st2, fake().streams.slice(-1));
    let diag = null;
    if (!(st2 && 0.2 * FS < st2.peak && st2.peak < 0.28 * FS)) {
      const off = (await cdp("Target.getTargets")).targetInfos.find((t) => t.url.endsWith("/offscreen.html"));
      if (off) diag = await evaluate(await attach(off.targetId), "JSON.stringify({ ctx: tab?.ctx.state, rate: tab?.ctx.sampleRate, tap: !!tab?.tap, sent: hub.sent, want: hub.want, track: tab?.stream.getAudioTracks()[0]?.readyState, muted: tab?.stream.getAudioTracks()[0]?.muted })").catch((e) => String(e));
    }
    if (st2) check("…at the page's level", 0.2 * FS < st2.peak && st2.peak < 0.28 * FS, { peak: st2.peak / FS, offscreen: diag });
    const state = await evaluate(opt.session, "chrome.runtime.sendMessage({ type: 'popup-state' })");
    check("the extension reports it live, by tab capture", state?.session?.method === "tab" && state?.session?.state === "live", state?.session);
    await evaluate(opt.session, "chrome.runtime.sendMessage({ type: 'stop' })");
    check("Stop ends it", await wait(async () => !(await req("/api/inputs", { cookie: admin })).body.some((i) => i.kind === "browser")));
  }
} catch (e) {
  check("no errors", false, e.stack || String(e));
} finally {
  try { ws.close(); } catch { /* gone */ }
  chrome.kill("SIGKILL");
  site.close();
  yt.close();
  rmSync(work, { recursive: true, force: true });
}
console.log(failures ? `${failures} FAILED` : "ALL PASSED");
process.exit(failures ? 1 : 0);
