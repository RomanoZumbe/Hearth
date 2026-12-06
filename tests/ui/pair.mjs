// UI test "pair" (run via tests/run.sh).
import "./lib.mjs";

await import(fileUrl(`${WEB}/app.js`));
await sleep(1000);

w.confirm = () => true;
const untilAsync = async (cond, ms = 5000) => { for (let t = 0; t < ms; t += 100) { if (await cond()) return true; await sleep(100); } return false; };
const L = "upnp:RINCON_FAKEA01400", R = "upnp:RINCON_FAKEB01400";
await go("#/settings/sonos");
await sleep(1200);
const box = $("#sonos-pairs");
check("sonos section", !!box && text(box).includes("Sonos stereo pairs"), text(box).slice(0, 80));
const createBtn = [...box.querySelectorAll("button")].find((b) => text(b).includes("Create stereo pair"));
check("create button enabled", createBtn && !createBtn.disabled);
createBtn.click();
await sleep(100);
const [selL, selR] = $$(".popover select");
check("picker has two selects", !!selL && !!selR);
const fakeOpts = [...selL.options].filter((o) => o.value.includes("FAKE")).map((o) => o.value);
check("fake speakers offered", fakeOpts.includes(L) && fakeOpts.includes(R), fakeOpts.join(","));
selL.value = L; selL.dispatchEvent(new w.Event("change"));
selR.value = L; selR.dispatchEvent(new w.Event("change"));
const goBtn = [...$$(".popover button")].find((b) => text(b) === "Create pair");
check("same speaker blocked", goBtn.disabled && text($(".popover")).includes("two different"));
selR.value = R; selR.dispatchEvent(new w.Event("change"));
check("valid choice enabled", !goBtn.disabled);
if (!(selL.value.includes("FAKE") && selR.value.includes("FAKE"))) { console.log("ABORT: non-fake selection"); process.exit(2); }
goBtn.click();
await sleep(9000);
let hh = await api("/sonos/household");
check("pair created via UI", hh.pairs.some((p) => p.left === "RINCON_FAKEA01400" && p.right === "RINCON_FAKEB01400"));
check("right speaker zone gone", !(await api("/zones")).some((z) => z.outputs.some((o) => o.id === R)));
const box2 = $("#sonos-pairs");
check("pair listed in UI", text(box2).includes("Left: Fake Living") , text(box2).slice(0, 160));
// each speaker's level under the pair's volume (Sonos channel volumes LF/RF)
const lv = () => $("#sonos-pairs .pair-levels");
check("speaker levels under the pair: both at 100 %", !!lv() && lv().querySelector('[data-side="left"]').value === "100" && lv().querySelector('[data-side="right"]').value === "100" && (await api("/sonos/household")).pairs[0]?.levels?.left === 100, lv() && text(lv()));
check("…without the Room correction plugin: how to set them by measuring", /switch on the Room correction plugin/.test(text(lv().querySelector(".pair-level-measure"))), text(lv()));
const volBefore = (await api("/zones")).flatMap((z) => z.outputs).find((o) => o.id === L)?.volume;
const sl = lv().querySelector('[data-side="left"]');
sl.value = "70"; sl.dispatchEvent(new w.Event("input")); sl.dispatchEvent(new w.Event("change"));
check("…the left one turned down to 70 %: saved on the speaker", await untilAsync(async () => { const p = (await api("/sonos/household")).pairs[0]; return p?.levels?.left === 70 && p.levels.right === 100; }, 6000), JSON.stringify((await api("/sonos/household")).pairs[0]?.levels));
check("…the page says which side plays quieter", /left speaker plays quieter/.test(text(lv())), text(lv()));
check("…the pair's own volume is unchanged", (await api("/zones")).flatMap((z) => z.outputs).find((o) => o.id === L)?.volume === volBefore);
const even = lv().querySelector('[data-action="even"]');
check("…'Both 100 %' shows while they differ", !!even && !even.hidden);
even.click();
check("…and resets both", await untilAsync(async () => { const p = (await api("/sonos/household")).pairs[0]; return p?.levels?.left === 100 && p.levels.right === 100; }, 6000) && even.hidden);
const sepBtn = [...box2.querySelectorAll("button")].find((b) => text(b).includes("Separate"));
check("separate button", !!sepBtn);
sepBtn.click();
await sleep(10000);
hh = await api("/sonos/household");
check("pair separated via UI", hh.pairs.length === 0 || !hh.pairs.some((p) => p.left === "RINCON_FAKEA01400"));
check("right speaker zone back", (await api("/zones")).some((z) => z.outputs.some((o) => o.id === R)));

check("no runtime errors", errors.length === 0, errors.join(" | "));
console.log(failures ? `\n${failures} FAILED` : "\nALL PASSED");
process.exit(failures ? 1 : 0);
