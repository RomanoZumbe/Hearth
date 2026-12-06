// UI test "inputsgui": this server's audio inputs (virtual devices from HEARTH_FAKE_DEVICES).
// Settings → Speakers lists them switched off, with their format; switching one on makes it a
// live input under Radio with a microphone icon and its quality; a recording dot shows while a
// zone plays it and goes away after; rename; changes made elsewhere arrive live.
import "./lib.mjs";

w.confirm = () => true;
let promptAnswer = null;
w.prompt = () => promptAnswer;

await import(fileUrl(`${WEB}/app.js`));
await sleep(1200);
const until = async (cond, ms = 4000) => { for (let t = 0; t < ms && !cond(); t += 50) await sleep(50); return cond(); };
const untilAsync = async (cond, ms = 4000) => { for (let t = 0; t < ms; t += 100) { if (await cond()) return true; await sleep(100); } return false; };
const post = (p, body) => nativeFetch(`${BASE}/api${p}`, { method: "POST", headers: { "content-type": "application/json", ...authHeaders }, body: JSON.stringify(body) });
const row = (id) => $(`.input-settings .device-row[data-input="${id}"]`);
const liveRow = (id) => $(`.live-inputs li[data-input="${id}"]`);

await go("#/settings/devices");
check("Audio inputs group in Settings → Speakers", await until(() => !!row("in:virtual-in-1")), text($(".tab-body")).slice(0, 200));
check("…switched off at first", !row("in:virtual-in-1").querySelector('input[type="checkbox"]').checked && row("in:virtual-in-1").classList.contains("off"));
check("…with the native format", text(row("in:virtual-in-1")).includes("96 kHz · 24-bit"), text(row("in:virtual-in-1")));
check("…and a mono mic", text(row("in:virtual-in-2")).includes("48 kHz · 16-bit · mono"), text(row("in:virtual-in-2")));
check("…microphone icon", row("in:virtual-in-1").querySelector("use")?.getAttribute("href") === "#i-mic");
check("feedback hint shown", text($(".bridges-settings")).includes("feed back"));
check("sound cards from the fake list too", $$(".device-row .dname").some((d) => text(d) === "Fake DAC"));

const sw = row("in:virtual-in-1").querySelector('input[type="checkbox"]');
sw.checked = true; sw.dispatchEvent(new w.Event("change"));
check("switching on: saved on the server", await untilAsync(async () => (await api("/inputs")).some((x) => x.id === "in:virtual-in-1")));
check("…row shows it on", await until(() => row("in:virtual-in-1") && !row("in:virtual-in-1").classList.contains("off")));

promptAnswer = "Turntable";
row("in:virtual-in-1").querySelector('button[title="Rename"]').click();
check("rename", await until(() => text(row("in:virtual-in-1")?.querySelector(".dname")) === "Turntable"));
check("…the device's own name stays visible", text(row("in:virtual-in-1")).includes("Fake line in"));

// the Inputs view
await go("#/inputs"); await sleep(600);
const li = () => liveRow("in:virtual-in-1");
check("live input in the Inputs view", !!li() && text(li().querySelector(".sn")) === "Turntable", text($(".live-inputs")));
check("…with quality and microphone icon", text(li()).includes("96 kHz · 24-bit") && li().querySelector("use")?.getAttribute("href") === "#i-mic", text(li()));
check("an input that's off isn't offered", !liveRow("in:virtual-in-2"));
check("…no recording dot yet", !li().querySelector(".rec-dot"));

const zones = await api("/zones");
const nullZone = zones.find((z) => z.outputs.some((o) => o.kind === "null"));
await post(`/zones/${nullZone.id}/input`, { id: "in:virtual-in-1" });
check("recording dot while a zone plays it (live update)", await until(() => !!li()?.querySelector(".rec-dot"), 5000));
check("…and how many zones", text(li()).includes("playing in 1 zone"), text(li()));
await post(`/zones/${nullZone.id}/control`, { action: "stop" });
check("dot gone after stop", await until(() => li() && !li().querySelector(".rec-dot"), 6000));

// Radio: only internet radio now, with a way to the inputs
await go("#/radio"); await sleep(800);
check("Radio: no input list, a link to Inputs", !$(".live-inputs") && $(".inputs-link")?.getAttribute("href") === "#/inputs" && !$(".inputs-link").hidden);
check("…the nav has Inputs right after Radio", $('#nav a[data-route="radio"]')?.nextElementSibling?.dataset.route === "inputs");
await go("#/inputs"); await sleep(600);

// another device switches an input on: the list here follows
await post("/inputs/in:virtual-in-2/enabled", { enabled: true });
check("input switched on elsewhere appears", await until(() => !!liveRow("in:virtual-in-2"), 5000));
await go("#/settings/devices");
await until(() => !!row("in:virtual-in-2"));
await post("/inputs/in:virtual-in-2/enabled", { enabled: false });
check("settings page follows changes made elsewhere", await until(() => row("in:virtual-in-2")?.classList.contains("off"), 5000));

check("no JS errors", errors.length === 0, errors.join("\n"));
console.log(JSON.stringify({ failures }));
process.exit(0);
