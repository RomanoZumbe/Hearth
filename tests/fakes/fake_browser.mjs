// Fake browser for the Spotify device tests, started by Hearth instead of Chromium with the
// player page's address. It does what the page with the real SDK would: connects to the
// device's socket, takes the init and asks for a token, reports the device ready under a fake
// Spotify id, and plays a quiet 440 Hz tone into its sink (a file the fake capture follows).
// Env: PULSE_SINK (set by Hearth), HEARTH_FAKE_SINKS (folder of sink files),
// HEARTH_FAKE_BROWSER_LOG (JSON lines of what happened). A file "crash" in the sinks folder
// makes it exit at once (a browser that keeps failing).
//
// Playback (phase 4) like the SDK: three tracks, paused at first. Hearth's commands
// ({type:"cmd"}) are logged and applied, and every change is reported as {type:"state"}; the
// volume as {type:"volume"}. What the Spotify app would do comes from a control file
// "<sinks>/app-<device>.jsonl" (JSON lines the test appends): {"do": "play" | "pause" | "next" |
// "volume", value}. The tone is scaled by the volume and silent while paused, like the SDK.
// {action:"reconnect"} registers the device with the fake Web API again and reports it ready.
import { appendFileSync, existsSync, readFileSync } from "node:fs";

const url = new URL(process.argv[2]);
const sink = process.env.PULSE_SINK || "none";
const dir = process.env.HEARTH_FAKE_SINKS;
const log = (o) => appendFileSync(process.env.HEARTH_FAKE_BROWSER_LOG, JSON.stringify({ ...o, pid: process.pid, t: Date.now() }) + "\n");

if (existsSync(`${dir}/crash`)) { log({ event: "crash" }); process.exit(3); }
log({ event: "start", url: url.href, sink });

const device = url.searchParams.get("device");
const ws = new WebSocket(`ws://${url.host}/api/spotify/devices/${device}/socket?key=${url.searchParams.get("key")}`);
ws.onmessage = (m) => {
  const msg = JSON.parse(m.data);
  if (msg.type === "init") {
    log({ event: "init", name: msg.name, sdk: msg.sdk, token: msg.token });
    ws.send(JSON.stringify({ type: "token" }));
  } else if (msg.type === "token") {
    log({ event: "token", token: msg.token });
    if (!readied) { readied = true; ws.send(JSON.stringify({ type: "ready", device_id: `fake-${device}` })); sendVolume(); }
  } else if (msg.type === "cmd" && msg.action === "reconnect") {
    // like the SDK's disconnect + connect: Spotify lists the device again, then "ready"
    log({ event: "cmd", action: "reconnect", value: null });
    ws.send(JSON.stringify({ type: "not_ready", device_id: `fake-${device}` }));
    fetch(CONTROL.replace(/\/player$/, ""), { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ register: `fake-${device}` }) })
      .finally(() => setTimeout(() => ws.send(JSON.stringify({ type: "ready", device_id: `fake-${device}` })), 300));
  } else if (msg.type === "cmd") {
    log({ event: "cmd", action: msg.action, value: msg.value ?? null });
    apply(msg.action, msg.value);
  }
};
let readied = false;

// ---- playback, like the SDK
const TRACKS = [
  { uri: "spotify:track:t1", name: "New Born", artists: "Muse", album: "Origin of Symmetry", image: "https://i.example/oos-640", duration_ms: 363000 },
  { uri: "spotify:track:t2", name: "Bliss", artists: "Muse", album: "Origin of Symmetry", image: "https://i.example/oos-640", duration_ms: 252000 },
  { uri: "spotify:track:t3", name: "Space Dementia", artists: "Muse", album: "Origin of Symmetry", image: "https://i.example/oos-640", duration_ms: 381000 },
];
const P = { idx: 0, paused: true, started: false, volume: 1, pos: 0, at: Date.now(), list: TRACKS };
const position = () => P.pos + (P.paused ? 0 : Date.now() - P.at);
function sendState() {
  if (ws.readyState !== 1) return;
  const state = P.started ? { paused: P.paused, position_ms: Math.round(position()), shuffle: false, repeat: 0, track: P.list[P.idx], next: P.list.slice(P.idx + 1) } : null;
  ws.send(JSON.stringify({ type: "state", state }));
}

// ---- tracks Hearth's queue has this device play (Web API "play" with uris, through the fake
// Web API): one track at a time for its length, then Spotify's queue (gapless) or the end
// (paused at 0), like the SDK
const CONTROL = process.env.HEARTH_FAKE_SPOTIFY_CONTROL || "http://127.0.0.1:18600/spotify/control/player";
const small = (t) => ({ uri: t.uri, name: t.name, artists: (t.artists || []).map((a) => a.name).join(", "), album: t.album?.name || "", image: t.album?.images?.[0]?.url || null, duration_ms: t.duration_ms || 4000 });
let seq = 0;
let queueMode = false;
let checking = false;
setInterval(async () => {
  if (checking) return;
  checking = true;
  try {
    const st = await (await fetch(`${CONTROL}?device=fake-${device}`)).json();
    if (st.seq && st.seq !== seq) {
      seq = st.seq;
      queueMode = true;
      P.list = st.tracks.map(small); P.idx = 0; P.started = true; P.paused = false; P.pos = st.position_ms || 0; P.at = Date.now();
      log({ event: "play", uris: st.tracks.map((t) => t.uri), position_ms: P.pos });
      sendState();
    }
    const cur = P.list[P.idx];
    if (queueMode && !P.paused && cur && position() >= cur.duration_ms) {
      const n = await (await fetch(`${CONTROL}?device=fake-${device}&take=1`)).json();
      if (n.next) {
        P.list = [small(n.next)]; P.idx = 0; P.pos = 0; P.at = Date.now();
        log({ event: "queued-next", uri: n.next.uri });
      } else if (existsSync(`${dir}/noend`)) {
        // the end's report gets lost (the test checks the zone goes on anyway): stop quietly
        P.paused = true; P.pos = 0; P.at = Date.now();
        log({ event: "ended-unreported", uri: cur.uri });
        return void (checking = false);
      } else {
        P.paused = true; P.pos = 0; P.at = Date.now();
        log({ event: "ended", uri: cur.uri });
      }
      sendState();
    }
  } catch { /* the fake Web API isn't up */ }
  checking = false;
}, 100);
// position reports while playing, as the SDK's state changes would carry them
setInterval(() => { if (queueMode && !P.paused) sendState(); }, 1000);
function sendVolume() { if (ws.readyState === 1) ws.send(JSON.stringify({ type: "volume", value: P.volume })); }
function apply(action, value) {
  P.pos = position(); P.at = Date.now();
  if (action === "play") { P.started = true; P.paused = false; P.list = TRACKS; queueMode = false; }
  else if (action === "pause") P.paused = true;
  else if (action === "resume") { if (P.started) P.paused = false; }
  else if (action === "next") { P.idx = Math.min(P.list.length - 1, P.idx + 1); P.pos = 0; }
  else if (action === "previous") { P.idx = Math.max(0, P.idx - 1); P.pos = 0; }
  else if (action === "seek") P.pos = Number(value) || 0;
  else if (action === "volume") { P.volume = Math.min(1, Math.max(0, Number(value) || 0)); sendVolume(); return; }
  sendState();
}
// what the Spotify app does
const appFile = `${dir}/app-${device}.jsonl`;
let appDone = 0;
setInterval(() => {
  let lines = [];
  try { lines = readFileSync(appFile, "utf8").split("\n").filter(Boolean); } catch { return; }
  for (const l of lines.slice(appDone)) {
    const m = JSON.parse(l);
    log({ event: "app", do: m.do, value: m.value ?? null });
    apply(m.do, m.value);
  }
  appDone = lines.length;
}, 100);
ws.onclose = () => log({ event: "closed" });

// 20 ms of a quiet sine, s16le stereo 48 kHz, every 20 ms
const FRAMES = 960;
let phase = 0;
setInterval(() => {
  const b = Buffer.alloc(FRAMES * 4);
  for (let i = 0; i < FRAMES; i++) {
    const v = P.paused ? 0 : Math.round(Math.sin(phase) * 3000 * P.volume);
    phase += (2 * Math.PI * 440) / 48000;
    b.writeInt16LE(v, i * 4);
    b.writeInt16LE(v, i * 4 + 2);
  }
  appendFileSync(`${dir}/${sink}`, b);
}, 20);
process.on("SIGTERM", () => { log({ event: "stopped" }); process.exit(0); });
