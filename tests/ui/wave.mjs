// UI test "wavegui": the wave bar per place (wave bar plan, phase 1). Now Playing and the player
// bar each have their own source; the W key and the Now Playing button change only the place
// you're looking at; the old single setting carries over; the choice follows the profile; the
// live wave draws no full-width centre line in Now Playing (and only a faint one on the played
// side in the player bar). jsdom has no canvas, so canvases get a recording fake context.
import "./lib.mjs";

w.prompt = () => null;
w.confirm = () => true;

// ---- count the spectrum streams the page has open
const streams = new Set();
const BaseWS = globalThis.WebSocket;
globalThis.WebSocket = class extends BaseWS {
  constructor(u) {
    super(u);
    if (String(u).includes("/spectrum")) { streams.add(this); this.addEventListener("close", () => streams.delete(this)); }
  }
  close() { streams.delete(this); super.close(); }
};
// "reduce motion", switchable during the test
let reduced = false;
w.matchMedia = (q) => ({ matches: reduced && q.includes("reduce"), media: q, addEventListener() {}, removeEventListener() {} });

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
await import(fileUrl(`${WEB}/app.js`));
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
check("player bar (Hearth wave theme): no line behind the wave either", drawn(barWf()).some((x) => x[0] === "quadraticCurveTo") && fullRects(barWf()).length === 0);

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

const setProfileWaveTop = (wave) => nativeFetch(`${BASE}/api/appearance/profiles/default`, { method: "PUT", headers: { "content-type": "application/json", ...authHeaders }, body: JSON.stringify({ data: { wave } }) });

// ---- wave themes per place
const picker = (place) => $(`.wave-picker[data-place="${place}"]`);
const choice = (place, id) => picker(place)?.querySelector(`.wave-choice[data-wave="${id}"]`);
seg("now").querySelector('button[data-source="live"]').click(); await sleep(400);
await go("#/settings/appearance"); await sleep(800);
check("wave theme picker per place", picker("now") && picker("bar") && ["hearth", "hearth-line", "studio", "led", "neon-glow", "neon-glow:soft", "ink", "vinyl-groove"].every((id) => choice("now", id)), [...(picker("now")?.querySelectorAll(".wave-choice") || [])].map((b) => b.dataset.wave).join());
check("…Hearth chosen by default", choice("now", "hearth").classList.contains("on") && choice("bar", "hearth").classList.contains("on"));
await sleep(100);
check("…with previews drawn", [...picker("now").querySelectorAll("canvas.wave-preview")].filter((c) => drawn(c).length > 3).length >= 8);
check("…the bar's previews draw the waveform, Now Playing's the live wave", drawn(choice("bar", "hearth").querySelector("canvas")).some((x) => x[0] === "roundRect") && drawn(choice("now", "hearth").querySelector("canvas")).some((x) => x[0] === "quadraticCurveTo"));
choice("now", "led").click(); await sleep(400);
check("choosing LED for Now Playing", wave().now?.theme === "led" && !wave().bar?.theme && choice("now", "led").classList.contains("on") && !choice("now", "hearth").classList.contains("on"), JSON.stringify(wave()));
check("…saved to the profile", (await profile()).wave?.now?.theme === "led" && (await profile()).wave?.now?.source === "live", JSON.stringify((await profile()).wave));
await go("#/now"); await sleep(900);
clear(npWf()); clear(barWf()); await sleep(700);
const npCalls = drawn(npWf());
check("Now Playing draws LED blocks", npCalls.filter((x) => x[0] === "roundRect").length > 20 && !npCalls.some((x) => x[0] === "quadraticCurveTo"), `${npCalls.filter((x) => x[0] === "roundRect").length} blocks`);
await nativeFetch(`${BASE}/api/zones/${zone.id}/control`, { method: "POST", headers: { "content-type": "application/json", ...authHeaders }, body: JSON.stringify({ action: "stop" }) });
// another device picks a wave theme
await nativeFetch(`${BASE}/api/appearance/profiles/default`, { method: "PUT", headers: { "content-type": "application/json", ...authHeaders }, body: JSON.stringify({ data: { wave: { now: { source: "live", theme: "ink" }, bar: { source: "waveform", theme: "studio" } } } }) });
check("a wave theme picked elsewhere applies here", await until(() => wave().now?.theme === "ink" && wave().bar?.theme === "studio"), JSON.stringify(wave()));
// a wave theme added elsewhere shows up
await go("#/settings/appearance"); await sleep(600);
const text0 = await (await nativeFetch(`${BASE}/api/waves/hearth/export`)).text();
await nativeFetch(`${BASE}/api/waves/import`, { method: "POST", body: text0.replace('name = "Hearth"', 'name = "From Elsewhere"') });
check("a wave theme added elsewhere appears in the picker", await until(() => !!choice("bar", "custom-from-elsewhere")), "");
await nativeFetch(`${BASE}/api/waves/custom-from-elsewhere`, { method: "DELETE" });

// ---- UI theme suggests a wave theme; colours from the UI theme and from the profile
await setProfileWaveTop({ now: { source: "waveform", theme: "hearth" }, bar: { source: "waveform", theme: "hearth" } });
await until(() => wave().bar?.theme === "hearth" && wave().now?.source === "waveform");
await go("#/settings/appearance"); await sleep(600);
$$(".theme-card").find((c) => text(c).includes("Neon Tokyo")).click(); await sleep(900);
const sug = () => $(".wave-suggest");
check("Neon Tokyo suggests its wave theme", await until(() => sug() && text(sug()).includes("Neon Glow")), text(sug()));
check("…offered, not applied", wave().bar?.theme === "hearth" && (await profile()).wave?.bar?.theme === "hearth");
[...sug().querySelectorAll("button")].find((b) => text(b) === "Apply").click(); await sleep(600);
check("Apply: both places use Neon Glow", wave().now?.theme === "neon-glow" && wave().bar?.theme === "neon-glow" && (await profile()).wave?.now?.theme === "neon-glow");
check("…and the offer is gone", await until(() => !sug()));
await pickLook("Neon Tokyo", "Arcade"); await sleep(800);
await go("#/settings/appearance"); await sleep(600);
check("Arcade suggests LED", await until(() => sug() && text(sug()).includes("LED")), text(sug()));
[...sug().querySelectorAll("button")].find((b) => text(b) === "No thanks").click(); await sleep(200);
await go("#/albums"); await go("#/settings/appearance"); await sleep(600);
check("No thanks: not offered again for this look", !sug() && wave().bar?.theme === "neon-glow");
// Night Market's [wave] colours reach a wave theme that uses tokens (Studio, no gradient)
await pickLook("Neon Tokyo", "Night Market"); await sleep(800);
await setProfileWaveTop({ ...wave(), bar: { source: "waveform", theme: "studio" } });
await until(() => wave().bar?.theme === "studio");
await go("#/settings/appearance"); await sleep(900);
const fillsOf = (c) => drawn(c).filter((x) => x[0] === "set" && x[1] === "fillStyle").map((x) => String(x[2]));
const studioPreview = () => choice("bar", "studio")?.querySelector("canvas");
check("the UI theme's wave colour (Night Market amber) where the wave theme says accent", await until(() => fillsOf(studioPreview()).some((f) => f === "rgba(255,176,0,1)")), fillsOf(studioPreview()).slice(0, 4).join(" "));
const colorIn = (place, role) => $(`.wave-colors[data-place="${place}"] .wave-color[data-role="${role}"] input`);
check("colour controls show the current colour", colorIn("bar", "played")?.value.toLowerCase() === "#ffb000", colorIn("bar", "played")?.value);
colorIn("bar", "played").value = "#00ff00"; colorIn("bar", "played").dispatchEvent(new w.Event("change")); await sleep(800);
check("your colour: saved per wave theme in the profile", wave().colors?.studio?.played === "#00ff00" && (await profile()).wave?.colors?.studio?.played === "#00ff00", JSON.stringify(wave().colors));
check("…and used (preview)", await until(() => fillsOf(studioPreview()).some((f) => f === "rgba(0,255,0,1)")));
const playedRole = () => $('.wave-colors[data-place="bar"] .wave-color[data-role="played"]');
check("…marked as yours, with a reset", playedRole().classList.contains("set") && !!playedRole().querySelector("button"));
playedRole().querySelector("button").click(); await sleep(800);
check("reset: back to the UI theme's colour", !wave().colors?.studio && await until(() => fillsOf(studioPreview()).some((f) => f === "rgba(255,176,0,1)")));
await setProfileWaveTop({ ...wave(), colors: { studio: { played: "#123456" } } });
check("a colour chosen on another device applies here", await until(() => wave().colors?.studio?.played === "#123456"));
check("…and shows in the preview", await until(() => fillsOf(studioPreview()).some((f) => f === "rgba(18,52,86,1)"), 4000));
await setProfileWaveTop({ now: wave().now, bar: wave().bar });

// ---- the spectrum stream only while something shown needs it; effects; reduce motion
const setProfileWave = (wave) => nativeFetch(`${BASE}/api/appearance/profiles/default`, { method: "PUT", headers: { "content-type": "application/json", ...authHeaders }, body: JSON.stringify({ data: { wave } }) });
const playLong = () => nativeFetch(`${BASE}/api/zones/${zone.id}/queue`, { method: "POST", headers: { "content-type": "application/json", ...authHeaders }, body: JSON.stringify({ album_id: album.id, mode: "replace" }) });
await go("#/albums"); await sleep(300);
await setProfileWave({ now: { source: "plain" }, bar: { source: "waveform", theme: "hearth" } });
await until(() => wave().bar?.theme === "hearth" && wave().now?.source === "plain");
await playLong(); await sleep(1500);
check("no stream while nothing shown needs it (waveform, Hearth)", streams.size === 0, streams.size);
await setProfileWave({ now: { source: "plain" }, bar: { source: "waveform", theme: "neon-glow" } });
check("a bar wave theme with music effects opens the stream", await until(() => streams.size === 1, 4000), streams.size);
await setProfileWave({ now: { source: "plain" }, bar: { source: "waveform", theme: "hearth" } });
check("…back to a wave theme without them: closed again", await until(() => streams.size === 0, 4000), streams.size);
// Now Playing with Neon Glow: shimmer while playing; nothing moving with reduce motion
await setProfileWave({ now: { source: "live", theme: "neon-glow" }, bar: { source: "waveform", theme: "hearth" } });
await until(() => wave().now?.theme === "neon-glow");
await playLong(); await go("#/now"); await sleep(1500);
clear(npWf()); await sleep(600);
const composite = (c) => drawn(c).some((x) => x[0] === "set" && x[1] === "globalCompositeOperation" && x[2] === "source-atop");
check("Now Playing: Neon Glow's shimmer runs", composite(npWf()), drawn(npWf()).length);
reduced = true;
await sleep(300); clear(npWf()); await sleep(600);
check("reduce motion: no shimmer, no sparks", drawn(npWf()).length > 0 && !composite(npWf()) && !drawn(npWf()).some((x) => x[0] === "arc"), drawn(npWf()).length);
reduced = false;
await nativeFetch(`${BASE}/api/zones/${zone.id}/control`, { method: "POST", headers: { "content-type": "application/json", ...authHeaders }, body: JSON.stringify({ action: "stop" }) });
await go("#/albums"); await sleep(300);

check("no JS errors", errors.length === 0, errors.join("\n"));
console.log(JSON.stringify({ failures }));
process.exit(0);
