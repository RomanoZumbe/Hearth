// UI test "roomcorrectiongui" (room correction plan, part B): the room correction plugin's web
// part. The plugin is approved and on; "this browser's microphone" is a simulated room (the
// sweep through a delay and a reflection, made here from the plugin's own sweep), so nothing is
// recorded and the virtual speaker plays silently. The core Correction page gets a "Measure…"
// button that opens the plugin's tab on that speaker; the level must be confirmed; a measurement
// lands in the list and its chart; a correction is fitted (chart with the predicted curve, the
// bands) and applied to the speaker; Equalizer APO text is imported.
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

const p = (await call("/plugins")).json.plugins.find((x) => x.id === "roomcorrection");
await call("/plugins/roomcorrection", "PUT", { approve: p.permissions.map((x) => x.id), enabled: true });
await until(async () => (await call("/plugins/roomcorrection/r/info")).status === 200, 15000);

// the simulated room: 0.6 s of silence, then the sweep at 0.5 and its reflection 4 ms later
let micCalls = 0;
globalThis.__hearthRoomMic = async (seconds) => {
  micCalls++;
  const sw = (await call("/plugins/roomcorrection/r/sweep")).json;
  const bin = Buffer.from(sw.samples, "base64");
  const sweep = new Float32Array(bin.length / 2);
  for (let i = 0; i < sweep.length; i++) sweep[i] = bin.readInt16LE(2 * i) / 32768;
  const out = new Float32Array(Math.round(seconds * 48000));
  for (const [d, g] of [[0, 0.5], [192, 0.25]]) {
    const base = 28800 + d;
    for (let i = 0; i < sweep.length && base + i < out.length; i++) out[base + i] += sweep[i] * g;
  }
  return out;
};

await import(fileUrl(`${WEB}/app.js`));
await sleep(1500);
const out = (await call("/outputs")).json.find((o) => o.kind === "null");

// ---- the core Correction page: "Measure…" from the plugin
await go("#/settings/correction"); await sleep(1200);
const measureBtn = () => $('[data-action="rc-measure"]');
check("the Correction page has the plugin's Measure button", !!measureBtn(), text($(".corr-pick")));
measureBtn()?.click();
check("…it opens the plugin's tab on that speaker", await until(() => w.location.hash === "#/settings/p-roomcorrection-main" && $(".rc-output")?.value === out.id), w.location.hash);
check("the tab: speaker, channel, microphone, level, positions, calibration, target, import", ["rc-channel", "rc-mic", "rc-level", "rc-position", "rc-cal-file", "rc-target", "rc-import-text"].every((c) => $(`.${c}`)), $$("select, input").map((e) => e.className).join(","));
check("…no measurements yet", await until(() => /No measurements/.test(text($(".rc-list")))), text($(".rc-list")));
await sleep(800);
check("…a speaker that isn't a Sonos stereo pair: no \"Match left and right\"", !$(".rc-match h3") && !$('[data-action="rc-match"]'), text($(".rc-match")));

// ---- measuring
$('[data-action="rc-start"]').click(); await sleep(400);
check("not without confirming the level", /Confirm the level/.test(text($(".rc-status"))) && micCalls === 0, text($(".rc-status")));
$(".rc-level").value = "-10";
$(".rc-confirm").checked = true;
$('[data-action="rc-start"]').click();
check("measured: the delay and the noise are reported", await until(() => /Measured position 1/.test(text($(".rc-status"))), 40000), text($(".rc-status")));
check("…the direct sound's delay: the simulated mic's 0.6 s", /after 60\d\.\d ms/.test(text($(".rc-status"))), text($(".rc-status")));
check("…the next position is suggested; the confirmation must be given again", await until(() => $(".rc-position").value === "2" && !$(".rc-confirm").checked), [$(".rc-position").value, $(".rc-confirm").checked]);
check("…it's in the list, with its curve", await until(() => $$(".rc-row").length === 1 && !!$(".rc-curves path[data-curve]")), $$(".rc-row").length);
const played = (await call(`/zones/${out.zone_id}`)).json;
check("…the sweep went to the speaker's zone", played.now_playing?.title === "Measuring sweep" || played.state !== "playing", played.now_playing);
await call(`/zones/${out.zone_id}/control`, "POST", { action: "stop" });

// ---- fitting and applying
$(".rc-flo").value = "100"; $(".rc-fhi").value = "5000";
$('[data-action="rc-fit"]').click();
check("a correction is fitted: measured, target and predicted curves", await until(() => !!$('.rc-fit path[data-curve="predicted"]') && !!$('.rc-fit path[data-curve="target"]'), 15000), text($(".rc-fit")));
check("…its bands are listed, with the error before and after", $$(".rc-bands tr[data-band]").length > 0 && /before, [\d.]+ dB with these/.test(text($(".rc-error"))), text($(".rc-error")));
$('[data-action="rc-apply"]').click();
const applied = await until(async () => ((await call(`/outputs/${encodeURIComponent(out.id)}/correction`)).json.correction?.peq || []).length > 0, 8000);
const corr = (await call(`/outputs/${encodeURIComponent(out.id)}/correction`)).json.correction;
check("…applied to the speaker: its left channel, measured", applied && corr.peq.every((b) => b.channel === "left") && corr.source === "measured", corr);

// ---- importing
$(".rc-import-text").value = "Preamp: -3 dB\nFilter 1: ON PK Fc 63 Hz Gain -5 dB Q 4\nFilter 2: ON HS Fc 8000 Hz Gain -2 dB\n";
$(".rc-import-text").dispatchEvent(new w.Event("change", { bubbles: true }));
check("Equalizer APO text is read and shown", await until(() => /2 filters, preamp -3 dB/.test(text($(".rc-import-summary")))), text($(".rc-import")));
$(".rc-import-text").value = "nothing here";
$(".rc-import-text").dispatchEvent(new w.Event("change", { bubbles: true }));
check("…text without filters says so", await until(() => /no filters found/.test(text($(".rc-import-error")))), text($(".rc-import")));

// ---- inside the Android app: the app records (its page is plain HTTP, no getUserMedia)
const roomMic = globalThis.__hearthRoomMic;
delete globalThis.__hearthRoomMic;
const appCalls = [];
w.HearthApp = {
  canRecord: () => true,
  record: (seconds, id) => {
    appCalls.push({ seconds, id });
    roomMic(seconds).then((out) => {
      const b = Buffer.alloc(out.length * 2);
      for (let i = 0; i < out.length; i++) b.writeInt16LE(Math.max(-32768, Math.min(32767, Math.round(out[i] * 32767))), 2 * i);
      w.hearthRecording(id, JSON.stringify({ rate: 48000, samples: b.toString("base64") }));
    });
  },
};
await go("#/settings/correction"); await sleep(600);
await go("#/settings/p-roomcorrection-main"); await sleep(1500);
check("in the app: the microphone is the phone's, through the app", /This phone's microphone \(the Hearth app\)/.test(text($(".rc-mic"))), text($(".rc-mic")));
$(".rc-level").value = "-30";
$(".rc-confirm").checked = true;
$('[data-action="rc-start"]').click();
check("…a measurement recorded by the app", await until(() => /Measured position/.test(text($(".rc-status"))), 40000) && appCalls.length === 1 && /^rec-\d+-\d+$/.test(appCalls[0].id), text($(".rc-status")) + " " + JSON.stringify(appCalls));
check("…for as long as the page asks (the sweep, 4 s and 2 s)", Math.abs(appCalls[0]?.seconds - (8 + 4 + 2)) < 0.01, appCalls[0]);
w.HearthApp.record = (seconds, id) => { appCalls.push({ seconds, id }); setTimeout(() => w.hearthRecording(id, JSON.stringify({ error: "microphone permission denied" })), 50); };
await until(() => !$('[data-action="rc-start"]').disabled, 10000);
await call(`/zones/${out.zone_id}/control`, "POST", { action: "stop" });
$(".rc-confirm").checked = true;
$('[data-action="rc-start"]').click();
check("…the app's refusal is shown", await until(() => /the app's microphone: microphone permission denied/.test(text($(".rc-status"))), 8000), text($(".rc-status")));
delete w.HearthApp;
globalThis.__hearthRoomMic = roomMic;

check("no JS errors", errors.length === 0, errors.join(" | "));
console.log(JSON.stringify({ failures }));
process.exit(0);
