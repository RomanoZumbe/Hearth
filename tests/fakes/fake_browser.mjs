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
const P = { idx: 0, paused: true, started: false, volume: 1, pos: 0, at: Date.now() };
const position = () => P.pos + (P.paused ? 0 : Date.now() - P.at);
function sendState() {
  if (ws.readyState !== 1) return;
  const state = P.started ? { paused: P.paused, position_ms: Math.round(position()), shuffle: false, repeat: 0, track: TRACKS[P.idx], next: TRACKS.slice(P.idx + 1) } : null;
  ws.send(JSON.stringify({ type: "state", state }));
}
function sendVolume() { if (ws.readyState === 1) ws.send(JSON.stringify({ type: "volume", value: P.volume })); }
function apply(action, value) {
  P.pos = position(); P.at = Date.now();
  if (action === "play") { P.started = true; P.paused = false; }
  else if (action === "pause") P.paused = true;
  else if (action === "resume") { if (P.started) P.paused = false; }
  else if (action === "next") { P.idx = Math.min(TRACKS.length - 1, P.idx + 1); P.pos = 0; }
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
