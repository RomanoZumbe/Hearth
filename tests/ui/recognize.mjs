// UI test "recognizegui" (recognition plan phase 1): a zone plays a bridge's system sound and the
// bridge reports what the PC's media player plays. The player bar and Now Playing show it like a
// library track: title, artist · album, the cover, a progress bar, LIVE and "via Spotify". A new
// track replaces it, a cleared report falls back to the plain input. Fake bridge; silent.
import "./lib.mjs";
import { writeFileSync, renameSync } from "node:fs";

const { spawn } = await import("node:child_process");
const FAKE = new URL("../fakes/run_fake_bridge.py", import.meta.url).pathname;
const META = `${process.env.WORK || "/tmp"}/recognize-meta-${process.pid}.json`;
const meta = (m) => { writeFileSync(META + ".tmp", JSON.stringify({ dev: "system", ...m })); renameSync(META + ".tmp", META); };
const fb = spawn("python3", [FAKE, process.env.HEARTH_EP_PORT || "19373", JSON.stringify({ id: "desk", name: "Desk", outputs: [],
  inputs: [{ dev: "system", name: "System sound", kind: "system", rate: 48000, channels: 2, bits: 16 }], meta_file: META })], { stdio: ["ignore", "pipe", "inherit"] });
await new Promise((r) => fb.stdout.once("data", r));
const call = (method, path, body) => nativeFetch(`${BASE}/api${path}`, { method, headers: { "content-type": "application/json", ...authHeaders }, body: body ? JSON.stringify(body) : undefined }).then(async (r) => { const t = await r.text(); try { return JSON.parse(t); } catch { return t; } });
const until = async (cond, ms = 6000) => { for (let t = 0; t < ms; t += 50) { if (await cond()) return true; await sleep(50); } return !!(await cond()); };

const inputId = await (async () => { for (let i = 0; i < 40; i++) { const l = await call("GET", "/inputs"); const x = l.find((x) => x.id.endsWith(":system")); if (x) return x.id; await sleep(200); } return null; })();
const zone = (await call("GET", "/zones"))[0];
w.localStorage.setItem("hearth.zone", zone.id);
await import(fileUrl(`${WEB}/app.js`));
await sleep(1200);
await call("POST", `/zones/${zone.id}/input`, { id: inputId });
check("the zone plays the bridge's system sound", await until(() => /LIVE/.test(text($(".player")))), text($(".player")).slice(0, 200));

// a report arrives
const png = "iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAIAAAD91JpzAAAAFklEQVR4nGP4z8DwHwyBNIQBxlDmfwB/RQ/xp6YScQAAAABJRU5ErkJggg==";
meta({ title: "Song A", artist: "Band", album: "Album A", duration_ms: 200000, position_ms: 60000, playing: true, art: png, source: "mpris", player: "Spotify" });
check("the player bar shows the track like a library one: title, artist · album", await until(() => text($(".player")).includes("Song A") && text($(".player")).includes("Band · Album A")), text($(".player")).slice(0, 200));
check("…with LIVE and 'via Spotify'", /LIVE/.test(text($(".player"))) && !!$(".player .rec-chip") && text($(".player .rec-chip")) === "via Spotify");
check("…the cover from the input's source", await until(() => !!$(".player .art img") && /\/api\/inputs\/.+\/art\?v=/.test($(".player .art img").getAttribute("src"))), $(".player .art")?.outerHTML?.slice(0, 200));
check("…the length, and the position moving from the source's", await until(() => /3:20/.test(text($(".player"))) && /1:0\d/.test(text($(".player")))), text($(".player")).slice(0, 300));
const art = await nativeFetch(BASE + $(".player .art img").getAttribute("src"), { headers: authHeaders });
check("…the cover is served", art.ok && art.headers.get("content-type") === "image/png");

await go("#/now"); await sleep(900);
check("Now Playing: title, artist and album of the track", await until(() => text($(".np-title")) === "Song A" && text($(".np-artist")) === "Band" && text($(".np-album")) === "Album A"));
check("…LIVE and 'via Spotify' chips, the cover", /LIVE/.test(text($(".np-quality"))) && text($(".np-quality .rec-chip")) === "via Spotify" && !!$(".np-cover img"));
const w0 = parseFloat($(".np-progress-fill")?.style.width || "0");
await sleep(1200);
const w1 = parseFloat($(".np-progress-fill")?.style.width || "0");
check("…the progress bar moves, the length shown", w0 > 25 && w1 > w0 && /3:20/.test(text($(".np-times"))) && !$(".np-progress").classList.contains("live"), [w0, w1, text($(".np-times"))]);

// the next track
meta({ title: "Song B", artist: "Band", album: "Album A", duration_ms: 180000, position_ms: 0, playing: true, source: "mpris", player: "Spotify" });
check("a new track replaces it in Now Playing", await until(() => text($(".np-title")) === "Song B"));
check("…and in the player bar", text($(".player")).includes("Song B"));

// cleared: back to the plain input
meta({ title: "" });
check("the report cleared: the plain live input again", await until(() => text($(".np-title")) !== "Song B" && !$(".np-quality .rec-chip")), text($(".np-title")));
check("…in the bar too", await until(() => !$(".player .rec-chip") && !text($(".player")).includes("Song B")));

await call("POST", `/zones/${zone.id}/control`, { action: "stop" });
fb.kill();
check("no JS errors", errors.length === 0, errors.join("\n"));
console.log(JSON.stringify({ failures }));
process.exit(0);
