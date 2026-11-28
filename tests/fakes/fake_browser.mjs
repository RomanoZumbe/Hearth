// Fake browser for the Spotify device tests, started by Hearth instead of Chromium with the
// player page's address. It does what the page with the real SDK would: connects to the
// device's socket, takes the init and asks for a token, reports the device ready under a fake
// Spotify id, and plays a quiet 440 Hz tone into its sink (a file the fake capture follows).
// Env: PULSE_SINK (set by Hearth), HEARTH_FAKE_SINKS (folder of sink files),
// HEARTH_FAKE_BROWSER_LOG (JSON lines of what happened). A file "crash" in the sinks folder
// makes it exit at once (a browser that keeps failing).
import { appendFileSync, existsSync } from "node:fs";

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
    ws.send(JSON.stringify({ type: "ready", device_id: `fake-${device}` }));
  }
};
ws.onclose = () => log({ event: "closed" });

// 20 ms of a quiet sine, s16le stereo 48 kHz, every 20 ms
const FRAMES = 960;
let phase = 0;
setInterval(() => {
  const b = Buffer.alloc(FRAMES * 4);
  for (let i = 0; i < FRAMES; i++) {
    const v = Math.round(Math.sin(phase) * 3000);
    phase += (2 * Math.PI * 440) / 48000;
    b.writeInt16LE(v, i * 4);
    b.writeInt16LE(v, i * 4 + 2);
  }
  appendFileSync(`${dir}/${sink}`, b);
}, 20);
process.on("SIGTERM", () => { log({ event: "stopped" }); process.exit(0); });
