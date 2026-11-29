// Room correction plan, part A, phase 3: the convolution stage end to end. Impulse responses
// are made here as WAV files; Long Tones (300 Hz) plays into the fake MPD speaker (silent) and
// we measure what it receives. A one-tap filter at half gain is −6 dB; one made at 96 kHz is
// converted with its gain kept; the ~5 ms it adds is reported for group sync; switching it off
// keeps it; the page's config (name only) keeps the stored samples; bad and too-long files are
// refused; removing it. Nothing is audible.
import { readFileSync } from "node:fs";
const B = process.env.HEARTH_URL || "http://127.0.0.1:9350", LOG = process.argv[2];
let ok = 0, fail = 0;
const check = (n, c, i = "") => { c ? ok++ : fail++; console.log(`${c ? "PASS" : "FAIL"} ${n}${c ? "" : "  " + JSON.stringify(i)}`); };
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const api = async (p, method = "GET", body, headers = {}) => {
  const raw = body instanceof Uint8Array;
  const r = await fetch(B + p, { method, headers: raw ? headers : { "content-type": "application/json", ...headers }, body: body === undefined ? undefined : raw ? body : JSON.stringify(body) });
  const t = await r.text(); let j = null; try { j = t ? JSON.parse(t) : null; } catch { j = t; }
  return { status: r.status, body: j };
};
const fake = () => JSON.parse(readFileSync(LOG, "utf8"));
const recentDb = () => { const s = fake().streams.at(-1); return 20 * Math.log10((s?.recent || 1) / 2 ** 23); };
const waitFor = async (fn, ms = 8000) => { const end = Date.now() + ms; while (Date.now() < end) { try { const v = await fn(); if (v) return v; } catch {} await sleep(200); } return null; };
let base = 0;
const levelNear = async (want, tol = 0.8, ms = 9000) => { const v = await waitFor(() => { const d = recentDb() - base; return Math.abs(d - want) < tol ? d + 1000 : null; }, ms); return v === null ? recentDb() - base : v - 1000; };

/** A 32-bit float WAV of `channels` × `frames` from f(channel, frame). */
function wav(rate, channels, frames, f) {
  const data = frames * channels * 4, b = new DataView(new ArrayBuffer(44 + data));
  const str = (o, s) => [...s].forEach((c, i) => b.setUint8(o + i, c.charCodeAt(0)));
  str(0, "RIFF"); b.setUint32(4, 36 + data, true); str(8, "WAVEfmt "); b.setUint32(16, 16, true);
  b.setUint16(20, 3, true); b.setUint16(22, channels, true); b.setUint32(24, rate, true); b.setUint32(28, rate * channels * 4, true);
  b.setUint16(32, channels * 4, true); b.setUint16(34, 32, true); str(36, "data"); b.setUint32(40, data, true);
  for (let i = 0; i < frames; i++) for (let c = 0; c < channels; c++) b.setFloat32(44 + (i * channels + c) * 4, f(c, i), true);
  return new Uint8Array(b.buffer);
}
const delta = (gain) => (c, i) => (i === 0 ? gain : 0);

const outs = await waitFor(async () => { const o = (await api("/api/outputs")).body; return o.some((x) => x.kind === "mpd") && o; }, 15000);
const mpd = outs.find((o) => o.kind === "mpd");
const enc = encodeURIComponent(mpd.id);
const upload = (bytes, name) => api(`/api/outputs/${enc}/correction/fir`, "PUT", bytes, { "x-filename": name });

// refused
let r = await upload(new TextEncoder().encode("not audio at all"), "junk.wav");
check("a file that isn't audio: refused", r.status === 400, r);
r = await upload(wav(48000, 1, 4, delta(1)), "filter.mp3");
check("only WAV or FLAC", r.status === 400 && /WAV or FLAC/.test(r.body.error), r);
r = await upload(wav(48000, 3, 64, delta(1)), "three.wav");
check("three channels: refused", r.status === 400 && /one channel/.test(r.body.error), r);
r = await upload(wav(48000, 1, 262145, delta(1)), "long.wav");
check("longer than 262144 taps: refused", r.status === 400 && /262144/.test(r.body.error), r);

const zone = (await api("/api/zones")).body.find((z) => z.outputs.some((o) => o.id === mpd.id));
const album = (await api("/api/albums")).body.find((a) => a.title === "Long Tones");
await api(`/api/zones/${zone.id}/queue`, "POST", { album_id: album.id, mode: "replace" });
await waitFor(() => (fake().streams.at(-1)?.bytes || 0) > 300000, 15000);
await sleep(1500);
base = recentDb();
check("the 300 Hz tone plays into the fake speaker", base > -40, base);

// the "safe" level (playback fine-tuning plan), so the filter's own gain is what the speaker
// gets; "matched", the default, would make up a flat −6 dB filter (the leveling suite covers it)
await api(`/api/outputs/${enc}/correction`, "PUT", { version: 1, enabled: true, headroom: { auto: true, db: 0, mode: "safe" }, peq: [] });
// a one-tap filter at half gain
r = await upload(wav(48000, 1, 1024, delta(0.5)), "half.wav");
check("a mono filter at half gain: applied, imported, ~5.3 ms added", r.status === 200 && r.body.correction.fir?.name === "half.wav" && r.body.correction.fir.taps === 1024 && r.body.correction.source === "imported" && Math.abs(r.body.latency_ms - 5.333) < 0.01, r.body);
check("…its peak gain is known (−6 dB), so no headroom is added", Math.abs(r.body.correction.fir.peak_db + 6.02) < 0.05 && r.body.headroom_db === 0, r.body.correction.fir);
check("…the samples aren't in the config", !("data" in r.body.correction.fir));
let d = await levelNear(-6);
check("…the speaker gets −6 dB", Math.abs(d + 6) < 0.8, d);
const o = (await api("/api/outputs")).body.find((x) => x.id === mpd.id);
check("…the outputs list carries the delay for group sync", Math.abs(o.correction_latency_ms - 5.333) < 0.01, o.correction_latency_ms);

// off keeps it; the page's config (the filter by name) keeps the samples
let cur = (await api(`/api/outputs/${enc}/correction`)).body.correction;
cur.fir.enabled = false;
r = await api(`/api/outputs/${enc}/correction`, "PUT", cur);
check("convolution switched off: kept, adds nothing", r.status === 200 && r.body.correction.fir.enabled === false && r.body.latency_ms === 0, r.body);
d = await levelNear(0);
check("…the original level", Math.abs(d) < 0.8, d);
cur.fir.enabled = true;
r = await api(`/api/outputs/${enc}/correction`, "PUT", cur);
d = await levelNear(-6);
check("…on again from the page's config: the stored filter applies", r.status === 200 && Math.abs(d + 6) < 0.8, d);
r = await api(`/api/outputs/${enc}/correction`, "PUT", { ...cur, fir: { ...cur.fir, name: "other.wav" } });
check("a config naming a filter that isn't stored: refused", r.status === 400 && /upload/.test(r.body.error), r);

// made at 96 kHz: converted, gain kept (a tone is unchanged by a delta filter at any rate)
r = await upload(wav(96000, 2, 2048, (c, i) => (i === 0 ? (c === 0 ? 0.5 : 0.25) : 0)), "stereo96.wav");
check("a stereo filter made at 96 kHz: accepted", r.status === 200 && r.body.correction.fir.rate === 96000 && r.body.correction.fir.channels === 2, r.body);
d = await levelNear(-6, 1.0);
check("…converted with its gain kept: the left half gain still gives −6 dB (the mono tone plays on the left)", Math.abs(d + 6) < 1.0, d);

// the signal path names it
const step = await waitFor(async () => (await api(`/api/zones/${zone.id}`)).body.signal_path?.outputs?.flatMap((x) => x.steps || []).find((s) => s.kind === "correction" && /convolution/.test(s.label)), 6000);
check("the signal path: Room correction · convolution", !!step, step);

// removed
r = await api(`/api/outputs/${enc}/correction/fir`, "DELETE");
check("the filter removed: nothing added any more", r.status === 200 && !r.body.correction?.fir && r.body.latency_ms === 0, r.body);
d = await levelNear(0);
check("…the original level", Math.abs(d) < 0.8, d);

await api(`/api/zones/${zone.id}/control`, "POST", { action: "stop" });
console.log(JSON.stringify({ ok, failures: fail }));
