// UI test "spotifygui" (Spotify Connect plan, phase 3): Settings → Streaming and radio → Spotify's
// speakers. Logged in to the fake Spotify; a fake browser instead of Chromium (tests/run.sh
// spotify_server). The speakers listed with default names; one picked and renamed, saved, its
// state followed until it is in the Spotify app; its input on the Inputs page without a record
// button. Then the real player page (web/spotify/player.js) with a stand-in for Spotify's SDK:
// it gets the token over the socket, and Hearth takes its "ready".
import "./lib.mjs";
import { readFileSync } from "node:fs";

const jsend = (p, b, method = "POST") => nativeFetch(`${BASE}/api${p}`, { method, headers: { "content-type": "application/json", ...authHeaders }, body: JSON.stringify(b) });
await jsend("/spotify", { client_id: "testclient" }, "PUT");
{
  const r1 = await nativeFetch(`${BASE}/api/spotify/login?origin=${encodeURIComponent(BASE)}`, { redirect: "manual", headers: authHeaders });
  const r2 = await nativeFetch(r1.headers.get("location"), { redirect: "manual" });
  await nativeFetch(r2.headers.get("location"), { redirect: "manual" });
}
const until = async (cond, ms = 10000) => { for (let t = 0; t < ms; t += 100) { if (await cond()) return true; await sleep(100); } return !!(await cond()); };

await import(fileUrl(`${WEB}/app.js`));
await sleep(1200);
await go("#/settings/streaming"); await sleep(1200);
const rows = () => $$("#spotify-settings .sp-dev");
check("the speakers, none in Spotify yet, each with a name to use there", rows().length === 2 && rows().every((r) => !r.querySelector("input[type=checkbox]").checked)
  && rows().some((r) => r.querySelector("input:not([type])").value === "Hearth – Virtual Output 1"), rows().map((r) => text(r)).join(" | "));
check("…and how much each one costs", /150–250 MB/.test(text($("#spotify-settings .sp-devices"))));
const row = rows().find((r) => r.dataset.output === "null-1");
row.querySelector("input[type=checkbox]").checked = true;
row.querySelector("input:not([type])").value = "Hearth – Kitchen";
[...$$("#spotify-settings .sp-devices button")].find((b) => text(b) === "Save devices").click();
check("saved: one device, with its name", await until(async () => { const d = (await api("/spotify")).devices; return d.length === 1 && d[0].name === "Hearth – Kitchen" && d[0].output === "null-1"; }));
const state = () => text($('#spotify-settings .sp-dev-state[data-output="null-1"]'));
check("…its state follows until it is in the Spotify app", await until(() => state() === "In the Spotify app"), state());
const dev = (await api("/spotify")).devices[0];

// ---- its input: listened to, never recorded
await go("#/inputs"); await sleep(1200);
const slot = $(`[data-rec-input="spotify:${dev.id}"]`);
check("the Inputs page lists the device's input", text($(".view")).includes("Spotify (Hearth – Kitchen)"), text($(".view")).slice(0, 300));
check("…without a record button", !slot || !slot.querySelector(".rec-btn"));

// ---- the player page itself, with a stand-in for the SDK
const start = readFileSync(process.env.BLOG, "utf8").trim().split("\n").map((l) => JSON.parse(l)).filter((e) => e.event === "start").pop();
const page = new URL(start.url);
w.history.replaceState(null, "", `${page.pathname}${page.search}`);
w.document.body.append(Object.assign(w.document.createElement("div"), { id: "state" }));
let made = null;
globalThis.Spotify = {
  Player: class {
    constructor(o) { this.o = o; this.l = {}; made = this; }
    addListener(k, f) { this.l[k] = f; }
    connect() { this.o.getOAuthToken((t) => { this.token = t; this.l.ready({ device_id: "jsdom-device" }); }); return Promise.resolve(true); }
  },
};
await import(fileUrl(`${WEB}/spotify/player.js`));
check("the page makes the SDK player with the device's name", await until(() => made?.o?.name === "Hearth – Kitchen"), made?.o?.name);
check("…gets the account's token from Hearth", await until(() => made?.token?.startsWith("UTOKEN-")), made?.token);
check("…and Hearth takes its ready (Spotify's id for the device)", await until(async () => (await api("/spotify")).devices[0].spotify_id === "jsdom-device"), JSON.stringify((await api("/spotify")).devices[0]));
made.l.account_error({ message: "Premium required" });
check("an SDK error shows on the device", await until(async () => /Premium/.test((await api("/spotify")).devices[0].error || "")), JSON.stringify((await api("/spotify")).devices[0]));

check("no JS errors", errors.length === 0, errors.join(" | "));
console.log(JSON.stringify({ failures }));
process.exit(0);
