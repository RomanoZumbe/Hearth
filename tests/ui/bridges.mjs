// UI test "bridgesgui": Settings → Speakers with this server and a (fake) bridge. This server's
// card with a mixer offers device/software volume; the bridge's section shows status, cards
// (on/off, rename, format, volume source) and inputs; renaming any output; the page follows
// changes live; an offline bridge can be forgotten.
import "./lib.mjs";
import { spawn } from "node:child_process";

w.confirm = () => true;
let promptAnswer = null;
w.prompt = () => promptAnswer;
const EP_PORT = process.env.HEARTH_EP_PORT || "19357";
const FAKE = new URL("../fakes/run_fake_bridge.py", import.meta.url).pathname;
const cfg = {
  id: "kitchen", name: "Kitchen", features: ["display", "brightness", "power", "update", "controls"], arch: "testarch",
  outputs: [{ dev: "virtual-1", name: "USB DAC", max_rate: 192000, volume_control: "card mixer “PCM”" }, { dev: "virtual-2", name: "HDMI", max_rate: 48000 }],
  inputs: [{ dev: "system", name: "System sound", kind: "system", rate: 48000, channels: 2, bits: 16 }, { dev: "line-in", name: "Line in", kind: "input", rate: 96000, channels: 2, bits: 24 }],
};
const fb = spawn("python3", [FAKE, EP_PORT, JSON.stringify(cfg)], { stdio: ["ignore", "pipe", "inherit"] });
await new Promise((r) => fb.stdout.once("data", r));

await import(fileUrl(`${WEB}/app.js`));
await sleep(1500);
const until = async (cond, ms = 5000) => { for (let t = 0; t < ms && !cond(); t += 50) await sleep(50); return cond(); };
const untilAsync = async (cond, ms = 5000) => { for (let t = 0; t < ms; t += 100) { if (await cond()) return true; await sleep(100); } return false; };
const out = async (id) => (await api("/outputs")).find((o) => o.id === id);
const bridge = async (id) => (await api("/bridges")).find((b) => b.id === id);
const sec = (id) => $(`.bridge[data-bridge="${id}"]`);
const card = (dev) => sec("kitchen")?.querySelector(`.device-row[data-dev="${dev}"]`);
const change = (el, v) => { el.value = v; el.dispatchEvent(new w.Event("change")); };

await go("#/settings/devices");
check("This server section", await until(() => !!sec("server")) && text(sec("server")).includes("This server"));
const srvRow = () => sec("server").querySelector('.device-row[data-output="local:virtual-1"]');
const vol = () => srvRow()?.querySelector("select.vol-source");
check("server card with a mixer: volume source offered, on the device", vol() && vol().value === "device" && text(vol()).includes("test mixer"), vol()?.outerHTML.slice(0, 200));
check("card without a mixer: no volume source", !sec("server").querySelector('.device-row[data-output="local:virtual-2"] select.vol-source'));
change(vol(), "software");
check("switch to software volume: saved", await untilAsync(async () => (await out("local:virtual-1")).device_volume === false));
check("…the page shows it after refreshing", await until(() => vol()?.value === "software"));
change(vol(), "device");
check("…and back to the device", await untilAsync(async () => (await out("local:virtual-1")).device_volume === true));

// ---- the bridge
check("bridge section: connected, named", await until(() => !!sec("kitchen")) && sec("kitchen").querySelector(".status-dot.on") && text(sec("kitchen").querySelector(".bridge-name")) === "Kitchen");
check("…its cards and inputs", await until(() => card("virtual-1") && card("virtual-2") && card("system") && card("line-in")));
check("…system sound on, audio input off", !card("system").classList.contains("off") && card("line-in").classList.contains("off"));
check("…card details: max rate", text(card("virtual-1")).includes("up to 192 kHz"));
const sw = (dev) => card(dev).querySelector('input[type="checkbox"]');
sw("virtual-2").checked = false; sw("virtual-2").dispatchEvent(new w.Event("change"));
check("card switched off: its output goes away", await untilAsync(async () => !(await out("br:kitchen:virtual-2"))));
check("…row shows it off", await until(() => card("virtual-2")?.classList.contains("off")));
promptAnswer = "Desk";
card("virtual-1").querySelector('button[title="Rename"]').click();
check("card renamed: output named after bridge and card", await untilAsync(async () => (await out("br:kitchen:virtual-1"))?.name === "Kitchen · Desk"));
check("…shown in the row with the card's own name", await until(() => text(card("virtual-1")?.querySelector(".dname")) === "Desk" && text(card("virtual-1")).includes("USB DAC")));
check("…and in the zone list", await untilAsync(async () => (await api("/zones")).some((z) => z.name === "Kitchen · Desk")));
const fmt = () => card("virtual-1").querySelector("select.fmt-select");
await until(() => !!fmt());
change(fmt(), "flac");
check("format FLAC: saved", await untilAsync(async () => (await bridge("kitchen")).outputs.find((o) => o.dev === "virtual-1").format === "flac"));
const bvol = () => card("virtual-1")?.querySelector("select.vol-source");
check("bridge card's volume source offered", await until(() => bvol()?.value === "device" && text(bvol()).includes("PCM")));
change(bvol(), "software");
check("…switched to software", await untilAsync(async () => (await bridge("kitchen")).outputs.find((o) => o.dev === "virtual-1").device_volume === false));
check("card without a control: no volume source", !card("virtual-2")?.querySelector("select.vol-source"));
sw("line-in").checked = true; sw("line-in").dispatchEvent(new w.Event("change"));
check("audio input switched on: a live input", await untilAsync(async () => (await api("/inputs")).some((i) => i.id === "bi:kitchen:line-in")));
promptAnswer = "Studio";
sec("kitchen").querySelector('.bridge-head button[title="Rename"]').click();
check("bridge renamed", await until(() => text(sec("kitchen")?.querySelector(".bridge-name")) === "Studio"));
check("…its outputs follow", await untilAsync(async () => (await out("br:kitchen:virtual-1"))?.name === "Studio · Desk"));

// ---- its screen and power (a bridge with the display, brightness and power features)
const disp = () => sec("kitchen")?.querySelector(`.device-row[data-display="kitchen"]`);
check("screen section for a bridge with a screen", await until(() => !!disp()) && text(sec("kitchen")).includes("Screen"));
const dsel = (label) => [...disp().querySelectorAll("select")].find((s) => s.getAttribute("aria-label").startsWith(label));
check("…shows its own zone by default, other speakers offered", dsel("Shows").value === "" && [...dsel("Shows").options].some((o) => o.value === "null-1"));
change(dsel("Rotation"), "270");
check("rotation saved", await untilAsync(async () => (await bridge("kitchen")).display.rotate === 270));
change(dsel("Off when idle"), "5");
check("idle time saved", await untilAsync(async () => (await bridge("kitchen")).display.sleep_minutes === 5));
change(dsel("Shows"), "null-1");
check("showing another speaker's zone", await untilAsync(async () => (await bridge("kitchen")).display.shown_output === "null-1"));
const range = () => disp().querySelector('input[type="range"]');
check("brightness slider (it has a backlight)", await until(() => !!range()));
range().value = "35"; range().dispatchEvent(new w.Event("input"));
check("brightness saved", await untilAsync(async () => (await bridge("kitchen")).display.brightness === 35));
change(dsel("View"), "vu");
check("a view of its own: saved", await untilAsync(async () => (await bridge("kitchen")).display.view === "vu"));
change(dsel("View"), "");
check("…back to the profile's", await untilAsync(async () => (await bridge("kitchen")).display.view === null));
const ap = () => disp().querySelector('.display-check input[type="checkbox"]');
check("appliance look: on by default", ap()?.checked === true);
ap().checked = false; ap().dispatchEvent(new w.Event("change"));
check("…switched off: saved", await untilAsync(async () => (await bridge("kitchen")).display.appliance === false));
ap().checked = true; ap().dispatchEvent(new w.Event("change"));
check("…on again", await untilAsync(async () => (await bridge("kitchen")).display.appliance === true));
const dsw = () => disp().querySelector('input[type="checkbox"]');
dsw().checked = false; dsw().dispatchEvent(new w.Event("change"));
check("screen switched off", await untilAsync(async () => (await bridge("kitchen")).display.on === false));
check("…row shows it off", await until(() => disp()?.classList.contains("off")));
const pbtn = (a) => sec("kitchen").querySelector(`button[data-power="${a}"]`);
check("restart and shut down buttons", !!pbtn("reboot") && !!pbtn("poweroff"));
pbtn("reboot").click();
check("…restart asked (after confirming)", await until(() => text($(".toast") || w.document.body).includes("restart")));
// ---- buttons, knob and remote
const ctl = () => sec("kitchen")?.querySelector(`.device-row[data-controls="kitchen"]`);
check("buttons and remote row, on, controlling the shown zone", await until(() => !!ctl()) && !ctl().classList.contains("off") && text(ctl()).includes("control"));
const csw = () => ctl().querySelector('input[type="checkbox"]');
csw().checked = false; csw().dispatchEvent(new w.Event("change"));
check("switched off: saved", await untilAsync(async () => (await bridge("kitchen")).controls.enabled === false));
check("…shown as ignored", await until(() => ctl()?.classList.contains("off") && text(ctl()).includes("ignored")));

// ---- the Display panel in Now Playing lists the bridge's screen
await go("#/now"); await sleep(800);
$(".np-view-btns .np-display-btn")?.click();
const dscreen = () => $('.popover.display-panel .dp-screen[data-screen="kitchen"]');
check("Display panel: the bridge's screen under Other screens", await until(() => !!dscreen()), text($(".popover.display-panel")));
const vsel = () => dscreen().querySelector("select");
vsel().value = "vu"; vsel().dispatchEvent(new w.Event("change"));
check("…its view set from there", await untilAsync(async () => (await bridge("kitchen")).display.view === "vu"));
vsel().value = ""; vsel().dispatchEvent(new w.Event("change"));
check("…and back to the profile's", await untilAsync(async () => (await bridge("kitchen")).display.view === null));
w.document.querySelector(".backdrop")?.click(); await sleep(150);
await go("#/settings/devices"); await sleep(800);

// ---- updates: the server has a build for its architecture (9.9.9-ui)
const upd = () => sec("kitchen")?.querySelector('button[data-update]');
check("update offered with the server's version", await until(() => !!upd()) && upd().dataset.update === "9.9.9-ui" && text(sec("kitchen")).includes("this server offers 9.9.9-ui"));
upd().click();
check("…asked: the bridge's status shows it", await until(() => !!sec("kitchen")?.querySelector('[data-update-state="requested"]')));
check("…and the button is gone meanwhile", !upd());
check("a bridge without those features has no screen section or power buttons", !sec("server").querySelector("[data-display]") && !sec("server").querySelector("[data-power]"));

// ---- toggling a switch keeps the place on the page
const viewEl = $("#view") || w.document.querySelector("main");
let emptied = 0;
const mo = new w.MutationObserver(() => { const b = $(".bridges-settings"); if (b && b.isConnected && !b.childElementCount) emptied++; });
mo.observe(viewEl, { childList: true, subtree: true });
viewEl.scrollTop = 900;
const hideRow = () => $('.device-row[data-output="null-1"]');
const hide = hideRow().querySelector('input[type="checkbox"]');
hide.checked = false; hide.dispatchEvent(new w.Event("change"));
check("toggle: the page re-renders", await until(() => hideRow()?.classList.contains("off")));
await sleep(600);
mo.disconnect();
check("…scrolled where it was", viewEl.scrollTop === 900, viewEl.scrollTop);
check("…the bridges section never went empty (no jump)", emptied === 0, emptied);
const show2 = hideRow().querySelector('input[type="checkbox"]');
show2.checked = true; show2.dispatchEvent(new w.Event("change"));
await until(() => !hideRow()?.classList.contains("off"));

// ---- renaming any output
const nullRow = () => $('.device-row[data-output="null-1"]');
promptAnswer = "Test speaker";
nullRow().querySelector('button[title="Rename"]').click();
check("output renamed everywhere", await untilAsync(async () => (await out("null-1"))?.name === "Test speaker"));
check("…row shows the new name and the device's own", await until(() => text(nullRow()?.querySelector(".dname")) === "Test speaker" && text(nullRow()).includes("Virtual Output 1")));
check("…its zone too", await untilAsync(async () => (await api("/zones")).some((z) => z.name === "Test speaker")));
promptAnswer = "";
nullRow().querySelector('button[title="Rename"]').click();
check("empty name: the device's own name again", await untilAsync(async () => (await out("null-1"))?.name === "Virtual Output 1"));

// ---- the bridge goes away: offline, then forget
fb.kill();
check("bridge offline: shown live", await until(() => sec("kitchen") && !sec("kitchen").querySelector(".status-dot.on") && text(sec("kitchen")).includes("offline"), 8000));
const forget = () => [...sec("kitchen").querySelectorAll("button")].find((b) => text(b) === "Forget");
check("…with a Forget button", !!forget());
forget().click();
check("forgotten: section gone", await until(() => !sec("kitchen"), 5000));

check("no JS errors", errors.length === 0, errors.join("\n"));
console.log(JSON.stringify({ failures }));
process.exit(0);
