// Metadata plan phase 6, end to end: EQ for an album or a track on one speaker. An album plays
// into the fake MPD speaker (silent); we measure the level it receives while assignments change:
// added after the speaker's own EQ or replacing it, a track's EQ winning over its album's, a
// preset's curve followed live (and kept when the preset is deleted), a renamed album keeping
// its EQ, the quality chain naming it. Bad requests are refused. Nothing is audible.
import { readFileSync } from "node:fs";
const B = process.env.HEARTH_URL || "http://127.0.0.1:9350", LOG = process.argv[2];
let ok = 0, fail = 0;
const check = (n, c, i = "") => { c ? ok++ : fail++; console.log(`${c ? "PASS" : "FAIL"} ${n}${c ? "" : "  " + JSON.stringify(i)}`); };
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const api = async (p, method = "GET", body) => {
  const r = await fetch(B + p, { method, headers: { "content-type": "application/json" }, body: body ? JSON.stringify(body) : undefined });
  const t = await r.text(); let j = null; try { j = t ? JSON.parse(t) : null; } catch { j = t; } return { status: r.status, body: j };
};
const fake = () => JSON.parse(readFileSync(LOG, "utf8"));
const recentDb = () => { const s = fake().streams.at(-1); return 20 * Math.log10((s?.recent || 1) / 2 ** 23); };
const waitFor = async (fn, ms = 8000) => { const end = Date.now() + ms; while (Date.now() < end) { try { const v = await fn(); if (v) return v; } catch {} await sleep(200); } return null; };
/// Wait until the received level settles near `want` dB relative to the start.
const levelNear = async (want, tol = 0.8, ms = 9000) => { const v = await waitFor(() => { const d = recentDb() - base; return Math.abs(d - want) < tol ? d + 1000 : null; }, ms); return v === null ? recentDb() - base : v - 1000; };
const flat = (preamp) => ({ enabled: true, preamp_db: preamp, auto_preamp: false, bands: [] });

const outs = await waitFor(async () => { const o = (await api("/api/outputs")).body; return o.some((x) => x.kind === "mpd") && o; }, 15000);
const mpd = outs.find((o) => o.kind === "mpd");
const enc = encodeURIComponent(mpd.id);
const zone = (await api("/api/zones")).body.find((z) => z.outputs.some((o) => o.id === mpd.id));
const album = (await api("/api/albums")).body.find((a) => a.title === "Long Tones");
const tracks = (await api(`/api/albums/${album.id}`)).body.tracks;
await api(`/api/zones/${zone.id}/queue`, "POST", { album_id: album.id, mode: "replace" });
await waitFor(() => (fake().streams.at(-1)?.bytes || 0) > 300000, 15000);
await sleep(1500);
const base = recentDb();
check("the album plays into the fake speaker", base > -40, base);

// album EQ, added (the speaker has none)
let r = await api("/api/eq/assignments", "PUT", { album_id: album.id, output_id: mpd.id, eq: flat(-10), label: "Quieter", mode: "add" });
check("album EQ set", r.status === 200 && r.body.kind === "album" && r.body.label === "Quieter" && r.body.mode === "add", r);
let d = await levelNear(-10);
check("…the playing album gets quieter by 10 dB (applies mid-track)", Math.abs(d + 10) < 0.8, d);
r = await api(`/api/eq/assignments?album_id=${album.id}`);
check("…listed for the album", r.body.length === 1 && r.body[0].output_id === mpd.id && r.body[0].label === "Quieter", r.body);
r = await api(`/api/albums/${album.id}`);
check("…and on the album's page data", r.body.eq.length === 1 && r.body.track_eq.length === 0, [r.body.eq, r.body.track_eq]);
r = await api(`/api/eq/assignments/track/${tracks[0].id}`);
check("…what applies to its tracks: the album's", r.body.length === 1 && r.body[0].scope === "album" && r.body[0].output_id === mpd.id && r.body[0].replace === false, r.body);

// the speaker's own EQ: added to it, or replaced
await api(`/api/outputs/${enc}/eq`, "PUT", flat(-6));
d = await levelNear(-16);
check("speaker EQ −6 dB + album EQ −10 dB (add) → −16 dB", Math.abs(d + 16) < 0.8, d);
await api("/api/eq/assignments", "PUT", { album_id: album.id, output_id: mpd.id, eq: flat(-10), label: "Quieter", mode: "replace" });
d = await levelNear(-10);
check("…'replace': only the album's −10 dB", Math.abs(d + 10) < 0.8, d);

// the quality chain names it
const step = await waitFor(async () => {
  const z = (await api(`/api/zones/${zone.id}`)).body;
  const o = z.signal_path?.outputs?.find((x) => x.id === mpd.id || x.output_id === mpd.id) || z.signal_path?.outputs?.[0];
  return o?.steps?.find((s) => /EQ · album · Quieter/.test(s.label));
}, 12000);
check("the quality chain shows 'EQ · album · Quieter', instead of the speaker's EQ", !!step && /instead/.test(step.detail || ""), step);

// a track's EQ wins
const playing = (await api(`/api/zones/${zone.id}`)).body.now_playing;
r = await api("/api/eq/assignments", "PUT", { track_id: playing.track_id, output_id: mpd.id, eq: flat(-3), label: "Track", mode: "replace" });
d = await levelNear(-3);
check("the playing track's own EQ (−3 dB, replace) wins over the album's", Math.abs(d + 3) < 0.8, d);
r = await api(`/api/albums/${album.id}`);
check("…the album page knows that track has its own EQ", r.body.track_eq.includes(playing.track_id), r.body.track_eq);
r = await api(`/api/eq/assignments?track_id=${playing.track_id}&output_id=${enc}`, "DELETE");
d = await levelNear(-10);
check("…removed: the album's EQ again", r.status === 204 && Math.abs(d + 10) < 0.8, [r.status, d]);

// a preset: its curve is used live; deleting it keeps the last curve
const p = (await api("/api/eq/presets", "POST", { name: "Very quiet", eq: flat(-20) })).body;
await api("/api/eq/assignments", "PUT", { album_id: album.id, output_id: mpd.id, preset_id: p.id, mode: "replace" });
d = await levelNear(-20);
check("album EQ from a preset (−20 dB)", Math.abs(d + 20) < 0.8, d);
await api(`/api/eq/presets/${p.id}`, "PATCH", { eq: flat(-4), name: "A bit quiet" });
d = await levelNear(-4);
check("…the preset changed: the album follows at once", Math.abs(d + 4) < 0.8, d);
r = await api(`/api/eq/assignments?album_id=${album.id}`);
check("…listed under the preset's new name", r.body[0].label === "A bit quiet" && r.body[0].preset_id === p.id, r.body);
await api(`/api/eq/presets/${p.id}`, "DELETE");
await sleep(1500);
d = recentDb() - base;
r = await api(`/api/eq/assignments?album_id=${album.id}`);
check("…the preset deleted: its last curve stays on the album", Math.abs(d + 4) < 0.8 && r.body[0].label === "A bit quiet", [d, r.body]);

// a renamed album keeps it
r = await api(`/api/albums/${album.id}/meta`, "PATCH", { set: { album: "Long Tones (Edit)" } });
const renamed = r.body.album_id;
r = await api(`/api/eq/assignments?album_id=${renamed}`);
check("an album renamed by an edit keeps its EQ", renamed && r.body.length === 1 && r.body[0].label === "A bit quiet", r.body);
await api(`/api/albums/${renamed}/meta`, "PATCH", { reset: ["album"] });
album.id = (await api("/api/albums")).body.find((a) => a.title === "Long Tones").id; // its id after the round trip
r = await api(`/api/eq/assignments?album_id=${album.id}`);
check("…renamed back: still there", r.body.length === 1, r.body);

// bad requests
for (const [why, body, code] of [["no album or track", { output_id: mpd.id, eq: flat(-1) }, 400], ["both", { album_id: album.id, track_id: tracks[0].id, output_id: mpd.id, eq: flat(-1) }, 400],
  ["an odd mode", { album_id: album.id, output_id: mpd.id, eq: flat(-1), mode: "mix" }, 400], ["no curve or preset", { album_id: album.id, output_id: mpd.id }, 400],
  ["an unknown preset", { album_id: album.id, output_id: mpd.id, preset_id: 999999 }, 404], ["an unknown album", { album_id: 999999, output_id: mpd.id, eq: flat(-1) }, 404],
  ["a preamp of 40 dB", { album_id: album.id, output_id: mpd.id, eq: flat(40) }, 400]]) {
  r = await api("/api/eq/assignments", "PUT", body);
  check(`refused: ${why}`, r.status === code, r);
}

// clean up: the album's EQ removed, the speaker's own EQ off
const back = (await api("/api/albums")).body.find((a) => a.title === "Long Tones");
r = await api(`/api/eq/assignments?album_id=${back.id}&output_id=${enc}`, "DELETE");
await api(`/api/outputs/${enc}/eq`, "DELETE");
d = await levelNear(0);
check("all removed: back to the original level", r.status === 204 && Math.abs(d) < 0.8, [r.status, d]);
await api(`/api/zones/${zone.id}/control`, "POST", { action: "stop" });

console.log(JSON.stringify({ failures: fail, ok }));
