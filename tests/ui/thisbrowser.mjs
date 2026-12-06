// UI test "thisbrowsergui": Settings → This Browser with a fake (silent) AudioContext: switching
// on creates and selects the zone, the click banner, renaming, "This Browser" labels, switching
// off, and the Android app note.
import "./lib.mjs";
import { FakeAudioContext } from "./fakeaudio.mjs";

w.prompt = () => null;
w.confirm = () => true;
let ctx = null;
w.AudioContext = class extends FakeAudioContext { constructor() { super({ state: "suspended" }); ctx = this; } };
const nullZone = (await api("/zones")).find((z) => z.name === "Virtual Output 1");
w.localStorage.setItem("hearth.zone", nullZone.id);
await import(fileUrl(`${WEB}/app.js`));
await sleep(1000);

await go("#/settings/browser"); await sleep(400);
const tab = [...$$(".tabs a")].find((a) => text(a) === "This device");
check("settings page This device (the old address lands there)", !!tab && tab.classList.contains("active") && w.location.hash === "#/settings/device", w.location.hash);
let sw = $('input[aria-label="Use this browser as a speaker"]');
check("switch, off at first", sw && !sw.checked && text($(".settings-group")).includes("Off"));

sw.checked = true;
sw.dispatchEvent(new w.Event("change"));
let mine = null;
for (let i = 0; i < 40 && !mine; i++) { await sleep(150); mine = (await api("/outputs")).find((o) => o.kind === "browser"); }
check("switching on adds a browser output", !!mine, JSON.stringify(mine));
check("stored per browser", w.localStorage.getItem("hearth.endpoint.enabled") === "1" && /^web-[0-9a-f]{16}$/.test(w.localStorage.getItem("hearth.endpoint.id")));
await sleep(800);
check("its zone is selected", w.localStorage.getItem("hearth.zone") === mine?.zone_id, `${w.localStorage.getItem("hearth.zone")} vs ${mine?.zone_id}`);
check("player bar says This Browser", text($(".zone-btn .zn")) === "This Browser", text($(".zone-btn .zn")));
check("audio blocked: banner shown", !!$("#wep-banner"));
check("…and the settings say so", $("[data-wep-status]")?.dataset.wepStatus === "blocked");

$("#wep-banner").dispatchEvent(new w.MouseEvent("pointerdown", { bubbles: true }));
$("#wep-banner")?.click();
await sleep(500);
check("click → allowed, banner gone", ctx.state === "running" && !$("#wep-banner"));
const https = $(".wep-https a");
check("offers the secure address (HTTPS is on)", https && https.getAttribute("href") === "https://127.0.0.1:19445/#/settings/device", https?.getAttribute("href"));
check("status: ready", $("[data-wep-status]")?.dataset.wepStatus === "connected", $("[data-wep-status]")?.dataset.wepStatus);

// rename: others see the new name, this browser keeps calling it This Browser
const input = $('input[aria-label="Speaker name"]');
check("name field shows the default", input && input.placeholder === mine.name, input?.placeholder);
input.value = "Office laptop";
[...$$(".wep-name button")].find((b) => text(b) === "Save").click();
await sleep(800);
const z1 = (await api("/zones")).find((z) => z.id === mine.zone_id);
check("renamed on the server", z1?.name === "Office laptop", z1?.name);
check("still This Browser here", text($(".zone-btn .zn")) === "This Browser");
$(".zone-btn").click(); await sleep(200);
const first = $(".zone-panel .zp-zone");
check("zone panel: listed first, with the real name as subtitle", text(first?.querySelector(".zp-name")) === "This Browser" && text(first).includes("Office laptop"), text(first));
check("…with the laptop icon", first?.querySelector(".zone-icon use")?.getAttribute("href") === "#z-laptop");
w.document.querySelector(".backdrop")?.click(); await sleep(100);

// playing
const album = (await api("/albums")).find((a) => a.title === "Sync");
await nativeFetch(`${BASE}/api/zones/${mine.zone_id}/queue`, { method: "POST", headers: { "content-type": "application/json", ...authHeaders }, body: JSON.stringify({ album_id: album.id, mode: "replace" }) });
await sleep(2500);
check("status: playing", $("[data-wep-status]")?.dataset.wepStatus === "playing", $("[data-wep-status]")?.dataset.wepStatus);
check("audio scheduled on the fake sound card", ctx.sources.length > 5, ctx.sources.length);
await control2("stop");

// switching off
sw = $('input[aria-label="Use this browser as a speaker"]');
sw.checked = false;
sw.dispatchEvent(new w.Event("change"));
let gone = false;
for (let i = 0; i < 30 && !gone; i++) { await sleep(150); gone = !(await api("/outputs")).some((o) => o.kind === "browser"); }
check("switching off removes it", gone && w.localStorage.getItem("hearth.endpoint.enabled") === "0");

// inside the Android app the app's own speaker setting applies
w.HearthApp = { setSpeaker() {}, speakerEnabled: () => false, speakerStatus: () => "off" };
// (already on this tab: setting the same address redraws nothing, so go elsewhere and back)
await go("#/settings/appearance"); await go("#/settings/device");
const inApp = () => !$('input[aria-label="Use this browser as a speaker"]') && !!$('input[aria-label="Use this phone as a speaker"]');
for (let i = 0; i < 20 && !inApp(); i++) await sleep(100);
check("in the app: This device has the phone's settings instead of the browser's switch", inApp(), text($(".tab-body")).slice(0, 200));
delete w.HearthApp;

check("no JS errors", errors.length === 0, errors.join("\n"));
console.log(JSON.stringify({ failures }));
process.exit(0);
