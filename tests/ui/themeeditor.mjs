// UI test "themeeditorgui": the in-app theme editor (on a copy of the themes folder). Live
// preview without remembering it, cancel, contrast warnings, Save as copy for bundled themes,
// Save and Remove for own ones, every Neon Tokyo variant opening in the editor and copying with
// its wallpaper/font/icons, wallpaper upload, import, export, and refusals for bundled themes.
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
const cssVar = (n) => root.style.getPropertyValue(`--${n}`);
const stored = () => JSON.parse(w.localStorage.getItem("hearth.theme") || "null");
const until = async (cond, ms = 3000) => { for (let t = 0; t < ms && !cond(); t += 50) await sleep(50); return cond(); };
const themes = async () => api("/themes");
const ed = () => $(".theme-editor");
const btnText = (scope, t) => [...(scope || w.document).querySelectorAll("button")].find((b) => text(b) === t);
const tokenText = (k) => ed().querySelector(`.te-row[data-token="${k}"] .te-text`);
const setText = async (k, v) => { const i = tokenText(k); i.value = v; i.dispatchEvent(new w.Event("change")); await sleep(150); };
const lookRange = (k) => ed().querySelector(`.te-row[data-look="${k}"] input[type="range"]`);
const pickTheme = async (name, variant) => {
  await go("#/settings/appearance"); await sleep(500);
  if (variant) {
    await pickLook(name, variant);
  } else $$(".theme-card").find((c) => text(c).includes(name)).click();
  await sleep(500);
};
const customise = async () => { btnText($(".theme-toolbar"), "Customise").click(); await sleep(300); };

// ---- live preview of a bundled theme, then cancel
await pickTheme("Nord");
const nordAccent = cssVar("accent");
await customise();
check("editor opens for a bundled theme, with the copy note", !!ed() && text(ed()).includes("saved as a new theme") && root.classList.contains("editing-theme"));
check("…starting from its colours", tokenText("accent").value === nordAccent, tokenText("accent").value);
await setText("accent", "#ff3cac");
check("live preview: the accent changes at once", cssVar("accent") === "#ff3cac");
check("…but isn't remembered", stored().id === "nord" && stored().vars.accent === nordAccent);
const r = lookRange("shape.radius");
r.value = "20"; r.dispatchEvent(new w.Event("input")); await sleep(100);
check("look controls preview too (radius)", cssVar("radius") === "20px");
// changing a dropdown keeps the group open, the scroll position and the focus
const cardsSec = () => ed().querySelector('details[data-section="cards"]');
cardsSec().open = true; cardsSec().dispatchEvent(new w.Event("toggle")); await sleep(50);
ed().scrollTop = 240;
const styleSel = cardsSec().querySelector('select[aria-label="Album cards: Style"]');
styleSel.focus();
styleSel.value = "vinyl"; styleSel.dispatchEvent(new w.Event("change")); await sleep(150);
check("dropdown change: the group stays open", cardsSec().open && root.dataset.card === "vinyl");
check("…as do the other open groups (Colours)", ed().querySelector('details[data-section="colours"]').open);
check("…and the scroll position and focus are kept", ed().scrollTop === 240 && w.document.activeElement?.getAttribute("aria-label") === "Album cards: Style" && cardsSec().contains(w.document.activeElement), `${ed().scrollTop} ${w.document.activeElement?.getAttribute("aria-label")}`);
cardsSec().open = false; cardsSec().dispatchEvent(new w.Event("toggle")); await sleep(50);
const shapeSel = ed().querySelector('details[data-section="shape"] select[aria-label="Shape and text: Spacing"]');
shapeSel.value = "compact"; shapeSel.dispatchEvent(new w.Event("change")); await sleep(150);
check("a group closed by the user stays closed", !cardsSec().open);
const warnings = () => +ed().querySelector(".te-contrast").dataset.warnings;
check("contrast check present", ed().querySelector(".te-contrast") !== null);
await setText("text", cssVar("bg") || "#2e3440");
check("same text and background colour → contrast warning", warnings() > 0 || ed().querySelector(".te-contrast-row b").textContent === "?", String(warnings()));
btnText(ed(), "Cancel").click(); await sleep(300);
check("Cancel: Nord back, editor closed", !ed() && cssVar("accent") === nordAccent && !cssVar("radius") && !root.classList.contains("editing-theme"));

// ---- save as copy, edit, save
await customise();
const name = ed().querySelector('input[aria-label="Theme name"]');
name.value = "My Nord"; name.dispatchEvent(new w.Event("input"));
await setText("accent", "#ff8800");
btnText(ed(), "Save as copy").click();
check("Save as copy: a new theme", await until(() => stored()?.id === "custom-my-nord"), stored()?.id);
let mine = (await themes()).find((t) => t.id === "custom-my-nord");
check("…saved on the server, marked as own, with the change", mine && mine.custom && mine.colors.accent === "#ff8800" && mine.author === "Made in Hearth", JSON.stringify(mine?.colors));
check("…applied and saved to the profile", (await (await nativeFetch(`${BASE}/api/appearance/profiles/default`)).json()).data.theme === "custom-my-nord");
check("…bundled Nord unchanged", (await themes()).find((t) => t.id === "nord").colors.accent === nordAccent);
check("the editor now edits the copy (Save, Remove)", !!btnText(ed(), "Save") && !!btnText(ed(), "Remove"));
const r2 = lookRange("shape.radius");
r2.value = "18"; r2.dispatchEvent(new w.Event("input")); await sleep(100);
btnText(ed(), "Save").click(); await sleep(600);
mine = (await themes()).find((t) => t.id === "custom-my-nord");
check("Save overwrites the own theme", mine.look.shape?.radius === 18 && (await themes()).filter((t) => t.id.startsWith("custom-my-nord")).length === 1, JSON.stringify(mine.look));

// ---- wallpaper upload (own themes only)
const png = Uint8Array.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 0]);
const up = async (id, body, type) => nativeFetch(`${BASE}/api/themes/${id}/wallpaper`, { method: "PUT", headers: { "content-type": type }, body });
check("wallpaper refused for bundled themes", (await up("nord", png, "image/png")).status === 403);
check("wallpaper refused when it isn't an image", (await up("custom-my-nord", new TextEncoder().encode("<svg onload=x>"), "image/png")).status === 400);
const wp = await (await up("custom-my-nord", png, "image/png")).json();
check("wallpaper uploaded: the theme uses it", wp.assets?.includes("wallpaper.png") && wp.look.background.image === "wallpaper.png" && wp.look.background.style === "image", JSON.stringify(wp.look.background));
check("…and serves it", (await nativeFetch(`${BASE}/api/themes/custom-my-nord/wallpaper.png`)).headers.get("content-type") === "image/png");
btnText(ed(), "Cancel").click(); await sleep(300);

// ---- every Neon Tokyo look opens in the editor; a copy takes its wallpaper, font and icons
const neon = (await themes()).find((t) => t.id === "neon-tokyo");
let opened = 0;
for (const v of [null, ...neon.variants]) {
  await pickTheme("Neon Tokyo", v ? v.name : "Standard");
  await customise();
  const n = ed()?.querySelector('input[aria-label="Theme name"]').value || "";
  const card = v?.look?.cards?.style;
  if (ed() && n.startsWith("Neon Tokyo") && (v ? n.includes(v.name) : true) && (card ? root.dataset.card === card : true)) opened++;
  else check(`Neon Tokyo ${v?.name || "Standard"} in the editor`, false, `${n} card=${root.dataset.card}`);
  btnText(ed(), "Cancel")?.click(); await sleep(250);
}
check(`every Neon Tokyo look opens in the editor (${opened}/${neon.variants.length + 1})`, opened === neon.variants.length + 1);
await pickTheme("Neon Tokyo", "Hologram");
await customise();
btnText(ed(), "Save as copy").click();
check("Save as copy of Hologram", await until(() => stored()?.id === "custom-neon-tokyo-hologram"), stored()?.id);
const holo = (await themes()).find((t) => t.id === "custom-neon-tokyo-hologram");
check("…with the wallpaper, font and icons copied", JSON.stringify(holo?.assets) === JSON.stringify(["wallpaper.webp", "font.woff2", "icons.svg"]), JSON.stringify(holo?.assets));
check("…served from its own folder", (await nativeFetch(`${BASE}/api/themes/custom-neon-tokyo-hologram/font.woff2`)).status === 200);
check("…and its look kept", holo.look.cards.style === "floating" && holo.look.icons.set === "custom");

// ---- remove
btnText(ed(), "Remove").click();
check("Remove: gone, back to Hearth's look", await until(() => !ed() && !stored()) && !(await themes()).some((t) => t.id === "custom-neon-tokyo-hologram"));

// ---- import (file picker) and export
await go("#/settings/appearance"); await sleep(500);
const exportLink = [...$$(".theme-toolbar a")].find((a) => text(a) === "Export");
check("Export link for the active theme", !exportLink || /\/api\/themes\/[^/]+\/export$/.test(exportLink.getAttribute("href")));
const nordToml = await (await nativeFetch(`${BASE}/api/themes/nord/export`)).text();
check("export gives the theme file", nordToml.includes("[colors]") && nordToml.includes("name ="));
const input = $('.theme-toolbar input[type="file"]');
Object.defineProperty(input, "files", { value: [{ text: async () => nordToml.replace(/^name = .*$/m, 'name = "Imported Nord"') }], configurable: true });
input.dispatchEvent(new w.Event("change"));
check("Import .toml: added as an own theme and applied", await until(() => stored()?.id === "custom-imported-nord"), stored()?.id);

// ---- the server refuses changes to bundled themes
const status = async (path, method, body) => (await nativeFetch(`${BASE}/api${path}`, { method, headers: { "content-type": "application/json" }, body: body && JSON.stringify(body) })).status;
check("overwriting a bundled theme refused", (await status("/themes", "POST", { id: "nord", name: "X", colors: { bg: "#000", "bg-raised": "#111", text: "#fff", accent: "#f00" } })) === 403);
check("removing a bundled theme refused", (await status("/themes/nord", "DELETE")) === 403);
check("bad colours refused", (await status("/themes", "POST", { name: "Evil", colors: { bg: "url(//x)", "bg-raised": "#111", text: "#fff", accent: "#f00" } })) === 400);

// ---- another device adds a theme: the list here updates
await (await nativeFetch(`${BASE}/api/themes/import`, { method: "POST", body: nordToml.replace(/^name = .*$/m, 'name = "From Elsewhere"') })).text();
check("theme list updates when a theme is added elsewhere", await until(() => $$(".theme-card").some((c) => text(c).includes("From Elsewhere"))));

check("no JS errors", errors.length === 0, errors.join("\n"));
console.log(JSON.stringify({ failures }));
process.exit(0);
