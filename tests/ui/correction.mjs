// UI test "correctiongui" (room correction plan, part A, phase 1): Settings → Correction. The
// tab and its speaker picker; a speaker's button in Settings → Devices opens it for that
// speaker; adding a band, editing it and the channel are saved as they change; the curve has a
// line per channel; headroom by hand; switching correction off (A/B) keeps the bands; the
// device row says "correction on"; Remove all. Silent null outputs only.
import "./lib.mjs";

const until = async (cond, ms = 5000) => { for (let t = 0; t < ms; t += 50) { if (await cond()) return true; await sleep(50); } return !!(await cond()); };
const change = (el, v) => { el.value = v; el.dispatchEvent(new w.Event("change", { bubbles: true })); };
w.confirm = () => true;

await import(`${WEB}/app.js`);
await sleep(900);
const outs = await api("/outputs");
const second = outs.filter((o) => o.enabled)[1];
const corr = async (id) => (await api(`/outputs/${encodeURIComponent(id)}/correction`));

await go("#/settings/correction"); await sleep(500);
check("Settings → Correction: the tab, a speaker picker with every speaker", text($(".tabs a.active")) === "Correction" && $$(".corr-output option").length === outs.filter((o) => o.enabled).length, text($(".tabs a.active")));
check("…nothing set yet, no bands", /Nothing set yet/.test(text($(".corr-status"))) && /No bands yet/.test(text($(".corr-bands"))), text($(".corr-status")));

// from Settings → Devices, for a chosen speaker
await go("#/settings/devices"); await sleep(500);
const btn = [...$$(".device-row")].find((r) => r.dataset.output === second.id)?.querySelector(".corr-btn");
check("each speaker in Settings → Devices has a Correction button", !!btn && $$(".device-row .corr-btn").length >= 2);
btn.click(); await sleep(700);
check("…it opens Correction for that speaker", w.location.hash === "#/settings/correction" && $(".corr-output")?.value === second.id, $(".corr-output")?.value);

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

// manual headroom
const auto = $('input[aria-label="Automatic headroom"]');
auto.checked = false; auto.dispatchEvent(new w.Event("change", { bubbles: true }));
change($('input[aria-label="Headroom in dB"]'), "-4");
check("manual headroom −4 dB: saved and shown", await until(async () => { const c = (await corr(second.id)); return c.correction?.headroom?.auto === false && c.headroom_db === -4; }) && await until(() => /headroom -4\.0 dB/.test(text($(".corr-status")))), text($(".corr-status")));

// A/B
const sw = $('input[aria-label="Correction on"]');
sw.checked = false; sw.dispatchEvent(new w.Event("change", { bubbles: true }));
check("switched off: the bands stay, the chain is bypassed", await until(async () => { const c = await corr(second.id); return c.correction?.enabled === false && c.correction.peq.length === 1 && !c.active; }) && await until(() => /Off \(bypassed\)/.test(text($(".corr-status")))), text($(".corr-status")));
sw.checked = true; sw.dispatchEvent(new w.Event("change", { bubbles: true }));
await until(async () => (await corr(second.id)).active);

// the device list says so
await go("#/settings/devices"); await sleep(600);
const drow = [...$$(".device-row")].find((r) => r.dataset.output === second.id);
check("Settings → Devices: \"correction on\" and the button marked", /correction on/.test(text(drow?.querySelector(".dmeta"))) && drow.querySelector(".corr-btn.on"), text(drow?.querySelector(".dmeta")));

// remove all
drow.querySelector(".corr-btn").click(); await sleep(700);
[...$$(".corr-head button")].find((b) => /Remove all/.test(text(b))).click();
check("Remove all: nothing left", await until(async () => (await corr(second.id)).correction === null) && await until(() => /No bands yet/.test(text($(".corr-bands")))));

check("no JS errors", errors.length === 0, errors.join(" | "));
console.log(JSON.stringify({ failures }));
process.exit(0);
