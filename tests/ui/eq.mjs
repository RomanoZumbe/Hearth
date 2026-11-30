// UI test "eq" (run via tests/run.sh).
import "./lib.mjs";

const post = (p, b) => nativeFetch(BASE + "/api" + p, { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify(b) });
const mpd = (await api("/outputs")).find((o) => o.kind === "mpd");
const zone = (await api("/zones")).find((z) => z.outputs.some((o) => o.id === mpd.id));
await post(`/zones/${zone.id}/input`, { id: "local" });
w.localStorage.setItem("hearth.zone", zone.id);
await import(fileUrl(`${WEB}/app.js`));
await sleep(1500);
const enc = encodeURIComponent(mpd.id);
const eqNow = async () => (await api(`/outputs/${enc}/eq`)).eq;
await go(`#/eq/${enc}`); await sleep(800);
check("EQ page with zone chips", $$(".eq-chip").length === 2 && text($(".eq-chip.active")).includes("127.0.0.1"), $$(".eq-chip").map(text));
check("nav has EQ", !!$('#nav a[data-route="eq"].active'));
check("power on, 5 default bands", text($(".eq-power")) === "EQ on" && $$(".eq-band").length === 5);
check("canvas present", !!$("canvas.eq-canvas"));
// spectrum goes live
await sleep(2500);
check("spectrum live (idle hint hidden)", $(".eq-idle").style.opacity === "0", $(".eq-idle").style.opacity);
check("readout shows loudest ~1 kHz", /Loudest: (9\d\d Hz|1\.\d kHz)/.test(text($(".eq-readout"))), text($(".eq-readout")));
check("input meter moves", parseFloat($(".eq-meter-fill").style.height) > 30, $(".eq-meter-fill").style.height);
// preset
[...$$(".eq-presets button")].find((b) => text(b) === "Bass boost").click(); await sleep(700);
let e = await eqNow();
check("preset saved to server", e && e.bands[0].kind === "low_shelf" && e.bands[0].gain_db === 6, e && e.bands[0]);
check("status Saved", text($(".eq-status")) === "Saved", text($(".eq-status")));
// drag band 3 (1 kHz peak) using the default 800x320 geometry (jsdom has no layout)
const geom = { l: 40, r: 788, t: 12, b: 296 };
const X = (f) => geom.l + ((Math.log10(f) - Math.log10(20)) / 3) * (geom.r - geom.l);
const Y = (db) => geom.t + ((18 - db) / 36) * (geom.b - geom.t);
const cv = $("canvas.eq-canvas");
const fire = (type, x, y, extra = {}) => cv.dispatchEvent(new w.MouseEvent(type, { bubbles: true, clientX: x, clientY: y, ...extra }));
fire("pointerdown", X(1000), Y(0)); fire("pointermove", X(1500), Y(3)); fire("pointermove", X(2000), Y(6)); fire("pointerup", X(2000), Y(6));
await sleep(700);
e = await eqNow();
check("dragging moves band 3 to ~2 kHz / +6 dB", Math.abs(e.bands[2].freq - 2000) < 60 && e.bands[2].gain_db === 6, e.bands[2]);
check("band card follows", $$(".eq-band")[2].classList.contains("sel") && $$(".eq-band")[2].querySelector('input[aria-label="Freq"]').value == String(e.bands[2].freq));
const q0 = e.bands[2].q;
cv.dispatchEvent(new w.WheelEvent("wheel", { bubbles: true, cancelable: true, clientX: X(2000), clientY: Y(6), deltaY: -200 }));
await sleep(700);
e = await eqNow();
check("wheel narrows the band (higher Q)", e.bands[2].q > q0, [q0, e.bands[2].q]);
fire("dblclick", X(6000), Y(-4)); await sleep(700);
e = await eqNow();
check("double-click adds a band", e.bands.length === 6 && Math.abs(e.bands[5].gain_db + 4) < 0.6, e.bands.length);
$$(".eq-band")[5].querySelector('button[title="Remove band"]').click(); await sleep(700);
check("remove band", (await eqNow()).bands.length === 5);
// type change and numeric edit
const sel = $$(".eq-band")[1].querySelector("select"); sel.value = "high_pass"; sel.dispatchEvent(new w.Event("change", { bubbles: true })); await sleep(700);
e = await eqNow();
check("change band type to low cut", e.bands[1].kind === "high_pass" && !$$(".eq-band")[1].querySelector('input[aria-label="Gain"]'), e.bands[1]);
// bypass
$(".eq-power").click(); await sleep(700);
check("bypass", (await eqNow()).enabled === false && text($(".eq-power")) === "Bypassed");
w.document.dispatchEvent(new w.KeyboardEvent("keydown", { key: "b", bubbles: true })); await sleep(700);
check("B key turns it back on", (await eqNow()).enabled === true);
// device row badge
const o = (await api("/outputs")).find((x) => x.id === mpd.id);
check("output reports eq_active", o.eq_active === true);
// leave view: spectrum socket closes, page still fine
await go("#/albums"); await sleep(400);
check("left EQ view cleanly", !$("canvas.eq-canvas"));
await post(`/zones/${zone.id}/control`, { action: "stop" });
await nativeFetch(`${BASE}/api/outputs/${enc}/eq`, { method: "DELETE" });
console.log(errors.length ? "ERRORS:\n" + errors.join("\n") : "no JS errors");
console.log(JSON.stringify({ failures }));
process.exit(0);
