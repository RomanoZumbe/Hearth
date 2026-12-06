// UI test "appmediagui" (recognition plan phase 2): in the Android app's App tab, "Show what this
// phone plays" with its switch and the notification-access state; "Allow…" opens Android's
// settings, and the state follows when the page comes back. A fake Android bridge (HearthApp).
import "./lib.mjs";

const calls = [];
let allowed = false, enabled = true;
w.HearthApp = {
  speakerEnabled: () => false, setSpeaker: () => {}, speakerStatus: () => "off", deviceName: () => "Pixel", captureEnabled: () => true, setCapture: () => {},
  appVersion: () => "0.8.0", changeServer: () => {},
  mediaInfoEnabled: () => enabled, setMediaInfo: (on) => { calls.push(["setMediaInfo", on]); enabled = on; },
  mediaInfoAllowed: () => allowed, allowMediaInfo: () => calls.push(["allowMediaInfo"]),
  // the app answers a manual update check through window.hearthUpdateResult
  checkForUpdates: () => { calls.push(["checkForUpdates"]); setTimeout(() => w.hearthUpdateResult(nextUpdate), 100); },
};
let nextUpdate = { state: "current", version: "0.9.0" };
await import(fileUrl(`${WEB}/app.js`));
await sleep(1000);
await go("#/settings/app"); await sleep(700);
const row = () => $(".media-info-row");
check("the App tab (now This device, the old address lands there) has 'Show what this phone plays'", w.location.hash === "#/settings/device" && !!row() && /Show what this phone plays/.test(text(row())), w.location.hash);
check("…switched on by default", row().querySelector('input[type="checkbox"]').checked);
check("…says notification access is needed, with Allow…", /Needs notification access/.test(text(row().querySelector(".media-info-state"))) && !row().querySelector("button").hidden);
row().querySelector("button").click();
check("Allow… opens Android's settings", calls.some((c) => c[0] === "allowMediaInfo"));
allowed = true;
Object.defineProperty(w.document, "hidden", { value: false, configurable: true });
w.document.dispatchEvent(new w.Event("visibilitychange"));
check("back from the settings: allowed, no button", /allowed/.test(text(row().querySelector(".media-info-state"))) && row().querySelector("button").hidden);
const sw = row().querySelector('input[type="checkbox"]');
sw.checked = false; sw.dispatchEvent(new w.Event("change"));
check("the switch turns it off in the app", calls.some((c) => c[0] === "setMediaInfo" && c[1] === false));
// the app's version and "Check for updates"
const ver = () => $(".app-version");
check("App version with a Check for updates button", /0\.8\.0/.test(text(ver())) && !!ver().querySelector('[data-action="check-update"]'));
ver().querySelector('[data-action="check-update"]').click();
check("…checking: asks the app at once, says so", calls.some((c) => c[0] === "checkForUpdates") && text(ver().querySelector(".app-update-state")) === "Checking…" && ver().querySelector("button").disabled);
await sleep(300);
check("…the app's answer: up to date", /Up to date \(0\.9\.0 is the newest\)/.test(text(ver().querySelector(".app-update-state"))) && !ver().querySelector("button").disabled, text(ver()));
nextUpdate = { state: "available", version: "1.0.0" };
ver().querySelector("button").click(); await sleep(300);
check("…or a new version", /Version 1\.0\.0 is available/.test(text(ver().querySelector(".app-update-state"))));
nextUpdate = { state: "failed", version: "" };
ver().querySelector("button").click(); await sleep(300);
check("…or that the server couldn't be reached", /Couldn't reach the server/.test(text(ver().querySelector(".app-update-state"))));
check("no JS errors", errors.length === 0, errors.join("\n"));
console.log(JSON.stringify({ failures }));
process.exit(0);
