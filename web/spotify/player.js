// Hearth's Spotify device page, opened by Hearth in a hidden browser (src/spotify/devices.rs).
// It runs Spotify's Web Playback SDK, which makes this browser a Spotify Connect device named
// as Hearth says; what it plays goes to the device's own sound sink, which Hearth captures.
//
// Talks to Hearth over /api/spotify/devices/{id}/socket?key=… (the key is in this page's
// address): Hearth sends {type:"init", name, sdk, token} and answers {type:"token"} requests;
// the page reports ready / not_ready (with Spotify's device id) and the SDK's errors, what
// plays ({type:"state"}, the SDK's player_state_changed made small) and the SDK's volume
// ({type:"volume"}, what the Spotify app's slider set). Hearth's controls arrive as
// {type:"cmd", action: pause | resume | next | previous | seek | volume | reconnect, value};
// reconnect comes when Spotify's Web API no longer knows the device.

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

/** The SDK's state, made small for Hearth (null: nothing plays here). */
export function compact(state) {
  if (!state) return null;
  const w = state.track_window || {};
  const t = w.current_track;
  const track = (x, duration) => x && {
    uri: x.uri || "",
    name: x.name || "",
    artists: (x.artists || []).map((a) => a.name).filter(Boolean).join(", "),
    album: x.album?.name || "",
    image: [...(x.album?.images || [])].sort((a, b) => (b.width || 0) - (a.width || 0))[0]?.url || null,
    duration_ms: duration ?? x.duration_ms ?? 0,
  };
  return {
    paused: !!state.paused,
    position_ms: Math.max(0, Math.round(state.position || 0)),
    shuffle: !!state.shuffle,
    repeat: state.repeat_mode | 0,
    track: track(t, state.duration),
    next: (w.next_tracks || []).slice(0, 10).map((x) => track(x)),
  };
}

let lastVolume = null;
/** The SDK's volume follows the Spotify app's slider: tell Hearth when it changes. */
function watchVolume() {
  setInterval(async () => {
    if (!player || !readyId) return;
    let v;
    try { v = await player.getVolume(); } catch { return; }
    if (typeof v !== "number") return;
    if (lastVolume === null || Math.abs(v - lastVolume) > 0.004) { lastVolume = v; send({ type: "volume", value: v }); }
  }, 500);
}

/** Hearth's controls. */
function command(msg) {
  if (!player) return;
  const a = msg.action;
  const run = {
    pause: () => player.pause(),
    resume: () => player.resume(),
    next: () => player.nextTrack(),
    previous: () => player.previousTrack(),
    seek: () => player.seek(Math.max(0, Number(msg.value) || 0)),
    volume: () => { const v = Math.min(1, Math.max(0, Number(msg.value) || 0)); lastVolume = v; return player.setVolume(v); },
    // Spotify forgot this device (it sat idle a while): register it again; "ready" follows
    reconnect: async () => { say("Connecting to Spotify again…"); player.disconnect(); await new Promise((r) => setTimeout(r, 500)); return player.connect(); },
  }[a];
  if (run) Promise.resolve(run()).catch((e) => send({ type: "error", kind: "playback_error", message: `${a}: ${e?.message || e}` }));
}

function makePlayer(init) {
  const SP = globalThis.Spotify;
  player = new SP.Player({ name: init.name, getOAuthToken: (cb) => { token().then(cb); }, volume: 1.0 });
  player.addListener("ready", ({ device_id }) => { readyId = device_id; say(`Ready: ${init.name}`); send({ type: "ready", device_id }); });
  player.addListener("player_state_changed", (state) => send({ type: "state", state: compact(state) }));
  player.addListener("not_ready", ({ device_id }) => { readyId = null; say("Offline"); send({ type: "not_ready", device_id }); });
  for (const kind of ["initialization_error", "authentication_error", "account_error", "playback_error"]) {
    player.addListener(kind, ({ message }) => { say(`${kind}: ${message}`); send({ type: "error", kind, message: String(message || "") }); });
  }
  player.connect();
  watchVolume();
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
    } else if (msg.type === "cmd") {
      command(msg);
    } else if (msg.type === "token_error") {
      say(`No token: ${msg.error}`);
    }
  };
  // Hearth restarted or the connection dropped: connect again (the SDK device keeps going)
  ws.onclose = () => { say("Reconnecting to Hearth…"); setTimeout(connect, 2000); };
}

connect();
export { player };
