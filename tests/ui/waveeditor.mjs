// UI test "waveeditorgui": the wave theme editor (wave bar plan, phase 6), on a copy of the
// themes folder. Customise a bundled wave theme with a live preview (the playing player bar and
// the editor's previews draw the draft), Cancel, Save as copy (a custom-… wave theme, used by the
// place), Save again, own colours and effects, Export, Import and Remove.
import "./lib.mjs";

w.confirm = () => true;
w.prompt = () => null;
// recording canvas (jsdom has none): drawing calls per canvas, 400×56 CSS px
const calls = new WeakMap();
const recorder = (canvas) => {
  const log = [];
  calls.set(canvas, log);
  return new Proxy({}, {
    get(_, k) {
      if (k === "createLinearGradient" || k === "createRadialGradient") return () => ({ addColorStop() {} });
      return (...a) => { log.push([k, ...a]); };
    },
    set(_, k, v) { log.push(["set", k, v]); return true; },
  });
};
w.HTMLCanvasElement.prototype.getContext = function () { this._ctx ??= recorder(this); return this._ctx; };
Object.defineProperty(w.HTMLCanvasElement.prototype, "clientWidth", { get() { return 400; } });
Object.defineProperty(w.HTMLCanvasElement.prototype, "clientHeight", { get() { return 56; } });
const drawn = (c) => (c && calls.get(c)) || [];
const clear = (c) => { const l = c && calls.get(c); if (l) l.length = 0; };

const zone = (await api("/zones")).find((z) => z.name === "Virtual Output 1");
w.localStorage.setItem("hearth.zone", zone.id);
await nativeFetch(`${BASE}/api/appearance/profiles/default`, { method: "PUT", headers: { "content-type": "application/json", ...authHeaders }, body: JSON.stringify({ data: { wave: { now: { source: "plain" }, bar: { source: "live", theme: "hearth" } } } }) });
await import(fileUrl(`${WEB}/app.js`));
await sleep(1500);
const until = async (cond, ms = 5000) => { for (let t = 0; t < ms && !(await cond()); t += 50) await sleep(50); return cond(); };
const waves = async () => api("/waves");
const wave = () => JSON.parse(w.localStorage.getItem("hearth.wave") || "{}");
const profile = async () => (await (await nativeFetch(`${BASE}/api/appearance/profiles/default`, { headers: authHeaders })).json()).data;
const ed = () => $(".wave-editor");
const btn = (scope, t) => [...(scope || w.document).querySelectorAll("button")].find((b) => text(b) === t);
const toolbar = () => $('.wave-toolbar[data-place="bar"]');
const sel = (label) => ed()?.querySelector(`select[aria-label="${label}"]`);
const pick = async (label, v) => { const s = sel(label); s.value = v; s.dispatchEvent(new w.Event("change")); await sleep(250); };
const range = async (label, v) => { const r = ed().querySelector(`input[type="range"][aria-label="${label}"]`); r.value = String(v); r.dispatchEvent(new w.Event("input")); await sleep(100); };
const barWf = () => $(".seek-wrap canvas.seek-wf");
const blocks = (c) => drawn(c).filter((x) => x[0] === "roundRect").length;
const curves = (c) => drawn(c).some((x) => x[0] === "quadraticCurveTo");

// play, so the player bar draws the live wave
const album = (await api("/albums")).find((a) => a.title === "Long Tones");
await nativeFetch(`${BASE}/api/zones/${zone.id}/queue`, { method: "POST", headers: { "content-type": "application/json", ...authHeaders }, body: JSON.stringify({ album_id: album.id, mode: "replace" }) });
await go("#/settings/appearance"); await sleep(1500);
check("player bar draws Hearth's live line", await until(() => curves(barWf())), drawn(barWf()).length);

// ---- customise a bundled wave theme: live preview, cancel
btn(toolbar(), "Customise").click(); await sleep(400);
check("editor opens for a bundled wave theme, with the copy note", !!ed() && text(ed()).includes("saved as a new wave theme") && ed().querySelector('input[aria-label="Wave theme name"]').value === "Hearth");
check("…with previews of both sources", [...ed().querySelectorAll("canvas.we-preview")].every((c) => drawn(c).length > 3) && ed().querySelectorAll("canvas.we-preview").length === 2);
check("…and the groups Shape, Colours, Effects", ["shape", "colors", "effects"].every((s) => ed().querySelector(`details[data-section="${s}"]`)));
await pick("Shape: Renderer", "blocks");
await pick("Shape: Live wave renderer", "blocks");
await sleep(200);
check("editor previews draw the draft (blocks)", [...ed().querySelectorAll("canvas.we-preview")].every((c) => blocks(c) > 20));
clear(barWf()); await sleep(700);
check("…and so does the playing player bar (live preview)", blocks(barWf()) > 20 && !curves(barWf()), `${blocks(barWf())} blocks`);
btn(ed(), "Cancel").click(); await sleep(300);
clear(barWf()); await sleep(700);
check("Cancel: editor closed, Hearth's line again, nothing saved", !ed() && curves(barWf()) && !(await waves()).some((x) => x.custom) && wave().bar?.theme === "hearth");

// ---- save as copy with own colours and effects
btn(toolbar(), "Customise").click(); await sleep(400);
const name = ed().querySelector('input[aria-label="Wave theme name"]');
name.value = "My Wave"; name.dispatchEvent(new w.Event("input"));
await pick("Shape: Renderer", "blocks");
ed().querySelector('details[data-section="colors"]').open = true;
await pick("Colours: Played", "#custom");
const own = ed().querySelector('input[type="color"][aria-label="Colours: Played (own colour)"]');
check("own colour: a colour picker appears", !!own);
own.value = "#00ff00"; own.dispatchEvent(new w.Event("input")); await sleep(100);
await pick("Colours: Rest", "text-2");
ed().querySelector('details[data-section="effects"]').open = true;
await range("Effects: Sparks", 0.5);
await range("Effects: Shimmer", 0.25);
btn(ed(), "Save as copy").click();
check("Save as copy: a new wave theme", await until(async () => (await waves()).some((x) => x.id === "custom-my-wave")));
let mine = (await waves()).find((x) => x.id === "custom-my-wave");
check("…with the draft's look", mine.custom && mine.look.shape.renderer === "blocks" && mine.look.colors.played === "#00ff00" && mine.look.colors.rest === "text-2" && mine.look.effects.sparks === 0.5 && mine.look.effects.shimmer === 0.25, JSON.stringify(mine.look));
check("…used by the player bar and saved to the profile", await until(async () => wave().bar?.theme === "custom-my-wave" && (await profile()).wave?.bar?.theme === "custom-my-wave"));
check("…the editor now edits the copy (Save, Remove)", text(ed()).includes("Edit wave theme") && !!btn(ed(), "Save") && !!btn(ed(), "Remove"));
check("bundled Hearth unchanged", (await waves()).find((x) => x.id === "hearth").look.shape.renderer === "mirror-bars");
await range("Shape: Gap", 3);
btn(ed(), "Save").click(); await sleep(600);
mine = (await waves()).find((x) => x.id === "custom-my-wave");
check("Save overwrites it", mine.look.shape.gap === 3 && (await waves()).filter((x) => x.id.startsWith("custom-my-wave")).length === 1, JSON.stringify(mine.look.shape));
btn(ed(), "Cancel").click(); await sleep(400);
check("closing keeps the saved one in use", !ed() && wave().bar?.theme === "custom-my-wave");

// ---- export / import
await go("#/settings/appearance"); await sleep(600);
const exp = toolbar().querySelector("a");
check("Export link for the place's wave theme", exp && exp.getAttribute("href") === "/api/waves/custom-my-wave/export", exp?.getAttribute("href"));
const toml = await (await nativeFetch(`${BASE}${exp.getAttribute("href")}`)).text();
check("…gives its file", toml.includes('name = "My Wave"') && toml.includes('renderer = "blocks"'));
const input = toolbar().querySelector('input[type="file"]');
Object.defineProperty(input, "files", { value: [{ text: async () => toml.replace('name = "My Wave"', 'name = "Imported Wave"') }], configurable: true });
input.dispatchEvent(new w.Event("change"));
check("Import: added and used by the place", await until(async () => wave().bar?.theme === "custom-imported-wave" && (await waves()).some((x) => x.id === "custom-imported-wave")));

// ---- remove
await go("#/settings/appearance"); await sleep(600);
check("own wave theme: Edit button", !!btn(toolbar(), "Edit wave theme"));
btn(toolbar(), "Edit wave theme").click(); await sleep(400);
btn(ed(), "Remove").click();
check("Remove: gone, the place falls back to Hearth", await until(async () => !ed() && !(await waves()).some((x) => x.id === "custom-imported-wave") && wave().bar?.theme === "hearth"));

await nativeFetch(`${BASE}/api/zones/${zone.id}/control`, { method: "POST", headers: { "content-type": "application/json", ...authHeaders }, body: JSON.stringify({ action: "stop" }) });
check("no JS errors", errors.length === 0, errors.join("\n"));
console.log(JSON.stringify({ failures }));
process.exit(0);
