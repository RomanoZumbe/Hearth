// Room correction plan, part A, phase 2: speaker setup through the API, on two silent virtual
// outputs. The mains far from the seat and a sub on the other output: the delay each adds,
// group sync starting the far mains earlier (the signal path says so), the speaker setup step,
// bad setups refused, and the test signal's limits: it is refused without a confirmed level,
// above −20 dBFS, while grouped or while the speaker plays something else. The test signal is
// never actually played here.
const B = process.env.HEARTH_URL || "http://127.0.0.1:9350";
let ok = 0, fail = 0;
const check = (n, c, i = "") => { c ? ok++ : fail++; console.log(`${c ? "PASS" : "FAIL"} ${n}${c ? "" : "  " + JSON.stringify(i)}`); };
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const api = async (p, method = "GET", body) => {
  const r = await fetch(B + p, { method, headers: { "content-type": "application/json" }, body: body ? JSON.stringify(body) : undefined });
  const t = await r.text(); let j = null; try { j = t ? JSON.parse(t) : null; } catch { j = t; }
  return { status: r.status, body: j };
};
const waitFor = async (fn, ms = 8000) => { const end = Date.now() + ms; while (Date.now() < end) { try { const v = await fn(); if (v) return v; } catch {} await sleep(200); } return null; };

const outs = (await api("/api/outputs")).body.filter((o) => o.kind === "null");
const [mains, sub] = outs;
const corr = (o) => `/api/outputs/${encodeURIComponent(o.id)}/correction`;
const tone = (o) => `/api/outputs/${encodeURIComponent(o.id)}/test-tone`;
const put = (o, speakers, extra = {}) => api(corr(o), "PUT", { version: 1, enabled: true, headroom: { auto: true, db: 0 }, peq: [], speakers, ...extra });

// bad setups
let r = await put(mains, { role: "mains", crossover: { freq: 80, order: 3 } });
check("a crossover order other than 2, 4, 8: refused", r.status === 400 && /order/.test(r.body.error), r);
r = await put(mains, { role: "mains", crossover: { freq: 500, order: 4 }, channels: [{ level_db: 12, distance_cm: 99999, invert: false }] });
check("out-of-range values are clamped (crossover 200 Hz, level +6 dB, distance 30 m)", r.status === 200 && r.body.correction.speakers.crossover.freq === 200 && r.body.correction.speakers.channels[0].level_db === 6 && r.body.correction.speakers.channels[0].distance_cm === 3000, r.body?.correction?.speakers);
check("…a +6 dB level trim is deliberate: the matched level leaves it (the peak limiter guards it)", r.body.headroom_db === 0, r.body.headroom_db);
r = await put(mains, { role: "mains", crossover: { freq: 200, order: 4 }, channels: [{ level_db: 6, distance_cm: 3000, invert: false }] }, { headroom: { auto: true, db: 0, mode: "safe" } });
check("…with the safe level it gets 6 dB of headroom", Math.abs(r.body.headroom_db + 6) < 0.01, r.body.headroom_db);

// the mains 3.432 m away (10 ms), the sub next to the seat
r = await put(mains, { role: "mains", crossover: { freq: 80, order: 4 }, channels: [{ distance_cm: 343.2 }, { distance_cm: 343.2 }] });
check("the mains: saved, the farthest speaker adds 10 ms", r.status === 200 && Math.abs(r.body.latency_ms - 10) < 0.01 && r.body.active, r.body);
check("…the stages: crossover (the distances are equal, so no channel is delayed)", r.body.stages.filter((s) => s.active).map((s) => s.id).join() === "crossover", r.body.stages);
r = await put(sub, { role: "sub", crossover: { freq: 80, order: 4 }, channels: [{ distance_cm: 0, invert: false }] });
check("the sub on the other output: saved, adds nothing", r.status === 200 && r.body.latency_ms === 0 && r.body.stages.find((s) => s.id === "crossover").active, r.body);
const list = (await api("/api/outputs")).body;
check("the outputs list carries the added delay", list.find((o) => o.id === mains.id).correction_latency_ms === 10 && list.find((o) => o.id === sub.id).correction_latency_ms === 0);

// the test signal's limits (never played)
r = await api(tone(sub), "POST", { channel: "both", level_db: -30, seconds: 5 });
check("test signal without a confirmed level: refused", r.status === 400 && /confirm/.test(r.body.error), r);
r = await api(tone(sub), "POST", { channel: "both", level_db: -10, seconds: 5, confirm: true });
check("test signal above −20 dBFS: refused", r.status === 400 && /-20/.test(r.body.error), r);
r = await api(tone(sub), "POST", { channel: "both", level_db: -30, seconds: 120, confirm: true });
check("test signal longer than 30 s: refused", r.status === 400, r);
r = await api(tone(sub), "POST", { channel: "centre", level_db: -30, seconds: 5, confirm: true });
check("test signal on an unknown channel: refused", r.status === 400, r);

// group the sub with the mains and play: group sync starts the far mains 10 ms early
const zones = (await api("/api/zones")).body;
const zm = zones.find((z) => z.outputs.some((o) => o.id === mains.id));
const zs = zones.find((z) => z.outputs.some((o) => o.id === sub.id));
await api(`/api/zones/${zm.id}/group`, "POST", { zones: [zs.id] });
r = await api(tone(sub), "POST", { channel: "both", level_db: -30, seconds: 5, confirm: true });
check("test signal while grouped: refused", r.status === 400 && /ungroup/.test(r.body.error), r);
const albums = (await api("/api/albums")).body;
await api(`/api/zones/${zm.id}/queue`, "POST", { album_id: albums[0].id, mode: "replace" });
const path = await waitFor(async () => {
  const z = (await api(`/api/zones/${zm.id}`)).body;
  const p = z.signal_path;
  return p?.outputs?.length === 2 && p;
}, 8000);
const stepsOf = (o) => path?.outputs?.find((x) => x.name === o.name)?.steps || [];
check("the far mains start 10 ms early, the sub doesn't", stepsOf(mains).some((s) => s.kind === "delay" && /Played 10 ms early/.test(s.label)) && !stepsOf(sub).some((s) => s.kind === "delay"), path?.outputs?.map((o) => o.steps.map((s) => s.label)));
check("…both show their speaker setup (crossover)", stepsOf(mains).some((s) => s.kind === "speakers" && /crossover/.test(s.detail || "")) && stepsOf(sub).some((s) => s.kind === "speakers"), stepsOf(sub));

// ungrouped but playing: still refused
await api(`/api/zones/${zm.id}/ungroup`, "POST", { output_id: sub.id });
await sleep(500);
const zm2 = (await api("/api/zones")).body.find((z) => z.outputs.some((o) => o.id === mains.id));
if (zm2.state === "playing") {
  r = await api(tone(mains), "POST", { channel: "left", level_db: -30, seconds: 5, confirm: true });
  check("test signal while the speaker plays something else: refused", r.status === 400 && /is playing/.test(r.body.error), r);
} else {
  await api(`/api/zones/${zm2.id}/queue`, "POST", { album_id: albums[0].id, mode: "replace" });
  await waitFor(async () => (await api(`/api/zones/${zm2.id}`)).body.state === "playing", 5000);
  r = await api(tone(mains), "POST", { channel: "left", level_db: -30, seconds: 5, confirm: true });
  check("test signal while the speaker plays something else: refused", r.status === 400 && /is playing/.test(r.body.error), r);
}
r = await api(tone(mains), "DELETE");
check("stopping when no test signal plays leaves the music alone", r.status === 200 && r.body.stopped === false && (await api(`/api/zones/${zm2.id}`)).body.state === "playing", r.body);

for (const z of (await api("/api/zones")).body) await api(`/api/zones/${z.id}/control`, "POST", { action: "stop" });
console.log(JSON.stringify({ ok, failures: fail }));
