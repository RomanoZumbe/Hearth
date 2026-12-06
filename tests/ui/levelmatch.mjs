// UI test "levelmatchgui" (level match plan): matching a Sonos stereo pair's sides from the
// Room correction plugin's page, against the fake Sonos. "This browser's microphone" is the
// test: each recording is the plugin's sweep at the loudness the measured side has now (its
// speaker level through a curve that isn't linear in dB; the right speaker 3 dB louder by
// nature), 2 s late like a Sonos. Nothing is recorded or played anywhere.
import "./lib.mjs";

w.hearthImport = async (u) => {
  const r = await nativeFetch(new URL(u, BASE));
  if (!r.ok) throw new Error(`${u}: ${r.status}`);
  return import(`data:text/javascript;base64,${Buffer.from(await r.text()).toString("base64")}`);
};
const call = async (path, method = "GET", body) => {
  const r = await nativeFetch(`${BASE}/api${path}`, { method, headers: { "content-type": "application/json", ...authHeaders }, body: body ? JSON.stringify(body) : undefined });
  const t = await r.text();
  return { status: r.status, json: t ? JSON.parse(t) : null };
};
const until = async (cond, ms = 8000) => { for (let t = 0; t < ms; t += 100) { if (await cond()) return true; await sleep(100); } return !!(await cond()); };
const L = "upnp:RINCON_FAKEA01400", R = "upnp:RINCON_FAKEB01400";
const RC = "/plugins/roomcorrection/r/";

// a stereo pair, the plugin off for now
await until(async () => ((await call("/sonos/household")).json?.players || []).length >= 2, 20000);
await call("/sonos/pair", "POST", { left: L, right: R });
await until(async () => ((await call("/sonos/household")).json?.pairs || []).length === 1, 20000);

// the plugin on before the app starts (its web part loads with the page)
const p = (await call("/plugins")).json.plugins.find((x) => x.id === "roomcorrection");
await call("/plugins/roomcorrection", "PUT", { approve: p.permissions.map((x) => x.id), enabled: true });
await until(async () => (await call(`${RC}info`)).status === 200, 15000);

await import(`${WEB}/app.js`);
await sleep(2500);
await go("#/settings/sonos"); await sleep(2000);
const lv = () => $("#sonos-pairs .pair-levels");
const openBtn = () => lv()?.querySelector('[data-action="rc-match-open"]');
check("Settings → Sonos: the pair's levels have \"Match by measuring…\" (the plugin)", await until(() => !!openBtn(), 10000), lv() && text(lv()));
openBtn()?.click();
check("…it opens the plugin on the pair, at \"Match left and right\"", await until(() => w.location.hash === "#/settings/p-roomcorrection-main" && $(".rc-output")?.value === L && /Match left and right/.test(text($(".rc-match"))), 10000), text($(".rc-match")));
check("…naming the pair and its levels", /Fake Living is a Sonos stereo pair \(now left 100, right 100\)/.test(text($(".rc-match"))), text($(".rc-match")));

// the simulated microphone
const curve = (level) => { const x = Math.max(level, 1) / 100; return 40 * Math.log10(x) - 6 * (1 - x); };
let seen = 0, mics = 0;
globalThis.__hearthRoomMic = async (seconds) => {
  mics++;
  // the page asks for the sweep right after starting the recording: wait for that measurement
  let row = null;
  await until(async () => { const rows = (await call(`${RC}measurements?output=${encodeURIComponent(L)}`)).json || []; row = rows.find((r) => r.id > seen); return !!row; }, 10000);
  seen = row.id;
  const side = row.channel;
  const levels = (await call(`${RC}pair?output=${encodeURIComponent(L)}`)).json.levels;
  const g = 10 ** ((curve(levels[side]) + (side === "right" ? 3 : 0) - 12) / 20);
  const sw = (await call(`${RC}sweep`)).json;
  const bin = Buffer.from(sw.samples, "base64");
  const out = new Float32Array(Math.round(seconds * 48000));
  const start = 96000; // 2 s late, like a Sonos
  for (let i = 0; i < bin.length / 2 && start + i < out.length; i++) out[start + i] = (bin.readInt16LE(2 * i) / 32768) * g;
  return out;
};

const matchBtn = () => $('[data-action="rc-match"]');
matchBtn().click(); await sleep(300);
check("not without confirming the level", /Confirm the level/.test(text($(".rc-match-status"))) && mics === 0, text($(".rc-match-status")));
$(".rc-confirm").checked = true;
matchBtn().click();
check("matched: done, both sides equally loud", await until(() => /^Done\. Left 100, right \d+: both sides equally loud\./.test(text($(".rc-match-status"))), 120000), text($(".rc-match-status")) + " | " + text($(".rc-match-log")));
const log = [...$$(".rc-match-log li")].map(text);
check("…the steps listed: the right side 3 dB louder first, then turned down", /^Left 100, right 100: the right side 3\.\d dB louder\./.test(log[0] || "") && log.slice(1).every((l) => /^Right turned to \d+/.test(l)) && log.length >= 2 && log.length <= 4, log);
const hh = (await call("/sonos/household")).json.pairs[0].levels;
check("…the pair's levels: left 100, right turned down", hh.left === 100 && hh.right < 100 && hh.right >= 50, hh);
const undo = $('[data-action="rc-match-undo"]');
check("\"Back to before\" shows", !!undo && !undo.hidden);
undo.click();
check("…and puts the levels back (100/100)", await until(async () => { const l = (await call("/sonos/household")).json.pairs[0].levels; return l.left === 100 && l.right === 100; }, 8000) && /Back to before/.test(text($(".rc-match-status"))), text($(".rc-match-status")));

check("no JS errors", errors.length === 0, errors.join(" | "));
console.log(JSON.stringify({ failures }));
process.exit(0);
