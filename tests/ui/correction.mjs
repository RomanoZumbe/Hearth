// UI test "correctiongui" (room correction plan, part A, phase 1; settings plan, phase 3): a
// speaker's correction, on its speaker page (Settings → Speakers → a speaker). The old address
// lands on the speaker picked last; a speaker's Correction button in the list opens its page; adding a band, editing it and the channel are saved as they change; the curve has a
// line per channel; headroom by hand; switching correction off (A/B) keeps the bands; the
// device row says "correction on"; Remove all. Silent null outputs only.
import "./lib.mjs";

const until = async (cond, ms = 5000) => { for (let t = 0; t < ms; t += 50) { if (await cond()) return true; await sleep(50); } return !!(await cond()); };
const change = (el, v) => { el.value = v; el.dispatchEvent(new w.Event("change", { bubbles: true })); };
w.confirm = () => true;

await import(fileUrl(`${WEB}/app.js`));
await sleep(900);
const outs = await api("/outputs");
const second = outs.filter((o) => o.enabled)[1];
const corr = async (id) => (await api(`/outputs/${encodeURIComponent(id)}/correction`));

const first = outs.filter((o) => o.enabled)[0];
await go("#/settings/correction"); await sleep(700);
check("the old Correction address: the first speaker's page, at its correction", w.location.hash === `#/settings/speaker/${encodeURIComponent(first.id)}` && text($(".tabs a.active")) === "Speakers" && text($(".settings-page-title")) === first.name && !!$("#speaker-correction"), w.location.hash);
check("…nothing set yet, no bands", /Nothing set yet/.test(text($(".corr-status"))) && /No bands yet/.test(text($(".corr-bands"))), text($(".corr-status")));

// from Settings → Speakers, for a chosen speaker
await go("#/settings/devices"); await sleep(500);
const btn = [...$$(".device-row")].find((r) => r.dataset.output === second.id)?.querySelector(".corr-btn");
check("each speaker in Settings → Speakers has a Correction button", !!btn && $$(".device-row .corr-btn").length >= 2);
btn.click(); await sleep(700);
check("…it opens that speaker's page, with its correction", w.location.hash === `#/settings/speaker/${encodeURIComponent(second.id)}` && text($(".settings-page-title")) === second.name && !!$(".corr-bands"), w.location.hash);

// a band
[...$$(".corr-bands button")].find((b) => /Add band/.test(text(b))).click();
check("Add band: saved as a −3 dB peak at 100 Hz on both channels", await until(async () => { const c = (await corr(second.id)).correction; return c?.peq?.length === 1 && c.peq[0].gain_db === -3 && c.peq[0].channel === "both"; }));
const row = () => $('.corr-band[data-band="0"]');
change(row().querySelector('input[aria-label="Band 1 frequency"]'), "63");
change(row().querySelector('input[aria-label="Band 1 gain"]'), "-7.5");
change(row().querySelector('select[aria-label="Band 1 channel"]'), "left");
check("…its frequency, gain and channel are saved as they change", await until(async () => { const b = (await corr(second.id)).correction?.peq?.[0]; return b?.freq === 63 && b.gain_db === -7.5 && b.channel === "left"; }));
check("…the curve: a line per channel, left dips, right stays flat", $$(".corr-curve path").length === 2 && $(".corr-curve path.left").getAttribute("d") !== $(".corr-curve path.right").getAttribute("d"));
check("…the status says it's on", /^On/.test(text($(".corr-status"))), text($(".corr-status")));

// the level: equally loud by default (playback fine-tuning plan), then manual
const level = $('select[aria-label="Level"].corr-level');
check("level mode: equally loud by default, manual value disabled", level?.value === "matched" && $('input[aria-label="Headroom in dB"]').disabled, level?.value);
change(level, "manual");
change($('input[aria-label="Headroom in dB"]'), "-4");
check("manual level −4 dB: saved and shown", await until(async () => { const c = (await corr(second.id)); return c.correction?.headroom?.auto === false && c.correction?.headroom?.mode === "manual" && c.headroom_db === -4; }) && await until(() => /level -4\.0 dB/.test(text($(".corr-status")))), text($(".corr-status")));

// A/B
const sw = $('input[aria-label="Correction on"]');
sw.checked = false; sw.dispatchEvent(new w.Event("change", { bubbles: true }));
check("switched off: the bands stay, the chain is bypassed", await until(async () => { const c = await corr(second.id); return c.correction?.enabled === false && c.correction.peq.length === 1 && !c.active; }) && await until(() => /Off \(bypassed\)/.test(text($(".corr-status")))), text($(".corr-status")));
sw.checked = true; sw.dispatchEvent(new w.Event("change", { bubbles: true }));
await until(async () => (await corr(second.id)).active);

// the device list says so
await go("#/settings/devices"); await sleep(600);
const drow = [...$$(".device-row")].find((r) => r.dataset.output === second.id);
check("Settings → Speakers: \"correction on\" and the button marked", /correction on/.test(text(drow?.querySelector(".dmeta"))) && drow.querySelector(".corr-btn.on"), text(drow?.querySelector(".dmeta")));

// speaker setup (phase 2)
drow.querySelector(".corr-btn").click(); await sleep(700);
check("speaker setup: full range by default, a row per channel", $(".corr-role")?.value === "full" && $$(".corr-chan").length === 2 && !$('input[aria-label="Crossover frequency"]'));
change($('input[aria-label="Left distance"]'), "343.2");
check("a distance: saved, and the page says what it adds", await until(async () => { const c = await corr(second.id); return c.correction?.speakers?.channels?.[0]?.distance_cm === 343.2 && Math.abs(c.latency_ms - 10) < 0.01; }) && await until(() => /adds 10\.0 ms/.test(text($(".corr-status")))), text($(".corr-status")));
change($(".corr-role"), "sub");
check("a subwoofer: one channel, the crossover shown, saved", await until(async () => (await corr(second.id)).correction?.speakers?.role === "sub") && $$(".corr-chan").length === 1 && /Sub/.test(text($(".corr-chan"))) && !!$('input[aria-label="Crossover frequency"]'));
change($('select[aria-label="Crossover slope"]'), "2");
check("…LR2: the page says to invert the sub", await until(async () => (await corr(second.id)).correction?.speakers?.crossover?.order === 2) && /invert the sub/.test(text($(".corr-speakers"))));
let asked = "";
w.confirm = (msg) => { asked = msg; return false; };
[...$$(".corr-tone button")].find((b) => /Test signal/.test(text(b))).click(); await sleep(400);
const z = (await api("/zones")).find((zz) => zz.outputs.some((o) => o.id === second.id));
check("the test signal asks first (level, turn the amplifier down) and plays nothing when declined", /pink noise at -30 dBFS/.test(asked) && /amplifier down/.test(asked) && z.state !== "playing", asked);
check("…the level can't be set above −20 dBFS", $('input[aria-label="Test signal level"]').max === "-20");
w.confirm = () => true;

// convolution (phase 3): a filter uploaded through the API shows on the page
const wav = (() => {
  const frames = 512, data = frames * 4, b = new DataView(new ArrayBuffer(44 + data));
  const str = (o, s) => [...s].forEach((c, i) => b.setUint8(o + i, c.charCodeAt(0)));
  str(0, "RIFF"); b.setUint32(4, 36 + data, true); str(8, "WAVEfmt "); b.setUint32(16, 16, true);
  b.setUint16(20, 3, true); b.setUint16(22, 1, true); b.setUint32(24, 48000, true); b.setUint32(28, 192000, true);
  b.setUint16(32, 4, true); b.setUint16(34, 32, true); str(36, "data"); b.setUint32(40, data, true);
  b.setFloat32(44, 0.5, true);
  return new Uint8Array(b.buffer);
})();
const openFor = async () => { await go("#/settings/devices"); await sleep(300); [...$$(".device-row")].find((r) => r.dataset.output === second.id).querySelector(".corr-btn").click(); await sleep(700); };
await openFor();
check("convolution: nothing uploaded yet, an upload field", /Upload/.test(text($(".corr-fir"))) && !!$(".corr-fir-file"), text($(".corr-fir")));
const up = await nativeFetch(`${BASE}/api/outputs/${encodeURIComponent(second.id)}/correction/fir`, { method: "PUT", headers: { "x-filename": "room.wav" }, body: wav });
check("…a filter uploaded", up.status === 200, up.status);
await openFor();
check("…the page shows it: name, mono, taps, rate, peak; Replace", /room\.wav/.test(text($(".corr-fir-info"))) && /mono · 512 taps at 48 kHz/.test(text($(".corr-fir-info"))) && /peak -6\.0 dB/.test(text($(".corr-fir-info"))) && /Replace with/.test(text($(".corr-fir"))), text($(".corr-fir")));
const firSw = $('input[aria-label="Convolution on"]');
firSw.checked = false; firSw.dispatchEvent(new w.Event("change", { bubbles: true }));
check("…switched off from the page: kept", await until(async () => { const c = await corr(second.id); return c.correction?.fir?.enabled === false && c.correction.fir.name === "room.wav"; }));
[...$$(".corr-fir button")].find((b) => /Remove filter/.test(text(b))).click();
check("…Remove filter: gone, the upload field back", await until(async () => !(await corr(second.id)).correction?.fir) && await until(() => /Upload/.test(text($(".corr-fir")))));

// remove all
await openFor();
[...$$(".corr-head button")].find((b) => /Remove all/.test(text(b))).click();
check("Remove all: nothing left", await until(async () => (await corr(second.id)).correction === null) && await until(() => /No bands yet/.test(text($(".corr-bands")))));

check("no JS errors", errors.length === 0, errors.join(" | "));
console.log(JSON.stringify({ failures }));
process.exit(0);
