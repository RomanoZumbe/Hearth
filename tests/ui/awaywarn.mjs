// UI test "awaywarngui": inside the Android app, away from home (the app reaches Hearth through its own
// WireGuard connection, route "tunnel"). Picking a room at home, or starting music in one, first asks
// "You're not at home": Cancel (or Esc) changes nothing, "Play on this phone" plays there instead,
// "Play in <room>" goes ahead and holds for that room until the phone is home again. At home, and for
// the phone itself (its player, or its zone as a speaker), nothing asks. A fake Android bridge (HearthApp).
import "./lib.mjs";

const calls = [];
let mode = "phone", speakerOut = "";
let phone = { active: false };
let away = { configured: true, route: "direct", label: "Direct", detail: "At home", network: "Wi-Fi", mode: "auto", tunnel_up: false };
w.confirm = () => true;
w.HearthApp = {
  speakerEnabled: () => mode === "speaker", setSpeaker: () => {}, speakerStatus: () => "off", deviceName: () => "Pixel",
  speakerOutputId: () => speakerOut,
  captureEnabled: () => false, setCapture: () => {},
  playbackMode: () => mode, setPlaybackMode: (m) => { mode = m; },
  appVersion: () => "0.9.0", changeServer: () => {},
  zoneSelected: (id) => calls.push(["zoneSelected", id]),
  hasUserToken: () => false, setUserToken: () => {},
  phonePlay: (json, start) => {
    const queue = JSON.parse(json);
    calls.push(["phonePlay", queue, start]);
    phone = { active: true, playing: true, buffering: false, index: start, position_ms: 0, at: Date.now(), duration_ms: queue[start].duration_ms, ahead: 0, error: null, shuffle: false, repeat: "off",
      queue: queue.map((t) => ({ ...t, ready: true, offline: false })) };
  },
  phoneAdd: (json, next) => calls.push(["phoneAdd", JSON.parse(json), next]),
  phoneControl: (action) => calls.push(["phoneControl", action]),
  phoneState: () => JSON.stringify(phone),
  phoneSettings: () => JSON.stringify({ cache_mb: 1024, read_ahead: 3, wifi_only: true, cache_used: 0, offline_used: 0, token: false }),
  setPhoneSetting: () => {},
  offlineAdd: () => {}, offlineRemove: () => {}, offlineRemoveAll: () => {},
  offlineState: () => JSON.stringify({ items: [], downloading: { state: "idle" }, wifi_only: true }),
  showOffline: () => {},
  awayStatus: () => JSON.stringify(away),
  openAway: () => {},
};
const call = (method, path, body) => nativeFetch(`${BASE}/api${path}`, { method, headers: { "content-type": "application/json", ...authHeaders }, body: body ? JSON.stringify(body) : undefined }).then((r) => r.text()).then((t) => (t ? JSON.parse(t) : null));
const until = async (cond, ms = 5000) => { for (let t = 0; t < ms; t += 50) { if (await cond()) return true; await sleep(50); } return !!(await cond()); };
const btn = (label, root = w.document) => [...root.querySelectorAll("button")].find((b) => text(b).trim() === label || text(b).trim().startsWith(label));
const ask = () => $(".modal.away-warn");
const tunnel = () => { away = { ...away, route: "tunnel", label: "Through WireGuard", detail: "Through WireGuard", network: "mobile data", tunnel_up: true }; w.hearthAway(away); };
const home = () => { away = { ...away, route: "direct", label: "Direct", detail: "At home", network: "Wi-Fi", tunnel_up: false }; w.hearthAway(away); };
const panelPick = async (id) => {
  $(".zone-ctl button").click(); await sleep(300);
  $(`.zone-panel .zp-zone[data-zone="${id}"] .zp-main`).click(); await sleep(300);
};
const closePanel = async () => { w.document.body.click(); await sleep(100); };
const selected = () => w.localStorage.getItem("hearth.zone");
const roomQueue = async () => (await call("GET", "/zones")).find((z) => z.id === room.id).queue.length;
/// The album's own Play (not "Play on phone")
const play = () => [...$$(".album-actions button, button")].find((b) => text(b) === "Play");

await import(`${WEB}/app.js`);
await sleep(1000);
const album = (await call("GET", "/albums"))[0];
const tracks = (await call("GET", `/albums/${album.id}`)).tracks;
const room = (await call("GET", "/zones"))[0];

// at home: no question
await panelPick("phone"); await closePanel();
check("at home: the phone picked", selected() === "phone");
await panelPick(room.id);
check("…picking a room at home asks nothing", !ask() && selected() === room.id);
await closePanel();
await panelPick("phone"); await closePanel();

// away: picking a room asks
tunnel();
await panelPick(room.id);
check("away: picking a room asks first", !!ask() && /You're not at home/.test(text(ask())) && text(ask()).includes(room.name), text(ask()));
check("…nothing changed yet", selected() === "phone");
check("…three choices", !!btn("Cancel", ask()) && !!btn("Play on this phone", ask()) && !!btn(`Play in ${room.name}`, ask()));
btn("Cancel", ask()).click(); await sleep(200);
check("…Cancel: the phone stays picked", !ask() && selected() === "phone");
await closePanel();

await panelPick(room.id);
w.document.dispatchEvent(new w.KeyboardEvent("keydown", { key: "Escape", bubbles: true })); await sleep(200);
check("…Esc: the same", !ask() && selected() === "phone");
await closePanel();

await panelPick(room.id);
btn("Play on this phone", ask()).click(); await sleep(200);
check("…Play on this phone: the phone stays picked", !ask() && selected() === "phone");
await closePanel();

await panelPick(room.id);
btn(`Play in ${room.name}`, ask()).click(); await sleep(300);
check("…Play in the room: the room is picked", !ask() && selected() === room.id);
await closePanel();

await go(`#/album/${album.id}`); await sleep(900);
play().click();
check("…then the album's Play goes to the room without asking again", await until(async () => (await roomQueue()) === tracks.length) && !ask());

// home again forgets the answer; away again, a room picked from before asks when music starts there
home(); await sleep(50);
await call("POST", `/zones/${room.id}/queue`, { track_ids: [tracks[0].id], mode: "replace" });
check("home again: nothing asks", (play().click(), await sleep(400), !ask()) && await until(async () => (await roomQueue()) === tracks.length));
await call("POST", `/zones/${room.id}/queue`, { track_ids: [tracks[0].id], mode: "replace" });
await call("POST", `/zones/${room.id}/control`, { action: "stop" });
const queued = await roomQueue();
tunnel();
play().click(); await sleep(300);
check("away again, the room still picked: Play asks", !!ask() && text(ask()).includes(room.name));
btn("Cancel", ask()).click(); await sleep(400);
check("…Cancel: the room's queue is untouched", !ask() && (await roomQueue()) === queued);

play().click(); await sleep(300);
btn("Play on this phone", ask()).click();
check("…Play on this phone: the album plays on the phone instead", await until(() => calls.some((c) => c[0] === "phonePlay" && c[1].length === tracks.length)) && (await roomQueue()) === queued);
await sleep(300);
check("…and the phone is picked", selected() === "phone");

// the player bar's Play on a stopped room asks too; pausing never would
await panelPick(room.id);
btn(`Play in ${room.name}`, ask()).click(); await sleep(300); await closePanel();
home(); await sleep(50); tunnel();
$("#player button.play").click(); await sleep(300);
check("the player bar's Play on a stopped room asks", !!ask());
btn("Cancel", ask()).click(); await sleep(200);
check("…Cancel: still stopped", (await call("GET", "/zones")).find((z) => z.id === room.id).state !== "playing");

// speaker mode: the phone's own speaker zone never asks
mode = "speaker"; speakerOut = room.outputs[0].id;
await go(`#/album/${album.id}`); await sleep(900);
play().click(); await sleep(400);
check("speaker mode, the phone's own zone: no question", !ask() && await until(async () => (await roomQueue()) === tracks.length));
speakerOut = "ep:somebody-else";
await call("POST", `/zones/${room.id}/control`, { action: "stop" });
play().click(); await sleep(300);
check("…another room asks, without Play on this phone", !!ask() && !btn("Play on this phone", ask()));
btn("Cancel", ask()).click(); await sleep(200);

// "direct" but not at home: the phone's own VPN app (Android: "other network") or the server answering over mobile data
mode = "phone"; speakerOut = "";
await call("POST", `/zones/${room.id}/control`, { action: "stop" });
for (const network of ["mobile data", "other network"]) {
  away = { ...away, route: "direct", label: "Direct", detail: "Reachable directly", network, tunnel_up: false }; w.hearthAway(away);
  await panelPick("phone"); await closePanel();
  await panelPick(room.id);
  check(`direct over ${network}: picking a room asks too`, !!ask() && selected() === "phone");
  btn("Cancel", ask()).click(); await sleep(200); await closePanel();
}
home();
await panelPick(room.id);
check("…direct over Wi-Fi (at home): no question", !ask() && selected() === room.id);
await closePanel();

check("no JS errors", errors.length === 0, errors.join("\n"));
console.log(JSON.stringify({ failures }));
process.exit(0);
