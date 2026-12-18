// UI test "phoneplaygui" (offline plan): inside the Android app with its own player. "This phone"
// is in the zone picker like a room; with it picked, the player bar, the album's Play and the
// queue page work on the phone's player (its read-ahead state where a zone shows its format).
// An album's page has "Play on phone" (while a room is picked; it then picks the phone) and
// "Keep offline" (the button follows the download); a playlist's page has both too. The App page
// chooses how the phone plays, as a speaker zone or with its own player, never both, and has the
// phone player's and the offline music's settings, and access from away (WireGuard: the route as
// the app reports it, the native screen behind "Set up…"). A fake Android bridge (HearthApp).
import "./lib.mjs";

const calls = [];
let mode = "phone", speaker = false;
let phone = { active: false };
let offline = { items: [], downloading: { state: "idle" }, wifi_only: true };
let settings = { cache_mb: 1024, read_ahead: 3, wifi_only: true, cache_used: 50 << 20, offline_used: 0, token: false };
w.confirm = () => true;
w.HearthApp = {
  speakerEnabled: () => speaker && mode === "speaker", setSpeaker: (on) => { calls.push(["setSpeaker", on]); speaker = on; }, speakerStatus: () => "off", deviceName: () => "Pixel",
  captureEnabled: () => false, setCapture: () => {},
  playbackMode: () => mode, setPlaybackMode: (m) => { calls.push(["setPlaybackMode", m]); if (m === "speaker") phone = { active: false }; mode = m; },
  appVersion: () => "0.9.0", changeServer: () => {},
  zoneSelected: (id) => calls.push(["zoneSelected", id]),
  hasUserToken: () => false, setUserToken: (t) => calls.push(["setUserToken", t]),
  phonePlay: (json, start) => {
    if (mode !== "phone") return;
    const queue = JSON.parse(json);
    calls.push(["phonePlay", queue, start]);
    phone = { active: true, playing: true, buffering: false, index: start, position_ms: 0, at: Date.now(), duration_ms: queue[start].duration_ms, ahead: 2, error: null, shuffle: false, repeat: "off",
      queue: queue.map((t, i) => ({ ...t, ready: i < 3, offline: false })) };
  },
  phoneAdd: (json, next) => calls.push(["phoneAdd", JSON.parse(json), next]),
  phoneControl: (action, value, text) => {
    calls.push(["phoneControl", action, value, text]);
    if (action === "toggle") phone.playing = !phone.playing;
    if (action === "jump") phone.index = value;
    if (action === "stop") phone = { active: false };
  },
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
  awayStatus: () => JSON.stringify(away),
  openAway: () => calls.push(["openAway"]),
};
let away = { configured: false, route: "none", label: "Not set up", detail: null, network: "Wi-Fi", mode: "auto", tunnel_up: false };
const call = (method, path, body) => nativeFetch(`${BASE}/api${path}`, { method, headers: { "content-type": "application/json", ...authHeaders }, body: body ? JSON.stringify(body) : undefined }).then((r) => r.json());
const until = async (cond, ms = 5000) => { for (let t = 0; t < ms; t += 50) { if (await cond()) return true; await sleep(50); } return !!(await cond()); };
const btn = (label, root = w.document) => [...root.querySelectorAll("button")].find((b) => text(b).trim() === label || text(b).trim().startsWith(label));
const push = () => w.hearthPhone(phone);
const player = () => $("#player");

await import(`${WEB}/app.js`);
await sleep(1000);
const album = (await call("GET", "/albums"))[0];
const tracks = (await call("GET", `/albums/${album.id}`)).tracks;
const room = (await call("GET", "/zones"))[0];

await go(`#/album/${album.id}`); await sleep(900);
check("an album's page: Play on phone and Keep offline", !!btn("Play on phone") && !!btn("Keep offline"));
check("…a room in the player bar, not the phone", !player().classList.contains("phone-zone") && text($(".np-t")) !== tracks[0].title);
btn("Play on phone").click();
check("Play on phone: the album's tracks go to the app, from the first", await until(() => calls.some((c) => c[0] === "phonePlay")) && (() => {
  const [, q, start] = calls.find((c) => c[0] === "phonePlay");
  return start === 0 && q.length === tracks.length && q[0].id === tracks[0].id && q.every((t) => t.file === `/api/tracks/${t.id}/file` && t.version && t.size > 0);
})(), JSON.stringify(calls.find((c) => c[0] === "phonePlay")?.[1]?.[0]));
check("…no token asked for on a server without accounts", !calls.some((c) => c[0] === "setUserToken"));
push();
check("…and the player bar shows the phone: its track, how much is loaded ahead", await until(() => player().classList.contains("phone-zone") && text($(".np-t")) === tracks[0].title && /2 next tracks ready/.test(text($("#player .fmt")))),
  `${text($(".np-t"))} | ${text($("#player .fmt"))}`);
check("…This phone in the zone control", /This phone/.test(text($(".zone-ctl"))) && !!$(".zone-ctl use[href='#z-phone']"), text($(".zone-ctl")));
check("…the system controls aren't moved to a zone called phone", !calls.some((c) => c[0] === "zoneSelected" && c[1] === "phone"));
check("…no separate phone bar any more", !$("#phone-player"));
$("#player button.play").click();
check("the bar's pause goes to the phone", calls.some((c) => c[0] === "phoneControl" && c[1] === "toggle"));
push();
check("…and shows Play", !!$("#player button.play use[href='#i-play']"));
$("#player button[title='Next']").click();
check("…next too", calls.some((c) => c[0] === "phoneControl" && c[1] === "next"));
phone.error = "ERROR_CODE_IO_NETWORK_CONNECTION_FAILED"; push();
check("…a lost connection: says it waits", /Waiting for the connection/.test(text($("#player .fmt"))));
phone.error = null; push();

await go("#/albums"); await sleep(300);
await go(`#/album/${album.id}`); await sleep(900);
check("with the phone picked: no extra Play on phone, Keep offline stays", !btn("Play on phone") && !!btn("Keep offline"));
const before = calls.filter((c) => c[0] === "phonePlay").length;
btn("Play").click();
check("…the album's Play plays on the phone", await until(() => calls.filter((c) => c[0] === "phonePlay").length > before));
push();

await go("#/queue"); await sleep(600);
check("the queue page shows the phone's queue", $$(".phone-q").length === tracks.length && $(".phone-q.current")?.dataset.index === "0", `${$$(".phone-q").length}`);
$$(".phone-q")[1]?.click();
check("…a tap plays that track", calls.some((c) => c[0] === "phoneControl" && c[1] === "jump" && c[2] === 1));

btn("Keep offline") || (await go(`#/album/${album.id}`), await sleep(900));
btn("Keep offline").click();
check("Keep offline: the resolved album goes to the app", await until(() => calls.some((c) => c[0] === "offlineAdd")) && calls.find((c) => c[0] === "offlineAdd")[1].albums[0].id === album.id);
w.hearthOffline(offline);
const keep = () => $(".phone-offline");
check("…the button follows the download (0 of n)", text(keep()).includes(`Offline 0/${tracks.length}`) && keep().classList.contains("on"), text(keep()));
offline.items[0].have = tracks.length; w.hearthOffline(offline);
check("…then Offline", text(keep()).trim() === "Offline");

const pl = await call("POST", "/playlists", { name: "Phone list", track_ids: tracks.slice(0, 2).map((t) => t.id), visibility: "shared" });
await go(`#/playlist/${pl.id}`); await sleep(900);
check("a playlist's page has Keep offline too", !!btn("Keep offline"));
btn("Keep offline").click();
check("…keeping it sends the playlist", await until(() => calls.some((c) => c[0] === "offlineAdd" && c[1].playlists[0]?.id === pl.id)));

// back to a room through the zone panel
$(".zone-ctl button").click(); await sleep(300);
check("the zone panel lists This phone first, then the rooms", $(".zone-panel .zp-zone")?.dataset.zone === "phone" && !!$(`.zone-panel .zp-zone[data-zone="${room.id}"]`));
$(`.zone-panel .zp-zone[data-zone="${room.id}"] .zp-main`).click(); await sleep(300);
check("…picking a room: the bar shows the room again", !player().classList.contains("phone-zone") && text($(".np-t")) !== tracks[0].title);
w.document.body.click();

await go("#/settings/device"); await sleep(900);
const row = () => $(".phone-play-row"), offRow = () => $(".phone-offline-row");
check("the App page: how this phone plays, its own player chosen", $(".phone-mode input[value='phone']")?.checked === true && !$(".phone-mode input[value='speaker']").checked);
check("…no speaker switch with the own player", !$('input[aria-label="Use this phone as a speaker"]'));
check("…Playing on this phone with read-ahead and cache size", !!row() && row().querySelector('select[aria-label="Tracks loaded ahead"]').value === "3" && row().querySelector('select[aria-label="Read-ahead cache size"]').value === "1024");
check("…Offline music with what is kept", !!offRow() && text(offRow()).includes(album.title) && text(offRow()).includes("Phone list") && !/null/.test(text(offRow())), offRow() && text(offRow()));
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

const toSpeaker = $(".phone-mode input[value='speaker']");
toSpeaker.checked = true; toSpeaker.dispatchEvent(new w.Event("change")); await sleep(300);
check("choosing Speaker in a room: the app switches (and stops the phone's player)", calls.some((c) => c[0] === "setPlaybackMode" && c[1] === "speaker") && !phone.active);
check("…the speaker switch shows, the own player's settings go", !!$('input[aria-label="Use this phone as a speaker"]') && !row() && !offRow());
await go(`#/album/${album.id}`); await sleep(900);
check("…no Play on phone or Keep offline on an album", !btn("Play on phone") && !btn("Keep offline"));
$(".zone-ctl button").click(); await sleep(300);
check("…and no This phone in the zone panel", !$('.zone-panel .zp-zone[data-zone="phone"]'));
w.document.body.click();

await go("#/settings/device"); await sleep(900);
const toPhone = $(".phone-mode input[value='phone']");
toPhone.checked = true; toPhone.dispatchEvent(new w.Event("change")); await sleep(300);
check("back to the own player", calls.some((c) => c[0] === "setPlaybackMode" && c[1] === "phone") && mode === "phone" && !!row());

// access from away (in-app WireGuard)
const awayRow = () => $(".away-row");
check("access from away: a row on the App page, not set up yet", !!awayRow() && /Not set up/.test(text($(".away-state"))), text(awayRow()));
btn("Set up…", awayRow()).click();
check("…Set up… opens the app's own screen", calls.some((c) => c[0] === "openAway"));
away = { configured: true, route: "tunnel", label: "Through WireGuard", detail: "Through WireGuard", network: "mobile data", mode: "auto", tunnel_up: true };
w.hearthAway(away); await sleep(100);
check("…the app's route change shows at once", /Through WireGuard · mobile data/.test(text($(".away-state"))), text($(".away-state")));
w.hearthAway({ ...away, route: "direct", label: "Direct", detail: "At home", network: "Wi-Fi" }); await sleep(100);
check("…and back home: Direct", /^Direct · Wi-Fi · At home/.test(text($(".away-state"))), text($(".away-state")));

check("no JS errors", errors.length === 0, errors.join("\n"));
console.log(JSON.stringify({ failures }));
process.exit(0);
