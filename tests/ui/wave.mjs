// UI test "wavegui": the wave bar per place (wave bar plan, phase 1). Now Playing and the player
// bar each have their own source; the W key and the Now Playing button change only the place
// you're looking at; the old single setting carries over; the choice follows the profile; the
// live wave draws no full-width centre line in Now Playing (and only a faint one on the played
// side in the player bar). jsdom has no canvas, so canvases get a recording fake context.
import "./lib.mjs";

w.prompt = () => null;
w.confirm = () => true;

// ---- recording canvas: every drawing call per canvas, 400×56 CSS px
const calls = new WeakMap();
const recorder = (canvas) => {
  const log = [];
  calls.set(canvas, log);
  return new Proxy({}, {
    get(_, k) {
      if (k === "createLinearGradient" || k === "createRadialGradient") return () => ({ addColorStop() {} });
      if (k === "measureText") return () => ({ width: 10 });
      return (...a) => { log.push([k, ...a]); };
    },
    set(_, k, v) { log.push(["set", k, v]); return true; },
  });
};
w.HTMLCanvasElement.prototype.getContext = function () { this._ctx ??= recorder(this); return this._ctx; };
Object.defineProperty(w.HTMLCanvasElement.prototype, "clientWidth", { get() { return 400; } });
Object.defineProperty(w.HTMLCanvasElement.prototype, "clientHeight", { get() { return 56; } });
const drawn = (canvas) => calls.get(canvas) || [];
const clear = (canvas) => { const l = calls.get(canvas); if (l) l.length = 0; };

// ---- this browser chose the live wave before places existed
w.localStorage.setItem("hearth.seekStyle", "scope");
const zone = (await api("/zones")).find((z) => z.name === "Virtual Output 1");
w.localStorage.setItem("hearth.zone", zone.id);
await import(`${WEB}/app.js`);
await sleep(1500);
const until = async (cond, ms = 5000) => { for (let t = 0; t < ms && !cond(); t += 50) await sleep(50); return cond(); };
const profile = async () => (await (await nativeFetch(`${BASE}/api/appearance/profiles/default`, { headers: authHeaders })).json()).data;
const wave = () => JSON.parse(w.localStorage.getItem("hearth.wave") || "{}");
const key = (k) => w.document.dispatchEvent(new w.KeyboardEvent("keydown", { key: k, bubbles: true }));

check("old single setting carries over to both places", (await profile()).wave?.now?.source === "live" && (await profile()).wave?.bar?.source === "live", JSON.stringify((await profile()).wave));
await go("#/settings/appearance"); await sleep(600);
const seg = (place) => $(`.seg.wave-source[data-place="${place}"]`);
const on = (place) => seg(place)?.querySelector("button.on")?.dataset.source;
check("Settings: a choice per place", seg("now") && seg("bar") && on("now") === "live" && on("bar") === "live");

// ---- play: both places show the live wave
const album = (await api("/albums")).find((a) => a.title === "First Light");
await nativeFetch(`${BASE}/api/zones/${zone.id}/queue`, { method: "POST", headers: { "content-type": "application/json", ...authHeaders }, body: JSON.stringify({ album_id: album.id, mode: "replace" }) });
await sleep(1500);
await go("#/now"); await sleep(1200);
const npProg = () => $(".np-progress"), npWf = () => $(".np-wf"), barWf = () => $(".seek-wrap canvas.seek-wf");
check("Now Playing shows the live wave", await until(() => npProg()?.classList.contains("has-scope")), npProg()?.className);
check("…the player bar too", $(".seek-wrap").classList.contains("has-scope"));

// ---- the line behind the wave
const W = 400 * (w.devicePixelRatio || 1);
const fullRects = (c) => drawn(c).filter((x) => x[0] === "fillRect" && x[3] >= W - 1);
clear(npWf()); clear(barWf());
await sleep(600);
check("Now Playing draws the wave", drawn(npWf()).some((x) => x[0] === "quadraticCurveTo"), drawn(npWf()).length);
check("…without a full-width line behind it", fullRects(npWf()).length === 0, JSON.stringify(fullRects(npWf()).slice(0, 2)));
const barLines = drawn(barWf()).filter((x) => x[0] === "fillRect" && x[4] <= 2);
check("player bar: the line only on the played side", barLines.length > 0 && barLines.every((x) => x[3] < W - 1), JSON.stringify(barLines.slice(0, 2)));

// ---- W in Now Playing changes only Now Playing
key("w"); await sleep(600);
check("W in Now Playing: Now Playing to plain", wave().now?.source === "plain" && !npProg().classList.contains("has-wf"), JSON.stringify(wave()));
check("…the player bar keeps the live wave", wave().bar?.source === "live" && $(".seek-wrap").classList.contains("has-scope"));
const npBtn = () => $(".np-seekstyle");
check("the button names this place", /Wave bar here: Plain/.test(npBtn()?.title || ""), npBtn()?.title);
npBtn().click(); await sleep(600);
check("the button changes Now Playing too (plain → waveform)", wave().now?.source === "waveform" && wave().bar?.source === "live");
check("…saved to the profile", (await profile()).wave?.now?.source === "waveform" && (await profile()).wave?.bar?.source === "live", JSON.stringify((await profile()).wave));

// ---- W elsewhere changes only the player bar
await go("#/albums"); await sleep(400);
key("w"); await sleep(600);
check("W elsewhere: the player bar (live → plain)", wave().bar?.source === "plain" && wave().now?.source === "waveform" && !$(".seek-wrap").classList.contains("has-wf"), JSON.stringify(wave()));

// ---- another device on the same profile
await nativeFetch(`${BASE}/api/appearance/profiles/default`, { method: "PUT", headers: { "content-type": "application/json", ...authHeaders }, body: JSON.stringify({ data: { wave: { now: { source: "live" }, bar: { source: "waveform" } } } }) });
check("a change from another device applies here", await until(() => wave().now?.source === "live" && wave().bar?.source === "waveform"), JSON.stringify(wave()));
await go("#/settings/appearance"); await sleep(600);
check("…and Settings shows it", on("now") === "live" && on("bar") === "waveform");
seg("now").querySelector('button[data-source="plain"]').click(); await sleep(500);
check("Settings: changing one place leaves the other", wave().now?.source === "plain" && wave().bar?.source === "waveform");

await nativeFetch(`${BASE}/api/zones/${zone.id}/control`, { method: "POST", headers: { "content-type": "application/json", ...authHeaders }, body: JSON.stringify({ action: "stop" }) });
check("no JS errors", errors.length === 0, errors.join("\n"));
console.log(JSON.stringify({ failures }));
process.exit(0);
