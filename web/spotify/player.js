// Hearth's Spotify device page, opened by Hearth in a hidden browser (src/spotify/devices.rs).
// It runs Spotify's Web Playback SDK, which makes this browser a Spotify Connect device named
// as Hearth says; what it plays goes to the device's own sound sink, which Hearth captures.
//
// Talks to Hearth over /api/spotify/devices/{id}/socket?key=… (the key is in this page's
// address): Hearth sends {type:"init", name, sdk, token} and answers {type:"token"} requests;
// the page reports ready / not_ready (with Spotify's device id) and the SDK's errors.

const q = new URLSearchParams(location.search);
const device = q.get("device") || "";
const key = q.get("key") || "";
const stateEl = document.getElementById("state");
const say = (t) => { if (stateEl) stateEl.textContent = t; };

let ws = null;
let player = null;
let started = false;
let readyId = null; // Spotify's id for this device while the SDK has it
const waiting = [];
const send = (o) => { if (ws && ws.readyState === 1) ws.send(JSON.stringify(o)); };

/** A fresh access token from Hearth (it refreshes them). */
function token() {
  return new Promise((resolve) => { waiting.push(resolve); send({ type: "token" }); });
}

function makePlayer(init) {
  const SP = globalThis.Spotify;
  player = new SP.Player({ name: init.name, getOAuthToken: (cb) => { token().then(cb); }, volume: 1.0 });
  player.addListener("ready", ({ device_id }) => { readyId = device_id; say(`Ready: ${init.name}`); send({ type: "ready", device_id }); });
  player.addListener("not_ready", ({ device_id }) => { readyId = null; say("Offline"); send({ type: "not_ready", device_id }); });
  for (const kind of ["initialization_error", "authentication_error", "account_error", "playback_error"]) {
    player.addListener(kind, ({ message }) => { say(`${kind}: ${message}`); send({ type: "error", kind, message: String(message || "") }); });
  }
  player.connect();
}

/** Load the SDK once (it calls onSpotifyWebPlaybackSDKReady), then make the device. */
function start(init) {
  if (started) return;
  started = true;
  say(`Starting ${init.name}…`);
  if (globalThis.Spotify?.Player) { makePlayer(init); return; }
  globalThis.onSpotifyWebPlaybackSDKReady = () => makePlayer(init);
  const s = document.createElement("script");
  s.src = init.sdk;
  s.onerror = () => send({ type: "error", kind: "initialization_error", message: "the Spotify SDK didn't load" });
  document.head.append(s);
}

function connect() {
  const proto = location.protocol === "https:" ? "wss" : "ws";
  ws = new WebSocket(`${proto}://${location.host}/api/spotify/devices/${encodeURIComponent(device)}/socket?key=${encodeURIComponent(key)}`);
  ws.onmessage = (m) => {
    let msg;
    try { msg = JSON.parse(m.data); } catch { return; }
    if (msg.type === "init") {
      if (msg.token) waiting.splice(0).forEach((f) => f(msg.token));
      // connected again after Hearth restarted: tell it the device is still there
      if (readyId) send({ type: "ready", device_id: readyId });
      start(msg);
    } else if (msg.type === "token") {
      waiting.splice(0).forEach((f) => f(msg.token));
    } else if (msg.type === "token_error") {
      say(`No token: ${msg.error}`);
    }
  };
  // Hearth restarted or the connection dropped: connect again (the SDK device keeps going)
  ws.onclose = () => { say("Reconnecting to Hearth…"); setTimeout(connect, 2000); };
}

connect();
export { player };
