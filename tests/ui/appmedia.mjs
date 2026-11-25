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
};
await import(`${WEB}/app.js`);
await sleep(1000);
await go("#/settings/app"); await sleep(700);
const row = () => $(".media-info-row");
check("the App tab has 'Show what this phone plays'", !!row() && /Show what this phone plays/.test(text(row())));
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
check("no JS errors", errors.length === 0, errors.join("\n"));
console.log(JSON.stringify({ failures }));
process.exit(0);
