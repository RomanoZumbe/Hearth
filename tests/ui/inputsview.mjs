// UI test "inputsviewgui" (UI plan phase 1): live inputs have their own view. Without any
// inputs it explains how to get some; Radio has no inputs section; a sidebar order saved
// before the Inputs view existed gets Inputs right after Radio; Inputs can be the start page.
import "./lib.mjs";

w.FontFace = class { constructor(f, s, d) { Object.assign(this, { family: f, source: s, desc: d }); } load() { return Promise.resolve(this); } };
globalThis.FontFace = w.FontFace;
Object.defineProperty(w.document, "fonts", { value: { add() {}, delete() {} } });
// a sidebar order from before Inputs existed: Radio moved to the top
w.localStorage.setItem("hearth.layout", JSON.stringify({ nav: { order: ["radio", "albums", "artists", "search", "playlists", "tags", "queue", "zones", "eq", "settings"] } }));
w.history.replaceState(null, "", "/");
await import(fileUrl(`${WEB}/app.js`));
await sleep(1500);
const until = async (cond, ms = 4000) => { for (let t = 0; t < ms && !cond(); t += 50) await sleep(50); return cond(); };
const navIds = () => $$("#nav a[data-route]").filter((a) => !a.hidden).map((a) => a.dataset.route);

check("old sidebar order: Inputs right after Radio", await until(() => navIds()[0] === "radio" && navIds()[1] === "inputs"), navIds());
const link = $('#nav a[data-route="inputs"]');
check("…its link with the microphone icon", link?.getAttribute("href") === "#/inputs" && link.querySelector("use")?.getAttribute("href") === "#i-mic");

await go("#/inputs"); await sleep(500);
check("the Inputs view", text($(".view-head h1")) === "Inputs");
check("…the nav marks it", $('#nav a[data-route="inputs"]').classList.contains("active"), $('#nav a[data-route="inputs"]').className);
check("…without inputs: how to get some", !!$(".inputs-empty") && !!$('.inputs-empty a[href="#/settings/devices"]'), text($(".live-inputs")));

await go("#/radio"); await sleep(800);
check("Radio: no inputs section, no link while there are none", !$(".live-inputs") && $(".inputs-link")?.hidden === true);
check("…still internet radio", text(w.document.querySelector("#view")).includes("Internet radio"));

await go("#/settings/layout"); await sleep(600);
const start = $$("select").find((s) => [...s.options].some((o) => o.value === "now") && [...s.options].some((o) => o.value === "albums"));
check("Inputs can be the start page", !!start && [...start.options].some((o) => o.value === "inputs" && o.textContent === "Inputs"));
start.value = "inputs"; start.dispatchEvent(new w.Event("change"));
const profile = async () => (await (await nativeFetch(`${BASE}/api/appearance/profiles/default`, { headers: authHeaders })).json()).data;
let saved = null;
for (let i = 0; i < 40 && saved?.layout?.start !== "inputs"; i++) { await sleep(100); saved = await profile(); }
check("…saved on the server (it knows the Inputs view)", saved?.layout?.start === "inputs", saved?.layout);
check("…the sidebar still shows Inputs after Radio", navIds()[0] === "radio" && navIds()[1] === "inputs", navIds());

check("no JS errors", errors.length === 0, errors.join("\n"));
console.log(JSON.stringify({ failures }));
process.exit(0);
