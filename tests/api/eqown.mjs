// Multi-user phase 9, end to end: per-user album and track EQ. Long Tones plays into the fake
// MPD speaker (silent); we measure the level it receives. Whose item it is decides: their own
// track EQ, their own album EQ, the household's track EQ, the household's album EQ. Who may set
// what ("for me": people with the ability; "for everyone": admins), what each sees, the quality
// chain naming whose EQ it is. Nothing is audible.
import { readFileSync } from "node:fs";
const B = process.env.HEARTH_URL || "http://127.0.0.1:9350", LOG = process.argv[2];
let ok = 0, fail = 0;
const check = (n, c, i = "") => { c ? ok++ : fail++; console.log(`${c ? "PASS" : "FAIL"} ${n}${c ? "" : "  " + JSON.stringify(i)}`); };
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const api = async (p, method = "GET", body, cookie) => {
  const r = await fetch(B + p, { method, headers: { "content-type": "application/json", ...(cookie ? { cookie } : {}) }, body: body ? JSON.stringify(body) : undefined });
  const t = await r.text(); let j = null; try { j = t ? JSON.parse(t) : null; } catch { j = t; }
  const ck = (r.headers.getSetCookie?.() || []).map((c) => c.split(";")[0]).find((c) => c.startsWith("hearth_session="));
  return { status: r.status, body: j, cookie: ck };
};
const fake = () => JSON.parse(readFileSync(LOG, "utf8"));
const recentDb = () => { const s = fake().streams.at(-1); return 20 * Math.log10((s?.recent || 1) / 2 ** 23); };
const waitFor = async (fn, ms = 8000) => { const end = Date.now() + ms; while (Date.now() < end) { try { const v = await fn(); if (v) return v; } catch {} await sleep(200); } return null; };
let base = 0;
const levelNear = async (want, tol = 0.8, ms = 9000) => { const v = await waitFor(() => { const d = recentDb() - base; return Math.abs(d - want) < tol ? d + 1000 : null; }, ms); return v === null ? recentDb() - base : v - 1000; };
const flat = (preamp) => ({ enabled: true, preamp_db: preamp, auto_preamp: false, bands: [] });

const admin = (await api("/api/setup", "POST", { name: "Admin", password: "admin-pass-1" })).cookie;
const umaId = (await api("/api/users", "POST", { name: "Uma", role: "user", password: "uma-pass-1" }, admin)).body.id;
await api("/api/users", "POST", { name: "Leo", role: "listener", password: "leo-pass-1" }, admin);
const uma = (await api("/api/login", "POST", { name: "Uma", password: "uma-pass-1" })).cookie;
const leo = (await api("/api/login", "POST", { name: "Leo", password: "leo-pass-1" })).cookie;

const outs = await waitFor(async () => { const o = (await api("/api/outputs", "GET", null, admin)).body; return o.some((x) => x.kind === "mpd") && o; }, 15000);
const mpd = outs.find((o) => o.kind === "mpd");
const zone = (await api("/api/zones", "GET", null, admin)).body.find((z) => z.outputs.some((o) => o.id === mpd.id));
const album = (await api("/api/albums", "GET", null, admin)).body.find((a) => a.title === "Long Tones");
const tracks = (await api(`/api/albums/${album.id}`, "GET", null, admin)).body.tracks;
const set = (who, body) => api("/api/eq/assignments", "PUT", { output_id: mpd.id, mode: "add", ...body }, who);
const del = (who, q) => api(`/api/eq/assignments?${q}&output_id=${encodeURIComponent(mpd.id)}`, "DELETE", null, who);

// Uma starts the album: her item
await api(`/api/zones/${zone.id}/queue`, "POST", { album_id: album.id, mode: "replace" }, uma);
await waitFor(() => (fake().streams.at(-1)?.bytes || 0) > 300000, 15000);
await sleep(1500);
base = recentDb();
check("Uma's album plays into the fake speaker", base > -40, base);
check("the queue item is Uma's", (await api(`/api/zones/${zone.id}`, "GET", null, admin)).body.now_playing.added_by === umaId);

// who may set what
let r = await set(leo, { album_id: album.id, eq: flat(-3), label: "Leo's", for: "me" });
check("a listener may not set their own EQ (by default)", r.status === 403 && /own EQ/.test(r.body.error), r);
r = await set(uma, { album_id: album.id, eq: flat(-3), label: "Nope", for: "everyone" });
check("a user may not set the household's", r.status === 403, r);

// the household's album EQ
r = await set(admin, { album_id: album.id, eq: flat(-10), label: "House" });
check("an admin sets the household's (the default for admins)", r.status === 200 && r.body.owner === undefined, r.body);
let d = await levelNear(-10);
check("…the household's album EQ: −10 dB", Math.abs(d + 10) < 0.8, d);

// Uma's own album EQ wins over the household's
r = await set(uma, { album_id: album.id, eq: flat(-4), label: "Mine" });
check("Uma sets her own (the default for users)", r.status === 200 && r.body.owner === umaId, r.body);
d = await levelNear(-4);
check("…her own album EQ wins over the household's: −4 dB", Math.abs(d + 4) < 0.8, d);

// the household's track EQ doesn't beat her own album EQ
const playing = (await api(`/api/zones/${zone.id}`, "GET", null, admin)).body.now_playing;
r = await set(admin, { track_id: playing.track_id, eq: flat(-8), label: "House track", for: "everyone" });
d = await levelNear(-4);
await sleep(1500);
d = recentDb() - base;
check("…the household's track EQ comes after her own album EQ: still −4 dB", r.status === 200 && Math.abs(d + 4) < 0.8, d);

// her own track EQ wins over everything
await set(uma, { track_id: playing.track_id, eq: flat(-2), label: "My track", for: "me" });
d = await levelNear(-2);
check("…her own track EQ comes first: −2 dB", Math.abs(d + 2) < 0.8, d);

// the quality chain says whose
const step = await waitFor(async () => {
  const z = (await api(`/api/zones/${zone.id}`, "GET", null, admin)).body;
  return z.signal_path?.outputs?.flatMap((o) => o.steps || []).find((s) => /EQ · track · Uma's My track/.test(s.label));
}, 12000);
check("the quality chain names it: 'EQ · track · Uma's My track'", !!step, step);

// what each sees
r = await api(`/api/eq/assignments?album_id=${album.id}`, "GET", null, uma);
check("Uma sees the household's and her own", r.body.length === 2 && r.body.some((a) => a.owner === umaId) && r.body.some((a) => a.owner === undefined), r.body);
r = await api(`/api/eq/assignments?album_id=${album.id}`, "GET", null, leo);
check("Leo sees only the household's", r.body.length === 1 && r.body[0].owner === undefined, r.body);
r = await api(`/api/eq/assignments/track/${playing.track_id}?user=${umaId}`, "GET", null, leo);
check("what applies to Uma's item: her track EQ, named as hers", r.body.length === 1 && r.body[0].scope === "track" && r.body[0].owner_name === "Uma" && r.body[0].label === "My track", r.body);
r = await api(`/api/eq/assignments/track/${playing.track_id}`, "GET", null, leo);
check("…to an item nobody owns: the household's track EQ", r.body[0]?.label === "House track" && !r.body[0].owner_name, r.body);
r = await api(`/api/albums/${album.id}`, "GET", null, leo);
check("the album page data: only what Leo may see", r.body.eq.length === 1 && r.body.track_eq.includes(playing.track_id), r.body.eq);

// taking them away, one by one
await del(uma, `track_id=${playing.track_id}&for=me`);
d = await levelNear(-4);
check("her own track EQ removed: her album EQ again (−4 dB)", Math.abs(d + 4) < 0.8, d);
await del(uma, `album_id=${album.id}`);
d = await levelNear(-8);
check("her own album EQ removed: the household's track EQ (−8 dB)", Math.abs(d + 8) < 0.8, d);
r = await del(uma, `track_id=${playing.track_id}&for=everyone`);
check("Uma can't remove the household's", r.status === 403, r);

// another person's item: Uma's own don't apply
await set(uma, { album_id: album.id, eq: flat(-1), label: "Mine again" });
d = await levelNear(-1);
check("(her own album EQ again: −1 dB)", Math.abs(d + 1) < 0.8, d);
// (starting playback made Uma a listener there, the host, whose EQ would apply to everything:
// she steps out first, so this is just another person's item)
await api(`/api/zones/${zone.id}/listen`, "DELETE", null, uma);
await api(`/api/zones/${zone.id}/queue`, "POST", { album_id: album.id, mode: "replace" }, admin);
d = await levelNear(-8, 0.8, 12000);
check("the admin starts it again: their item, Uma's own EQ doesn't apply (the household's track EQ, −8 dB)", Math.abs(d + 8) < 0.8, d);
r = await set(admin, { album_id: album.id, eq: flat(-5), label: "Admin's own", for: "me" });
check("admins may have their own too", r.status === 200 && r.body.owner !== undefined, r.body);
d = await levelNear(-5);
check("…their own album EQ wins on their item: −5 dB", Math.abs(d + 5) < 0.8, d);

await api(`/api/zones/${zone.id}/control`, "POST", { action: "stop" }, admin);
console.log(JSON.stringify({ ok, fail }));
