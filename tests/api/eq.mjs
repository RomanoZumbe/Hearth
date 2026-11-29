// End-to-end EQ test: a 1 kHz tone (live input) plays into the fake MPD; we change the EQ and
// check the level the fake receives, plus the spectrum WebSocket. Nothing is audible.
import { readFileSync } from "node:fs";
const B = process.env.HEARTH_URL || "http://127.0.0.1:9350", LOG = process.argv[2];
let ok = 0, fail = 0;
const check = (n, c, i = "") => { c ? ok++ : fail++; console.log(`${c ? "PASS" : "FAIL"} ${n}${c ? "" : "  " + JSON.stringify(i)}`); };
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const api = async (p, method = "GET", body) => {
  const r = await fetch(B + p, { method, headers: { "content-type": "application/json" }, body: body ? JSON.stringify(body) : undefined });
  const t = await r.text(); return { status: r.status, body: t ? JSON.parse(t) : null };
};
const fake = () => JSON.parse(readFileSync(LOG, "utf8"));
const recentDb = () => { const s = fake().streams.at(-1); return 20 * Math.log10((s.recent || 1) / 2 ** 23); };
const waitFor = async (fn, ms = 8000) => { const end = Date.now() + ms; while (Date.now() < end) { try { const v = await fn(); if (v) return v; } catch {} await sleep(200); } return null; };

const outs = (await waitFor(async () => { const o = (await api("/api/outputs")).body; return o.some((x) => x.kind === "mpd") && o; }, 15));
const mpd = outs.find((o) => o.kind === "mpd");
const zone = (await api("/api/zones")).body.find((z) => z.outputs.some((o) => o.id === mpd.id));
await api(`/api/zones/${zone.id}/input`, "POST", { id: "local" });
await waitFor(() => (fake().streams.at(-1)?.bytes || 0) > 300000);
await sleep(1500);
const base = recentDb();
check("tone arrives at about -21 dBFS", Math.abs(base - -21.1) < 1, base);

// spectrum websocket
const frames = []; let init = null;
const ws = new WebSocket(`${B.replace(/^http/, "ws")}/api/zones/${zone.id}/spectrum`);
ws.onmessage = (ev) => { const m = JSON.parse(ev.data); if (m.type === "init") init = m; else frames.push({ ...m, at: Date.now() }); };
await sleep(2000);
check("spectrum init 48 kHz", init?.rate === 48000 && init.edges.length === 73, init && init.rate);
// Rate between the first and last frame (the analyzer needs a moment to start after connecting).
const fps = frames.length > 1 ? (frames.length - 1) / ((frames.at(-1).at - frames[0].at) / 1000) : 0;
check("spectrum frames ~30/s", fps > 24 && fps < 36, fps.toFixed(1));
const f = frames.at(-1);
if (f && init) {
  const loud = f.bands.indexOf(Math.max(...f.bands));
  const lo = init.edges[loud], hi = init.edges[loud + 1];
  check("loudest band contains 1 kHz", lo <= 1000 && 1000 < hi, [lo, hi]);
  check("band level ≈ tone level", Math.abs(f.bands[loud] - -21) <= 2, f.bands[loud]);
}

const enc = encodeURIComponent(mpd.id);
let r = await api(`/api/outputs/${enc}/eq`, "PUT", { enabled: true, preamp_db: 0, auto_preamp: false, bands: [{ kind: "peak", freq: 1000, gain_db: 6, q: 1 }] });
check("PUT eq ok", r.status === 200 && r.body.eq.bands.length === 1, r);
await sleep(1500);
check("+6 dB peak at 1 kHz → +6 dB", Math.abs(recentDb() - base - 6) < 0.7, recentDb() - base);
check("eq_active on output", (await api("/api/outputs")).body.find((o) => o.id === mpd.id).eq_active === true);
const zs = (await api(`/api/zones/${zone.id}`)).body;
check("stream no longer bit-perfect", zs.stream && zs.stream.bit_perfect === false, zs.stream);

await api(`/api/outputs/${enc}/eq`, "PUT", { enabled: true, preamp_db: 0, auto_preamp: true, level: "safe", bands: [{ kind: "peak", freq: 1000, gain_db: 6, q: 1 }] });
await sleep(1500);
check("safe level cancels the boost", Math.abs(recentDb() - base) < 0.7, recentDb() - base);
// the default (matched loudness): compensated for the curve's loudness on typical music, so a
// narrow boost at the tone's frequency keeps most of its effect there
await api(`/api/outputs/${enc}/eq`, "PUT", { enabled: true, preamp_db: 0, auto_preamp: true, bands: [{ kind: "peak", freq: 1000, gain_db: 6, q: 1 }] });
await sleep(1500);
check("matched level: between no boost and the full boost", recentDb() - base > 2 && recentDb() - base < 5.7, recentDb() - base);

await api(`/api/outputs/${enc}/eq`, "PUT", { enabled: true, preamp_db: 0, auto_preamp: false, bands: [{ kind: "low_pass", freq: 200, q: 0.71 }] });
await sleep(1500);
check("high cut at 200 Hz removes the 1 kHz tone (< -25 dB)", recentDb() - base < -25, recentDb() - base);

await api(`/api/outputs/${enc}/eq`, "PUT", { enabled: false, preamp_db: 0, auto_preamp: false, bands: [{ kind: "low_pass", freq: 200, q: 0.71 }] });
await sleep(1500);
check("bypass restores the level", Math.abs(recentDb() - base) < 0.5, recentDb() - base);
const zs2 = (await api(`/api/zones/${zone.id}`)).body;
check("bit-perfect again when bypassed", zs2.stream.bit_perfect === true, zs2.stream);

r = await api(`/api/outputs/${enc}/eq`, "PUT", { enabled: true, preamp_db: 0, bands: Array(11).fill({ kind: "peak", freq: 100, gain_db: 1 }) });
check("11 bands rejected", r.status === 400, r.status);
r = await api(`/api/outputs/${enc}/eq`, "DELETE");
check("DELETE resets", r.status === 200 && r.body.eq === null, r.body);

ws.close();

// A library album on this network-speaker zone is decoded seconds ahead (network buffer);
// the spectrum must still arrive at play time, also when the view is opened mid-playback.
const album = (await api("/api/albums")).body.find((a) => a.title === "Long Tones");
await api(`/api/zones/${zone.id}/queue`, "POST", { album_id: album.id, mode: "replace" });
await sleep(3000);
const ahead = [];
const ws2 = new WebSocket(`${B.replace(/^http/, "ws")}/api/zones/${zone.id}/spectrum`);
ws2.onmessage = (ev) => { const m = JSON.parse(ev.data); if (m.type !== "init") ahead.push(Date.now()); };
await sleep(2500);
ws2.close();
check("spectrum flows for audio decoded ahead (network speaker)", ahead.length > 40, ahead.length);
await api(`/api/zones/${zone.id}/control`, "POST", { action: "stop" });
console.log(JSON.stringify({ ok, fail }));
process.exit(0);
