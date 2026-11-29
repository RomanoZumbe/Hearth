// Room correction plan, part A, phase 1: the per-output correction chain end to end. Long
// Tones (300 Hz) plays into the fake MPD speaker (silent); we measure the level it receives.
// Headroom by hand and automatic, a cut at the tone, a boost elsewhere (automatic headroom
// lowers the level by it), A/B (off keeps the settings), the signal path step, the outputs
// list, bad configs refused, removing it. Nothing is audible.
import { readFileSync } from "node:fs";
const B = process.env.HEARTH_URL || "http://127.0.0.1:9350", LOG = process.argv[2];
let ok = 0, fail = 0;
const check = (n, c, i = "") => { c ? ok++ : fail++; console.log(`${c ? "PASS" : "FAIL"} ${n}${c ? "" : "  " + JSON.stringify(i)}`); };
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const api = async (p, method = "GET", body) => {
  const r = await fetch(B + p, { method, headers: { "content-type": "application/json" }, body: body ? JSON.stringify(body) : undefined });
  const t = await r.text(); let j = null; try { j = t ? JSON.parse(t) : null; } catch { j = t; }
  return { status: r.status, body: j };
};
const fake = () => JSON.parse(readFileSync(LOG, "utf8"));
const recentDb = () => { const s = fake().streams.at(-1); return 20 * Math.log10((s?.recent || 1) / 2 ** 23); };
const waitFor = async (fn, ms = 8000) => { const end = Date.now() + ms; while (Date.now() < end) { try { const v = await fn(); if (v) return v; } catch {} await sleep(200); } return null; };
let base = 0;
const levelNear = async (want, tol = 0.8, ms = 9000) => { const v = await waitFor(() => { const d = recentDb() - base; return Math.abs(d - want) < tol ? d + 1000 : null; }, ms); return v === null ? recentDb() - base : v - 1000; };
const band = (freq, gain_db, extra = {}) => ({ kind: "peak", freq, gain_db, q: 2, enabled: true, channel: "both", ...extra });

const outs = await waitFor(async () => { const o = (await api("/api/outputs")).body; return o.some((x) => x.kind === "mpd") && o; }, 15000);
const mpd = outs.find((o) => o.kind === "mpd");
const url = `/api/outputs/${encodeURIComponent(mpd.id)}/correction`;
const put = (c) => api(url, "PUT", { version: 1, enabled: true, headroom: { auto: true, db: 0 }, peq: [], ...c });

let r = await api(url);
check("nothing set: no correction, not active, no added delay", r.status === 200 && r.body.correction === null && !r.body.active && r.body.latency_ms === 0, r.body);
check("…the stage registry is listed in chain order", r.body.stages.map((s) => s.id).join() === "peq,fir,crossover,routing,level,delay" && r.body.stages[0].slot === "correction" && r.body.stages.at(-1).slot === "speakers", r.body.stages);

// refused
r = await put({ peq: Array.from({ length: 21 }, (_, i) => band(100 + i, -1, { channel: "left" })) });
check("more than 20 bands on a channel: refused", r.status === 400 && /20 bands/.test(r.body.error), r);
r = await api(url, "PUT", { version: 7 });
check("an unknown version: refused", r.status === 400, r);

const zone = (await api("/api/zones")).body.find((z) => z.outputs.some((o) => o.id === mpd.id));
const album = (await api("/api/albums")).body.find((a) => a.title === "Long Tones");
await api(`/api/zones/${zone.id}/queue`, "POST", { album_id: album.id, mode: "replace" });
await waitFor(() => (fake().streams.at(-1)?.bytes || 0) > 300000, 15000);
await sleep(1500);
base = recentDb();
check("the 300 Hz tone plays into the fake speaker", base > -40, base);

// manual headroom alone
r = await put({ headroom: { auto: false, db: -6 } });
check("manual headroom −6 dB: saved and active", r.status === 200 && r.body.active && Math.abs(r.body.headroom_db + 6) < 0.01, r.body);
let d = await levelNear(-6);
check("…the speaker gets −6 dB", Math.abs(d + 6) < 0.8, d);

// A/B: off keeps the settings, the sound is untouched
r = await put({ enabled: false, headroom: { auto: false, db: -6 } });
check("switched off: kept, not active", r.status === 200 && !r.body.active && r.body.correction.headroom.db === -6, r.body);
d = await levelNear(0);
check("…back to the original level", Math.abs(d) < 0.8, d);

// the "safe" level (the old automatic headroom): a cut at the tone needs none
const safe = { auto: true, db: 0, mode: "safe" };
r = await put({ peq: [band(300, -6)], headroom: safe });
check("safe: a −6 dB cut at 300 Hz needs no headroom (it's a cut)", r.status === 200 && r.body.headroom_db === 0, r.body);
d = await levelNear(-6);
check("…the tone drops by 6 dB", Math.abs(d + 6) < 0.8, d);

// safe: a boost far from the tone lowers everything by it
r = await put({ peq: [band(30, 4)], headroom: safe });
check("safe: a +4 dB boost at 30 Hz gives about −4 dB of headroom", r.status === 200 && Math.abs(r.body.headroom_db + 4) < 0.3, r.body);
d = await levelNear(-4);
check("…the 300 Hz tone is 4 dB lower (headroom, the boost is elsewhere)", Math.abs(d + 4) < 0.8, d);

// the default, matched loudness (playback fine-tuning plan): a cut is made up a little, a deep
// bass boost costs almost nothing (K-weighting hardly counts 30 Hz)
r = await put({ peq: [band(300, -6)] });
check("matched: a cut raises the level a little", r.status === 200 && r.body.headroom_db > 0.2 && r.body.headroom_db < 2, r.body.headroom_db);
r = await put({ peq: [band(30, 4)] });
check("matched: a +4 dB boost at 30 Hz costs well under 1 dB", r.status === 200 && r.body.headroom_db < 0 && r.body.headroom_db > -1, r.body.headroom_db);
d = await levelNear(r.body.headroom_db);
check("…the 300 Hz tone moves only by that", Math.abs(d - r.body.headroom_db) < 0.8, d);

// per channel: a mono stream can't tell left from right, so one-channel bands don't apply to it
r = await put({ peq: [band(300, -9, { channel: "right" }), band(300, -9, { channel: "left" })] });
d = await levelNear(0);
check("bands for one channel only: a mono tone (Long Tones is mono) is unchanged", r.status === 200 && Math.abs(d) < 0.8, d);

// the signal path and the outputs list
await put({ peq: [band(300, -3), band(1000, -2)] });
const step = await waitFor(async () => {
  const z = (await api(`/api/zones/${zone.id}`)).body;
  return z.signal_path?.outputs?.flatMap((o) => o.steps || []).find((s) => s.kind === "correction" && /2 bands/.test(s.label));
}, 6000);
check("the signal path shows the correction with its bands", /Room correction · 2 bands/.test(step?.label || ""), step);
const o = (await api("/api/outputs")).body.find((x) => x.id === mpd.id);
check("the outputs list says correction is on", o.correction_active === true && o.correction_latency_ms === 0, o);
r = await api(url);
check("clipping is counted (none here)", r.body.clips === 0, r.body.clips);

// removed
r = await api(url, "DELETE");
check("removed: nothing left", r.status === 200 && r.body.correction === null && !r.body.active, r.body);
d = await levelNear(0);
check("…the original level", Math.abs(d) < 0.8, d);

await api(`/api/zones/${zone.id}/control`, "POST", { action: "stop" });
console.log(JSON.stringify({ ok, failures: fail }));
