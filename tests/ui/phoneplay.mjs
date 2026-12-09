// UI test "phoneplaygui" (offline plan, phase 4): inside the Android app with its own player.
// An album's page has "Play on phone" (its tracks, resolved by the server, go to the app) and
// "Keep offline" (the resolved album goes to the app, the button follows the download); the
// phone's player above the player bar with what plays, how much is loaded ahead, and its
// controls; a playlist's page has both too; the App page has the phone player's and the offline
// music's settings with the kept items. A fake Android bridge (HearthApp) with the app's state.
import "./lib.mjs";

const calls = [];
let phone = { active: false };
let offline = { items: [], downloading: { state: "idle" }, wifi_only: true };
let settings = { cache_mb: 1024, read_ahead: 3, wifi_only: true, cache_used: 50 << 20, offline_used: 0, token: false };
w.HearthApp = {
  speakerEnabled: () => false, setSpeaker: () => {}, speakerStatus: () => "off", deviceName: () => "Pixel", captureEnabled: () => false, setCapture: () => {},
  appVersion: () => "0.9.0", changeServer: () => {},
  hasUserToken: () => false, setUserToken: (t) => calls.push(["setUserToken", t]),
  phonePlay: (json, start) => {
    const queue = JSON.parse(json);
    calls.push(["phonePlay", queue, start]);
    phone = { active: true, playing: true, buffering: false, index: start, position_ms: 0, duration_ms: queue[start].duration_ms, ahead: 2, error: null,
      queue: queue.map((t, i) => ({ ...t, ready: i < 3, offline: false })) };
  },
  phoneAdd: (json, next) => calls.push(["phoneAdd", JSON.parse(json), next]),
  phoneControl: (action, value, text) => { calls.push(["phoneControl", action, value, text]); if (action === "toggle") phone.playing = !phone.playing; if (action === "stop") phone = { active: false }; },
  phoneState: () => JSON.stringify(phone),
  phoneSettings: () => JSON.stringify(settings),
  setPhoneSetting: (k, v) => calls.push(["setPhoneSetting", k, v]),
  offlineAdd: (json) => {
    const r = JSON.parse(json);
    calls.push(["offlineAdd", r]);
    for (const a of r.albums) offline.items.push({ kind: "album", id: a.id, title: a.title, subtitle: a.artist, have: 0, tracks: a.tracks.length, bytes: a.tracks.reduce((n, t) => n + t.size, 0) });
    for (const p of r.playlists) offline.items.push({ kind: "playlist", id: p.id, title: p.name, subtitle: "", have: 0, tracks: p.tracks.length, bytes: 1 });
  },
  offlineRemove: (kind, id) => { calls.push(["offlineRemove", kind, id]); offline.items = offline.items.filter((i) => !(i.kind === kind && i.id === id)); },
  offlineRemoveAll: () => calls.push(["offlineRemoveAll"]),
  offlineState: () => JSON.stringify(offline),
  showOffline: () => calls.push(["showOffline"]),
};
const call = (method, path, body) => nativeFetch(`${BASE}/api${path}`, { method, headers: { "content-type": "application/json", ...authHeaders }, body: body ? JSON.stringify(body) : undefined }).then((r) => r.json());
const until = async (cond, ms = 5000) => { for (let t = 0; t < ms; t += 50) { if (await cond()) return true; await sleep(50); } return !!(await cond()); };
const btn = (label, root = w.document) => [...root.querySelectorAll("button")].find((b) => text(b).trim() === label || text(b).trim().startsWith(label));

await import(`${WEB}/app.js`);
await sleep(1000);
const album = (await call("GET", "/albums"))[0];
const tracks = (await call("GET", `/albums/${album.id}`)).tracks;

await go(`#/album/${album.id}`); await sleep(900);
check("an album's page: Play on phone and Keep offline", !!btn("Play on phone") && !!btn("Keep offline"));
check("…no phone player yet", $("#phone-player")?.hidden !== false);
btn("Play on phone").click();
check("Play on phone: the album's tracks go to the app, from the first", await until(() => calls.some((c) => c[0] === "phonePlay")) && (() => {
  const [, q, start] = calls.find((c) => c[0] === "phonePlay");
  return start === 0 && q.length === tracks.length && q[0].id === tracks[0].id && q.every((t) => t.file === `/api/tracks/${t.id}/file` && t.version && t.size > 0);
})(), JSON.stringify(calls.find((c) => c[0] === "phonePlay")?.[1]?.[0]));
check("…no token asked for on a server without accounts", !calls.some((c) => c[0] === "setUserToken"));
w.hearthPhone(phone);
const bar = () => $("#phone-player");
check("the phone's player shows above the player bar: title, artist, loaded ahead", await until(() => bar() && !bar().hidden && text(bar()).includes(tracks[0].title) && /2 next tracks ready/.test(text(bar()))), bar() && text(bar()));
check("…its cover from the server", bar().querySelector(".art img")?.getAttribute("src") === `/api/albums/${album.id}/art`);
bar().querySelector(".pp-play").click();
check("…pause goes to the app", calls.some((c) => c[0] === "phoneControl" && c[1] === "toggle"));
w.hearthPhone(phone);
check("…and shows Play", bar().querySelector(".pp-play").getAttribute("aria-label") === "Play");
phone.error = "ERROR_CODE_IO_NETWORK_CONNECTION_FAILED"; w.hearthPhone(phone);
check("…a lost connection: says it waits", /Waiting for the connection/.test(text(bar())));
phone.error = null;

btn("Keep offline").click();
check("Keep offline: the resolved album goes to the app", await until(() => calls.some((c) => c[0] === "offlineAdd")) && calls.find((c) => c[0] === "offlineAdd")[1].albums[0].id === album.id);
w.hearthOffline(offline);
const keep = () => $(".phone-offline");
check("…the button follows the download (0 of n)", text(keep()).includes(`Offline 0/${tracks.length}`) && keep().classList.contains("on"), text(keep()));
offline.items[0].have = tracks.length; w.hearthOffline(offline);
check("…then Offline", text(keep()).trim() === "Offline");

const pl = await call("POST", "/playlists", { name: "Phone list", track_ids: tracks.slice(0, 2).map((t) => t.id), visibility: "shared" });
await go(`#/playlist/${pl.id}`); await sleep(900);
check("a playlist's page has them too", !!btn("Play on phone") && !!btn("Keep offline"));
btn("Keep offline").click();
check("…keeping it sends the playlist", await until(() => calls.some((c) => c[0] === "offlineAdd" && c[1].playlists[0]?.id === pl.id)));

await go("#/settings/device"); await sleep(900);
const row = () => $(".phone-play-row"), offRow = () => $(".phone-offline-row");
check("the App page: Playing on this phone with read-ahead and cache size", !!row() && row().querySelector('select[aria-label="Tracks loaded ahead"]').value === "3" && row().querySelector('select[aria-label="Read-ahead cache size"]').value === "1024");
check("…Offline music with what is kept", !!offRow() && text(offRow()).includes(album.title) && text(offRow()).includes("Phone list"), offRow() && text(offRow()));
const sel = row().querySelector('select[aria-label="Tracks loaded ahead"]');
sel.value = "5"; sel.dispatchEvent(new w.Event("change"));
const wifi = offRow().querySelector('input[aria-label="Download only on Wi-Fi"]');
wifi.checked = false; wifi.dispatchEvent(new w.Event("change"));
check("…settings go to the app", calls.some((c) => c[0] === "setPhoneSetting" && c[1] === "read_ahead" && c[2] === "5") && calls.some((c) => c[0] === "setPhoneSetting" && c[1] === "wifi_only" && c[2] === "false"));
offRow().querySelector(`.phone-offline-item[data-kind="playlist"] button`).click();
w.hearthOffline(offline);
check("…removing one", calls.some((c) => c[0] === "offlineRemove" && c[1] === "playlist" && c[2] === pl.id) && !text(offRow()).includes("Phone list"));
btn("Open offline music", offRow()).click();
check("…Open offline music opens the app's own list", calls.some((c) => c[0] === "showOffline"));

bar().querySelector('[aria-label="Stop playing on this phone"]').click();
w.hearthPhone(phone);
check("stopping hides the phone's player", bar().hidden);

check("no JS errors", errors.length === 0, errors.join("\n"));
console.log(JSON.stringify({ failures }));
process.exit(0);
