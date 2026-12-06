// UI test "eqpresetsgui" (metadata plan phase 5): own EQ presets on the Equalizer page (save the
// current curve, use one, "Update" after a change) and in Settings → EQ presets (rename, delete,
// start one from a built-in). A null output only; nothing is audible.
import "./lib.mjs";

const call = (method, path, body) => nativeFetch(`${BASE}/api${path}`, { method, headers: { "content-type": "application/json", ...authHeaders }, body: body ? JSON.stringify(body) : undefined }).then(async (r) => { const t = await r.text(); try { return JSON.parse(t); } catch { return t; } });
await import(fileUrl(`${WEB}/app.js`));
await sleep(1200);
const until = async (cond, ms = 5000) => { for (let t = 0; t < ms; t += 50) { if (await cond()) return true; await sleep(50); } return !!(await cond()); };
const btnText = (sel, label) => [...$$(sel)].find((b) => text(b).trim().includes(label));
const out = (await call("GET", "/outputs"))[0];
const enc = encodeURIComponent(out.id);
const eqNow = async () => (await call("GET", `/outputs/${enc}/eq`)).eq;

await go(`#/eq/${enc}`); await sleep(900);
check("the Equalizer page offers 'Save as preset…' and 'Manage'", !!$(".eq-save-preset") && !!$('.eq-own a[href="#/settings/eqpresets"]'));
check("…without presets of your own, no stray text in that row", !/null|undefined/.test(text($(".eq-own"))), text($(".eq-own")));
check("built-in presets show their curves too", [...$$(".eq-builtin")].length === 7 && [...$$(".eq-builtin")].every((b) => b.querySelector("svg.eq-mini polyline")));
btnText(".eq-presets button", "Warm").click(); await sleep(600);
check("…the one in use is highlighted", await until(() => $(".eq-builtin.on")?.dataset.builtin === "Warm" && $$(".eq-builtin.on").length === 1));
w.prompt = () => "My warm room";
$(".eq-save-preset").click();
check("Save as preset: it appears among 'Yours', marked as in use", await until(() => !!$(".eq-own-preset.on") && text($(".eq-own-preset.on")).includes("My warm room")));
const presets = await call("GET", "/eq/presets");
check("…stored on the server with the current curve", presets.length === 1 && presets[0].name === "My warm room" && presets[0].eq.bands[0].kind === "low_shelf" && presets[0].eq.bands[0].gain_db === 3, presets);
check("…with a small picture of its curve", !!$(".eq-own-preset svg.eq-mini polyline"));

// another curve, then the own preset again
btnText(".eq-presets button", "Bright").click(); await sleep(700);
check("a built-in curve: the own preset isn't marked any more", !$(".eq-own-preset.on") && !$(".eq-update-preset"));
$(".eq-own-preset").click();
check("using the own preset puts its curve on the speaker", await until(async () => { const e = await eqNow(); return e && e.bands[0].kind === "low_shelf" && e.bands[0].gain_db === 3; }));
check("…marked again", await until(() => !!$(".eq-own-preset.on")));

// change it: "Update" appears and saves into the preset
const pre = $('input[aria-label="Preamp"]');
{ const l = $(".eq-auto select"); if (l) { l.value = "manual"; l.dispatchEvent(new w.Event("change", { bubbles: true })); } } // the level: preamp only
pre.value = "-4"; pre.dispatchEvent(new w.Event("input", { bubbles: true }));
check("after a change: 'Update “My warm room”' appears", await until(() => !!$(".eq-update-preset") && /Update “My warm room”/.test(text($(".eq-update-preset"))), 3000));
$(".eq-update-preset").click();
check("…pressing it saves the curve into the preset", await until(async () => (await call("GET", "/eq/presets"))[0].eq.preamp_db === -4));
check("…and it's marked as in use again", await until(() => !!$(".eq-own-preset.on") && !$(".eq-update-preset")));

// Settings → Playback → EQ presets (the old address lands there)
await go("#/settings/eqpresets"); await sleep(900);
check("Settings → Playback has the EQ presets, listing it with its curve", w.location.hash === "#/settings/playback" && !!$('nav.tabs a[href="#/settings/playback"].active') && !!$("#eq-presets") && $$(".eq-preset-row").length === 1 && !!$(".eq-preset-row svg.eq-mini"), w.location.hash);
const name = $(".eq-preset-row input.rename-input");
name.value = "Evening"; name.dispatchEvent(new w.KeyboardEvent("keydown", { key: "Enter" }));
check("renamed there", await until(async () => (await call("GET", "/eq/presets"))[0].name === "Evening"));
const sel = $('#eq-presets select[aria-label="Start from a built-in preset"]');
w.prompt = (_m, def) => def;
sel.value = "Loudness"; sel.dispatchEvent(new w.Event("change", { bubbles: true }));
check("a new preset from a built-in one (suggested name)", await until(async () => (await call("GET", "/eq/presets")).some((p) => p.name === "My loudness")) && await until(() => $$(".eq-preset-row").length === 2));
w.prompt = () => "Bass boost";
sel.value = "Flat"; sel.dispatchEvent(new w.Event("change", { bubbles: true }));
await sleep(500);
check("a built-in name is refused with a message", /built-in preset/.test(text($("#toast"))) && (await call("GET", "/eq/presets")).length === 2, text($("#toast")));
w.confirm = () => true;
const row = [...$$(".eq-preset-row")].find((r) => r.querySelector("input").value === "My loudness");
btnText(".eq-preset-row button", "Delete") && row.querySelector("button.danger").click();
check("deleted", await until(async () => (await call("GET", "/eq/presets")).length === 1) && await until(() => $$(".eq-preset-row").length === 1));

// another client's change shows here at once
await call("POST", "/eq/presets", { name: "From elsewhere", eq: { enabled: true, preamp_db: 0, auto_preamp: true, bands: [] } });
check("a preset made elsewhere appears without reloading", await until(() => [...$$(".eq-preset-row input")].some((i) => i.value === "From elsewhere")));

check("no JS errors", errors.length === 0, errors.join("\n"));
console.log(JSON.stringify({ failures }));
process.exit(0);
