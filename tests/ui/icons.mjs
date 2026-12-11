// UI test "iconsgui": icon sets. Settings → Appearance → Icons switches between Hearth's own
// set, generated bold/thin versions, Lucide, and a theme's own (sanitised) icons.svg; symbols a
// set lacks stay Hearth's; the brand flame never changes; switching back restores Hearth's set
// exactly; the choice is saved to the appearance profile and follows it.
import "./lib.mjs";

w.FontFace = class { constructor(f, s, d) { Object.assign(this, { family: f, source: s, desc: d }); } load() { return Promise.resolve(this); } };
globalThis.FontFace = w.FontFace;
Object.defineProperty(w.document, "fonts", { value: { add() {}, delete() {} } });
w.Image = class { set src(v) { setTimeout(() => this.onload?.(), 5); } };
globalThis.Image = w.Image;
w.confirm = () => true;

await import(fileUrl(`${WEB}/app.js`));
await sleep(1200);
const root = w.document.documentElement;
const sym = (id) => w.document.querySelector(`#icon-sprite symbol[id="${id}"]`);
const base = new Map([...w.document.querySelectorAll("#icon-sprite symbol[id]")].map((s) => [s.id, s.outerHTML]));
const until = async (cond, ms = 3000) => { for (let t = 0; t < ms && !cond(); t += 50) await sleep(50); return cond(); };
const profile = async () => (await (await nativeFetch(`${BASE}/api/appearance/profiles/default`, { headers: authHeaders })).json()).data;

check("Hearth's set by default", root.dataset.iconSet === "hearth" && base.size === 74, `${root.dataset.iconSet} ${base.size}`);
await go("#/settings/appearance"); await sleep(600);
const btn = (set) => $(`.seg.icon-set button[data-set="${set}"]`);
check("icon set picker with all sets", ["", "hearth", "hearth-bold", "hearth-thin", "lucide"].every((v) => btn(v)) && btn("").classList.contains("on"));
check("preview row of icons", $$(".icon-preview svg use").length >= 12);

btn("hearth-thin").click();
check("Thin: strokes scaled down", await until(() => sym("i-shuffle")?.getAttribute("stroke-width") === "1.30"), sym("i-shuffle")?.getAttribute("stroke-width"));
check("…zone icons too", sym("z-sofa").getAttribute("stroke-width") === "1.17", sym("z-sofa").getAttribute("stroke-width"));
for (let i = 0; i < 60 && (await profile()).icon_set !== "hearth-thin"; i++) await sleep(50);
check("…saved to the profile", (await profile()).icon_set === "hearth-thin");
btn("hearth-bold").click();
check("Bold: from Hearth's widths, not the thin ones", await until(() => sym("i-shuffle")?.getAttribute("stroke-width") === "2.60"), sym("i-shuffle")?.getAttribute("stroke-width"));
check("the brand flame never changes", sym("i-flame").outerHTML === base.get("i-flame"));

btn("lucide").click();
check("Lucide: symbols replaced", await until(() => root.dataset.iconSet === "lucide" && sym("i-eq")?.querySelectorAll("path").length === 9), sym("i-eq")?.innerHTML.slice(0, 80));
check("…zone icons too", sym("z-sofa").outerHTML !== base.get("z-sofa") && sym("i-play").getAttribute("fill") === "currentColor");
check("…flame kept, nothing lost", sym("i-flame").outerHTML === base.get("i-flame") && w.document.querySelectorAll("#icon-sprite symbol[id]").length === base.size);
check("icons on the page still point at the sprite", $$(".icon-preview use").every((u) => /^#i-/.test(u.getAttribute("href"))));

btn("hearth").click();
check("back to Hearth: every symbol exactly as before", await until(() => root.dataset.iconSet === "hearth") && [...base].every(([id, html]) => sym(id)?.outerHTML === html));

// a theme's own icons (Neon Tokyo Glass) when the browser follows the theme
btn("").click(); await sleep(300);
const pick = async (variant) => {
  await pickLook("Neon Tokyo", variant);
  await sleep(600);
};
await pick("Glass");
check("theme's own icons: duotone symbols in", await until(() => root.dataset.iconSet === "custom" && !!sym("i-play")?.querySelector('[class="a1"]')), sym("i-play")?.innerHTML.slice(0, 120));
check("…sanitised file from the server, symbols it lacks stay Hearth's", sym("i-gear").outerHTML === base.get("i-gear") && sym("i-eq").outerHTML === base.get("i-eq"));
check("…the picker names it", text(btn("")).includes("its own icons"));
await pick("Thin Lines");
check("Thin Lines variant: thin set from the theme", await until(() => root.dataset.iconSet === "hearth-thin" && sym("i-play").outerHTML === base.get("i-play")));
await pick("Lucide");
check("Lucide variant", await until(() => root.dataset.iconSet === "lucide"));
btn("hearth-bold").click();
check("the browser's choice wins over the theme's", await until(() => root.dataset.iconSet === "hearth-bold"));
btn("").click();
check("…and From the theme gives it back", await until(() => root.dataset.iconSet === "lucide"));
$$(".theme-card").find((c) => text(c).includes("Dracula")).click();
check("a theme without icons → Hearth's", await until(() => root.dataset.iconSet === "hearth") && [...base].every(([id, html]) => sym(id)?.outerHTML === html));

// another device on the same profile picks an icon set (once this browser's changes are saved)
for (let i = 0; i < 60 && (await profile()).theme !== "dracula"; i++) await sleep(50);
await nativeFetch(`${BASE}/api/appearance/profiles/default`, { method: "PUT", headers: { "content-type": "application/json", ...authHeaders }, body: JSON.stringify({ data: { icon_set: "hearth-thin" } }) });
check("profile change applies live", await until(() => root.dataset.iconSet === "hearth-thin" && w.localStorage.getItem("hearth.iconSet") === "hearth-thin"), JSON.stringify([root.dataset.iconSet, w.localStorage.getItem("hearth.iconSet"), (await profile()).icon_set, (await profile()).theme]));
check("…and the picker shows it", await until(() => btn("hearth-thin")?.classList.contains("on")));

check("no JS errors", errors.length === 0, errors.join("\n"));
console.log(JSON.stringify({ failures }));
process.exit(0);
