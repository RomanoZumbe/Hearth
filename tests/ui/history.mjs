// UI test "historygui" (recognition plan phase 3): the Inputs view's "Recently heard": entries
// per input with cover, title, artist · album, time and app; the playing one marked; new tracks
// appear by themselves; the detail (MusicBrainz link, delete); "Show more"; clearing an input; how
// long it's kept. A phone-like connection reports the tracks (no audio).
import "./lib.mjs";
import net from "node:net";

const EP = +(process.env.HEARTH_EP_PORT || 19376);
const frame = (ty, payload) => { const b = Buffer.from(payload); const h = Buffer.alloc(5); h.writeUInt32LE(b.length + 1, 0); h.writeUInt8(ty, 4); return Buffer.concat([h, b]); };
const sock = net.connect(EP, "127.0.0.1");
await new Promise((r) => sock.once("connect", r));
sock.on("data", () => {});
sock.write(frame(1, JSON.stringify({ protocol: 1, id: "pixel-ui", name: "Pixel", version: "test", playback: false, capture: true })));
const meta = (m) => sock.write(frame(28, JSON.stringify({ dev: "capture", source: "android", playing: true, ...m })));
const call = (method, path, body) => nativeFetch(`${BASE}/api${path}`, { method, headers: { "content-type": "application/json", ...authHeaders }, body: body ? JSON.stringify(body) : undefined }).then(async (r) => { const t = await r.text(); try { return JSON.parse(t); } catch { return t; } });
const until = async (cond, ms = 6000) => { for (let t = 0; t < ms; t += 50) { if (await cond()) return true; await sleep(50); } return !!(await cond()); };

const inputId = await (async () => { for (let i = 0; i < 40; i++) { const x = (await call("GET", "/inputs")).find((x) => x.name.startsWith("Pixel")); if (x) return x.id; await sleep(150); } return null; })();
const zone = (await call("GET", "/zones"))[0];
await call("POST", `/zones/${zone.id}/input`, { id: inputId });
await import(fileUrl(`${WEB}/app.js`));
await sleep(1000);
await go("#/inputs"); await sleep(800);
check("the Inputs view has 'Recently heard', empty so far with a hint", /Recently heard/.test(text($(".history"))) && /show up here/.test(text($(".history"))));

const png = "iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAIAAAD91JpzAAAAFklEQVR4nGP4z8DwHwyBNIQBxlDmfwB/RQ/xp6YScQAAAABJRU5ErkJggg==";
meta({ title: "Morning Song", artist: "Early Band", album: "Dawn", player: "Spotify", art: png });
const rows = () => [...$$(".history .heard-row")];
check("a reported track appears by itself, under the phone's input", await until(() => rows().length === 1 && /Pixel/.test(text($(".history-group-head")))));
const r0 = () => rows()[0];
check("…with title, artist · album, the time, the app and its cover", /Morning Song/.test(text(r0())) && /Early Band · Dawn/.test(text(r0())) && /playing · Spotify/.test(text(r0())) && /\d\d:\d\d/.test(text(r0())) && await until(() => !!r0().querySelector("img")));
check("…marked as playing", r0().classList.contains("now"));
meta({ title: "Second Song", artist: "Early Band", album: "Dawn", player: "Spotify" });
check("the next track goes on top, the first one ends", await until(() => rows().length === 2 && /Second Song/.test(text(rows()[0])) && !rows()[1].classList.contains("now")));

// the detail
rows()[1].click();
const m = () => $(".modal.heard-modal");
check("a click opens the detail: input, zone, from", await until(() => !!m()) && /Pixel/.test(text(m())) && text(m()).includes(zone.name) && /Spotify/.test(text(m())));
const mb = [...m().querySelectorAll("a")].find((a) => /MusicBrainz/.test(text(a)));
check("…a MusicBrainz search for it, in a new tab", mb && mb.getAttribute("href").startsWith("https://musicbrainz.org/search?type=recording&query=Morning%20Song%20Early%20Band") && mb.target === "_blank");
[...m().querySelectorAll("button")].find((b) => text(b).includes("Delete")).click();
check("…Delete removes it", await until(() => !m() && rows().length === 1 && !/Morning Song/.test(text($(".history")))));

// Show more
for (let i = 0; i < 12; i++) { meta({ title: `Mix ${i}`, artist: "DJ" }); await sleep(120); }
await until(async () => (await call("GET", `/history?input=${encodeURIComponent(inputId)}&limit=200`)).length === 13);
await go("#/albums"); await go("#/inputs"); await sleep(900);
const before = rows().length;
const more = $(".history-more");
check("long histories offer 'Show more'", !!more && before === 13, before);

// how long it's kept
const keep = $(".history-keep select");
check("'Keep' offers forever down to 7 days, forever chosen", [...keep.options].map((o) => text(o)).join() === "Forever,1 year,90 days,30 days,7 days" && keep.value === "0");
keep.value = "30"; keep.dispatchEvent(new w.Event("change"));
check("…choosing 30 days saves it", await until(async () => (await call("GET", "/history/settings")).days === 30));

// clear an input
w.confirm = () => true;
[...$$(".history-group-head button")].find((b) => text(b) === "Clear").click();
check("Clear empties the input's history", await until(() => rows().length === 0 && /show up here/.test(text($(".history")))));

sock.destroy();
check("no JS errors", errors.length === 0, errors.join("\n"));
console.log(JSON.stringify({ failures }));
process.exit(0);
