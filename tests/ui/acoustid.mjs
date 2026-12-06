// UI test "acoustidgui" (recognition plan phase 4): Settings → Streaming and radio's AcoustID section (fpcalc
// found, the key saved and never shown, the silence settings); the Inputs view's per-input switch;
// "Listening…" while the first track plays, then the next track from the release in the player bar
// and Now Playing ("via AcoustID"). Fake fpcalc and services, a fake record on this server's input.
import "./lib.mjs";

const call = (method, path, body) => nativeFetch(`${BASE}/api${path}`, { method, headers: { "content-type": "application/json", ...authHeaders }, body: body ? JSON.stringify(body) : undefined }).then(async (r) => { const t = await r.text(); try { return JSON.parse(t); } catch { return t; } });
const until = async (cond, ms = 8000) => { for (let t = 0; t < ms; t += 50) { if (await cond()) return true; await sleep(50); } return !!(await cond()); };
await import(fileUrl(`${WEB}/app.js`));
await sleep(1000);

await go("#/settings/metadata"); await sleep(900);
const box = () => $("#acoustid");
check("Settings → Metadata and recognition has AcoustID: fpcalc found, a key field", /AcoustID/.test(text(box())) && /fpcalc \(Chromaprint\) found/.test(text(box())) && box().querySelector('input[type="password"]'));
box().querySelector('input[type="password"]').value = "test-key";
[...box().querySelectorAll("button")].find((b) => text(b) === "Save").click();
check("…the key saved: the field says so, the key never shows", await until(() => box()?.querySelector('input[type="password"]')?.placeholder === "A key is saved" && !text(box()).includes("test-key")));
check("…'on for every input' and the silence settings", /switch it off per input/.test(text(box())) && box().querySelector('input[aria-label="Silence threshold (dBFS)"]').value === "-50");

await go("#/inputs"); await sleep(900);
const toggle = () => $('li[data-input="local"] .recog-toggle');
check("the Inputs view has a recognition switch per input, on", !!toggle() && toggle().classList.contains("on"));

const zone = (await call("GET", "/zones"))[0];
w.localStorage.setItem("hearth.zone", zone.id);
await call("POST", `/zones/${zone.id}/input`, { id: "local" });
check("while the first track plays: 'Listening…' in the player bar", await until(() => /Listening…/.test(text($(".player")))), text($(".player")).slice(0, 200));
check("…then the next track from the record, shown as it starts, via AcoustID", await until(() => text($(".player")).includes("Song Two") && /Tone Band · Tones LP/.test(text($(".player"))) && /via AcoustID/.test(text($(".player"))), 16000), text($(".player")).slice(0, 200));
await go("#/now"); await sleep(700);
check("Now Playing shows it too", await until(() => text($(".np-title")) === "Song Two" && /via AcoustID/.test(text($(".np-quality")))));
check("…and 'Recently heard' has the first one", (await call("GET", "/history?input=local")).some((e) => e.title === "Song One"));

await go("#/inputs"); await sleep(700);
toggle().click();
check("switched off for the input", await until(async () => (await call("GET", "/recognition")).off.includes("local")) && await until(() => !toggle()?.classList.contains("on")));
check("…the player bar shows the plain input again", await until(() => !/Listening…|Song Two/.test(text($(".player"))), 10000), text($(".player")).slice(0, 200));
await call("POST", `/zones/${zone.id}/control`, { action: "stop" });

check("no JS errors", errors.length === 0, errors.join("\n"));
console.log(JSON.stringify({ failures }));
process.exit(0);
