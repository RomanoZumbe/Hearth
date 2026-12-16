// Suite "extensionfirefoxgui": the browser extension's Firefox build in a real Firefox (headless,
// its audio on Firefox's mock backend (no device is opened), no sound server reachable). It installs
// the add-on temporarily, links it in the settings page (an admin approves over the API), plays
// a test page's tone into a fake MPD speaker from the button on the video (trusted clicks), and
// checks the level, Now Playing, Stop; then the popup's way (the page's player) by message.
// Driven over Marionette (Firefox's own WebDriver protocol), which may open extension pages.
// Skipped (passing) without HEARTH_FIREFOX (the firefox binary).
import { spawn, execFileSync } from "node:child_process";
import { existsSync, mkdtempSync, readFileSync, writeFileSync, rmSync, mkdirSync } from "node:fs";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { join, dirname } from "node:path";
import { fileURLToPath } from "node:url";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "../..");
const B = process.env.HEARTH_URL || "http://127.0.0.1:9350";
const FAKE = process.argv[2];
const FIREFOX = process.env.HEARTH_FIREFOX;
let failures = 0;
const check = (name, cond, info = "") => { if (!cond) failures++; console.log(cond ? "PASS" : "FAIL", name, cond ? "" : typeof info === "string" ? info : JSON.stringify(info)); };
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const FS = 2 ** 23;
if (!FIREFOX || !existsSync(FIREFOX)) {
  console.log("SKIP no Firefox (set HEARTH_FIREFOX)");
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

// ---- the add-on, a page with a tone, a profile
const work = mkdtempSync(join(tmpdir(), "hearth-ff-"));
execFileSync("python3", [join(ROOT, "browser/build.py"), join(work, "ext")], { stdio: "ignore" });
execFileSync("ffmpeg", ["-loglevel", "quiet", "-f", "lavfi", "-i", "aevalsrc=0.25*sin(2*PI*1000*t)|0.25*sin(2*PI*1000*t):s=44100", "-t", "60", "-c:a", "pcm_s16le", join(work, "tone.wav")]);
writeFileSync(join(work, "page.html"), `<!doctype html><meta charset="utf-8"><title>Tone page</title>
<body style="margin:0;background:#222"><video id="v" src="tone.wav" loop autoplay style="display:block;margin:40px;width:640px;height:360px;background:#000"></video>
<script>navigator.mediaSession.metadata = new MediaMetadata({ title: "Test Tone", artist: "Hearth Tests" });</script>`);
const site = createServer((rq, rs) => {
  const f = join(work, rq.url.split("?")[0].replace(/^\/+/, "") || "page.html");
  if (!existsSync(f) || !f.startsWith(work)) { rs.writeHead(404); rs.end(); return; }
  rs.writeHead(200, { "content-type": f.endsWith(".wav") ? "audio/wav" : "text/html" });
  rs.end(readFileSync(f));
});
await new Promise((r) => site.listen(0, "127.0.0.1", r));
const PAGE = `http://127.0.0.1:${site.address().port}/page.html`;
const UUID = "4f1c2d3e-5a6b-4c7d-8e9f-0a1b2c3d4e5f";
const GECKO = JSON.parse(readFileSync(join(work, "ext/firefox/manifest.json"), "utf8")).browser_specific_settings.gecko.id;
const profile = join(work, "profile");
mkdirSync(profile);
const prefs = {
  "extensions.webextensions.uuids": JSON.stringify({ [GECKO]: UUID }),
  "media.autoplay.default": 0,
  "media.autoplay.blocking_policy": 0,
  "media.volume_scale": "0.0", // nothing reaches a speaker even if a sound server were found
  "browser.shell.checkDefaultBrowser": false,
  "datareporting.policy.dataSubmissionEnabled": false,
  "toolkit.telemetry.reportingpolicy.firstRun": false,
  "browser.startup.homepage_override.mstone": "ignore",
  "app.update.disabledForTesting": true,
  "browser.aboutwelcome.enabled": false,
  "remote.prefs.recommended": true,
  "devtools.console.stdout.content": true,
  "media.cubeb.force_mock_context": true, // a fake audio device: playback and Web Audio run, nothing is output
};
writeFileSync(join(profile, "user.js"), Object.entries(prefs).map(([k, v]) => `user_pref(${JSON.stringify(k)}, ${JSON.stringify(v)});`).join("\n") + "\n");
const port = 2900 + Math.floor(Math.random() * 300);
prefs["marionette.port"] = port;
writeFileSync(join(profile, "user.js"), Object.entries(prefs).map(([k, v]) => `user_pref(${JSON.stringify(k)}, ${JSON.stringify(v)});`).join("\n") + "\n");
const ff = spawn(FIREFOX, ["--headless", "--no-remote", "--marionette", "--profile", profile, "--width=1100", "--height=800", "about:blank"], {
  env: { ...process.env, PULSE_SERVER: "unix:/nonexistent", PIPEWIRE_REMOTE: "/nonexistent", ALSA_CONFIG_PATH: "/nonexistent", MOZ_HEADLESS: "1", MOZ_REMOTE_ALLOW_SYSTEM_ACCESS: "1" },
  stdio: ["ignore", "pipe", "pipe"],
});
let ffOut = "";
ff.stdout.on("data", (d) => { ffOut += d; });
ff.stderr.on("data", (d) => { ffOut += d; });

// ---- a small Marionette client: messages are "<length>:<json>", commands [0, id, name, params]
const { connect } = await import("node:net");
const sock = await wait(() => new Promise((res) => {
  const c = connect(port, "127.0.0.1", () => res(c));
  c.on("error", () => res(null));
}), 30000);
let buf = "";
let nextId = 1;
const pending = new Map();
let greeted = null;
const greeting = new Promise((r) => { greeted = r; });
sock.setEncoding("utf8");
sock.on("data", (d) => {
  buf += d;
  for (;;) {
    const colon = buf.indexOf(":");
    if (colon < 0) return;
    const len = +buf.slice(0, colon);
    if (Buffer.byteLength(buf.slice(colon + 1)) < len) return;
    // lengths are in bytes: cut by bytes
    const rest = Buffer.from(buf.slice(colon + 1));
    const msg = JSON.parse(rest.subarray(0, len).toString());
    buf = rest.subarray(len).toString();
    if (!Array.isArray(msg)) { greeted(msg); continue; }
    const [, id, err, result] = msg;
    pending.get(id)?.(err, result);
    pending.delete(id);
  }
});
await greeting;
const mn = (name, params = {}) => new Promise((res, rej) => {
  const id = nextId++;
  pending.set(id, (err, result) => (err ? rej(new Error(`${name}: ${err.error} ${err.message}`)) : res(result)));
  const body = JSON.stringify([0, id, name, params]);
  sock.write(`${Buffer.byteLength(body)}:${body}`);
});
let current = null;
const use = async (handle) => { if (handle !== current) { await mn("WebDriver:SwitchToWindow", { handle, focus: true }); current = handle; } };
const evaluate = async (handle, expression) => {
  await use(handle);
  const r = await mn("WebDriver:ExecuteAsyncScript", { script: `const done = arguments[arguments.length - 1]; (async () => (${expression}))().then((v) => done(JSON.stringify(v === undefined ? null : v)), (e) => done("__ERR__" + e));`, args: [], scriptTimeout: 15000 });
  const v = r.value;
  if (typeof v === "string" && v.startsWith("__ERR__")) throw new Error(v.slice(7));
  return v === null || v === undefined ? null : JSON.parse(v);
};
const pointer = async (handle, steps) => {
  await use(handle);
  await mn("WebDriver:PerformActions", { actions: [{ type: "pointer", id: "mouse", parameters: { pointerType: "mouse" }, actions: steps }] });
  await mn("WebDriver:ReleaseActions");
};
const click = (h, x, y) => pointer(h, [{ type: "pointerMove", x: Math.round(x), y: Math.round(y) }, { type: "pointerDown", button: 0 }, { type: "pointerUp", button: 0 }]);
const hover = (h, x, y) => pointer(h, [{ type: "pointerMove", x: Math.round(x), y: Math.round(y) }, { type: "pointerMove", x: Math.round(x) + 3, y: Math.round(y) + 2, duration: 200 }]);
// WebDriver won't navigate to extension pages: open them from the browser's own window (chrome
// context) instead, then drive them like any tab
const openExtTab = async (url) => {
  const before = await mn("WebDriver:GetWindowHandles");
  await mn("Marionette:SetContext", { value: "chrome" });
  await mn("WebDriver:ExecuteScript", { script: "const t = gBrowser.addTab(arguments[0], { triggeringPrincipal: Services.scriptSecurityManager.getSystemPrincipal() }); gBrowser.selectedTab = t; return true;", args: [url] });
  await mn("Marionette:SetContext", { value: "content" });
  const handle = await wait(async () => (await mn("WebDriver:GetWindowHandles")).find((h) => !before.includes(h)));
  current = null;
  await use(handle);
  await wait(async () => (await evaluate(handle, "document.readyState")) === "complete");
  return handle;
};
const openTab = async (url) => {
  const { handle } = await mn("WebDriver:NewWindow", { type: "tab", focus: true });
  await use(handle);
  await mn("WebDriver:Navigate", { url });
  return handle;
};
try {
  await mn("WebDriver:NewSession", { capabilities: { alwaysMatch: { acceptInsecureCerts: true } } });
  const inst = await mn("Addon:Install", { path: join(work, "ext/firefox"), temporary: true });
  check("the add-on installs (temporarily)", inst?.value === GECKO, inst);
  await sleep(1000);

  // ---- linking in the settings page
  const setup = await req("/api/setup", { method: "POST", body: { name: "Admin", password: "admin-pass-1" } });
  const admin = setup.headers.get("set-cookie")?.split(";")[0];
  const opt = await openExtTab(`moz-extension://${UUID}/options.html`);
  await sleep(500);
  const name = await evaluate(opt, "document.getElementById('name').value");
  check("it names itself after browser and system", name === "Firefox on Linux", name);
  await evaluate(opt, `(document.getElementById('server').value = ${JSON.stringify(B)}, document.getElementById('link').click(), true)`);
  const code = await wait(async () => (await evaluate(opt, "document.getElementById('pending').hidden ? '' : document.getElementById('code').textContent")) || null);
  check("the settings page shows the code to compare", /^\d{6}$/.test(code || ""), code);
  const ask = (await req("/api/links", { cookie: admin })).body.pending.find((p) => p.code === code);
  check("Hearth shows the request as Firefox", ask?.app === "Hearth for Firefox" && ask?.name === name, ask);
  await req(`/api/links/${ask.id}/approve`, { method: "POST", body: {}, cookie: admin });
  const linked = await wait(async () => (await evaluate(opt, "document.getElementById('linked').hidden ? '' : document.getElementById('linked-text').textContent")) || null);
  check("approved: linked as Admin", /Linked as Admin/.test(linked || ""), linked);

  // ---- the page
  const page = await openTab(PAGE);
  const playing = await wait(async () => evaluate(page, "(() => { const v = document.getElementById('v'); return !v.paused && v.currentTime > 0.3; })()"), 15000);
  check("the test page plays its tone (volume 0)", playing, await evaluate(page, "(() => { const v = document.getElementById('v'); return { paused: v.paused, t: v.currentTime, err: v.error && v.error.message }; })()").catch(String));
  const mpd = await wait(async () => (await req("/api/outputs", { cookie: admin })).body.find((o) => o.kind === "mpd"), 15000);
  const zone = (await req("/api/zones", { cookie: admin })).body.find((z) => z.outputs.some((o) => o.id === mpd.id));

  const rect = await evaluate(page, "(() => { const r = document.getElementById('v').getBoundingClientRect(); return { x: r.left, y: r.top, w: r.width, h: r.height }; })()");
  const chipJs = "(() => { const c = document.querySelector('hearth-button')?.shadowRoot?.querySelector('.chip'); if (!c || c.style.display !== 'flex') return null; const r = c.getBoundingClientRect(); return { x: r.left + r.width / 2, y: r.top + r.height / 2, text: c.textContent }; })()";
  await hover(page, rect.x + rect.w / 2, rect.y + rect.h / 2);
  let chip = await wait(async () => evaluate(page, chipJs), 4000);
  check("a “Play in Hearth” chip shows on the video", chip?.text === "Play in Hearth", chip);
  await click(page, chip.x, chip.y);
  const itemJs = (label) => `(() => { const m = document.querySelector('hearth-button').shadowRoot.querySelector('.menu'); if (m.style.display !== 'block') return null; const b = [...m.querySelectorAll('button')].find((x) => x.textContent.includes(${JSON.stringify(label)})); if (!b) return null; const r = b.getBoundingClientRect(); return { x: r.left + r.width / 2, y: r.top + r.height / 2 }; })()`;
  const item = await wait(async () => evaluate(page, itemJs(zone.name)), 6000);
  check("its menu lists the zones", item);
  const n0 = fake().streams.length;
  await click(page, item.x, item.y);
  const input = await wait(async () => (await req("/api/inputs", { cookie: admin })).body.find((i) => i.kind === "browser"));
  check("the browser's input appears under its name", input?.name === name, input);
  const st = await wait(async () => { const s = fake().streams.at(-1); return fake().streams.length > n0 && s?.first_sound_s != null && s.bytes > (s.first_sound_s + 1) * 288000 + 200000 ? s : null; }, 15000);
  let diag = null;
  if (!st) { await sleep(5500); diag = await evaluate(opt, "browser.runtime.sendMessage({ type: 'popup-state' }).then((s) => ({ session: s.session, error: s.error }))").catch(String); }
  check("the video's sound reaches the speaker", st, { streams: fake().streams.slice(-1), diag, out: ffOut.split("\n").filter((l) => /HEARTH|rror/.test(l)).slice(-25) });
  if (st) check("…at the level the page plays it (¼ full scale)", 0.2 * FS < st.peak && st.peak < 0.28 * FS, st.peak / FS);
  const z = await wait(async () => { const x = (await req(`/api/zones/${zone.id}`, { cookie: admin })).body; return x.recognized?.title ? x : null; });
  check("Now Playing shows the page's title and artist", z?.recognized?.title === "Test Tone" && z?.recognized?.artist === "Hearth Tests", z?.recognized);

  await hover(page, rect.x + rect.w / 2 + 20, rect.y + rect.h / 2);
  chip = await wait(async () => evaluate(page, chipJs), 4000);
  check("the chip says where it plays", chip?.text === `In Hearth: ${zone.name}`, chip);
  await click(page, chip.x, chip.y);
  const stopItem = await wait(async () => evaluate(page, itemJs("Stop playing in")), 6000);
  await click(page, stopItem.x, stopItem.y);
  check("Stop: the zone stops and the input goes", await wait(async () => (await req(`/api/zones/${zone.id}`, { cookie: admin })).body.state === "stopped" && !(await req("/api/inputs", { cookie: admin })).body.some((i) => i.kind === "browser")));
  check("…and the video plays on in the page", await evaluate(page, "!document.getElementById('v').paused"));

  // ---- the popup's way (Firefox: the page's player), as the popup asks for it
  const tabId = await evaluate(opt, "browser.tabs.query({ url: '*://127.0.0.1/*' }).then((t) => t[0].id)");
  const r = await evaluate(opt, `browser.runtime.sendMessage({ type: "start", zone: ${JSON.stringify(zone.id)}, tabId: ${tabId} })`);
  check("the popup's Play starts it", r?.ok, r);
  const n1 = fake().streams.length;
  const st2 = await wait(async () => { const s = fake().streams.at(-1); return fake().streams.length > n1 && s?.first_sound_s != null && s.bytes > (s.first_sound_s + 1) * 288000 + 200000 ? s : null; }, 15000);
  check("…and the sound arrives again", st2 && 0.2 * FS < st2.peak && st2.peak < 0.28 * FS, st2 && st2.peak / FS);
  const tapKind = (await evaluate(opt, "browser.runtime.sendMessage({ type: 'popup-state' })"))?.session?.tap;
  check("…taken on the audio thread (a worklet)", tapKind === "worklet", tapKind);
  // the playing tab: a flame for its icon; pause and go on (its toolbar button, the tab's menu)
  const iconJs = "(() => { const l = document.querySelector('link[data-hearth-icon]'); return l ? decodeURIComponent(l.getAttribute('href')) : null; })()";
  check("…the tab's icon becomes the flame", (await wait(async () => evaluate(page, iconJs), 4000))?.includes("#e8743b"));
  const act = await evaluate(opt, `Promise.all([browser.browserAction.getPopup({ tabId: ${tabId} }), browser.browserAction.getTitle({ tabId: ${tabId} })])`);
  check("…its toolbar button pauses instead of opening the popup", act?.[0] === "" && /Click to pause/.test(act?.[1]), act);
  const p1 = await evaluate(opt, "browser.runtime.sendMessage({ type: 'pause' })");
  check("Pause: the video pauses", p1?.paused === true && (await evaluate(page, "document.getElementById('v').paused")), p1);
  check("…and the flame goes grey", await wait(async () => (await evaluate(page, iconJs))?.includes("#8a7a6c"), 4000));
  const p2 = await evaluate(opt, "browser.runtime.sendMessage({ type: 'pause' })");
  check("…again: it goes on", p2?.paused === false && (await wait(async () => evaluate(page, "!document.getElementById('v').paused"), 4000)), p2);
  const ps = await evaluate(opt, "browser.runtime.sendMessage({ type: 'popup-state' })");
  check("the right-click menu (with the tab's own) is built", ps && ps.menuError === null, ps?.menuError);
  await evaluate(opt, "browser.runtime.sendMessage({ type: 'stop' })");
  check("Stop ends it", await wait(async () => !(await req("/api/inputs", { cookie: admin })).body.some((i) => i.kind === "browser")));
  check("…and the tab's own icon comes back", await wait(async () => (await evaluate(page, iconJs)) === null, 4000));
} catch (e) {
  check("no errors", false, e.stack || String(e));
} finally {
  try { await mn("WebDriver:DeleteSession").catch(() => {}); sock.destroy(); } catch { /* gone */ }
  ff.kill("SIGKILL");
  site.close();
  rmSync(work, { recursive: true, force: true });
}
console.log(failures ? `${failures} FAILED` : "ALL PASSED");
process.exit(failures ? 1 : 0);
