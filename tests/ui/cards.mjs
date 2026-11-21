// UI test "cardsgui": theme looks of phase 2. Card styles (markup, attributes, style defaults),
// the per-browser cover size, the ambient background following the playing cover, wallpaper
// and font assets of a folder theme (Neon Tokyo), vinyl cards marking the playing album, tilt,
// the album header layer, and switching back clearing everything. jsdom computes no layout
// or pixels, so this checks attributes, variables and elements.
import "./lib.mjs";

// jsdom loads no images and has no FontFace: small stand-ins that record what the app asks for.
const images = [];
w.Image = class { set src(v) { this._src = v; images.push(v); setTimeout(() => this.onload?.(), 10); } get src() { return this._src; } };
globalThis.Image = w.Image;
const faces = [];
w.FontFace = class { constructor(family, source, desc) { Object.assign(this, { family, source, desc }); faces.push(this); } load() { return Promise.resolve(this); } };
const fontSet = new Set();
Object.defineProperty(w.document, "fonts", { value: { add: (f) => fontSet.add(f), delete: (f) => fontSet.delete(f) } });
globalThis.FontFace = w.FontFace;
w.confirm = () => true;

const nullZone = (await api("/zones")).find((z) => z.name === "Virtual Output 1");
w.localStorage.setItem("hearth.zone", nullZone.id);
await import(`${WEB}/app.js`);
await sleep(1000);
const root = w.document.documentElement;
const attr = (n) => root.getAttribute(`data-${n}`);
const cssVar = (n) => root.style.getPropertyValue(`--${n}`);

// ---- card markup (independent of the theme)
await go("#/albums"); await sleep(500);
const albums = await api("/albums");
const fl = albums.find((a) => a.title === "First Light");
let card = $(`.card[data-album="${fl.id}"]`);
check("album cards: cover inside a sleeve with a record", !!card?.querySelector(".sleeve > .disc") && !!card.querySelector(".sleeve > .art"));
check("cards carry a colour (from the title until the cover is known)", /^hsl\(|^rgb\(/.test(card?.style.getPropertyValue("--tint") || ""), card?.style.getPropertyValue("--tint"));

// ---- per-browser cover size
const sizeBtn = (l) => [...$$(".seg.grid-size button")].find((b) => text(b) === l);
check("size control in the Albums header", ["Auto", "S", "M", "L"].every((l) => sizeBtn(l)));
sizeBtn("L").click(); await sleep(100);
check("L → large covers, remembered", attr("grid-size") === "large" && w.localStorage.getItem("hearth.gridSize") === "large" && sizeBtn("L").classList.contains("on"));
sizeBtn("Auto").click(); await sleep(100);
check("Auto → the theme decides", !attr("grid-size") && w.localStorage.getItem("hearth.gridSize") === "");

// ---- picking themes and variants
async function pickTheme(theme, variant) {
  await go("#/settings/appearance"); await sleep(500);
  if (variant) {
    const item = $$(".theme-item").find((i) => text(i.querySelector(".theme-card")).includes(theme));
    [...item.querySelectorAll(".theme-variants button")].find((b) => text(b) === variant).click();
  } else {
    $$(".theme-card").find((c) => text(c).includes(theme)).click();
  }
  await sleep(400);
}

await pickTheme("Neon Tokyo", "Glass");
check("Glass: card, surface, background, header, hover", attr("card") === "glass" && attr("surface") === "glass" && attr("backdrop") === "ambient" && attr("album-header") === "hero" && attr("card-hover") === "glow",
  ["card", "surface", "backdrop", "album-header", "card-hover"].map(attr).join());
check("Glass: blur, opacity, grain, cover radius as variables", cssVar("blur") === "22px" && cssVar("surface-alpha") === "0.5" && cssVar("noise") === "0.05" && cssVar("cover-radius") === "8px",
  ["blur", "surface-alpha", "noise", "cover-radius"].map(cssVar).join());
check("background layers exist", $$("#backdrop .bd").length === 2);

// ambient: the playing cover fades in
const bdOn = () => $("#backdrop .bd.on");
await nativeFetch(`${BASE}/api/zones/${nullZone.id}/queue`, { method: "POST", headers: { "content-type": "application/json", ...authHeaders }, body: JSON.stringify({ album_id: fl.id, mode: "replace" }) });
let on = null;
for (let i = 0; i < 30 && !on; i++) { await sleep(150); on = bdOn(); }
check("ambient: playing cover shown behind the app", on && on.style.backgroundImage.includes(`/api/albums/${fl.id}/art`), on?.style.backgroundImage);
check("…preloaded before the cross-fade", images.some((u) => u.includes(`/api/albums/${fl.id}/art`)));
const firstLayer = on;

// vinyl: the playing album's card is marked
await pickTheme("Neon Tokyo", "Vinyl Bar");
check("Vinyl Bar: vinyl cards, soft surface, wallpaper, serif, own colours", attr("card") === "vinyl" && attr("surface") === "soft" && attr("backdrop") === "image" && attr("font") === "serif" && cssVar("accent") === "#FF9F43",
  ["card", "surface", "backdrop", "font"].map(attr).join() + " " + cssVar("accent"));
check("vinyl: no hover effect by default (the record slides instead)", attr("card-hover") === "none");
check("ambient layers cleared when the background isn't ambient", !bdOn() && !firstLayer.style.backgroundImage);
await go("#/albums"); await sleep(400);
card = $(`.card[data-album="${fl.id}"]`);
check("vinyl: the playing album's card spins", card?.classList.contains("playing") && $$(".card.playing").length === 1);
await control2("stop"); await sleep(600);
await nativeFetch(`${BASE}/api/zones/${nullZone.id}/queue`, { method: "DELETE", headers: authHeaders }).catch(() => {});

// wallpaper asset of the folder theme
await pickTheme("Neon Tokyo", "Night Market");
check("Night Market: cover wall with text on hover, zoom, small covers", attr("card") === "wall" && attr("card-title") === "hover" && attr("card-hover") === "zoom" && attr("card-size") === "small",
  ["card", "card-title", "card-hover", "card-size"].map(attr).join());
check("wallpaper URL built from the theme id and asset name", cssVar("backdrop-image") === 'url("/api/themes/neon-tokyo/wallpaper.webp")', cssVar("backdrop-image"));
const st = JSON.parse(w.localStorage.getItem("hearth.theme"));
check("first-paint copy includes the wallpaper", st.vars["backdrop-image"]?.includes("wallpaper.webp") && st.attrs.card === "wall");

// font asset: Hologram uses the shipped font for headings
await pickTheme("Neon Tokyo", "Hologram");
check("Hologram: floating cards, tilt, reflection, centred header, outline", attr("card") === "floating" && attr("card-hover") === "tilt" && attr("reflection") === "true" && attr("album-header") === "centred" && attr("surface") === "outline");
check("heading font from the theme folder", attr("heading-font") === "file" && [...fontSet].some((f) => f.family === "Hearth Theme" && f.source.includes("/api/themes/neon-tokyo/font.woff2")),
  faces.map((f) => f.source).join());
check("…and remembered for first paint", JSON.parse(w.localStorage.getItem("hearth.theme")).fonts?.regular === "/api/themes/neon-tokyo/font.woff2");

// tilt follows the pointer (one shared listener)
await go("#/albums"); await sleep(400);
const sl = $(".card .sleeve");
sl.getBoundingClientRect = () => ({ left: 0, top: 0, width: 200, height: 200, right: 200, bottom: 200 });
sl.querySelector(".art").dispatchEvent(new w.MouseEvent("pointermove", { bubbles: true, clientX: 150, clientY: 50 }));
// jsdom's MouseEvent has no pointerType; the app only tilts for mice
check("tilt ignores non-mouse pointers", !sl.style.getPropertyValue("--ry"));
const ev = new w.MouseEvent("pointermove", { bubbles: true, clientX: 150, clientY: 50 });
Object.defineProperty(ev, "pointerType", { value: "mouse" });
sl.querySelector(".art").dispatchEvent(ev);
check("tilt: rotation and sheen position from the pointer", sl.style.getPropertyValue("--ry") === "4.00deg" && sl.style.getPropertyValue("--rx") === "4.00deg" && sl.style.getPropertyValue("--mx") === "75.0%",
  ["--rx", "--ry", "--mx"].map((v) => sl.style.getPropertyValue(v)).join());

// album header: a blurred cover layer for the hero style
await go(`#/album/${fl.id}`); await sleep(400);
const bg = $(".album-head .head-bg");
check("album header has the cover layer", bg && bg.style.backgroundImage.includes(`/api/albums/${fl.id}/art`), bg?.style.backgroundImage);

// bundled single-file themes with looks
await pickTheme("Halo");
check("Halo: spotlight cards, soft surface, rounded, spacious", attr("card") === "spotlight" && attr("surface") === "soft" && attr("font") === "rounded" && attr("density") === "spacious");
check("…and the theme font is gone", fontSet.size === 0 && attr("heading-font") === null);
await pickTheme("Gallery");
check("Gallery (light): cover wall, centred header", attr("card") === "wall" && attr("album-header") === "centred" && root.dataset.theme === "light");

// back to a plain theme: nothing left over
await pickTheme("Dracula");
const leftovers = ["card", "surface", "backdrop", "album-header", "card-hover", "card-title", "card-size", "reflection", "heading-font", "font", "border", "shadow"].filter((a) => attr(a) !== null);
check("a v1 theme clears every look attribute", leftovers.length === 0, leftovers.join());
check("…and variables", !cssVar("backdrop-image") && !cssVar("blur") && !cssVar("cover-radius"));

check("no JS errors", errors.length === 0, errors.join("\n"));
console.log(JSON.stringify({ failures }));
process.exit(0);
