// Suite "browserext": the browser extension's side of Hearth, driven by the extension's own code
// (browser/src: protocol, resampler, hub) in Node instead of a browser. It links like the
// extension (an admin approves it), connects as a capture-only endpoint of kind "browser-tab",
// plays its input in a zone of a fake MPD speaker (silent) and sends a 44.1 kHz tone that the
// extension resamples to 48 kHz. Checks: the input (name, kind), the tone's level at the speaker,
// what plays (InputMeta) in the zone, who it's attributed to, CaptureStop, and the input going
// away with the connection.
import { createRequire } from "node:module";
import { readFileSync } from "node:fs";
const require = createRequire(import.meta.url);
globalThis.HearthHep = require("../../browser/src/hep.js");
globalThis.HearthFramer = require("../../browser/src/framer.js").Framer;
require("../../browser/src/hub.js");
const Hub = globalThis.HearthHub;

const B = process.env.HEARTH_URL || "http://127.0.0.1:9350";
const FAKE = process.argv[2];
let failures = 0;
const check = (name, cond, info = "") => { if (!cond) failures++; console.log(cond ? "PASS" : "FAIL", name, cond ? "" : typeof info === "string" ? info : JSON.stringify(info)); };
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
async function req(path, { method = "GET", body, token, cookie } = {}) {
  const headers = { "content-type": "application/json" };
  if (token) headers.authorization = `Bearer ${token}`;
  if (cookie) headers.cookie = cookie;
  const r = await fetch(B + path, { method, headers, body: body === undefined ? undefined : JSON.stringify(body) });
  const t = await r.text();
  let j = null;
  try { j = t ? JSON.parse(t) : null; } catch { j = t; }
  return { status: r.status, body: j, headers: r.headers };
}
async function wait(fn, ms = 8000) {
  for (let t = 0; t < ms; t += 150) {
    const v = await fn().catch(() => null);
    if (v) return v;
    await sleep(150);
  }
  return fn().catch(() => null);
}
const fake = () => JSON.parse(readFileSync(FAKE, "utf8"));
const FS = 2 ** 23;

// ---- a person, and the extension linked as them
const setup = await req("/api/setup", { method: "POST", body: { name: "Admin", password: "admin-pass-1" } });
const admin = setup.headers.get("set-cookie")?.split(";")[0];
check("first person set up", setup.status < 300 && admin, setup);
const ask = await req("/api/links", { method: "POST", body: { app: "Hearth for Firefox", name: "Firefox on Linux" } });
check("the extension asks to be linked", ask.status === 200 && /^\d{6}$/.test(ask.body.code), ask);
const pending = (await req("/api/links", { cookie: admin })).body.pending;
check("the admin sees it with the app's name and code", pending.some((p) => p.app === "Hearth for Firefox" && p.name === "Firefox on Linux" && p.code === ask.body.code), pending);
check("approved", (await req(`/api/links/${ask.body.id}/approve`, { method: "POST", body: {}, cookie: admin })).status === 200);
const poll = await req(`/api/links/${ask.body.id}?poll=${ask.body.poll}`);
const token = poll.body.token;
check("the extension gets its token", poll.body.state === "approved" && token, poll);

// ---- the connection (a guest on the home network may connect too, as with the web app's speaker)
const events = [];
const hub = new Hub((e) => events.push(e));
const conn = { server: B, token, id: "browser-test1", name: "Firefox on Linux", version: "test" };
const name = await hub.connect(conn).catch((e) => `ERR ${e.message}`);
check("with the token it connects (Welcome)", name && !String(name).startsWith("ERR"), name);
const input = await wait(async () => (await req("/api/inputs", { token })).body.find((i) => i.id === "ep:browser-test1"));
check("its input is listed as the browser", input?.name === "Firefox on Linux" && input?.kind === "browser", input);

// ---- play it in the MPD zone
const mpd = await wait(async () => (await req("/api/outputs", { token })).body.find((o) => o.kind === "mpd"), 15000);
const zid = (await req("/api/zones", { token })).body.find((z) => z.outputs.some((o) => o.id === mpd.id)).id;
const play = await req(`/api/zones/${zid}/input`, { method: "POST", body: { id: "ep:browser-test1" }, token });
check("the zone plays the input", play.status === 202, play);
const start = await wait(async () => events.find((e) => e.event === "capture-start"));
check("Hearth asks for 48 kHz stereo", start?.rate === 48000 && start?.channels === 2, events);

// a tone at a quarter of full scale, at the browser's 44.1 kHz, through the extension's resampler
const framer = new HearthFramer(44100, start.rate, start.channels, (f) => hub.frame(f));
let t = 0;
const feeder = setInterval(() => {
  const n = 882; // 20 ms at 44.1 kHz
  const x = Float32Array.from({ length: n }, (_, i) => 0.25 * Math.sin((2 * Math.PI * 1000 * (t + i)) / 44100));
  t += n;
  framer.push([x, x]);
}, 20);
hub.meta({ title: "A Talk About Rivers", artist: "Some Channel", player: "youtube.com", playing: true, art_url: "http://127.0.0.1:1/none.jpg" });

const n0 = fake().streams.length;
const st = await wait(async () => { const s = fake().streams.at(-1); return fake().streams.length >= n0 && s?.first_sound_s != null && s.bytes > (s.first_sound_s + 1) * 288000 + 200000 ? s : null; }, 12000);
check("the tab's sound reaches the speaker", st, fake().streams.slice(-1));
if (st) check("…at the level it was sent (¼ full scale)", 0.22 * FS < st.peak && st.peak < 0.27 * FS, st.peak / FS);
if (st) {
  const b1 = fake().streams.at(-1).bytes;
  await sleep(3000);
  const b2 = fake().streams.at(-1).bytes;
  check("…in real time", Math.abs((b2 - b1) / 3 / (48000 * 6) - 1) < 0.15, (b2 - b1) / 3 / (48000 * 6));
}
const z = (await req(`/api/zones/${zid}`, { token })).body;
check("Now Playing shows the video", z.recognized?.title === "A Talk About Rivers" && z.recognized?.artist === "Some Channel", z.recognized);
check("…and that the person who linked it plays it", z.now_playing?.added_by_name === "Admin" || z.queue?.[0]?.added_by_name === "Admin", z.now_playing);
check("level and counters reach the extension", await wait(async () => events.some((e) => e.event === "level" && e.sent > 50 && e.peak > 0.2), 7000), events.filter((e) => e.event === "level").slice(-1));

// ---- stopping in Hearth tells the extension
await req(`/api/zones/${zid}/control`, { method: "POST", body: { action: "stop" }, token });
check("stop in Hearth: CaptureStop", await wait(async () => events.find((e) => e.event === "capture-stop")), events);
const sentAt = hub.sent;
await sleep(500);
check("…and nothing is sent after it", hub.sent === sentAt, [sentAt, hub.sent]);

// ---- the connection ends: the input goes
clearInterval(feeder);
hub.close();
check("closing removes the input", await wait(async () => !(await req("/api/inputs", { token })).body.some((i) => i.id === "ep:browser-test1")));

// ---- the queue stays: an input plays now, then what it interrupted carries on where it was
// (like the extension, it sends all the time, silence included: a live input that goes quiet
// holds up its zone until it times out)
const hub2 = new Hub(() => {});
await hub2.connect(conn);
const silence = new Int16Array(960 * 2);
const feeder2 = setInterval(() => hub2.frame(silence), 20);
await wait(async () => (await req("/api/inputs", { token })).body.some((i) => i.id === "ep:browser-test1"));
const nullZone = (await req("/api/zones", { token })).body.find((z) => z.outputs.some((o) => o.kind === "null")).id;
const album = (await req("/api/albums", { token })).body[0];
await req(`/api/zones/${nullZone}/queue`, { method: "POST", body: { album_id: album.id, mode: "replace" }, token });
const snap = async () => (await req(`/api/zones/${nullZone}`, { token })).body;
await wait(async () => (await snap()).state === "playing");
await req(`/api/zones/${nullZone}/control`, { method: "POST", body: { action: "seek", position_ms: 20000 }, token });
await sleep(1500);
const before = await snap();
const was = before.queue[before.index];
check("a track plays, 20 s in", before.state === "playing" && before.position_ms >= 20000, [before.state, before.position_ms]);
await req(`/api/zones/${nullZone}/input`, { method: "POST", body: { id: "ep:browser-test1" }, token });
const during = await wait(async () => { const z = await snap(); return z.input === "ep:browser-test1" ? z : null; });
check("the input plays now", during?.state === "playing", during?.state);
check("…the queue is kept, the input goes in before the interrupted track", during && during.queue.length === before.queue.length + 1 && during.queue[during.index + 1]?.uid === was.uid && during.queue[during.index].source === "capture", during && during.queue.map((q) => q.title));
await req(`/api/zones/${nullZone}/input`, { method: "POST", body: { id: "ep:browser-test1" }, token });
await sleep(500);
check("playing an input again replaces the one being heard (no pile-up)", (await snap()).queue.length === before.queue.length + 1);
const cur = (await snap()).queue[during.index];
const del = await req(`/api/zones/${nullZone}/queue/item/${cur.uid}`, { method: "DELETE", token });
check("…the input can be taken out of the queue", del.status === 204, del);
const after = await wait(async () => { const z = await snap(); return z.queue[z.index]?.uid === was.uid && z.state === "playing" ? z : null; });
check("taken out (the extension's Stop): the interrupted track carries on where it was", after && after.position_ms >= 20000 && after.position_ms < 40000, after && [after.position_ms, after.queue.length]);
// and with Next instead of taking it out
await req(`/api/zones/${nullZone}/input`, { method: "POST", body: { id: "ep:browser-test1" }, token });
await wait(async () => (await snap()).input === "ep:browser-test1");
await req(`/api/zones/${nullZone}/control`, { method: "POST", body: { action: "next" }, token });
const next = await wait(async () => { const z = await snap(); return z.queue[z.index]?.uid === was.uid ? z : null; });
check("…and after Next too", next && next.position_ms >= 20000, next && next.position_ms);
await req(`/api/zones/${nullZone}/queue`, { method: "DELETE", token });
clearInterval(feeder2);
hub2.close();

console.log(failures ? `${failures} FAILED` : "ALL PASSED");
process.exit(failures ? 1 : 0);
