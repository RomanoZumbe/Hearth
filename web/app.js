// Hearth web client. No build step: plain ES module, talks to /api and /api/ws.
import * as Wave from "./wave.js";
import * as Vu from "./vu.js";
import * as Plugins from "./plugins.js";

// ---------- helpers ----------
const $ = (sel, root = document) => root.querySelector(sel);

/** Create an element. Children may be nodes, strings, arrays, or null. Text is never parsed as HTML. */
/** Replace an element's children, leaving out null/false ones (the DOM's replaceChildren
 *  would print them as text). */
function fillWith(el, ...kids) {
  el.replaceChildren(...kids.flat(Infinity).filter((k) => k != null && k !== false));
}
function h(tag, attrs = {}, ...children) {
  const el = document.createElementNS(
    tag === "svg" || tag === "use" ? "http://www.w3.org/2000/svg" : "http://www.w3.org/1999/xhtml",
    tag,
  );
  for (const [k, v] of Object.entries(attrs || {})) {
    if (v == null || v === false) continue;
    if (k.startsWith("on") && typeof v === "function") el.addEventListener(k.slice(2), v);
    else if (k === "class") el.setAttribute("class", v);
    else if (k === "style" && typeof v === "object") Object.assign(el.style, v);
    else if (k in el && typeof v !== "string" && tag !== "svg" && tag !== "use") el[k] = v;
    else el.setAttribute(k, v === true ? "" : v);
  }
  for (const c of children.flat(Infinity)) {
    if (c == null || c === false) continue;
    el.append(c instanceof Node ? c : String(c));
  }
  return el;
}
const icon = (name) => h("svg", {}, h("use", { href: `#i-${name}` }));

const fmtTime = (ms) => {
  if (ms == null || !isFinite(ms)) return "–:––";
  const s = Math.max(0, Math.floor(ms / 1000));
  const hh = Math.floor(s / 3600), mm = Math.floor((s % 3600) / 60), ss = String(s % 60).padStart(2, "0");
  return hh ? `${hh}:${String(mm).padStart(2, "0")}:${ss}` : `${mm}:${ss}`;
};
const fmtLong = (ms) => {
  if (ms > 0 && ms < 60000) return "<1 min";
  const m = Math.round(ms / 60000);
  return m >= 60 ? `${Math.floor(m / 60)} h ${m % 60} min` : `${m} min`;
};
const fmtRate = (r) => (r % 1000 === 0 ? `${r / 1000}` : (r / 1000).toFixed(1)) + " kHz";

function hashHue(str) {
  let x = 0;
  for (const ch of str) x = (x * 31 + ch.codePointAt(0)) >>> 0;
  return x % 360;
}
function initials(str) {
  const words = (str || "?").replace(/^(the|a|an)\s+/i, "").split(/\s+/).filter(Boolean);
  return (words.slice(0, 2).map((w) => [...w][0]).join("") || "?").toUpperCase();
}

/** Artwork with a generated fallback (gradient + initials) until/unless an image exists. */
function artBox(kind, id, title, extraClass = "") {
  const hue = hashHue(title || String(id));
  const box = h("div", {
    class: `art ${extraClass}`,
    "data-art": id != null ? `${kind}:${id}` : null,
    "data-title": kind === "artist" ? title : null,
    style: { background: `linear-gradient(135deg, hsl(${hue} 45% 38%), hsl(${(hue + 40) % 360} 50% 22%))` },
  }, h("span", { class: "initials" }, initials(title)));
  if (id != null && !artMissing.has(`${kind}:${id}`)) attachImage(box, kind, id);
  return box;
}
/// Album cover versions (album id → version) for covers that were changed: their addresses
/// carry it, so every client shows a new cover at once despite the long cache time.
const coverV = new Map();
const albumArtUrl = (id) => `/api/albums/${id}/art${coverV.has(+id) ? `?v=${coverV.get(+id)}` : ""}`;
async function loadCoverVersions() {
  try { const m = await api("/covers/versions"); for (const [id, v] of Object.entries(m || {})) coverV.set(+id, v); } catch { /* older server */ }
}
/// A cover changed (here or elsewhere): reload it wherever it shows.
function onCoverChanged(albumId, v) {
  const before = coverV.get(albumId);
  coverV.set(albumId, v);
  if (before === v) return;
  artMissing.delete(`album:${albumId}`);
  for (const box of document.querySelectorAll(`.art[data-art="album:${albumId}"]`)) {
    box.querySelector("img")?.remove();
    attachImage(box, "album", albumId);
  }
  if (currentZone()?.now_playing?.album_id === albumId) updateBackdrop(true);
  const r = route();
  if ((r.name === "album" && +r.arg === albumId) || (r.name === "now" && currentZone()?.now_playing?.album_id === albumId)) render();
}

function attachImage(box, kind, id, bust = "") {
  const src = kind === "album" ? albumArtUrl(id) : `/api/artists/${id}/image`;
  const img = h("img", { alt: "", loading: "lazy", decoding: "async", src: src + bust });
  img.addEventListener("error", () => { artMissing.add(`${kind}:${id}`); img.remove(); });
  img.addEventListener("load", () => { box.querySelector(".initials")?.remove(); learnTint(box, img); });
  box.append(img);
}

// ---------- icon sets ----------
// The inline sprite in index.html is Hearth's own set. Another set replaces the content of the
// symbols it has (same ids); the rest stay Hearth's, so partial sets work. <use href="#i-…">
// everywhere updates by itself. Bold and thin are made from Hearth's set by scaling strokes.
const ICON_SETS = [["", "From the theme"], ["hearth", "Hearth"], ["hearth-bold", "Bold"], ["hearth-thin", "Thin"], ["lucide", "Lucide"]];
const ICON_KEY = "hearth.iconSet";
const IC = { base: null, applied: null, themeSet: "", themeId: "", files: new Map(), seq: 0 };
const iconChoice = () => store.get(ICON_KEY, "");
function iconSprite() { return document.getElementById("icon-sprite"); }
function iconBase() {
  if (!IC.base) {
    IC.base = new Map();
    for (const sym of iconSprite()?.querySelectorAll("symbol[id]") || []) IC.base.set(sym.id, sym.cloneNode(true));
  }
  return IC.base;
}
/** The set in effect: this browser's (or its profile's) choice, else the theme's. */
function effectiveIconSet() {
  const v = iconChoice() || IC.themeSet || "hearth";
  return v === "custom" && !IC.themeId ? "hearth" : v;
}
async function iconFile(url) {
  if (!IC.files.has(url)) {
    IC.files.set(url, fetch(url).then((r) => (r.ok ? r.text() : "")).catch(() => ""));
  }
  return IC.files.get(url);
}
async function refreshIcons() {
  const set = effectiveIconSet();
  const key = set === "custom" ? `custom:${IC.themeId}` : set;
  if (key === IC.applied) return;
  const seq = ++IC.seq;
  let extra = null;
  if (set === "lucide" || set === "custom") {
    const url = set === "lucide" ? "/icons/lucide.svg" : `/api/themes/${encodeURIComponent(IC.themeId)}/icons.svg`;
    const text = await iconFile(url);
    if (seq !== IC.seq) return; // a newer choice won
    extra = text ? new DOMParser().parseFromString(text, "image/svg+xml") : null;
  }
  const sprite = iconSprite();
  if (!sprite) return;
  // back to Hearth's set first
  for (const [id, sym] of iconBase()) {
    const cur = sprite.querySelector(`symbol[id="${id}"]`);
    const fresh = sym.cloneNode(true);
    if (cur) cur.replaceWith(fresh); else sprite.append(fresh);
  }
  for (const sym of [...sprite.querySelectorAll("symbol[id]")]) if (!iconBase().has(sym.id)) sym.remove();
  if (set === "hearth-bold" || set === "hearth-thin") {
    const f = set === "hearth-bold" ? 1.3 : 0.65;
    for (const sym of sprite.querySelectorAll("symbol[id]")) {
      if (sym.id === "i-flame") continue; // the brand mark stays as it is
      for (const el of [sym, ...sym.querySelectorAll("[stroke-width]")]) {
        const w = parseFloat(el.getAttribute("stroke-width"));
        if (w > 0) el.setAttribute("stroke-width", (w * f).toFixed(2));
      }
    }
  }
  if (extra) {
    for (const sym of extra.querySelectorAll("symbol[id]")) {
      if (!/^[iz]-[a-z0-9-]+$/.test(sym.id) || sym.id === "i-flame") continue;
      const node = document.importNode(sym, true);
      const cur = sprite.querySelector(`symbol[id="${sym.id}"]`);
      if (cur) cur.replaceWith(node); else sprite.append(node);
    }
  }
  IC.applied = key;
  document.documentElement.dataset.iconSet = set;
}
function setIconChoice(v, fromProfile = false) {
  store.set(ICON_KEY, v);
  if (!fromProfile) savePref({ icon_set: v });
  refreshIcons();
}

// ---------- theme backgrounds ----------
/** The "ambient" background: the playing cover, blurred, cross-fading between two layers when
 *  the track's cover changes. Other background styles are pure CSS. */
function updateBackdrop(force = false) {
  const root = document.documentElement;
  const layers = document.querySelectorAll("#backdrop .bd");
  if (layers.length < 2) return;
  if (root.dataset.backdrop !== "ambient") {
    if (BD.key !== null) { for (const l of layers) { l.classList.remove("on"); l.style.backgroundImage = ""; } BD.key = null; }
    return;
  }
  const np = currentZone()?.now_playing;
  const url = np ? (np.art_url || (np.album_id && !artMissing.has(`album:${np.album_id}`) ? albumArtUrl(np.album_id) : null)) : null;
  const key = url || "";
  if (key === BD.key && !force) return;
  BD.key = key;
  const show = () => {
    if (BD.key !== key) return; // a newer cover won
    const next = layers[1 - BD.front];
    next.style.backgroundImage = url ? `url("${url.replace(/["\\]/g, "")}")` : "";
    next.classList.add("on");
    layers[BD.front].classList.remove("on");
    BD.front = 1 - BD.front;
  };
  if (!url) return show();
  const img = new Image();
  img.onload = show;
  img.onerror = () => { if (BD.key === key) { BD.key = ""; for (const l of layers) l.classList.remove("on"); } };
  img.src = url;
}

/** Mark album cards of the playing album (the vinyl style keeps its record out and spinning). */
function markPlayingCards(albumId) {
  if (albumId === playingAlbum) return;
  for (const c of document.querySelectorAll(".card.playing")) c.classList.remove("playing");
  playingAlbum = albumId;
  if (albumId != null) for (const c of document.querySelectorAll(`.card[data-album="${albumId}"]`)) c.classList.add("playing");
}

// Cards tilt towards the pointer (hover = "tilt"); one shared listener for all cards.
let tiltCard = null;
document.addEventListener("pointermove", (e) => {
  if (e.pointerType !== "mouse" || document.documentElement.dataset.cardHover !== "tilt" || window.matchMedia?.("(prefers-reduced-motion: reduce)").matches) return;
  const sl = e.target.closest?.(".card .sleeve");
  if (tiltCard && tiltCard !== sl) { tiltCard.style.removeProperty("--rx"); tiltCard.style.removeProperty("--ry"); tiltCard.style.removeProperty("--mx"); tiltCard.style.removeProperty("--my"); }
  tiltCard = sl;
  if (!sl) return;
  const r = sl.getBoundingClientRect();
  if (!r.width || !r.height) return;
  const x = (e.clientX - r.left) / r.width, y = (e.clientY - r.top) / r.height;
  sl.style.setProperty("--ry", `${((x - 0.5) * 16).toFixed(2)}deg`);
  sl.style.setProperty("--rx", `${((0.5 - y) * 16).toFixed(2)}deg`);
  sl.style.setProperty("--mx", `${(x * 100).toFixed(1)}%`);
  sl.style.setProperty("--my", `${(y * 100).toFixed(1)}%`);
}, { passive: true });

// Now Playing's colours: from the album cover (its blurred cover behind, the cover's colour as
// accent, white text) or from the theme (its background, accent and text colours; the artist
// picture behind stays a layout choice). Per browser, kept in the appearance profile.
const NP_COLORS = [["cover", "From the cover"], ["theme", "From the theme"]];
function npColors() { const v = store.get("hearth.npColors", "cover"); return NP_COLORS.some(([k]) => k === v) ? v : "cover"; }
function applyNpColors(v = npColors()) { document.documentElement.dataset.npColors = v; }
function setNpColors(v, fromProfile = false) {
  if (!NP_COLORS.some(([k]) => k === v)) return;
  store.set("hearth.npColors", v);
  applyNpColors(v);
  for (const b of document.querySelectorAll(".seg.np-colors button")) b.classList.toggle("on", b.dataset.value === v);
  if (route().name === "now") NP.key = null; // redraw with the other colours
  if (route().name === "now") render();
  if (!fromProfile) savePref({ np_colors: v });
}
function npColorsControl() {
  return h("div", { class: "seg np-colors", role: "group", "aria-label": "Now Playing colours" }, NP_COLORS.map(([v, l]) =>
    h("button", { type: "button", class: npColors() === v ? "on" : "", "data-value": v, onclick: () => setNpColors(v) }, l)));
}

// Now Playing has two views: the usual one (cover, track, controls) and one with only the VU
// meter, filling it. And how the meter looks (web/vu.js). Per browser, kept in the appearance
// profile.
// The views come from the visualizer registry (web/plugins.js): the two built-in ones first,
// then those plugins add ("<plugin>:<id>").
Plugins.addVisualizer("core", { id: "cover", name: "Now Playing", builtin: true });
const addVuView = () => Plugins.addVisualizer("core.vu", { id: "vu", name: "VU meter", builtin: true });
addVuView();
const npDisplays = () => Plugins.visualizers().map((v) => [v.id, v.name]);
function npDisplay() {
  if (KIOSK?.view) return KIOSK.view; // a screen with its own view
  const v = store.get("hearth.npDisplay", "cover");
  // a plugin's view that isn't loaded (yet): the usual view meanwhile, the choice is kept
  return npDisplays().some(([k]) => k === v) ? v : "cover";
}
function setNpDisplay(v, fromProfile = false) {
  if (!npDisplays().some(([k]) => k === v)) return;
  if (KIOSK?.view) {
    // this screen keeps its own view: the profile doesn't change it, and switching here
    // (V) stays on this screen
    if (fromProfile) return;
    KIOSK.view = v;
    if (route().name === "now") { NP.key = null; render(); }
    return;
  }
  store.set("hearth.npDisplay", v);
  for (const b of document.querySelectorAll(".seg.np-display button")) b.classList.toggle("on", b.dataset.value === v);
  if (route().name === "now") { NP.key = null; render(); }
  if (!fromProfile) savePref({ np_display: v });
}
// On wide, short screens (a Pi's bar display) the usual Now Playing view has room on the right:
// up next, the album's tracks, a clock or a pair of small VU meters. And the spectrum: a strip at
// the bottom, or a soft layer behind everything. Per browser, kept in the appearance profile.
const NP_SIDES = [["none", "Nothing"], ["next", "Up next"], ["album", "Album tracks"], ["clock", "Clock"], ["vu", "VU meters"]];
const NP_SPECTRA = [["bottom", "At the bottom"], ["behind", "Behind"]];
const npPick = (key, list, def) => { const v = store.get(key, def); return list.some(([k]) => k === v) ? v : def; };
const npSide = () => npPick("hearth.npSide", NP_SIDES, "none");
const npSpectrum = () => npPick("hearth.npSpectrum", NP_SPECTRA, "bottom");
/// How many tracks Up next shows (1–6); fewer means bigger.
const npNextCount = () => { const n = parseInt(store.get("hearth.npNext", "3"), 10); return n >= 1 && n <= 6 ? n : 3; };
function setNpNext(n, fromProfile = false) {
  n = parseInt(n, 10);
  if (!(n >= 1 && n <= 6)) return;
  store.set("hearth.npNext", String(n));
  if (route().name === "now") { NP.key = null; render(); }
  if (!fromProfile) savePref({ np_next: n });
}
function setNpSide(v, fromProfile = false) {
  if (!NP_SIDES.some(([k]) => k === v)) return;
  store.set("hearth.npSide", v);
  if (route().name === "now") { NP.key = null; render(); }
  if (!fromProfile) savePref({ np_side: v });
}
/// What fills the usual Now Playing view's background: the blurred cover (or artist picture), or
/// a visualizer that can run behind it (`background: true`, e.g. Milkdrop). A plugin's background
/// that isn't loaded (yet) falls back to the cover; the choice is kept.
const npBackgrounds = () => [["cover", "Cover"], ...Plugins.visualizers().filter((v) => v.background).map((v) => [v.id, v.name])];
function npBackground() {
  const v = store.get("hearth.npBackground", "cover");
  return npBackgrounds().some(([k]) => k === v) ? v : "cover";
}
function setNpBackground(v, fromProfile = false) {
  if (v !== "cover" && !/^[a-z0-9][a-z0-9-]*:[a-z0-9][a-z0-9-]*$/.test(v)) return;
  store.set("hearth.npBackground", v);
  if (route().name === "now") { NP.key = null; render(); }
  if (!fromProfile) savePref({ np_background: v });
}
function setNpSpectrum(v, fromProfile = false) {
  if (!NP_SPECTRA.some(([k]) => k === v)) return;
  store.set("hearth.npSpectrum", v);
  if (route().name === "now") { NP.key = null; render(); }
  if (!fromProfile) savePref({ np_spectrum: v });
}

function vuSettings() { try { return Vu.settings(JSON.parse(store.get("hearth.vu", "{}"))); } catch { return Vu.settings(); } }
function setVuSettings(patch, fromProfile = false) {
  // from the profile: its settings as a whole; here: a change on top of the current ones
  const v = Vu.settings(fromProfile ? patch : { ...vuSettings(), ...patch });
  store.set("hearth.vu", JSON.stringify(v));
  if (NP.vu) NP.vu.opts = v;
  if (NP.vuSide) NP.vuSide.opts = v;
  if (route().name === "now" && npDisplay() !== "cover") { NP.key = null; render(); } // the box's shape follows the style
  if (!fromProfile) savePref({ vu: v });
  return v;
}
function vuSection() {
  const v = vuSettings();
  const seg = (cls, label, items, cur, pick) => h("div", { class: `seg ${cls}`, role: "group", "aria-label": label },
    items.map(([k, l]) => h("button", { type: "button", class: cur === k ? "on" : "", "data-value": k, onclick: (e) => {
      for (const b of e.currentTarget.parentNode.children) b.classList.toggle("on", b === e.currentTarget);
      pick(k);
    } }, l)));
  const ref = h("select", { class: "vu-ref", "aria-label": "Reference level" }, [-24, -22, -20, -18, -16, -14, -12, -9].map((d) => h("option", { value: d, selected: d === v.ref_db }, `0 VU = ${d} dBFS`)));
  ref.addEventListener("change", () => setVuSettings({ ref_db: +ref.value }));
  const hold = h("input", { type: "checkbox", checked: v.peak_hold, "aria-label": "Peak hold" });
  hold.addEventListener("change", () => setVuSettings({ peak_hold: hold.checked }));
  return [
    h("div", { class: "section-title" }, "Now Playing display"),
    h("p", { class: "muted small", style: { margin: "-6px 0 12px" } },
      "The usual Now Playing view, or one that shows only a VU meter. V switches between them in Now Playing. The meter follows what the zone plays, left and right or combined. The reference sets where 0 VU sits: -18 dBFS is the broadcast standard; loud modern recordings read better at -12 or -9. The needle meter's peak lamp lights when the level goes past +3 VU."),
    h("div", { class: "vu-settings" },
      seg("np-display", "Now Playing shows", npDisplays(), npDisplay(), (k) => setNpDisplay(k)),
      seg("vu-style", "VU meter style", Vu.STYLES, v.style, (k) => setVuSettings({ style: k })),
      seg("vu-channels", "VU meter channels", [["stereo", "Left and right"], ["combined", "Combined"]], v.channels, (k) => setVuSettings({ channels: k })),
      seg("vu-light", "VU meter lighting", Vu.LIGHTS, v.light, (k) => setVuSettings({ light: k })),
      h("label", { class: "vu-opt" }, ref),
      h("label", { class: "vu-opt" }, hold, h("span", {}, "Peak hold"))),
  ];
}

// Per-browser card size (Albums view: S / M / L), independent of the theme.
const GRID_SIZES = [["", "Auto"], ["small", "S"], ["medium", "M"], ["large", "L"]];
function gridSize() { return store.get("hearth.gridSize", ""); }
function applyGridSize(v = gridSize()) {
  if (v) document.documentElement.dataset.gridSize = v;
  else delete document.documentElement.dataset.gridSize;
}
function gridSizeControl() {
  const seg = h("div", { class: "seg grid-size", role: "group", "aria-label": "Cover size" });
  const draw = () => seg.replaceChildren(...GRID_SIZES.map(([v, l]) => h("button", { type: "button", class: gridSize() === v ? "on" : "", title: v ? `${v[0].toUpperCase()}${v.slice(1)} covers` : "Size from the theme",
    onclick: () => { store.set("hearth.gridSize", v); applyGridSize(v); savePref({ grid_size: v }); draw(); } }, l)));
  draw();
  return seg;
}

// ---------- cover colours ----------
// The average colour of a cover's saturated pixels ("tint"), used by the vinyl, spotlight and
// glass card styles. Computed once per cover from the loaded thumbnail and remembered.
const TINT_KEY = "hearth.coverTints";
const tints = (() => { try { return new Map(Object.entries(JSON.parse(localStorage.getItem(TINT_KEY) || "{}"))); } catch { return new Map(); } })();
let tintSave = 0;
function coverColor(img) {
  try {
    const c = document.createElement("canvas");
    c.width = c.height = 24;
    const ctx = c.getContext("2d");
    if (!ctx) return null;
    ctx.drawImage(img, 0, 0, 24, 24);
    const d = ctx.getImageData(0, 0, 24, 24).data;
    let r = 0, g = 0, b = 0, n = 0, ar = 0, ag = 0, ab = 0;
    for (let i = 0; i < d.length; i += 4) {
      ar += d[i]; ag += d[i + 1]; ab += d[i + 2];
      const mx = Math.max(d[i], d[i + 1], d[i + 2]), mn = Math.min(d[i], d[i + 1], d[i + 2]);
      if (mx - mn > 40 && mx > 60) { r += d[i]; g += d[i + 1]; b += d[i + 2]; n++; }
    }
    if (n > 8) return `rgb(${Math.round(r / n)},${Math.round(g / n)},${Math.round(b / n)})`;
    const all = d.length / 4; // a grey cover: its plain average
    return `rgb(${Math.round(ar / all)},${Math.round(ag / all)},${Math.round(ab / all)})`;
  } catch { return null; } // tainted (cross-origin cover) or no canvas
}
const tintWanted = () => ["vinyl", "spotlight", "glass"].includes(document.documentElement.dataset.card);
/** Set --tint on a card: the remembered cover colour, or one from the title's hue. */
function applyTint(card) {
  const key = card.dataset.tintKey;
  card.style.setProperty("--tint", tints.get(key) || `hsl(${card.dataset.hue || 0} 45% 45%)`);
}
function learnTint(box, img) {
  const card = box.closest(".card[data-tint-key]");
  if (!card || tints.has(card.dataset.tintKey) || !tintWanted()) return;
  const col = coverColor(img);
  if (!col) return;
  tints.set(card.dataset.tintKey, col);
  applyTint(card);
  clearTimeout(tintSave);
  tintSave = setTimeout(() => {
    const entries = [...tints].slice(-1500);
    try { localStorage.setItem(TINT_KEY, JSON.stringify(Object.fromEntries(entries))); } catch { /* full */ }
  }, 1500);
}
/** The cover inside a sleeve: a record behind it for the vinyl style, a halo for spotlight. */
function sleeve(cover) {
  return h("div", { class: "sleeve" }, h("i", { class: "disc", "aria-hidden": "true" }), cover);
}
function cardShell(key, title, href, extra = {}) {
  const card = h("div", { class: "card", tabindex: 0, role: "link", "data-tint-key": key, "data-hue": hashHue(title || key), ...extra,
    onclick: () => (location.hash = href), onkeydown: (e) => { if (e.key === "Enter") location.hash = href; } });
  applyTint(card);
  return card;
}
const art = (albumId, title, extraClass = "") => artBox("album", albumId, title, extraClass);
/** Artwork from an external URL (streaming covers, station logos) with the same fallback. */
function urlArt(url, title, extraClass = "") {
  const box = artBox("url", null, title, extraClass);
  if (url) {
    const img = h("img", { alt: "", loading: "lazy", decoding: "async", referrerpolicy: "no-referrer", src: url });
    img.addEventListener("error", () => img.remove());
    img.addEventListener("load", () => { box.querySelector(".initials")?.remove(); learnTint(box, img); });
    box.append(img);
  }
  return box;
}
/// A small mark for where music comes from (Spotify: three sound arcs on green; others: their
/// name only). Used on covers (srcBadge) and in lists (srcPill).
function svcMark(svc) {
  if (svc !== "spotify") return null;
  const ns = "http://www.w3.org/2000/svg";
  const svg = document.createElementNS(ns, "svg");
  svg.setAttribute("viewBox", "0 0 16 16");
  svg.setAttribute("class", "svc-mark");
  svg.setAttribute("aria-hidden", "true");
  svg.innerHTML = '<circle cx="8" cy="8" r="8" fill="#1db954"/><path d="M4 6.2c2.7-.9 5.6-.7 8 .6M4.6 8.6c2.2-.7 4.5-.5 6.4.5M5.2 10.8c1.7-.5 3.4-.4 4.9.4" fill="none" stroke="#111" stroke-width="1.3" stroke-linecap="round"/>';
  return svg;
}
const srcBadge = (svc) => h("span", { class: `src-badge src-${svc}`, title: `From ${SERVICE_NAME[svc] || svc} (not stored locally)` }, svcMark(svc), SERVICE_NAME[svc] || svc);
const srcPill = (svc, style) => h("span", { class: `src-pill src-${svc}`, style, title: `From ${SERVICE_NAME[svc] || svc}` }, svcMark(svc), SERVICE_NAME[svc] || svc);

// ---------- where music comes from: your own, Spotify (Spotify library plan) ----------
const SOURCE_NAME = { all: "All", mine: "Mine" };
/// Which sources an item belongs to ("mine" for your own files; a service otherwise). An artist
/// you have and follow on Spotify belongs to both.
const itemSources = (x) => x.sources || [x.service || "mine"];
/// All · Mine · Spotify … for one page, remembered per page. Shows the sources that page has;
/// `onChange(source)` redraws.
function sourceFilter(page, items, onChange) {
  // "Mine" always, and each service the page has (so the choice is there as soon as streaming
  // music shows up, even before you have anything of your own there)
  let configured = [];
  try { configured = configuredServices(); } catch { /* services not loaded */ }
  const present = ["mine", ...Object.keys(SERVICE_NAME).filter((src) => configured.includes(src) || items.some((x) => itemSources(x).includes(src)))];
  let cur = store.get(`hearth.source.${page}`, "all");
  if (cur !== "all" && !present.includes(cur)) cur = "all";
  const seg = h("div", { class: "seg src-filter", role: "group", "aria-label": "Source" });
  const draw = () => seg.replaceChildren(...["all", ...present].map((v) => h("button", { type: "button", class: cur === v ? "on" : "", "data-source": v, "aria-pressed": String(cur === v),
    onclick: () => { cur = v; store.set(`hearth.source.${page}`, v); draw(); onChange(v); } }, v === "all" || v === "mine" ? SOURCE_NAME[v] : [svcMark(v), SERVICE_NAME[v] || v])));
  draw();
  return { el: present.length > 1 ? seg : null, get: () => cur, keep: (x) => cur === "all" || itemSources(x).includes(cur) };
}


/// The Spotify account's library as Hearth mirrors it (saved albums, followed artists,
/// playlists); empty when Spotify isn't connected.
const SPSYNC = { draw: null }; // Settings → Streaming and radio → Spotify: the library line, while it's open
async function loadSpotifySaved(force) {
  if (!force && S.spSaved) return S.spSaved;
  try { S.spSaved = await api("/spotify/saved"); } catch { S.spSaved = { albums: [], artists: [], playlists: [], tracks: [], state: {} }; }
  S.spSaved.tracks = S.spSaved.tracks || [];
  return S.spSaved;
}
/** Artwork for a queue/now-playing item, local or not. */
const itemArt = (q) => (q.art_url ? urlArt(q.art_url, q.album || q.title) : art(q.album_id || null, q.album || q.title));
const artistArt = (artistId, name, extraClass = "") => artBox("artist", artistId, name, `round ${extraClass}`);
const artMissing = new Set();
let playingAlbum = null; // album id of the selected zone's track (vinyl cards spin)
const BD = { key: null, front: 0 }; // ambient background: current cover, visible layer

/** New artwork arrived from the server: fill in matching placeholders already on screen. */
function onArtUpdated(kind, id) {
  if (kind === "artist" && !artMissing.has(`artist:${id}`)) return onArtistPictureChanged(id);
  const key = `${kind}:${id}`;
  artMissing.delete(key);
  for (const box of document.querySelectorAll(`.art[data-art="${key}"]`)) {
    if (!box.querySelector("img")) attachImage(box, kind, id, `?t=${Date.now()}`);
  }
}

function toast(msg, isErr = false) {
  const t = $("#toast");
  t.textContent = msg;
  t.className = `toast show${isErr ? " err" : ""}`;
  clearTimeout(toast.timer);
  toast.timer = setTimeout(() => (t.className = "toast"), 2600);
}

async function api(path, opts = {}) {
  const init = { ...opts, headers: { ...(opts.headers || {}) } };
  if (opts.body !== undefined && typeof opts.body !== "string") {
    init.body = JSON.stringify(opts.body);
    init.headers["content-type"] = "application/json";
  }
  const res = await fetch(`/api${path}`, init);
  if (res.status === 401 && path !== "/login") {
    try { if ((await res.clone().json()).users) ME.mode = "users"; } catch { /* not JSON */ }
    showLogin();
    throw new Error(ME.mode === "users" ? "Please log in" : "Access key required");
  }
  if (!res.ok) {
    let msg = `${res.status} ${res.statusText}`;
    try { msg = (await res.json()).error || msg; } catch { /* not JSON */ }
    throw new Error(msg);
  }
  if (res.status === 204 || res.status === 202) return null;
  return res.json();
}
const post = (path, body = {}) => api(path, { method: "POST", body });

/// The server has an access key: ask for it once; it's then kept in an HttpOnly cookie. With
/// users: the login page for people.
function showLogin(message) {
  if (ME.mode === "users") return showUserLogin({ message });
  if (document.querySelector(".login-screen")) return;
  const input = h("input", { type: "password", class: "rename-input", placeholder: "Access key", autocomplete: "current-password", "aria-label": "Access key" });
  const err = h("div", { class: "small", style: { color: "var(--danger)", minHeight: "1.4em" } }, message || "");
  const submit = async (e) => {
    e?.preventDefault();
    err.textContent = "";
    const r = await fetch("/api/login", { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ key: input.value }) });
    if (r.ok) {
      try { window.HearthApp?.loggedIn?.(); } catch { /* not in the app */ }
      location.reload();
    }
    else { err.textContent = "That key isn't right."; input.select(); }
  };
  const form = h("form", { class: "login-card", onsubmit: submit },
    h("svg", { class: "login-flame" }, h("use", { href: "#i-flame" })),
    h("h1", {}, "Hearth"),
    h("p", { class: "muted" }, "This server needs its access key."),
    input, err,
    h("button", { class: "btn primary", type: "submit" }, "Unlock"));
  document.body.append(h("div", { class: "login-screen" }, form));
  setTimeout(() => input.focus(), 0);
}
// ---------- people (multi-user plan phase 1) ----------
/// Who this is (`/api/me`): the mode ("open", "key", "users"), the person, device or guest,
/// whether they're an admin, and what the login page offers (guests here, the PIN people).
const ME = { mode: "open", setup: true, who: null, admin: true, guests: false, guest_here: false, pin_users: [] };
const meUser = () => (ME.who?.kind === "user" ? ME.who.user : null);
/// What this person may do (multi-user phase 2; before /api/me answers, or on an open server,
/// everything). Elements marked `data-need="<ability>"` are hidden without it, those marked
/// `data-need-off` are shown dimmed and can't be used.
const can = (cap) => !Array.isArray(ME.can) || ME.can.includes(cap);
const CAP_NAMES = ["play", "replace", "add", "reorder", "pause", "control", "zones", "playlists", "favorites", "library", "alarms", "appearance", "metadata", "history", "record", "import", "settings", "own_eq", "users"];
/// Album/track EQ (multi-user phase 9): the household's ("for everyone", admins) or your own.
const mayEqItems = () => can("settings") || (!!meUser() && can("own_eq"));
const eqWhose = (e) => (e.owner_name ? `${e.owner_name}'s ${e.label}` : e.label);
function applyCaps() {
  let st = document.getElementById("caps-style");
  if (!st) { st = document.createElement("style"); st.id = "caps-style"; document.head.append(st); }
  const missing = CAP_NAMES.filter((c) => !can(c));
  st.textContent = missing.map((c) => `[data-need~="${c}"] { display: none !important; } [data-need-off~="${c}"] { opacity: .35 !important; pointer-events: none !important; }`).join("\n");
  document.documentElement.classList.toggle("limited", missing.length > 0);
}
// ---------- zone limits (multi-user phase 7): per speaker, from /api/me ----------
const qMinutes = (s) => { const [a, b] = String(s || "").split(":").map(Number); return a * 60 + b; };
/// Whether quiet hours ("20:00"–"07:00", over midnight when `to` comes first) are on now.
function quietNow(q, d = new Date()) {
  const t = d.getHours() * 60 + d.getMinutes(), f = qMinutes(q.from), to = qMinutes(q.to);
  if (Number.isNaN(f) || Number.isNaN(to)) return false;
  return f === to ? true : f < to ? f <= t && t < to : t >= f || t < to;
}
/// What this person may do with these speakers: only look, the highest volume, quiet hours now.
/// A zone of several speakers takes the strictest (as the server does).
function speakerLimits(outputs) {
  const L = { viewOnly: false, maxVolume: null, quietUntil: null, noPlay: false };
  const rules = ME.limits || {};
  const lower = (v) => { if (v != null) L.maxVolume = L.maxVolume == null ? v : Math.min(L.maxVolume, v); };
  for (const o of outputs || []) {
    const r = rules[o.id];
    if (!r) continue;
    if (r.control === false) L.viewOnly = true;
    lower(r.max_volume);
    if (r.quiet && quietNow(r.quiet)) { lower(r.quiet.max_volume); if (r.quiet.no_play) L.noPlay = true; L.quietUntil = r.quiet.to; }
  }
  return L;
}
const zoneLimits = (z) => speakerLimits(z?.outputs);
/// A volume this person may set (turning down is always fine).
function capVolume(outputs, v) {
  const L = speakerLimits(outputs);
  if (L.maxVolume == null || v <= L.maxVolume) return v;
  const loudest = Math.max(0, ...(outputs || []).map((o) => o.volume));
  return Math.min(v, Math.max(L.maxVolume, loudest));
}
/// The words for a zone's limits ("View only", "Quiet hours until 07:00 · volume up to 20").
function limitText(L) {
  if (L.viewOnly) return "View only";
  const parts = [];
  if (L.quietUntil) parts.push(`Quiet hours until ${L.quietUntil}${L.noPlay ? ": no playing" : ""}`);
  if (L.maxVolume != null) parts.push(`volume up to ${L.maxVolume}`);
  const t = parts.join(" · ");
  return t ? t[0].toUpperCase() + t.slice(1) : "";
}
const initialsOf = (name) => (name || "?").trim().split(/\s+/).slice(0, 2).map((w) => w[0]).join("").toUpperCase();
function avatar(u, cls = "") {
  if (!u) return h("span", { class: `avatar guest ${cls}`, "aria-hidden": "true" }, icon("artist"));
  // multi-user phase 8: an uploaded picture, else initials on the colour
  const p = PEOPLE.byId.get(u.id) || u;
  if (p.avatar) return h("span", { class: `avatar pic ${cls}`, style: { background: p.color || u.color }, "aria-hidden": "true" }, h("img", { src: `/api/users/${u.id}/avatar?v=${p.avatar}`, alt: "", loading: "lazy" }));
  return h("span", { class: `avatar ${cls}`, style: { background: p.color || u.color }, "aria-hidden": "true" }, initialsOf(p.name || u.name));
}
/// Everyone's name, colour and picture (`/api/people`), for "added by" and the activity feed.
const PEOPLE = { byId: new Map(), v: 0 };
async function loadPeople() {
  if (ME.mode !== "users" || !ME.who) return;
  try {
    const list = await api("/people");
    PEOPLE.byId = new Map(list.map((p) => [p.id, p]));
    PEOPLE.v++;
  } catch { /* not allowed yet */ }
}
/// "added by" with the person's avatar (queue items, playlist entries).
function addedBy(id, name, at) {
  const p = PEOPLE.byId.get(id) || (id ? { id, name } : null);
  return h("span", { class: "q-by", title: at ? `Added by ${name} ${new Date(at).toLocaleString()}` : `Added by ${name}` }, " · ", p ? avatar(p, "xs") : null, ` added by ${name}`);
}
async function refreshMe() {
  try {
    const r = await fetch("/api/me");
    if (!r.ok) return false;
    Object.assign(ME, await r.json());
    return true;
  } catch { return false; }
}
/// Single sign-on (FreeIPA, plan/freeipa-login.md): asks the server to log this browser in with
/// its Kerberos ticket. A browser allowed to use Kerberos for this host answers the server's
/// "Negotiate" by itself; others get the 401. Returns true when logged in, else the reason.
async function trySso() {
  const r = await fetch("/api/login/sso", { credentials: "same-origin" }).catch(() => null);
  if (r?.ok) return true;
  let msg = "";
  try { msg = (await r.json()).error || ""; } catch { /* not JSON */ }
  return { status: r?.status || 0, error: msg };
}
/// Tried once per tab when nobody (or a guest) is logged in, unless a logout paused it here.
async function autoSso() {
  if (ME.mode !== "users" || !ME.sso || ME.sso_paused || KIOSK || window.HearthApp) return false;
  if (ME.who && ME.who.kind !== "guest") return false;
  try { if (sessionStorage.getItem("hearth.sso.tried")) return false; sessionStorage.setItem("hearth.sso.tried", "1"); } catch { /* no storage */ }
  return (await trySso()) === true;
}
async function loadMe() {
  if (!(await refreshMe())) return;
  if (await autoSso()) return afterLogin();
  if (ME.mode === "users" && !ME.who) {
    // a login page shown before /api/me answered: again, with the single sign-on button
    const early = document.querySelector(".login-screen");
    if (early && ME.sso && !early.querySelector('[data-action="sso"]')) early.remove();
    showLogin();
  }
  // this device follows whoever is logged in: their zone and appearance profile
  if (meUser() && !KIOSK && ME.prefs) {
    if (ME.prefs.zone && S.zoneId !== PHONE_ZONE && (ME.prefs.zone !== S.zoneId || store.get("hearth.zone") !== ME.prefs.zone) && (!S.zones.size || S.zones.has(ME.prefs.zone))) { S.zoneId = ME.prefs.zone; store.set("hearth.zone", ME.prefs.zone); }
    if (ME.prefs.profile && ME.prefs.profile !== profileId()) { store.set(PROFILE_KEY, ME.prefs.profile); if (AP.ready) followProfile(); }
  }
  applyCaps();
  await loadPeople();
  try { window.HearthApp?.setUser?.(meUser()?.id || 0); } catch { /* an old app */ }
  const act = document.querySelector('#nav a[data-route="activity"]');
  if (act) {
    act.hidden = ME.mode !== "users" || !ME.who;
    // shown only now, after the layout was applied: on phones it belongs under More
    act.classList.toggle("nav-extra", !act.hidden && !!phoneBar());
  }
  if (P.limit) renderPlayer(); // zone limits
  renderUserMenu();
  refreshDraftBadge();
  loadRecordings();
  loadRips();
  render();
}
window.hearthMe = loadMe; // tests: what a reload would show
// zone limits change with the clock (quiet hours) and when an admin changes them
setInterval(async () => { if (ME.mode === "users" && (await refreshMe()) && P.limit) renderPlayer(); }, 60_000);
/// After logging in: inside the Android app, the app's own services (speaker, media controls)
/// get a device token of their own, then the page reloads as the new person.
async function afterLogin() {
  const app = window.HearthApp;
  try {
    if (app?.setDeviceToken && !app.hasDeviceToken?.()) {
      const model = (navigator.userAgent.match(/Android[^;)]*;\s*([^;)]+)/) || [])[1];
      const r = await post("/me/device", { label: `Android app${model ? ` (${model.trim()})` : ""}` });
      app.setDeviceToken(r.token);
    }
    // the phone's own player and downloads: a token for the person now logged in (offline plan)
    if (app?.setUserToken) app.setUserToken((await post("/me/tokens", { label: Phone.label() })).token);
    app?.loggedIn?.();
  } catch { /* not in the app, or an old app */ }
  location.reload();
}
async function logOut() {
  await fetch("/api/logout", { method: "POST" });
  location.reload();
}

/// The login page for people: name and password, or (on the home network, for those who have
/// one) a PIN. `closable`: opened from the menu (a guest logging in, switching person).
function showUserLogin({ message = "", closable = false, pin = false } = {}) {
  if (document.querySelector(".login-screen")) return;
  const pins = ME.pin_users || [];
  let mode = pin && pins.length ? "pin" : "password";
  let picked = pins.length === 1 ? pins[0] : null;
  const err = h("div", { class: "small login-err", role: "alert" }, message);
  const name = h("input", { class: "rename-input", name: "username", placeholder: "Name", autocomplete: "username", "aria-label": "Name" });
  const pw = h("input", { type: "password", class: "rename-input", name: "password", placeholder: "Password", autocomplete: "current-password", "aria-label": "Password" });
  const pinIn = h("input", { type: "password", class: "rename-input pin-input", inputmode: "numeric", maxlength: 6, autocomplete: "off", placeholder: "PIN", "aria-label": "PIN" });
  const body = h("div", { class: "login-body", style: { display: "grid", gap: "10px" } });
  const submitBtn = h("button", { class: "btn primary", type: "submit" }, "Log in");
  const seg = pins.length ? h("div", { class: "seg", role: "group", "aria-label": "How to log in" },
    [["password", "Password"], ["pin", "PIN"]].map(([k, l]) => h("button", { type: "button", "data-mode": k, onclick: () => { mode = k; err.textContent = ""; paint(); } }, l))) : null;
  const paint = () => {
    seg?.querySelectorAll("button").forEach((b) => b.classList.toggle("on", b.dataset.mode === mode));
    if (mode === "password") {
      body.replaceChildren(name, pw);
      submitBtn.textContent = "Log in";
      setTimeout(() => (name.value ? pw : name).focus(), 0);
    } else {
      body.replaceChildren(
        h("div", { class: "pin-people", role: "radiogroup", "aria-label": "Who are you?" }, pins.map((u) => h("button", { type: "button", class: `pin-person${picked?.id === u.id ? " on" : ""}`, role: "radio", "aria-checked": String(picked?.id === u.id), "data-user": u.id,
          onclick: () => { picked = u; paint(); } }, avatar(u, "lg"), h("span", { class: "small" }, u.name)))),
        pinIn);
      submitBtn.textContent = "Switch";
      setTimeout(() => (picked ? pinIn : body.querySelector(".pin-person"))?.focus(), 0);
    }
  };
  const submit = async (e) => {
    e?.preventDefault();
    err.textContent = "";
    const payload = mode === "pin" ? (picked ? { name: picked.name, pin: pinIn.value } : null) : { name: name.value.trim(), password: pw.value };
    if (!payload) { err.textContent = "Pick who you are."; return; }
    if (mode === "password" && (!payload.name || !payload.password)) { err.textContent = "Your name and password, please."; return; }
    submitBtn.disabled = true;
    const r = await fetch("/api/login", { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify(payload) }).catch(() => null);
    submitBtn.disabled = false;
    if (r?.ok) return afterLogin();
    let msg = "That didn't work.";
    try { msg = (await r.json()).error || msg; } catch { /* not JSON */ }
    err.textContent = msg.charAt(0).toUpperCase() + msg.slice(1) + (msg.endsWith(".") ? "" : ".");
    (mode === "pin" ? pinIn : pw).select();
  };
  const close = () => screen.remove();
  // FreeIPA single sign-on: this computer's Kerberos login (after a logout, or when it didn't work by itself)
  const ssoBtn = ME.sso && !closable ? h("button", { type: "button", class: "btn ghost", "data-action": "sso", onclick: async () => {
    err.textContent = "";
    ssoBtn.disabled = true;
    const r = await trySso();
    ssoBtn.disabled = false;
    if (r === true) return afterLogin();
    const m = r.error && r.status !== 401 ? r.error : "This computer didn't log you in: it has no Kerberos ticket, or this browser isn't set up for single sign-on";
    err.textContent = m.charAt(0).toUpperCase() + m.slice(1) + (m.endsWith(".") ? "" : ".");
  } }, "Log in with this computer's account") : null;
  const form = h("form", { class: "login-card", onsubmit: submit },
    h("svg", { class: "login-flame" }, h("use", { href: "#i-flame" })),
    h("h1", {}, "Hearth"),
    h("p", { class: "muted" }, closable && meUser() ? "Switch to someone else." : ME.ipa ? "Log in with your FreeIPA name and password." : "Log in to Hearth."),
    seg, body, err, submitBtn, ssoBtn,
    ME.guest_here && !meUser() ? h("button", { type: "button", class: "btn ghost", "data-action": "guest", onclick: close }, "Continue as guest") : null);
  const screen = h("div", { class: "login-screen" }, form,
    closable ? h("button", { type: "button", class: "icon-btn login-close", title: "Close", "aria-label": "Close", onclick: close }, icon("x")) : null);
  document.body.append(screen);
  paint();
}

/// The person in the top bar: their avatar and name; the menu has their account, switching
/// person (PIN) and logging out. Only once there are users.
function renderUserMenu() {
  const btn = $("#user-btn");
  if (!btn) return;
  btn.hidden = ME.mode !== "users" || !ME.who;
  if (btn.hidden) return;
  const u = meUser();
  const label = u ? u.name : ME.who.kind === "device" ? ME.who.label : "Guest";
  btn.replaceChildren(avatar(u), h("span", { class: "ub-name ellipsis" }, label));
  btn.title = u ? `${u.name} (${u.role})` : label;
  btn.setAttribute("aria-label", `Account: ${label}`);
  btn.onclick = () => popover(btn, (pop) => {
    pop.classList.add("user-menu");
    pop.append(h("div", { class: "um-head" }, avatar(u, "lg"), h("div", { class: "grow", style: { minWidth: 0 } },
      h("div", { class: "ellipsis", style: { fontWeight: 600 } }, label),
      h("div", { class: "small muted um-role" }, u ? u.role : ME.who.kind === "device" ? "device" : "listener, not logged in"))));
    const item = (ic, text, onclick, action) => h("button", { class: "pi", "data-action": action, onclick: () => { closePopover(); onclick(); } }, icon(ic), h("span", { class: "grow" }, text));
    if (u) pop.append(item("gear", "Account", () => { location.hash = "#/settings/account"; }, "account"));
    // who has a PIN may have changed since the page loaded
    const fresh = (opts) => async () => { await refreshMe(); showUserLogin(opts); };
    if (ME.pin_users?.length) pop.append(item("artist", u ? "Switch person" : "Switch in with PIN", fresh({ closable: true, pin: true }), "switch"));
    if (!u) pop.append(item("artist", "Log in", fresh({ closable: true }), "login"));
    if (u) pop.append(item("x", "Log out", logOut, "logout"));
  });
}

const ROLES = [["admin", "Admin"], ["user", "User"], ["listener", "Listener"]];
const ROLE_HELP = "Admins change everything; users add to and reorder playlists and queues; listeners only add. What each role may do is set under Permissions below.";
const SESSION_KIND = { web: "Browser", pin: "PIN switch", api: "API token" };
const secs = (s) => (s ? ago(s * 1000) : "never");
const field = (label, input) => h("label", {}, h("span", {}, label), input);
/// A token shown once, with a copy button.
function tokenBox(token, note) {
  return h("div", { class: "token-box", role: "status" }, h("code", { class: "token" }, token),
    h("button", { class: "btn ghost small", onclick: async () => { try { await navigator.clipboard.writeText(token); toast("Copied"); } catch { toast("Copy not available here", true); } } }, "Copy"),
    h("div", { class: "small muted", style: { flexBasis: "100%" } }, note));
}

/// Settings → Users and roles. Before there are users: create the first admin. After: guests, people,
/// device tokens (admins only).
function settingsUsers() {
  const box = h("div", { class: "users-settings" });
  if (ME.setup) {
    const name = h("input", { class: "rename-input", autocomplete: "username", maxlength: 40, "aria-label": "Your name" });
    const pw = h("input", { type: "password", class: "rename-input", autocomplete: "new-password", "aria-label": "Password" });
    const pw2 = h("input", { type: "password", class: "rename-input", autocomplete: "new-password", "aria-label": "Password again" });
    const pin = h("input", { type: "password", class: "rename-input", inputmode: "numeric", maxlength: 6, autocomplete: "off", "aria-label": "PIN (optional)" });
    const err = h("div", { class: "small login-err", role: "alert" });
    const create = async (e) => {
      e.preventDefault();
      err.textContent = "";
      if (pw.value !== pw2.value) { err.textContent = "The two passwords aren't the same."; return; }
      const r = await fetch("/api/setup", { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ name: name.value, password: pw.value, pin: pin.value || null }) });
      if (r.ok) { toast("You're the admin now"); return afterLogin(); }
      try { err.textContent = (await r.json()).error; } catch { err.textContent = `${r.status}`; }
    };
    box.append(h("div", { class: "settings-group setup" },
      h("div", { class: "section-title", style: { marginTop: 0 } }, "Accounts"),
      h("p", { class: "muted small", style: { maxWidth: "640px" } },
        ME.mode === "key" ? "Hearth is open to whoever has the access key. " : "Hearth is open to everyone on your network. ",
        "Create an admin account to give people their own logins. Guests on your home network can still listen without one (you can switch that off), and speakers, bridges and kiosk screens keep working.",
        ME.mode === "key" ? " The access key then only serves devices." : ""),
      h("form", { class: "people-form", onsubmit: create },
        field("Your name", name), field("Password (at least 6 characters)", pw), field("Password again", pw2), field("PIN for quick switching (4–6 digits, optional)", pin),
        h("button", { class: "btn primary", type: "submit" }, "Create admin and log in")),
      err));
    return box;
  }
  if (!ME.admin) return h("p", { class: "muted" }, "Only admins manage people.");
  const people = h("div", { class: "device-list people-list" }, h("div", { class: "device-row muted" }, "Loading…"));
  const devices = h("div", { class: "device-list devices-list" });
  const devToken = h("div");
  const guests = h("input", { type: "checkbox", "aria-label": "Guests can listen" });
  const nets = h("div", { class: "small muted" });
  const ipaInfo = h("div", { class: "settings-group ipa-info", hidden: true });
  let all = [];
  const me = meUser();
  const load = async () => {
    const [list, devs, acc] = await Promise.all([api("/users"), api("/devices"), api("/settings/access")]);
    all = list;
    guests.checked = acc.guests;
    nets.textContent = `Home network: ${acc.guest_networks.join(", ")}`;
    ipaInfo.hidden = !acc.ipa;
    ipaInfo.replaceChildren(...(acc.ipa ? [h("div", { class: "section-title" }, "FreeIPA"),
      h("p", { class: "muted small", style: { margin: "-6px 0 0", maxWidth: "640px" } },
        `People log in with their FreeIPA account (${acc.ipa.server}). Members of ${acc.ipa.users_group} may log in, members of ${acc.ipa.admins_group} are admins; their account here is made at the first login. `,
        acc.ipa.sso ? `Single sign-on is on: on computers of ${acc.ipa.realm} the browser logs in by itself. ` : "Single sign-on is off (no keytab). ",
        acc.ipa.check ? "FreeIPA is checked every hour." : "Changes in FreeIPA count from the next login.")] : []));
    people.replaceChildren(...list.map(personRow));
    const owner = (id) => list.find((u) => u.id === id)?.name;
    devices.replaceChildren(...(devs.length ? devs.map((d) => h("div", { class: "device-row", "data-device": d.id },
      h("div", { class: "grow" }, h("div", { style: { fontWeight: 600 } }, d.label),
        h("div", { class: "small muted" }, [owner(d.owner) ? `added by ${owner(d.owner)}` : null, `added ${secs(d.created)}`, `last used ${secs(d.last_used)}`].filter(Boolean).join(" · "))),
      h("button", { class: "btn ghost small", onclick: async () => {
        if (!window.confirm(`Revoke the token of ${d.label}? It can't connect with it any more.`)) return;
        await attempt(() => api(`/devices/${d.id}`, { method: "DELETE" }), "Token revoked");
        load();
      } }, "Revoke"))) : [h("div", { class: "device-row muted small" }, "No device tokens yet.")]));
  };
  const personRow = (u) => {
    const self = me?.id === u.id;
    const edit = h("div", { class: "person-edit", hidden: true });
    const role = h("select", { class: "select small", "aria-label": `Role of ${u.name}`, disabled: self && u.role === "admin" && all.filter((x) => x.role === "admin" && !x.disabled).length < 2 },
      ROLES.map(([k, l]) => h("option", { value: k, selected: u.role === k }, l)));
    role.addEventListener("change", async () => { await attempt(() => api(`/users/${u.id}`, { method: "PATCH", body: { role: role.value } }), `${u.name} is now ${role.value === "admin" ? "an admin" : `a ${role.value}`}`); load(); });
    const openEdit = (what) => {
      const input = what === "pin"
        ? h("input", { type: "password", class: "rename-input", inputmode: "numeric", maxlength: 6, autocomplete: "off", placeholder: "New PIN (4–6 digits)", "aria-label": `New PIN for ${u.name}` })
        : h("input", { type: "password", class: "rename-input", autocomplete: "new-password", placeholder: "New password", "aria-label": `New password for ${u.name}` });
      const save = async () => {
        const ok = await attempt(() => api(`/users/${u.id}`, { method: "PATCH", body: { [what]: input.value } }), what === "pin" ? "PIN set" : "Password changed");
        if (ok) load();
      };
      input.addEventListener("keydown", (e) => { if (e.key === "Enter") save(); });
      fillWith(edit, input, h("button", { class: "btn primary small", onclick: save }, "Save"),
        what === "pin" && u.has_pin ? h("button", { class: "btn ghost small", onclick: async () => { await attempt(() => api(`/users/${u.id}`, { method: "PATCH", body: { pin: null } }), "PIN removed"); load(); } }, "Remove PIN") : null,
        h("button", { class: "btn ghost small", onclick: () => { edit.hidden = true; } }, "Cancel"));
      edit.hidden = false;
      setTimeout(() => input.focus(), 0);
    };
    return h("div", { class: `device-row${u.disabled ? " person-off" : ""}`, "data-user": u.id },
      h("div", { class: "person-main" }, avatar(u), h("div", { style: { minWidth: 0 } },
        h("div", { class: "ellipsis", style: { fontWeight: 600 } }, u.name, self ? h("span", { class: "muted small" }, " (you)") : null, u.ipa ? h("span", { class: "badge ipa-badge", title: `FreeIPA account ${u.ipa}` }, "FreeIPA") : null, u.disabled ? h("span", { class: "badge" }, "disabled") : null),
        h("div", { class: "small muted" }, [`last seen ${secs(u.last_seen)}`, `${u.sessions} login${u.sessions === 1 ? "" : "s"}`, u.has_pin ? "PIN" : null].filter(Boolean).join(" · ")))),
      h("div", { class: "person-actions" }, role,
        u.ipa ? null : h("button", { class: "btn ghost small", "data-action": "password", onclick: () => openEdit("password") }, "Password"),
        h("button", { class: "btn ghost small", "data-action": "pin", onclick: () => openEdit("pin") }, u.has_pin ? "PIN" : "Set PIN"),
        u.sessions ? h("button", { class: "btn ghost small", "data-action": "end", onclick: async () => {
          if (self && !window.confirm("This logs you out here too.")) return;
          await attempt(() => api(`/users/${u.id}/sessions`, { method: "DELETE" }), `${u.name}'s logins ended`);
          if (self) location.reload(); else load();
        } }, "End logins") : null,
        self ? null : h("button", { class: "btn ghost small", "data-action": "disable", onclick: async () => {
          await attempt(() => api(`/users/${u.id}`, { method: "PATCH", body: { disabled: !u.disabled } }), u.disabled ? `${u.name} can log in again` : `${u.name} can't log in now`);
          load();
        } }, u.disabled ? "Enable" : "Disable"),
        self ? null : h("button", { class: "icon-btn sm", title: `Delete ${u.name}`, "aria-label": `Delete ${u.name}`, "data-action": "delete", onclick: async () => {
          if (!window.confirm(`Delete ${u.name}? Their logins end.`)) return;
          await attempt(() => api(`/users/${u.id}`, { method: "DELETE" }), `${u.name} deleted`);
          load();
        } }, icon("x"))),
      edit);
  };
  guests.addEventListener("change", async () => {
    await attempt(() => api("/settings/access", { method: "PUT", body: { guests: guests.checked } }), guests.checked ? "Guests can listen" : "Guests need to log in now");
    ME.guests = guests.checked;
  });
  // add a person
  const nName = h("input", { class: "rename-input", maxlength: 40, autocomplete: "off", "aria-label": "Name" });
  const nRole = h("select", { class: "select", "aria-label": "Role" }, ROLES.map(([k, l]) => h("option", { value: k, selected: k === "user" }, l)));
  const nPw = h("input", { type: "password", class: "rename-input", autocomplete: "new-password", "aria-label": "Password" });
  const nPin = h("input", { type: "password", class: "rename-input", inputmode: "numeric", maxlength: 6, autocomplete: "off", "aria-label": "PIN (optional)" });
  const add = async (e) => {
    e.preventDefault();
    const ok = await attempt(() => post("/users", { name: nName.value, role: nRole.value, password: nPw.value, pin: nPin.value || null }), `${nName.value.trim()} added`);
    if (ok) { nName.value = nPw.value = nPin.value = ""; load(); }
  };
  // add a device token
  const dLabel = h("input", { class: "rename-input", maxlength: 80, placeholder: "e.g. Kitchen Pi", "aria-label": "Device name" });
  const addDevice = async (e) => {
    e.preventDefault();
    const r = await attempt(() => post("/devices", { label: dLabel.value }));
    if (!r) return;
    dLabel.value = "";
    devToken.replaceChildren(tokenBox(r.token, `The token for ${r.device.label}, shown only now. Enter it where the device asks for the access key.`));
    load();
  };
  box.append(
    h("div", { class: "settings-group" },
      h("div", { class: "section-title", style: { marginTop: 0 } }, "Guests"),
      h("label", { class: "device-row", style: { borderTop: 0, paddingLeft: 0 } }, guests, h("div", { class: "grow" },
        h("div", { style: { fontWeight: 600 } }, "Guests can listen without logging in"),
        h("div", { class: "small muted" }, "Only from your home network. Guests are listeners."), nets))),
    ipaInfo,
    h("div", { class: "settings-group" },
      h("div", { class: "section-title" }, "People"),
      h("p", { class: "muted small", style: { margin: "-6px 0 10px", maxWidth: "640px" } }, ROLE_HELP),
      people,
      h("div", { class: "sub-title" }, "Add someone"),
      h("form", { class: "people-form add-person", onsubmit: add },
        field("Name", nName), field("Role", nRole), field("Password (at least 6 characters)", nPw), field("PIN (optional)", nPin),
        h("button", { class: "btn primary", type: "submit" }, "Add"))),
    permissionsEditor(),
    zoneLimitsEditor(),
    linkedAppsEditor(),
    h("div", { class: "settings-group" },
      h("div", { class: "section-title" }, "Device tokens"),
      h("p", { class: "muted small", style: { margin: "-6px 0 10px", maxWidth: "640px" } },
        "Speakers, bridges and kiosk screens on your home network connect without one. From elsewhere, or when the server has an access key, a device needs a token: enter it where the device asks for the access key. The Android app gets its own when you log in there."),
      devices,
      h("form", { class: "rename-row add-device", style: { marginTop: "10px", maxWidth: "520px" }, onsubmit: addDevice }, dLabel, h("button", { class: "btn primary small", type: "submit" }, "Add device")),
      devToken));
  load().catch((e) => toast(e.message, true));
  return box;
}

/// Settings → Users and roles → Linked apps (Home Assistant plan, phase 1): apps that asked for access
/// (approve them for a person after comparing the code the app shows), and those linked so far.
const LINKS = { reload: null };
function linkedAppsEditor() {
  const box = h("div", { class: "settings-group linked-apps" }, h("div", { class: "section-title" }, "Linked apps"));
  const body = h("div", {}, h("div", { class: "muted small" }, "Loading…"));
  box.append(h("p", { class: "muted small", style: { margin: "-6px 0 10px", maxWidth: "640px" } },
    "Apps such as Home Assistant ask for access here instead of you typing a password into them. Check that the code matches the one the app shows, then choose who it acts as: it gets that person's rights and limits."), body);
  const draw = async () => {
    const [r, people] = await Promise.all([api("/links"), api("/users").catch(() => [])]);
    const pending = r.pending.map((p) => {
      const who = h("select", { class: "select small", "aria-label": `${p.app} acts as`, "data-field": "user" },
        people.filter((u) => !u.disabled).map((u) => h("option", { value: u.id, selected: u.id === meUser()?.id }, `${u.name} (${u.role})`)));
      return h("div", { class: "device-row link-request", "data-link": p.id },
        h("div", { class: "grow" },
          h("div", { style: { fontWeight: 600 } }, p.name ? `${p.app} (${p.name})` : p.app),
          h("div", { class: "small muted" }, `Code ${p.code}`, p.from ? ` · from ${p.from}` : "")),
        who,
        h("button", { class: "btn primary small", "data-action": "approve-link", onclick: () => attempt(() => post(`/links/${p.id}/approve`, { user_id: +who.value }), `${p.app} linked`).then(draw) }, "Approve"),
        h("button", { class: "btn ghost small", "data-action": "deny-link", onclick: () => attempt(() => api(`/links/${p.id}`, { method: "DELETE" }), "Denied").then(draw) }, "Deny"));
    });
    const linked = r.linked.map((l) => h("div", { class: "device-row linked-app", "data-linked": l.id },
      h("div", { class: "grow" },
        h("div", { style: { fontWeight: 600 } }, l.label),
        h("div", { class: "small muted" }, `Acts as ${l.user} · linked ${new Date(l.created * 1000).toLocaleDateString()}`)),
      h("button", { class: "btn ghost small", "data-action": "unlink", onclick: () => window.confirm(`Unlink ${l.label}? It stops working until it is linked again.`) && attempt(() => api(`/linked/${l.id}`, { method: "DELETE" }), "Unlinked").then(draw) }, "Unlink")));
    body.replaceChildren(...[
      pending.length ? h("div", { class: "sub-title" }, "Asking for access") : null, ...pending,
      linked.length ? h("div", { class: "sub-title" }, "Linked") : null, ...linked,
      !pending.length && !linked.length ? h("div", { class: "muted small" }, "No apps linked yet. In Home Assistant, add the Hearth integration and choose to link it.") : null,
    ].filter(Boolean));
  };
  LINKS.reload = () => box.isConnected ? draw().catch(() => {}) : (LINKS.reload = null);
  draw().catch((e) => body.replaceChildren(h("div", { class: "muted small" }, e.message)));
  return box;
}

/// Settings → Users and roles → Permissions: what users and listeners may do (admins: everything).
/// Guests are listeners; devices (bridges, kiosk screens, the app's speaker) act as users.
function permissionsEditor() {
  const box = h("div", { class: "settings-group permissions" }, h("div", { class: "section-title" }, "Permissions"));
  const body = h("div", {}, h("div", { class: "muted small" }, "Loading…"));
  box.append(h("p", { class: "muted small", style: { margin: "-6px 0 10px", maxWidth: "640px" } },
    "Admins may do everything. Guests (not logged in) count as listeners; speakers, bridges and kiosk screens count as users. A role that may not replace what's playing adds to the queue instead."), body);
  const draw = (r) => {
    const m = { user: new Set(r.matrix.user), listener: new Set(r.matrix.listener) };
    const save = async () => {
      const nr = await attempt(() => api("/permissions", { method: "PUT", body: { user: [...m.user], listener: [...m.listener] } }), "Permissions saved");
      if (nr) draw(nr);
    };
    const cell = (role, cap) => {
      const cb = h("input", { type: "checkbox", checked: m[role].has(cap.id), "aria-label": `${role === "user" ? "Users" : "Listeners"}: ${cap.name}`, "data-role": role, "data-cap": cap.id });
      cb.addEventListener("change", () => { cb.checked ? m[role].add(cap.id) : m[role].delete(cap.id); save(); });
      return h("td", { class: "pm-cell" }, cb);
    };
    const same = JSON.stringify([...m.user].sort()) === JSON.stringify([...r.defaults.user].sort()) && JSON.stringify([...m.listener].sort()) === JSON.stringify([...r.defaults.listener].sort());
    fillWith(body, 
      h("table", { class: "pm-table" },
        h("thead", {}, h("tr", {}, h("th", {}, ""), h("th", {}, "Admins"), h("th", {}, "Users"), h("th", {}, "Listeners"))),
        h("tbody", {}, r.caps.map((c) => h("tr", { "data-cap": c.id }, h("td", {}, c.name), h("td", { class: "pm-cell" }, h("input", { type: "checkbox", checked: true, disabled: true, "aria-label": `Admins: ${c.name}` })), cell("user", c), cell("listener", c)))),
          pluginRoleRows()),
      same ? null : h("button", { class: "btn ghost small", style: { marginTop: "10px" }, "data-action": "reset-permissions", onclick: async () => {
        const nr = await attempt(() => api("/permissions", { method: "PUT", body: r.defaults }), "Back to the defaults");
        if (nr) draw(nr);
      } }, "Back to the defaults"));
  };
  api("/permissions").then(draw).catch((e) => body.replaceChildren(h("div", { class: "muted small" }, e.message)));
  return box;
}

/// Settings → Users and roles → Zone limits (multi-user phase 7): per speaker, for a role or a person:
/// whether they may control it, the highest volume, quiet hours (a lower volume, no playing).
function zoneLimitsEditor() {
  const box = h("div", { class: "settings-group zone-limits" }, h("div", { class: "section-title" }, "Zone limits"));
  const body = h("div", {}, h("div", { class: "muted small" }, "Loading…"));
  box.append(h("p", { class: "muted small", style: { margin: "-6px 0 10px", maxWidth: "640px" } },
    "Limit what people may do with a speaker: only look at it, a highest volume, quiet hours with a lower volume or no playing at all (pausing still works). A person's own rule wins over their role's; admins are never limited. Guests count as listeners, kiosk screens and bridges as users. A zone of several speakers follows the strictest."), body);
  let rules = [], people = [], outputs = [];
  const save = async () => {
    const r = await attempt(() => api("/zone-limits", { method: "PUT", body: { rules } }), "Zone limits saved");
    if (r) rules = r.rules;
    else rules = (await api("/zone-limits").catch(() => ({ rules }))).rules;
    draw();
  };
  const num = (v) => (v === "" || v == null ? null : Math.max(0, Math.min(100, Math.round(+v))));
  const row = (r, i) => {
    const who = h("select", { class: "select small", "aria-label": "For", "data-field": "who" },
      h("option", { value: "role:listener", selected: r.who === "role:listener" }, "Listeners and guests"),
      h("option", { value: "role:user", selected: r.who === "role:user" }, "Users and devices"),
      people.filter((u) => u.role !== "admin").map((u) => h("option", { value: `user:${u.id}`, selected: r.who === `user:${u.id}` }, u.name)));
    const out = h("select", { class: "select small", "aria-label": "Speaker", "data-field": "output" },
      outputs.map((o) => h("option", { value: o.id, selected: r.output === o.id }, o.name)),
      outputs.some((o) => o.id === r.output) ? null : h("option", { value: r.output, selected: true }, `${r.output} (not here now)`));
    const control = h("input", { type: "checkbox", checked: r.control !== false, "aria-label": "May control", "data-field": "control" });
    const max = h("input", { type: "number", min: 0, max: 100, class: "rename-input num", value: r.max_volume ?? "", placeholder: "100", "aria-label": "Highest volume", "data-field": "max_volume" });
    const q = r.quiet || {};
    const from = h("input", { type: "time", class: "rename-input", value: q.from || "", "aria-label": "Quiet hours from", "data-field": "from" });
    const to = h("input", { type: "time", class: "rename-input", value: q.to || "", "aria-label": "Quiet hours until", "data-field": "to" });
    const qmax = h("input", { type: "number", min: 0, max: 100, class: "rename-input num", value: q.max_volume ?? "", placeholder: "–", "aria-label": "Highest volume in quiet hours", "data-field": "quiet_volume" });
    const noPlay = h("input", { type: "checkbox", checked: !!q.no_play, "aria-label": "No playing in quiet hours", "data-field": "no_play" });
    const change = () => {
      // quiet hours need both times: wait for the other one
      if (!from.value !== !to.value) return;
      const quiet = from.value && to.value ? { from: from.value, to: to.value, max_volume: num(qmax.value), no_play: noPlay.checked } : null;
      rules[i] = { who: who.value, output: out.value, control: control.checked, max_volume: num(max.value), quiet };
      save();
    };
    for (const el of [who, out, control, max, from, to, qmax, noPlay]) el.addEventListener("change", change);
    return h("tr", { "data-rule": i },
      h("td", {}, who), h("td", {}, out), h("td", { class: "pm-cell" }, control), h("td", {}, max),
      h("td", { class: "zl-quiet" }, from, h("span", { class: "muted" }, "–"), to), h("td", {}, qmax), h("td", { class: "pm-cell" }, noPlay),
      h("td", {}, h("button", { class: "icon-btn sm", title: "Remove this rule", "aria-label": "Remove this rule", "data-action": "remove-rule", onclick: () => { rules.splice(i, 1); save(); } }, icon("x"))));
  };
  const draw = () => {
    const taken = new Set(rules.map((r) => `${r.who}|${r.output}`));
    const free = ["role:listener", "role:user"].flatMap((w) => outputs.map((o) => [w, o.id])).find(([w, o]) => !taken.has(`${w}|${o}`));
    fillWith(body, 
      rules.length ? h("div", { class: "zl-scroll" }, h("table", { class: "pm-table zl-table" },
        h("thead", {}, h("tr", {}, ["For", "Speaker", "May control", "Highest volume", "Quiet hours", "Volume then", "No playing", ""].map((t) => h("th", {}, t)))),
        h("tbody", {}, rules.map(row)))) : h("div", { class: "muted small zl-none" }, "No limits: everyone may control every speaker their role allows."),
      outputs.length ? h("button", { class: "btn ghost small", style: { marginTop: "10px" }, "data-action": "add-rule", disabled: !free, onclick: () => {
        rules.push({ who: free[0], output: free[1], control: true, max_volume: null, quiet: null });
        save();
      } }, "Add a limit") : null);
  };
  Promise.all([api("/zone-limits"), api("/users"), api("/outputs")]).then(([r, u, o]) => { rules = r.rules; people = u; outputs = o; draw(); })
    .catch((e) => body.replaceChildren(h("div", { class: "muted small" }, e.message)));
  return box;
}

/// A picture made at most 256 px (JPEG) for an avatar; the file itself where that can't be done.
async function smallPicture(f) {
  if (typeof createImageBitmap !== "function") return f;
  const bmp = await createImageBitmap(f);
  const k = Math.min(1, 256 / Math.max(bmp.width, bmp.height));
  const c = document.createElement("canvas");
  c.width = Math.round(bmp.width * k); c.height = Math.round(bmp.height * k);
  c.getContext("2d").drawImage(bmp, 0, 0, c.width, c.height);
  return await new Promise((ok, bad) => c.toBlob((b) => (b ? ok(b) : bad(new Error("no picture"))), "image/jpeg", 0.88));
}

/// Settings → Change log (multi-user phase 11): every change admins (and people with the
/// rights) made, with before and after; undo where it can be undone.
const CL_AREAS = [["", "Everything"], ["metadata", "Metadata"], ["covers", "Covers"], ["tags", "Tags"], ["eq", "EQ"], ["settings", "Settings"], ["permissions", "Permissions"], ["people", "People"], ["devices", "Devices"], ["history", "History"], ["playlists", "Playlists"]];
function settingsChangelog() {
  const box = h("div", { class: "changelog" });
  const person = h("select", { class: "select", "aria-label": "Person" }, h("option", { value: "" }, "Everyone"));
  const area = h("select", { class: "select", "aria-label": "Kind" }, CL_AREAS.map(([v, l]) => h("option", { value: v }, l)));
  const period = h("select", { class: "select", "aria-label": "Since" }, [["", "Any time"], ["1", "Today"], ["7", "Last 7 days"], ["30", "Last 30 days"]].map(([v, l]) => h("option", { value: v }, l)));
  const list = h("div", { class: "cl-list" }, h("div", { class: "muted small" }, "Loading…"));
  const more = h("button", { class: "btn ghost small", hidden: true }, "Older");
  const days = h("input", { type: "number", min: 30, max: 3650, class: "rename-input num", "aria-label": "Days to keep" });
  let entries = [];
  const qs = (extra = {}) => {
    const q = new URLSearchParams({ limit: 100, ...extra });
    if (person.value) q.set("user", person.value);
    if (area.value) q.set("area", area.value);
    if (period.value) q.set("from", String(Date.now() - +period.value * 86400e3));
    return q.toString();
  };
  const pretty = (v) => (v == null ? "—" : JSON.stringify(v, null, 1).replace(/\n\s*/g, " "));
  const row = (e) => {
    const details = h("div", { class: "cl-details small", hidden: true },
      e.before != null || e.after != null ? [h("div", {}, h("span", { class: "muted" }, "Before: "), h("code", {}, pretty(e.before))), h("div", {}, h("span", { class: "muted" }, "After: "), h("code", {}, pretty(e.after)))] : null,
      e.sent ? h("div", {}, h("span", { class: "muted" }, "Sent: "), h("code", {}, pretty(e.sent))) : null,
      h("div", { class: "muted" }, `${e.method} ${e.path}`));
    return h("div", { class: `cl-row${e.undone_at ? " undone" : ""}`, "data-entry": e.id, "data-area": e.area },
      avatar(e.user_id ? PEOPLE.byId.get(e.user_id) || { id: e.user_id, name: e.who } : null, "sm"),
      h("div", { class: "grow cl-text" },
        h("div", {}, h("span", { class: "act-who" }, e.who), " ", e.link ? h("a", { href: e.link }, e.summary) : e.summary, " ", h("span", { class: "badge" }, CL_AREAS.find(([v]) => v === e.area)?.[1] || e.area)),
        h("div", { class: "small muted" }, new Date(e.at).toLocaleString(), e.undone_at ? ` · undone by ${e.undone_by} ${ago(e.undone_at)}` : "",
          " · ", h("a", { href: "#", class: "cl-more", onclick: (ev) => { ev.preventDefault(); details.hidden = !details.hidden; } }, "details")),
        details),
      e.undoable && !e.undone_at ? h("button", { class: "btn ghost small", "data-action": "undo", onclick: async () => {
        if (await attempt(() => post(`/changelog/${e.id}/undo`), "Undone")) load();
      } }, icon("undo"), "Undo") : null);
  };
  const draw = () => list.replaceChildren(...(entries.length ? entries.map(row) : [h("div", { class: "muted cl-none" }, "No changes yet.")]));
  const load = async () => {
    const r = await api(`/changelog?${qs()}`);
    entries = r.entries; days.value = r.days;
    more.hidden = entries.length < 100;
    draw();
  };
  more.addEventListener("click", async () => {
    const r = await api(`/changelog?${qs({ before: entries[entries.length - 1].id })}`);
    entries = entries.concat(r.entries); more.hidden = r.entries.length < 100; draw();
  });
  for (const el of [person, area, period]) el.addEventListener("change", load);
  api("/users").then((us) => person.append(...us.map((u) => h("option", { value: u.id }, u.name)))).catch(() => {});
  box.append(
    h("p", { class: "muted small", style: { margin: "0 0 10px", maxWidth: "680px" } },
      "Every change to metadata, covers, tags, EQ, settings, devices, people, permissions and the history, with the values before and after. Metadata, covers, tags, EQ, settings, permissions and deleted playlists (for 30 days) can be undone; a change that something later changed again can't be until that is undone first."),
    h("div", { class: "act-filters" }, person, area, period),
    list, more,
    h("div", { class: "settings-group" }, h("div", { class: "sub-title" }, "Keep entries for"),
      h("div", { class: "rename-row", style: { maxWidth: "320px" } }, days, h("span", { class: "muted small" }, "days"),
        h("button", { class: "btn primary small", "data-action": "save-days", onclick: () => attempt(() => api("/changelog/settings", { method: "PUT", body: { days: +days.value } }), "Saved") }, "Save"))));
  load().catch((e) => list.replaceChildren(h("div", { class: "muted small" }, e.message)));
  return box;
}

/// Settings → Account: your colour, password, PIN, where you're logged in, API tokens.
function settingsAccount() {
  const u = meUser();
  if (!u) return h("p", { class: "muted" }, "Log in to see your account.");
  const box = h("div", { class: "account-settings" });
  const colors = ["#d95926", "#3987e5", "#199e70", "#c98500", "#d55181", "#7a5cd6", "#0ca30c", "#2a9fb0"];
  const chips = h("div", { class: "color-chips", role: "radiogroup", "aria-label": "Colour" }, colors.map((c) => h("button", { type: "button", class: `color-chip${u.color === c ? " on" : ""}`, role: "radio", "aria-checked": String(u.color === c), "aria-label": c, style: { background: c },
    onclick: async () => {
      const r = await attempt(() => api("/me", { method: "PATCH", body: { color: c } }));
      if (r) { ME.who.user = r; renderUserMenu(); renderSettings(); }
    } })));
  const cur = h("input", { type: "password", class: "rename-input", autocomplete: "current-password", "aria-label": "Current password" });
  const pw = h("input", { type: "password", class: "rename-input", autocomplete: "new-password", "aria-label": "New password" });
  const pw2 = h("input", { type: "password", class: "rename-input", autocomplete: "new-password", "aria-label": "New password again" });
  const changePw = async (e) => {
    e.preventDefault();
    if (pw.value !== pw2.value) return toast("The two new passwords aren't the same.", true);
    const ok = await attempt(() => api("/me", { method: "PATCH", body: { current_password: cur.value, password: pw.value } }), "Password changed; you're logged out everywhere else");
    if (ok) { cur.value = pw.value = pw2.value = ""; loadSessions(); }
  };
  const pin = h("input", { type: "password", class: "rename-input", inputmode: "numeric", maxlength: 6, autocomplete: "off", "aria-label": "New PIN" });
  const setPin = async (e) => {
    e.preventDefault();
    const r = await attempt(() => api("/me", { method: "PATCH", body: { pin: pin.value } }), "PIN set");
    if (r) { ME.who.user = r; pin.value = ""; renderSettings(); }
  };
  const sessions = h("div", { class: "device-list sessions-list" });
  const loadSessions = async () => {
    const list = await api("/me/sessions");
    sessions.replaceChildren(...list.map((x) => h("div", { class: "device-row", "data-session": x.id },
      h("div", { class: "grow" }, h("div", { style: { fontWeight: 600 } }, x.label || SESSION_KIND[x.kind], x.current ? h("span", { class: "badge" }, "this browser") : null),
        h("div", { class: "small muted" }, `${SESSION_KIND[x.kind] || x.kind} · since ${secs(x.created)} · last seen ${secs(x.last_seen)}`)),
      h("button", { class: "btn ghost small", onclick: async () => {
        await attempt(() => api(`/me/sessions/${x.id}`, { method: "DELETE" }), x.kind === "api" ? "Token revoked" : "Logged out there");
        if (x.current) location.reload(); else loadSessions();
      } }, x.kind === "api" ? "Revoke" : x.current ? "Log out" : "End"))));
  };
  const tLabel = h("input", { class: "rename-input", maxlength: 80, placeholder: "e.g. Home Assistant", "aria-label": "Token name" });
  const tokenOut = h("div");
  const newToken = async (e) => {
    e.preventDefault();
    const r = await attempt(() => post("/me/tokens", { label: tLabel.value }));
    if (!r) return;
    tLabel.value = "";
    tokenOut.replaceChildren(tokenBox(r.token, "Shown only now. Scripts send it as “Authorization: Bearer …”; they act as you."));
    loadSessions();
  };
  // your picture (multi-user phase 8): made small here before it goes up
  const file = h("input", { type: "file", accept: "image/png,image/jpeg,image/webp,image/gif", hidden: true, "aria-label": "Choose a picture" });
  file.addEventListener("change", async () => {
    const f = file.files?.[0];
    if (!f) return;
    const blob = await smallPicture(f).catch(() => f);
    const r = await attempt(() => fetch("/api/me/avatar", { method: "PUT", headers: { "content-type": blob.type || "application/octet-stream" }, body: blob }).then(async (res) => {
      if (!res.ok) throw new Error((await res.json().catch(() => ({}))).error || `${res.status}`);
      return res.json();
    }), "Picture set");
    if (r) { ME.who.user = { ...u, avatar: r.avatar }; await loadPeople(); renderUserMenu(); renderSettings(); }
  });
  const pic = PEOPLE.byId.get(u.id)?.avatar || u.avatar;
  const app = window.HearthApp;
  const upnext = h("input", { type: "checkbox", checked: app?.upNextEnabled ? !!app.upNextEnabled() : upNextOn(), "aria-label": "Tell me when my song is up next" });
  upnext.addEventListener("change", async () => {
    store.set("hearth.upnext", upnext.checked ? "on" : "off");
    try { app?.setUpNext?.(upnext.checked); } catch { /* an old app */ }
    if (upnext.checked && typeof Notification !== "undefined" && Notification.permission === "default" && !window.HearthApp) {
      try { await Notification.requestPermission(); } catch { /* not offered */ }
    }
  });
  box.append(
    h("div", { class: "settings-group" },
      h("div", { class: "device-row", style: { borderTop: 0, paddingLeft: 0 } }, avatar(u, "lg"), h("div", { class: "grow" },
        h("div", { style: { fontWeight: 600 } }, u.name), h("div", { class: "small muted um-role" }, u.role)),
        h("div", { class: "pic-actions" }, file,
          h("button", { class: "btn ghost small", "data-action": "pick-avatar", onclick: () => file.click() }, pic ? "Change picture" : "Add a picture"),
          pic ? h("button", { class: "btn ghost small", "data-action": "remove-avatar", onclick: async () => {
            try { await api("/me/avatar", { method: "DELETE" }); } catch (e) { return toast(e.message, true); }
            toast("Picture removed");
            ME.who.user = { ...u, avatar: null }; await loadPeople(); renderUserMenu(); renderSettings();
          } }, "Remove picture") : null)),
      h("div", { class: "sub-title" }, "Colour"), chips),
    h("div", { class: "settings-group" },
      h("div", { class: "section-title" }, "Notifications"),
      h("label", { class: "device-row", style: { borderTop: 0, paddingLeft: 0 } }, upnext, h("div", { class: "grow" },
        h("div", { style: { fontWeight: 600 } }, "Tell me when my song is up next"),
        h("div", { class: "small muted" }, "When something you queued plays next in a zone you share: party mode is on, someone else added songs, or someone else is listening there. In the browser as a notification while Hearth isn't in front (if you allow it), in the Android app as a phone notification.")))),
    h("div", { class: "settings-group" },
      h("div", { class: "section-title" }, "Password"),
      // linked to FreeIPA: Hearth keeps no password of theirs
      u.ipa ? h("p", { class: "muted small ipa-password", style: { margin: "-6px 0 10px", maxWidth: "640px" } }, `You log in with your FreeIPA account (${u.ipa}). Change your password in FreeIPA.`)
        : h("form", { class: "people-form change-password", onsubmit: changePw },
          field("Current password", cur), field("New password", pw), field("New password again", pw2),
          h("button", { class: "btn primary", type: "submit" }, "Change password"))),
    h("div", { class: "settings-group" },
      h("div", { class: "section-title" }, "PIN"),
      h("p", { class: "muted small", style: { margin: "-6px 0 10px", maxWidth: "640px" } }, "On shared screens (a tablet, a kiosk) you switch in with your PIN instead of your password; it works only on your home network."),
      h("form", { class: "rename-row set-pin", style: { maxWidth: "420px" }, onsubmit: setPin }, pin,
        h("button", { class: "btn primary small", type: "submit" }, u.has_pin ? "Change PIN" : "Set PIN"),
        u.has_pin ? h("button", { type: "button", class: "btn ghost small", onclick: async () => {
          const r = await attempt(() => api("/me", { method: "PATCH", body: { pin: null } }), "PIN removed");
          if (r) { ME.who.user = r; renderSettings(); }
        } }, "Remove") : null)),
    h("div", { class: "settings-group" },
      h("div", { class: "section-title" }, "Where you're logged in"),
      sessions),
    h("div", { class: "settings-group" },
      h("div", { class: "section-title" }, "API tokens"),
      h("form", { class: "rename-row new-token", style: { maxWidth: "520px" }, onsubmit: newToken }, tLabel, h("button", { class: "btn primary small", type: "submit" }, "Create token")),
      tokenOut));
  loadSessions().catch(() => {});
  return box;
}

async function attempt(fn, okMsg) {
  try {
    const r = await fn();
    if (okMsg) toast(okMsg);
    return r;
  } catch (e) {
    toast(e.message, true);
  }
}

function setRangeFill(input) {
  const min = +input.min || 0, max = +input.max || 100;
  input.style.setProperty("--fill", `${((+input.value - min) / (max - min || 1)) * 100}%`);
}

const store = {
  get(k, d) { try { return localStorage.getItem(k) ?? d; } catch { return d; } },
  set(k, v) { try { localStorage.setItem(k, v); } catch { /* private mode */ } },
};

// ---------- kiosk (a bridge's screen) ----------
/// `?kiosk=1&output=<id>[&token=…][&idle=s]`: the page a Hearth bridge's screen opens. It
/// shows the zone of that output (following it when grouped or ungrouped), opens Now Playing
/// expanded, goes back there after `idle` seconds without a touch (60), and logs in with the
/// bridge's kiosk token when the server needs an access key.
const KIOSK = (() => {
  let q;
  try { q = new URLSearchParams(location.search); } catch { return null; }
  if (q.get("kiosk") !== "1") return null;
  return {
    output: q.get("output"),
    token: q.get("token"),
    idleMs: Math.max(5, +q.get("idle") || 60) * 1000,
    // how often to look for a new version of the web app (it reloads itself: nobody is there to)
    updateMs: Math.max(1, +q.get("update") || 60) * 1000,
    // the screen looks like an appliance: the VU view fills it, edge to edge, without buttons
    // (Settings → Speakers → its screen → Appliance look)
    appliance: q.get("appliance") === "1",
    // a view this screen always shows, whatever the appearance profile says (Settings →
    // Devices → its screen → View): "cover" or "vu"
    view: ["cover", "vu"].includes(q.get("view")) ? q.get("view") : null,
    // the bridge whose screen this is: its view and appliance look come from the server and
    // change live (Settings → Speakers, or the Display panel on another device)
    screen: q.get("screen"),
    // a Pi 3 (1 GB): lighter wave effects
    light: (navigator.deviceMemory ?? 8) <= 1,
    lastTouch: Date.now(),
  };
})();

// ---------- state ----------
const S = {
  zones: new Map(), // id -> snapshot
  pos: new Map(),   // id -> { ms, at } position anchor for interpolation
  zoneId: store.get("hearth.zone", null),
  stats: null,
  scanning: false,
  outputs: [],      // all devices incl. hidden ones (settings)
  services: [],     // streaming service status (TIDAL, Spotify)
  linked: { albums: [], artists: [] },
};
const SERVICE_NAME = { tidal: "TIDAL", spotify: "Spotify", radio: "Radio" };

async function loadServices() {
  try { S.services = await api("/services"); } catch { /* offline */ }
}
async function loadLinked() {
  try { S.linked = await api("/library/linked"); } catch { /* offline */ }
  return S.linked;
}
const configuredServices = () => S.services.filter((s) => s.configured).map((s) => s.service);
const isLinkedAlbum = (svc, id) => S.linked.albums.some((a) => a.service === svc && a.id === id);
const isLinkedArtist = (svc, id) => S.linked.artists.some((a) => a.service === svc && a.id === id);

async function loadOutputs() {
  try { S.outputs = await api("/outputs"); } catch { /* offline */ }
  refreshSpeakerSelects();
  const r = route().name;
  if (r === "settings" && ["devices", "sonos", "device", ""].includes(route().arg)) renderSettings();
  // a speaker's page: only its row follows (redrawing the page would rebuild the correction
  // editor while it's being used: saving a band changes the speaker too)
  else if (r === "settings" && route().arg.startsWith("speaker/")) refreshSpeakerRow(route().arg.slice(8));
  else if (r === "zones") renderZones();
}

/// The phone's own player (Android app): see "Playing on the phone itself" further down.
const PHONE_ZONE = "phone";
const PHONE_ONLY = "This phone plays music from your library only: pick a room in the player bar for this";
const Phone = {
  has: () => typeof window.HearthApp?.phonePlay === "function",
  /// "phone" (its own player) or "speaker" (a zone of the server); apps before the choice: "phone"
  mode() { try { return window.HearthApp.playbackMode?.() || "phone"; } catch { return "phone"; } },
  ok: () => Phone.has() && Phone.mode() === "phone",
  json(fn, d) { try { return JSON.parse(window.HearthApp[fn]()) || d; } catch { return d; } },
  // the player bar asks several times a second: the app's last word, read again after a second
  st: null, stAt: 0,
  state() {
    if (!Phone.st || performance.now() - Phone.stAt > 1000) { Phone.st = Phone.json("phoneState", { active: false }); Phone.stAt = performance.now(); }
    return Phone.st;
  },
  /// The phone's player as a zone (what the player bar, the zone picker and the queue page read).
  zone() {
    const s = Phone.state();
    const queue = (s.active ? s.queue || [] : []).map((t, i) => ({ uid: `phone-${i}`, track_id: t.id, title: t.title, artist: t.artist, album: t.album, album_id: t.album_id,
      duration_ms: t.duration_ms, source: "library", ready: !!t.ready, offline: !!t.offline }));
    const np = s.active ? queue[s.index] || null : null;
    if (np && s.duration_ms) np.duration_ms = s.duration_ms;
    const moving = s.playing && !s.buffering && !s.error;
    return { id: PHONE_ZONE, phone: s, name: "This phone", outputs: [], queue, index: np ? s.index : null, now_playing: np,
      state: !s.active ? "stopped" : s.playing ? "playing" : "paused",
      position_ms: Math.min((s.position_ms || 0) + (moving && s.at ? Math.max(0, Date.now() - s.at) : 0), np?.duration_ms || Infinity),
      shuffle: !!s.shuffle, repeat: s.repeat || "off" };
  },
  offline() { return Phone.json("offlineState", { items: [] }); },
  kept(kind, id) { return (Phone.offline().items || []).find((i) => i.kind === kind && i.id === id) || null; },
  label() {
    const model = (navigator.userAgent.match(/Android[^;)]*;\s*([^;)]+)/) || [])[1];
    return `Hearth app${model ? ` on ${model.trim()}` : ""}`;
  },
  /// The person's token for the app (servers with accounts), asked for once.
  async token() {
    const app = window.HearthApp;
    if (ME.mode !== "users" || !meUser() || app.hasUserToken?.()) return;
    app.setUserToken((await post("/me/tokens", { label: Phone.label() })).token);
  },
  async resolve(body) { await Phone.token(); return post("/offline/resolve", body); },
  async tracks(body) {
    const r = await Phone.resolve(body);
    return [...r.albums.flatMap((a) => a.tracks), ...r.playlists.flatMap((p) => p.tracks), ...r.tracks];
  },
  async play(body, start = 0, shuffle = false) {
    const t = await attempt(() => Phone.tracks(body));
    if (!t) return;
    if (!t.length) return toast(PHONE_ONLY, true);
    window.HearthApp.phonePlay(JSON.stringify(t), Math.min(start, t.length - 1));
    if (shuffle) Phone.ctl("shuffle", 1);
    Phone.st = null;
    // the player bar shows the phone from now on
    if (S.zoneId !== PHONE_ZONE) selectZone(PHONE_ZONE);
    toast("Playing on this phone");
  },
  async add(body, next) {
    const t = await attempt(() => Phone.tracks(body));
    if (!t) return;
    if (!t.length) return toast(PHONE_ONLY, true);
    window.HearthApp.phoneAdd(JSON.stringify(t), next);
    toast(next ? "Plays next on this phone" : "Added to the phone's queue");
  },
  /// A zone's queue request (album, playlist, tracks) for the phone's player.
  queue(body) {
    const r = body.album_id ? { albums: [body.album_id] } : body.playlist_id ? { playlists: [body.playlist_id] } : body.track_ids?.length ? { tracks: body.track_ids } : null;
    if (!r) return toast("On this phone: albums, playlists and tracks from your library. Pick a room in the player bar for this", true);
    const mode = body.mode || "replace";
    if (mode === "replace") return Phone.play(r, body.start || 0, !!body.shuffle);
    return Phone.add(r, mode === "next");
  },
  /// A zone's control action for the phone's player.
  zoneControl(action, extra = {}) {
    const z = Phone.zone();
    if (action === "play_pause") return Phone.ctl("toggle");
    if (action === "seek") return Phone.ctl("seek", extra.position_ms || 0);
    if (action === "shuffle") return Phone.ctl("shuffle", extra.enabled ? 1 : 0);
    if (action === "repeat") return Phone.ctl("repeat", 0, extra.mode || "off");
    if (["play", "pause", "next", "previous", "stop"].includes(action)) return Phone.ctl(action);
    if (action === "jump" && z.queue.length) return Phone.ctl("jump", extra.index || 0);
  },
  async keep(kind, id) {
    const r = await attempt(() => Phone.resolve(kind === "album" ? { albums: [id] } : { playlists: [id] }));
    if (!r) return;
    window.HearthApp.offlineAdd(JSON.stringify(r));
    toast("Downloading to this phone for offline listening");
  },
  remove(kind, id) { window.HearthApp.offlineRemove(kind, id); toast("Offline copy removed from this phone"); },
  ctl(action, value = 0, text = "") { try { window.HearthApp.phoneControl(action, value, text); } catch { /* bridge gone */ } Phone.st = null; },
};

/// Away from home (Android app, through its own WireGuard connection): before music starts in a room at home, the
/// app asks, because nobody there may want it and the person can't hear it. Once per zone until the phone is home
/// again; the phone itself (its own player, or its zone as a speaker) never asks.
const AWAY = { ok: new Set(), paint: null };
/// The app pushes every route change here (and Settings → This device shows it): home again forgets the answers.
window.hearthAway = (st) => { if (!isAway(st) && st?.route !== "checking") AWAY.ok.clear(); AWAY.paint?.(st); };
/// Away: through the app's WireGuard tunnel, or reaching the server "directly" over mobile data or another VPN
/// (Android calls a VPN app's network "other network"), e.g. with the phone's own WireGuard app switched on.
const isAway = (st) => st?.route === "tunnel" || (st?.route === "direct" && (st.network === "mobile data" || st.network === "other network"));
function awayNow() {
  const app = window.HearthApp;
  if (typeof app?.awayStatus !== "function") return false;
  let st = {};
  try { st = JSON.parse(app.awayStatus()) || {}; } catch { /* bridge gone */ }
  const away = isAway(st);
  if (!away) AWAY.ok.clear();
  return away;
}
/// The phone's own zone: its player, or the zone of its speaker alone (speaker mode).
function isPhoneZone(z) {
  if (!z || z.id === PHONE_ZONE || z.phone) return true;
  let out = "";
  try { out = window.HearthApp?.speakerOutputId?.() || ""; } catch { /* older app */ }
  return !!out && z.outputs?.length === 1 && z.outputs[0].id === out;
}
/// Resolves to true when the room may play: at home, the phone itself, or the person said so.
/// `onPhone` (optional) is what "Play on this phone" does instead; without it, or in speaker mode, there is no such button.
function awayOk(z, onPhone = null) {
  if (!z || isPhoneZone(z) || !awayNow() || AWAY.ok.has(z.id)) return Promise.resolve(true);
  return new Promise((resolve) => {
    let done = false;
    const end = (v) => { if (done) return; done = true; resolve(v); };
    const pick = (v) => { if (v === true) AWAY.ok.add(z.id); end(v); closeModal(); };
    const phone = Phone.ok() ? onPhone || (() => selectZone(PHONE_ZONE)) : null;
    modal((m) => m.append(
      h("h2", {}, "You're not at home"),
      h("p", {}, "This phone reaches Hearth through WireGuard. ", h("b", {}, zoneLabel(z)), " is at home: what plays there, you won't hear, and whoever is there will."),
      h("div", { class: "row away-ask", style: { gap: "8px", justifyContent: "flex-end", flexWrap: "wrap", marginTop: "14px" } },
        h("button", { class: "btn ghost", "data-action": "away-cancel", onclick: () => pick(false) }, "Cancel"),
        phone ? h("button", { class: "btn ghost", "data-action": "away-phone", onclick: () => { pick(false); phone(); } }, icon("phone"), "Play on this phone") : null,
        h("button", { class: "btn primary", "data-action": "away-play", onclick: () => pick(true) }, `Play in ${zoneLabel(z)}`))),
      "away-warn", () => end(false));
  });
}
/// Plugins' API calls: one that starts music in a zone (`body.zone`, or a zone's queue, radio, input, Sonos
/// service, Spotify transfer, or a starting control) asks first like the app's own buttons do.
const AWAY_STARTS = /^\/zones\/([^/?]+)\/(queue|radio|input|play_service|spotify\/transfer|control)(?:\?|$)/;
async function pluginApi(path, opts = {}) {
  if ((opts.method || "GET").toUpperCase() === "POST") {
    const m = String(path).match(AWAY_STARTS);
    const body = opts.body && typeof opts.body === "object" ? opts.body : {};
    const id = body.zone || (m && (m[2] !== "control" || STARTS.has(body.action)) ? decodeURIComponent(m[1]) : null);
    const z = id != null ? S.zones.get(String(id)) : null;
    if (z && (m?.[2] !== "control" || z.state !== "playing") && !(await awayOk(z))) throw new Error("Not played: you're away from home");
  }
  return api(path, opts);
}

// ----- This Browser (the web app as a speaker; the rest is at the end of this file) -----
const WEP = { ep: null, state: "off", otherTab: false, autoSelect: false };
const myOutputId = () => {
  const id = store.get("hearth.endpoint.id", "");
  return id && (WEP.ep || store.get("hearth.endpoint.enabled", "0") === "1") ? `ep:${id}` : null;
};
/// This browser's own speaker zone (alone, not grouped).
const isMyZone = (z) => { const id = myOutputId(); return !!id && !!z && z.outputs.length === 1 && z.outputs[0].id === id; };
/// Zone name for display: "This Browser" for its own zone, as others see it otherwise.
const zoneLabel = (z) => (isMyZone(z) ? "This Browser" : z?.name ?? "");
/// A browser speaker in this zone is waiting for a click on its page.
const zoneNeedsClick = (z) => z?.signal_path?.outputs?.find((o) => o.health?.needs_gesture);
const mineFirst = (a, b) => isMyZone(b) - isMyZone(a);

function currentZone() {
  if (S.zoneId === PHONE_ZONE && Phone.ok()) return Phone.zone();
  if (S.zoneId && S.zones.has(S.zoneId)) return S.zones.get(S.zoneId);
  // Fall back to a playing zone, then the first one.
  const zones = sortedZones();
  const z = zones.find((z) => z.state === "playing") || zones[0] || null;
  if (z) S.zoneId = z.id;
  return z;
}
function selectZone(id) {
  S.zoneId = id;
  store.set("hearth.zone", id);
  if (id !== PHONE_ZONE) store.set("hearth.lastzone", id);
  // a person's zone follows them to other devices (not a kiosk's)
  if (id !== PHONE_ZONE && meUser() && !KIOSK && ME.prefs?.zone !== id) { ME.prefs = { ...(ME.prefs || {}), zone: id }; api("/me/prefs", { method: "PUT", body: { zone: id } }).catch(() => {}); }
  renderPlayer();
  rerenderIfZoneDependent();
}
/// A zone picked by hand: away from home, ask first (see awayOk).
async function pickZone(id) {
  if (id !== PHONE_ZONE && !(await awayOk(S.zones.get(id)))) return false;
  selectZone(id);
  return true;
}
function sortedZones() {
  return [...S.zones.values()].sort((a, b) => mineFirst(a, b) ||
    (b.state === "playing") - (a.state === "playing") || a.name.localeCompare(b.name));
}
function livePosition(z) {
  const p = S.pos.get(z.id);
  if (!p) return z.position_ms;
  return z.state === "playing" ? p.ms + (performance.now() - p.at) : p.ms;
}
function zoneVolume(z) {
  if (!z || !z.outputs.length) return 0;
  return Math.round(z.outputs.reduce((a, o) => a + o.volume, 0) / z.outputs.length);
}

// ---------- websocket ----------
let ws, wsRetry = 500;
function connect() {
  const conn = $("#conn");
  ws = new WebSocket(`${location.protocol === "https:" ? "wss" : "ws"}://${location.host}/api/ws`);
  ws.onopen = () => {
    wsRetry = 500;
    conn.dataset.state = "open";
    conn.textContent = "connected";
    S.zones.clear();
    loadStats();
    loadOutputs();
    loadServices();
    loadLinked();
    initProfiles();
    loadPlugins();
    if (KIOSK) kioskCheckUpdate(); // back after a server restart: maybe with a new web app
  };
  ws.onmessage = (ev) => {
    let m;
    try { m = JSON.parse(ev.data); } catch { return; }
    onEvent(m);
    Plugins.emitEvent(m);
    if (m.type === "plugin_notice") {
      // a plugin backend's notification, for everyone or for this person
      if (m.user == null || m.user === meUser()?.id) toast([m.title, m.body].filter(Boolean).join(": "));
    }
    if (m.type === "plugins_changed") {
      loadPlugins();
      redrawPluginsTab();
    }
    // a USB device on a bridge came or went, or a firmware update moved on
    if (m.type === "serial_changed") redrawPluginsTab();
  };
  ws.onclose = () => {
    conn.dataset.state = "closed";
    conn.textContent = "reconnecting…";
    setTimeout(connect, wsRetry);
    wsRetry = Math.min(wsRetry * 2, 8000);
  };
}

let zoneRenderQueued = false;
function onEvent(m) {
  switch (m.type) {
    case "appearance_changed":
    case "appearance_removed":
      onProfileEvent(m);
      break;
    case "themes_changed":
      AP.themes = null;
      if (AP.box?.isConnected && !ED.open) loadThemes(AP.box);
      break;
    case "zone_changed":
      if (m.zone.recognized) m.zone.recognized._at = performance.now();
      S.zones.set(m.zone.id, m.zone);
      checkUpNext(m.zone);
      if (WEP.autoSelect && isMyZone(m.zone)) setTimeout(wepRefresh, 0);
      S.pos.set(m.zone.id, { ms: m.zone.position_ms, at: performance.now() });
      scheduleZoneRender();
      break;
    case "zone_removed":
      S.zones.delete(m.zone_id);
      S.pos.delete(m.zone_id);
      scheduleZoneRender();
      break;
    case "position": {
      const z = S.zones.get(m.zone_id);
      if (z) z.position_ms = m.position_ms;
      S.pos.set(m.zone_id, { ms: m.position_ms, at: performance.now() });
      break;
    }
    case "outputs_changed":
      clearTimeout(onEvent.outTimer);
      onEvent.outTimer = setTimeout(loadOutputs, 150);
      break;
    case "waves_changed":
      // A wave theme was added, changed or removed: reload the list and redraw.
      loadWaves(true).then(() => { if (AP.box?.isConnected) loadThemes(AP.box); tick(); });
      break;
    case "bridges_changed":
      // A bridge connected, disconnected, or its devices or settings changed.
      clearTimeout(onEvent.brTimer);
      onEvent.brTimer = setTimeout(() => { refreshDevices?.(); kioskScreen(); }, 150);
      break;
    case "inputs_changed":
      // An input was added, removed, switched on or off, or started/stopped recording.
      clearTimeout(onEvent.inTimer);
      onEvent.inTimer = setTimeout(async () => {
        await loadRecordings();
        if (route().name === "inputs" || route().name === "radio") { await loadInputs(); const box = document.querySelector(".live-inputs"); if (box) box.replaceChildren(...liveInputsSection()); const link = document.querySelector(".inputs-link"); if (link) link.hidden = !liveInputs.length; }
        refreshDevices?.();
      }, 150);
      break;
    case "cover_changed":
      onCoverChanged(m.album_id, m.v);
      break;
    case "meta_changed":
      onMetaChanged(m.albums, m.moved);
      break;
    case "plays_changed":
      if (route().name === "history" && PLAYS.box?.isConnected) { clearTimeout(PLAYS.t); PLAYS.t = setTimeout(() => loadPlays(true), 400); }
      else if (route().name === "history" && document.querySelector(".reports")) { clearTimeout(PLAYS.rt); PLAYS.rt = setTimeout(() => render(), 5000); }
      break;
    case "history_changed":
      if (route().name === "inputs" && HIST.box?.isConnected) { clearTimeout(HIST.t); HIST.t = setTimeout(drawHistory, 300); }
      break;
    case "eq_assignments_changed":
      EQFOR.clear();
      renderPlayer(); renderZonePanel();
      if (route().name === "now") npRefreshEq();
      if (route().name === "album") render();
      break;
    case "eq_presets_changed":
      eqPresetsCache = null;
      EQFOR.clear(); renderPlayer();
      if (route().name === "eq") EQ.drawOwnPresets?.();
      if (route().name === "settings" && route().arg === "playback") renderSettings();
      break;
    case "art_updated":
      onArtUpdated(m.kind, m.id);
      break;
    case "analysis_updated": {
      // A waveform became available: drop a cached "not yet" for that track and redraw.
      if (WF.cache.get(m.track_id) === null) WF.cache.delete(m.track_id);
      if (currentZone()?.now_playing?.track_id === m.track_id) { WF.cache.delete(m.track_id); drawPlayerWaveform(); }
      break;
    }
    case "rips_changed":
      clearTimeout(onEvent.ripTimer);
      onEvent.ripTimer = setTimeout(loadRips, 100);
      break;
    case "spotify_changed": {
      // the Spotify card's device states, while it is open
      const card = document.getElementById("spotify-settings");
      if (card) { clearTimeout(onEvent.spTimer); onEvent.spTimer = setTimeout(() => paintSpotifyDevices(card), 150); }
      break;
    }
    case "home_assistant_changed": {
      const box = document.getElementById("ha-settings");
      if (box && settingsHomeAssistant.paint) { clearTimeout(onEvent.haTimer); onEvent.haTimer = setTimeout(() => { if (!box.contains(document.activeElement)) settingsHomeAssistant.paint(); }, 300); }
      break;
    }
    case "spotify_library_changed": {
      // redraw a library page only when what Spotify holds really changed (a sync that found
      // nothing new leaves the page, its scroll and filter alone)
      const ids = (x) => x ? ["albums", "artists", "playlists"].map((k) => x[k].map((i) => i.id).join(",")).join("|") : "";
      const before = ids(S.spSaved);
      loadSpotifySaved(true).then((now) => {
        if (ids(now) !== before && ["albums", "artists", "playlists", "artist"].includes(route().name)) render();
        if (SPSYNC.draw) SPSYNC.draw(now.state);
      });
      break;
    }
    case "links_changed":
      // an app asked to be linked: admins hear about it wherever they are
      if (ME.admin && ME.mode === "users") {
        if (LINKS.reload) LINKS.reload();
        else api("/links").then((r) => { if (r.pending.length > (onEvent.linksWaiting || 0)) toast(`${r.pending.at(-1).app} asks to be linked: Settings → Users and roles → Linked apps`); onEvent.linksWaiting = r.pending.length; }).catch(() => {});
      }
      break;
    case "suggestions_changed":
      if (route().name === "review" && (!route().arg || route().arg === "suggestions")) render();
      break;
    case "drafts_changed":
      setDraftBadge(m.count);
      if (RECS.size) loadRecordings();
      if (route().name === "review" && !route().arg) render();
      else if (route().name === "review") REVIEW.changed?.();
      break;
    case "activity_changed":
      if (route().name === "activity") { clearTimeout(onEvent.actTimer); onEvent.actTimer = setTimeout(() => ACT.reload?.(), 250); }
      break;
    case "people_changed":
      loadPeople().then(() => { renderUserMenu(); if (["queue", "playlist", "activity"].includes(route().name)) render(); });
      break;
    case "playlist_changed": {
      // someone (here or elsewhere) changed a playlist: the page showing it follows
      const r = route();
      if (r.name === "playlist" && +r.arg === m.id && !DRAG.active) renderPlaylist(r.arg, ++renderToken);
      else if (r.name === "playlists") render();
      break;
    }
    case "tags_changed":
      // Genres arrived from MusicBrainz: refresh the tag lists, but don't disturb other pages.
      tagsCache = null;
      clearTimeout(onEvent.tagTimer);
      onEvent.tagTimer = setTimeout(() => { if (route().name === "tags") render(); }, 1500);
      break;
    case "scan_started":
      S.scanning = true;
      renderStats();
      break;
    case "scan_progress":
      S.scanning = true;
      renderStats(m.scanned);
      break;
    case "scan_finished":
      S.scanning = false;
      loadStats();
      if (m.added || m.removed || m.updated) {
        toast(`Library updated: +${m.added} / ${m.updated} changed / −${m.removed}`);
        if (["albums", "artists", "artist", "album", "search"].includes(route().name)) render();
      }
      break;
  }
}
function scheduleZoneRender() {
  if (zoneRenderQueued) return;
  zoneRenderQueued = true;
  requestAnimationFrame(() => {
    zoneRenderQueued = false;
    kioskFollow();
    renderPlayer();
    renderZonePanel();
    rerenderIfZoneDependent();
  });
}
function rerenderIfZoneDependent() {
  const r = route().name;
  if (r === "zones") renderZones();
  else if (r === "queue") renderQueue(true);
  else if (r === "settings" && route().arg === "zones") renderSettings();
  else if (r === "now") npOnZoneChange();
  else if (["album", "playlist", "playlists", "spotify", "search"].includes(r)) markPlayingTracks();
  if (r === "history") refreshSpeakerSelects();
  // the Equalizer opened before the zones were known (a reload, a bookmark): draw it now
  else if (r === "eq" && S.zones.size && !EQ.canvas?.isConnected) render();
}

async function loadStats() {
  try {
    const st = await api("/status");
    S.auth = !!st.auth;
    S.httpsPort = st.https_port || null;
    if (st.users) ME.mode = "users";
    if (st.auth && !st.authorized) return showLogin();
    S.stats = st.library;
    S.scanning = st.scanning;
    S.server = { version: st.version, release: !!st.release, protocol: st.protocol, plugin_api: st.plugin_api, name: st.server_name };
  } catch { /* offline */ }
  renderStats();
}
function renderStats(scanned) {
  const el = $("#lib-stats");
  el.replaceChildren();
  if (S.stats) {
    el.append(`${S.stats.albums} albums · ${S.stats.tracks} tracks`, h("br"), fmtLong(S.stats.duration_ms));
  }
  if (S.scanning) el.append(h("div", { class: "scan-bar", style: { marginTop: "6px" } }), scanned ? `Scanning… ${scanned} files` : "Scanning…");
  $("#rescan").disabled = S.scanning;
}

// ---------- playback actions ----------
function needZone() {
  const z = currentZone();
  if (!z) toast("No zones available. Connect an output first.", true);
  if (z?.phone) { toast(PHONE_ONLY, true); return null; }
  return z;
}
/// Actions that start a stopped or paused zone (away from home they ask first; pausing never does).
const STARTS = new Set(["play", "play_pause", "next", "previous", "jump"]);
const control = async (action, extra = {}) => {
  if (currentZone()?.phone) return Phone.zoneControl(action, extra);
  const z = needZone();
  if (!z) return;
  if (STARTS.has(action) && z.state !== "playing" && !(await awayOk(z))) return;
  attempt(() => post(`/zones/${z.id}/control`, { action, ...extra }));
};
async function queue(body, msg) {
  if (currentZone()?.phone) return Phone.queue(body);
  const z = needZone();
  if (!z || !(await awayOk(z, () => Phone.queue(body)))) return;
  const busy = z.state !== "stopped" && z.queue.length > 0;
  const said = (r, fallback) => {
    if (r?.requested) toast(r.waiting ? "Requested: it waits for approval, then takes its turn" : "Requested: it takes its turn");
    else if (r && fallback) toast(fallback);
  };
  if (!z.party && (body.mode || "replace") === "replace" && busy && !can("replace") && can("add")) {
    const { start, ...rest } = body;
    return attempt(() => post(`/zones/${z.id}/queue`, { ...rest, mode: "append" })).then((r) => said(r, "Added to the queue (only admins replace what's playing)"));
  }
  attempt(() => post(`/zones/${z.id}/queue`, body)).then((r) => said(r, msg?.replace("%z", z.name)));
}
const playAlbum = (albumId, start = 0) => queue({ album_id: albumId, mode: "replace", start });
async function playService(service, kind, id, start = 0) {
  if (service === "spotify") return playSpotify(kind, id, start);
  const z = needZone();
  if (!z || !(await awayOk(z))) return;
  if (!z.streaming) {
    toast(`${SERVICE_NAME[service]} plays on Sonos speakers. Pick a Sonos zone in the player bar.`, true);
    return;
  }
  attempt(() => post(`/zones/${z.id}/play_service`, { service, kind, id, start }), `Playing on ${z.name} via Sonos`);
}
const isLive = (item) => item.source === "radio" || item.source === "capture";
/// Spotify music into Hearth's queue (Spotify library plan): an album, playlist, single track or
/// Liked Songs, like local music (Play, Play next, Add to queue). A Spotify device plays each
/// track for the zone.
function playSpotify(kind, id, start = 0, mode = "replace") {
  const msg = { replace: "Playing in %z", next: "Plays next in %z", append: "Added to the queue in %z" }[mode];
  return queue({ spotify: { kind, id }, mode, start }, msg);
}
/// Play / Play next / Add to queue for Spotify music.
const spotifyActions = (kind, id) => [
  h("button", { class: "btn primary", "data-action": "sp-play", onclick: () => playSpotify(kind, id, 0) }, icon("play"), "Play"),
  h("button", { class: "btn ghost", "data-action": "sp-next", "data-need": "add", title: "Play next", onclick: () => playSpotify(kind, id, 0, "next") }, icon("next-up"), "Play next"),
  h("button", { class: "btn ghost", "data-action": "sp-append", "data-need": "add", title: "Add to queue", onclick: () => playSpotify(kind, id, 0, "append") }, icon("queue"), "Add to queue"),
];
/// Move what Spotify plays elsewhere (a phone) to the current zone.
async function spotifyMoveHere() {
  const z = needZone();
  if (!z || !(await awayOk(z))) return;
  return attempt(() => post(`/zones/${z.id}/spotify/transfer`, {}), `Spotify moves to ${z.name}`);
}
/// What a zone shows as playing: a live input's item, with the track its source reported
/// (a PC's media player, a phone) laid over it, so it looks like a library track.
function shownItem(z) {
  const np = z?.now_playing, rec = z?.recognized;
  if (!np || !rec || !isLive(np)) return np;
  if (rec.listening) return { ...np, listening: true };
  return { ...np, title: rec.title, artist: rec.artist || np.title, album: rec.album || "", album_id: 0, track_id: 0, art_url: rec.art_url || null, duration_ms: rec.duration_ms || 0, recognized: rec };
}
/// Where a recognised track is now (from its source's last report).
function recPosition(z) {
  const rec = z?.recognized;
  if (!rec || rec.position_ms == null) return 0;
  const p = rec.position_ms + (rec.playing && rec._at ? performance.now() - rec._at : 0);
  return rec.duration_ms ? Math.min(p, rec.duration_ms) : p;
}
const recLabel = (rec) => rec.player || ({ mpris: "the computer", android: "the phone", acoustid: "AcoustID" }[rec.source] || rec.source);
const recChip = (rec, cls = "np-chip") => h("span", { class: `${cls} rec-chip`, title: `What ${recLabel(rec)} says is playing on this input` }, `via ${recLabel(rec)}`);
let liveInputs = [];
async function loadInputs() {
  try { liveInputs = await api("/inputs"); } catch { liveInputs = []; }
}
// ---------- physical media on inputs (vinyl, cassette, …) ----------
let MEDIA = { media: [], inputs: {}, icons: [] };
async function loadMedia() { try { MEDIA = await api("/media"); } catch { /* older server */ } return MEDIA; }
const mediumById = (id) => MEDIA.media.find((m) => m.id === id);
/// The media an input may have (all of them when none are chosen).
const inputMedia = (id) => { const c = MEDIA.inputs[id]; return c?.allowed?.length ? c.allowed.map(mediumById).filter(Boolean) : MEDIA.media; };
const inputDefaultMedium = (id) => mediumById(MEDIA.inputs[id]?.default);
const mediumIcon = (m) => icon(m?.icon || "album");
/// A medium chip; with `onclick` a button.
function mediumChip(m, cls = "", onclick = null) {
  return h(onclick ? "button" : "span", { class: `medium-chip ${cls}`, title: m ? `${m.name}${onclick ? " (change)" : ""}` : "Choose what plays here", onclick }, mediumIcon(m), h("span", { class: "ellipsis" }, m ? m.name : "Medium"));
}
/// Choose a medium (for playing, or to change it while it plays).
function mediumPicker(anchor, inputId, current, onPick) {
  popover(anchor, (pop) => {
    pop.classList.add("medium-pop");
    pop.append(h("div", { class: "ph" }, "What's playing?"),
      h("div", { class: "medium-choices" }, inputMedia(inputId).map((m) => h("button", { class: `medium-choice${current?.id === m.id ? " on" : ""}`, "data-medium": m.id,
        onclick: () => { closePopover(); onPick(m); } }, mediumIcon(m), m.name))));
    placePopover(pop, anchor);
  });
}
function playInput(inp, anchor = null) {
  const z = needZone();
  if (!z) return;
  const start = async (m) => (await awayOk(z)) && attempt(() => post(`/zones/${z.id}/input`, { id: inp.id, ...(m ? { medium: m.id } : {}) }), `Playing ${m ? `${m.name} on ` : ""}${inp.name} in ${z.name}`);
  const choices = MEDIA.inputs[inp.id]?.allowed || [];
  if (choices.length > 1 && anchor) mediumPicker(anchor, inp.id, inputDefaultMedium(inp.id), start);
  else start(null);
}
/// An input's media settings: what plays now (when playing), its default, the media it has.
function inputMediaPopover(anchor, inp) {
  popover(anchor, (pop) => {
    pop.classList.add("medium-pop");
    const cfg = MEDIA.inputs[inp.id] || { default: null, allowed: [] };
    const allowed = new Set(cfg.allowed);
    const save = async (next) => {
      const r = await attempt(() => api(`/inputs/${encodeURIComponent(inp.id)}/media`, { method: "PUT", body: next }), "Saved");
      if (r) { MEDIA = r; closePopover(); render(); }
    };
    const playing = sortedZones().some((z) => z.input === inp.id);
    const def = h("select", { class: "select small", "aria-label": "Default medium" }, h("option", { value: "" }, "None"),
      (cfg.allowed.length ? cfg.allowed.map(mediumById).filter(Boolean) : MEDIA.media).map((m) => h("option", { value: m.id, selected: cfg.default === m.id }, m.name)));
    def.addEventListener("change", () => save({ default: def.value || null, allowed: cfg.allowed }));
    pop.append(...[
      playing ? h("div", { class: "ph" }, "Playing now") : null,
      playing ? h("div", { class: "medium-choices" }, inputMedia(inp.id).map((m) => h("button", { class: "medium-choice", "data-medium": m.id, onclick: async () => {
        closePopover();
        await attempt(() => api(`/inputs/${encodeURIComponent(inp.id)}/medium`, { method: "PUT", body: { medium: m.id } }), `Now: ${m.name}`);
      } }, mediumIcon(m), m.name))) : null,
      h("div", { class: "ph" }, "Default"), h("div", { style: { padding: "2px 10px 6px" } }, def),
      h("div", { class: "ph" }, "Media on this input"),
      h("div", { class: "medium-allowed" }, MEDIA.media.map((m) => {
        const cb = h("input", { type: "checkbox", checked: allowed.has(m.id), "data-medium": m.id });
        cb.addEventListener("change", () => {
          const next = MEDIA.media.map((x) => x.id).filter((id) => (id === m.id ? cb.checked : allowed.has(id)));
          save({ default: cfg.default && (next.length === 0 || next.includes(cfg.default)) ? cfg.default : (next[0] || null), allowed: next });
        });
        return h("label", { class: "medium-opt" }, cb, mediumIcon(m), m.name);
      })),
      h("div", { class: "pfoot" }, h("span", { class: "small muted grow" }, "None ticked: any medium."), h("button", { class: "btn ghost small", onclick: () => { closePopover(); ownMediaModal(); } }, "Your own media…")),
    ].filter(Boolean));
    placePopover(pop, anchor);
  });
}
/// Your own media: add (name, icon) and delete.
function ownMediaModal() {
  modal((panel) => {
    const draw = () => {
      const name = h("input", { class: "rename-input", placeholder: "e.g. Lathe cut, Acetate", maxlength: 40, "aria-label": "Name" });
      let ic = MEDIA.icons[0] || "album";
      const icons = h("div", { class: "medium-icons", role: "radiogroup", "aria-label": "Icon" }, MEDIA.icons.map((i) => h("button", { type: "button", class: `te-icon${i === ic ? " on" : ""}`, "data-icon": i, role: "radio", "aria-checked": String(i === ic),
        onclick: (e) => { ic = i; for (const b of icons.children) { b.classList.toggle("on", b === e.currentTarget); b.setAttribute("aria-checked", String(b === e.currentTarget)); } } }, icon(i))));
      const own = MEDIA.media.filter((m) => m.own);
      panel.replaceChildren(h("button", { class: "icon-btn modal-x", title: "Close (Esc)", onclick: closeModal }, icon("x")), h("h2", {}, "Your own media"),
        h("p", { class: "small muted", style: { marginTop: 0 } }, "Besides vinyl, reel-to-reel, cassette, CD, MiniDisc, DAT, 8-track, shellac and tuner."),
        own.length ? h("div", { class: "device-list" }, own.map((m) => h("div", { class: "device-row", "data-medium": m.id }, mediumIcon(m), h("div", { class: "grow" }, m.name),
          h("button", { class: "btn ghost small danger", onclick: async () => {
            if (!window.confirm(`Delete “${m.name}”? Inputs using it forget it.`)) return;
            if (await attempt(() => api(`/media/${encodeURIComponent(m.id)}`, { method: "DELETE" }).then(() => true), "Deleted")) { await loadMedia(); draw(); render(); }
          } }, icon("x"), "Delete")))) : h("p", { class: "muted small" }, "None yet."),
        h("div", { class: "ph", style: { paddingLeft: 0 } }, "Add one"), h("div", { class: "te-row" }, name), icons,
        h("div", { class: "cv-actions" }, h("span", { class: "spacer" }), h("button", { class: "btn primary", onclick: async () => {
          if (!name.value.trim()) return;
          if (await attempt(() => post("/media", { name: name.value.trim(), icon: ic }), "Added")) { await loadMedia(); draw(); render(); }
        } }, "Add")));
    };
    draw();
  }, "meta-edit own-media");
}
/** "96 kHz · 24-bit" for an audio input, nothing for system audio (always 48 kHz/16-bit). */
const inputQuality = (inp) => (inp.kind === "input" && inp.rate ? [fmtRate(inp.rate), inp.bits ? `${inp.bits}-bit` : null, inp.channels === 1 ? "mono" : null].filter(Boolean).join(" · ") : "");
const recDot = (inp) => (inp.active ? h("span", { class: "rec-dot", title: "Live now (a zone or a recording listens)", role: "img", "aria-label": "Live now" }) : null);

// ---------- recording live inputs (ripping plan, phase 2) ----------
const RECS = new Map(); // input id → its recording (with _t0: performance.now() at its start)
async function loadRecordings() {
  let list = [];
  try { list = await api("/recordings"); } catch { /* not allowed or older server */ }
  RECS.clear();
  for (const r of list) RECS.set(r.input_id, { ...r, _t0: performance.now() - r.elapsed_ms });
  paintRecSlots();
}
/// A place showing an input's recording: the REC badge (click: stop) or the record button.
function recSlot(inputId, cls = "") {
  const el = h("span", { class: `rec-slot ${cls}`, "data-rec-input": inputId });
  paintRecSlot(el);
  return el;
}
function paintRecSlots() { for (const el of document.querySelectorAll(".rec-slot")) paintRecSlot(el); tickRecs(); }
function paintRecSlot(el) {
  const id = el.dataset.recInput, r = RECS.get(id);
  const input = liveInputs.find((i) => i.id === id);
  const name = input?.name || "this input";
  // protected inputs (Spotify) are only listened to, never recorded
  if (input?.protected && !r) { el.replaceChildren(); return; }
  // recording switched off in Settings → Plugins
  if (!featureOn("core.recording") && !r) { el.replaceChildren(); return; }
  if (r) {
    const stop = async (e) => {
      e.stopPropagation();
      if (r.stopping || r.cutting) return;
      const ok = await attempt(() => api(`/inputs/${encodeURIComponent(id)}/record`, { method: "DELETE" }).then(() => true), "Stopped: the recording is being cut into tracks, then it waits in Review");
      if (ok) loadRecordings();
    };
    el.replaceChildren(h("button", { type: "button", class: `rec-badge${r.cutting ? " cutting" : ""}`, "data-need-off": "record", title: r.cutting ? "Cutting into tracks…" : `Recording ${name}: click to stop`, "aria-label": "Stop recording", onclick: stop },
      h("i", { class: "rec-light", "aria-hidden": "true" }), h("b", {}, r.cutting ? "CUT" : "REC"), h("span", { class: "rec-time", "data-t0": r._t0 }, fmtTime(r.elapsed_ms)),
      r.tracks ? h("span", { class: "rec-tracks" }, `· ${r.tracks}`) : "", r.cutting ? "" : icon("stop")));
  } else {
    el.replaceChildren(h("button", { type: "button", class: "icon-btn sm rec-btn", "data-need": "record", title: `Record ${name}`, "aria-label": `Record ${name}`, onclick: async (e) => {
      e.stopPropagation();
      const res = await attempt(() => post(`/inputs/${encodeURIComponent(id)}/record`), `Recording ${name}`);
      if (res) loadRecordings();
    } }, icon("record")));
  }
}
function tickRecs() {
  for (const t of document.querySelectorAll(".rec-time[data-t0]")) {
    if (t.closest(".rec-badge.cutting")) continue;
    t.textContent = fmtTime(performance.now() - +t.dataset.t0);
  }
}
setInterval(tickRecs, 1000);
let recogSettings = null;
async function loadRecognition() { try { recogSettings = await api("/recognition"); } catch { recogSettings = null; } }
function inputList() {
  const z = currentZone();
  const acoustid = recogSettings?.key && recogSettings?.fpcalc;
  return h("ul", { class: "station-list" }, liveInputs.map((inp) => {
    const blocked = z && inp.blocked_zones.includes(z.id);
    const meta = blocked
      ? `Can't play on ${z.name}: that's the device it comes from`
      : [`Live from ${inp.device}`, inputQuality(inp), inp.active ? `playing in ${inp.listeners} zone${inp.listeners === 1 ? "" : "s"}` : ""].filter(Boolean).join(" · ");
    const play = (e) => { if (!blocked) playInput(inp, e?.currentTarget?.querySelector?.(".sbody") || e?.currentTarget || null); };
    return h("li", { tabindex: 0, class: blocked ? "disabled" : "", "data-input": inp.id, onclick: play, onkeydown: (e) => { if (e.key === "Enter") play(); } },
      h("div", { class: "art input-art" }, icon(inp.kind === "input" ? "mic" : inp.kind === "browser" ? "globe" : "speaker")),
      h("div", { class: "sbody" }, h("div", { class: "sn ellipsis" }, inp.name, recDot(inp)), h("div", { class: "sm ellipsis" }, meta)),
      mediumChip(inputDefaultMedium(inp.id), "input-medium", (e) => { e.stopPropagation(); inputMediaPopover(e.currentTarget, inp); }),
      acoustid ? (() => {
        const on = !recogSettings.off.includes(inp.id);
        return h("button", { class: `icon-btn sm recog-toggle${on ? " on" : ""}`, "aria-pressed": String(on),
          title: on ? "Recognising tracks with AcoustID (click to stop for this input)" : "Not recognising tracks here (click to recognise them with AcoustID)",
          onclick: async (e) => {
            e.stopPropagation();
            const r = await attempt(() => api(`/inputs/${encodeURIComponent(inp.id)}/recognition`, { method: "PUT", body: { on: !on } }), on ? "Recognition off for this input" : "Recognising tracks on this input");
            if (r) { recogSettings = r; render(); }
          } }, icon("wave"));
      })() : null,
      recSlot(inp.id),
      h("button", { class: "icon-btn sm", title: blocked ? "Pick another zone" : "Play", disabled: blocked, onclick: (e) => { e.stopPropagation(); if (!blocked) playInput(inp, e.currentTarget); } }, icon("play")));
  }));
}

function liveInputsSection() {
  if (!liveInputs.length) {
    return [h("div", { class: "empty inputs-empty" },
      h("h2", {}, "No live inputs yet"),
      h("p", { class: "muted" }, "Switch on an audio input of this server or of a bridge in ", h("a", { href: "#/settings/devices" }, "Settings → Speakers"),
        ", or share a computer's or phone's system audio (hearth-bridge, the Android app)."))];
  }
  return [inputList()];
}

/// Live inputs: what devices play (system audio) and audio inputs (line in, turntable,
/// microphones), each playable in the current zone.
async function renderInputs(_arg, token) {
  await Promise.all([loadInputs(), loadRecognition(), loadMedia(), loadRecordings()]);
  if (stale(token)) return;
  show(
    h("div", { class: "view-head" }, h("h1", {}, "Inputs")),
    h("p", { class: "muted small", style: { margin: "-6px 0 16px", maxWidth: "640px" } },
      "What a device is playing on its standard output, or an audio input such as line in or a turntable, streamed to the zone you pick. Expect a delay of about a second, more on Sonos."),
    h("div", { class: "live-inputs" }, liveInputsSection()),
    ripCards(),
    historySection(),
  );
}

// ---------- History: everything played ("Recently played") ----------
const PLAYS = { box: null, filter: { kind: "", output: "", counted: false, medium: "" }, list: [], more: true };
const PLAY_KINDS = [["", "All"], ["library", "Library"], ["radio", "Radio"], ["input", "Inputs"], ["stream", "Streaming"]];
const playKindIcon = (k) => ({ library: "album", radio: "radio", input: "mic", stream: "wave" }[k] || "album");
function playDayLabel(ms) {
  const d = new Date(ms), now = new Date();
  const day = (x) => new Date(x.getFullYear(), x.getMonth(), x.getDate()).getTime();
  const diff = Math.round((day(now) - day(d)) / 86400000);
  return diff === 0 ? "Today" : diff === 1 ? "Yesterday" : d.toLocaleDateString([], { weekday: "long", day: "numeric", month: "long", year: d.getFullYear() === now.getFullYear() ? undefined : "numeric" });
}
const dayStart = (ms) => { const d = new Date(ms); return new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime(); };
function playRow(p) {
  const cover = p.art_url ? urlArt(p.art_url, p.album || p.title) : art(null, p.album || p.title);
  const len = p.ended ? fmtTime(p.played_ms) : "playing";
  const where = [p.zone_name || p.input_name, p.kind === "radio" ? p.source : null].filter(Boolean).join(" · ");
  const row = h("div", { class: `play-row${p.skipped ? " skipped" : ""}${p.ended ? "" : " now"}`, "data-play": p.id, "data-kind": p.kind, tabindex: 0,
    onclick: () => { if (p.album_id) location.hash = `#/album/${p.album_id}`; } },
  cover,
  h("span", { class: "play-text" },
    h("span", { class: "ellipsis play-title" }, p.title, p.skipped ? h("span", { class: "play-tag" }, "skipped") : null,
      p.medium && p.title !== mediumById(p.medium)?.name ? h("span", { class: "play-tag play-medium" }, mediumById(p.medium)?.name || p.medium) : null,
      // multi-user phase 10: in someone else's shared session
      meUser() && p.along?.includes(meUser().id) && p.user_id !== meUser().id ? h("span", { class: "play-tag play-along", title: `${p.user_name || "Someone"} started it; you listened along` }, "listened along") : null),
    h("span", { class: "ellipsis small muted" }, [p.artist, p.album].filter(Boolean).join(" · "),
      ME.mode === "users" && whoseParam() !== "me" ? h("span", { class: "play-who" }, ` · ${p.user_name || "a guest"}`) : null)),
  h("span", { class: "play-when small muted" },
    h("span", {}, new Date(p.started).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" }), " · ", len),
    h("span", { class: "ellipsis" }, icon(playKindIcon(p.kind)), where)),
  h("button", { class: "icon-btn sm play-del", "data-need": "history", title: "Remove from the history", "aria-label": "Remove from the history", onclick: async (e) => {
    e.stopPropagation();
    if (await attempt(() => api(`/plays/${p.id}`, { method: "DELETE" }).then(() => true), "Removed from the history")) loadPlays(true);
  } }, icon("x")));
  return row;
}
async function loadPlays(reset = false, older = false) {
  const f = PLAYS.filter;
  const q = new URLSearchParams({ limit: "60" });
  if (PLAYS.dayFrom) { q.set("from", PLAYS.dayFrom); q.set("to", PLAYS.dayFrom + 86400000); }
  if (f.kind) q.set("kind", f.kind);
  if (f.output) q.set("output", f.output);
  if (f.counted) q.set("counted", "true");
  if (f.medium) q.set("medium", f.medium);
  if (whoseParam()) q.set("user", whoseParam());
  if (older && PLAYS.list.length) q.set("before", PLAYS.list[PLAYS.list.length - 1].started);
  // filters changed quickly: only the newest request's answer counts (an older one may arrive last)
  const mine = (PLAYS.seq = (PLAYS.seq || 0) + 1);
  const got = await api(`/plays?${q}`).catch(() => []);
  if (mine !== PLAYS.seq) return;
  PLAYS.list = older ? [...PLAYS.list, ...got] : got;
  PLAYS.more = got.length >= 60;
  drawPlays();
}
function drawPlays() {
  const box = PLAYS.box;
  if (!box) return;
  const days = new Map();
  for (const p of PLAYS.list) { const d = dayStart(p.started); if (!days.has(d)) days.set(d, []); days.get(d).push(p); }
  box.replaceChildren(...[
    PLAYS.dayFrom ? h("div", { class: "plays-day-filter small" }, `Only ${playDayLabel(PLAYS.dayFrom)} · `, h("a", { href: "#", onclick: (e) => { e.preventDefault(); PLAYS.dayFrom = null; loadPlays(true); } }, "show all")) : null,
    PLAYS.list.length ? null : h("div", { class: "empty" }, h("h2", {}, "Nothing played yet"), h("p", { class: "muted" }, "What you listen to in Hearth shows up here: albums, radio, live inputs.")),
    ...[...days].map(([d, list]) => h("section", { class: "play-day", "data-day": d },
      h("div", { class: "play-day-head" }, h("span", { class: "section-title", style: { margin: 0 } }, playDayLabel(d)),
        h("span", { class: "small muted" }, `${list.filter((p) => p.counted).length} played · ${fmtLong(list.reduce((a, p) => a + p.played_ms, 0))}`),
        h("span", { class: "spacer" }),
        h("button", { class: "btn ghost small", "data-need": "history", title: "Remove this day from the history", onclick: async () => {
          if (!window.confirm(`Remove everything played on ${playDayLabel(d)} from the history?`)) return;
          if (await attempt(() => api(`/plays?from=${d}&to=${d + 86400000}`, { method: "DELETE" }), "Day removed")) loadPlays(true);
        } }, "Remove day")),
      h("div", { class: "play-list" }, list.map(playRow)))),
    PLAYS.more && PLAYS.list.length ? h("button", { class: "btn ghost small plays-more", onclick: () => loadPlays(false, true) }, "Show more") : null,
  ].filter(Boolean));
}
const HIST_TABS = [["played", "Played"], ["overview", "Overview"], ["top", "Top"], ["time", "Time"], ["places", "Places"], ["year", "Year in review"]];
/// A speaker select (filled in again when the speakers arrive; a reload draws before they do).
function speakerSelect(value, onChange, label = "All speakers") {
  const sel = h("select", { class: "select small speaker-filter", "aria-label": "Speaker" });
  sel.fill = () => {
    const v = sel.value || value;
    sel.replaceChildren(h("option", { value: "" }, label), ...S.outputs.filter((o) => o.enabled !== false).sort((a, b) => a.name.localeCompare(b.name)).map((o) => h("option", { value: o.id, selected: o.id === v }, o.name)));
  };
  sel.fill();
  sel.addEventListener("change", () => { value = sel.value; onChange(sel.value); });
  return sel;
}
function refreshSpeakerSelects() { for (const s of document.querySelectorAll(".speaker-filter")) s.fill?.(); }
async function renderHistory(arg, token) {
  const [first, sub] = (arg || "").split("/");
  const tab = HIST_TABS.some(([k]) => k === first) && (first === "played" || featureOn("core.reports")) ? first : "played";
  if (tab === "year") return renderYear(sub, token);
  // People compares everyone's listening: admins only (others asking by address get Played)
  if (first === "people" && ME.mode === "users" && ME.admin && meUser()) return renderPeople(token);
  if (tab !== "played") return renderReports(tab, token);
  const [settings] = await Promise.all([api("/plays/settings").catch(() => ({ paused: false, days: 0 })), loadMedia()]);
  if (stale(token)) return;
  const seg = h("div", { class: "seg plays-kind", role: "group", "aria-label": "Kind" }, PLAY_KINDS.map(([v, l]) =>
    h("button", { class: PLAYS.filter.kind === v ? "on" : "", "data-value": v, "aria-pressed": String(PLAYS.filter.kind === v), onclick: (e) => {
      PLAYS.filter.kind = v;
      for (const b of e.currentTarget.parentNode.children) { b.classList.toggle("on", b === e.currentTarget); b.setAttribute("aria-pressed", String(b === e.currentTarget)); }
      loadPlays(true);
    } }, l)));
  const zone = speakerSelect(PLAYS.filter.output, (v) => { PLAYS.filter.output = v; loadPlays(true); });
  const medium = h("select", { class: "select small", "aria-label": "Medium" }, h("option", { value: "" }, "All media"),
    MEDIA.media.map((m) => h("option", { value: m.id, selected: PLAYS.filter.medium === m.id }, m.name)));
  medium.addEventListener("change", () => { PLAYS.filter.medium = medium.value; loadPlays(true); });
  const counted = h("input", { type: "checkbox", checked: PLAYS.filter.counted, "aria-label": "Counted plays only" });
  counted.addEventListener("change", () => { PLAYS.filter.counted = counted.checked; loadPlays(true); });
  const pause = h("input", { type: "checkbox", checked: !settings.paused, "aria-label": "Record what is played" });
  pause.addEventListener("change", () => attempt(() => api("/plays/settings", { method: "PUT", body: { paused: !pause.checked } }), pause.checked ? "History on" : "History paused"));
  const keep = h("select", { class: "select small", "aria-label": "Keep the history for" }, KEEP.map(([d, l]) => h("option", { value: d, selected: d === settings.days }, l)));
  keep.addEventListener("change", () => attempt(() => api("/plays/settings", { method: "PUT", body: { days: +keep.value } }), "Saved").then(() => loadPlays(true)));
  PLAYS.box = h("div", { class: "plays" });
  show(
    h("div", { class: "view-head" }, h("h1", {}, "History"), h("span", { class: "spacer" }),
      h("label", { class: "small history-rec" }, h("span", { class: "switch" }, pause, h("span", { class: "track" })), "Record"),
      h("label", { class: "small muted history-keep" }, "Keep ", keep)),
    historyTabs("played"),
    h("div", { class: "plays-tools" }, seg, personSelect(() => loadPlays(true)), zone, medium, h("label", { class: "small plays-counted" }, counted, " Counted plays only")),
    PLAYS.box);
  loadPlays(true);
}

function historyTabs(active) {
  const tabs = [...HIST_TABS, ...(ME.mode === "users" && ME.admin && meUser() ? [["people", "People"]] : [])].filter(([k]) => k === "played" || featureOn("core.reports"));
  return h("nav", { class: "tabs history-tabs", role: "tablist" }, tabs.map(([k, l]) =>
    h("a", { href: `#/history/${k}`, role: "tab", class: k === active ? "active" : "", "aria-selected": String(k === active) }, l)));
}

// ---------- reports: charts over the listening history ----------
const REP = (() => {
  let saved = {};
  try { saved = JSON.parse(store.get("hearth.reports", "{}")) || {}; } catch { /* ignore */ }
  return { period: "month", from: "", to: "", output: "", kind: "", medium: "", measure: "plays", topBy: "artist", timeBy: "", user: "me", ...saved, colors: new Map() };
})();
const repSave = () => store.set("hearth.reports", JSON.stringify({ period: REP.period, from: REP.from, to: REP.to, output: REP.output, kind: REP.kind, medium: REP.medium, measure: REP.measure, topBy: REP.topBy, timeBy: REP.timeBy, user: REP.user, cmpA: REP.cmpA, cmpB: REP.cmpB }));
/// Whose listening the history shows (multi-user): a person sees their own; admins pick ("me",
/// "all" or someone's id); guests see the household's.
const whoseParam = () => (ME.mode !== "users" || !meUser() ? null : ME.admin ? REP.user || "me" : "me");
/// Admins: Me, Everyone or one person.
function personSelect(redraw) {
  if (!(ME.mode === "users" && meUser() && ME.admin)) return null;
  const sel = h("select", { class: "select small person-filter", "aria-label": "Whose listening" },
    h("option", { value: "me", selected: (REP.user || "me") === "me" }, "Me"), h("option", { value: "all", selected: REP.user === "all" }, "Everyone"));
  api("/users").then((list) => {
    for (const u of list.filter((x) => x.id !== meUser().id)) sel.append(h("option", { value: String(u.id), selected: REP.user === String(u.id) }, u.name));
  }).catch(() => {});
  sel.addEventListener("change", () => { REP.user = sel.value; repSave(); redraw(); });
  return sel;
}
const PERIODS = [["week", "This week"], ["month", "This month"], ["year", "This year"], ["all", "All time"], ["custom", "Custom"]];
/// The chosen period as times (ms) and the one before it, for comparing (same length).
function repRange() {
  const now = new Date();
  const day0 = (d) => new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime();
  let from = null, to = null;
  switch (REP.period) {
    case "week": { const d = new Date(day0(now)); d.setDate(d.getDate() - ((d.getDay() + 6) % 7)); from = d.getTime(); break; }
    case "month": from = new Date(now.getFullYear(), now.getMonth(), 1).getTime(); break;
    case "year": from = new Date(now.getFullYear(), 0, 1).getTime(); break;
    case "custom": {
      from = REP.from ? new Date(`${REP.from}T00:00:00`).getTime() : null;
      to = REP.to ? new Date(`${REP.to}T00:00:00`).getTime() + 86400000 : null;
      break;
    }
    default: break;
  }
  const end = to ?? now.getTime();
  const prev = from != null ? { from: from - (end - from), to: from } : null;
  return { from, to, end, prev };
}
function repQuery(extra = {}, range = repRange()) {
  const q = new URLSearchParams();
  if (range.from != null) q.set("from", range.from);
  if (range.to != null) q.set("to", range.to);
  if (REP.output) q.set("output", REP.output);
  if (REP.kind) q.set("kind", REP.kind);
  if (REP.medium) q.set("medium", REP.medium);
  if (whoseParam()) q.set("user", whoseParam());
  for (const [k, v] of Object.entries(extra)) if (v != null && v !== "") q.set(k, v);
  return q.toString();
}
const repGet = (kind, extra, range) => api(`/reports/${kind}?${repQuery(extra, range)}`);
const fmtCount = (n) => Number(n || 0).toLocaleString();
const fmtHours = (ms) => { const h = ms / 3600000; return h >= 10 ? `${Math.round(h)} h` : h >= 1 ? `${h.toFixed(1)} h` : `${Math.round(ms / 60000)} min`; };
const repValue = (r) => (REP.measure === "time" ? r.time_ms : r.plays);
const repFmt = (v) => (REP.measure === "time" ? fmtHours(v) : `${fmtCount(v)} play${v === 1 ? "" : "s"}`);

/// One floating tooltip for every chart: marks carry their text in data-tip.
function vizTip() {
  let tip = document.getElementById("viz-tip");
  if (!tip) { tip = h("div", { id: "viz-tip", class: "viz-tip", role: "tooltip", hidden: true }); document.body.append(tip); }
  return tip;
}
function withTips(el) {
  const show = (e) => {
    const m = e.target.closest?.("[data-tip]");
    const tip = vizTip();
    if (!m || !el.contains(m)) { tip.hidden = true; return; }
    tip.textContent = m.dataset.tip;
    tip.hidden = false;
    const x = e.clientX ?? m.getBoundingClientRect().left, y = e.clientY ?? m.getBoundingClientRect().top;
    const r = tip.getBoundingClientRect();
    tip.style.left = `${Math.max(8, Math.min(innerWidth - r.width - 8, x + 12))}px`;
    tip.style.top = `${Math.max(8, y - r.height - 12)}px`;
  };
  el.addEventListener("pointermove", show);
  el.addEventListener("focusin", (e) => show({ target: e.target, clientX: e.target.getBoundingClientRect?.().left, clientY: e.target.getBoundingClientRect?.().top }));
  el.addEventListener("pointerleave", () => { vizTip().hidden = true; });
  el.addEventListener("focusout", () => { vizTip().hidden = true; });
  return el;
}
const svgEl = (tag, attrs = {}, kids = []) => {
  const e = document.createElementNS("http://www.w3.org/2000/svg", tag);
  for (const [k, v] of Object.entries(attrs)) if (v != null) e.setAttribute(k, v);
  for (const k of [].concat(kids)) if (k) e.append(k);
  return e;
};
/// A card: a title, the chart, and a "Table" toggle that shows the same numbers as a table.
function vizCard(title, chart, table, cls = "") {
  const body = h("div", { class: "viz-body" }, chart);
  let asTable = false;
  const toggle = table ? h("button", { class: "btn ghost small viz-table-btn", "aria-pressed": "false", onclick: () => {
    asTable = !asTable;
    toggle.setAttribute("aria-pressed", String(asTable));
    toggle.textContent = asTable ? "Chart" : "Table";
    body.replaceChildren(asTable ? table() : chart);
  } }, "Table") : null;
  return h("section", { class: `viz-card ${cls}` }, h("div", { class: "viz-head" }, h("h3", {}, title), h("span", { class: "spacer" }), toggle), body);
}
function vizTable(cols, rows) {
  return h("table", { class: "viz-table" }, h("thead", {}, h("tr", {}, cols.map((c) => h("th", {}, c)))), h("tbody", {}, rows.map((r) => h("tr", {}, r.map((c) => h("td", {}, c))))));
}
const vizEmpty = (text = "Nothing played in this period.") => h("div", { class: "viz-empty muted small" }, text);

/// Big numbers with the change from the period before.
function statTiles(cur, prev) {
  const tile = (label, v, pv, fmt, key) => {
    const d = pv == null || pv === 0 ? null : (v - pv) / pv;
    return h("div", { class: "stat-tile", "data-stat": key }, h("div", { class: "stat-label" }, label), h("div", { class: "stat-value" }, fmt(v)),
      d == null ? h("div", { class: "stat-delta muted" }, prev ? "–" : "") : Math.round(d * 100) === 0 ? h("div", { class: "stat-delta muted" }, "same as before")
        : h("div", { class: `stat-delta ${d > 0 ? "up" : "down"}` }, `${d > 0 ? "▲" : "▼"} ${Math.abs(Math.round(d * 100))}%`, h("span", { class: "muted" }, " vs. before")));
  };
  return h("div", { class: "stat-tiles" },
    tile("Plays", cur.plays, prev?.plays, fmtCount, "plays"),
    tile("Listening time", cur.time_ms, prev?.time_ms, fmtHours, "time"),
    tile("Artists", cur.artists, prev?.artists, fmtCount, "artists"),
    tile("Albums", cur.albums, prev?.albums, fmtCount, "albums"),
    tile("Days with music", cur.days, prev?.days, fmtCount, "days"),
    tile("Longest streak", cur.streak?.longest || 0, prev?.streak?.longest, (n) => `${n} day${n === 1 ? "" : "s"}`, "streak"));
}

/// Vertical bars over time (one series, the theme's accent): a bar per day, week or month.
function timeBars(series, by, onPick, hiKey) {
  if (!series.length) return vizEmpty();
  const W = Math.max(860, series.length * 14), H = 220, pad = { l: 44, r: 6, t: 10, b: 22 };
  const vals = series.map(repValue), max = Math.max(1, ...vals);
  const nice = (m) => { const p = 10 ** Math.floor(Math.log10(m)); return Math.ceil(m / p) * p; };
  const top = REP.measure === "time" ? Math.max(3600000, Math.ceil(max / 3600000) * 3600000) : nice(max);
  const iw = W - pad.l - pad.r, ih = H - pad.t - pad.b, bw = iw / series.length;
  const g = svgEl("svg", { viewBox: `0 0 ${W} ${H}`, class: "viz-svg time-bars", role: "img", "aria-label": `${REP.measure === "time" ? "Listening time" : "Plays"} per ${by}` });
  for (let i = 0; i <= 2; i++) {
    const v = (top * i) / 2, y = pad.t + ih - (ih * v) / top;
    g.append(svgEl("line", { x1: pad.l, x2: W - pad.r, y1: y, y2: y, class: "viz-grid" }), svgEl("text", { x: pad.l - 6, y: y + 4, class: "viz-axis", "text-anchor": "end" }, [document.createTextNode(REP.measure === "time" ? fmtHours(v) : fmtCount(Math.round(v)))]));
  }
  const label = (k) => (by === "month" ? new Date(`${k}-01T00:00:00`).toLocaleDateString([], { month: "short", year: "2-digit" }) : new Date(`${k}T00:00:00`).toLocaleDateString([], { day: "numeric", month: "short" }));
  const every = Math.ceil(series.length / 8);
  series.forEach((s, i) => {
    const v = repValue(s), hgt = Math.max(v > 0 ? 2 : 0, (ih * v) / top), x = pad.l + i * bw + 1, w = Math.max(1, bw - 2), y = pad.t + ih - hgt, r = Math.min(4, w / 2, hgt);
    const d = hgt > 0 ? `M${x},${pad.t + ih}V${y + r}Q${x},${y} ${x + r},${y}H${x + w - r}Q${x + w},${y} ${x + w},${y + r}V${pad.t + ih}Z` : "";
    const tip = `${by === "week" ? "Week of " : ""}${label(s.key)}${by === "day" ? "" : ""}: ${fmtCount(s.plays)} play${s.plays === 1 ? "" : "s"} · ${fmtHours(s.time_ms)}`;
    const hit = svgEl("rect", { x: pad.l + i * bw, y: pad.t, width: bw, height: ih, class: "viz-hit", "data-tip": tip, "data-key": s.key, tabindex: 0 });
    hit.addEventListener("click", () => onPick?.(s.key));
    g.append(svgEl("path", { d, class: `viz-bar${s.key === hiKey ? " hi" : ""}` }), hit);
    if (i % every === 0) g.append(svgEl("text", { x: pad.l + i * bw + bw / 2, y: H - 6, class: "viz-axis", "text-anchor": "middle" }, [document.createTextNode(label(s.key))]));
  });
  return withTips(h("div", { class: "viz-scroll" }, g));
}

/// A ranked list with bars (one series): pictures, names, the value; a click opens the page.
function rankBars(rows, opts = {}) {
  if (!rows.length) return vizEmpty();
  const max = Math.max(1, ...rows.map(repValue));
  return withTips(h("ol", { class: "rank-bars" }, rows.map((r, i) => {
    const href = opts.href?.(r);
    const tag = href ? "a" : "div";
    return h("li", {}, h(tag, { class: "rank-row", href, "data-tip": `${r.label}${r.sub ? ` — ${r.sub}` : ""}: ${fmtCount(r.plays)} play${r.plays === 1 ? "" : "s"} · ${fmtHours(r.time_ms)}` },
      h("span", { class: "rank-n" }, i + (opts.start || 1)),
      opts.art ? (r.art_url ? urlArt(r.art_url, r.label, "rank-art") : art(null, r.label, "rank-art")) : null,
      h("span", { class: "rank-text" }, h("span", { class: "ellipsis rank-label" }, r.label), r.sub ? h("span", { class: "ellipsis small muted" }, r.sub) : null,
        h("span", { class: "rank-track" }, (() => { const b = h("span", { class: "rank-bar" }); b.style.width = repValue(r) > 0 ? `${Math.max(2, (repValue(r) / max) * 100)}%` : "0"; return b; })())),
      h("span", { class: "rank-v small" }, repFmt(repValue(r)))));
  })));
}

/// When you listen: hour × weekday cells, one hue from faint to strong (with a legend).
function heatmap(m) {
  const vals = (REP.measure === "time" ? m.time_ms : m.plays);
  const max = Math.max(0, ...vals.flat());
  if (!max) return vizEmpty();
  const days = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
  const level = (v) => (v <= 0 ? 0 : Math.min(5, 1 + Math.floor((v / max) * 4.999)));
  const grid = h("div", { class: "heatmap", role: "grid", "aria-label": "When you listen: hour of day by weekday" },
    h("span", { class: "hm-corner" }), ...Array.from({ length: 24 }, (_, hr) => h("span", { class: "hm-hour" }, hr % 6 === 0 ? String(hr).padStart(2, "0") : "")),
    ...days.flatMap((d, di) => [h("span", { class: "hm-day" }, d), ...Array.from({ length: 24 }, (_, hr) => {
      const v = vals[di][hr];
      return h("span", { class: `hm-cell l${level(v)}`, tabindex: v ? 0 : -1, role: "gridcell", "data-tip": `${d} ${String(hr).padStart(2, "0")}:00–${String((hr + 1) % 24).padStart(2, "0")}:00: ${fmtCount(m.plays[di][hr])} plays · ${fmtHours(m.time_ms[di][hr])}` });
    })]));
  const legend = h("div", { class: "hm-legend small muted" }, "Less", [0, 1, 2, 3, 4, 5].map((l) => h("span", { class: `hm-cell l${l}` })), "More");
  return withTips(h("div", {}, grid, legend));
}

/// The year as days (columns of weeks), one hue from faint to strong; a click opens the day.
function calendar(series, onPick) {
  const byDay = new Map(series.map((s) => [s.key, s]));
  const end = new Date(); end.setHours(0, 0, 0, 0);
  const start = new Date(end); start.setDate(start.getDate() - 364 - ((start.getDay() + 6) % 7));
  const max = Math.max(0, ...series.map(repValue));
  const level = (v) => (v <= 0 ? 0 : Math.min(5, 1 + Math.floor((v / Math.max(1, max)) * 4.999)));
  const iso = (d) => `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}-${String(d.getDate()).padStart(2, "0")}`;
  const weeks = [];
  for (const d = new Date(start); d <= end; d.setDate(d.getDate() + 7)) {
    const wk = [];
    for (let i = 0; i < 7; i++) { const x = new Date(d); x.setDate(x.getDate() + i); wk.push(x > end ? null : x); }
    weeks.push(wk);
  }
  let lastMonth = -1;
  const grid = h("div", { class: "calendar", role: "grid", "aria-label": "Listening per day over the last year" }, weeks.map((wk) => {
    const first = wk[0];
    const m = first.getMonth();
    // a month's name where it starts, not in a first column that's about to change month
    const label = m !== lastMonth && !(lastMonth === -1 && first.getDate() > 21) ? first.toLocaleDateString([], { month: "short" }) : "";
    lastMonth = m;
    return h("div", { class: "cal-week" }, h("span", { class: "cal-month" }, label), wk.map((d) => {
      if (!d) return h("span", { class: "cal-day none" });
      const s = byDay.get(iso(d)), v = s ? repValue(s) : 0;
      const cell = h("span", { class: `cal-day hm-cell l${level(v)}`, tabindex: v ? 0 : -1, role: "gridcell", "data-key": iso(d),
        "data-tip": `${d.toLocaleDateString([], { weekday: "short", day: "numeric", month: "short", year: "numeric" })}: ${s ? `${fmtCount(s.plays)} plays · ${fmtHours(s.time_ms)}` : "nothing"}` });
      if (s) cell.addEventListener("click", () => onPick?.(iso(d)));
      return cell;
    }));
  }));
  const wrap = h("div", { class: "viz-scroll" }, grid);
  requestAnimationFrame(() => { wrap.scrollLeft = wrap.scrollWidth; }); // today in view on a narrow screen
  return withTips(wrap);
}

/// Shares as a ring (fixed colour per entity, at most six and "Other"), with a legend of values.
function ring(rows, title, key = title) {
  rows = rows.filter((r) => repValue(r) > 0);
  if (!rows.length) return vizEmpty();
  const total = rows.reduce((a, r) => a + repValue(r), 0);
  let parts = rows.slice(0, 6);
  if (rows.length > 6) parts = [...parts, { key: "__other", label: "Other", plays: rows.slice(6).reduce((a, r) => a + r.plays, 0), time_ms: rows.slice(6).reduce((a, r) => a + r.time_ms, 0) }];
  // a colour stays with its entity (first come, first served per chart), never with its rank
  const colors = REP.colors.get(key) || new Map();
  REP.colors.set(key, colors);
  for (const p of parts) if (p.key !== "__other" && !colors.has(p.key) && colors.size < 6) colors.set(p.key, colors.size + 1);
  const slot = (p) => (p.key === "__other" || !colors.has(p.key) ? "other" : colors.get(p.key));
  const R = 52, C = 2 * Math.PI * R, gap = parts.length > 1 ? 2 : 0;
  const g = svgEl("svg", { viewBox: "0 0 140 140", class: "viz-ring", role: "img", "aria-label": title });
  let at = 0;
  for (const p of parts) {
    const len = (repValue(p) / total) * C;
    g.append(svgEl("circle", { cx: 70, cy: 70, r: R, class: `ring-seg s${slot(p)}`, "stroke-dasharray": `${Math.max(0.5, len - gap)} ${C}`, "stroke-dashoffset": -at, transform: "rotate(-90 70 70)",
      "data-tip": `${p.label}: ${repFmt(repValue(p))} (${Math.round((repValue(p) / total) * 100)}%)`, tabindex: 0 }));
    at += len;
  }
  g.append(svgEl("text", { x: 70, y: 68, class: "ring-total", "text-anchor": "middle" }, [document.createTextNode(REP.measure === "time" ? fmtHours(total) : fmtCount(total))]),
    svgEl("text", { x: 70, y: 84, class: "ring-sub", "text-anchor": "middle" }, [document.createTextNode(REP.measure === "time" ? "listened" : "plays")]));
  const legend = h("ul", { class: "ring-legend" }, parts.map((p) => h("li", { "data-key": p.key }, h("span", { class: `ring-dot s${slot(p)}` }), h("span", { class: "ellipsis" }, p.label),
    h("span", { class: "ring-v small" }, `${Math.round((repValue(p) / total) * 100)}%`))));
  return withTips(h("div", { class: "ring-wrap" }, g, legend));
}
const rankTable = (rows) => () => vizTable(["#", "Name", "", "Plays", "Time"], rows.map((r, i) => [i + 1, r.label, r.sub || "", fmtCount(r.plays), fmtHours(r.time_ms)]));

/// The filter row above the charts: period (and its dates), speaker, source, medium, measure.
function reportFilters(tab, redraw) {
  const seg = (opts, val, set, cls) => h("div", { class: `seg ${cls}`, role: "group" }, opts.map(([v, l]) => h("button", { class: val === v ? "on" : "", "data-value": v, "aria-pressed": String(val === v),
    onclick: () => { set(v); repSave(); redraw(); } }, l)));
  const fromIn = h("input", { type: "date", class: "rename-input", value: REP.from, "aria-label": "From" });
  const toIn = h("input", { type: "date", class: "rename-input", value: REP.to, "aria-label": "To" });
  for (const i of [fromIn, toIn]) i.addEventListener("change", () => { REP.from = fromIn.value; REP.to = toIn.value; repSave(); redraw(); });
  const kind = h("select", { class: "select small", "aria-label": "Source" }, [["", "All sources"], ["library", "Library"], ["radio", "Radio"], ["input", "Live inputs"], ["stream", "Streaming"]].map(([v, l]) => h("option", { value: v, selected: REP.kind === v }, l)));
  kind.addEventListener("change", () => { REP.kind = kind.value; repSave(); redraw(); });
  const medium = h("select", { class: "select small", "aria-label": "Medium" }, h("option", { value: "" }, "All media"), MEDIA.media.map((m) => h("option", { value: m.id, selected: REP.medium === m.id }, m.name)));
  medium.addEventListener("change", () => { REP.medium = medium.value; repSave(); redraw(); });
  return h("div", { class: "report-filters" },
    seg(PERIODS, REP.period, (v) => { REP.period = v; }, "rep-period"),
    REP.period === "custom" ? h("span", { class: "rep-dates" }, fromIn, "–", toIn) : null,
    tab !== "people" ? personSelect(redraw) : null,
    speakerSelect(REP.output, (v) => { REP.output = v; repSave(); redraw(); }),
    kind, medium,
    tab !== "overview" && tab !== "people" ? seg([["plays", "Plays"], ["time", "Time"]], REP.measure, (v) => { REP.measure = v; }, "rep-measure") : null);
}

/// History → People (admins): who listens how much, top artists side by side, what people
/// share, how alike two people's taste is, who starts what where.
async function renderPeople(token) {
  const box = h("div", { class: "people-report" }, h("div", { class: "viz-loading muted small" }, "Working it out…"));
  const redraw = () => renderPeople(++renderToken);
  show(h("div", { class: "view-head" }, h("h1", {}, "History")), historyTabs("people"), reportFilters("people", redraw), box);
  let r, users = [];
  try { [r, users] = await Promise.all([repGet("people", { a: REP.cmpA, b: REP.cmpB }), api("/users").catch(() => [])]); } catch (e) { box.replaceChildren(h("div", { class: "empty" }, e.message)); return; }
  if (stale(token)) return;
  const named = r.people.filter((x) => x.user_id != null);
  // the two to compare: as chosen, else the two who listen most
  if (named.length >= 2 && (!named.some((x) => String(x.user_id) === String(REP.cmpA)) || !named.some((x) => String(x.user_id) === String(REP.cmpB)) || String(REP.cmpA) === String(REP.cmpB))) {
    REP.cmpA = named[0].user_id; REP.cmpB = named[1].user_id; repSave();
    if (!r.overlap) return redraw();
  }
  const nameOf = (x) => x.name || "Guests and before accounts";
  const av = (x) => avatar(x.user_id != null ? { name: x.name || "?", color: users.find((u) => u.id === x.user_id)?.color || `hsl(${hashHue(x.name || "?")} 50% 42%)` } : null);
  if (!r.people.length) { box.replaceChildren(h("div", { class: "empty" }, h("h2", {}, "Nothing recorded in this period"))); return; }
  const maxT = Math.max(1, ...r.people.map((x) => x.time_ms));
  const how = vizCard("Who listens how much", h("div", { class: "ppl-bars" }, r.people.map((x) => h("div", { class: "ppl-row", "data-user": x.user_id ?? "none" }, av(x),
    h("div", { class: "grow", style: { minWidth: 0 } },
      h("div", { class: "ppl-name ellipsis" }, nameOf(x)),
      h("div", { class: "ppl-track" }, h("span", { class: "ppl-bar", style: { width: `${(x.time_ms / maxT) * 100}%` } })),
      h("div", { class: "small muted" }, `${fmtCount(x.plays)} plays · ${fmtHours(x.time_ms)} · ${fmtCount(x.artists)} artists · ${x.days} day${x.days === 1 ? "" : "s"}`))))),
  () => vizTable(["Person", "Plays", "Time", "Artists", "Days"], r.people.map((x) => [nameOf(x), fmtCount(x.plays), fmtHours(x.time_ms), fmtCount(x.artists), x.days])));
  const tops = vizCard("Top artists, side by side", h("div", { class: "ppl-tops" }, r.people.map((x) => h("div", { class: "ppl-top", "data-user": x.user_id ?? "none" },
    h("div", { class: "ppl-top-head" }, av(x), h("span", { class: "ellipsis" }, nameOf(x))),
    h("ol", {}, (r.top[x.user_id ?? "none"] || []).map((a) => h("li", {}, h("span", { class: "ellipsis grow" }, a.name), h("span", { class: "small muted" }, fmtCount(a.plays)))))))));
  const shared = vizCard("Shared favourites", r.shared.length ? h("ol", { class: "ppl-shared" }, r.shared.map((a) => h("li", {}, h("span", { class: "ellipsis grow", style: { fontWeight: 600 } }, a.name),
    h("span", { class: "small muted" }, `${a.people} people · ${fmtCount(a.plays)} plays · ${a.names.join(", ")}`)))) : vizEmpty("No artist yet that two people both played."));
  const sel = (key) => {
    const s2 = h("select", { class: "select small", "aria-label": key === "cmpA" ? "First person" : "Second person" }, named.map((x) => h("option", { value: x.user_id, selected: String(x.user_id) === String(REP[key]) }, nameOf(x))));
    s2.addEventListener("change", () => { REP[key] = s2.value; repSave(); redraw(); });
    return s2;
  };
  const o = r.overlap;
  const alike = vizCard("How alike", named.length < 2 ? vizEmpty("Two people need to have listened for this.") : h("div", { class: "ppl-alike" },
    h("div", { class: "ppl-pick" }, sel("cmpA"), h("span", { class: "muted" }, "and"), sel("cmpB")),
    o ? h("div", { class: "ppl-score" }, h("span", { class: "ppl-pct" }, `${o.score}%`), h("span", { class: "small muted" }, "alike, by the artists they play and how often")) : null,
    o?.common.length ? h("div", {}, h("div", { class: "small muted", style: { margin: "8px 0 4px" } }, "Both listen to"),
      h("ol", { class: "ppl-shared" }, o.common.map((c) => h("li", {}, h("span", { class: "ellipsis grow" }, c.name), h("span", { class: "small muted" }, `${c.a} · ${c.b} plays`))))) : o ? vizEmpty("No artist in common yet.") : null));
  const zones = [...new Set(r.added.map((x) => x.zone))];
  const people = r.people.map((x) => x.user_id ?? null);
  const cell = (uid, z) => r.added.find((x) => (x.user_id ?? null) === uid && x.zone === z)?.plays || 0;
  const added = vizCard("Who starts what where", h("div", { class: "ppl-table-wrap" }, h("table", { class: "viz-table ppl-added" },
    h("thead", {}, h("tr", {}, h("th", {}, ""), zones.map((z) => h("th", {}, z)))),
    h("tbody", {}, people.map((uid) => h("tr", { "data-user": uid ?? "none" }, h("th", {}, nameOf(r.people.find((x) => (x.user_id ?? null) === uid))), zones.map((z) => h("td", {}, fmtCount(cell(uid, z))))))))));
  box.replaceChildren(how, tops, shared, alike, added);
}

/// Open the Played list for one day (from a bar or a calendar square).
function showDay(key) {
  PLAYS.dayFrom = new Date(`${key}T00:00:00`).getTime();
  location.hash = "#/history/played";
}

// ---------- year in review: one calendar year told as a story ----------
const monthName = (key) => new Date(`${key}-01T00:00:00`).toLocaleDateString([], { month: "long" });
const dayName = (key) => new Date(`${key}T00:00:00`).toLocaleDateString([], { weekday: "long", day: "numeric", month: "long" });
const WEEKDAYS = ["Mondays", "Tuesdays", "Wednesdays", "Thursdays", "Fridays", "Saturdays", "Sundays"];
const hhmm = (ms) => new Date(ms).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
const duration = (ms) => { const m = Math.round(ms / 60000), hh = Math.floor(m / 60); return hh ? `${hh} h ${m % 60} min` : `${m} min`; };

/// Plays per hour of the day as a strip of bars, the busiest one strong.
function hourStrip(hours, top) {
  const max = Math.max(1, ...hours.map((x) => x.plays));
  return withTips(h("div", { class: "yr-hours", role: "img", "aria-label": "Plays per hour of the day" }, hours.map((x) => {
    const b = h("span", { class: `yr-hour${top && x.hour === top.hour ? " hi" : ""}`, "data-tip": `${String(x.hour).padStart(2, "0")}:00–${String((x.hour + 1) % 24).padStart(2, "0")}:00: ${fmtCount(x.plays)} plays · ${fmtHours(x.time_ms)}`, tabindex: 0 },
      h("span", { class: "yr-hour-bar" }), h("span", { class: "yr-hour-label" }, x.hour % 6 === 0 ? String(x.hour).padStart(2, "0") : ""));
    b.firstChild.style.height = `${x.plays ? Math.max(4, (x.plays / max) * 100) : 0}%`;
    return b;
  })));
}

function yearStory(y) {
  const sm = y.summary;
  // only what was really played (an artist heard only in skips has no place in a top ten)
  for (const k of ["artists", "albums", "tracks", "genres"]) y[k] = (y[k] || []).filter((r) => r.plays > 0);
  const chapter = (cls, kicker, title, ...body) => h("section", { class: `yr-chapter ${cls}` }, kicker ? h("div", { class: "yr-kicker" }, kicker) : null, title ? h("h2", { class: "yr-title" }, title) : null, ...body.filter(Boolean));
  const big = (t) => h("strong", { class: "yr-big" }, t);
  const prevP = y.previous?.time_ms || 0;
  const change = prevP ? Math.round(((sm.time_ms - prevP) / prevP) * 100) : null;
  const parts = [];
  // the year in one number
  parts.push(chapter("yr-hero-ch", null, null,
    h("div", { class: "yr-hero" }, String(y.year)),
    h("p", { class: "yr-lead" }, "You listened for ", big(fmtHours(sm.time_ms)), "."),
    h("p", { class: "yr-text" }, `${fmtCount(sm.plays)} plays on ${fmtCount(sm.days)} day${sm.days === 1 ? "" : "s"}: ${fmtCount(sm.artists)} artists, ${fmtCount(sm.albums)} albums, ${fmtCount(sm.tracks)} different tracks.`),
    change == null ? null : h("p", { class: "yr-text muted" }, change === 0 ? `As much as in ${y.year - 1}.` : `${Math.abs(change)}% ${change > 0 ? "more" : "less"} than in ${y.year - 1}.`),
    sm.streak?.longest > 1 ? h("p", { class: "yr-text muted" }, `Your longest run: ${sm.streak.longest} days in a row with music.`) : null));
  // artists
  const a1 = y.artists[0];
  if (a1) {
    const pic = a1.art_url ? urlArt(a1.art_url, a1.label, "yr-star-art") : art(null, a1.label, "yr-star-art");
    parts.push(chapter("yr-artists", "Artist of the year", null,
      h(a1.artist_id ? "a" : "div", { class: "yr-star", href: a1.artist_id ? `#/artist/${a1.artist_id}` : null }, pic,
        h("div", {}, h("div", { class: "yr-star-name" }, a1.label), h("div", { class: "yr-text muted" }, `${fmtCount(a1.plays)} plays · ${fmtHours(a1.time_ms)}`))),
      y.artists.length > 1 ? h("h3", { class: "yr-sub" }, "And the rest of your top ten") : null,
      y.artists.length > 1 ? rankBars(y.artists.slice(1), { art: true, href: (r) => (r.artist_id ? `#/artist/${r.artist_id}` : null), start: 2 }) : null));
  }
  // albums
  const albums = y.albums.filter((r) => r.album_id);
  if (albums.length) {
    parts.push(chapter("yr-albums", "Albums on repeat", albums[0].label,
      h("div", { class: "yr-covers" }, albums.slice(0, 5).map((r, i) => h("a", { class: "yr-cover", href: `#/album/${r.album_id}`, "data-tip": `${r.label} — ${r.sub}: ${fmtCount(r.plays)} plays` },
        urlArt(r.art_url, r.label, "yr-cover-art"), h("span", { class: "yr-cover-n" }, i + 1), h("span", { class: "ellipsis yr-cover-t" }, r.label), h("span", { class: "ellipsis small muted" }, r.sub))))));
  }
  // tracks
  if (y.tracks.length) parts.push(chapter("yr-tracks", "Songs of the year", y.tracks[0].label, rankBars(y.tracks, { art: true, href: (r) => (r.album_id ? `#/album/${r.album_id}` : null) })));
  // genres
  if (y.genres.length) parts.push(chapter("yr-genres", "Your sound", `Mostly ${y.genres[0].label}`, ring(y.genres, "Genres", "year-genre")));
  // new to you
  if (y.new_artists.count) {
    parts.push(chapter("yr-new", "New to you", h("span", {}, "You discovered ", big(fmtCount(y.new_artists.count)), ` new artist${y.new_artists.count === 1 ? "" : "s"}.`),
      h("div", { class: "yr-new-list" }, y.new_artists.rows.map((r) => h(r.artist_id ? "a" : "span", { class: "yr-chip", href: r.artist_id ? `#/artist/${r.artist_id}` : null, "data-tip": `First heard ${new Date(r.first).toLocaleDateString([], { day: "numeric", month: "long" })} · ${fmtCount(r.plays)} plays` },
        r.art_url ? urlArt(r.art_url, r.label, "yr-chip-art") : art(null, r.label, "yr-chip-art"), h("span", { class: "ellipsis" }, r.label))))));
  }
  // months
  if (y.top_month) {
    parts.push(chapter("yr-months", "Month by month", h("span", {}, big(monthName(y.top_month.key)), " was your biggest month."),
      h("p", { class: "yr-text muted" }, `${fmtCount(y.top_month.plays)} plays · ${fmtHours(y.top_month.time_ms)}`),
      timeBars(y.months, "month", null, y.top_month.key)));
  }
  // the busiest day and when you listen
  if (y.top_day) parts.push(chapter("yr-day", "Your busiest day", dayName(y.top_day.key), h("p", { class: "yr-text muted" }, `${fmtCount(y.top_day.plays)} plays · ${fmtHours(y.top_day.time_ms)}`)));
  if (y.top_hour) {
    parts.push(chapter("yr-when", "When you listen", h("span", {}, "Most often around ", big(`${String(y.top_hour.hour).padStart(2, "0")}:00`), "."),
      hourStrip(y.hours, y.top_hour),
      y.top_weekday ? h("p", { class: "yr-text muted" }, `${WEEKDAYS[y.top_weekday.weekday]} are for music: ${fmtCount(y.top_weekday.plays)} plays.`) : null));
  }
  // the longest session
  const ls = y.longest_session;
  if (ls) {
    parts.push(chapter("yr-session", "The longest session", h("span", {}, big(duration(ls.ms)), " without a break."),
      h("p", { class: "yr-text muted" }, `${new Date(ls.start).toLocaleDateString([], { weekday: "long", day: "numeric", month: "long" })}, ${hhmm(ls.start)}–${hhmm(ls.end)}: ${fmtCount(ls.plays)} plays${ls.artist ? `, mostly ${ls.artist}` : ""}.`)));
  }
  // the favourite place
  if (y.top_zone) parts.push(chapter("yr-zone", "Your favourite place", y.top_zone.label, y.zones.length > 1 ? ring(y.zones, "Zones", "year-zone") : null));
  return parts;
}

async function renderYear(sub, token) {
  const wq = whoseParam() ? `user=${encodeURIComponent(whoseParam())}` : "";
  const [{ years }] = await Promise.all([api(`/reports/years?${wq}`).catch(() => ({ years: [] })), loadMedia()]);
  if (stale(token)) return;
  const year = Number(sub) || years[0] || new Date().getFullYear();
  const picker = years.length ? h("div", { class: "seg yr-picker", role: "group", "aria-label": "Year" }, years.map((yy) => h("a", { class: yy === year ? "on" : "", href: `#/history/year/${yy}`, "aria-pressed": String(yy === year) }, String(yy)))) : null;
  const box = h("div", { class: "yr" }, h("div", { class: "viz-loading muted small" }, "Working it out…"));
  const person = personSelect(() => renderYear(sub, ++renderToken));
  show(h("div", { class: "view-head" }, h("h1", {}, "History")), historyTabs("year"), h("div", { class: "yr-tools" }, picker, person), box);
  let y;
  try { y = await api(`/reports/year?year=${year}${wq ? `&${wq}` : ""}`); } catch (e) { box.replaceChildren(h("div", { class: "empty" }, `Couldn't work it out: ${e.message}`)); return; }
  if (stale(token)) return;
  if (!y.summary.plays && !y.summary.time_ms) { box.replaceChildren(h("div", { class: "empty" }, h("h2", {}, `Nothing recorded in ${year}`), h("p", { class: "muted" }, "Hearth tells the story of a year once you've listened in it."))); return; }
  // the story counts plays (whatever the reports' Plays/Time switch says)
  const saved = REP.measure;
  REP.measure = "plays";
  try { box.replaceChildren(...yearStory(y)); } finally { REP.measure = saved; }
}

async function renderReports(tab, token) {
  await loadMedia();
  if (stale(token)) return;
  const box = h("div", { class: "reports" });
  const draw = async () => {
    const my = (draw.n = (draw.n || 0) + 1);
    const range = repRange();
    filters.replaceWith((filters = reportFilters(tab, draw)));
    box.replaceChildren(h("div", { class: "viz-loading muted small" }, "Working it out…"));
    const span = range.end - (range.from ?? (range.end - 400 * 86400000));
    const autoBy = span <= 32 * 86400000 ? "day" : span <= 370 * 86400000 ? "week" : "month";
    const by = tab === "time" && REP.timeBy ? REP.timeBy : autoBy;
    let parts;
    try {
      if (tab === "overview") {
        const [sum, prev, series, artists, albums] = await Promise.all([repGet("summary", {}, range), range.prev ? repGet("summary", {}, range.prev) : null, repGet("time", { by: autoBy }, range),
          repGet("top", { by: "artist", limit: 5 }, range), repGet("top", { by: "album", limit: 5 }, range)]);
        parts = [statTiles(sum, prev),
          vizCard(`Listening per ${autoBy}`, timeBars(series.series, autoBy, autoBy === "day" ? showDay : null), () => vizTable([autoBy, "Plays", "Time"], series.series.map((s) => [s.key, fmtCount(s.plays), fmtHours(s.time_ms)])), "wide"),
          vizCard("Top artists", rankBars(artists.rows, { art: true, href: (r) => (r.artist_id ? `#/artist/${r.artist_id}` : null) }), rankTable(artists.rows)),
          vizCard("Top albums", rankBars(albums.rows, { art: true, href: (r) => (r.album_id ? `#/album/${r.album_id}` : null) }), rankTable(albums.rows))];
      } else if (tab === "top") {
        await (catsCache ? null : getTags().catch(() => null));
        const kinds = [["artist", "Artists"], ["album", "Albums"], ["track", "Tracks"], ["genre", "Genres"], ...(catsCache || []).filter((c) => c.kind !== "genre").map((c) => [`tag:${c.id}`, c.name])];
        if (!kinds.some(([k]) => k === REP.topBy)) REP.topBy = "artist";
        const res = await repGet("top", { by: REP.topBy, limit: 50, measure: REP.measure }, range);
        const href = (r) => REP.topBy === "artist" ? (r.artist_id ? `#/artist/${r.artist_id}` : null) : REP.topBy === "album" || REP.topBy === "track" ? (r.album_id ? `#/album/${r.album_id}` : null) : `#/tag/${r.key}`;
        parts = [h("div", { class: "seg top-by", role: "group" }, kinds.map(([k, l]) => h("button", { class: REP.topBy === k ? "on" : "", "data-value": k, onclick: () => { REP.topBy = k; repSave(); draw(); } }, l))),
          vizCard(kinds.find(([k]) => k === REP.topBy)[1], rankBars(res.rows, { art: ["artist", "album", "track"].includes(REP.topBy), href }), rankTable(res.rows), "wide")];
      } else if (tab === "time") {
        const yearRange = { from: Date.now() - 371 * 86400000, to: null };
        const [hw, series, year] = await Promise.all([repGet("time", { by: "hour_weekday" }, range), repGet("time", { by }, range), repGet("time", { by: "day" }, { ...range, from: yearRange.from, to: null })]);
        const days = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
        parts = [vizCard("When you listen", heatmap(hw), () => vizTable(["", ...Array.from({ length: 24 }, (_, i) => String(i))], days.map((d, i) => [d, ...(REP.measure === "time" ? hw.time_ms[i].map((v) => fmtHours(v)) : hw.plays[i])])), "wide"),
          vizCard("The last year, day by day", calendar(year.series, showDay), () => vizTable(["Day", "Plays", "Time"], year.series.map((s) => [s.key, fmtCount(s.plays), fmtHours(s.time_ms)])), "wide"),
          vizCard(h("span", {}, "Over time ", h("span", { class: "seg rep-by", role: "group" }, [["day", "Days"], ["week", "Weeks"], ["month", "Months"]].map(([k, l]) => h("button", { class: by === k ? "on" : "", "data-value": k, onclick: () => { REP.timeBy = k; repSave(); draw(); } }, l)))),
            timeBars(series.series, by, by === "day" ? showDay : null), () => vizTable([by, "Plays", "Time"], series.series.map((s) => [s.key, fmtCount(s.plays), fmtHours(s.time_ms)])), "wide")];
      } else {
        const want = [["zone", "Zones"], ["speaker", "Speakers"], ["source", "Sources"], ["medium", "Media"], ["quality", "Quality"]];
        const res = await Promise.all(want.map(([b]) => repGet("places", { by: b, measure: REP.measure }, range)));
        parts = want.map(([b, l], i) => {
          const rows = res[i].rows.map((r) => (b === "medium" && r.key ? { ...r, label: mediumById(r.key)?.name || r.label } : r));
          return vizCard(l, ring(rows, l, b), () => vizTable(["", "Plays", "Time"], rows.map((r) => [r.label, fmtCount(r.plays), fmtHours(r.time_ms)])), `place-${b}`);
        });
      }
    } catch (e) {
      parts = [h("div", { class: "empty" }, `Couldn't work it out: ${e.message}`)];
    }
    if (my !== draw.n || stale(token)) return;
    box.replaceChildren(...parts);
  };
  let filters = h("div");
  show(h("div", { class: "view-head" }, h("h1", {}, "History")), historyTabs(tab), filters, box);
  draw();
}

// ---------- listening history ("Recently heard") ----------
const HIST = { box: null, more: new Map() };
const KEEP = [[0, "Forever"], [365, "1 year"], [90, "90 days"], [30, "30 days"], [7, "7 days"]];
function fmtHeardTime(ms) {
  const d = new Date(ms), now = new Date();
  const day = (x) => new Date(x.getFullYear(), x.getMonth(), x.getDate()).getTime();
  const diff = Math.round((day(now) - day(d)) / 86400000);
  const t = d.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
  return diff === 0 ? t : diff === 1 ? `Yesterday ${t}` : `${d.toLocaleDateString([], { day: "numeric", month: "short", year: d.getFullYear() === now.getFullYear() ? undefined : "numeric" })} ${t}`;
}
function heardLength(e) {
  if (!e.ended) return "playing";
  const s = Math.round((e.ended - e.started) / 1000);
  return s < 5 ? "" : s < 60 ? `${s} s` : `${Math.round(s / 60)} min`;
}
function heardArt(e, cls = "") {
  return e.art_url ? urlArt(e.art_url, e.album || e.title, cls) : art(null, e.album || e.title, cls);
}
function heardRow(e) {
  return h("button", { type: "button", class: `heard-row${e.ended ? "" : " now"}`, "data-heard": e.id, onclick: () => heardDetail(e) },
    heardArt(e),
    h("span", { class: "heard-text" }, h("span", { class: "ellipsis heard-title" }, e.title), h("span", { class: "ellipsis small muted" }, [e.artist, e.album].filter(Boolean).join(" · "))),
    h("span", { class: "heard-when small muted" }, h("span", {}, fmtHeardTime(e.started)), h("span", {}, [heardLength(e), e.player].filter(Boolean).join(" · "))));
}
function heardDetail(e) {
  modal((panel) => {
    const q = encodeURIComponent([e.title, e.artist].filter(Boolean).join(" "));
    const mb = e.mbid ? `https://musicbrainz.org/recording/${encodeURIComponent(e.mbid)}` : `https://musicbrainz.org/search?type=recording&query=${q}`;
    panel.append(h("div", { class: "heard-detail" }, heardArt(e, "heard-big"),
      h("div", { class: "grow", style: { minWidth: 0 } },
        h("h2", { style: { margin: "0 0 4px" } }, e.title),
        h("div", {}, [e.artist, e.album].filter(Boolean).join(" · ")),
        h("dl", { class: "heard-facts small" },
          h("dt", {}, "When"), h("dd", {}, `${fmtHeardTime(e.started)}${e.ended && e.ended - e.started > 5000 ? ` – ${new Date(e.ended).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" })}` : e.ended ? "" : " (playing)"}`),
          h("dt", {}, "Input"), h("dd", {}, e.input_name),
          e.zones ? [h("dt", {}, "In"), h("dd", {}, e.zones)] : null,
          h("dt", {}, "From"), h("dd", {}, e.player ? `${e.player} (${recLabel({ source: e.source })})` : recLabel({ source: e.source }))),
        h("div", { class: "te-row", style: { marginTop: "10px" } },
          h("a", { class: "btn ghost small", href: mb, target: "_blank", rel: "noopener noreferrer" }, icon("search"), e.mbid ? "On MusicBrainz" : "Look it up on MusicBrainz"),
          h("button", { class: "btn ghost small danger", "data-need": "history", onclick: async () => {
            if (await attempt(() => api(`/history/${e.id}`, { method: "DELETE" }).then(() => true), "Removed from the history")) { closeModal(); drawHistory(); }
          } }, icon("x"), "Delete")))));
  }, "heard-modal");
}
function historySection() {
  HIST.box = h("section", { class: "history" });
  HIST.more.clear();
  drawHistory();
  return HIST.box;
}
async function drawHistory() {
  const box = HIST.box;
  if (!box?.isConnected && box?.parentNode) return;
  const [list, settings] = await Promise.all([api("/history?limit=100").catch(() => []), api("/history/settings").catch(() => ({ days: 0 }))]);
  const groups = new Map();
  for (const e of list) { if (!groups.has(e.input_id)) groups.set(e.input_id, []); groups.get(e.input_id).push(e); }
  for (const [id, extra] of HIST.more) groups.set(id, [...(groups.get(id) || []), ...extra.filter((x) => !(groups.get(id) || []).some((y) => y.id === x.id))]);
  const keep = h("select", { class: "select small", "aria-label": "Keep the history for" }, KEEP.map(([d, l]) => h("option", { value: d, selected: d === settings.days }, l)));
  keep.addEventListener("change", () => attempt(() => api("/history/settings", { method: "PUT", body: { days: +keep.value } }), "Saved").then(drawHistory));
  box.replaceChildren(...[
    h("div", { class: "section-title history-head" }, "Recently heard", h("span", { class: "spacer" }), h("label", { class: "small muted history-keep" }, "Keep ", keep)),
    groups.size ? null : h("p", { class: "muted small" }, "Tracks heard on your inputs show up here: what a computer's media player or a phone plays while its sound is shared."),
    ...[...groups].map(([id, entries]) => h("div", { class: "history-group", "data-input": id },
      h("div", { class: "history-group-head" }, h("span", { class: "ellipsis", style: { fontWeight: 600 } }, entries[0].input_name), h("span", { class: "spacer" }),
        h("button", { class: "btn ghost small", "data-need": "history", title: `Clear the history of ${entries[0].input_name}`, onclick: async () => {
          if (!window.confirm(`Clear everything heard on ${entries[0].input_name}?`)) return;
          if (await attempt(() => api(`/history?input=${encodeURIComponent(id)}`, { method: "DELETE" }), "History cleared")) { HIST.more.delete(id); drawHistory(); }
        } }, "Clear")),
      h("div", { class: "heard-list" }, entries.map(heardRow)),
      entries.length >= 10 ? h("button", { class: "btn ghost small history-more", onclick: async () => {
        const older = await api(`/history?input=${encodeURIComponent(id)}&limit=50&before=${entries[entries.length - 1].started}`).catch(() => []);
        if (!older.length) return toast("That's everything");
        HIST.more.set(id, [...(HIST.more.get(id) || []), ...older]);
        drawHistory();
      } }, "Show more") : null)),
  ].filter(Boolean));
}

async function playStation(st) {
  const z = needZone();
  if (z && (await awayOk(z))) attempt(() => post(`/zones/${z.id}/radio`, st), `Tuning in on ${z.name}`);
}
async function toggleLinkAlbum(svc, id, title) {
  if (isLinkedAlbum(svc, id)) {
    await attempt(() => api(`/library/linked/albums/${svc}/${encodeURIComponent(id)}`, { method: "DELETE" }), `Removed ${title} from your library`);
  } else {
    await attempt(() => post("/library/linked/albums", { service: svc, id }), `Added ${title} to your library`);
  }
  await loadLinked();
}
async function toggleLinkArtist(svc, id, name) {
  if (isLinkedArtist(svc, id)) {
    await attempt(() => api(`/library/linked/artists/${svc}/${encodeURIComponent(id)}`, { method: "DELETE" }), `Removed ${name} from your library`);
  } else {
    await attempt(() => post("/library/linked/artists", { service: svc, id }), `Added ${name} to your library`);
  }
  await loadLinked();
}
const playNext = (body) => queue({ ...body, mode: "next" }, "Playing next in %z");
const addToQueue = (body) => queue({ ...body, mode: "append" }, "Added to queue in %z");

// Throttled volume: send at most every 120 ms while dragging, always send the final value.
function throttle(fn, ms) {
  let last = 0, timer = null, pending = null;
  return (...args) => {
    pending = args;
    const now = Date.now();
    const run = () => { last = Date.now(); timer = null; fn(...pending); };
    if (now - last >= ms) run();
    else if (!timer) timer = setTimeout(run, ms - (now - last));
  };
}
const setOutputVolume = throttle((id, volume) => attempt(() => post(`/outputs/${encodeURIComponent(id)}/volume`, { volume })), 120);
const setZoneVolume = throttle((zid, volume) => attempt(() => post(`/zones/${zid}/control`, { action: "volume", volume })), 120);

// ---------- popovers ----------
function popover(anchor, build) {
  closePopover();
  const root = $("#popover-root");
  const backdrop = h("div", { class: "backdrop", onclick: closePopover });
  const pop = h("div", { class: "popover", role: "dialog" });
  root.append(backdrop, pop);
  build(pop);
  placePopover(pop, anchor);
  if (!pop.contains(document.activeElement)) pop.querySelector("button, input")?.focus();
}
/// Where a popover opens when its anchor isn't shown (a row action opened from the ⋯ menu).
let popAnchor = null;
function placePopover(pop, anchor) {
  if (!anchor.getClientRects().length && popAnchor?.isConnected) anchor = popAnchor;
  popAnchor = null;
  // an anchor that is gone (redrawn meanwhile) would put the popover in the top left corner:
  // keep it where it is
  if (!anchor.isConnected && pop.style.left) return;
  // the part of the page on screen: a pinch-zoomed phone shows only a piece of the layout,
  // and a popover placed by innerWidth/innerHeight would open outside it
  const vv = window.visualViewport;
  const vl = vv ? vv.offsetLeft : 0, vt = vv ? vv.offsetTop : 0;
  const vw = vv ? vv.width : innerWidth, vh = vv ? vv.height : innerHeight;
  pop.style.maxWidth = vv && vv.scale > 1.01 ? `${Math.max(160, vw - 24)}px` : "";
  pop.style.maxHeight = vv && vv.scale > 1.01 ? `${Math.max(120, vh - 24)}px` : "";
  if (vv && vv.scale > 1.01) pop.style.minWidth = "0";
  else pop.style.minWidth = "";
  const r = anchor.getBoundingClientRect();
  const pw = pop.offsetWidth, ph = pop.offsetHeight;
  const left = Math.min(Math.max(vl + 12, r.right - pw), vl + vw - pw - 12);
  let top = r.top - ph - 8;
  if (top < vt + 12) top = Math.min(r.bottom + 8, vt + vh - ph - 12);
  // an anchor outside the zoomed-in part (the player bar below it): keep the whole popover on screen
  top = Math.min(top, vt + vh - ph - 12);
  pop.style.left = `${Math.max(vl + 12, left)}px`;
  pop.style.top = `${Math.max(vt + 12, top)}px`;
}
function closePopover() { ZP = null; $("#popover-root").replaceChildren(); }

/// A track row's actions. Phones show only the favourite and a ⋯ button, which lists the
/// others with their names (app.css); larger screens show them all on hover as before.
function rowActions(...items) {
  // the row's track, when the caller says (`{ track: t }` first): plugins' `when` decides on it
  const t = items[0] && !(items[0] instanceof Node) && items[0].track ? items.shift().track : null;
  const info = t ? { id: t.id, title: t.title, artist: t.artist, album: t.album, album_id: t.album_id, duration_ms: t.duration_ms } : null;
  // plugins' items (menus.track): which track is read from the row when clicked
  const plug = Plugins.trackMenu(info).map((it) => h("button", { class: "icon-btn sm row-plugin", title: it.label, "aria-label": it.label, onclick: (e) => {
    e.stopPropagation();
    const id = +e.currentTarget.closest("[data-track]")?.dataset.track;
    if (id) Plugins.runMenu(it, info && info.id === id ? info : { id });
  } }, icon(it.icon)));
  const btns = [...items.flat().filter(Boolean), ...plug];
  const more = h("button", { class: "icon-btn sm row-more", type: "button", title: "More", "aria-label": "More actions", "aria-haspopup": "menu", onclick: (e) => {
    e.stopPropagation();
    const a = e.currentTarget;
    popover(a, (pop) => {
      pop.classList.add("row-menu");
      pop.setAttribute("role", "menu");
      pop.append(...btns.filter((b) => !b.classList.contains("fav-btn")).map((b) => h("button", { class: "pi", role: "menuitem", disabled: b.disabled, onclick: (ev) => {
        ev.stopPropagation();
        closePopover();
        popAnchor = a; // a popover the action opens appears at the ⋯ button
        b.click();
      } }, b.querySelector("svg")?.cloneNode(true), h("span", { class: "grow" }, b.title || b.getAttribute("aria-label") || ""))));
    });
  } }, icon("more"));
  return h("td", { class: "row-actions" }, ...btns, more);
}
document.addEventListener("keydown", (e) => { if (e.key === "Escape") closePopover(); });

// ---------- signal path ----------
const SP_LABEL = { lossless: "Lossless", enhanced: "Enhanced", high: "High quality", low: "Low quality" };
const SP_TEXT = {
  lossless: "Nothing changes the audio on its way from the file to the speaker.",
  enhanced: "Changed by processing you chose (EQ, ReplayGain, fades), otherwise lossless.",
  high: "Converted because a device needs it (resampling, fewer bits, a shared mixer, software volume).",
  low: "The source itself is lossy (MP3, AAC, Ogg …).",
};
const SP = { zoneId: null, pop: null, anchor: null };
const spDot = (q) => h("span", { class: `sp-dot ${q ? "sp-" + q : "sp-neutral"}`, "aria-hidden": "true" });

function spStepRow(s) {
  return h("li", { class: "sp-step" }, spDot(s.quality),
    h("div", { class: "sp-text" }, h("div", { class: "sp-label" }, s.label), s.detail ? h("div", { class: "sp-detail" }, s.detail) : null),
    s.quality ? h("span", { class: `sp-tag sp-${s.quality}` }, SP_LABEL[s.quality]) : null);
}

/// The signal path of a zone: shared source steps, then one branch per output.
function signalPathView(p) {
  const many = p.outputs.length > 1;
  return [
    h("div", { class: "sp-head" }, h("span", { class: "sp-title" }, "Signal path"),
      p.quality ? h("span", { class: `sp-badge sp-${p.quality}` }, spDot(p.quality), SP_LABEL[p.quality]) : null),
    p.quality ? h("div", { class: "sp-summary small muted" }, SP_TEXT[p.quality]) : null,
    p.clipping ? h("div", { class: "sp-clipping" }, "Clipping: the signal goes over full scale. Lower the volume or the EQ preamp.") : null,
    h("ol", { class: "sp-chain" }, p.source.map(spStepRow)),
    p.outputs.map((o) => h("div", { class: `sp-branch${many ? " many" : ""}` },
      many ? h("div", { class: "sp-branch-head" }, spDot(o.quality), h("span", { class: "grow" }, o.name), o.quality ? h("span", { class: "small muted" }, SP_LABEL[o.quality]) : null) : null,
      h("ol", { class: "sp-chain" }, o.steps.map(spStepRow)),
      spHealth(o))),
    h("div", { class: "sp-legend" }, ["lossless", "enhanced", "high", "low"].map((q) => h("span", { title: SP_TEXT[q] }, spDot(q), SP_LABEL[q])),
      h("span", {}, spDot(null), "information")),
  ];
}

/// Playback health of one output: measurements and dropouts (not part of the rating).
/** A delay for people: "45 ms" or "2.41 s". */
const fmtDelay = (ms) => (Math.abs(ms) < 1000 ? `${Math.round(Math.abs(ms))} ms` : `${(Math.abs(ms) / 1000).toFixed(2)} s`);

function spHealth(o) {
  const hl = o.health;
  if (!hl) return null;
  const kind = S.outputs.find((x) => x.id === o.output_id)?.kind;
  const meas = [
    hl.latency_ms != null ? `latency ${Math.round(hl.latency_ms)} ms` : null,
    hl.buffered_ms != null ? `buffer ${(hl.buffered_ms / 1000).toFixed(2)} s` : null,
    hl.sync_error_ms != null ? `sync ${hl.sync_error_ms >= 0 ? "±" : "-"}${Math.abs(hl.sync_error_ms).toFixed(1)} ms` : null,
    // self-buffering speakers: where they really are, measured from their position reports
    hl.measured_delay_ms != null ? `plays ${fmtDelay(hl.measured_delay_ms)} ${hl.measured_delay_ms >= 0 ? "behind" : "ahead of"} Hearth's clock (±${hl.measure_accuracy_ms ?? "?"} ms)` : null,
    hl.drift_ppm != null ? `its clock ${hl.drift_ppm >= 0 ? "+" : "−"}${Math.abs(hl.drift_ppm)} ppm` : null,
  ].filter(Boolean);
  let line = null;
  if (["upnp", "cast", "mpd", "ha"].includes(kind)) {
    line = hl.interruptions ? `${plural(hl.interruptions, "stream restart")} since playback started${hl.recent_interruptions ? `, ${hl.recent_interruptions} in the last 30 s` : ""}` : "No stream restarts";
    // gaps before the stream (a live input the zone couldn't keep up with)
    if (hl.dropouts) line += ` · ${plural(hl.dropouts, "dropout")} (${(hl.dropout_ms / 1000).toFixed(2)} s) in what Hearth sent${hl.recent_dropouts ? `, ${hl.recent_dropouts} in the last 30 s` : ""}`;
  } else if (kind === "local" || kind === "endpoint" || kind === "browser" || kind === "snapcast") {
    line = hl.dropouts
      ? `${plural(hl.dropouts, "dropout")} (${(hl.dropout_ms / 1000).toFixed(2)} s${hl.card_dropouts ? `, ${hl.card_dropouts} in the sound card itself` : ""}) since playback started${hl.recent_dropouts ? `, ${hl.recent_dropouts} in the last 30 s` : ""}`
      : "No dropouts";
  }
  if (!line && !meas.length && !hl.warning) return null;
  const bad = hl.recent_dropouts || hl.recent_interruptions;
  return h("div", { class: `sp-health${bad ? " bad" : ""}` },
    line ? h("div", { class: "sp-health-line" }, h("span", { class: `sp-health-dot${bad ? " bad" : (hl.dropouts || hl.interruptions) ? " some" : ""}` }), line) : null,
    meas.length ? h("div", { class: "sp-detail" }, meas.join(" · ")) : null,
    hl.warning ? h("div", { class: "sp-warning" }, hl.warning) : null);
}

function openSignalPath(anchor, zoneId) {
  popover(anchor, (pop) => {
    pop.classList.add("sp-pop");
    SP.zoneId = zoneId; SP.pop = pop; SP.anchor = anchor;
    refreshSignalPath();
  });
}

/// Keep an open signal path popover up to date (zone updates arrive over the WebSocket).
function refreshSignalPath() {
  if (!SP.pop?.isConnected) { SP.zoneId = null; SP.pop = null; return; }
  const p = S.zones.get(SP.zoneId)?.signal_path;
  SP.pop.replaceChildren(...(p ? signalPathView(p) : [h("div", { class: "sp-head" }, h("span", { class: "sp-title" }, "Signal path")), h("p", { class: "muted small" }, "Nothing is playing.")]).flat(Infinity).filter(Boolean));
  if (SP.anchor?.isConnected) placePopover(SP.pop, SP.anchor);
}

// ---------- zone icons ----------
const ZONE_ICONS = [
  ["speaker", "Speaker"], ["sofa", "Living room"], ["tv", "TV"], ["kitchen", "Kitchen"], ["dining", "Dining"],
  ["bed", "Bedroom"], ["bath", "Bathroom"], ["office", "Office"], ["laptop", "Computer"], ["headphones", "Headphones"],
  ["kids", "Kids' room"], ["garden", "Garden"], ["patio", "Terrace"], ["garage", "Garage"], ["cellar", "Basement"],
  ["gym", "Gym"], ["music", "Music room"], ["party", "Bar"], ["book", "Library"], ["home", "Whole home"],
];
const ZONE_ICON_IDS = new Set(ZONE_ICONS.map(([id]) => id));
const zoneIconId = (z) => (z?.phone ? "phone" : z?.icon && ZONE_ICON_IDS.has(z.icon) ? z.icon
  : z?.outputs?.length && z.outputs.every((o) => o.kind === "browser" || S.outputs?.find((x) => x.id === o.id)?.kind === "browser") ? "laptop" : "speaker");
const zoneIcon = (z) => h("svg", { class: "zone-icon" }, h("use", { href: `#z-${zoneIconId(z)}` }));

// ---------- zone panel (player bar): select, volume, group, transfer, edit ----------
// One popover with several modes, so everything about zones is reachable from the player.
let ZP = null; // { pop, anchor, mode: "list"|"group"|"transfer"|"edit", zoneId, expanded: Set }

/// The zone panel's settings (Settings → Layout → Zone panel).
function zonePanelLayout() {
  const d = layoutData();
  return { parts: layoutVisible("zonepanel"), style: ["list", "tiles", "compact"].includes(d["zonepanel.style"]) ? d["zonepanel.style"] : "list",
    sort: d["zonepanel.sort"] === "playing" ? "playing" : "name", wide: d["zonepanel.width"] === "wide", expand: d["zonepanel.expand"] === true,
    labels: ["icons", "text"].includes(d["zonepanel.labels"]) ? d["zonepanel.labels"] : "both" };
}
function openZonePanel(anchor, mode = "list", zoneId = null) {
  popover(anchor, (pop) => {
    const L = zonePanelLayout();
    pop.classList.add("zone-panel", `zp-style-${L.style}`);
    pop.classList.toggle("zp-wide", L.wide);
    pop.classList.add(`zp-labels-${L.labels}`);
    // grouped zones' speakers shown at once, if chosen
    const expanded = new Set(L.expand ? [...S.zones.values()].filter((z) => z.outputs.length > 1).map((z) => z.id) : []);
    ZP = { pop, anchor, mode, zoneId: zoneId || S.zoneId, expanded };
    renderZonePanel(true);
  });
}
function zpMode(mode, zoneId) {
  if (!ZP) return;
  ZP.mode = mode;
  if (zoneId) ZP.zoneId = zoneId;
  renderZonePanel(true);
}
const panelZones = () => [...S.zones.values()].sort((a, b) => mineFirst(a, b) || a.name.localeCompare(b.name));
const zoneMuted = (z) => z.outputs.length > 0 && z.outputs.every((o) => o.muted);
async function toggleZoneMute(z) {
  const muted = !zoneMuted(z);
  await attempt(() => Promise.all(z.outputs.map((o) => post(`/outputs/${encodeURIComponent(o.id)}/volume`, { muted }))));
}

/// Re-render the panel; live updates only touch the list view and never interrupt a drag.
function renderZonePanel(force = false) {
  if (!ZP || !ZP.pop.isConnected) { ZP = null; return; }
  if (!force && (ZP.mode !== "list" || ZP.pop.querySelector('input[type="range"]:active'))) return;
  const zone = S.zones.get(ZP.zoneId);
  if (ZP.mode !== "list" && !zone) ZP.mode = "list";
  const body = { list: zpList, group: zpGroup, transfer: zpTransfer, save: zpSave, edit: zpEdit, sleep: zpSleep }[ZP.mode](zone);
  const scroll = ZP.pop.scrollTop;
  ZP.pop.replaceChildren(...[body].flat(Infinity).filter(Boolean));
  ZP.pop.scrollTop = scroll;
  placePopover(ZP.pop, ZP.anchor);
}

function zpHead(title, back = true) {
  return h("div", { class: "zp-head" },
    back ? h("button", { class: "icon-btn sm", title: "Back", onclick: () => zpMode("list") }, h("svg", { class: "flip" }, h("use", { href: "#i-chevron" }))) : null,
    h("div", { class: "ph grow" }, title));
}

/// The action buttons' text in a span (hidden for "Icons"), their name as a tooltip.
function zpActionLabels(row) {
  for (const b of row.querySelectorAll(".btn")) {
    for (const n of [...b.childNodes]) {
      if (n.nodeType === 3 && n.textContent.trim()) {
        const label = n.textContent.trim();
        n.replaceWith(h("span", { class: "zpa-label" }, label));
        if (!b.title) b.title = label;
        b.setAttribute("aria-label", label);
      }
    }
  }
  return row;
}

function zpList() {
  const L = zonePanelLayout(), P_ = L.parts, acts = zpActions();
  let zones = panelZones();
  if (L.sort === "playing") zones = [...zones].sort((a, b) => (b.state === "playing") - (a.state === "playing") || zoneLabel(a).localeCompare(zoneLabel(b)));
  if (!zones.length && !Phone.ok()) return [zpHead("Zones", false), h("div", { class: "pi muted" }, "No zones available")];
  const compact = L.style === "compact", tiles = L.style === "tiles";
  const rows = [Phone.ok() ? zpPhoneRow() : null, ...zones.map((z) => {
      const sel = z.id === S.zoneId;
      const np = z.now_playing;
      const multi = z.outputs.length > 1;
      const open = ZP.expanded.has(z.id);
      const slider = h("input", { type: "range", min: 0, max: 100, value: zoneVolume(z), "aria-label": `${z.name} volume` });
      setRangeFill(slider);
      slider.addEventListener("input", () => { setRangeFill(slider); setZoneVolume(z.id, +slider.value); if (sel) P.volDragging = Date.now(); });
      // the cover: the same element while the album stays (the panel redraws on every zone event;
      // a new image each time would load and flicker)
      const picture = P_.has("cover") && np ? (() => {
        const key = np.art_url || `album:${np.album_id}:${coverV.get(np.album_id) ?? ""}`;
        let a = ZP.arts?.get(z.id);
        if (!a || a.dataset.coverKey !== key) {
          a = itemArt(np);
          a.classList.add("zp-cover");
          a.dataset.coverKey = key;
          (ZP.arts ||= new Map()).set(z.id, a);
        }
        return a;
      })() : zoneIcon(z);
      const clickHint = zoneNeedsClick(z) ? h("span", { class: "zp-click" }, isMyZone(z) ? "Click anywhere to allow audio · " : `Waiting for a click in ${zoneNeedsClick(z).name} · `) : null;
      const sub = P_.has("playing") || clickHint ? h("div", { class: "small muted ellipsis" },
        isMyZone(z) && P_.has("playing") ? `${z.name} · ` : null, clickHint,
        P_.has("playing") ? (np ? [z.state === "playing" ? h("span", { class: "zp-dot", title: "Playing" }) : null, `${np.title}${np.artist ? " · " + np.artist : ""}`] : "Idle") : null,
        z.sleep ? h("span", { class: "zp-sleep", title: sleepLabel(z) }, " ", icon("moon")) : null) : null;
      return h("div", { class: `zp-zone${sel ? " sel" : ""}`, "data-zone": z.id },
        h("button", { class: "zp-main", onclick: async () => { if (await pickZone(z.id)) renderZonePanel(true); } },
          picture,
          h("div", { class: "grow" },
            h("div", { class: "ellipsis zp-name" }, zoneLabel(z), multi ? h("span", { class: "zp-count" }, `${z.outputs.length}`) : null),
            compact ? null : sub),
          compact ? h("span", { class: "zp-num" }, `${zoneVolume(z)}`) : null,
          sel ? h("span", { class: "zp-sel" }, icon("check")) : null),
        compact || !P_.has("volume") ? null : h("div", { class: "zp-vol" },
          h("button", { class: "icon-btn sm", title: zoneMuted(z) ? "Unmute" : "Mute", onclick: () => toggleZoneMute(z) }, icon(zoneMuted(z) || zoneVolume(z) === 0 ? "mute" : "volume")),
          slider,
          h("span", { class: "zp-num" }, `${zoneVolume(z)}`),
          multi && P_.has("speakers")
            ? h("button", { class: `icon-btn sm${open ? " on" : ""}`, title: open ? "Hide speakers" : "Volume per speaker",
              onclick: () => { open ? ZP.expanded.delete(z.id) : ZP.expanded.add(z.id); renderZonePanel(true); } },
            h("svg", { class: open ? "flip" : "" }, h("use", { href: "#i-chevron" })))
            : h("span", { class: "zp-spacer" })),
        open && P_.has("speakers") && !compact ? h("div", { class: "zp-outputs" }, z.outputs.map((o) => outputRow(o, z))) : null,
        sel && P_.has("actions") && acts.size ? zpActionLabels(h("div", { class: "zp-actions" },
          acts.has("group") ? h("button", { class: "btn ghost small", "data-need": "zones", "data-action": "group", disabled: zones.length < 2 && !multi, onclick: () => zpMode("group", z.id) }, icon("link"), "Group") : null,
          acts.has("transfer") ? h("button", { class: "btn ghost small", "data-need": "zones", "data-action": "transfer", disabled: zones.length < 2 || !z.queue.length, title: z.queue.length ? "" : "Nothing queued", onclick: () => zpMode("transfer", z.id) }, icon("move"), "Transfer") : null,
          multi && acts.has("ungroup") ? h("button", { class: "btn ghost small", "data-need": "zones", "data-action": "ungroup", onclick: () => attempt(() => post(`/zones/${z.id}/ungroup`), "Ungrouped") }, icon("unlink"), "Ungroup") : null,
          acts.has("save") ? h("button", { class: "btn ghost small", "data-need": "playlists", "data-action": "save", disabled: !z.queue.some((q) => q.track_id > 0 || q.uri), title: z.queue.length ? "Save the queue as a playlist" : "Nothing queued", onclick: () => zpMode("save", z.id) }, icon("list"), "Save queue") : null,
          acts.has("sleep") ? h("button", { class: `btn ghost small${z.sleep ? " on" : ""}`, "data-need": "control", "data-action": "sleep", onclick: () => zpMode("sleep", z.id), title: sleepLabel(z) || "Sleep timer" }, icon("moon"), z.sleep ? sleepLabel(z).replace("Sleep ", "") : "Sleep") : null,
          acts.has("edit") ? h("button", { class: "btn ghost small", "data-need": "settings", "data-action": "edit", onclick: () => zpMode("edit", z.id) }, icon("pencil"), "Edit") : null,
          acts.has("eq") ? h("a", { class: "btn ghost small", "data-need": "settings", "data-action": "eq", href: `#/eq/${encodeURIComponent(z.outputs[0]?.id || "")}`, onclick: closePopover }, icon("eq"), "EQ") : null)) : null,
        sessionStrip(z, sel ? "in-zp sel" : "in-zp"),
        sel && Plugins.hasSlot("zone.panel") ? h("div", { class: "zp-plugins" }, Plugins.slot("zone.panel", { zone: z })) : null,
        z.in_sync === false && sel ? h("div", { class: "small zp-warn" }, "Not in sync: these devices keep time separately and can drift apart.") : null);
  })];
  return [
    zpHead("Zones", false),
    tiles ? h("div", { class: "zp-tiles" }, rows) : rows,
    P_.has("all") ? h("div", { class: "pfoot" }, h("a", { class: "btn ghost small", href: "#/zones", onclick: closePopover }, "All zones")) : null,
  ];
}

/// The zone panel's row for the phone's own player (inside the app, in its phone mode).
function zpPhoneRow() {
  const z = Phone.zone(), sel = S.zoneId === PHONE_ZONE, np = z.now_playing;
  return h("div", { class: `zp-zone zp-phone${sel ? " sel" : ""}`, "data-zone": PHONE_ZONE },
    h("button", { class: "zp-main", onclick: () => { selectZone(PHONE_ZONE); renderZonePanel(true); } },
      zoneIcon(z),
      h("div", { class: "grow" },
        h("div", { class: "ellipsis zp-name" }, "This phone"),
        h("div", { class: "small muted ellipsis" }, np ? [z.state === "playing" ? h("span", { class: "zp-dot", title: "Playing" }) : null, `${np.title}${np.artist ? " · " + np.artist : ""}`]
          : "Plays here on its own, with read-ahead and offline music")),
      sel ? h("span", { class: "zp-sel" }, icon("check")) : null));
}

/// Group editor: this zone's speakers (uncheck to split off) plus other zones (check to join).
function zpGroup(zone) {
  const others = panelZones().filter((z) => z.id !== zone.id);
  const mine = zone.outputs.map((o) => ({ o, cb: h("input", { type: "checkbox", checked: true }) }));
  const join = others.map((z) => ({ z, cb: h("input", { type: "checkbox" }) }));
  const keepOne = () => {
    const left = mine.filter((m) => m.cb.checked).length + join.filter((j) => j.cb.checked).length;
    for (const m of mine) m.cb.disabled = m.cb.checked && left <= 1;
  };
  for (const x of [...mine, ...join]) x.cb.addEventListener("change", keepOne);
  keepOne();
  const apply = async () => {
    const add = join.filter((j) => j.cb.checked).map((j) => j.z.id);
    const drop = mine.filter((m) => !m.cb.checked).map((m) => m.o.id);
    if (!add.length && !drop.length) return zpMode("list");
    await attempt(async () => {
      if (add.length) await post(`/zones/${zone.id}/group`, { zones: add });
      for (const id of drop) await post(`/zones/${zone.id}/split`, { output: id });
    }, add.length && drop.length ? "Group updated" : add.length ? "Grouped" : "Split off");
    zpMode("list");
  };
  return [
    zpHead(`Group · ${zone.name}`),
    h("div", { class: "zp-sub" }, "In this zone"),
    mine.map(({ o, cb }) => h("label", { class: "pi" }, cb, h("span", { class: "grow ellipsis" }, o.name), h("span", { class: "small muted" }, KIND_LABEL[o.kind] || o.kind))),
    others.length ? h("div", { class: "zp-sub" }, "Add zones") : null,
    join.map(({ z, cb }) => h("label", { class: "pi" }, cb, zoneIcon(z), h("span", { class: "grow ellipsis" }, zoneLabel(z)),
      z.state === "playing" ? h("span", { class: "badge" }, "will stop") : null)),
    h("div", { class: "small muted", style: { padding: "6px 10px 0" } }, "Speakers that keep time separately (e.g. Sonos and a sound card) can play together but may drift apart."),
    h("div", { class: "pfoot" },
      h("button", { class: "btn ghost small", onclick: () => zpMode("list") }, "Cancel"),
      h("button", { class: "btn primary small", onclick: apply }, "Apply")),
  ];
}

function zpTransfer(zone) {
  const targets = panelZones().filter((z) => z.id !== zone.id);
  return [
    zpHead(`Move queue · ${zone.name}`),
    h("div", { class: "small muted", style: { padding: "0 10px 6px" } }, "The queue and position continue in the zone you pick; this zone stops."),
    targets.map((z) => h("button", {
      class: "pi",
      onclick: async () => {
        if (!(await awayOk(z))) return;
        const ok = await attempt(() => post(`/zones/${zone.id}/transfer`, { to: z.id }), `Moved to ${z.name}`);
        if (ok !== undefined) selectZone(z.id);
        zpMode("list");
      },
    }, zoneIcon(z), h("div", { class: "grow" }, h("div", { class: "ellipsis" }, zoneLabel(z)),
      h("div", { class: "small muted ellipsis" }, z.now_playing ? `Replaces: ${z.now_playing.title}` : "Idle")), icon("move"))),
  ];
}

function zpSave(zone) {
  return [zpHead(`Save queue · ${zone.name}`), ...saveQueueBody(zone, () => zpMode("list"))];
}

/// Name + icon editor; also used on the Zones page and in Settings.
function zoneEditor(zone, done) {
  let picked = zone.custom_icon ? zoneIconId(zone) : null;
  const input = h("input", { class: "rename-input", value: zone.custom_name ? zone.name : "", placeholder: zone.default_name, maxlength: 80, "aria-label": "Zone name" });
  const grid = h("div", { class: "icon-grid", role: "radiogroup", "aria-label": "Zone icon" });
  const paint = () => {
    for (const b of grid.children) b.setAttribute("aria-checked", String(b.dataset.icon === (picked || zoneIconId(zone))));
  };
  for (const [id, label] of ZONE_ICONS) {
    grid.append(h("button", { type: "button", class: "icon-choice", role: "radio", title: label, "aria-label": label, "data-icon": id,
      onclick: () => { picked = id; paint(); } }, h("svg", {}, h("use", { href: `#z-${id}` }))));
  }
  paint();
  const save = async (reset) => {
    const name = reset ? "" : input.value.trim();
    const icon = reset ? null : picked;
    await attempt(async () => {
      if (reset || name !== (zone.custom_name ? zone.name : "")) await post(`/zones/${zone.id}/name`, { name });
      if (reset ? zone.custom_icon : icon !== (zone.custom_icon ? zone.icon : null)) await post(`/zones/${zone.id}/icon`, { icon });
    }, reset ? "Name and icon reset" : "Zone saved");
    done();
  };
  input.addEventListener("keydown", (e) => { if (e.key === "Enter") save(false); });
  setTimeout(() => input.focus(), 0);
  return [
    h("label", { class: "zp-sub", for: "" }, "Name"),
    h("div", { style: { padding: "0 10px" } }, input),
    h("div", { class: "small muted", style: { padding: "6px 10px 0" } },
      zone.outputs.length > 1 ? "Saved for this exact group of speakers." : "Also used when this speaker is part of an unnamed group."),
    h("div", { class: "zp-sub" }, "Icon"),
    grid,
    h("div", { class: "pfoot" },
      zone.custom_name || zone.custom_icon ? h("button", { class: "btn ghost small", onclick: () => save(true) }, "Reset") : null,
      h("span", { class: "grow" }),
      h("button", { class: "btn ghost small", onclick: done }, "Cancel"),
      h("button", { class: "btn primary small", onclick: () => save(false) }, "Save")),
  ];
}
function zpEdit(zone) {
  return [zpHead(`Edit · ${zone.name}`), zoneEditor(zone, () => zpMode("list"))];
}
/// Stand-alone editor popover (Zones page, Settings).
function editZonePopover(anchor, zone) {
  popover(anchor, (pop) => {
    pop.classList.add("zone-panel");
    pop.append(h("div", { class: "ph" }, `Edit · ${zone.name}`), ...zoneEditor(zone, closePopover));
  });
}

function volumePopover(anchor, zone) {
  popover(anchor, (pop) => {
    pop.append(h("div", { class: "ph" }, zone.name));
    for (const o of zone.outputs) pop.append(outputRow(o));
  });
}

const KIND_LABEL = { local: "Sound card", endpoint: "Hearth endpoint", browser: "Browser", upnp: "UPnP / DLNA", mpd: "MPD", cast: "Google Cast", snapcast: "Snapcast", null: "Virtual" };
function kindLabel(o) {
  const k = KIND_LABEL[o.kind] || o.kind;
  return o.model ? `${o.model} · ${k}` : k;
}

function outputRow(o, zone) {
  const slider = h("input", { type: "range", min: 0, max: 100, value: o.volume, "aria-label": `${o.name} volume` });
  setRangeFill(slider);
  slider.addEventListener("input", () => {
    const v = capVolume([o], +slider.value);
    if (v !== +slider.value) slider.value = v;
    setRangeFill(slider); setOutputVolume(o.id, +slider.value);
  });
  if (speakerLimits([o]).viewOnly) slider.disabled = true;
  const itemEq = zone ? zoneItemEq(zone).find((e) => e.output_id === o.id) : null;
  return h("div", { class: "out-row" },
    h("div", { class: "ellipsis" }, h("div", { class: "ellipsis" }, o.name,
      itemEq ? h("span", { class: "eq-out-mark", title: `EQ for this ${itemEq.scope}: ${itemEq.label} (${itemEq.replace ? "instead of" : "added to"} its own EQ)` }, icon("eq")) : null),
      h("div", { class: "kind ellipsis", title: o.model || "" }, kindLabel(o))),
    slider,
    zone && zone.outputs.length > 1
      ? h("span", { class: "out-btns" },
        h("button", { class: `icon-btn sm${o.sync_offset_ms ? " on" : ""}`, title: `Sync fine-tuning${o.sync_offset_ms ? ` (${o.sync_offset_ms > 0 ? "+" : ""}${o.sync_offset_ms} ms)` : ""}`, onclick: (e) => syncPopover(e.currentTarget, o) }, icon("clock")),
        h("button", {
        class: "icon-btn sm", title: "Remove from group",
        onclick: () => attempt(() => post(`/zones/${zone.id}/split`, { output: o.id }), `${o.name} split off`),
      }, icon("unlink")))
      : h("span"));
}

/// Fine-tune a speaker's sync by ear (ms, on top of calibration). Applied live while dragging.
function syncPopover(anchor, o) {
  popover(anchor, (pop) => {
    pop.classList.add("sync-pop");
    const out = S.outputs.find((x) => x.id === o.id) || o;
    let ms = out.sync_offset_ms || 0;
    const slider = h("input", { type: "range", min: -500, max: 500, step: 5, value: Math.max(-500, Math.min(500, ms)), "aria-label": "Sync offset in milliseconds" });
    const val = h("div", { class: "sync-val" });
    const hint = h("div", { class: "small muted sync-hint" });
    let timer = null;
    const paint = () => {
      slider.value = Math.max(-500, Math.min(500, ms)); setRangeFill(slider);
      val.textContent = ms === 0 ? "0 ms" : `${ms > 0 ? "+" : ""}${ms} ms`;
      hint.textContent = ms > 0 ? "This speaker sounded late: it now plays earlier." : ms < 0 ? "This speaker sounded early: it now plays later." : "No fine-tuning.";
      const total = (out.latency_ms || 0) + ms;
      cal.textContent = out.recalibrate
        ? `Calibrated the old way (${out.latency_ms} ms from the stream start): calibrate it again in the Android app, so only the delay after its reported position is kept`
        : out.latency_basis === "position"
          ? `Calibrated ${out.latency_ms} ms after its reported position (the rest is measured while it plays) → used ${total} ms`
          : out.latency_ms ? `Calibrated delay ${out.latency_ms} ms → used ${total} ms` : (ms ? `Used delay ${total} ms (not calibrated)` : "Not calibrated (the Android app can measure it)");
    };
    const cal = h("div", { class: "small muted" });
    const apply = () => {
      clearTimeout(timer);
      timer = setTimeout(async () => {
        const r = await attempt(() => ms === 0 ? api(`/outputs/${encodeURIComponent(o.id)}/sync-offset`, { method: "DELETE" }) : post(`/outputs/${encodeURIComponent(o.id)}/sync-offset`, { ms }));
        if (r !== undefined) loadOutputs();
      }, 250);
    };
    const set = (v) => { ms = Math.max(-500, Math.min(2000, Math.round(v))); paint(); apply(); };
    slider.addEventListener("input", () => set(+slider.value));
    const step = (d) => h("button", { class: "btn ghost small", onclick: () => set(ms + d) }, `${d > 0 ? "+" : ""}${d}`);
    pop.append(
      h("div", { class: "ph" }, `Sync · ${o.name}`),
      h("p", { class: "small muted", style: { margin: "2px 10px 8px" } },
        "When this speaker plays together with others and sounds early or late, nudge it here while listening. Positive: it sounded late. Added to the calibrated delay."),
      h("div", { class: "sync-row" }, val, slider),
      hint,
      h("div", { class: "sync-steps" }, step(-10), step(-1), step(1), step(10),
        h("span", { class: "grow" }), h("button", { class: "btn ghost small", onclick: () => set(0) }, "Reset")),
      h("div", { style: { padding: "4px 10px 6px" } }, cal));
    paint();
    placePopover(pop, anchor);
  });
}

// ---------- waveforms (audio analysis) ----------
const WF = { cache: new Map(), loading: new Set() };
/// Waveform of a track: Uint8Array(2001) once analysed, null when not (yet) available.
function waveformFor(trackId, onReady) {
  if (!trackId) return null;
  if (WF.cache.has(trackId)) return WF.cache.get(trackId);
  if (!WF.loading.has(trackId)) {
    WF.loading.add(trackId);
    fetch(`/api/tracks/${trackId}/waveform`, { credentials: "same-origin" })
      .then((r) => (r.ok ? r.arrayBuffer() : null))
      .then((b) => { WF.cache.set(trackId, b && b.byteLength === 2001 ? new Uint8Array(b) : null); onReady?.(); })
      .catch(() => WF.cache.set(trackId, null))
      .finally(() => WF.loading.delete(trackId));
  }
  return null;
}
function cssRgb(name, fallback, parent = document.body) {
  const probe = document.createElement("span");
  probe.style.color = `var(${name}, ${fallback})`;
  parent.append(probe);
  const m = getComputedStyle(probe).color.match(/\d+(\.\d+)?/g);
  probe.remove();
  return m ? m.slice(0, 3).map(Number) : [200, 200, 200];
}
const rgba = (c, a) => `rgba(${c[0]},${c[1]},${c[2]},${a})`;
/// Theme colours for the seek visuals of `el` (player bar or now playing view), re-read once a
/// second so theme changes apply without probing the DOM on every frame.
/// Colour tokens a wave theme can use, read from the page (cached for a second per element).
/// Now Playing sits on the cover's dark backdrop: its text tokens are white, its `cover`
/// (and, unless the wave theme says otherwise, `accent`) the cover's colour.
const WAVE_TOKENS = new WeakMap();
function waveTokens(el, nowPlaying = false) {
  const c = WAVE_TOKENS.get(el);
  if (c && performance.now() - c.at < 1000) return c.t;
  const rgb = (name, fb, root) => [...cssRgb(name, fb, root), 1];
  // (--np-accent is the theme's accent when Now Playing takes its colours from the theme)
  const t = nowPlaying
    ? { cover: rgb("--np-accent", "#e8743b", el), accent: rgb("--accent", "#e8743b"), "accent-2": [255, 255, 255, 1], text: [255, 255, 255, 1], "text-2": [255, 255, 255, 0.8], "text-3": [255, 255, 255, 0.6], line: [255, 255, 255, 0.3], bg: [0, 0, 0, 1] }
    : { accent: rgb("--accent", "#e8743b"), "accent-2": rgb("--accent-2", "#f39a5e"), text: rgb("--text", "#eee"), "text-2": rgb("--text-2", "#bbb"), "text-3": rgb("--text-3", "#888"), line: rgb("--line", "#333"), bg: rgb("--bg", "#111") };
  WAVE_TOKENS.set(el, { at: performance.now(), t });
  return t;
}

/// The active UI theme's `[wave]`: a suggested wave theme and wave colours (a live preview in
/// the theme editor counts too).
const UI_WAVE = { current: (() => { try { return JSON.parse(localStorage.getItem("hearth.theme") || "null")?.wave || {}; } catch { return {}; } })() };

/// The wave theme editor's state (see openWaveEditor); its draft is previewed while open.
const WE = { open: false, el: null };

/// Wave themes from the server (with their variants as `<wave>:<variant>`).
const WAVES = { list: null, loading: null };
async function loadWaves(force = false) {
  if (WAVES.list && !force) return WAVES.list;
  WAVES.loading ??= api("/waves").catch(() => []).then((l) => { WAVES.list = l; WAVES.loading = null; return l; });
  return WAVES.loading;
}
/** All wave looks to choose from: each wave theme, then its variants. */
function waveChoices() {
  return (WAVES.list || []).flatMap((w) => [{ id: w.id, name: w.name, look: w.look, custom: w.custom }, ...(w.variants || []).map((v) => ({ id: v.id, name: `${w.name} · ${v.name}`, look: v.look }))]);
}
/** The wave theme a place uses (an id, `<wave>:<variant>` for variants). */
const waveThemeId = (place) => waveData()[place]?.theme || "hearth";
/** This profile's colours for a wave theme (Settings), if any. */
const waveOverrides = (id) => waveData().colors?.[id] || {};
/** The look a place uses: its wave theme (or Hearth's), every key filled in. While the wave
 *  theme editor is open, its draft (both places preview it). */
function waveLook(place) {
  if (WE.open) return Wave.fullLook(WE.draft.look);
  if (!WAVES.list) loadWaves().then(() => tick());
  const id = waveData()[place]?.theme || "hearth";
  const choices = waveChoices();
  const c = choices.find((x) => x.id === id) || choices.find((x) => x.id === "hearth");
  return Wave.fullLook(c?.look || {});
}
/** Paint a place's wave bar: `data` is {source: "waveform", bars(n)} or {source: "live", trace, gain}. */
function paintWaveOn(place, canvas, data, frac, tokenEl = canvas) {
  const ctx = canvas?.getContext?.("2d");
  if (!ctx) return null;
  const look = waveLook(place);
  const col = Wave.resolveColors(look, waveTokens(tokenEl, place === "now"), { nowPlaying: place === "now", override: waveOverrides(waveThemeId(place)), uiWave: UI_WAVE.current });
  return Wave.paintWave(ctx, Wave.fitCanvas(canvas), { ...data, sprite: waveSprite(place) }, frac, look, col, WFX[place]);
}

/// Effect state per place (sparks, trails, bass, …), advanced once per animation frame.
const WFX = { now: Wave.createFx(), bar: Wave.createFx() };
/** "Reduce motion" turns the moving effects off; touch devices get lighter ones. */
function motionOpts() {
  const mq = (q) => { try { return !!window.matchMedia?.(q)?.matches; } catch { return false; } };
  return { reduced: mq("(prefers-reduced-motion: reduce)"), light: mq("(pointer: coarse)") || !!KIOSK?.light };
}
/** Advance a place's effects from the music: the player bar from the shared stream, Now
 *  Playing from its own spectrum connection. */
function stepWaveFx(place, dt, canvas, frac, trace) {
  const now = performance.now();
  const src = place === "bar"
    ? { bands: SCOPE.bands, rms: SCOPE.rms, fresh: !!SCOPE.ws && now - SCOPE.last < 400 }
    : { bands: NP.spec?.target, rms: undefined, fresh: !!NP.spec && now - NP.spec.last < 400 };
  const m = Wave.musicLevels(src.bands, src.rms);
  const dpr = window.devicePixelRatio || 1;
  Wave.stepFx(WFX[place], waveLook(place), { dt, bass: m.bass, level: m.level, fresh: src.fresh, frac, w: canvas?.width || 0, h: canvas?.height || 0, dpr, trace }, motionOpts());
}
/// Particle sprites of wave themes that have one (loaded once).
const WAVE_SPRITES = new Map();
function waveSprite(place) {
  const id = (waveData()[place]?.theme || "hearth").split(":")[0];
  const w = (WAVES.list || []).find((x) => x.id === id);
  if (!w?.assets?.includes("sprite.png") || typeof Image === "undefined") return null;
  if (!WAVE_SPRITES.has(id)) { const img = new Image(); img.src = `/api/waves/${encodeURIComponent(id)}/sprite.png`; WAVE_SPRITES.set(id, img); }
  return WAVE_SPRITES.get(id);
}

/// The wave bar, separately for Now Playing (`now`) and the player bar (`bar`): what it shows
/// (the track's loudness over time, a live oscilloscope of what is playing, or a plain
/// slider). Stored per browser and in the appearance profile (`wave`).
const WAVE_KEY = "hearth.wave";
const SEEK_KEY = "hearth.seekStyle"; // before places existed: one style for both
const WAVE_SOURCES = [["waveform", "Waveform"], ["live", "Live wave"], ["plain", "Plain"]];
const WAVE_PLACES = [["now", "Now Playing"], ["bar", "Player bar"]];
const WAVE_TOKEN_NAMES = ["accent", "accent-2", "text", "text-2", "text-3", "line", "bg", "cover"];
const validSource = (v) => (WAVE_SOURCES.some(([k]) => k === v) ? v : null);
/** What the old single setting means for a place ("scope" was the live wave's name). */
const legacySource = (v) => validSource(v === "scope" ? "live" : v);
function waveData() {
  let d = null;
  try { d = JSON.parse(localStorage.getItem(WAVE_KEY) || "null"); } catch { /* bad or no storage */ }
  if (!d || typeof d !== "object") {
    const old = legacySource(store.get(SEEK_KEY, null));
    d = old ? { now: { source: old }, bar: { source: old } } : {};
  }
  return d;
}
function waveSource(place) { return validSource(waveData()[place]?.source) || "waveform"; }
/** Whether this browser has chosen anything for the wave bar (for filling a new profile). */
const waveChosen = () => { try { return localStorage.getItem(WAVE_KEY) !== null || localStorage.getItem(SEEK_KEY) !== null; } catch { return false; } };
function setWaveData(d, fromProfile = false) {
  const clean = {};
  for (const [place] of WAVE_PLACES) {
    const p = d?.[place] || {};
    const c = {};
    if (validSource(p.source)) c.source = p.source;
    if (typeof p.theme === "string" && /^[A-Za-z0-9_-]{1,64}(:[a-z0-9-]{1,32})?$/.test(p.theme)) c.theme = p.theme;
    if (Object.keys(c).length) clean[place] = c;
  }
  if (d?.colors && typeof d.colors === "object") {
    const cols = {};
    for (const [id, roles] of Object.entries(d.colors)) {
      if (!/^[A-Za-z0-9_-]{1,64}(:[a-z0-9-]{1,32})?$/.test(id) || !roles || typeof roles !== "object") continue;
      const r = {};
      for (const role of ["played", "played-2", "rest", "glow"]) if (typeof roles[role] === "string" && (Wave.parseColor(roles[role]) || WAVE_TOKEN_NAMES.includes(roles[role]))) r[role] = roles[role];
      if (typeof roles["rest-opacity"] === "number" && roles["rest-opacity"] >= 0 && roles["rest-opacity"] <= 1) r["rest-opacity"] = roles["rest-opacity"];
      if (Object.keys(r).length) cols[id] = r;
    }
    if (Object.keys(cols).length) clean.colors = cols;
  }
  store.set(WAVE_KEY, JSON.stringify(clean));
  if (!fromProfile) savePref({ wave: clean });
  tick();
  if (NP.ui) NP.wfAt = 0;
  const old = NP.ui?.root.querySelector(".np-view-btns");
  if (old) old.replaceWith(npViewButtons());
}
function setWaveSource(place, v, fromProfile = false) {
  const d = waveData();
  setWaveData({ ...d, [place]: { ...(d[place] || {}), source: v } }, fromProfile);
}
/** This browser's wave bar choices as stored in a profile. */
const waveForProfile = () => ({
  ...Object.fromEntries(WAVE_PLACES.map(([p]) => [p, { source: waveSource(p), ...(waveData()[p]?.theme ? { theme: waveData()[p].theme } : {}) }])),
  ...(waveData().colors ? { colors: waveData().colors } : {}),
});
function setWaveTheme(place, id) {
  const d = waveData();
  setWaveData({ ...d, [place]: { ...(d[place] || {}), theme: id } });
}

// ----- live wave (oscilloscope) -----
/// One spectrum connection for the scope, shared by the player bar and the now playing view.
const SCOPE = { ws: null, zone: null, target: null, shown: null, last: 0, gain: 1, raf: 0 };
function scopeConnect(zoneId) {
  if (SCOPE.ws && SCOPE.zone === zoneId && SCOPE.ws.readyState <= 1) return;
  scopeDisconnect();
  SCOPE.zone = zoneId;
  const ws = new WebSocket(`${location.protocol === "https:" ? "wss" : "ws"}://${location.host}/api/zones/${zoneId}/spectrum`);
  SCOPE.ws = ws;
  ws.onmessage = (ev) => {
    let m; try { m = JSON.parse(ev.data); } catch { return; }
    if (m.type !== "frame" || !Array.isArray(m.wave) || !m.wave.length) return;
    if (!SCOPE.target || SCOPE.target.length !== m.wave.length) { SCOPE.target = new Float32Array(m.wave.length); SCOPE.shown = new Float32Array(m.wave.length); }
    for (let i = 0; i < m.wave.length; i++) SCOPE.target[i] = m.wave[i] / 127;
    SCOPE.bands = m.bands; SCOPE.rms = m.rms_db; // for music-driven wave effects
    SCOPE.last = performance.now();
  };
  ws.onclose = () => { if (SCOPE.ws === ws) SCOPE.ws = null; }; // scopeWanted() reconnects
}
function scopeDisconnect() { const ws = SCOPE.ws; SCOPE.ws = null; if (ws) try { ws.close(); } catch { /* closed */ } }
/// Whether a place shows the live wave now (Now Playing only while it's open).
const liveShown = () => waveSource("bar") === "live" || (route().name === "now" && waveSource("now") === "live");
/// The player bar's wave theme moves with the music (bass pulse, sparks): it needs the stream.
const barMusic = () => waveSource("bar") !== "plain" && Wave.needsMusic(waveLook("bar"));
/// The player bar animates (every frame, not ~4× a second): live wave or animated effects,
/// while something plays or effects are still settling.
function barAnimated() {
  if (waveSource("bar") === "plain") return false;
  if (waveSource("bar") === "live") return true;
  const st = WFX.bar;
  return Wave.animates(waveLook("bar")) && !motionOpts().reduced && (currentZone()?.state === "playing" || st.sparks.length > 0 || st.activity > 0.02);
}
/// Connect while a place shows the live wave, or the bar's wave theme needs the music, for a
/// zone that's playing; run the player bar's animation loop when it needs one.
function scopeWanted(z) {
  const want = (liveShown() || barMusic()) && z?.now_playing && !z.external && document.visibilityState !== "hidden";
  if (!want) {
    scopeDisconnect();
    if (!barAnimated()) { cancelAnimationFrame(SCOPE.raf); SCOPE.raf = 0; }
    else if (!SCOPE.raf) SCOPE.raf = requestAnimationFrame(scopeFrame);
    return false;
  }
  scopeConnect(z.id);
  if (!SCOPE.raf) SCOPE.raf = requestAnimationFrame(scopeFrame);
  return true;
}
let scopeT = 0;
function scopeFrame(t) {
  SCOPE.raf = liveShown() || barAnimated() ? requestAnimationFrame(scopeFrame) : 0;
  // advance the trace once per animation frame, shared by every canvas drawing it
  const dt = Math.min(0.1, (t - (scopeT || t)) / 1000);
  scopeT = t;
  const tg = SCOPE.target, sh = SCOPE.shown;
  if (tg) {
    const fresh = performance.now() - SCOPE.last < 400; // paused or stopped: settle to a line
    let peak = 0;
    for (let i = 0; i < tg.length; i++) {
      const v = fresh ? tg[i] : 0;
      sh[i] += (v - sh[i]) * Math.min(1, dt * 18);
      peak = Math.max(peak, Math.abs(fresh ? tg[i] : 0));
    }
    // gentle auto-gain so quiet passages still show a wave (at most ×4), quick to back off
    const want = peak > 0.01 ? Math.min(4, Math.max(1, 0.8 / peak)) : SCOPE.gain;
    SCOPE.gain += (want - SCOPE.gain) * Math.min(1, dt * (want < SCOPE.gain ? 12 : 1.5));
  }
  if (!P.seekWrap) return;
  const live = P.seekWrap.classList.contains("has-scope");
  stepWaveFx("bar", dt, P.wf, scopeFrac(), live ? SCOPE.shown : null);
  if (live) paintWaveOn("bar", P.wf, { source: "live", trace: SCOPE.shown, gain: SCOPE.gain }, scopeFrac());
  else if (P.seekWrap.classList.contains("has-wf") && P.bars) paintWaveOn("bar", P.wf, { source: "waveform", bars: P.bars }, scopeFrac());
}
function scopeFrac() {
  const z = currentZone(), np = z?.now_playing;
  if (!np) return 0;
  if (!np.duration_ms || isLive(np)) return 1;
  return P.seeking ? (+P.seek.value || 0) / 1000 : Math.min(1, livePosition(z) / np.duration_ms);
}
document.addEventListener("visibilitychange", () => scopeWanted(currentZone()));

// ---------- player bar ----------
const P = {}; // persistent player elements
function buildPlayer() {
  const root = $("#player");
  P.art = h("div", { class: "art" });
  P.title = h("div", { class: "np-t ellipsis", title: "Now playing", onclick: () => { if (currentZone()?.now_playing) location.hash = "#/now"; } });
  P.sub = h("div", { class: "np-s ellipsis" });
  P.play = h("button", { "data-need-off": "pause", class: "play", title: "Play/Pause (space)", onclick: () => control("play_pause") }, icon("play"));
  P.prev = h("button", { "data-need-off": "control", class: "icon-btn", title: "Previous", onclick: () => control("previous") }, icon("prev"));
  P.next = h("button", { "data-need-off": "control", class: "icon-btn", title: "Next", onclick: () => control("next") }, icon("next"));
  P.shuffle = h("button", { "data-need-off": "control", class: "icon-btn sm p-shuffle", title: "Shuffle", onclick: () => {
    const z = currentZone(); if (z) control("shuffle", { enabled: z.spotify ? !z.spotify.shuffle : !z.shuffle });
  } }, icon("shuffle"));
  P.repeat = h("button", { "data-need-off": "control", class: "icon-btn sm p-repeat", title: "Repeat", onclick: () => {
    const z = currentZone(); if (!z) return;
    const now = z.spotify ? { off: "off", context: "all", track: "one" }[z.spotify.repeat] : z.repeat;
    control("repeat", { mode: { off: "all", all: "one", one: "off" }[now] });
  } }, icon("repeat"));
  P.repeatOne = h("span", { class: "small p-repeat", style: { marginLeft: "-8px", fontWeight: 700, color: "var(--accent)" } });
  P.cur = h("span", {}, "0:00");
  P.dur = h("span", {}, "0:00");
  P.seek = h("input", { "data-need-off": "control", type: "range", min: 0, max: 1000, value: 0, "aria-label": "Seek" });
  P.seeking = false;
  P.seek.addEventListener("input", () => {
    P.seeking = true;
    setRangeFill(P.seek);
    const z = currentZone();
    if (z?.now_playing) P.cur.textContent = fmtTime((+P.seek.value / 1000) * (shownItem(z)?.duration_ms || 0));
  });
  P.seek.addEventListener("change", () => {
    const z = currentZone();
    P.seeking = false;
    if (z?.now_playing) control("seek", { position_ms: Math.round((+P.seek.value / 1000) * (shownItem(z)?.duration_ms || 0)) });
  });
  P.fmt = h("button", { class: "fmt", type: "button", onclick: (e) => { const z = currentZone(); if (z?.signal_path) openSignalPath(e.currentTarget, z.id); } });
  P.zoneCtl = h("div", { class: "zone-ctl" });
  P.volIcon = h("button", { class: "icon-btn sm", title: "Volume per output" }, icon("volume"));
  P.volIcon.addEventListener("click", (e) => { const z = currentZone(); if (z) volumePopover(e.currentTarget, z); });
  P.vol = h("input", { "data-need-off": "control", type: "range", min: 0, max: 100, value: 0, "aria-label": "Zone volume" });
  P.vol.addEventListener("input", () => {
    const z = currentZone();
    if (z) { const v = capVolume(z.outputs, +P.vol.value); if (v !== +P.vol.value) P.vol.value = v; }
    setRangeFill(P.vol);
    if (z) { P.volDragging = Date.now(); setZoneVolume(z.id, +P.vol.value); }
  });
  P.limit = h("span", { class: "zone-limit small", hidden: true });
  P.session = h("span", { class: "p-session" });

  root.append(
    h("div", { class: "np" }, P.art, h("div", { style: { minWidth: 0 } }, P.title, P.sub)),
    h("div", { class: "transport" },
      h("div", { class: "buttons" }, P.shuffle, P.prev, P.play, P.next, P.repeat, P.repeatOne),
      h("div", { class: "seek" }, P.cur, P.seekWrap = h("div", { class: "seek-wrap" }, P.wf = h("canvas", { class: "seek-wf", "aria-hidden": "true" }), P.seek), P.dur)),
    h("div", { class: "right" }, P.plug = h("div", { class: "p-plugins" }), P.fmt, P.limit, P.session, P.zoneCtl, h("div", { class: "vol" }, P.volIcon, P.vol)),
  );
}

// ---------- the zone control in the player bar (Settings → Layout → Zone control) ----------
const ZONE_STYLES = [["button", "Button"], ["chips", "Chips (all zones)"], ["compact", "Compact (icon)"]];
const ZONE_WIDTHS = [["auto", "Auto"], ["narrow", "Narrow"], ["wide", "Wide"]];
const phoneQuery = typeof matchMedia === "function" ? matchMedia("(max-width: 760px)") : null;
phoneQuery?.addEventListener?.("change", () => renderZoneCtl());
/// The zone control's settings: style (on phones its own), width, parts, only playing zones.
function zoneLayout() {
  const d = layoutData();
  const pick = (v, list, def) => (list.some(([k]) => k === v) ? v : def);
  const phone = !!phoneQuery?.matches;
  const style = phone && d["zone.mobile"] ? pick(d["zone.mobile"], ZONE_STYLES, "button") : pick(d["zone.style"], ZONE_STYLES, "button");
  return { style, width: pick(d["zone.width"], ZONE_WIDTHS, "auto"), parts: layoutVisible("zone"), playingOnly: d["zone.playing_only"] === true };
}
/// One zone's look in the control: icon, name, what plays, pulse, group size, volume.
function zoneBits(z, parts, opts = {}) {
  const playing = z?.state === "playing";
  const group = z ? Math.max(0, z.outputs.length - 1) : 0;
  return [
    parts.has("icon") || opts.forceIcon ? zoneIcon(z) : null,
    parts.has("pulse") && playing ? h("span", { class: "zc-pulse", title: "Playing", "aria-label": "playing" }) : null,
    parts.has("name") || parts.has("track") ? h("span", { class: "zc-text" },
      parts.has("name") ? h("span", { class: "zn" }, z ? zoneLabel(z) : "No zones") : null,
      parts.has("track") && z?.now_playing ? h("span", { class: "zc-track" }, [z.now_playing.title, z.now_playing.artist].filter(Boolean).join(" · ")) : null) : null,
    parts.has("group") && group ? h("span", { class: "zc-group", title: `${group + 1} speakers` }, `+${group}`) : null,
    parts.has("volume") && z && !z.phone ? h("span", { class: "zc-vol", title: "Volume" }, `${zoneVolume(z)}`) : null,
  ];
}
function renderZoneCtl() {
  const box = P.zoneCtl;
  if (!box) return;
  const L = zoneLayout(), z = currentZone();
  // redraw only when something it shows changed (zone events come often)
  const sig = JSON.stringify([L.style, L.width, [...L.parts], L.playingOnly, z?.id, L.style === "chips" ? [...(Phone.ok() ? [Phone.zone()] : []), ...S.zones.values()] : [z]].flat(2).map((x) =>
    x && typeof x === "object" && "outputs" in x ? [x.id, zoneLabel(x), x.state, x.outputs.length, x.now_playing?.title, L.parts.has("volume") ? zoneVolume(x) : 0, zoneIconId(x)] : x));
  if (sig === box.dataset.sig && box.childElementCount) return;
  box.dataset.sig = sig;
  box.className = `zone-ctl zc-${L.style} zc-w-${L.width}`;
  const panel = (e) => openZonePanel(e.currentTarget);
  if (L.style === "chips") {
    const zones = [...S.zones.values()].filter((x) => !L.playingOnly || x.state === "playing" || x.id === z?.id).sort((a, b) => zoneLabel(a).localeCompare(zoneLabel(b)));
    if (Phone.ok()) { const pz = Phone.zone(); if (!L.playingOnly || pz.state === "playing" || z?.phone) zones.unshift(pz); }
    const chips = zones.map((x) => {
      const chip = h("button", { class: `zc-chip${x.id === z?.id ? " on" : ""}`, type: "button", "data-zone": x.id, "aria-pressed": String(x.id === z?.id), title: `${zoneLabel(x)} (hold: zone panel)` },
        zoneBits(x, L.parts, { forceIcon: !L.parts.has("name") && !L.parts.has("icon") }));
      // tap: this zone; hold: the zone panel
      let held = false, timer = 0;
      chip.addEventListener("pointerdown", () => { held = false; timer = setTimeout(() => { held = true; openZonePanel(chip, "list", x.id); }, 550); });
      for (const ev of ["pointerup", "pointerleave", "pointercancel"]) chip.addEventListener(ev, () => clearTimeout(timer));
      chip.addEventListener("click", () => { if (!held) pickZone(x.id); });
      return chip;
    });
    const row = h("div", { class: "zc-chips" }, chips.length ? chips : h("span", { class: "zc-empty muted small" }, "No zones"));
    box.replaceChildren(...[row,
      L.parts.has("chevron") ? h("button", { class: "icon-btn sm zc-more", title: "Zones: select, volume, group, transfer", onclick: panel }, icon("chevron")) : null].filter(Boolean));
    // more chips than room: fade the edge (it scrolls), and show the selected one
    requestAnimationFrame(() => {
      row.classList.toggle("overflow", row.scrollWidth > row.clientWidth + 1);
      row.querySelector(".zc-chip.on")?.scrollIntoView?.({ block: "nearest", inline: "nearest" });
    });
    P.zoneBtn = null;
    return;
  }
  const compact = L.style === "compact";
  P.zoneBtn = h("button", { class: `zone-btn${compact ? " compact" : ""}`, type: "button", title: z ? `${zoneLabel(z)}: select, volume, group, transfer` : "Zones", onclick: panel },
    compact ? [zoneIcon(z), L.parts.has("pulse") && z?.state === "playing" ? h("span", { class: "zc-pulse" }) : null,
      L.parts.has("group") && z && z.outputs.length > 1 ? h("span", { class: "zc-badge" }, `${z.outputs.length}`) : null, h("span", { class: "zn sr-only" }, z ? zoneLabel(z) : "No zones")]
      : [zoneBits(z, L.parts, { forceIcon: !L.parts.has("name") }), L.parts.has("chevron") ? icon("chevron") : null]);
  box.replaceChildren(P.zoneBtn);
}

let reportedZone = null;
function renderPlayer() {
  const z = currentZone();
  // Inside the Android app: tell it which zone the system media controls should follow.
  if (z && !z.phone && z.id !== reportedZone && window.HearthApp?.zoneSelected) { reportedZone = z.id; try { window.HearthApp.zoneSelected(z.id); } catch { /* bridge gone */ } }
  const np = shownItem(z);
  renderZoneCtl();
  P.plug?.replaceChildren(...Plugins.slot("player.buttons", { zone: z, item: np }));
  Plugins.emitZone(z);
  // The cover stays the same element while it shows the same cover: the bar redraws on every
  // zone event (about once a second while playing), and a new image each time flickers.
  const artKey = np ? np.art_url || `album:${np.album_id || ""}:${coverV.get(np.album_id) ?? ""}:${np.album || np.title}` : "";
  if (P.artKey !== artKey || !P.art.isConnected) {
    P.art.replaceWith((P.art = np ? itemArt(np) : h("div", { class: "art" })));
    P.artKey = artKey;
    if (np) { P.art.title = "Now playing"; P.art.addEventListener("click", () => (location.hash = "#/now")); }
  }
  markPlayingCards(np && !np.art_url ? np.album_id || null : null);
  updateBackdrop();
  P.title.textContent = np ? np.title : z ? "Nothing playing" : "";
  P.sub.replaceChildren();
  const live = np && isLive(np);
  const medChip = live && z.medium && z.input ? mediumChip(z.medium, "in-bar", (e) => { e.stopPropagation(); const id = z.input; if (id) mediumPicker(e.currentTarget, id, z.medium, (m) => attempt(() => api(`/inputs/${encodeURIComponent(id)}/medium`, { method: "PUT", body: { medium: m.id } }))); }) : null;
  if (live && np.listening) P.sub.append(h("span", { class: "live-pill" }, "LIVE"), " ", z.live_title || np.artist, " ", h("span", { class: "rec-mini rec-listening", title: "Recognising the track with AcoustID" }, "Listening…"));
  else if (live && np.recognized && z.spotify) P.sub.append(h("span", { class: "live-pill sp-pill", title: `Spotify on ${z.spotify.name}` }, "Spotify"), " ", [np.artist, np.album].filter(Boolean).join(" · "));
  else if (live && np.recognized) P.sub.append(h("span", { class: "live-pill" }, "LIVE"), " ", [np.artist, np.album].filter(Boolean).join(" · "), " ", recChip(np.recognized, "rec-mini"));
  else if (live) P.sub.append(h("span", { class: "live-pill" }, "LIVE"), " ", z.live_title || np.artist);
  else if (np && np.album_id) P.sub.append(np.artist, " · ", h("a", { href: `#/album/${np.album_id}` }, np.album), ...[itemEqChip(z, "in-bar")].filter(Boolean));
  else if (np) P.sub.append([np.artist, np.album].filter(Boolean).join(" · "));
  if (medChip) P.sub.append(" ", medChip);
  if (live && z.input) P.sub.append(" ", recSlot(z.input, "in-bar"));
  const playing = z?.state === "playing";
  P.play.replaceChildren(icon(playing ? "pause" : "play"));
  P.play.disabled = !z || !z.queue.length;
  P.prev.disabled = P.next.disabled = !np;
  P.shuffle.classList.toggle("on", !!z?.shuffle);
  P.repeat.classList.toggle("on", z?.repeat && z.repeat !== "off");
  P.repeatOne.textContent = z?.repeat === "one" ? "1" : "";
  P.seek.disabled = !np || live || !np.duration_ms;
  P.dur.textContent = live && !np.recognized?.duration_ms ? "LIVE" : np ? fmtTime(np.duration_ms) : "0:00";
  P.shuffle.disabled = P.repeat.disabled = !!z?.external || (live && !z?.spotify);
  if (z?.spotify) {
    // Spotify is the queue here (Spotify Connect): its shuffle, repeat and seeking
    P.shuffle.classList.toggle("on", !!z.spotify.shuffle);
    P.repeat.classList.toggle("on", z.spotify.repeat !== "off");
    P.repeatOne.textContent = z.spotify.repeat === "track" ? "1" : "";
    P.seek.disabled = !np?.duration_ms;
  }
  $("#player").classList.toggle("phone-zone", !!z?.phone);
  if (z?.phone) {
    // the phone's own player: how far it has loaded ahead, or that it waits for the connection
    const s = z.phone, cur = z.now_playing;
    P.fmt.className = `fmt phone-status${s.error ? " waiting" : ""}`;
    P.fmt.textContent = !s.active ? "" : s.error ? "Waiting for the connection…" : s.buffering ? "Loading…"
      : cur?.offline ? "Offline" : s.ahead ? `${plural(s.ahead, "next track")} ready` : cur?.ready ? "Loaded" : "On this phone";
    P.fmt.title = "Playing on this phone: the next tracks are loaded ahead for bad reception";
    P.fmt.removeAttribute("aria-label");
  } else if (z?.external) {
    P.fmt.textContent = z.external;
    P.fmt.className = "fmt";
    P.fmt.title = "The speakers stream this themselves; Hearth controls playback";
  } else if (z?.stream) {
    const s = z.stream, q = z.signal_path?.quality;
    if (q) {
      P.fmt.replaceChildren(spDot(q), h("span", { class: "sp-fmt-text" }, `${fmtRate(s.sample_rate)} · ${SP_LABEL[q]}`),
        z.signal_path.clipping ? h("span", { class: "sp-clip-mini", title: "Clipping" }, "!") : "",
        !z.signal_path.clipping && z.signal_path.recent_dropouts ? h("span", { class: "sp-clip-mini drop", title: "Dropouts in the last 30 s" }, "!") : "");
      P.fmt.setAttribute("aria-label", `Signal path: ${SP_LABEL[q]}, ${fmtRate(s.sample_rate)}`);
      P.fmt.className = `fmt sp sp-${q}`;
      P.fmt.title = "Signal path: what happens to the audio on its way to the speakers";
    } else {
      P.fmt.textContent = `${fmtRate(s.sample_rate)}${s.bit_perfect ? " · bit-perfect" : ""}`;
      P.fmt.className = `fmt${s.bit_perfect ? " bp" : ""}`;
      P.fmt.title = s.bit_perfect ? "Every output receives the source rate unmodified" : "Resampled for at least one output";
    }
  } else P.fmt.textContent = "";
  if (SP.zoneId) refreshSignalPath();
  // Don't fight the user's drag with server echoes.
  if (!P.volDragging || Date.now() - P.volDragging > 800) {
    P.vol.value = zoneVolume(z);
    setRangeFill(P.vol);
  }
  P.vol.disabled = !z;
  // shared listening: who is here, join / leave
  // (whether it plays too: the button only shows where something plays)
  const sig = JSON.stringify([z?.id, z?.session, meUser()?.id, PEOPLE.v, ME.mode, z?.state === "playing" || (z?.state === "paused" && (z?.queue || []).length > 0)]);
  if (P.session.dataset.sig !== sig) { P.session.dataset.sig = sig; P.session.replaceChildren(...[sessionStrip(z, "in-bar")].filter(Boolean)); }
  // zone limits: view only, quiet hours (pausing still works), the highest volume
  const L = zoneLimits(z);
  $("#player").classList.toggle("zone-view-only", L.viewOnly);
  P.limit.textContent = limitText(L);
  P.limit.hidden = !P.limit.textContent;
  P.limit.title = L.viewOnly ? "You may look at this zone but not control it" : P.limit.textContent;
  if (L.viewOnly) P.play.disabled = P.prev.disabled = P.next.disabled = P.seek.disabled = P.shuffle.disabled = P.repeat.disabled = P.vol.disabled = true;
  else if (L.noPlay) {
    if (!playing) P.play.disabled = true;
    P.prev.disabled = P.next.disabled = P.seek.disabled = true;
  }
  P.volIcon.replaceChildren(icon(zoneVolume(z) === 0 ? "mute" : "volume"));
  document.title = np && playing ? `${np.title} · ${np.artist}` : "Hearth";
  updateMediaSession(z);
  tick();
}

function tick() {
  const z = currentZone();
  const np = shownItem(z);
  if (np?.recognized && np.duration_ms) {
    const pos = recPosition(z);
    P.cur.textContent = fmtTime(pos);
    P.seek.value = Math.round((pos / np.duration_ms) * 1000);
    setRangeFill(P.seek);
    drawPlayerWaveform(z);
    return;
  }
  if (!np || P.seeking) {
    if (!np) { P.cur.textContent = "0:00"; P.seek.value = 0; setRangeFill(P.seek); }
    drawPlayerWaveform(z);
    return;
  }
  if (!np.duration_ms) {
    // live stream: show how long we've been listening
    P.cur.textContent = fmtTime(livePosition(z));
    P.seek.value = 0;
    setRangeFill(P.seek);
    drawPlayerWaveform(z);
    return;
  }
  const pos = Math.min(livePosition(z), np.duration_ms);
  P.cur.textContent = fmtTime(pos);
  P.seek.value = np.duration_ms ? Math.round((pos / np.duration_ms) * 1000) : 0;
  setRangeFill(P.seek);
  drawPlayerWaveform(z);
}

/// The seek bar shows the track's waveform once it has been analysed, or the live wave.
function drawPlayerWaveform(z = currentZone()) {
  const np = z?.now_playing, style = waveSource("bar");
  const scope = scopeWanted(z) && style === "live";
  P.seekWrap.classList.toggle("has-scope", scope);
  const wf = !scope && style === "waveform" && np && np.track_id && !isLive(np) ? waveformFor(np.track_id, () => drawPlayerWaveform()) : null;
  P.seekWrap.classList.toggle("has-wf", !!wf || scope);
  P.bars = wf ? (n) => Wave.waveformBars(wf, n) : null;
  if (!wf || SCOPE.raf) return; // an animation loop draws it every frame
  const frac = (+P.seek.value || 0) / 1000;
  paintWaveOn("bar", P.wf, { source: "waveform", bars: P.bars }, frac);
}
setInterval(tick, 250);

// ---------- routing ----------
// ---------- activity (multi-user phase 8): who added, skipped, approved or changed what ----------
const ACT = { reload: null };
const ACT_ICON = { play: "play", add: "plus", request: "next-up", approve: "check", request_skip: "x", request_back: "undo", remove: "x", move: "move", clear: "x", skip: "next", stop: "stop",
  playlist_create: "list", playlist_add: "plus", playlist_remove: "x", playlist_move: "move", playlist_rename: "pencil", playlist_visibility: "users", playlist_delete: "x" };
async function renderActivity(_arg, token) {
  if (ME.mode !== "users") return show(h("div", { class: "empty" }, h("h2", {}, "Activity"), "The activity feed needs accounts: create an admin under Settings → Users and roles."));
  const zoneSel = h("select", { class: "select", "aria-label": "Zone" }, h("option", { value: "" }, "All zones"),
    [...S.zones.values()].sort((a, b) => zoneLabel(a).localeCompare(zoneLabel(b))).map((z) => h("option", { value: z.id }, zoneLabel(z))));
  const userSel = ME.admin ? h("select", { class: "select", "aria-label": "Person" }, h("option", { value: "" }, "Everyone"),
    [...PEOPLE.byId.values()].map((p) => h("option", { value: p.id }, p.name))) : null;
  const list = h("div", { class: "act-list" });
  const more = h("button", { class: "btn ghost small act-more", hidden: true }, "Older");
  let entries = [];
  const day = (ms) => new Date(ms).toLocaleDateString([], { weekday: "long", day: "numeric", month: "long" });
  const draw = () => {
    if (!entries.length) return list.replaceChildren(h("div", { class: "muted act-none" }, "Nothing yet. What people play, add, skip and approve shows up here."));
    const out = [];
    let last = "";
    for (const e of entries) {
      const d = day(e.at);
      if (d !== last) { out.push(h("div", { class: "sub-title act-day" }, d)); last = d; }
      const person = e.user_id ? PEOPLE.byId.get(e.user_id) || { id: e.user_id, name: e.who } : null;
      out.push(h("div", { class: "act-row", "data-kind": e.kind, "data-id": e.id },
        avatar(person, "sm"),
        h("div", { class: "grow act-text" },
          h("span", { class: "act-who" }, e.who), " ", e.text,
          e.zone ? h("span", { class: "muted" }, " in ", h("a", { href: "#/queue", onclick: () => selectZone(e.zone_id) }, e.zone)) : null,
          e.playlist_id && !/deleted/.test(e.kind) ? h("a", { class: "act-link small", href: `#/playlist/${e.playlist_id}` }, " open") : null),
        h("span", { class: "act-kind", title: e.kind }, icon(ACT_ICON[e.kind] || "info")),
        h("span", { class: "small muted act-at", title: new Date(e.at).toLocaleString() }, new Date(e.at).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" }))));
    }
    list.replaceChildren(...out);
  };
  const qs = (extra = {}) => {
    const p = new URLSearchParams();
    if (zoneSel.value) p.set("zone", zoneSel.value);
    if (userSel?.value) p.set("user", userSel.value);
    for (const [k, v] of Object.entries(extra)) p.set(k, v);
    return p.toString();
  };
  const load = async () => {
    const r = await api(`/activity?${qs({ limit: 100 })}`);
    if (stale(token) && !list.isConnected) return;
    entries = r.entries;
    more.hidden = entries.length < 100;
    draw();
  };
  more.addEventListener("click", async () => {
    const r = await api(`/activity?${qs({ limit: 100, before: entries[entries.length - 1].id })}`);
    entries = entries.concat(r.entries);
    more.hidden = r.entries.length < 100;
    draw();
  });
  zoneSel.addEventListener("change", load);
  userSel?.addEventListener("change", load);
  ACT.reload = () => { if (list.isConnected) load(); };
  await load();
  if (stale(token)) return;
  show(pageHead(h("h1", {}, "Activity")),
    h("p", { class: "muted small", style: { margin: "-8px 0 12px", maxWidth: "640px" } },
      ME.admin ? "Everything people do with the queues and playlists." : "What happens in the zones, your own changes, and changes to playlists you can see."),
    h("div", { class: "act-filters" }, zoneSel, userSel),
    list, more);
}

// ---------- shared listening (multi-user phase 10): "I'm listening here" ----------
const listeningHere = (z) => !!meUser() && !!z?.session?.members.some((m) => m.id === meUser().id);
async function toggleListening(z) {
  const on = listeningHere(z);
  await attempt(() => api(`/zones/${encodeURIComponent(z.id)}/listen`, { method: on ? "DELETE" : "POST" }), on ? `You left the listening in ${zoneLabel(z)}` : `You're listening in ${zoneLabel(z)}`);
}
/// Who is listening in a zone (avatars, the host first) and the join / leave button.
function sessionStrip(z, cls = "") {
  if (ME.mode !== "users" || !z || z.phone) return null;
  const members = z.session?.members || [];
  const me = meUser();
  if (!members.length && (!me || cls === "in-zp")) return null;
  // the button only where there's something to listen to: playing, or paused with a queue
  const active = z.state === "playing" || (z.state === "paused" && (z.queue || []).length > 0);
  if (!members.length && !active) return null;
  const on = listeningHere(z);
  return h("div", { class: `session-strip ${cls}`, "data-zone": z.id },
    members.length ? h("span", { class: "session-people", title: `Listening here: ${members.map((m) => `${m.name}${m.host ? " (host: their EQ applies)" : ""}`).join(", ")}` },
      members.slice(0, 6).map((m) => avatar(PEOPLE.byId.get(m.id) || { id: m.id, name: m.name }, "sm")), members.length > 6 ? h("span", { class: "small muted" }, `+${members.length - 6}`) : null) : null,
    me && (active || on) ? h("button", { class: `btn ghost small session-btn${on ? " on" : ""}`, "data-action": "listen", "aria-pressed": String(on), title: on ? "Stop listening here" : "Say you're listening here: the plays count for you too",
      onclick: (e) => { e.stopPropagation(); toggleListening(z); } }, icon("users"), on ? "Listening" : "I'm listening") : null);
}
// still here: the server drops people who don't say so for hours
setInterval(() => { for (const z of S.zones.values()) if (listeningHere(z)) api(`/zones/${encodeURIComponent(z.id)}/listen`, { method: "POST" }).catch(() => {}); }, 10 * 60_000);

// ---------- your song is up next (multi-user phase 8) ----------
const UPNEXT = { told: new Set() };
const upNextOn = () => store.get("hearth.upnext", "on") === "on";
/// When the item after the one playing in a zone is one you queued: say so (a notification when
/// the page isn't in front and you allowed them; the Android app posts its own).
/// Whether a zone's queue is shared, so "your song is up next" is worth saying: party mode is on,
/// someone else queued something, or someone else is listening there. In your own zone, filled
/// by you alone, every next track is yours: no point in saying so.
function queueShared(z, me) {
  if (z.party) return true;
  if ((z.queue || []).some((q) => q.added_by != null && q.added_by !== me.id)) return true;
  return !!z.session?.members?.some((m) => m.id !== me.id);
}
function checkUpNext(z) {
  const me = meUser();
  if (!me || !upNextOn() || z.state !== "playing" || z.index == null) return;
  const next = z.queue[z.index + 1];
  if (!next || next.added_by !== me.id || !next.uid || UPNEXT.told.has(next.uid)) return;
  if (!queueShared(z, me)) return;
  UPNEXT.told.add(next.uid);
  if (window.HearthApp?.setUser) return; // the app's notification
  const title = "Your song is up next", body = `${next.title}${next.artist ? ` · ${next.artist}` : ""} in ${zoneLabel(z)}`;
  if (document.hidden && typeof Notification !== "undefined" && Notification.permission === "granted") {
    try { new Notification(title, { body, tag: `upnext-${next.uid}` }); return; } catch { /* fall back to a toast */ }
  }
  toast(`${title}: ${body}`);
}

function route() {
  const parts = location.hash.replace(/^#\/?/, "").split("/");
  const name = parts[0] || "albums";
  return { name, arg: parts.slice(1).map(decodeURIComponent).join("/") };
}

const view = () => $("#view");
let renderToken = 0;

async function render() {
  const r = route();
  const token = ++renderToken;
  for (const a of document.querySelectorAll("#nav a")) {
    const active = a.dataset.route === r.name || (r.name === "album" && a.dataset.route === "albums") || (r.name === "artist" && a.dataset.route === "artists") || (r.name === "playlist" && a.dataset.route === "playlists") || (r.name === "tag" && a.dataset.route === "tags") || (r.name === "p" && a.dataset.route === `p/${r.arg.split("/").slice(0, 2).join("/")}`);
    a.classList.toggle("active", active);
  }
  const views = { albums: renderAlbums, album: renderAlbum, artists: renderArtists, artist: renderArtist, search: renderSearch, radio: renderRadio, inputs: renderInputs, review: renderReview, queue: renderQueue, zones: renderZones, settings: renderSettings, eq: renderEq, now: renderNow, playlists: renderPlaylists, playlist: renderPlaylist, spotify: renderSpotify, tags: renderTags, tag: renderTag, history: renderHistory, activity: renderActivity, p: renderPluginPage, setup: renderSetup };
  const fn = views[r.name] || renderAlbums;
  try {
    await fn(r.arg, token);
  } catch (e) {
    if (token === renderToken) view().replaceChildren(h("div", { class: "empty" }, h("h2", {}, "Something went wrong"), e.message));
  }
}
const stale = (token) => token !== renderToken;
function show(...nodes) {
  const list = nodes.flat(Infinity).filter((n) => n != null && n !== false);
  // what plays now is marked on every page's track rows (library and Spotify)
  pageChange(() => { view().replaceChildren(...list); markPlayingTracks(); });
  if (SEL.ids.size || SEL.sp.size) { if (SEL.page !== pageKey()) clearSel(); else syncSel(); }
}

// ---------- page changes ----------
// The theme's [motion] page: how a new page comes in (album → artist, → Now Playing): none,
// fade, slide (panels sliding sideways; back slides the other way, Now Playing comes up from
// below), rise or zoom. Only a change of page animates, never a redraw of the same one; the
// search and radio pages count as one page while typing. With the View Transitions API the old
// page animates out too, else only the new one in. Reduced motion and light kiosks: none.
const PAGE = { key: null, trail: [] };
const SECTION_OF = { album: "albums", artist: "artists", playlist: "playlists", tag: "tags" };
function pageIdentity(r = route()) {
  return ["search", "radio"].includes(r.name) ? r.name : `${r.name}/${r.arg ?? ""}`;
}
/** Which way the page moves: "back" to where we came from or up a level, "up" into Now
 *  Playing, "down" out of it, else "fwd" (deeper, or further down the sidebar). */
function pageDirection(from, to) {
  if (PAGE.trail.at(-2) === to) return to.startsWith("now/") ? "up" : from.startsWith("now/") ? "down" : "back";
  if (to.startsWith("now/")) return "up";
  if (from.startsWith("now/")) return "down";
  const [fn, fa] = [from.split("/")[0], from.slice(from.indexOf("/") + 1)], [tn, ta] = [to.split("/")[0], to.slice(to.indexOf("/") + 1)];
  const sec = (n) => SECTION_OF[n] || n, depth = (n, a) => (SECTION_OF[n] ? 1 : 0) + (a && !SECTION_OF[n] ? 0.5 : 0);
  if (sec(fn) === sec(tn)) return depth(tn, ta) < depth(fn, fa) ? "back" : "fwd";
  const order = [...document.querySelectorAll("#nav a[data-route]")].map((a) => a.dataset.route);
  const i = order.indexOf(sec(fn)), j = order.indexOf(sec(tn));
  return i >= 0 && j >= 0 && j < i ? "back" : "fwd";
}
function pageMotion() {
  const m = document.documentElement.dataset.pageMotion || "none";
  if (m === "none" || document.hidden) return "none";
  const o = motionOpts();
  return o.reduced || KIOSK?.light ? "none" : m;
}
function pageChange(swap) {
  const key = pageIdentity();
  const from = PAGE.key;
  PAGE.key = key;
  if (from === key) return swap();
  const back = PAGE.trail.at(-2) === key;
  const dir = from === null ? null : pageDirection(from, key);
  if (back) PAGE.trail.pop(); else { PAGE.trail.push(key); if (PAGE.trail.length > 30) PAGE.trail.shift(); }
  const motion = from === null ? "none" : pageMotion();
  const v = view();
  if (motion === "none" || !v.childNodes.length) { PAGE.old?.remove(); return swap(); }
  pageAnimate([...v.childNodes], dir, swap); // the old page's nodes move (not copied)
}
/** Animate a page change: the old page's nodes go into a layer over the view and animate out
 *  while the view (after swap) animates in. */
function pageAnimate(oldNodes, dir, swap) {
  const v = view();
  PAGE.old?.remove();
  const old = h("div", { class: "view page-old", "aria-hidden": "true", inert: "" });
  old.style.cssText = `top:${v.offsetTop}px;left:${v.offsetLeft}px;width:${v.offsetWidth}px;height:${v.offsetHeight}px`;
  const top = v.scrollTop;
  old.append(...oldNodes);
  v.after(old);
  old.scrollTop = top;
  PAGE.old = old;
  swap();
  const root = document.documentElement;
  root.dataset.pageDir = dir;
  v.classList.remove("page-in");
  void v.offsetWidth;
  v.classList.add("page-in");
  const ms = (parseFloat(getComputedStyle(root).getPropertyValue("--page-speed")) || 260) + 80;
  clearTimeout(PAGE.t);
  PAGE.t = setTimeout(() => { v.classList.remove("page-in"); old.remove(); if (PAGE.old === old) PAGE.old = null; delete root.dataset.pageDir; }, ms);
}
/** The theme editor's "Try it": the current page animates as if it were opened (a copy goes out). */
function pageDemo(dir = "fwd") {
  const v = view();
  if ((document.documentElement.dataset.pageMotion || "none") === "none" || !v.childNodes.length) return;
  pageAnimate([...v.childNodes].map((n) => n.cloneNode(true)), dir, () => {});
}

// ---------- albums ----------
let albumsCache = null;
// ---------- one album from several sources ----------
// An album you have and also saved on Spotify (or linked from TIDAL) shows once: your own copy
// by default. Its page switches between the versions; the choice is remembered per album.
/// Album titles and artists made comparable: case, accents, "The", punctuation, and edition
/// notes ("(Remastered 2011)", "- Deluxe Edition") left out.
function albumNorm(s) {
  return (s || "").toLowerCase().normalize("NFKD").replace(/[\u0300-\u036f]/g, "")
    .replace(/\s*[([][^)\]]*\b(remaster(ed)?|deluxe|edition|expanded|anniversary|version|bonus|mono|stereo|reissue)\b[^)\]]*[)\]]/g, "")
    .replace(/\s+-\s+[^-]*\b(remaster(ed)?|deluxe|edition|expanded|anniversary|version|reissue)\b.*$/, "")
    .replace(/^the\s+/, "").replace(/[^a-z0-9]+/g, " ").trim();
}
/// The album's identity across sources: its (first) artist and its title.
const albumKey = (artist, title) => `${albumNorm((artist || "").split(/,|&| feat\.? | featuring /i)[0])}|${albumNorm(title)}`;
const ALBUM_SRC_KEY = "hearth.albumSource";
/// Which version of an album you chose (`mine`, or `<service>:<id>`); none: your own.
const albumPrefs = () => { try { return JSON.parse(store.get(ALBUM_SRC_KEY, "{}")) || {}; } catch { return {}; } };
const albumPref = (key) => albumPrefs()[key] || null;
function setAlbumPref(key, v) {
  const all = albumPrefs();
  if (v === "mine") delete all[key]; else all[key] = v;
  store.set(ALBUM_SRC_KEY, JSON.stringify(all));
}
/// Your albums, the streaming ones you linked and Spotify's saved ones, each album once: an own
/// copy carries the others as `alts` (and their sources), else the first streaming version does.
function mergeAlbums(local, streaming) {
  const out = [], byKey = new Map(), seen = new Set();
  for (const a of local) {
    const e = { ...a, alts: [], sources: ["mine"], key: albumKey(a.artist, a.title) };
    if (!byKey.has(e.key)) byKey.set(e.key, e);
    out.push(e);
  }
  for (const a of streaming) {
    const id = `${a.service}:${a.id}`;
    if (seen.has(id)) continue;
    seen.add(id);
    const key = albumKey(a.artist, a.title);
    const host = byKey.get(key);
    if (host) {
      host.alts.push(a);
      if (!host.sources.includes(a.service)) host.sources.push(a.service);
      continue;
    }
    const e = { ...a, alts: [], sources: [a.service], key };
    byKey.set(key, e);
    out.push(e);
  }
  return out;
}
/// The card for a merged album: the version you chose, marked when there are others.
function mergedAlbumCard(e, source) {
  // the source filter on one service shows that service's version; else the one you chose
  const want = source && source !== "all" && source !== "mine" ? e.alts.find((a) => a.service === source) : null;
  const pref = albumPref(e.key);
  const alt = want || (source === "mine" ? null : pref && pref !== "mine" ? e.alts.find((a) => `${a.service}:${a.id}` === pref) : null);
  const card = albumCard(alt ? { ...alt } : e);
  const others = [...new Set([...(alt ? [e.service || "mine"] : []), ...e.alts.filter((a) => a !== alt).map((a) => a.service)])];
  if (others.length) {
    (card.querySelector(".art") || card.querySelector(".sleeve"))?.append(h("span", { class: "alt-srcs", title: `Also ${others.map((x) => (x === "mine" ? "as your own copy" : `on ${SERVICE_NAME[x] || x}`)).join(", ")}` },
      ...others.map((x) => (x === "mine" ? icon("album") : svcMark(x) || (SERVICE_NAME[x] || x)))));
  }
  return card;
}
/// "Source: Mine · Spotify" on an album page whose album you have in several versions:
/// switching opens that version and remembers it for this album.
async function albumSourceSwitch(artist, title, current) {
  const key = albumKey(artist, title);
  const [local, linked, sp] = await Promise.all([getAlbums(), loadLinked(), loadSpotifySaved()]);
  const opts = [];
  const own = local.find((a) => albumKey(a.artist, a.title) === key);
  if (own) opts.push({ v: "mine", label: "Mine", href: `#/album/${own.id}` });
  const seen = new Set();
  for (const a of [...sp.albums, ...linked.albums]) {
    const v = `${a.service}:${a.id}`;
    if (seen.has(v) || albumKey(a.artist, a.title) !== key) continue;
    seen.add(v);
    opts.push({ v, label: SERVICE_NAME[a.service] || a.service, svc: a.service, href: `#/album/${a.service}:${encodeURIComponent(a.id)}` });
  }
  if (current !== "mine" && !opts.some((o) => o.v === current)) return null; // this version isn't in your library
  if (opts.length < 2) return null;
  return h("div", { class: "album-source" }, h("span", { class: "small muted" }, "Source"),
    h("div", { class: "seg src-filter", role: "group", "aria-label": "Album source" }, opts.map((o) => h("button", { type: "button", class: o.v === current ? "on" : "", "data-source": o.v, "aria-pressed": String(o.v === current),
      onclick: () => { setAlbumPref(key, o.v); if (o.v !== current) location.hash = o.href; } }, o.svc ? [svcMark(o.svc), o.label] : o.label))));
}

async function getAlbums(force) {
  if (!albumsCache || force) albumsCache = await api("/albums");
  return albumsCache;
}

function albumCard(a) {
  if (a.service) return streamingAlbumCard(a);
  const card = cardShell(`album:${a.id}`, a.title, `#/album/${a.id}`, { "data-album": a.id });
  const cover = art(a.id, a.title);
  cover.append(h("button", { class: "play-fab", title: `Play ${a.title}`, onclick: (e) => { e.stopPropagation(); playAlbum(a.id); } }, icon("play")));
  card.append(sleeve(cover), ...cardInfo(a));
  if (playingAlbum === a.id) card.classList.add("playing");
  return card;
}

/** The lines under a cover, as the layout says (card slot). The title stays for screen readers. */
function cardInfo(a) {
  const v = layoutVisible("card");
  const parts = [
    v.has("artist") && a.artist,
    v.has("year") && a.year,
    v.has("tracks") && a.track_count && `${a.track_count} track${a.track_count === 1 ? "" : "s"}`,
    v.has("length") && a.duration_ms && fmtLong(a.duration_ms),
  ].filter(Boolean);
  return [
    h("div", { class: `t ellipsis${v.has("title") ? "" : " sr-only"}`, title: a.title }, a.title),
    parts.length ? h("div", { class: "s ellipsis" }, parts.join(" · ")) : null,
  ].filter(Boolean);
}

function streamingAlbumCard(a) {
  const href = `#/album/${a.service}:${encodeURIComponent(a.id)}`;
  const card = cardShell(`${a.service}:${a.id}`, a.title, href);
  const cover = urlArt(a.cover, a.title);
  const linked = isLinkedAlbum(a.service, a.id);
  // saved in Spotify: it's in the library through Spotify (Hearth doesn't change that)
  const add = a.saved ? null : h("button", { class: `add-fab${linked ? " on" : ""}`, "data-need": "library", title: linked ? "In your library (click to remove)" : "Add to library",
    onclick: async (e) => {
      e.stopPropagation();
      await toggleLinkAlbum(a.service, a.id, a.title);
      const on = isLinkedAlbum(a.service, a.id);
      add.classList.toggle("on", on);
      add.replaceChildren(icon(on ? "check" : "plus"));
    } }, icon(linked ? "check" : "plus"));
  cover.append(srcBadge(a.service), ...(add ? [add] : []),
    h("button", { class: "play-fab", title: `Play ${a.title}`, onclick: (e) => { e.stopPropagation(); playService(a.service, "album", a.id); } }, icon("play")));
  card.append(sleeve(cover), ...cardInfo(a));
  return card;
}

async function renderAlbums(_arg, token) {
  const [local, linked, sp] = await Promise.all([getAlbums(true), loadLinked(), loadSpotifySaved()]);
  if (stale(token)) return;
  // your own, Spotify's saved albums and the ones linked by hand: each album once, your own
  // copy first (the others are its alternative sources)
  const albums = mergeAlbums(local, [...sp.albums.map((a) => ({ ...a, saved: true })), ...linked.albums]);
  if (!albums.length) {
    return show(h("div", { class: "empty" }, h("h2", {}, "Your library is empty"),
      "Add folders to music_dirs in hearth.toml, then rescan.",
      h("div", { style: { marginTop: "14px" } }, h("button", { class: "btn primary", onclick: rescan }, "Rescan now"))));
  }
  const sort = store.get("hearth.albumSort", "artist");
  const sel = h("select", { class: "select", "aria-label": "Sort albums" },
    ...[["artist", "Artist"], ["title", "Title"], ["year", "Year"], ["recent", "Recently added"]].map(([v, l]) => h("option", { value: v, selected: v === sort }, l)));
  const grid = h("div", { class: "grid" });
  const count = h("span", { class: "muted" });
  const src = sourceFilter("albums", albums, () => draw());
  const draw = () => {
    const by = sel.value;
    store.set("hearth.albumSort", by);
    const list = albums.filter(src.keep);
    const cmp = (a, b) => a.localeCompare(b, undefined, { sensitivity: "base" });
    if (by === "title") list.sort((a, b) => cmp(a.title, b.title));
    else if (by === "year") list.sort((a, b) => (b.year || 0) - (a.year || 0) || cmp(a.artist, b.artist));
    // newest first: Spotify by when it was saved, your own by when it was scanned
    else if (by === "recent") list.sort((a, b) => (b.saved ? 1 : 0) - (a.saved ? 1 : 0) || (b.added_at || 0) - (a.added_at || 0) || (a.service ? 1e12 : b.id) - (b.service ? 1e12 : a.id));
    else list.sort((a, b) => cmp(a.artist, b.artist) || (a.year || 0) - (b.year || 0) || cmp(a.title, b.title));
    count.textContent = `${list.length}`;
    grid.replaceChildren(...list.map((e) => mergedAlbumCard(e, src.get())));
    if (!list.length) grid.replaceChildren(h("div", { class: "empty" }, "No albums from this source."));
  };
  sel.addEventListener("change", draw);
  draw();
  // the album suggestions are for people who are logged in; plugins' rows (mixes, smart
  // playlists) show for everyone who may use those plugins
  const forYou = h("div", { class: "for-you" });
  show(forYou, h("div", { class: "view-head" }, h("h1", {}, "Albums"), count, h("span", { class: "spacer" }), src.el, gridSizeControl(), sel), grid);
  fillForYou(forYou);
}

/// "For you" above the albums: recently played, played a lot but not lately, more like your
/// favourites, new from artists you like (people who are logged in), then the rows plugins add
/// (`[backend] foryou`: mixes, smart playlists …) and the `foryou.rows` slot. Empty rows are left
/// out; nothing at all shows no heading.
async function fillForYou(box) {
  const [r, pr] = await Promise.all([meUser() ? api("/foryou").catch(() => null) : null, api("/foryou/plugins").catch(() => null)]);
  if (!box.isConnected) return;
  const row = (key, title, list, sub) => list?.length ? h("section", { class: "fy-row", "data-row": key },
    h("div", { class: "section-title" }, title),
    h("div", { class: "fy-cards" }, list.map((a) => {
      const card = albumCard(a);
      if (sub) card.append(h("div", { class: "small muted ellipsis fy-why" }, sub(a)));
      return card;
    }))) : null;
  const rows = r ? [
    row("recent", "Recently played", r.recent),
    row("lately", "Played a lot, not lately", r.lately),
    row("like", "More like your favourites", r.like, (a) => `Like ${a.like}`),
    row("new", "New from artists you like", r.new),
  ] : [];
  for (const pRow of pr?.rows || []) rows.push(pluginForYouRow(pRow));
  const extra = Plugins.slot("foryou.rows", {});
  const shown = rows.filter(Boolean);
  if (extra.length) shown.push(h("section", { class: "fy-row fy-plugin-extra" }, extra));
  fillWith(box, ...(shown.length ? [h("h1", { class: "fy-title" }, "For you"), ...shown] : []));
}

/// A row a plugin adds to "For you": cards with a mosaic of up to four covers, the title, a
/// line under it, and Play / Shuffle / Keep as playlist. Playing goes through
/// `/api/foryou/plugins/<plugin>/<item>/play` (the queue changes with your own rights).
function pluginForYouRow(row) {
  const items = row.items || [];
  if (!items.length) return null;
  const play = async (it, shuffle) => {
    const z = needZone();
    if (!z || !(await awayOk(z))) return;
    await attempt(() => api(`/foryou/plugins/${encodeURIComponent(row.plugin)}/${encodeURIComponent(it.id)}/play`, { method: "POST", body: { zone: z.id, shuffle } }), `${it.title} plays in ${zoneLabel(z)}`);
  };
  const keep = async (it) => {
    const name = window.prompt("Keep as playlist: its name", `${it.title} (${new Date().toLocaleDateString()})`);
    if (!name) return;
    await attempt(async () => {
      const t = await api(`/foryou/plugins/${encodeURIComponent(row.plugin)}/${encodeURIComponent(it.id)}/tracks`);
      const ids = (t.tracks || []).filter((x) => Number.isInteger(x));
      if (!ids.length) throw new Error("nothing to keep yet");
      const pl = await api("/playlists", { method: "POST", body: { name } });
      await api(`/playlists/${pl.id}/tracks`, { method: "POST", body: { track_ids: ids } });
    }, `Kept as the playlist “${name}”`);
  };
  const mosaic = (covers, title) => {
    const ids = (covers || []).filter((x) => Number.isInteger(x)).slice(0, 4);
    if (ids.length < 4) return h("div", { class: "fy-mosaic one" }, art(ids[0] ?? 0, title));
    return h("div", { class: "fy-mosaic" }, ids.map((id) => art(id, title)));
  };
  return h("section", { class: "fy-row fy-plugin-row", "data-row": `${row.plugin}:${row.id}`, "data-plugin": row.plugin },
    h("div", { class: "section-title" }, row.title),
    h("div", { class: "fy-cards" }, items.map((it) => h("div", { class: "card fy-plugin-card", "data-item": it.id, "data-kind": it.kind || "" },
      h("div", { class: "fy-cover", onclick: () => play(it, false), title: `Play ${it.title}` }, mosaic(it.covers, it.title),
        h("button", { class: "play-fab", title: `Play ${it.title}`, onclick: (e) => { e.stopPropagation(); play(it, false); } }, icon("play"))),
      h("div", { class: "card-title ellipsis" }, it.title),
      it.subtitle ? h("div", { class: "card-sub small muted ellipsis" }, it.subtitle) : null,
      h("div", { class: "fy-actions" },
        it.kind === "radio" ? null : h("button", { class: "icon-btn sm", "data-action": "shuffle", title: "Shuffle", onclick: () => play(it, true) }, icon("shuffle")),
        it.kind === "radio" || !meUser() && ME.mode === "users" ? null : h("button", { class: "icon-btn sm", "data-action": "keep", title: "Keep as playlist", onclick: () => keep(it) }, icon("plus")))))));
}

// ---------- album ----------
/** The blurred cover behind the album header (shown by the "hero" header style). */
function headBg(url, title) {
  const hue = hashHue(title || "");
  return h("div", { class: "head-bg", "aria-hidden": "true",
    style: { backgroundImage: `${url ? `url("${url.replace(/["\\]/g, "")}"), ` : ""}linear-gradient(135deg, hsl(${hue} 45% 38%), hsl(${(hue + 40) % 360} 50% 22%))` } });
}
/// The header of album, playlist and tag pages. On phones it is one column (cover, then the
/// information, then the tracks; app.css), and the details collapse: title, artist and the
/// actions stay, the facts, tags and notes go under a "Details" toggle (closed by default,
/// remembered per device). Buttons get their label in a span, so phones can show them as
/// icons only. Larger screens show everything as before.
function pageHead(head) {
  const meta = head.querySelector(".album-meta");
  if (!meta) return head;
  for (const b of meta.querySelectorAll(".actions .btn")) {
    for (const n of [...b.childNodes]) {
      if (n.nodeType === 3 && n.textContent.trim()) {
        const label = n.textContent.trim();
        n.replaceWith(h("span", { class: "btn-label" }, label));
        if (!b.title) b.title = label;
      }
    }
  }
  const stays = (el) => el.tagName === "H1" || ["kicker", "by", "actions"].some((c) => el.classList.contains(c));
  const actions = meta.querySelector(".actions");
  // what comes before the actions and what after keep their places on larger screens
  const id = ++pageHeadId;
  const before = h("div", { class: "album-more", id: `head-more-${id}a` });
  const after = h("div", { class: "album-more", id: `head-more-${id}b` });
  let past = false;
  for (const el of [...meta.children]) {
    if (el === actions) past = true;
    else if (!stays(el)) (past ? after : before).append(el);
  }
  if (!before.childElementCount && !after.childElementCount) return head;
  const open = store.get("hearth.headDetails") === "open";
  head.classList.toggle("info-open", open);
  const btn = h("button", { class: "head-more-btn", type: "button", "aria-controls": `${before.id} ${after.id}`, "aria-expanded": String(open), onclick: () => {
    const now = !head.classList.contains("info-open");
    head.classList.toggle("info-open", now);
    btn.setAttribute("aria-expanded", String(now));
    store.set("hearth.headDetails", now ? "open" : "closed");
  } }, h("span", {}, "Details"), icon("chevron"));
  meta.insertBefore(btn, actions);
  if (before.childElementCount) meta.insertBefore(before, actions);
  if (after.childElementCount) meta.append(after);
  return head;
}
let pageHeadId = 0;

async function renderStreamingAlbum(svc, id, token) {
  const { album, tracks, linked } = await api(`/services/${svc}/albums/${encodeURIComponent(id)}`);
  if (stale(token)) return;
  const totalMs = tracks.reduce((a, t) => a + t.duration_ms, 0);
  const multiDisc = new Set(tracks.map((t) => t.disc_no || 1)).size > 1;
  const tbody = h("tbody");
  let lastDisc = null;
  tracks.forEach((t, i) => {
    if (multiDisc && (t.disc_no || 1) !== lastDisc) {
      lastDisc = t.disc_no || 1;
      tbody.append(h("tr", { class: "disc-row" }, h("td", { colspan: 3 }, `Disc ${lastDisc}`)));
    }
    if (svc === "spotify") {
      // like a library album's rows: heart, playlist, details, play next, queue, select
      tbody.append(spotifyRow(spTrack(t, album), i, (n) => playService(svc, "album", album.id, n), { number: t.track_no ?? i + 1, showAlbum: false }));
      return;
    }
    tbody.append(h("tr", { tabindex: 0, onclick: () => playService(svc, "album", album.id, i), onkeydown: (e) => { if (e.key === "Enter") playService(svc, "album", album.id, i); } },
      h("td", { class: "num" }, t.track_no ?? i + 1),
      h("td", {}, h("div", { class: "title" }, t.title), t.artist !== album.artist ? h("div", { class: "sub" }, t.artist) : null),
      h("td", { class: "dur" }, fmtTime(t.duration_ms))));
  });
  const linkBtn = h("button", { class: "btn", "data-need": "library" }, icon(linked ? "check" : "plus"), linked ? "In your library" : "Add to library");
  linkBtn.addEventListener("click", async () => {
    await toggleLinkAlbum(svc, album.id, album.title);
    const on = isLinkedAlbum(svc, album.id);
    linkBtn.replaceChildren(icon(on ? "check" : "plus"), on ? "In your library" : "Add to library");
  });
  const z = currentZone();
  show(
    pageHead(h("div", { class: "album-head" },
      headBg(album.cover, album.title),
      (() => { const c = urlArt(album.cover, album.title); c.append(srcBadge(svc)); return c; })(),
      h("div", { class: "album-meta" },
        h("div", { class: "kicker" }, `${album.kind || "Album"}`, srcPill(svc)),
        h("h1", {}, album.title),
        h("div", { class: "by" }, album.artist_id ? h("a", { href: `#/artist/${svc}:${encodeURIComponent(album.artist_id)}` }, album.artist) : album.artist),
        h("div", { class: "facts" }, [album.year, `${tracks.length} tracks`, totalMs ? fmtLong(totalMs) : null, `streams from ${SERVICE_NAME[svc]}`].filter(Boolean).join(" · ")),
        (() => { const box = h("div", { class: "album-source-box" }); albumSourceSwitch(album.artist, album.title, `${svc}:${album.id}`).then((el) => el && box.replaceChildren(el)).catch(() => {}); return box; })(),
        h("div", { class: "actions" },
          svc === "spotify" ? spotifyActions("album", album.id) : h("button", { class: "btn primary", onclick: () => playService(svc, "album", album.id) }, icon("play"), "Play"),
          linkBtn),
        svc === "spotify" ? h("div", { class: "small muted", style: { marginTop: "10px" } },
          "Plays in Hearth's queue, mixed with your own music, through a Spotify device (Settings → Streaming and radio → Spotify).")
          : z && !z.streaming ? h("div", { class: "small muted", style: { marginTop: "10px" } },
            `${SERVICE_NAME[svc]} plays on Sonos speakers using the account linked in the Sonos app. The current zone (${z.name}) can't play it.`) : null))),
    h("table", { class: "tracks" }, tbody));
}

async function renderAlbum(id, token) {
  if (id.includes(":")) {
    const [svc, ...rest] = id.split(":");
    return renderStreamingAlbum(svc, rest.join(":"), token);
  }
  const [{ album, tracks, online_art, cover, edits = {}, eq: albumEq = [], track_eq: trackEq = [], origin }] = await Promise.all([api(`/albums/${encodeURIComponent(id)}`), S.favsLoaded ? null : loadFavs().then(() => { S.favsLoaded = true; })]);
  if (cover?.v) coverV.set(album.id, cover.v);
  if (stale(token)) return;
  const totalMs = tracks.reduce((a, t) => a + t.duration_ms, 0);
  const rates = [...new Set(tracks.map((t) => t.sample_rate && `${t.bit_depth ? t.bit_depth + "-bit / " : ""}${fmtRate(t.sample_rate)}`).filter(Boolean))];
  const codecName = (c) => ({ Flac: "FLAC", Mpeg: "MP3", Mp4: "AAC/ALAC", Aac: "AAC", Vorbis: "Vorbis", Opus: "Opus", Wav: "WAV", Aiff: "AIFF", WavPack: "WavPack", Ape: "APE" })[c] || c;
  const codecs = [...new Set(tracks.map((t) => t.codec && codecName(t.codec)).filter(Boolean))];
  const multiDisc = new Set(tracks.map((t) => t.disc_no || 1)).size > 1;
  const variousArtists = tracks.some((t) => t.artist !== album.artist);

  let albumTagList = [];
  const refreshTags = () => api(`/tags/of/album/${album.id}`).then((r) => { albumTagList = r.tags; fillTrackTags(r, albumTagList); }).catch(() => {});
  const albumTags = tagLine("album", album.id, (r) => { albumTagList = r.tags; if (r.tracks) fillTrackTags(r, albumTagList); else refreshTags(); });

  const tbody = h("tbody");
  const cols = layoutVisible("tracks");
  let lastDisc = null;
  tracks.forEach((t, i) => {
    if (multiDisc && (t.disc_no || 1) !== lastDisc) {
      lastDisc = t.disc_no || 1;
      tbody.append(h("tr", { class: "disc-row" }, h("td", { colspan: 4 }, `Disc ${lastDisc}`)));
    }
    tbody.append(h("tr", { "data-track": t.id, tabindex: 0, onclick: () => playAlbum(album.id, i),
      onkeydown: (e) => { if (e.key === "Enter") playAlbum(album.id, i); } },
    h("td", { class: "num", hidden: !cols.has("num") }, selBox(t.id), h("span", { class: "n" }, t.track_no ?? i + 1)),
    h("td", {}, h("div", { class: "title" }, t.title,
      edits[t.id] ? h("span", { class: "me-mark", title: `Edited in Hearth: ${edits[t.id].map((f) => META_LABEL[f] || f).join(", ")}` }, icon("pencil")) : null,
      trackEq.includes(t.id) ? h("span", { class: "me-mark eq-mark", title: "Has its own EQ" }, icon("eq")) : null,
      cols.has("quality") && t.sample_rate ? h("span", { class: "tq" }, `${t.bit_depth ? `${t.bit_depth}/` : ""}${fmtRate(t.sample_rate).replace(/ kHz$/, "")}`) : null,
      h("span", { class: "ttags", hidden: !cols.has("tags") })),
    variousArtists || cols.has("artist") ? h("div", { class: "sub" }, t.artist) : null),
    rowActions({ track: t },
      favButton("track", t.id),
      trackTagButton(t, () => refreshTags()),
      h("button", { class: "icon-btn sm", "data-need": "add", title: "Add to playlist", onclick: (e) => { e.stopPropagation(); playlistPicker(e.currentTarget, { track_ids: [t.id] }); } }, icon("list")),
      h("button", { class: "icon-btn sm", title: "Track details", onclick: (e) => { e.stopPropagation(); openTrackDetail(t.id); } }, icon("info")),
      editInfoButton(t),
      mayEqItems() ? eqTrackButton(t) : null,
      selectButton(t),
      h("button", { class: "icon-btn sm", title: "Play next", onclick: (e) => { e.stopPropagation(); playNext({ track_ids: [t.id] }); } }, icon("next-up")),
      h("button", { class: "icon-btn sm", title: "Add to queue", onclick: (e) => { e.stopPropagation(); addToQueue({ track_ids: [t.id] }); } }, icon("plus"))),
    h("td", { class: "dur", hidden: !cols.has("dur") }, fmtTime(t.duration_ms))));
  });

  show(
    pageHead(h("div", { class: "album-head" },
      headBg(artMissing.has(`album:${album.id}`) ? null : albumArtUrl(album.id), album.title),
      (() => {
        const a = art(album.id, album.title, "clickable"); a.title = "Album details"; a.addEventListener("click", () => openAlbumDetail(album.id));
        a.append(h("button", { class: "cover-change", "data-need": "metadata", title: "Change cover…", "aria-label": "Change cover", onclick: (e) => { e.stopPropagation(); coverModal(album, cover, render); } }, icon("pencil")));
        return a;
      })(),
      h("div", { class: "album-meta" },
        h("div", { class: "kicker" }, "Album"),
        h("h1", {}, album.title),
        h("div", { class: "by" }, h("a", { href: `#/artist/${album.artist_id}` }, album.artist)),
        h("div", { class: "facts" }, [album.year, `${tracks.length} tracks`, fmtLong(totalMs), ...codecs, ...rates].filter(Boolean).join(" · ")),
        (() => { const box = h("div", { class: "album-source-box" }); albumSourceSwitch(album.artist, album.title, "mine").then((el) => el && box.replaceChildren(el)).catch(() => {}); return box; })(),
        origin ? h("div", { class: "small muted album-origin", "data-origin": origin.kind, title: originTitle(origin) }, icon(ORIGIN_ICON[origin.kind] || "album"), originText(origin),
          origin.mixed?.length ? ` (${origin.mixed.map(([k, n]) => `${n} ${ORIGIN_SHORT[k] || k}`).join(", ")})` : "") : null,
        albumTags,
        h("div", { class: "actions" },
          h("button", { class: "btn primary", onclick: () => playAlbum(album.id) }, icon("play"), "Play"),
          h("button", { class: "btn", onclick: () => playNext({ album_id: album.id }) }, icon("next-up"), "Play next"),
          h("button", { class: "btn", onclick: () => addToQueue({ album_id: album.id }) }, icon("plus"), "Add to queue"),
          h("button", { class: "btn ghost", "data-need": "add", onclick: (e) => playlistPicker(e.currentTarget, { album_id: album.id }) }, icon("list"), "Add to playlist"),
          favButton("album", album.id, true),
          h("button", { class: "btn ghost", onclick: () => openAlbumDetail(album.id) }, icon("info"), "Details"),
          h("button", { class: "btn ghost album-edit-btn", "data-need": "metadata", title: "Edit album info", onclick: () => albumEditModal(album, tracks, edits) }, icon("pencil"), "Edit"),
          mayEqItems() ? h("button", { class: "btn ghost album-eq-btn", title: "EQ for this album…", onclick: () => eqAssignModal({ kind: "album", id: album.id, title: album.title }) }, icon("eq"), "EQ") : null,
          phoneActions("album", album.id, { albums: [album.id] }),
          Plugins.slot("album.actions", { album, tracks })),
        albumEq.length ? h("div", { class: "eq-assign-chips" }, albumEq.map((a) => h("button", { class: "eq-item-chip", "data-output": a.output_id,
          title: `${a.mode === "replace" ? "Instead of" : "Added to"} the speaker's own EQ`, onclick: () => eqAssignModal({ kind: "album", id: album.id, title: album.title }) },
          icon("eq"), `EQ on ${outputName(a.output_id)}: ${a.owner ? `your ${a.label}` : a.label}`))) : null,
        Object.keys(edits).length ? h("div", { class: "small muted edits-note", style: { marginTop: "10px" } },
          `${plural(Object.keys(edits).length, "track")} edited in Hearth (your files are unchanged). `,
          h("a", { href: "#", "data-need": "metadata", style: { color: "var(--accent)" }, onclick: (e) => { e.preventDefault(); writeFilesModal(tracks.map((t) => t.id), album.id); } }, "Write to files…")) : null,
        cover?.custom
          ? h("div", { class: "small muted cover-note", style: { marginTop: "10px" } }, `Your own cover${COVER_FROM[cover.source] ? ` (from ${COVER_FROM[cover.source]})` : ""}. `,
            h("a", { href: "#", style: { color: "var(--accent)" }, onclick: (e) => { e.preventDefault(); coverModal(album, cover, render); } }, "Change"), " · ",
            h("a", { href: "#", style: { color: "var(--accent)" }, onclick: (e) => { e.preventDefault(); restoreCover(album.id); } }, "Restore original"), " · ",
            h("a", { href: "#", "data-need": "metadata", style: { color: "var(--accent)" }, onclick: (e) => { e.preventDefault(); writeFilesModal(tracks.map((t) => t.id), album.id); } }, "Write to files…"))
          : online_art
          ? h("div", { class: "small muted", style: { marginTop: "10px" } }, "Cover from the Cover Art Archive. ",
            h("a", { href: "#", style: { color: "var(--accent)" }, onclick: (e) => {
              e.preventDefault();
              if (!window.confirm("Remove this cover? Hearth won't download one for this album again.")) return;
              attempt(() => api(`/albums/${album.id}/art`, { method: "DELETE" }), "Cover removed").then(() => {
                artMissing.add(`album:${album.id}`);
                for (const img of document.querySelectorAll(`.art[data-art="album:${album.id}"] img`)) img.remove();
                render();
              });
            } }, "Wrong cover? Remove"))
          : null))),
    h("table", { class: "tracks" }, tbody),
  );
  markPlayingTracks();
}
function markPlayingTracks() {
  const z = currentZone();
  const playingId = z?.now_playing?.track_id;
  for (const tr of view().querySelectorAll("tr[data-track]")) tr.classList.toggle("playing", +tr.dataset.track === playingId);
  // Spotify: the queue's entry (its uri), or what a Spotify device plays for the zone
  const spUri = z?.now_playing?.uri || z?.spotify?.track_uri || null;
  for (const tr of view().querySelectorAll("tr[data-sp]")) tr.classList.toggle("playing", !!spUri && tr.dataset.sp === spUri);
}

// ---------- artists ----------
async function renderArtists(_arg, token) {
  const [local, linked, sp] = await Promise.all([api("/artists"), loadLinked(), loadSpotifySaved()]);
  if (stale(token)) return;
  // followed on Spotify: an artist you also have becomes one entry with both sources
  const key = (n) => n.toLowerCase().replace(/^the\s+/, "").trim();
  const mine = new Map(local.map((a) => [key(a.name), { ...a, sources: ["mine"] }]));
  const streaming = [];
  const seen = new Set();
  for (const a of [...sp.artists, ...linked.artists]) {
    const id = `${a.service}:${a.id}`;
    if (seen.has(id)) continue;
    seen.add(id);
    const own = a.service === "spotify" && mine.get(key(a.name));
    if (own) { own.sources = [...new Set([...own.sources, "spotify"])]; own.spotify = own.spotify || a.id; continue; }
    streaming.push({ ...a, linkedService: a.service, sources: [a.service] });
  }
  const all = [...mine.values(), ...streaming]
    .sort((x, y) => x.name.replace(/^the\s+/i, "").localeCompare(y.name.replace(/^the\s+/i, ""), undefined, { sensitivity: "base" }));
  const list = h("div", { class: "artist-list" });
  const count = h("span", { class: "muted" });
  const src = sourceFilter("artists", all, () => draw());
  const draw = () => {
  const artists = all.filter(src.keep);
  count.textContent = `${artists.length}`;
  list.replaceChildren();
  let letter = null;
  for (const a of artists) {
    const first = [...a.name.replace(/^the\s+/i, "")][0]?.toUpperCase() || "#";
    const l = /\p{L}/u.test(first) ? first : "#";
    if (l !== letter) { letter = l; list.append(h("div", { class: "letter" }, l)); }
    if (a.linkedService) {
      list.append(h("a", { class: "artist-item", href: `#/artist/${a.service}:${encodeURIComponent(a.id)}` },
        urlArt(a.image, a.name, "round"),
        h("div", { style: { minWidth: 0 } }, h("div", { class: "ellipsis", style: { fontWeight: 600 } }, a.name),
          h("div", { class: "small muted" }, srcPill(a.service, { marginLeft: 0 })))));
      continue;
    }
    list.append(h("a", { class: "artist-item", href: `#/artist/${a.id}` },
      artistArt(a.id, a.name),
      h("div", { style: { minWidth: 0 } }, h("div", { class: "ellipsis", style: { fontWeight: 600 } }, a.name),
        h("div", { class: "small muted" }, `${a.album_count} album${a.album_count === 1 ? "" : "s"}`, a.spotify ? srcPill("spotify") : null))));
  }
  if (!artists.length) list.replaceChildren(h("div", { class: "empty" }, all.length ? "No artists from this source." : "No artists yet."));
  };
  draw();
  show(h("div", { class: "view-head" }, h("h1", {}, "Artists"), count, h("span", { class: "spacer" }), src.el), list);
}

async function renderStreamingArtist(svc, id, token) {
  const [{ artist, albums, linked }] = await Promise.all([api(`/services/${svc}/artists/${encodeURIComponent(id)}`), loadLinked()]);
  if (stale(token)) return;
  const linkBtn = h("button", { class: "btn", "data-need": "library" }, icon(linked ? "check" : "plus"), linked ? "In your library" : "Add artist to library");
  linkBtn.addEventListener("click", async () => {
    await toggleLinkArtist(svc, artist.id, artist.name);
    const on = isLinkedArtist(svc, artist.id);
    linkBtn.replaceChildren(icon(on ? "check" : "plus"), on ? "In your library" : "Add artist to library");
  });
  const groups = [["album", "Albums"], ["ep", "EPs"], ["single", "Singles"], ["compilation", "Compilations"]];
  const sections = groups.map(([kind, label]) => {
    const list = albums.filter((a) => (a.kind || "album") === kind);
    return list.length ? [h("div", { class: "section-title" }, label), h("div", { class: "grid" }, list.map(albumCard))] : null;
  });
  show(
    h("div", { class: "artist-hero" },
      urlArt(artist.image, artist.name, "round"),
      h("div", { style: { minWidth: 0 } },
        h("div", { class: "kicker muted small", style: { textTransform: "uppercase", letterSpacing: "1px", fontWeight: 700 } }, "Artist", srcPill(svc)),
        h("h1", {}, artist.name),
        h("div", { class: "muted" }, `${albums.length} releases on ${SERVICE_NAME[svc]}`),
        h("div", { class: "actions", style: { marginTop: "14px" } }, linkBtn))),
    sections,
    albums.length ? null : h("div", { class: "empty" }, "No releases available in your country."));
}

async function renderArtist(id, token) {
  if (id.includes(":")) {
    const [svc, ...rest] = id.split(":");
    return renderStreamingArtist(svc, rest.join(":"), token);
  }
  const albums = await api(`/albums?artist_id=${encodeURIComponent(id)}`);
  if (stale(token)) return;
  if (!albums.length) return renderGuestArtist(id, token);
  const name = albums[0].artist;
  const total = albums.reduce((a, x) => a + x.track_count, 0);
  const appearsOn = h("div", {});
  api(`/artists/${encodeURIComponent(id)}/appearances`).then((list) => {
    if (list.length) appearsOn.replaceChildren(h("div", { class: "section-title" }, "Appears on"), h("div", { class: "grid" }, list.map(albumCard)));
  }).catch(() => {});
  // the same artist on Spotify: your saved albums of theirs here, the rest on their Spotify page
  const onSpotify = h("div", { class: "artist-spotify" });
  loadSpotifySaved().then((sp) => {
    const same = (n) => n.toLowerCase().replace(/^the\s+/, "").trim() === name.toLowerCase().replace(/^the\s+/, "").trim();
    const followed = sp.artists.find((a) => same(a.name));
    const mine = new Set(albums.map((a) => albumKey(a.artist, a.title)));
    // your own copy is above already: only the Spotify albums you don't have yourself
    const saved = sp.albums.filter((a) => same(a.artist) && !mine.has(albumKey(a.artist, a.title))).map((a) => ({ ...a, saved: true }));
    if (!followed && !saved.length) return;
    const spId = followed?.id || saved[0]?.artist_id;
    onSpotify.replaceChildren(h("div", { class: "section-title" }, "On Spotify", srcPill("spotify"),
      spId ? h("a", { class: "btn ghost small", style: { marginLeft: "10px" }, href: `#/artist/spotify:${encodeURIComponent(spId)}` }, "All their releases") : null),
      saved.length ? h("div", { class: "grid" }, saved.map(albumCard)) : null);
  }).catch(() => {});
  show(
    h("div", { class: "artist-hero" },
      (() => {
        const a = artistArt(albums[0].artist_id, name, "clickable");
        a.title = "About the artist";
        a.addEventListener("click", () => openArtistDetail(albums[0].artist_id, name));
        a.append(h("button", { class: "cover-change", "data-need": "metadata", title: "Change picture…", "aria-label": "Change picture", onclick: (e) => { e.stopPropagation(); artistPictureModal(albums[0].artist_id, name); } }, icon("pencil")));
        return a;
      })(),
      h("div", { style: { minWidth: 0 } },
        h("div", { class: "kicker muted small", style: { textTransform: "uppercase", letterSpacing: "1px", fontWeight: 700 } }, "Artist"),
        h("h1", {}, name),
        h("div", { class: "muted" }, `${albums.length} album${albums.length === 1 ? "" : "s"} · ${total} tracks`),
        h("div", { class: "actions", style: { marginTop: "14px" } },
          h("button", { class: "btn primary", onclick: () => {
            const latest = albums.reduce((best, a) => ((a.year || 0) >= (best.year || 0) ? a : best), albums[0]);
            queue({ album_id: latest.id, mode: "replace" });
          } }, icon("play"), "Play latest album"),
          h("button", { class: "btn ghost", onclick: () => openArtistDetail(albums[0].artist_id, name) }, icon("info"), "About & news"),
          Plugins.slot("artist.actions", { artist: { id: albums[0].artist_id, name }, albums }),
          favButton("artist", albums[0].artist_id, true),
        ))),
    h("div", { class: "section-title" }, "Albums"),
    h("div", { class: "grid" }, albums.map(albumCard)),
    onSpotify,
    appearsOn,
  );
}

/// An artist without albums of their own: their songs on compilations, soundtracks and other
/// people's albums, and those albums.
async function renderGuestArtist(id, token) {
  const a = await api(`/artists/${encodeURIComponent(id)}`).catch(() => null);
  const appears = a ? await api(`/artists/${encodeURIComponent(id)}/appearances`).catch(() => []) : [];
  if (stale(token)) return;
  if (!a) return show(h("div", { class: "empty" }, h("h2", {}, "Artist not found")));
  await loadFavs();
  const tracks = a.tracks || [];
  const ids = tracks.map((t) => t.id);
  const picture = artistArt(a.id, a.name, "clickable");
  picture.title = "About the artist";
  picture.addEventListener("click", () => openArtistDetail(a.id, a.name));
  picture.append(h("button", { class: "cover-change", "data-need": "metadata", title: "Change picture…", "aria-label": "Change picture", onclick: (e) => { e.stopPropagation(); artistPictureModal(a.id, a.name); } }, icon("pencil")));
  show(
    h("div", { class: "artist-hero guest-artist" }, picture,
      h("div", { style: { minWidth: 0 } },
        h("div", { class: "kicker muted small", style: { textTransform: "uppercase", letterSpacing: "1px", fontWeight: 700 } }, "Artist"),
        h("h1", {}, a.name),
        h("div", { class: "muted" }, `${tracks.length} song${tracks.length === 1 ? "" : "s"} on ${appears.length} album${appears.length === 1 ? "" : "s"} by others`),
        h("div", { class: "actions", style: { marginTop: "14px" } },
          h("button", { class: "btn primary", disabled: !ids.length, onclick: () => queue({ track_ids: ids, mode: "replace" }) }, icon("play"), "Play"),
          h("button", { class: "btn ghost", onclick: () => openArtistDetail(a.id, a.name) }, icon("info"), "About & news"),
          favButton("artist", a.id, true)))),
    tracks.length ? h("div", { class: "section-title" }, "Songs") : null,
    tracks.length ? h("table", { class: "tracks" }, h("tbody", {}, tracks.map((t, i) => trackRow(t, i, () => queue({ track_ids: ids, mode: "replace", start: i }), { number: i + 1, showAlbum: true })))) : null,
    appears.length ? h("div", { class: "section-title" }, "Appears on") : null,
    appears.length ? h("div", { class: "grid" }, appears.map(albumCard)) : null);
  markPlayingTracks();
}

// ---------- search ----------
// ---------- search (with advanced query builder) ----------
const QF_TEXT = [["", "Any text"], ["title", "Title"], ["artist", "Artist"], ["album", "Album"], ["path", "File path"], ["playlist", "In playlist"]];
const QF_NUM = [["year", "Year"], ["rate", "Sample rate"], ["bits", "Bit depth"], ["duration", "Duration"]];
const QF_ENUM = { format: ["Format", ["flac", "alac", "aac", "mp3", "ogg", "opus", "wav", "aiff", "wavpack", "ape"]], is: ["Is", ["fav", "hires", "lossless", "lossy", "tagged", "untagged"]] };
const QF_ALIAS = { t: "title", name: "title", song: "title", a: "artist", by: "artist", al: "album", tags: "tag", y: "year", date: "year", codec: "format", type: "format",
  samplerate: "rate", sr: "rate", khz: "rate", bitdepth: "bits", depth: "bits", length: "duration", len: "duration", time: "duration", has: "is", pl: "playlist", file: "path", folder: "path" };
const QF_NUM_HINT = { year: "1999", rate: "96k", bits: "24", duration: "5m" };
const normField = (s) => s.toLowerCase().replace(/[^\p{L}\p{N}]/gu, "");

/// Field kinds for the builder: text, tag (with category id), number, enum.
function qfKind(field) {
  if (QF_TEXT.some(([f]) => f === field)) return "text";
  if (QF_NUM.some(([f]) => f === field)) return "num";
  if (QF_ENUM[field]) return "enum";
  return "tag";
}
function qfFields() {
  return [...QF_TEXT, ["tag", "Tag (any category)"], ...(catsCache || []).map((c) => [normField(c.name), `Tag: ${c.name}`]), ...QF_NUM,
    ...Object.entries(QF_ENUM).map(([f, [l]]) => [f, l])];
}
const qfOps = (kind) => kind === "num" ? [["eq", "="], ["gt", ">"], ["ge", "≥"], ["lt", "<"], ["le", "≤"], ["range", "between"]]
  : kind === "text" ? [["contains", "contains"], ["eq", "is exactly"]]
  : kind === "tag" ? [["eq", "is"], ["contains", "contains"]] : [["eq", "is"]];

/// Quote a value for the query text when needed.
const qQuote = (v) => (/[\s()"]/.test(v) || v === "" || /^(AND|OR|NOT)$/.test(v) || /^[-!]/.test(v)) ? `"${v.replace(/["\\]/g, "\\$&")}"` : v;

/// One builder row → query text.
function rowText(r) {
  const kind = qfKind(r.field);
  let v = r.value.trim();
  if (!v && !(r.op === "range" && (r.value2 || "").trim())) return "";
  let s;
  if (kind === "num") {
    const sym = { eq: "", gt: ">", ge: ">=", lt: "<", le: "<=" }[r.op];
    s = r.op === "range" ? `${r.field}:${v}..${(r.value2 || "").trim()}` : `${r.field}:${sym}${qQuote(v)}`;
  } else if (kind === "tag") {
    s = `${r.field}:${qQuote(r.op === "contains" ? "~" + v : v)}`;
  } else if (kind === "enum") {
    s = `${r.field}:${v}`;
  } else if (r.field === "") {
    s = r.op === "eq" ? qQuote(v) : (/\s/.test(v) ? qQuote(v) : (/^(AND|OR|NOT)$/.test(v) || /^[-!(]/.test(v) ? qQuote(v) : v));
  } else {
    s = `${r.field}:${r.op === "eq" ? "=" : ""}${qQuote(v)}`;
  }
  return (r.not ? "-" : "") + s;
}
const builderText = (b) => b.rows.map(rowText).filter(Boolean).join(b.any ? " OR " : " ");

/// Query AST (from the server) → builder rows, if it's a flat list of (negated) conditions.
function astToBuilder(ast) {
  if (!ast) return { any: false, rows: [] };
  const cond = (n, not) => {
    const c = n.cond;
    let field = QF_ALIAS[c.field] || c.field;
    if (qfKind(field) === "tag" && field !== "tag") {
      const cat = (catsCache || []).find((k) => normField(k.name) === normField(field));
      if (!cat) return null;
      field = normField(cat.name);
    }
    const kind = qfKind(field);
    let op = c.op, value = c.value, value2 = "";
    if (kind === "tag") { op = value.startsWith("~") ? "contains" : "eq"; value = value.replace(/^~/, ""); }
    else if (kind === "num") { if (op === "contains") op = "eq"; if (op === "range") [value, value2] = value.split(".."); }
    else if (kind === "enum") op = "eq";
    return { field, op, value, value2, not };
  };
  const item = (n) => n.cond ? cond(n, false) : n.not?.cond ? cond(n.not, true) : null;
  const list = ast.and || ast.or || [ast];
  const rows = list.map(item);
  if (rows.some((r) => !r)) return null;
  return { any: !!ast.or, rows };
}

function queryBuilder(q, ast, onChange) {
  const box = h("div", { class: "qb" });
  let b = q ? astToBuilder(ast) : { any: false, rows: [] };
  if (!b) {
    box.append(h("div", { class: "small muted qb-note" }, "This search uses nested groups; edit it in the search box above. ", h("a", { href: "#", onclick: (e) => { e.preventDefault(); onChange(""); } }, "Start over")));
    return box;
  }
  if (!b.rows.length) b.rows.push({ field: "", op: "contains", value: "", value2: "", not: false });
  const commit = () => onChange(builderText(b));
  const tagList = h("datalist", { id: "qb-tags" });
  const fillTags = (field) => {
    const cat = (catsCache || []).find((c) => normField(c.name) === field);
    tagList.replaceChildren(...(tagsCache || []).filter((t) => field === "tag" || t.category_id === cat?.id).map((t) => h("option", { value: t.name })));
  };
  const rowEl = (r, i) => {
    const kind = qfKind(r.field);
    const field = h("select", { class: "select small", "aria-label": "Field" }, qfFields().map(([f, l]) => h("option", { value: f, selected: f === r.field }, l)));
    field.addEventListener("change", () => {
      r.field = field.value;
      const k = qfKind(r.field);
      r.op = qfOps(k)[0][0];
      if (k === "enum") r.value = QF_ENUM[r.field][1][0];
      else if (k !== kind) r.value = "";
      if (r.value) commit(); else paint();
    });
    const op = h("select", { class: "select small", "aria-label": "Comparison" }, qfOps(kind).map(([o, l]) => h("option", { value: o, selected: o === r.op }, l)));
    op.addEventListener("change", () => { r.op = op.value; if (r.value) commit(); else paint(); });
    const not = h("button", { class: `qb-not${r.not ? " on" : ""}`, title: "Exclude matches (NOT)", "aria-pressed": String(r.not), onclick: () => { r.not = !r.not; if (r.value) commit(); else paint(); } }, "not");
    let value;
    if (kind === "enum") {
      value = h("select", { class: "select small", "aria-label": "Value" }, QF_ENUM[r.field][1].map((v) => h("option", { value: v, selected: v === r.value }, v)));
      value.addEventListener("change", () => { r.value = value.value; commit(); });
    } else {
      const input = (key, ph) => {
        const el = h("input", { class: "rename-input qb-val", value: r[key] || "", placeholder: ph, "aria-label": "Value", list: kind === "tag" ? "qb-tags" : null });
        el.addEventListener("focus", () => kind === "tag" && fillTags(r.field));
        el.addEventListener("change", () => { r[key] = el.value; commit(); });
        el.addEventListener("keydown", (e) => { if (e.key === "Enter") { r[key] = el.value; commit(); } });
        return el;
      };
      const ph = kind === "num" ? QF_NUM_HINT[r.field] : kind === "tag" ? "tag name" : "text";
      value = r.op === "range" ? h("span", { class: "qb-range" }, input("value", ph), "–", input("value2", ph)) : input("value", ph);
    }
    const remove = h("button", { class: "icon-btn sm", title: "Remove condition", onclick: () => { b.rows.splice(i, 1); commit(); } }, icon("x"));
    return h("div", { class: "qb-row" }, not, field, op, value, remove);
  };
  const paint = () => {
    const mode = h("select", { class: "select small", "aria-label": "Match" }, h("option", { value: "all", selected: !b.any }, "all"), h("option", { value: "any", selected: b.any }, "any"));
    mode.addEventListener("change", () => { b.any = mode.value === "any"; commit(); });
    box.replaceChildren(
      h("div", { class: "qb-head small" }, "Match ", mode, " of these conditions"),
      ...b.rows.map(rowEl),
      h("div", { class: "qb-foot" },
        h("button", { class: "btn ghost small", onclick: () => { b.rows.push({ field: "tag", op: "eq", value: "", value2: "", not: false }); paint(); box.querySelector(".qb-row:last-of-type .qb-val")?.focus(); } }, icon("plus"), "Add condition"),
        h("button", { class: "btn ghost small", onclick: (e) => searchHelp(e.currentTarget) }, "Syntax help")),
      tagList);
  };
  paint();
  return box;
}

function searchHelp(anchor) {
  popover(anchor, (pop) => {
    pop.classList.add("help-pop");
    const ex = [
      ["pink floyd", "words in title, artist or album"],
      ['artist:"miles davis"', "a field; quotes for spaces"],
      ["genre:jazz mood:calm", "tags by category (tag: for any)"],
      ["genre:rock OR genre:metal", "either (AND is implied)"],
      ["-mood:sad   NOT is:fav", "exclude"],
      ["(genre:jazz OR genre:soul) year:1960..1969", "groups and ranges"],
      ["rate:>48k  bits:24  is:hires", "audio quality"],
      ["origin:recording  origin:rip  origin:files", "how it came into the library"],
      ["duration:>8m  format:flac", "length, format"],
      ["tag:*jazz*  mood:~cal", "wildcards, contains"],
      ["playlist:evening  is:fav  is:untagged", "playlists, favourites, untagged"],
    ];
    pop.append(h("div", { class: "ph" }, "Search syntax"),
      h("table", { class: "help-table" }, h("tbody", {}, ex.map(([c, d]) => h("tr", {}, h("td", {}, h("code", {}, c)), h("td", { class: "muted" }, d))))),
      h("div", { class: "small muted", style: { padding: "6px 10px" } }, "Fields: title, artist, album, tag, every tag category, year, format, rate, bits, duration, is, playlist, path. OR and NOT must be written in capitals."));
    placePopover(pop, anchor);
  });
}

async function renderSearch(q, token) {
  const input = $("#search");
  if (q && input.value !== q) input.value = q;
  const setQuery = (text) => {
    input.value = text;
    location.hash = text ? `#/search/${encodeURIComponent(text)}` : "#/search";
  };
  await getTags().catch(() => {});
  const filtersOpen = () => store.get("hearth.searchFilters", false);
  const advanced = q && /[:()"]|(^|\s)(-|!)\S|\b(AND|OR|NOT)\b/.test(q);
  const head = (sub) => h("div", { class: "view-head" }, h("h1", { class: advanced ? "q-title" : null }, q ? (advanced ? q : `“${q}”`) : "Search"), sub, h("span", { class: "spacer" }),
    h("button", { class: `btn ghost small${filtersOpen() ? " on" : ""}`, title: "Build a search from conditions", onclick: () => { store.set("hearth.searchFilters", !filtersOpen()); render(); } }, icon("eq"), "Filters"));
  if (!q) {
    input.focus();
    return show(head(null), filtersOpen() ? queryBuilder("", null, setQuery) : null,
      h("div", { class: "empty" }, h("h2", {}, "Search your library"), "Type to find artists, albums and tracks, or use filters: ",
        h("code", {}, "genre:jazz -mood:sad year:1960..1969"), h("div", { style: { marginTop: "10px" } }, h("button", { class: "btn ghost small", onclick: (e) => searchHelp(e.currentTarget) }, "Syntax help"))));
  }
  const [res] = await Promise.all([api(`/query?q=${encodeURIComponent(q)}&limit=300`), configuredServices().includes("spotify") ? loadSpotifySaved() : null]);
  if (stale(token)) return;
  if (res.error) {
    const at = Math.min(res.at ?? 0, q.length);
    return show(head(null), filtersOpen() ? queryBuilder("", null, setQuery) : null,
      h("div", { class: "query-error" }, h("div", {}, res.error), res.at ? h("code", {}, q.slice(0, at), h("mark", {}, q.slice(at, at + 1) || " "), q.slice(at + 1)) : null,
        h("button", { class: "btn ghost small", onclick: (e) => searchHelp(e.currentTarget) }, "Syntax help")));
  }
  const ql = q.toLowerCase();
  const tagHits = res.plain ? (tagsCache || []).filter((t) => t.name.toLowerCase().includes(ql)).slice(0, 30) : [];
  const counts = [res.total_tracks ? plural(res.total_tracks, "track") : null, res.total_albums ? plural(res.total_albums, "album") : null].filter(Boolean).join(" · ");
  const showFilters = filtersOpen() || !res.plain;
  const top = [head(counts ? h("span", { class: "muted" }, counts) : null)];
  if (showFilters) top.push(queryBuilder(q, res.ast, setQuery));
  const nodes = []; // your own music's results (the source filter's "Mine")
  if (res.total_tracks) {
    nodes.push(h("div", { class: "actions", style: { margin: "0 0 6px" } },
      h("button", { class: "btn primary small", onclick: () => queue({ query: q, mode: "replace" }) }, icon("play"), res.total_tracks > 1 ? `Play all ${res.total_tracks}` : "Play"),
      h("button", { class: "btn small", onclick: () => queue({ query: q, mode: "append" }) }, icon("plus"), "Add to queue")));
  }
  if (!res.artists.length && !res.albums.length && !res.tracks.length && !tagHits.length && !res.playlists.length) {
    nodes.push(h("div", { class: "empty" }, "No matches."));
  }
  if (tagHits.length) nodes.push(h("div", { class: "section-title" }, "Tags"), h("div", { class: "tag-line" }, groupedChips(tagHits, (t) => tagChip(t, { count: tagCount(t) }))));
  if (res.artists.length) {
    nodes.push(h("div", { class: "section-title" }, "Artists"),
      h("div", { class: "artist-list" }, res.artists.map((a) => h("a", { class: "artist-item", href: `#/artist/${a.id}` }, artistArt(a.id, a.name),
        h("div", { style: { minWidth: 0 } }, h("div", { class: "ellipsis", style: { fontWeight: 600 } }, a.name), h("div", { class: "small muted" }, plural(a.album_count, "album")))))));
  }
  if (res.albums.length) nodes.push(h("div", { class: "section-title" }, "Albums"), h("div", { class: "grid" }, res.albums.map(albumCard)));
  if (res.playlists.length) nodes.push(h("div", { class: "section-title" }, "Playlists"), h("div", { class: "pl-grid" }, res.playlists.map((p) => h("a", { class: "pl-card", href: `#/playlist/${p.id}` },
    h("div", { class: "pl-icon" }, icon("list")), h("div", { class: "grow", style: { minWidth: 0 } }, h("div", { class: "ellipsis pl-name" }, p.name), h("div", { class: "small muted" }, plural(p.track_count, "track")))))));
  if (res.tracks.length) {
    const ids = res.tracks.map((t) => t.id);
    nodes.push(h("div", { class: "section-title" }, "Tracks", res.total_tracks > res.tracks.length ? h("span", { class: "muted small", style: { marginLeft: "8px", fontWeight: 400 } }, `first ${res.tracks.length} of ${res.total_tracks}`) : null),
      h("table", { class: "tracks" }, h("tbody", {}, res.tracks.map((t, i) =>
        h("tr", { "data-track": t.id, onclick: () => queue({ track_ids: ids, mode: "replace", start: i }) },
          h("td", { class: "num" }, selBox(t.id), art(t.album_id, t.album)),
          h("td", {}, h("div", { class: "title" }, t.title, h("span", { class: "ttags" })), h("div", { class: "sub" }, `${t.artist} · ${t.album}`)),
          rowActions({ track: t },
            trackTagButton(t),
            h("button", { class: "icon-btn sm", title: "Track details", onclick: (e) => { e.stopPropagation(); openTrackDetail(t.id); } }, icon("info")),
            editInfoButton(t),
            selectButton(t),
            h("button", { class: "icon-btn sm", title: "Play next", onclick: (e) => { e.stopPropagation(); playNext({ track_ids: [t.id] }); } }, icon("next-up")),
            h("button", { class: "icon-btn sm", title: "Add to queue", onclick: (e) => { e.stopPropagation(); addToQueue({ track_ids: [t.id] }); } }, icon("plus"))),
          h("td", { class: "dur" }, fmtTime(t.duration_ms)))))));
  }
  // plugins' own results (their `search` hook), each under the plugin's name
  nodes.push(pluginSearchSection(q, token));
  // Streaming services and radio only understand plain words.
  const services = {};
  if (res.plain) {
    for (const svc of configuredServices()) services[svc] = [svc === "spotify" ? spotifySavedSection(ql) : null, streamingSection(svc, q, token)];
    nodes.push(radioSection(q, token));
  }
  // the source filter: your own music, or one service's
  const boxes = [h("div", { class: "src-box", "data-source": "mine" }, nodes), ...Object.entries(services).map(([svc, parts]) => h("div", { class: "src-box", "data-source": svc }, parts))];
  const src = sourceFilter("search", Object.keys(services).map((svc) => ({ service: svc })), () => apply());
  const apply = () => boxes.forEach((b) => { b.hidden = !(src.get() === "all" || src.get() === b.dataset.source); });
  apply();
  if (src.el) top[0].append(src.el);
  show(...top, ...boxes);
  for (const a of view().querySelectorAll(".tracks .num .art")) Object.assign(a.style, { width: "36px" });
  markPlayingTracks();
}

/// Search: what of your Spotify library matches (saved albums, followed artists, playlists,
/// Liked Songs), from Hearth's copy: at once, before Spotify's catalogue answers.
function spotifySavedSection(ql) {
  const sp = S.spSaved;
  if (!sp) return null;
  const has = (...xs) => xs.some((x) => (x || "").toLowerCase().includes(ql));
  const albums = sp.albums.filter((a) => has(a.title, a.artist)).slice(0, 24).map((a) => ({ ...a, saved: true }));
  const artists = sp.artists.filter((a) => has(a.name)).slice(0, 12);
  const playlists = sp.playlists.filter((p) => has(p.name)).slice(0, 12);
  const tracks = sp.tracks.filter((t) => has(t.title, t.artist, t.album)).slice(0, 50);
  if (!albums.length && !artists.length && !playlists.length && !tracks.length) return null;
  return h("div", { class: "sp-saved-results" },
    h("div", { class: "section-title" }, "In your Spotify library", srcPill("spotify")),
    artists.length ? h("div", { class: "artist-list", style: { marginBottom: "16px" } }, artists.map((a) =>
      h("a", { class: "artist-item", href: `#/artist/spotify:${encodeURIComponent(a.id)}` }, urlArt(a.image, a.name, "round"),
        h("div", { style: { minWidth: 0 } }, h("div", { class: "ellipsis", style: { fontWeight: 600 } }, a.name), h("div", { class: "small muted" }, "Followed"))))) : null,
    albums.length ? h("div", { class: "grid", style: { marginBottom: "16px" } }, albums.map(albumCard)) : null,
    playlists.length ? h("div", { class: "pl-grid", style: { marginBottom: "16px" } }, playlists.map((p) => h("a", { class: "pl-card sp-pl", href: `#/spotify/playlist/${encodeURIComponent(p.id)}` },
      p.cover ? h("img", { class: "pl-icon", src: p.cover, alt: "", loading: "lazy" }) : h("div", { class: "pl-icon" }, icon("list")),
      h("div", { class: "grow", style: { minWidth: 0 } }, h("div", { class: "ellipsis pl-name" }, p.name), h("div", { class: "small muted" }, `${p.tracks} tracks`))))) : null,
    tracks.length ? [h("div", { class: "small muted", style: { margin: "4px 0" } }, "Liked Songs"),
      h("table", { class: "tracks sp-liked-hits" }, h("tbody", {}, spotifyTrackRows(tracks, (i) => playSpotify("track", spId(tracks[i].uri)))))] : null);
}

function streamingSection(svc, q, token) {
  const box = h("div", { class: "stream-results" },
    h("div", { class: "section-title" }, SERVICE_NAME[svc]), h("div", { class: "loading" }, `Searching ${SERVICE_NAME[svc]}…`));
  api(`/services/${svc}/search?q=${encodeURIComponent(q)}`).then((res) => {
    if (stale(token)) return;
    const parts = [h("div", { class: "section-title" }, SERVICE_NAME[svc])];
    if (!res.albums.length && !res.artists.length && !res.tracks.length) parts.push(h("div", { class: "loading" }, "No matches."));
    if (res.artists.length) {
      parts.push(h("div", { class: "artist-list", style: { marginBottom: "16px" } }, res.artists.map((a) =>
        h("a", { class: "artist-item", href: `#/artist/${svc}:${encodeURIComponent(a.id)}` }, urlArt(a.image, a.name, "round"),
          h("div", { style: { minWidth: 0 } }, h("div", { class: "ellipsis", style: { fontWeight: 600 } }, a.name),
            h("div", { class: "small muted" }, srcPill(svc, { marginLeft: 0 })))))));
    }
    if (res.albums.length) parts.push(h("div", { class: "grid", style: { marginBottom: "16px" } }, res.albums.map(albumCard)));
    if (res.tracks.length) {
      parts.push(h("table", { class: "tracks" }, h("tbody", {}, res.tracks.map((t) => svc === "spotify"
        ? spotifyRow(spTrack(t), 0, () => playSpotify("track", t.id))
        : h("tr", { onclick: () => playService(svc, "track", t.id) },
          h("td", { class: "num" }, (() => { const c = urlArt(t.cover, t.album); c.style.width = "36px"; return c; })()),
          h("td", {}, h("div", { class: "title" }, t.title, srcPill(svc)),
            h("div", { class: "sub" }, t.artist, " · ", t.album_id ? h("a", { href: `#/album/${svc}:${encodeURIComponent(t.album_id)}`, onclick: (e) => e.stopPropagation() }, t.album) : t.album)),
          h("td", { class: "dur" }, fmtTime(t.duration_ms)))))));
    }
    box.replaceChildren(...parts);
  }).catch((e) => {
    if (!stale(token)) box.replaceChildren(h("div", { class: "section-title" }, SERVICE_NAME[svc]), h("div", { class: "loading" }, e.message));
  });
  return box;
}

function radioSection(q, token) {
  const box = h("div", {});
  api(`/radio/search?q=${encodeURIComponent(q)}`).then((stations) => {
    if (stale(token) || !stations.length) return;
    box.replaceChildren(...[h("div", { class: "section-title" }, "Radio stations"), stationList(stations.slice(0, 6)),
      stations.length > 6 ? h("a", { href: `#/radio/${encodeURIComponent(q)}`, class: "small", style: { color: "var(--accent)" } }, `All ${stations.length} stations`) : null].filter(Boolean));
  }).catch(() => {});
  return box;
}

/// Results plugins add to a search (their `search` hook): a section per plugin, under its name;
/// a result links to a web page (new tab) or a page of the app, or is plain text.
function pluginSearchSection(q, token) {
  const box = h("div", { class: "plugin-search" });
  api(`/search?q=${encodeURIComponent(q)}&plugins_only=true`).then((r) => {
    if (stale(token) || !r.plugins?.length) return;
    box.replaceChildren(...r.plugins.flatMap((p) => [
      h("div", { class: "section-title", "data-plugin": p.plugin }, p.name || p.plugin),
      h("div", { class: "device-list plugin-results" }, p.results.map((x) => {
        const inner = [h("div", { class: "ellipsis", style: { fontWeight: 600 } }, x.title), x.subtitle ? h("div", { class: "small muted ellipsis" }, x.subtitle) : null].filter(Boolean);
        const web = /^https?:\/\//.test(x.url || "");
        return x.url
          ? h("a", { class: "device-row plugin-result", href: x.url, ...(web ? { target: "_blank", rel: "noopener noreferrer" } : {}) }, h("div", { class: "grow", style: { minWidth: 0 } }, ...inner), web ? icon("link") : null)
          : h("div", { class: "device-row plugin-result" }, h("div", { class: "grow", style: { minWidth: 0 } }, ...inner));
      })),
    ]));
  }).catch(() => {});
  return box;
}

// ---------- radio ----------
let favStations = [];
async function loadFavStations() {
  try { favStations = await api("/radio/stations"); } catch { favStations = []; }
  return favStations;
}

function stationList(stations) {
  return h("ul", { class: "station-list" }, stations.map((st) => {
    const fav = favStations.some((f) => f.uuid === st.uuid);
    const heart = h("button", { class: `icon-btn sm${fav ? " fav-on" : ""}`, "data-need": "library", title: fav ? "Remove from favourites" : "Add to favourites" }, icon(fav ? "heart-fill" : "heart"));
    heart.addEventListener("click", async (e) => {
      e.stopPropagation();
      const on = favStations.some((f) => f.uuid === st.uuid);
      if (on) await attempt(() => api(`/radio/stations/${encodeURIComponent(st.uuid)}`, { method: "DELETE" }), `Removed ${st.name}`);
      else await attempt(() => post("/radio/stations", st), `Saved ${st.name}`);
      await loadFavStations();
      const now = favStations.some((f) => f.uuid === st.uuid);
      heart.classList.toggle("fav-on", now);
      heart.replaceChildren(icon(now ? "heart-fill" : "heart"));
    });
    const meta = [st.country, st.codec, st.bitrate ? `${st.bitrate} kbps` : null, st.tags?.split(",").slice(0, 3).join(", ")].filter(Boolean).join(" · ");
    return h("li", { tabindex: 0, onclick: () => playStation(st), onkeydown: (e) => { if (e.key === "Enter") playStation(st); } },
      urlArt(st.favicon, st.name),
      h("div", { class: "sbody" }, h("div", { class: "sn ellipsis" }, st.name), h("div", { class: "sm ellipsis" }, meta)),
      heart,
      h("button", { class: "icon-btn sm", title: "Play", onclick: (e) => { e.stopPropagation(); playStation(st); } }, icon("play")));
  }));
}

async function renderRadio(q, token) {
  const input = h("input", { class: "rename-input", type: "search", placeholder: "Search stations by name", value: q || "", style: { maxWidth: "420px" } });
  let t;
  input.addEventListener("input", () => {
    clearTimeout(t);
    t = setTimeout(() => history.replaceState(null, "", `#/radio/${encodeURIComponent(input.value.trim())}`) || renderRadioResults(input.value.trim()), 300);
  });
  const results = h("div", {});
  const renderRadioResults = async (query) => {
    results.replaceChildren(h("div", { class: "loading" }, "Searching…"));
    try {
      const stations = await api(`/radio/search?q=${encodeURIComponent(query)}`);
      results.replaceChildren(h("div", { class: "section-title" }, query ? `Stations matching “${query}”` : "Popular stations"),
        stations.length ? stationList(stations) : h("div", { class: "loading" }, "No stations found."));
    } catch (e) {
      results.replaceChildren(h("div", { class: "loading" }, e.message));
    }
  };
  await Promise.all([loadFavStations(), loadInputs()]);
  if (stale(token)) return;
  show(
    h("div", { class: "view-head" }, h("h1", {}, "Radio")),
    h("a", { class: "inputs-link small", href: "#/inputs", hidden: !liveInputs.length }, "Live inputs (line in, system audio) →"),
    h("div", { class: "section-title" }, "Internet radio"),
    h("p", { class: "muted", style: { marginTop: "-8px" } }, "Internet radio plays through Hearth itself, so it works on every zone, including grouped and synced ones. Directory: radio-browser.info."),
    input,
    favStations.length ? [h("div", { class: "section-title" }, "Favourites"), stationList(favStations)] : null,
    results);
  renderRadioResults(q || "");
}

// ---------- equalizer ----------
// Server-side parametric EQ per device, drawn on a canvas over the live spectrum of the song.
// The biquad maths mirrors src/eq.rs, so the curve shows exactly what the server applies.
const EQ_MAX_BANDS = 10;
const EQ_KINDS = [
  ["peak", "Peak"], ["low_shelf", "Low shelf"], ["high_shelf", "High shelf"],
  ["high_pass", "Low cut"], ["low_pass", "High cut"],
];
const EQ_COLORS = ["#ff6b6b", "#ffa94d", "#ffd43b", "#69db7c", "#38d9a9", "#4dabf7", "#748ffc", "#b197fc", "#f783ac", "#e599f7"];
const isCut = (k) => k === "low_pass" || k === "high_pass";
const band = (kind, freq, gain_db = 0, q = kind.endsWith("shelf") ? 0.7 : isCut(kind) ? 0.71 : 1.0) => ({ kind, freq, gain_db, q, enabled: true });
const EQ_PRESETS = [
  ["Flat", () => [band("low_shelf", 80), band("peak", 250), band("peak", 1000), band("peak", 4000), band("high_shelf", 10000)]],
  ["Bass boost", () => [band("low_shelf", 90, 6), band("peak", 250, 1), band("peak", 1000), band("peak", 4000), band("high_shelf", 10000)]],
  ["Warm", () => [band("low_shelf", 120, 3), band("peak", 400, 1, 0.8), band("peak", 3000, -2, 1.2), band("high_shelf", 9000, -3)]],
  ["Vocal", () => [band("high_pass", 80), band("peak", 300, -2, 1), band("peak", 2500, 3, 1.2), band("high_shelf", 10000, 1)]],
  ["Bright", () => [band("low_shelf", 100, -1), band("peak", 3000, 2, 1), band("high_shelf", 8000, 5)]],
  ["Loudness", () => [band("low_shelf", 70, 6), band("peak", 1000, -1.5, 0.7), band("high_shelf", 10000, 5)]],
  ["Late night", () => [band("low_shelf", 80, -6), band("peak", 2000, 2, 0.9), band("high_shelf", 10000, -3)]],
];

function eqCoef(b, rate) {
  const f = Math.max(1, Math.min(b.freq, rate * 0.49));
  const w0 = (2 * Math.PI * f) / rate, sin = Math.sin(w0), cos = Math.cos(w0);
  const alpha = sin / (2 * b.q), A = Math.pow(10, b.gain_db / 40), sa = 2 * Math.sqrt(A) * alpha;
  let c;
  switch (b.kind) {
    case "peak": c = [1 + alpha * A, -2 * cos, 1 - alpha * A, 1 + alpha / A, -2 * cos, 1 - alpha / A]; break;
    case "low_shelf": c = [A * ((A + 1) - (A - 1) * cos + sa), 2 * A * ((A - 1) - (A + 1) * cos), A * ((A + 1) - (A - 1) * cos - sa),
      (A + 1) + (A - 1) * cos + sa, -2 * ((A - 1) + (A + 1) * cos), (A + 1) + (A - 1) * cos - sa]; break;
    case "high_shelf": c = [A * ((A + 1) + (A - 1) * cos + sa), -2 * A * ((A - 1) + (A + 1) * cos), A * ((A + 1) + (A - 1) * cos - sa),
      (A + 1) - (A - 1) * cos + sa, 2 * ((A - 1) - (A + 1) * cos), (A + 1) - (A - 1) * cos - sa]; break;
    case "low_pass": c = [(1 - cos) / 2, 1 - cos, (1 - cos) / 2, 1 + alpha, -2 * cos, 1 - alpha]; break;
    default: c = [(1 + cos) / 2, -(1 + cos), (1 + cos) / 2, 1 + alpha, -2 * cos, 1 - alpha];
  }
  return c.map((v, i) => (i === 3 ? v : v / c[3]));
}
function eqMagDb(c, f, rate) {
  const w = (2 * Math.PI * f) / rate;
  const c1 = Math.cos(w), s1 = Math.sin(w), c2 = Math.cos(2 * w), s2 = Math.sin(2 * w);
  const nr = c[0] + c[1] * c1 + c[2] * c2, ni = -(c[1] * s1 + c[2] * s2);
  const dr = 1 + c[4] * c1 + c[5] * c2, di = -(c[4] * s1 + c[5] * s2);
  return 10 * Math.log10(Math.max(1e-30, (nr * nr + ni * ni) / Math.max(1e-30, dr * dr + di * di)));
}
function eqResponse(eq, f, rate) {
  let db = 0;
  for (const b of eq.bands) if (b.enabled) db += eqMagDb(eqCoef(b, rate), f, rate);
  return db;
}
/// The level mode of an EQ: "matched" (as loud as without it, peaks caught by the limiter),
/// "safe" (lowered by the largest boost) or "manual"; EQs saved before modes existed read their
/// old auto-preamp switch (on: matched).
const eqLevel = (eq) => eq.level || (eq.auto_preamp === false ? "manual" : "matched");
/// K-weighting power (ITU-R BS.1770, at 48 kHz) and the reference music spectrum (pink, −3 dB per
/// octave above 1 kHz): the same as the server's crate::loudness, for the live display.
function kWeightPower(f) {
  const fs = 48000;
  const bq = (b, a) => {
    const w = 2 * Math.PI * f / fs, c1 = Math.cos(w), s1 = Math.sin(w), c2 = Math.cos(2 * w), s2 = Math.sin(2 * w);
    const nr = b[0] + b[1] * c1 + b[2] * c2, ni = -(b[1] * s1 + b[2] * s2), dr = 1 + a[0] * c1 + a[1] * c2, di = -(a[0] * s1 + a[1] * s2);
    return (nr * nr + ni * ni) / (dr * dr + di * di);
  };
  let k = Math.tan(Math.PI * 1681.974450955533 / fs), q = 0.7071752369554196;
  const vh = Math.pow(10, 3.999843853973347 / 20), vb = Math.pow(vh, 0.4996667741545416);
  let a0 = 1 + k / q + k * k;
  const shelf = bq([(vh + vb * k / q + k * k) / a0, 2 * (k * k - vh) / a0, (vh - vb * k / q + k * k) / a0], [2 * (k * k - 1) / a0, (1 - k / q + k * k) / a0]);
  k = Math.tan(Math.PI * 38.13547087602444 / fs); q = 0.5003270373238773; a0 = 1 + k / q + k * k;
  return shelf * bq([1, -2, 1], [2 * (k * k - 1) / a0, (1 - k / q + k * k) / a0]);
}
const LOUD_GRID = (() => {
  const g = [];
  for (let i = 0; i < 400; i++) { const f = 20 * Math.pow(1000, i / 399); g.push([f, (f > 1000 ? 1000 / f : 1) * kWeightPower(f)]); }
  const sum = g.reduce((a, [, w]) => a + w, 0);
  return g.map(([f, w]) => [f, w / sum]);
})();
/// How much louder (dB) a curve makes typical music, weighted like hearing.
const loudnessDb = (curve) => 10 * Math.log10(Math.max(1e-12, LOUD_GRID.reduce((a, [f, w]) => a + w * Math.pow(10, curve(f) / 10), 0)));
function eqPreamp(eq, rate) {
  const mode = eqLevel(eq);
  if (mode === "manual") return eq.preamp_db;
  if (mode === "matched") return eq.preamp_db - loudnessDb((f) => eqResponse(eq, Math.min(f, rate * 0.49), rate));
  let max = 0;
  for (let i = 0; i < 120; i++) {
    const f = 20 * Math.pow(1000, i / 119);
    if (f < rate * 0.49) max = Math.max(max, eqResponse(eq, f, rate));
  }
  return eq.preamp_db - max;
}
const EQ_LEVELS = [["matched", "Equally loud (with peak limiter)"], ["safe", "Safe: lower by the largest boost"], ["manual", "Preamp only"]];
const fmtHz = (f) => (f >= 1000 ? `${(f / 1000).toFixed(f >= 10000 ? 0 : 1)} kHz` : `${Math.round(f)} Hz`);
const fmtDb = (d) => `${d > 0 ? "+" : ""}${d.toFixed(1)} dB`;

const EQ = {
  zoneId: null, outputId: null, eq: null, rate: 48000, sel: 0, saved: true,
  spec: null, // { edges, centers, target, shown, peaks, peakAt, last, peakDb, rmsDb }
  ws: null, wsZone: null, raf: 0, canvas: null, drag: null, hover: -1,
};

// ---------- own EQ presets ----------
let eqPresetsCache = null;
async function getEqPresets(force) {
  if (!eqPresetsCache || force) eqPresetsCache = await api("/eq/presets").catch(() => []);
  return eqPresetsCache;
}
const eqClone = (e) => JSON.parse(JSON.stringify(e));
/// Does this EQ sound like that preset (same bands, preamp, headroom)?
const eqKey = (e) => JSON.stringify([e.preamp_db, eqLevel(e), e.bands.map((b) => [b.kind, +b.freq, +b.gain_db, +b.q, b.enabled !== false])]);
const eqSame = (a, b) => !!a && !!b && eqKey(a) === eqKey(b);
/// A small picture of an EQ curve (±12 dB, 20 Hz–20 kHz).
function eqMiniCurve(eq, w = 120, h0 = 36) {
  const pts = [];
  for (let i = 0; i <= 48; i++) {
    const f = 20 * Math.pow(1000, i / 48);
    const db = Math.max(-12, Math.min(12, eqResponse(eq, f, 48000)));
    pts.push(`${((i / 48) * w).toFixed(1)},${(h0 / 2 - (db / 12) * (h0 / 2 - 2)).toFixed(1)}`);
  }
  const svg = document.createElementNS("http://www.w3.org/2000/svg", "svg");
  svg.setAttribute("viewBox", `0 0 ${w} ${h0}`); svg.setAttribute("class", "eq-mini"); svg.setAttribute("aria-hidden", "true");
  const mid = document.createElementNS(svg.namespaceURI, "line");
  Object.entries({ x1: 0, x2: w, y1: h0 / 2, y2: h0 / 2, class: "eq-mini-zero" }).forEach(([k, v]) => mid.setAttribute(k, v));
  const line = document.createElementNS(svg.namespaceURI, "polyline");
  line.setAttribute("points", pts.join(" ")); line.setAttribute("class", "eq-mini-line");
  svg.append(mid, line);
  return svg;
}
/// A built-in preset as a whole EQ (its bands; preamp and headroom as the speaker has them, or the defaults).
const builtinEq = (make, like) => ({ enabled: true, preamp_db: like?.preamp_db ?? 0, auto_preamp: like?.auto_preamp ?? true, bands: make() });
async function savePresetFromEq(eq, suggested = "") {
  const name = window.prompt("Name of the new preset", suggested);
  if (!name?.trim()) return null;
  const p = await attempt(() => post("/eq/presets", { name: name.trim(), eq: { ...eqClone(eq), enabled: true } }), `Preset “${name.trim()}” saved`);
  if (p) eqPresetsCache = null;
  return p;
}

// ---------- EQ for an album or a track on one speaker ----------
/// What applies to a track per speaker (track id → [{output_id, scope, label, replace, …}]).
const EQFOR = new Map();
function eqForTrack(trackId, then, user) {
  if (!trackId) return [];
  const key = user ? `${trackId}:${user}` : trackId;
  const c = EQFOR.get(key);
  if (Array.isArray(c)) return c;
  if (!c) {
    EQFOR.set(key, api(`/eq/assignments/track/${trackId}${user ? `?user=${user}` : ""}`).then((list) => { EQFOR.set(key, list || []); then?.(); }, () => EQFOR.set(key, [])));
  }
  return [];
}
/// The album/track EQ that applies in a zone right now (only its speakers).
function zoneItemEq(z) {
  const np = z?.now_playing;
  if (z?.phone) return [];
  if (!np?.track_id || np.art_url) return [];
  const ids = new Set(z.outputs.map((o) => o.id));
  // whose item it is decides whose EQ applies (multi-user phase 9)
  return eqForTrack(np.track_id, () => { renderPlayer(); if (route().name === "now") npRefreshEq(); renderZonePanel(); if (route().name === "zones") renderZones(); }, np.added_by).filter((e) => ids.has(e.output_id));
}
/// A chip: "EQ: Warm" (one curve), "EQ: 2 speakers" (several); opens the EQ window.
function itemEqChip(z, cls = "") {
  const list = zoneItemEq(z);
  if (!list.length) return null;
  const labels = [...new Set(list.map(eqWhose))];
  const np = z.now_playing;
  const scope = list.some((e) => e.scope === "track") ? "track" : "album";
  return h("button", { class: `eq-item-chip ${cls}`, title: list.map((e) => `${outputName(e.output_id)}: ${eqWhose(e)} (this ${e.scope}, ${e.replace ? "instead of" : "added to"} the speaker's EQ)`).join("\n"),
    onclick: (e) => { e.preventDefault(); e.stopPropagation(); eqAssignModal(scope === "track" ? { kind: "track", id: np.track_id, title: np.title } : { kind: "album", id: np.album_id, title: np.album }); } },
  icon("eq"), labels.length === 1 ? labels[0] : `${list.length} speakers`);
}

/// "EQ for this album / track": per speaker a preset (yours or built-in) or the speaker's
/// current curve, added to the speaker's own EQ or instead of it.
function eqAssignModal(item) {
  modal(async (panel) => {
    const q = item.kind === "album" ? `album_id=${item.id}` : `track_id=${item.id}`;
    const [list, presets] = await Promise.all([api(`/eq/assignments?${q}`).catch(() => []), getEqPresets(true)]);
    const outs = S.outputs.filter((o) => o.enabled !== false);
    // multi-user phase 9: your own EQ ("for me") or the household's ("for everyone", admins)
    const people = ME.mode === "users" && !!meUser();
    const forWhom = people ? h("select", { class: "select", "aria-label": "For whom", "data-field": "for" },
      can("own_eq") ? h("option", { value: "me" }, "For me (when I play it)") : null,
      can("settings") ? h("option", { value: "everyone" }, "For everyone") : null) : null;
    if (forWhom) forWhom.value = can("settings") ? "everyone" : "me";
    const mayChange = (a) => (a.owner ? true : can("settings"));
    const existing = h("div", { class: "ea-list" }, list.length ? list.map((a) => h("div", { class: "ea-row", "data-output": a.output_id, "data-owner": a.owner ? "me" : "everyone" },
      eqMiniCurve(a.eq, 60, 22),
      h("div", { class: "grow", style: { minWidth: 0 } }, h("div", { class: "ellipsis", style: { fontWeight: 600 } }, outputName(a.output_id),
        people ? h("span", { class: "badge ea-whose" }, a.owner ? "yours" : "everyone's") : null),
        h("div", { class: "small muted ellipsis" }, `${a.label} · ${a.mode === "replace" ? "instead of the speaker's EQ" : "added to the speaker's EQ"}`)),
      mayChange(a) ? h("button", { class: "btn ghost small", onclick: () => { spk.value = a.output_id; if (forWhom) forWhom.value = a.owner ? "me" : "everyone"; pick.value = a.preset_id ? `p:${a.preset_id}` : (EQ_PRESETS.some(([n]) => n === a.label) ? `b:${a.label}` : "keep"); keepEq = a.eq; keepLabel = a.label; modeOf(a.mode); preview(); } }, "Change") : null,
      mayChange(a) ? h("button", { class: "btn ghost small danger", title: `Remove the EQ on ${outputName(a.output_id)}`, onclick: async () => {
        const whose = people ? `&for=${a.owner ? "me" : "everyone"}` : "";
        if (await attempt(() => api(`/eq/assignments?${q}&output_id=${encodeURIComponent(a.output_id)}${whose}`, { method: "DELETE" }).then(() => true), "EQ removed")) { EQFOR.clear(); closeModal(); eqAssignModal(item); }
      } }, icon("x"), "Remove") : null)) : h("p", { class: "muted small" }, `No EQ for this ${item.kind} yet.`));
    // the form
    const spk = h("select", { class: "select", "aria-label": "Speaker" }, outs.map((o) => h("option", { value: o.id }, o.name)));
    const zoneOut = currentZone()?.outputs?.[0]?.id;
    if (zoneOut && outs.some((o) => o.id === zoneOut)) spk.value = zoneOut;
    let keepEq = null, keepLabel = "";
    const pick = h("select", { class: "select", "aria-label": "Curve" },
      presets.length ? h("optgroup", { label: "Your presets" }, presets.map((p) => h("option", { value: `p:${p.id}` }, p.name))) : null,
      h("optgroup", { label: "Built-in" }, EQ_PRESETS.map(([n]) => h("option", { value: `b:${n}` }, n))),
      h("optgroup", { label: "Other" }, h("option", { value: "speaker" }, "The speaker's current EQ (a copy)"), h("option", { value: "keep", hidden: true }, "Unchanged")));
    const modeAdd = h("input", { type: "radio", name: "ea-mode", value: "add", checked: true }), modeRep = h("input", { type: "radio", name: "ea-mode", value: "replace" });
    const modeOf = (m) => { modeAdd.checked = m !== "replace"; modeRep.checked = m === "replace"; };
    const pv = h("div", { class: "ea-preview" });
    const curveFor = async () => {
      const v = pick.value;
      if (v.startsWith("p:")) { const p = presets.find((x) => x.id === +v.slice(2)); return { preset_id: p.id, eq: p.eq, label: p.name }; }
      if (v.startsWith("b:")) { const b = EQ_PRESETS.find(([n]) => n === v.slice(2)); return { eq: builtinEq(b[1]), label: b[0] }; }
      if (v === "keep" && keepEq) return { eq: keepEq, label: keepLabel };
      const r = await api(`/outputs/${encodeURIComponent(spk.value)}/eq`).catch(() => null);
      return r?.eq ? { eq: { ...r.eq, enabled: true }, label: `${outputName(spk.value)}'s EQ` } : null;
    };
    const preview = async () => { const c = await curveFor(); pv.replaceChildren(...(c ? [eqMiniCurve(c.eq, 160, 44), h("span", { class: "small muted" }, c.label)] : [h("span", { class: "small muted" }, "That speaker has no EQ of its own to copy.")])); };
    pick.addEventListener("change", preview); spk.addEventListener("change", () => { if (pick.value === "speaker") preview(); });
    const save = async () => {
      const c = await curveFor();
      if (!c) return toast("That speaker has no EQ of its own to copy", true);
      const body = { [item.kind === "album" ? "album_id" : "track_id"]: item.id, output_id: spk.value, mode: modeRep.checked ? "replace" : "add", ...(c.preset_id ? { preset_id: c.preset_id } : { eq: c.eq, label: c.label }), ...(forWhom ? { for: forWhom.value } : {}) };
      if (await attempt(() => api("/eq/assignments", { method: "PUT", body }), `EQ set for ${outputName(spk.value)}`)) { EQFOR.clear(); closeModal(); }
    };
    panel.append(h("h2", {}, item.kind === "album" ? "EQ for this album" : "EQ for this track"),
      h("p", { class: "small muted", style: { marginTop: 0 } }, `${item.title} — on the speakers you choose. A track's own EQ wins over its album's.`),
      existing,
      h("div", { class: "ph" }, "Set an EQ"),
      h("div", { class: "ea-form" }, h("label", { class: "me-field" }, h("span", { class: "me-label" }, "Speaker"), spk), h("label", { class: "me-field" }, h("span", { class: "me-label" }, "Curve"), pick),
        forWhom ? h("label", { class: "me-field" }, h("span", { class: "me-label" }, "For"), forWhom) : null),
      pv,
      h("div", { class: "ea-modes" }, h("label", { class: "wf-opt" }, modeAdd, h("span", {}, "Add to the speaker's own EQ", h("span", { class: "small muted" }, " (e.g. on top of room correction)"))),
        h("label", { class: "wf-opt" }, modeRep, h("span", {}, "Instead of the speaker's own EQ"))),
      h("div", { class: "cv-actions" }, h("span", { class: "spacer" }), h("button", { class: "btn ghost", onclick: closeModal }, "Cancel"), h("button", { class: "btn primary", onclick: save }, "Set EQ")));
    preview();
  }, "meta-edit eq-assign");
}
const eqTrackButton = (t) => h("button", { class: "icon-btn sm", title: "EQ for this track…", onclick: (e) => { e.stopPropagation(); eqAssignModal({ kind: "track", id: t.id, title: t.title }); } }, icon("eq"));

function eqDefault() { return { enabled: true, preamp_db: 0, auto_preamp: true, bands: EQ_PRESETS[0][1]() }; }

async function renderEq(arg, token) {
  const zones = sortedZones();
  if (!zones.length) return show(h("div", { class: "empty" }, h("h2", {}, "No zones"), "Connect an output first."));
  let zone = (arg && zones.find((z) => z.outputs.some((o) => o.id === arg))) || currentZone();
  const output = (arg && zone.outputs.find((o) => o.id === arg)) || zone.outputs.find((o) => o.id === EQ.outputId) || zone.outputs[0];
  EQ.zoneId = zone.id;
  EQ.outputId = output.id;
  const res = await api(`/outputs/${encodeURIComponent(output.id)}/eq`);
  if (stale(token)) return;
  EQ.eq = res.eq || eqDefault();
  // editing the playing album's or track's EQ on this speaker instead of the speaker's own
  const npItem = zone.now_playing && zone.now_playing.track_id && !zone.now_playing.art_url ? zone.now_playing : null;
  if (!npItem) EQ.target = "speaker";
  EQ.target ||= "speaker";
  EQ.item = npItem && EQ.target !== "speaker"
    ? (EQ.target === "album" ? { kind: "album", id: npItem.album_id, title: npItem.album } : { kind: "track", id: npItem.track_id, title: npItem.title })
    : null;
  EQ.assign = null;
  // multi-user phase 9: the household's album/track EQ, or the admin's own
  EQ.forWhom = ME.mode === "users" && meUser() ? (EQ.forWhom || "everyone") : null;
  if (EQ.item) {
    const list = await api(`/eq/assignments?${EQ.item.kind}_id=${EQ.item.id}`).catch(() => []);
    if (stale(token)) return;
    EQ.assign = list.find((a) => a.output_id === output.id && !!a.owner === (EQ.forWhom === "me")) || null;
    EQ.mode = EQ.assign?.mode || "add";
    // a new album/track curve starts flat (added to the speaker's own, it changes nothing yet)
    EQ.eq = EQ.assign ? { ...eqClone(EQ.assign.eq), enabled: true } : { ...eqDefault(), enabled: true };
  }
  EQ.sel = Math.min(EQ.sel, EQ.eq.bands.length - 1);
  EQ.saved = true;
  EQ.rate = zone.stream?.sample_rate || EQ.rate;
  eqConnect(zone.id);

  const canvas = h("canvas", { class: "eq-canvas", tabindex: 0, "aria-label": "Equalizer curve. Drag the points; mouse wheel changes width." });
  EQ.canvas = canvas;
  eqWireCanvas(canvas);

  const zoneChips = h("div", { class: "eq-chips", role: "tablist", "aria-label": "Zone" }, zones.map((z) =>
    h("a", { href: `#/eq/${encodeURIComponent(z.outputs[0].id)}`, class: `eq-chip${z.id === zone.id ? " active" : ""}`, role: "tab" }, zoneIcon(z), h("span", { class: "ellipsis" }, z.name))));
  const devTabs = zone.outputs.length > 1
    ? h("div", { class: "eq-devs" }, h("span", { class: "small muted" }, "Speaker:"), zone.outputs.map((o) =>
      h("a", { href: `#/eq/${encodeURIComponent(o.id)}`, class: `eq-dev${o.id === output.id ? " active" : ""}` }, o.name, o.eq_active ? h("span", { class: "eq-dot" }) : null)),
    h("button", { class: "btn ghost small", onclick: eqCopyToZone, title: "Use this EQ on every speaker in the zone" }, icon("link"), "Copy to all"))
    : null;

  const notes = [];
  if (zone.external) notes.push(`${zone.external} is streamed by the speakers themselves, so Hearth's EQ can't change it. It applies again when Hearth plays.`);
  if (zone.outputs.length && zone.outputs.every((o) => ["upnp", "mpd", "cast", "ha"].includes(o.kind))) notes.push("Network speakers get several seconds of audio ahead (so Wi-Fi hiccups don't interrupt playback): EQ changes are heard after that delay. The curve and spectrum here update at once.");
  if (zone.outputs.length > 1 && zone.outputs.every((o) => o.kind === "upnp")) notes.push("Grouped Sonos speakers get one shared stream, so the EQ of the speaker receiving it applies to all. Use “Copy to all” to be sure.");

  EQ.ui = {
    power: h("button", { class: "eq-power", onclick: () => eqSet((e) => { e.enabled = !e.enabled; }), title: "Turn the EQ on or off (B)" }),
    preamp: h("input", { type: "range", min: -24, max: 24, step: 0.5, "aria-label": "Preamp" }),
    preampVal: h("span", { class: "eq-num" }),
    auto: h("select", { class: "eq-level", "aria-label": "Level" }, EQ_LEVELS.map(([v, l]) => h("option", { value: v }, l))),
    status: h("span", { class: "small muted eq-status" }),
    bands: h("div", { class: "eq-bands" }),
    meterIn: h("div", { class: "eq-meter-fill" }),
    meterOut: h("div", { class: "eq-meter-fill" }),
    clip: h("div", { class: "eq-clip" }, "CLIP"),
    readout: h("div", { class: "eq-readout small" }),
    idle: h("div", { class: "eq-idle" }, "Play something in this zone to see its spectrum"),
  };
  EQ.ui.preamp.addEventListener("input", () => eqSet((e) => { e.preamp_db = +EQ.ui.preamp.value; }, false));
  EQ.ui.auto.addEventListener("change", () => eqSet((e) => { e.level = EQ.ui.auto.value; e.auto_preamp = e.level !== "manual"; }));

  // own presets: apply, save the current curve as one, update the one it came from
  const ownPresets = h("div", { class: "eq-presets eq-own", "aria-label": "Your presets" });
  const drawOwnPresets = async () => {
    const list = await getEqPresets();
    if (EQ.canvas !== canvas) return; // the page was drawn again meanwhile
    // built-in curves: highlighted when the speaker's curve is one of them
    for (const b of view().querySelectorAll(".eq-builtin")) {
      const make = EQ_PRESETS.find(([n]) => n === b.dataset.builtin)?.[1];
      b.classList.toggle("on", !!make && eqSame(EQ.eq, builtinEq(make, EQ.eq)));
    }
    const from = list.find((p) => p.id === EQ.preset);
    ownPresets.replaceChildren(...[
      list.length ? h("span", { class: "small muted eq-own-label" }, "Yours:") : null,
      ...list.map((p) => h("button", { class: `btn ghost small eq-own-preset${eqSame(EQ.eq, p.eq) ? " on" : ""}`, "data-preset": p.id, title: `Use “${p.name}”`,
        onclick: () => { EQ.preset = p.id; eqSet((e) => { Object.assign(e, eqClone(p.eq)); e.enabled = true; EQ.sel = 0; }); drawOwnPresets(); } }, eqMiniCurve(p.eq, 40, 16), p.name)),
      from && !eqSame(EQ.eq, from.eq) ? h("button", { class: "btn small eq-update-preset", title: `Save the current curve into “${from.name}”`, onclick: async () => {
        if (await attempt(() => api(`/eq/presets/${from.id}`, { method: "PATCH", body: { eq: { ...eqClone(EQ.eq), enabled: true } } }), `“${from.name}” updated`)) { eqPresetsCache = null; drawOwnPresets(); }
      } }, icon("check"), `Update “${from.name}”`) : null,
      h("button", { class: "btn ghost small eq-save-preset", onclick: async () => { const p = await savePresetFromEq(EQ.eq); if (p) { EQ.preset = p.id; drawOwnPresets(); } } }, icon("plus"), "Save as preset…"),
      h("a", { class: "small", href: "#/settings/eqpresets" }, "Manage")].filter(Boolean));
  };
  EQ.drawOwnPresets = drawOwnPresets;
  drawOwnPresets();

  const np = zone.now_playing;
  EQ.ui.power.hidden = !!EQ.item;
  devTabs?.querySelector('button[title="Use this EQ on every speaker in the zone"]')?.toggleAttribute("hidden", !!EQ.item);
  show(
    h("div", { class: "view-head" }, h("h1", {}, "Equalizer"), h("span", { class: "spacer" }), EQ.ui.status),
    zoneChips, devTabs, eqTargetBar(zone, output),
    notes.map((n) => h("div", { class: "eq-note small" }, n)),
    h("div", { class: "eq-stage" },
      h("div", { class: "eq-top" },
        EQ.ui.power,
        h("div", { class: "eq-np ellipsis" }, np ? [h("strong", {}, np.title), ` · ${np.artist}`] : h("span", { class: "muted" }, "Nothing playing")),
        EQ.ui.readout),
      h("div", { class: "eq-plot" }, canvas, EQ.ui.idle,
        h("div", { class: "eq-meters", title: "Level: in = song, out = after EQ (estimate)" },
          h("div", { class: "eq-meter" }, EQ.ui.meterIn, h("span", {}, "in")),
          h("div", { class: "eq-meter" }, EQ.ui.meterOut, h("span", {}, "out")),
          EQ.ui.clip)),
      h("div", { class: "eq-legend small muted" },
        h("span", { class: "lg lg-song" }, "song"), h("span", { class: "lg lg-out" }, "after EQ"), h("span", { class: "lg lg-curve" }, "EQ curve"),
        h("span", { class: "grow" }), "Drag points · scroll: narrower/wider · double-click: add band")),
    h("div", { class: "eq-controls" },
      h("div", { class: "eq-presets" }, EQ_PRESETS.map(([name, make]) =>
        h("button", { class: "btn ghost small eq-preset-btn eq-builtin", "data-builtin": name, title: `Use “${name}”`, onclick: () => { EQ.preset = null; eqSet((e) => { e.bands = make(); e.enabled = true; EQ.sel = 0; }); drawOwnPresets(); } },
          eqMiniCurve(builtinEq(make), 40, 16), name))),
      ownPresets,
      h("label", { class: "eq-pre" }, h("span", {}, "Preamp"), EQ.ui.preamp, EQ.ui.preampVal),
      h("label", { class: "eq-auto small" }, h("span", {}, "Level"), EQ.ui.auto)),
    EQ.ui.bands,
  );
  eqRefreshControls();
  eqResize();
  cancelAnimationFrame(EQ.raf);
  EQ.raf = requestAnimationFrame(eqFrame);
}

/// Apply a change to the EQ, redraw, and save (debounced, so dragging is smooth and audible).
function eqSet(fn, rebuild = true) {
  clearTimeout(eqSet.ownT);
  eqSet.ownT = setTimeout(() => EQ.drawOwnPresets?.(), 250);
  fn(EQ.eq);
  EQ.saved = false;
  if (rebuild) eqRefreshControls(); else eqRefreshTop();
  eqSave();
}
const eqSave = throttle(async () => {
  const id = EQ.outputId, body = JSON.parse(JSON.stringify(EQ.eq));
  try {
    if (EQ.item) {
      // straight into the album's / track's EQ on this speaker (no preset needed)
      const item = EQ.item;
      const r = await api("/eq/assignments", { method: "PUT", body: { [`${item.kind}_id`]: item.id, output_id: id, eq: { ...body, enabled: true }, label: "Own curve", mode: EQ.mode || "add", ...(EQ.forWhom ? { for: EQ.forWhom } : {}) } });
      if (id === EQ.outputId && item === EQ.item && r) { EQ.saved = true; EQ.assign = r; EQFOR.clear(); eqRefreshTarget(); }
    } else {
      const r = await api(`/outputs/${encodeURIComponent(id)}/eq`, { method: "PUT", body });
      if (id === EQ.outputId && r.eq) EQ.saved = true;
    }
  } catch (e) { toast(e.message, true); }
  eqRefreshTop();
}, 150);

/// The bar choosing what the Equalizer edits: the speaker, or the playing album / track on it.
function eqTargetBar(zone, output) {
  const np = zone.now_playing;
  const local = np && np.track_id && !np.art_url;
  const tab = (t, label, sub) => h("button", { class: `eq-target${EQ.target === t ? " active" : ""}`, "data-target": t, disabled: t !== "speaker" && !local, "aria-pressed": String(EQ.target === t),
    title: t === "speaker" ? `${output.name}'s own EQ, for everything it plays` : local ? `The EQ for this ${t} on ${output.name} only` : "Play an album from your library in this zone",
    onclick: () => { if (EQ.target !== t) { EQ.target = t; render(); } } }, h("span", {}, label), sub ? h("span", { class: "small muted ellipsis" }, sub) : null);
  EQ.ui.targetInfo = h("div", { class: "eq-target-info small" });
  const bar = h("div", { class: "eq-targets" },
    h("div", { class: "eq-target-tabs", role: "group", "aria-label": "What the Equalizer changes" },
      tab("speaker", "Speaker", output.name), tab("album", "This album", local ? np.album : null), tab("track", "This track", local ? np.title : null)),
    EQ.ui.targetInfo);
  eqRefreshTarget();
  return bar;
}

/// Mode (added / instead), saved state and "Remove" for the album's / track's EQ.
function eqRefreshTarget() {
  const box = EQ.ui?.targetInfo;
  if (!box) return;
  if (!EQ.item) { box.replaceChildren(); box.hidden = true; return; }
  box.hidden = false;
  const name = S.outputs.find((o) => o.id === EQ.outputId)?.name || "this speaker";
  const mode = (m, label) => h("label", { class: "wf-opt" }, h("input", { type: "radio", name: "eq-mode", value: m, checked: (EQ.mode || "add") === m,
    onchange: () => { EQ.mode = m; EQ.saved = false; eqRefreshTop(); eqSave(); } }), h("span", {}, label));
  box.replaceChildren(...[
    h("span", { class: "eq-target-what" }, EQ.assign ? `This ${EQ.item.kind}'s EQ on ${name} — changes are saved for it as you go.` : `No EQ for this ${EQ.item.kind} on ${name} yet — change the curve and it's saved for it.`),
    mode("add", "Added to the speaker's own EQ"), mode("replace", "Instead of the speaker's own EQ"),
    EQ.forWhom ? h("label", { class: "eq-whose" }, h("span", { class: "small muted" }, "For "), h("select", { class: "select small", "aria-label": "For whom", "data-field": "for",
      onchange: (e) => { EQ.forWhom = e.target.value; render(); } },
      h("option", { value: "everyone", selected: EQ.forWhom === "everyone" }, "everyone"), h("option", { value: "me", selected: EQ.forWhom === "me" }, "me (when I play it)"))) : null,
    EQ.assign ? h("button", { class: "btn ghost small danger", onclick: async () => {
      const it = EQ.item;
      if (await attempt(() => api(`/eq/assignments?${it.kind}_id=${it.id}&output_id=${encodeURIComponent(EQ.outputId)}${EQ.forWhom ? `&for=${EQ.forWhom}` : ""}`, { method: "DELETE" }).then(() => true), `EQ removed from this ${it.kind}`)) { EQFOR.clear(); render(); }
    } }, icon("x"), `Remove this ${EQ.item.kind}'s EQ`) : null].filter(Boolean));
}

async function eqCopyToZone() {
  const z = S.zones.get(EQ.zoneId);
  if (!z) return;
  await attempt(() => Promise.all(z.outputs.map((o) => api(`/outputs/${encodeURIComponent(o.id)}/eq`, { method: "PUT", body: EQ.eq }))),
    `EQ copied to ${z.outputs.length} speakers`);
}

function eqRefreshTop() {
  const u = EQ.ui, e = EQ.eq;
  if (!u) return;
  u.power.className = `eq-power${e.enabled ? " on" : ""}`;
  u.power.textContent = e.enabled ? "EQ on" : "Bypassed";
  u.preamp.value = e.preamp_db;
  setRangeFill(u.preamp);
  const eff = eqPreamp(e, EQ.rate);
  const mode = eqLevel(e);
  u.preampVal.textContent = mode === "manual" ? fmtDb(e.preamp_db) : `${fmtDb(e.preamp_db)} (${fmtDb(eff)})`;
  u.preampVal.title = mode === "matched" ? `${fmtDb(eff - e.preamp_db)} to stay equally loud` : mode === "safe" ? "lowered by the largest boost" : "";
  u.auto.value = mode;
  u.status.textContent = EQ.saved ? (EQ.item ? (EQ.assign ? `Saved for this ${EQ.item.kind}` : "") : "Saved") : "Saving…";
}

function eqRefreshControls() {
  eqRefreshTop();
  const e = EQ.eq;
  const cards = e.bands.map((b, i) => {
    const num = (label, key, min, max, step, fmt) => {
      const inp = h("input", { type: "number", min, max, step, value: +b[key].toFixed(key === "freq" ? 0 : 2), "aria-label": label });
      inp.addEventListener("change", () => eqSet((x) => { x.bands[i][key] = Math.min(max, Math.max(min, +inp.value || 0)); }));
      return h("label", { class: "eq-field" }, h("span", {}, label), inp, fmt ? h("span", { class: "muted small" }, fmt) : null);
    };
    const kind = h("select", { "aria-label": "Filter type" }, EQ_KINDS.map(([k, l]) => h("option", { value: k, selected: k === b.kind }, l)));
    kind.addEventListener("change", () => eqSet((x) => { x.bands[i].kind = kind.value; }));
    const on = h("input", { type: "checkbox", checked: b.enabled, "aria-label": "Band on" });
    on.addEventListener("change", () => eqSet((x) => { x.bands[i].enabled = on.checked; }));
    return h("div", { class: `eq-band${i === EQ.sel ? " sel" : ""}${b.enabled ? "" : " off"}`, style: { "--c": EQ_COLORS[i % EQ_COLORS.length] },
      onclick: (ev) => { if (ev.target.closest("input, select, button")) return; EQ.sel = i; eqRefreshControls(); } },
    h("div", { class: "eq-band-head" }, h("span", { class: "eq-badge" }, i + 1), kind, h("span", { class: "grow" }), on,
      h("button", { class: "icon-btn sm", title: "Remove band", onclick: () => eqSet((x) => { x.bands.splice(i, 1); EQ.sel = Math.max(0, Math.min(EQ.sel, x.bands.length - 1)); }) }, icon("x"))),
    num("Freq", "freq", 10, 24000, 1, "Hz"),
    isCut(b.kind) ? null : num("Gain", "gain_db", -24, 24, 0.5, "dB"),
    num("Width (Q)", "q", 0.1, 18, 0.05));
  });
  EQ.ui.bands.replaceChildren(...[...cards,
    e.bands.length < EQ_MAX_BANDS ? h("button", { class: "eq-add", onclick: () => eqSet((x) => { x.bands.push(band("peak", 1000)); EQ.sel = x.bands.length - 1; }) }, icon("plus"), "Add band") : null].filter(Boolean));
}

// ----- spectrum stream -----
function eqConnect(zoneId) {
  if (EQ.ws && EQ.wsZone === zoneId && EQ.ws.readyState <= 1) return;
  eqDisconnect();
  EQ.wsZone = zoneId;
  EQ.spec = null;
  const ws = new WebSocket(`${location.protocol === "https:" ? "wss" : "ws"}://${location.host}/api/zones/${zoneId}/spectrum`);
  EQ.ws = ws;
  ws.onmessage = (ev) => {
    let m; try { m = JSON.parse(ev.data); } catch { return; }
    if (m.type === "init") {
      const centers = m.edges.slice(0, -1).map((lo, i) => Math.sqrt(lo * m.edges[i + 1]));
      const n = centers.length;
      EQ.rate = m.rate;
      EQ.spec = { edges: m.edges, centers, target: new Float32Array(n).fill(-96), shown: new Float32Array(n).fill(-96), peaks: new Float32Array(n).fill(-96), peakAt: new Float64Array(n), last: 0, peakDb: -96, rmsDb: -96 };
      eqRefreshTop();
    } else if (m.type === "frame" && EQ.spec) {
      EQ.spec.target.set(m.bands);
      EQ.spec.last = performance.now();
      EQ.spec.peakDb = m.peak_db;
      EQ.spec.rmsDb = m.rms_db;
    }
  };
  ws.onclose = () => { if (EQ.ws === ws) { EQ.ws = null; if (route().name === "eq") setTimeout(() => route().name === "eq" && eqConnect(EQ.zoneId), 1500); } };
}
function eqDisconnect() {
  const ws = EQ.ws;
  EQ.ws = null;
  if (ws) try { ws.close(); } catch { /* already closed */ }
}
function eqLeave() {
  eqDisconnect();
  cancelAnimationFrame(EQ.raf);
  EQ.ui = null;
}

// ----- canvas geometry -----
const EQ_F0 = 20, EQ_F1 = 20000, EQ_DB = 18, SPEC_FLOOR = -90;
function eqGeom() {
  const c = EQ.canvas, w = c.clientWidth || 800, hgt = c.clientHeight || 320;
  return { w, h: hgt, l: 40, r: w - 12, t: 12, b: hgt - 24 };
}
const eqX = (g, f) => g.l + ((Math.log10(f) - Math.log10(EQ_F0)) / (Math.log10(EQ_F1) - Math.log10(EQ_F0))) * (g.r - g.l);
const eqF = (g, x) => Math.pow(10, Math.log10(EQ_F0) + ((x - g.l) / (g.r - g.l)) * (Math.log10(EQ_F1) - Math.log10(EQ_F0)));
const eqY = (g, db) => g.t + ((EQ_DB - db) / (2 * EQ_DB)) * (g.b - g.t);
const eqDbAt = (g, y) => EQ_DB - ((y - g.t) / (g.b - g.t)) * 2 * EQ_DB;
const specY = (g, db) => g.b - ((Math.max(SPEC_FLOOR, Math.min(0, db)) - SPEC_FLOOR) / -SPEC_FLOOR) * (g.b - g.t);

function eqResize() {
  const c = EQ.canvas;
  if (!c) return;
  const dpr = window.devicePixelRatio || 1;
  c.width = Math.round((c.clientWidth || 800) * dpr);
  c.height = Math.round((c.clientHeight || 320) * dpr);
}
addEventListener("resize", () => { if (route().name === "eq") eqResize(); });

function eqHandlePos(g, b) {
  const y = isCut(b.kind) ? eqY(g, 0) : eqY(g, Math.max(-EQ_DB, Math.min(EQ_DB, b.gain_db)));
  return { x: eqX(g, Math.max(EQ_F0, Math.min(EQ_F1, b.freq))), y };
}
function eqHit(g, x, y) {
  let best = -1, bd = 18 * 18;
  EQ.eq.bands.forEach((b, i) => {
    const p = eqHandlePos(g, b), d = (p.x - x) ** 2 + (p.y - y) ** 2;
    if (d < bd) { bd = d; best = i; }
  });
  return best;
}

function eqWireCanvas(c) {
  const pos = (ev) => { const r = c.getBoundingClientRect(); return { x: ev.clientX - r.left, y: ev.clientY - r.top }; };
  c.addEventListener("pointerdown", (ev) => {
    const g = eqGeom(), p = pos(ev), i = eqHit(g, p.x, p.y);
    if (i < 0) return;
    EQ.sel = i;
    EQ.drag = { i, id: ev.pointerId };
    try { c.setPointerCapture(ev.pointerId); } catch { /* jsdom */ }
    eqRefreshControls();
    ev.preventDefault();
  });
  c.addEventListener("pointermove", (ev) => {
    const g = eqGeom(), p = pos(ev);
    if (!EQ.drag) { EQ.hover = eqHit(g, p.x, p.y); c.style.cursor = EQ.hover >= 0 ? "grab" : "crosshair"; return; }
    const b = EQ.eq.bands[EQ.drag.i];
    eqSet((e) => {
      b.freq = Math.round(Math.max(EQ_F0, Math.min(EQ_F1, eqF(g, p.x))));
      if (!isCut(b.kind)) b.gain_db = Math.round(Math.max(-EQ_DB, Math.min(EQ_DB, eqDbAt(g, p.y))) * 2) / 2;
    }, false);
    c.style.cursor = "grabbing";
  });
  const end = () => { if (EQ.drag) { EQ.drag = null; eqRefreshControls(); } };
  c.addEventListener("pointerup", end);
  c.addEventListener("pointercancel", end);
  c.addEventListener("dblclick", (ev) => {
    const g = eqGeom(), p = pos(ev);
    const i = eqHit(g, p.x, p.y);
    if (i >= 0) return eqSet((e) => { e.bands[i].enabled = !e.bands[i].enabled; });
    if (EQ.eq.bands.length >= EQ_MAX_BANDS) return toast(`At most ${EQ_MAX_BANDS} bands`, true);
    eqSet((e) => {
      e.bands.push(band("peak", Math.round(eqF(g, p.x)), Math.round(eqDbAt(g, p.y) * 2) / 2));
      EQ.sel = e.bands.length - 1;
    });
  });
  c.addEventListener("wheel", (ev) => {
    const g = eqGeom(), p = pos(ev);
    let i = eqHit(g, p.x, p.y);
    if (i < 0) i = EQ.sel;
    const b = EQ.eq.bands[i];
    if (!b) return;
    ev.preventDefault();
    EQ.sel = i;
    eqSet(() => { b.q = Math.round(Math.max(0.1, Math.min(18, b.q * Math.exp(-ev.deltaY * 0.002))) * 100) / 100; }, false);
    clearTimeout(eqWireCanvas.t);
    eqWireCanvas.t = setTimeout(eqRefreshControls, 250);
  }, { passive: false });
}

document.addEventListener("keydown", (ev) => {
  if (route().name !== "eq" || !EQ.eq || ev.target.closest?.("input, select, textarea") || ev.ctrlKey || ev.metaKey || ev.altKey) return;
  const b = EQ.eq.bands[EQ.sel];
  const k = ev.key;
  if (k === "b" || k === "B") return eqSet((e) => { e.enabled = !e.enabled; });
  if (!b) return;
  if (k === "ArrowUp" || k === "ArrowDown") { ev.preventDefault(); if (!isCut(b.kind)) eqSet(() => { b.gain_db = Math.max(-24, Math.min(24, b.gain_db + (k === "ArrowUp" ? 0.5 : -0.5))); }); }
  else if ((k === "ArrowLeft" || k === "ArrowRight") && !ev.shiftKey) { ev.preventDefault(); eqSet(() => { b.freq = Math.round(Math.max(10, Math.min(24000, b.freq * Math.pow(2, (k === "ArrowRight" ? 1 : -1) / 12)))); }); }
  else if (k === "Delete" || k === "Backspace") eqSet((e) => { e.bands.splice(EQ.sel, 1); EQ.sel = Math.max(0, Math.min(EQ.sel, e.bands.length - 1)); });
  else if (k === "Tab" && ev.target === EQ.canvas && EQ.eq.bands.length) { ev.preventDefault(); EQ.sel = (EQ.sel + (ev.shiftKey ? -1 : 1) + EQ.eq.bands.length) % EQ.eq.bands.length; eqRefreshControls(); }
});

// ----- drawing -----
function eqColors() {
  const cs = getComputedStyle(document.documentElement);
  const v = (n, d) => (cs.getPropertyValue(n) || "").trim() || d;
  return { text3: v("--text-3", "#888"), line: v("--line", "#333"), accent: v("--accent", "#e8743b"), accent2: v("--accent-2", "#4dabf7"), text: v("--text", "#eee"), danger: v("--danger", "#e03131") };
}

/// Colour with alpha; theme colours are usually hex, anything else is used as is.
function hexA(c, a) {
  let m = /^#([0-9a-f]{3})$/i.exec(c);
  if (m) c = "#" + [...m[1]].map((x) => x + x).join("");
  m = /^#([0-9a-f]{2})([0-9a-f]{2})([0-9a-f]{2})/i.exec(c);
  return m ? `rgba(${parseInt(m[1], 16)},${parseInt(m[2], 16)},${parseInt(m[3], 16)},${a})` : c;
}

let eqLastT = 0;
function eqFrame(t) {
  if (route().name !== "eq" || !EQ.canvas?.isConnected) return eqLeave();
  EQ.raf = requestAnimationFrame(eqFrame);
  const dt = Math.min(0.1, (t - (eqLastT || t)) / 1000);
  eqLastT = t;
  const sp = EQ.spec;
  const live = sp && performance.now() - sp.last < 1200;
  if (sp) {
    for (let i = 0; i < sp.target.length; i++) {
      const target = live ? sp.target[i] : -96;
      sp.shown[i] = target > sp.shown[i] ? sp.shown[i] + (target - sp.shown[i]) * 0.55 : Math.max(target, sp.shown[i] - 48 * dt);
      if (sp.shown[i] >= sp.peaks[i]) { sp.peaks[i] = sp.shown[i]; sp.peakAt[i] = t; }
      else if (t - sp.peakAt[i] > 700) sp.peaks[i] = Math.max(-96, sp.peaks[i] - 30 * dt);
    }
  }
  if (EQ.ui) EQ.ui.idle.style.opacity = live ? "0" : "1";
  eqDraw(live);
  eqMeters(live);
}

function eqMeters(live) {
  const u = EQ.ui, sp = EQ.spec;
  if (!u) return;
  const pct = (db) => `${Math.max(0, Math.min(100, ((db + 60) / 60) * 100))}%`;
  const inDb = live ? sp.peakDb : -96;
  let boost = 0;
  if (EQ.eq.enabled && live) {
    // Estimate the output peak: where the song has energy, how much does the EQ lift it?
    let worst = -Infinity;
    sp.centers.forEach((f, i) => { if (sp.shown[i] > sp.peakDb - 18) worst = Math.max(worst, eqResponse(EQ.eq, f, EQ.rate)); });
    boost = (isFinite(worst) ? worst : 0) + eqPreamp(EQ.eq, EQ.rate);
  }
  const outDb = inDb + boost;
  u.meterIn.style.height = pct(inDb);
  u.meterOut.style.height = pct(outDb);
  u.meterOut.classList.toggle("hot", outDb > -1);
  u.clip.classList.toggle("show", live && outDb > 0);
  if (live) {
    let loud = 0;
    sp.shown.forEach((v, i) => { if (v > sp.shown[loud]) loud = i; });
    u.readout.textContent = `Loudest: ${fmtHz(sp.centers[loud])}`;
  } else u.readout.textContent = "";
}

function eqDraw(live) {
  const c = EQ.canvas, ctx = c.getContext?.("2d");
  if (!ctx) return;
  const dpr = window.devicePixelRatio || 1, g = eqGeom(), col = eqColors(), e = EQ.eq, rate = EQ.rate;
  ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
  ctx.clearRect(0, 0, g.w, g.h);
  ctx.font = "11px system-ui, sans-serif";
  // grid
  ctx.strokeStyle = col.line; ctx.fillStyle = col.text3; ctx.lineWidth = 1;
  for (const f of [20, 50, 100, 200, 500, 1000, 2000, 5000, 10000, 20000]) {
    const x = Math.round(eqX(g, f)) + 0.5;
    ctx.globalAlpha = 0.5; ctx.beginPath(); ctx.moveTo(x, g.t); ctx.lineTo(x, g.b); ctx.stroke(); ctx.globalAlpha = 1;
    ctx.textAlign = "center"; ctx.fillText(f >= 1000 ? `${f / 1000}k` : `${f}`, x, g.h - 7);
  }
  for (const d of [-18, -12, -6, 0, 6, 12, 18]) {
    const y = Math.round(eqY(g, d)) + 0.5;
    ctx.globalAlpha = d === 0 ? 0.9 : 0.4; ctx.beginPath(); ctx.moveTo(g.l, y); ctx.lineTo(g.r, y); ctx.stroke(); ctx.globalAlpha = 1;
    ctx.textAlign = "right"; ctx.fillText(`${d > 0 ? "+" : ""}${d}`, g.l - 6, y + 4);
  }
  const N = Math.max(120, Math.round((g.r - g.l) / 3));
  const freqs = Array.from({ length: N }, (_, i) => eqF(g, g.l + (i / (N - 1)) * (g.r - g.l)));
  const resp = freqs.map((f) => (e.enabled ? eqResponse(e, f, rate) : 0));
  const pre = e.enabled ? eqPreamp(e, rate) : 0;
  // spectrum (song) and after-EQ spectrum, interpolated between band centres
  const sp = EQ.spec;
  if (sp) {
    const specAt = (arr, f) => {
      const cs = sp.centers;
      if (f <= cs[0]) return arr[0];
      if (f >= cs[cs.length - 1]) return arr[cs.length - 1];
      let i = 1; while (cs[i] < f) i++;
      const a = Math.log(cs[i - 1]), b = Math.log(cs[i]), u = (Math.log(f) - a) / (b - a);
      return arr[i - 1] * (1 - u) + arr[i] * u;
    };
    const songY = freqs.map((f) => specY(g, specAt(sp.shown, f)));
    const grad = ctx.createLinearGradient(0, g.t, 0, g.b);
    grad.addColorStop(0, hexA(col.accent2, 0.67)); grad.addColorStop(1, hexA(col.accent2, 0.03));
    ctx.beginPath(); ctx.moveTo(g.l, g.b);
    freqs.forEach((f, i) => ctx.lineTo(eqX(g, f), songY[i]));
    ctx.lineTo(g.r, g.b); ctx.closePath(); ctx.fillStyle = grad; ctx.fill();
    // peak-hold dots
    ctx.fillStyle = col.accent2;
    sp.centers.forEach((f, i) => { if (sp.peaks[i] > SPEC_FLOOR + 3) ctx.fillRect(eqX(g, f) - 1, specY(g, sp.peaks[i]) - 1, 2, 2); });
    if (e.enabled && live) {
      ctx.beginPath();
      freqs.forEach((f, i) => { const y = specY(g, specAt(sp.shown, f) + resp[i] + pre); i ? ctx.lineTo(eqX(g, f), y) : ctx.moveTo(eqX(g, f), y); });
      ctx.strokeStyle = col.text; ctx.globalAlpha = 0.75; ctx.lineWidth = 1.5; ctx.stroke(); ctx.globalAlpha = 1;
    }
  }
  // selected band's own curve
  const selB = e.bands[EQ.sel];
  if (selB && selB.enabled && e.enabled) {
    const k = eqCoef(selB, rate);
    ctx.beginPath();
    freqs.forEach((f, i) => { const y = eqY(g, Math.max(-EQ_DB - 4, Math.min(EQ_DB + 4, eqMagDb(k, f, rate)))); i ? ctx.lineTo(eqX(g, f), y) : ctx.moveTo(eqX(g, f), y); });
    ctx.strokeStyle = EQ_COLORS[EQ.sel % EQ_COLORS.length]; ctx.globalAlpha = 0.6; ctx.setLineDash?.([4, 4]); ctx.lineWidth = 1.5; ctx.stroke();
    ctx.setLineDash?.([]); ctx.globalAlpha = 1;
  }
  // total EQ curve with glow and fill to 0 dB
  const y0 = eqY(g, 0);
  ctx.beginPath(); ctx.moveTo(g.l, y0);
  freqs.forEach((f, i) => ctx.lineTo(eqX(g, f), eqY(g, Math.max(-EQ_DB - 6, Math.min(EQ_DB + 6, resp[i])))));
  ctx.lineTo(g.r, y0); ctx.closePath();
  ctx.fillStyle = hexA(col.accent, 0.13); ctx.fill();
  ctx.beginPath();
  freqs.forEach((f, i) => { const y = eqY(g, Math.max(-EQ_DB - 6, Math.min(EQ_DB + 6, resp[i]))); i ? ctx.lineTo(eqX(g, f), y) : ctx.moveTo(eqX(g, f), y); });
  ctx.strokeStyle = e.enabled ? col.accent : col.text3; ctx.lineWidth = 3; ctx.shadowColor = col.accent; ctx.shadowBlur = e.enabled ? 12 : 0;
  ctx.stroke(); ctx.shadowBlur = 0;
  // handles: pulse with the music in their part of the spectrum
  e.bands.forEach((b, i) => {
    const p = eqHandlePos(g, b), color = EQ_COLORS[i % EQ_COLORS.length];
    let energy = 0;
    if (sp && live) {
      let j = 0; while (j < sp.centers.length - 1 && sp.centers[j] < b.freq) j++;
      energy = Math.max(0, (sp.shown[j] + 60) / 60);
    }
    const r = (i === EQ.sel ? 11 : 9) + energy * 5;
    ctx.globalAlpha = b.enabled && e.enabled ? 1 : 0.35;
    ctx.beginPath(); ctx.arc(p.x, p.y, r + 4, 0, Math.PI * 2); ctx.fillStyle = hexA(color, 0.2); ctx.fill();
    ctx.beginPath(); ctx.arc(p.x, p.y, r, 0, Math.PI * 2); ctx.fillStyle = color; ctx.fill();
    if (i === EQ.sel || i === EQ.hover) { ctx.lineWidth = 2; ctx.strokeStyle = col.text; ctx.stroke(); }
    ctx.fillStyle = "#111"; ctx.textAlign = "center"; ctx.font = "bold 11px system-ui, sans-serif";
    ctx.fillText(String(i + 1), p.x, p.y + 4);
    ctx.globalAlpha = 1;
  });
  // tooltip for the dragged / selected band
  const tb = e.bands[EQ.drag ? EQ.drag.i : EQ.hover >= 0 ? EQ.hover : -1];
  if (tb) {
    const p = eqHandlePos(g, tb);
    const label = `${fmtHz(tb.freq)}${isCut(tb.kind) ? "" : " · " + fmtDb(tb.gain_db)} · Q ${tb.q.toFixed(2)}`;
    ctx.font = "12px system-ui, sans-serif";
    const w = (ctx.measureText?.(label).width || 120) + 14;
    const x = Math.min(g.r - w, Math.max(g.l, p.x - w / 2)), y = p.y < g.t + 40 ? p.y + 22 : p.y - 38;
    ctx.fillStyle = "rgba(0,0,0,.75)"; ctx.fillRect(x, y, w, 22);
    ctx.fillStyle = "#fff"; ctx.textAlign = "left"; ctx.fillText(label, x + 7, y + 15);
  }
}

// ---------- floating detail panels ----------
const userLang = () => (navigator.language || "en").slice(0, 2);
const fmtBytes = (n) => (n >= 1 << 30 ? `${(n / (1 << 30)).toFixed(2)} GB` : n >= 1 << 20 ? `${(n / (1 << 20)).toFixed(1)} MB` : `${Math.max(1, Math.round(n / 1024))} KB`);
const CODEC_NAME = { Flac: "FLAC", Mpeg: "MP3", Mp4: "AAC/ALAC", Aac: "AAC", Vorbis: "Vorbis", Opus: "Opus", Wav: "WAV", Aiff: "AIFF", WavPack: "WavPack", Ape: "APE" };
const codecLabel = (c) => CODEC_NAME[c] || c;
const chLabel = (n) => ({ 1: "Mono", 2: "Stereo", 6: "5.1", 8: "7.1" })[n] || `${n} ch`;

let modalClose = null;
/// Open a floating panel; returns its body element. Esc, the close button or a click outside close it.
function modal(build, cls = "", onClose = null) {
  closeModal();
  const root = h("div", { class: "modal-root" });
  const panel = h("div", { class: `modal ${cls}`, role: "dialog", "aria-modal": "true" });
  const close = h("button", { class: "icon-btn modal-x", title: "Close (Esc)", onclick: closeModal }, icon("x"));
  root.append(h("div", { class: "modal-backdrop", onclick: closeModal }), panel);
  panel.append(close);
  build(panel);
  document.body.append(root);
  const prevFocus = document.activeElement;
  close.focus();
  const onKey = (e) => { if (e.key === "Escape") { e.stopPropagation(); closeModal(); } };
  document.addEventListener("keydown", onKey, true);
  modalClose = () => { document.removeEventListener("keydown", onKey, true); root.remove(); prevFocus?.focus?.(); onClose?.(); };
  return panel;
}
function closeModal() { const c = modalClose; modalClose = null; c?.(); }
addEventListener("hashchange", closeModal);

const kv = (rows) => h("dl", { class: "kv" }, rows.filter((r) => r && r[1] != null && r[1] !== "" && !(Array.isArray(r[1]) && !r[1].length))
  .map(([k, v]) => [h("dt", {}, k), h("dd", {}, v)]));
function copyable(text) {
  return h("span", { class: "copyable" }, h("code", { class: "path" }, text),
    h("button", { class: "icon-btn sm", title: "Copy", onclick: async () => {
      try { await navigator.clipboard.writeText(text); toast("Copied"); } catch { toast("Copy not available here", true); }
    } }, icon("copy")));
}
function tabs(defs) {
  const bar = h("div", { class: "tabs modal-tabs", role: "tablist" });
  const body = h("div", { class: "tab-body" });
  const pick = (i) => {
    [...bar.children].forEach((b, j) => { b.classList.toggle("active", i === j); b.setAttribute("aria-selected", String(i === j)); });
    body.replaceChildren(h("div", { class: "loading" }, "Loading…"));
    Promise.resolve(defs[i][1]()).then((n) => body.replaceChildren(...[n].flat(Infinity).filter(Boolean)))
      .catch((e) => body.replaceChildren(h("div", { class: "muted" }, e.message)));
  };
  defs.forEach(([label], i) => bar.append(h("a", { href: "#", role: "tab", onclick: (e) => { e.preventDefault(); pick(i); } }, label)));
  pick(0);
  return [bar, body];
}
const ext = (url, label) => h("a", { href: url, target: "_blank", rel: "noopener noreferrer", class: "ext" }, label);
const LINK_LABEL = { "official homepage": "Website", bandcamp: "Bandcamp", discogs: "Discogs", allmusic: "AllMusic", "last.fm": "Last.fm", songkick: "Songkick" };
const chips = (list) => (list?.length ? h("div", { class: "chips" }, list.map((g) => h("span", { class: "chip" }, g))) : null);

function wikiBlock(s) {
  if (!s) return null;
  return h("div", { class: "wiki" },
    s.description ? h("div", { class: "small muted" }, s.description) : null,
    h("p", {}, s.extract),
    h("div", { class: "small" }, ext(s.url, `Read more on Wikipedia${s.lang && s.lang !== userLang() ? ` (${s.lang})` : ""}`)));
}

async function openAlbumDetail(albumId) {
  const body = modal((p) => p.append(h("div", { class: "loading" }, "Loading…")), "album-detail");
  let d;
  try { d = await api(`/albums/${albumId}/details`); } catch (e) { body.replaceChildren(h("div", { class: "muted" }, e.message)); return; }
  const { album, details: x } = d;
  const big = art(album.id, album.title, "detail-art");
  big.title = "Click to enlarge";
  big.addEventListener("click", () => big.classList.toggle("zoom"));
  const about = h("div", { class: "about" }, d.online_info ? h("div", { class: "loading" }, "Looking up album information… (the first time takes a few seconds)") : null);
  const rg = x?.replaygain;
  body.replaceChildren(h("button", { class: "icon-btn modal-x", title: "Close (Esc)", onclick: closeModal }, icon("x")),
    h("div", { class: "detail-grid" },
      big,
      h("div", { class: "detail-main" },
        h("div", { class: "kicker" }, "Album"),
        h("h2", {}, album.title),
        h("div", { class: "by" }, h("a", { href: `#/artist/${album.artist_id}` }, album.artist), album.year ? ` · ${album.year}` : ""),
        x ? [
          h("div", { class: "section-title" }, "Files"),
          kv([
            ["Folder", x.folder ? copyable(x.folder) : null],
            ["Tracks", `${album.track_count}${x.discs > 1 ? ` on ${x.discs} discs` : ""}`],
            ["Length", fmtLong(x.duration_ms)],
            ["Size", fmtBytes(x.total_size)],
            ["Artwork", x.art_source ? `${{ folder: "Image in the folder", embedded: "Embedded in the files", online: "Cover Art Archive" }[x.art_source]}${x.art_detail && x.art_source !== "online" ? ` (${x.art_detail})` : ""}` : "None"],
          ]),
          h("div", { class: "section-title" }, "Audio"),
          kv([
            ["Format", x.codecs.map(codecLabel).join(", ")],
            ["Sample rate", x.sample_rates.map(fmtRate).join(", ")],
            ["Bit depth", x.bit_depths.length ? x.bit_depths.map((b) => `${b}-bit`).join(", ") : null],
            ["Channels", x.channels.map(chLabel).join(", ")],
            ["Avg. bitrate", x.avg_bitrate_kbps ? `${x.avg_bitrate_kbps} kbit/s` : null],
            ["ReplayGain", rg ? [rg.album_gain && `album ${rg.album_gain}`, rg.album_peak && `peak ${rg.album_peak}`].filter(Boolean).join(" · ") || `track ${rg.track_gain}` : null],
            ["Genre", x.genres.join(", ")],
          ]),
        ] : null,
        about)));
  if (!d.online_info) return;
  try {
    const info = await api(`/albums/${albumId}/info?lang=${userLang()}`);
    if (!about.isConnected) return;
    if (!info.found) return about.replaceChildren(h("div", { class: "small muted" }, "No online information found for this album."));
    about.replaceChildren(
      h("div", { class: "section-title" }, "About"),
      kv([["Released", info.first_release], ["Type", [info.type, ...(info.secondary_types || [])].filter(Boolean).join(", ")]]),
      chips(info.genres),
      wikiBlock(info.summary),
      h("div", { class: "links small" }, ext(info.musicbrainz, "MusicBrainz"), (info.links || []).map((l) => ext(l.url, LINK_LABEL[l.type] || l.type))));
  } catch (e) {
    if (about.isConnected) about.replaceChildren(h("div", { class: "small muted" }, `Album information unavailable: ${e.message}`));
  }
}

// ---------- how music came into the library ----------
const ORIGIN_ICON = { recording: "record", rip: "album", import: "inbox", files: "list" };
const ORIGIN_SHORT = { recording: "recorded", rip: "ripped", import: "imported", files: "added as files" };
const originDate = (ms) => (ms ? new Date(ms).toLocaleDateString([], { day: "numeric", month: "short", year: "numeric" }) : "");
/// "Recorded from Turntable (Living room Pi) · 26 Nov 2026"
function originText(o) {
  const d = o.detail || {};
  const when = originDate(o.added_at);
  const what = {
    recording: `Recorded from ${d.input_name || (o.source || "an input").replace(/, \d.*$/, "")}${d.device && d.input_name && !d.input_name.includes(d.device) ? ` (${d.device})` : ""}`,
    rip: `Ripped from a CD${d.drive ? ` in ${d.drive}` : ""}`,
    import: "Imported in Review",
    files: "Added as files",
  }[o.kind] || o.kind;
  return [what, when].filter(Boolean).join(" · ");
}
function originTitle(o) {
  const d = o.detail || {};
  return [d.imported_by ? `imported by ${d.imported_by}` : o.kind === "rip" && d.imported_by === null ? "imported by Hearth (it was sure)" : null,
    d.discid ? `MusicBrainz disc ID ${d.discid}` : null, d.stopped ? `stopped: ${d.stopped}` : null].filter(Boolean).join(" · ") || null;
}
function originRows(o) {
  const d = o.detail || {}, t = d.track || {};
  return kv([
    ["How", originText(o)],
    ["Source", o.source || null],
    ["Device", d.device || null],
    ["Disc ID", d.discid ? copyable(d.discid) : null],
    ["AccurateRip", t.text || (o.kind === "rip" && d.accuraterip === false ? "the disc isn't in AccurateRip" : null)],
    ["Imported by", d.imported_by || (o.kind === "rip" && d.imported_by === null ? "Hearth, by itself (it was sure)" : null)],
  ]);
}

async function openTrackDetail(trackId) {
  const body = modal((p) => p.append(h("div", { class: "loading" }, "Loading…")), "track-detail");
  let d;
  try { d = await api(`/tracks/${trackId}/details`); } catch (e) { body.replaceChildren(h("div", { class: "muted" }, e.message)); return; }
  const { track: t, details: x } = d;
  const rg = x.replaygain;
  body.replaceChildren(...[h("button", { class: "icon-btn modal-x", title: "Close (Esc)", onclick: closeModal }, icon("x")),
    h("div", { class: "kicker" }, "Track"),
    h("h2", {}, t.title),
    h("div", { class: "by" }, t.artist, " · ", h("a", { href: `#/album/${t.album_id}` }, t.album)),
    h("div", { class: "section-title" }, "File"),
    kv([
      ["Path", copyable(x.path)],
      ["Size", fmtBytes(x.size)],
      ["Modified", x.modified ? new Date(x.modified * 1000).toLocaleString() : null],
      ["Position", [t.disc_no && `disc ${t.disc_no}`, t.track_no && `track ${t.track_no}`].filter(Boolean).join(", ")],
    ]),
    d.origin ? [h("div", { class: "section-title" }, "Came into the library"), originRows(d.origin)] : null,
    h("div", { class: "section-title" }, "Audio"),
    kv([
      ["Format", x.codec ? codecLabel(x.codec) : null],
      ["Length", fmtTime(x.duration_ms || t.duration_ms)],
      ["Sample rate", x.sample_rate ? fmtRate(x.sample_rate) : null],
      ["Bit depth", x.bit_depth ? `${x.bit_depth}-bit` : null],
      ["Channels", x.channels ? chLabel(x.channels) : null],
      ["Bitrate", x.audio_bitrate_kbps ? `${x.audio_bitrate_kbps} kbit/s` : null],
      ["ReplayGain", [rg.track_gain && `track ${rg.track_gain}`, rg.track_peak && `peak ${rg.track_peak}`, rg.album_gain && `album ${rg.album_gain}`].filter(Boolean).join(" · ")],
      ["Pictures", x.pictures ? `${x.pictures} embedded` : null],
    ]),
    d.analysis ? [h("div", { class: "section-title" }, "Analysis"), analysisRows(d.analysis, rg)] : null,
    x.tags.length ? [h("div", { class: "section-title" }, "Tags"), h("table", { class: "tag-table" }, h("tbody", {}, x.tags.map(([k, v]) => h("tr", {}, h("th", {}, k), h("td", {}, v)))))] : null,
  ].flat(Infinity).filter(Boolean));
}

/// Loudness and peaks measured by Hearth's audio analysis.
function analysisRows(a, rg) {
  const hasTags = rg && (rg.track_gain || rg.album_gain);
  const dB = (v) => (v == null ? null : `${v > 0 ? "+" : ""}${v.toFixed(1)} dB`);
  return kv([
    ["Loudness", a.lufs != null ? `${a.lufs.toFixed(1)} LUFS` : "silent"],
    ["Loudness range", a.lra != null ? `${a.lra.toFixed(1)} LU` : null],
    ["Peak", a.peak_db != null ? `${a.peak_db.toFixed(1)} dBFS (true peak ${a.true_peak_db?.toFixed(1)} dBFS)` : null],
    ["Album loudness", a.album_lufs != null ? `${a.album_lufs.toFixed(1)} LUFS` : null],
    ["Measured gain", a.measured_gain_db != null ? `${dB(a.measured_gain_db)}${hasTags ? " (the file's ReplayGain tags are used)" : " (used as ReplayGain: the file has no tags)"}` : null],
    ["Sound starts / ends", a.silence_start_ms != null ? `${fmtTime(a.silence_start_ms)} / ${fmtTime(a.silence_end_ms)}` : null],
    ["Tempo", a.bpm != null ? `${Math.round(a.bpm)} BPM` : null],
    ["Key", a.key ? `${a.key} (${a.camelot})` : null],
    ["Energy", a.energy != null ? `${Math.round(a.energy * 100)} %` : null],
    ["Danceability", a.danceability != null ? `${Math.round(a.danceability * 100)} %` : null],
    ["Moods", a.moods?.length ? a.moods.join(", ") : null],
  ]);
}

async function openArtistDetail(artistId, name) {
  modal((p) => {
    const pic = artistArt(artistId, name, "detail-artist");
    p.append(h("div", { class: "artist-detail-head" }, pic, h("div", {}, h("div", { class: "kicker" }, "Artist"), h("h2", {}, name))));
    const [bar, body] = tabs([
      ["Info", async () => {
        const i = await api(`/artists/${artistId}/info?lang=${userLang()}`);
        if (!i.found) return h("div", { class: "muted" }, "No information found for this artist.");
        const life = [i.begin && `${i.type === "Person" ? "Born" : "Formed"} ${i.begin}${i.begin_area ? ` in ${i.begin_area}` : ""}`,
          i.ended && i.end ? `${i.type === "Person" ? "Died" : "Disbanded"} ${i.end}` : null].filter(Boolean).join(" · ");
        return [
          kv([["Type", i.type], ["From", i.area || i.country], ["", life], ["Known as", i.disambiguation]]),
          chips(i.genres),
          wikiBlock(i.summary),
          i.members?.length ? [h("div", { class: "section-title" }, "Members"), h("ul", { class: "members" }, i.members.map((m) =>
            h("li", { class: m.ended ? "former" : "" }, h("strong", {}, m.name),
              h("span", { class: "small muted" }, [m.roles?.join(", "), [m.begin, m.ended ? m.end || "?" : "now"].filter(Boolean).join("–"), m.ended ? "former" : null].filter(Boolean).join(" · ")))))] : null,
          h("div", { class: "links small" }, ext(i.musicbrainz, "MusicBrainz"), (i.links || []).map((l) => ext(l.url, LINK_LABEL[l.type] || l.type))),
        ];
      }],
      ["News", async () => {
        const n = await api(`/artists/${artistId}/news?lang=${userLang()}`);
        const parts = [];
        if (n.releases.length) {
          parts.push(h("div", { class: "section-title" }, "Latest releases"), h("ul", { class: "news" }, n.releases.map((r) =>
            h("li", {}, h("a", { href: r.url, target: "_blank", rel: "noopener noreferrer" }, r.title),
              h("span", { class: "small muted" }, ` ${r.type || "Release"} · ${r.date}`), r.upcoming ? h("span", { class: "badge playing" }, "upcoming") : null))));
        }
        if (n.headlines.length) {
          parts.push(h("div", { class: "section-title" }, "In the news"), h("ul", { class: "news" }, n.headlines.map((x) =>
            h("li", {}, h("a", { href: x.url, target: "_blank", rel: "noopener noreferrer" }, x.title),
              h("div", { class: "small muted" }, [x.source, x.published && new Date(x.published).toLocaleDateString()].filter(Boolean).join(" · "))))));
          parts.push(h("div", { class: "small muted", style: { marginTop: "8px" } }, "Headlines from a Google News search for the artist's name; they can include unrelated results."));
        } else if (!n.headlines_enabled) {
          parts.push(h("div", { class: "small muted" }, "Headlines are turned off (artist_news in hearth.toml)."));
        }
        return parts.length ? parts : h("div", { class: "muted" }, "Nothing new found.");
      }],
    ]);
    p.append(bar, body);
  }, "artist-detail");
}

// ---------- now playing ----------
const NP = { ws: null, zone: null, spec: null, raf: 0, key: null, artist: new Map(), eq: null, eqFor: null };

function npArtistId(albumId) {
  if (!albumId) return Promise.resolve(null);
  if (!NP.artist.has(albumId)) NP.artist.set(albumId, api(`/albums/${albumId}`).then((r) => r.album.artist_id).catch(() => null));
  return NP.artist.get(albumId);
}

/// Accent colour from the cover: the average of its more saturated pixels.
function npCoverColor(img, el) {
  try {
    const c = document.createElement("canvas");
    c.width = c.height = 24;
    const ctx = c.getContext("2d");
    if (!ctx) return;
    ctx.drawImage(img, 0, 0, 24, 24);
    const d = ctx.getImageData(0, 0, 24, 24).data;
    let r = 0, g = 0, b = 0, n = 0;
    for (let i = 0; i < d.length; i += 4) {
      const mx = Math.max(d[i], d[i + 1], d[i + 2]), mn = Math.min(d[i], d[i + 1], d[i + 2]);
      if (mx - mn > 40 && mx > 60) { r += d[i]; g += d[i + 1]; b += d[i + 2]; n++; }
    }
    if (n > 8) el.style.setProperty("--np-accent", `rgb(${Math.round(r / n)},${Math.round(g / n)},${Math.round(b / n)})`);
  } catch { /* tainted or unavailable */ }
}

function renderNow() {
  const z = currentZone();
  if (z?.phone) { NP.ui = null; NP.key = null; return renderPhoneQueue(); }
  const np = shownItem(z);
  NP.key = np ? `${z.id}|${z.index}|${np.title}|${np.art_url || ""}` : `${z?.id}|none`;
  const root = h("div", { class: "np-view", "data-hide": LAYOUT_SLOTS.now.items.map(([id]) => id).filter((id) => !layoutHas("now", id)).join(" ") });
  const bg = h("div", { class: "np-bg" });
  root.append(bg, h("div", { class: "np-shade" }));
  if (!z || !np) {
    root.append(npViewButtons()); // the Display panel is there even when nothing plays
    root.append(h("div", { class: "np-empty" }, h("h2", {}, "Nothing playing"), h("p", { class: "muted" }, z ? `Pick an album to play in ${z.name}.` : "No zones available.")));
    show(root);
    return;
  }
  const local = !!np.album_id && !np.art_url;
  const cover = itemArt(np);
  cover.classList.add("np-cover");
  if (local) { cover.title = "Album details"; cover.addEventListener("click", () => openAlbumDetail(np.album_id)); }
  const img = cover.querySelector("img");
  const coverUrl = local ? albumArtUrl(np.album_id) : np.art_url;
  if (coverUrl) bg.style.backgroundImage = `url("${coverUrl}")`;
  // the cover's colour for the glow and the accents, unless the theme's is wanted
  if (img && npColors() === "cover") img.addEventListener("load", () => npCoverColor(img, root));
  if (local) npArtistId(np.album_id).then((aid) => {
    if (!aid || !bg.isConnected) return;
    const pic = document.createElement("img");
    pic.onload = () => { bg.style.backgroundImage = `url("/api/artists/${aid}/image")`; bg.classList.add("artist"); };
    pic.src = `/api/artists/${aid}/image`;
  });
  const live = isLive(np);
  const s = z.stream;
  const eqOn = z.outputs.some((o) => S.outputs.find((x) => x.id === o.id)?.eq_active);
  const quality = [
    live ? h("span", { class: "live-pill" }, "LIVE") : null,
    live && z.medium && z.input ? mediumChip(z.medium, "np-chip np-medium", (e) => {
      const id = z.input;
      if (id) mediumPicker(e.currentTarget, id, z.medium, (m) => attempt(() => api(`/inputs/${encodeURIComponent(id)}/medium`, { method: "PUT", body: { medium: m.id } })));
    }) : null,
    live && z.input ? recSlot(z.input, "np-rec") : null,
    np.recognized ? recChip(np.recognized) : null,
    np.listening ? h("span", { class: "np-chip rec-chip rec-listening", title: "Recognising the track with AcoustID: known once it has ended, then the next ones as they start" }, "Listening…") : null,
    z.external ? h("span", { class: "np-chip" }, z.external) : null,
    s && z.signal_path?.quality
      ? h("button", { class: `np-chip sp sp-${z.signal_path.quality}`, type: "button", title: "Signal path", onclick: (e) => openSignalPath(e.currentTarget, z.id) },
        spDot(z.signal_path.quality), `${fmtRate(s.sample_rate)} · ${SP_LABEL[z.signal_path.quality]}`)
      : s ? h("span", { class: `np-chip${s.bit_perfect ? " bp" : ""}` }, `${fmtRate(s.sample_rate)}${s.bit_perfect ? " · bit-perfect" : ""}`) : null,
    eqOn ? h("a", { class: "np-chip eq", href: `#/eq/${encodeURIComponent(z.outputs[0].id)}` }, "EQ on") : null,
  ];
  NP.ui = {
    pos: h("span", {}, "0:00"), dur: h("span", {}, live && !np.recognized?.duration_ms ? "LIVE" : fmtTime(np.duration_ms)), bar: h("div", { class: "np-progress-fill" }),
    wf: h("canvas", { class: "np-wf", "aria-hidden": "true" }),
    canvas: h("canvas", { class: "np-spectrum", "aria-hidden": "true" }), cover, root,
  };
  const progress = h("div", { class: `np-progress${(live && !np.recognized) || !np.duration_ms ? " live" : ""}${np.recognized ? " recognized" : ""}`, onclick: (e) => {
    if (live || !np.duration_ms) return;
    const r = e.currentTarget.getBoundingClientRect();
    control("seek", { position_ms: Math.round(((e.clientX - r.left) / (r.width || 1)) * np.duration_ms) });
  } }, NP.ui.bar, NP.ui.wf);
  const playing = z.state === "playing";
  const display = npDisplay();
  if (!(display === "vu" && KIOSK?.appliance)) root.append(npViewButtons());
  root.dataset.display = display;
  root.dataset.side = npSide();
  root.dataset.spectrum = npSpectrum();
  if (!NP.vu) NP.vu = Vu.meter(vuSettings());
  NP.vu.opts = vuSettings();
  const viz = Plugins.visualizer(display);
  if (viz && !viz.builtin) return npPluginView(root, viz, z, np);
  // a background visualizer keeps running across redraws of the usual view (a new track)
  if (!(NP.viz?.mode === "background" && display === "cover" && NP.viz.id === npBackground())) npDropViz();
  if (display === "vu") {
    // the cover's colour for the meter's accents, read from the picture without showing it
    if (coverUrl && npColors() === "cover") {
      const pic = document.createElement("img");
      pic.onload = () => npCoverColor(pic, root);
      pic.src = coverUrl;
    }
    // the VU view: only the meter, filling the view
    NP.ui.vu = h("canvas", { class: "np-vu-canvas", role: "img", "aria-label": `VU meter: ${np.title} · ${np.artist}` });
    root.append(h("div", { class: "np-vu", "data-style": vuSettings().style }, NP.ui.vu));
    show(root);
    npConnect(z.id);
    cancelAnimationFrame(NP.raf);
    NP.raf = requestAnimationFrame(npFrame);
    return;
  }
  NP.ui.vu = null;
  // a visualizer behind the usual view (instead of the blurred cover and the spectrum strip)
  const bgViz = npBackground() !== "cover" ? Plugins.visualizer(npBackground()) : null;
  if (bgViz && !bgViz.builtin) {
    root.dataset.background = "viz";
    let canvas = NP.viz?.id === bgViz.id && NP.viz.mode === "background" ? NP.viz.canvas : null;
    if (!canvas) {
      npDropViz();
      canvas = h("canvas", { class: "np-viz-canvas", "aria-hidden": "true" });
    }
    root.prepend(h("div", { class: "np-viz-bg", "data-viz": bgViz.id }, canvas));
    NP.ui.bgCanvas = canvas;
    NP.ui.bgViz = bgViz;
  } else if (NP.viz) npDropViz();
  root.append(h("div", { class: "np-main" },
    h("div", { class: "np-cover-wrap" }, h("div", { class: "np-glow" }), cover),
    h("div", { class: "np-info" },
      h("div", { class: "np-zone", title: zoneLabel(z) }, zoneIcon(z), h("span", { class: "np-zone-name" }, zoneLabel(z))),
      h("h1", { class: "np-title" }, np.title),
      h("div", { class: "np-artist" }, live ? (z.live_title || np.artist) : np.artist),
      np.album_id ? h("a", { class: "np-album", href: `#/album/${np.album_id}` }, np.album) : h("div", { class: "np-album" }, np.album),
      h("div", { class: "np-quality" }, quality),
      h("div", { class: "np-eq" }, itemEqChip(z)),
      h("div", { class: "np-session" }, sessionStrip(z, "in-np")),
      progress,
      h("div", { class: "np-times" }, NP.ui.pos, NP.ui.dur),
      h("div", { class: "np-controls" },
        h("button", { class: "icon-btn", title: "Previous", onclick: () => control("previous") }, icon("prev")),
        h("button", { class: "play big", title: "Play/Pause", onclick: () => control("play_pause") }, icon(playing ? "pause" : "play")),
        h("button", { class: "icon-btn", title: "Next", onclick: () => control("next") }, icon("next")),
        local ? h("button", { class: "icon-btn", title: "Album details", onclick: () => openAlbumDetail(np.album_id) }, icon("info")) : null,
        Plugins.slot("now.actions", { zone: z, item: np })),
      npPluginPanel(z, np)),
    npSidePanel(z, np)),
  // (a plain append would print a null as "null": the canvas and the plugin overlay may be missing)
  ...[NP.ui.canvas, npPluginOverlay(z, np)].filter(Boolean));
  show(root);
  const bgv = NP.ui.bgViz;
  npConnect(z.id, !!bgv && !!bgv.waveform && pluginMay(bgv.owner, "audio.waveform"));
  if (bgv && !NP.viz) {
    let inst = null;
    try { inst = bgv.create(NP.ui.bgCanvas, npFeed(bgv.owner), { mode: "background" }) || {}; } catch (e) { Plugins.reportError(bgv.owner, e); inst = { failed: true }; }
    NP.viz = { id: bgv.id, owner: bgv.owner, canvas: NP.ui.bgCanvas, inst, w: 0, h: 0, mode: "background" };
  }
  npLoadEq(z);
  cancelAnimationFrame(NP.raf);
  NP.raf = requestAnimationFrame(npFrame);
}

/// The Display panel of Now Playing: what this device shows (view, colours, the meter's look)
/// and what the other screens show (their own view, the appliance look), all in one place.
function openDisplayPanel(anchor) {
  popover(anchor, (pop) => {
    pop.classList.add("display-panel");
    pop.setAttribute("aria-label", "Display");
    const draw = async () => {
      const seg = (label, cls, items, cur, pick) => h("div", { class: "dp-row" }, h("span", { class: "dp-label" }, label),
        h("div", { class: `seg ${cls}`, role: "group", "aria-label": label }, items.map(([k, l]) => h("button", { type: "button", class: cur === k ? "on" : "", "data-value": k,
          onclick: () => { pick(k); draw(); } }, l))));
      const v = vuSettings();
      const here = [
        h("div", { class: "ph" }, KIOSK ? "This screen" : "This device"),
        seg("View", "dp-view", npDisplays(), npDisplay(), (k) => setNpDisplay(k)),
        seg("Colours", "dp-colors", [["cover", "From the cover"], ["theme", "From the theme"]], npColors(), (k) => setNpColors(k)),
        npDisplay() === "cover" ? [
          seg("Right side", "dp-side", NP_SIDES, npSide(), (k) => setNpSide(k)),
          npSide() === "next" ? seg("How many", "dp-next", [1, 2, 3, 4, 5, 6].map((n) => [String(n), String(n)]), String(npNextCount()), (k) => setNpNext(k)) : null,
          npBackgrounds().length > 1 ? seg("Background", "dp-background", npBackgrounds(), npBackground(), (k) => setNpBackground(k)) : null,
          npBackground() === "cover" ? seg("Spectrum", "dp-spectrum", NP_SPECTRA, npSpectrum(), (k) => setNpSpectrum(k)) : null,
          h("p", { class: "dp-note" }, "The right side shows on wide, short screens (like a Pi's bar display), in the expanded view."),
        ] : null,
        npDisplay() === "vu" || npSide() === "vu" ? [
          seg("Meter", "dp-style", Vu.STYLES, v.style, (k) => setVuSettings({ style: k })),
          seg("Lighting", "dp-light", Vu.LIGHTS, v.light, (k) => setVuSettings({ light: k })),
          seg("Channels", "dp-channels", [["stereo", "Left and right"], ["combined", "Combined"]], v.channels, (k) => setVuSettings({ channels: k })),
        ] : null,
        KIOSK?.view ? null : h("p", { class: "dp-note" }, "Kept in this device's appearance profile: devices on the same profile follow it."),
      ];
      pop.replaceChildren(...here.flat().filter(Boolean), h("div", { class: "ph" }, "Other screens"), h("div", { class: "dp-screens" }, h("div", { class: "dp-note" }, "…")));
      let list = [];
      try { list = (await api("/bridges")).filter((b) => !b.this_server && b.online && (b.features || []).includes("display")); } catch { /* offline */ }
      const box = pop.querySelector(".dp-screens");
      if (!box) return;
      box.replaceChildren(...(list.length ? list.map((b) => {
        const d = b.display || {};
        const viewSel = h("select", { "aria-label": `What ${b.name}'s screen shows` }, [["", "Like the profile"], ["cover", "Now Playing"], ["vu", "VU meter"]].map(([k, l]) => h("option", { value: k, selected: (d.view || "") === k }, l)));
        viewSel.addEventListener("change", () => putDisplay(b, { view: viewSel.value || null }, `${b.name}: ${viewSel.value === "vu" ? "VU meter" : viewSel.value === "cover" ? "Now Playing" : "like the profile"}`));
        const ap = h("input", { type: "checkbox", checked: d.appliance !== false, "aria-label": `Appliance look on ${b.name}` });
        ap.addEventListener("change", () => putDisplay(b, { appliance: ap.checked }, `${b.name}: appliance look ${ap.checked ? "on" : "off"}`));
        return h("div", { class: "dp-screen", "data-screen": b.id },
          h("span", { class: "dp-label ellipsis", title: b.name }, b.name), viewSel,
          h("label", { class: "dp-check", title: "The VU view fills that screen, edge to edge, without buttons" }, ap, h("span", {}, "Appliance")));
      }) : [h("div", { class: "dp-note" }, "No other screens. A Hearth Pi with a screen appears here.")]));
      // a change redraws Now Playing and with it this panel's button: stay at the new one
      if (!anchor.isConnected) anchor = document.querySelector(".np-view-btns .np-display-btn") || anchor;
      placePopover(pop, anchor);
    };
    draw();
  });
}

/// Expand (cover the whole window) and browser fullscreen toggles for the now playing view.
function npViewButtons() {
  const expanded = document.documentElement.classList.contains("np-expanded");
  const fs = !!document.fullscreenElement;
  const style = waveSource("now"), next = WAVE_SOURCES[(WAVE_SOURCES.findIndex(([k]) => k === style) + 1) % WAVE_SOURCES.length];
  return h("div", { class: "np-view-btns" },
    h("button", { class: "icon-btn np-display-btn", title: "Display: what this device and the other screens show (V, C)", "aria-haspopup": "dialog",
      "data-display": npDisplay(), onclick: (e) => openDisplayPanel(e.currentTarget) }, icon("vu")),
    h("button", { class: "icon-btn np-seekstyle", title: `Wave bar here: ${WAVE_SOURCES.find(([k]) => k === style)[1]} (click for ${next[1].toLowerCase()}, W)`, onclick: () => cycleWaveSource("now") }, icon("wave")),
    document.fullscreenEnabled ? h("button", { class: "icon-btn np-fs", title: fs ? "Exit full screen" : "Full screen", onclick: npToggleFullscreen }, icon("fullscreen")) : null,
    h("button", { class: "icon-btn np-expand", title: expanded ? "Restore (Esc)" : "Expand", onclick: () => npSetExpanded(!expanded) }, icon(expanded ? "collapse" : "expand")));
}
function npSetExpanded(on) {
  document.documentElement.classList.toggle("np-expanded", on);
  if (!on && document.fullscreenElement) document.exitFullscreen?.().catch(() => {});
  const old = NP.ui?.root.querySelector(".np-view-btns");
  if (old) old.replaceWith(npViewButtons());
  if (NP.ui) { const c = NP.ui.canvas; c.width = 0; } // re-measure the spectrum canvas
}
async function npToggleFullscreen() {
  try {
    if (document.fullscreenElement) await document.exitFullscreen();
    else { npSetExpanded(true); await document.documentElement.requestFullscreen(); }
  } catch { toast("Full screen isn't available here", true); }
}
document.addEventListener("fullscreenchange", () => {
  const old = NP.ui?.root.querySelector(".np-view-btns");
  if (old) old.replaceWith(npViewButtons());
});
document.addEventListener("keydown", (e) => {
  if (e.key === "Escape" && !modalClose && document.documentElement.classList.contains("np-expanded") && !document.fullscreenElement) npSetExpanded(false);
  if ((e.key === "f" || e.key === "F") && route().name === "now" && !e.target.closest?.("input, select, textarea") && !e.ctrlKey && !e.metaKey && !e.altKey) npSetExpanded(!document.documentElement.classList.contains("np-expanded"));
});
addEventListener("hashchange", () => { if (route().name !== "now") npSetExpanded(false); });
/** Next wave source for a place; the W key uses the place you're looking at. */
function cycleWaveSource(place) {
  const i = WAVE_SOURCES.findIndex(([k]) => k === waveSource(place));
  const [v, label] = WAVE_SOURCES[(i + 1) % WAVE_SOURCES.length];
  setWaveSource(place, v);
  toast(`${WAVE_PLACES.find(([p]) => p === place)[1]}: ${label}`);
  const seg = document.querySelector(`.seg.wave-source[data-place="${place}"]`);
  if (seg) for (const b of seg.querySelectorAll("button")) b.classList.toggle("on", b.dataset.source === v);
}
document.addEventListener("keydown", (e) => {
  if ((e.key === "w" || e.key === "W") && !e.target.closest?.("input, select, textarea, [contenteditable]") && !e.ctrlKey && !e.metaKey && !e.altKey) cycleWaveSource(route().name === "now" ? "now" : "bar");
  if ((e.key === "v" || e.key === "V") && route().name === "now" && !e.target.closest?.("input, select, textarea, [contenteditable]") && !e.ctrlKey && !e.metaKey && !e.altKey) {
    { const ds = npDisplays(); setNpDisplay(ds[(ds.findIndex(([k]) => k === npDisplay()) + 1) % ds.length][0]); }
  }
  if ((e.key === "c" || e.key === "C") && route().name === "now" && !e.target.closest?.("input, select, textarea, [contenteditable]") && !e.ctrlKey && !e.metaKey && !e.altKey) setNpColors(npColors() === "cover" ? "theme" : "cover");
});

/// Zone changes: rebuild only when the track (or zone) changed, otherwise patch in place.
/// The Now Playing EQ chip after what applies became known or changed.
function npRefreshEq() {
  const slot = NP.ui?.root?.querySelector(".np-eq");
  if (slot) slot.replaceChildren(...[itemEqChip(currentZone())].filter(Boolean));
}

function npOnZoneChange() {
  const z = currentZone(), np = shownItem(z);
  const key = np ? `${z.id}|${z.index}|${np.title}|${np.art_url || ""}` : `${z?.id}|none`;
  if (key !== NP.key || !NP.ui) return renderNow();
  // the queue changed but not the track (something added, moved, removed): redraw "Up next"
  if (npSide() === "next" && npNextKey(z) !== NP.nextKey) {
    const old = NP.ui.root.querySelector(".np-side");
    const fresh = npSidePanel(z, np);
    if (old && fresh) old.replaceWith(fresh);
  }
  const btn = NP.ui.root.querySelector(".np-controls .play");
  if (btn) btn.replaceChildren(icon(z.state === "playing" ? "pause" : "play"));
  const a = NP.ui.root.querySelector(".np-artist");
  if (a && isLive(np) && !np.recognized) a.textContent = z.live_title || np.artist;
}

async function npLoadEq(z) {
  const out = z.outputs[0];
  NP.eq = null;
  NP.eqFor = out?.id;
  if (!out || !S.outputs.find((x) => x.id === out.id)?.eq_active) return;
  try {
    const r = await api(`/outputs/${encodeURIComponent(out.id)}/eq`);
    if (NP.eqFor === out.id) NP.eq = r.eq;
  } catch { /* no EQ */ }
}

/// The live analysis of a zone; `pcm`: frames also carry the raw waveform (a visualizer that
/// reads it is shown).
function npConnect(zoneId, pcm = false) {
  if (NP.ws && NP.zone === zoneId && NP.wsPcm === pcm && NP.ws.readyState <= 1) return;
  npDisconnect();
  NP.zone = zoneId;
  NP.wsPcm = pcm;
  NP.pcm = null;
  const ws = new WebSocket(`${location.protocol === "https:" ? "wss" : "ws"}://${location.host}/api/zones/${zoneId}/spectrum${pcm ? "?pcm=1" : ""}`);
  NP.ws = ws;
  ws.onmessage = (ev) => {
    let m; try { m = JSON.parse(ev.data); } catch { return; }
    if (m.type === "init") {
      const centers = m.edges.slice(0, -1).map((lo, i) => Math.sqrt(lo * m.edges[i + 1]));
      NP.spec = { rate: m.rate, centers, target: new Float32Array(centers.length).fill(-96), shown: new Float32Array(centers.length).fill(-96), last: 0 };
    } else if (m.type === "frame" && NP.spec) {
      NP.spec.target.set(m.bands);
      NP.spec.last = performance.now();
      // per channel levels for the VU meter (servers before it send only peak_db/rms_db)
      NP.levels = Array.isArray(m.ch_rms_db) && m.ch_rms_db.length ? { rms: m.ch_rms_db, peak: m.ch_peak_db } : { rms: [m.rms_db], peak: [m.peak_db] };
      if (typeof m.pcm === "string" && m.pcm_samples > 0) {
        const bytes = pcmBytes(m.pcm);
        if (bytes.length === m.pcm_samples * 2) NP.pcm = { bytes, n: m.pcm_samples, last: performance.now() };
      }
    }
  };
  ws.onclose = () => { if (NP.ws === ws) { NP.ws = null; if (route().name === "now") setTimeout(() => route().name === "now" && currentZone() && npConnect(currentZone().id, NP.wsPcm), 1500); } };
}
function npDisconnect() { const ws = NP.ws; NP.ws = null; if (ws) try { ws.close(); } catch { /* closed */ } }
/** The base64 waveform of a spectrum frame → bytes (left block, then right; 128 = silence). */
function pcmBytes(b64) {
  try {
    const s = atob(b64);
    const out = new Uint8Array(s.length);
    for (let i = 0; i < s.length; i++) out[i] = s.charCodeAt(i);
    return out;
  } catch { return new Uint8Array(0); }
}

let npLast = 0;
function npFrame(t) {
  if (route().name !== "now" || !NP.ui?.root.isConnected) { npDisconnect(); npDropViz(); NP.ui = null; return; }
  NP.raf = requestAnimationFrame(npFrame);
  const dt = Math.min(0.1, (t - (npLast || t)) / 1000);
  npLast = t;
  const z = currentZone(), np = shownItem(z);
  const posOf = () => (np?.recognized ? recPosition(z) : livePosition(z));
  const hasBar = np && np.duration_ms && (!isLive(np) || np.recognized);
  if (NP.ui.viz) { npSpectrumStep(dt); npVizFrame(dt, t); return; }
  if (NP.ui.vu) { npSpectrumStep(dt); npVu(performance.now() - (NP.spec?.last || 0) < 1200 ? NP.levels : null, dt, t); return; }
  const scope = waveSource("now") === "live" && scopeWanted(z);
  const prog = NP.ui.bar.parentNode;
  prog?.classList.toggle("has-scope", !!scope);
  stepWaveFx("now", dt, NP.ui.wf, hasBar ? Math.min(1, posOf() / np.duration_ms) : 1, scope ? SCOPE.shown : null);
  if (hasBar) {
    const pos = Math.min(posOf(), np.duration_ms);
    NP.ui.pos.textContent = fmtTime(pos);
    NP.ui.bar.style.width = `${(pos / np.duration_ms) * 100}%`;
    const anim = Wave.animates(waveLook("now")) && !motionOpts().reduced;
    if (!scope && (anim || t - (NP.wfAt || 0) > 100)) { // ~10 redraws per second is plenty for a plain seek bar
      NP.wfAt = t;
      const wf = waveSource("now") === "waveform" && np.track_id ? waveformFor(np.track_id) : null;
      prog?.classList.toggle("has-wf", !!wf);
      if (wf) paintWaveOn("now", NP.ui.wf, { source: "waveform", bars: (n) => Wave.waveformBars(wf, n) }, pos / np.duration_ms, NP.ui.root);
    }
  }
  if (scope) {
    prog?.classList.add("has-wf");
    paintWaveOn("now", NP.ui.wf, { source: "live", trace: SCOPE.shown, gain: SCOPE.gain }, hasBar ? Math.min(1, posOf() / np.duration_ms) : 1, NP.ui.root);
  }
  const live = npSpectrumStep(dt);
  const sp = NP.spec;
  let bass = 0;
  if (sp) {
    let n = 0;
    sp.centers.forEach((f, i) => { if (f < 150) { bass += Math.max(0, (sp.shown[i] + 60) / 60); n++; } });
    bass = n ? bass / n : 0;
  }
  NP.ui.root.style.setProperty("--np-beat", bass.toFixed(3));
  if (NP.ui.bgViz) npVizFrame(dt, t);
  if (NP.ui.vu) npVu(live ? NP.levels : null, dt, t);
  else {
    if (!NP.ui.bgViz) npDraw(live);
    if (NP.ui.sideVu) npVu(live ? NP.levels : null, dt, t, NP.ui.sideVu, NP.vuSide);
    npClock();
  }
}

/// The VU meter's photorealistic materials: an SVG (with lighting filters) rendered by the
/// browser at the canvas's pixel size.
function vuPicture(svg, w, h) {
  return new Promise((resolve, reject) => {
    const img = Object.assign(document.createElement("img"), { width: w, height: h });
    img.onload = () => (img.decode ? img.decode().catch(() => {}) : Promise.resolve()).then(() => resolve(img));
    img.onerror = reject;
    img.src = `data:image/svg+xml;charset=utf-8,${encodeURIComponent(svg.replace(/width="[\d.]+" height="[\d.]+" viewBox/, `width="${w}" height="${h}" viewBox`))}`;
  });
}

/// Move the spectrum bars towards the latest frame; whether frames are coming in.
function npSpectrumStep(dt) {
  const sp = NP.spec, live = !!sp && performance.now() - sp.last < 1200;
  if (sp) {
    for (let i = 0; i < sp.shown.length; i++) {
      const target = live ? sp.target[i] : -96;
      sp.shown[i] = target > sp.shown[i] ? sp.shown[i] + (target - sp.shown[i]) * 0.5 : Math.max(target, sp.shown[i] - 40 * dt);
    }
  }
  return live;
}

/// Now Playing's right side on wide screens (CSS shows it only there): up next, the album's
/// tracks, a clock, or small VU meters.
/// What "Up next" shows (to notice queue changes that don't change the track).
const npNextKey = (z) => z ? z.queue.slice((z.index ?? -1) + 1, (z.index ?? -1) + 1 + npNextCount()).map((q) => `${q.track_id}|${q.title}`).join("\n") : "";

function npSidePanel(z, np) {
  const side = npSide();
  NP.nextKey = npNextKey(z);
  NP.ui.clock = null; NP.ui.sideVu = null;
  if (side === "none") return null;
  const box = h("aside", { class: `np-side np-side-${side}`, "aria-label": NP_SIDES.find(([k]) => k === side)[1] });
  if (side === "next") {
    const count = npNextCount();
    const next = z.queue.slice((z.index ?? -1) + 1, (z.index ?? -1) + 1 + count);
    box.append(h("div", { class: "np-side-title" }, "Up next"),
      next.length ? (() => {
        const ol = h("ol", { class: "np-next" }, next.map((q) => h("li", {}, itemArt(q), h("div", { class: "np-next-text" }, h("div", { class: "ellipsis np-next-t" }, q.title), h("div", { class: "ellipsis np-next-a" }, q.artist)))));
        ol.style.setProperty("--n", String(count)); // a custom property: not through h()'s style object
        return ol;
      })()
        : h("div", { class: "np-side-empty" }, "Nothing queued after this track"));
  } else if (side === "album") {
    const list = h("ol", { class: "np-album-tracks" });
    box.append(h("div", { class: "np-side-title" }, np.album || "Album"), list);
    const fill = (tracks) => {
      const i = tracks.findIndex((t) => t.id === np.track_id);
      // the playing track and its neighbours: what fits
      const from = Math.max(0, Math.min(i - 2, tracks.length - 7));
      list.replaceChildren(...tracks.slice(from, from + 7).map((t, k) => h("li", { class: from + k === i ? "on" : "" },
        h("span", { class: "np-at-n" }, t.track_no ?? from + k + 1), h("span", { class: "ellipsis" }, t.title), h("span", { class: "np-at-d" }, fmtTime(t.duration_ms)))));
      if (i >= 0) box.querySelector(".np-side-title").append(h("span", { class: "np-side-pos" }, ` · ${i + 1} of ${tracks.length}`));
    };
    if (np.album_id && NP.albumTracks?.id === np.album_id) fill(NP.albumTracks.tracks);
    else if (np.album_id) api(`/albums/${np.album_id}`).then((a) => { NP.albumTracks = { id: np.album_id, tracks: a.tracks || [] }; if (list.isConnected) fill(NP.albumTracks.tracks); }).catch(() => {});
    else list.append(h("li", { class: "np-side-empty" }, "Not from the library"));
  } else if (side === "clock") {
    NP.ui.clock = { time: h("div", { class: "np-clock-time" }), date: h("div", { class: "np-clock-date" }), last: "" };
    box.append(NP.ui.clock.time, NP.ui.clock.date);
    npClock();
  } else if (side === "vu") {
    NP.ui.sideVu = h("canvas", { class: "np-side-vu", role: "img", "aria-label": "VU meters" });
    if (!NP.vuSide) NP.vuSide = Vu.meter(vuSettings());
    NP.vuSide.opts = vuSettings();
    box.append(NP.ui.sideVu);
  }
  return box;
}
/// The clock on the right side: redrawn when the minute changes.
function npClock() {
  const c = NP.ui?.clock;
  if (!c) return;
  const now = new Date(), key = `${now.getHours()}:${now.getMinutes()}`;
  if (key === c.last) return;
  c.last = key;
  c.time.textContent = now.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
  c.date.textContent = now.toLocaleDateString([], { weekday: "long", day: "numeric", month: "long" });
}

/// The VU meter: ballistics every frame, drawn at display rate (every other frame on a Pi 3).
function npVu(levels, dt, t, c = NP.ui.vu, meter = NP.vu) {
  Vu.step(meter, levels, dt);
  if (KIOSK?.light && t - (meter.drawnAt || 0) < 30) return;
  meter.drawnAt = t;
  const ctx = c.getContext?.("2d");
  if (!ctx) return;
  const dpr = window.devicePixelRatio || 1, w = c.clientWidth || 600, hh = c.clientHeight || 200;
  if (c.width !== Math.round(w * dpr) || c.height !== Math.round(hh * dpr)) { c.width = Math.round(w * dpr); c.height = Math.round(hh * dpr); }
  ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
  const cs = getComputedStyle(NP.ui.root), text = cs.color || "#fff";
  const colors = { accent: cs.getPropertyValue("--np-accent").trim() || "#e8743b", accent2: getComputedStyle(document.documentElement).getPropertyValue("--accent-2").trim() || "#f39a5e",
    text, text2: text.replace(/^rgb\((.*)\)$/, "rgba($1, .7)"), bg: cs.getPropertyValue("--bg").trim() };
  Vu.draw(ctx, w, hh, meter, colors, { dpr, bleed: !!KIOSK?.appliance && meter === NP.vu, loadImage: vuPicture, makeCanvas: (cw, ch) => Object.assign(document.createElement("canvas"), { width: cw, height: ch }) });
}

function npDraw(live) {
  const c = NP.ui.canvas, ctx = c.getContext?.("2d");
  if (!ctx) return;
  const dpr = window.devicePixelRatio || 1, w = c.clientWidth || 800, hh = c.clientHeight || 160;
  if (c.width !== Math.round(w * dpr)) { c.width = Math.round(w * dpr); c.height = Math.round(hh * dpr); }
  ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
  ctx.clearRect(0, 0, w, hh);
  const sp = NP.spec;
  if (!sp) return;
  const accent = getComputedStyle(NP.ui.root).getPropertyValue("--np-accent").trim() || "#e8743b";
  const n = sp.shown.length, gap = 2, bw = Math.max(2, (w - gap * (n - 1)) / n), base = hh * 0.72;
  for (let i = 0; i < n; i++) {
    const v = Math.max(0, (sp.shown[i] + 72) / 72);
    const bh = Math.max(2, v * base);
    const x = i * (bw + gap);
    ctx.globalAlpha = 0.35 + v * 0.65;
    ctx.fillStyle = accent;
    ctx.fillRect(x, base - bh, bw, bh);
    ctx.globalAlpha = 0.15 * v; // reflection
    ctx.fillRect(x, base + 2, bw, bh * 0.35);
  }
  ctx.globalAlpha = 1;
  // EQ curve over the bars, when this zone's speaker has an equalizer.
  if (NP.eq && NP.eq.enabled && typeof eqResponse === "function") {
    ctx.beginPath();
    for (let i = 0; i <= 120; i++) {
      const x = (i / 120) * w;
      const f = sp.centers[0] * Math.pow(sp.centers[n - 1] / sp.centers[0], i / 120);
      const y = base * 0.5 - (eqResponse(NP.eq, f, sp.rate) / 18) * base * 0.45;
      i ? ctx.lineTo(x, y) : ctx.moveTo(x, y);
    }
    ctx.strokeStyle = "#fff"; ctx.globalAlpha = 0.8; ctx.lineWidth = 2; ctx.shadowColor = accent; ctx.shadowBlur = 10;
    ctx.stroke(); ctx.shadowBlur = 0; ctx.globalAlpha = 1;
  }
}

// ---------- favourites & playlists ----------
S.favs = { track: new Set(), album: new Set(), artist: new Set(), spotify: new Set() };
async function loadFavs() {
  try {
    const f = await api("/favorites");
    S.favs = { track: new Set(f.tracks.map((t) => t.id)), album: new Set(f.albums.map((a) => a.id)), artist: new Set(f.artists.map((a) => a.id)), spotify: new Set((f.spotify || []).map((t) => t.uri)) };
    return f;
  } catch { return null; }
}
const isFav = (kind, id) => S.favs[kind].has(id);
/// Heart toggle; `big` renders a labelled button instead of an icon.
function favButton(kind, id, big = false) {
  const b = h("button", { class: big ? "btn ghost fav-btn" : "icon-btn sm fav-btn", "data-need": "favorites" });
  const paint = () => {
    const on = isFav(kind, id);
    b.classList.toggle("fav-on", on);
    b.title = on ? "Remove from favourites" : "Add to favourites";
    b.replaceChildren(icon(on ? "heart-fill" : "heart"), big ? (on ? "Favourite" : "Favourite") : "");
  };
  b.addEventListener("click", async (e) => {
    e.stopPropagation();
    const on = isFav(kind, id);
    await attempt(() => (on ? api(`/favorites/${kind}/${id}`, { method: "DELETE" }) : post("/favorites", { kind, id })));
    on ? S.favs[kind].delete(id) : S.favs[kind].add(id);
    paint();
  });
  paint();
  return b;
}

/// "Add to playlist" popover for tracks or an album.
function playlistPicker(anchor, body) {
  popover(anchor, async (pop) => {
    pop.append(h("div", { class: "ph" }, "Add to playlist"));
    const list = h("div", {}, h("div", { class: "pi muted" }, "Loading…"));
    pop.append(list);
    const input = h("input", { class: "rename-input", placeholder: "New playlist…", maxlength: 120, "aria-label": "New playlist name" });
    const create = async () => {
      const name = input.value.trim();
      if (!name) return;
      closePopover();
      const r = await attempt(() => post("/playlists", { name, track_ids: [] }));
      if (r) await attempt(() => post(`/playlists/${r.id}/tracks`, body), `Added to ${name}`);
    };
    input.addEventListener("keydown", (e) => { if (e.key === "Enter") create(); });
    pop.append(h("div", { class: "pfoot", "data-need": "playlists" }, input, h("button", { class: "btn primary small", onclick: create }, "Create")));
    const pls = (await api("/playlists").catch(() => [])).filter((p) => !p.can || p.can.add);
    list.replaceChildren(...(pls.length ? pls.map((p) => h("button", { class: "pi", onclick: async () => {
      closePopover();
      await attempt(() => post(`/playlists/${p.id}/tracks`, body), `Added to ${p.name}`);
    } }, icon("list"), h("span", { class: "grow ellipsis" }, p.name), h("span", { class: "small muted" }, `${p.track_count}`))) : [h("div", { class: "pi muted" }, "No playlists yet")]));
  });
}

/// What a save of the queue left out ("2 radio stations and 1 input weren't saved").
const LEFT_OUT = { radio: ["radio station", "radio stations"], capture: ["input", "inputs"], tidal: ["TIDAL track", "TIDAL tracks"], spotify: ["Spotify track", "Spotify tracks"],
  removed: ["track no longer in the library", "tracks no longer in the library"] };
function leftOutNote(lo) {
  const parts = Object.entries(lo || {}).map(([k, n]) => `${n} ${(LEFT_OUT[k] || ["other item", "other items"])[n === 1 ? 0 : 1]}`);
  if (!parts.length) return "";
  const list = parts.length > 1 ? `${parts.slice(0, -1).join(", ")} and ${parts.at(-1)}` : parts[0];
  return `${list} left out`;
}
/// Save a zone's queue: as a new playlist (name proposed) or added to an existing one.
function saveQueueBody(z, done) {
  const savable = z.queue.filter((q) => q.track_id > 0 || q.uri).length;
  const others = z.queue.length - savable;
  const report = (r, name, verb) => {
    if (!r) return;
    const note = leftOutNote(r.left_out);
    toast(`${verb} ${r.added} track${r.added === 1 ? "" : "s"} ${verb === "Saved" ? "as" : "to"} “${name}”${note ? ` · ${note}` : ""}`);
  };
  const input = h("input", { class: "rename-input", value: `${z.name} ${new Date().toLocaleDateString()}`, maxlength: 120, "aria-label": "New playlist name" });
  const create = async () => {
    const name = input.value.trim();
    if (!name) return input.focus();
    done();
    report(await attempt(() => post("/playlists", { name, from_zone: z.id })), name, "Saved");
  };
  input.addEventListener("keydown", (e) => { if (e.key === "Enter") create(); });
  const list = h("div", { class: "sq-list" }, h("div", { class: "pi muted" }, "Loading…"));
  api("/playlists").catch(() => []).then((all) => all.filter((p) => !p.can || p.can.add)).then((pls) => list.replaceChildren(...(pls.length
    ? [h("div", { class: "zp-sub" }, "Or add to a playlist"), ...pls.map((p) => h("button", { class: "pi", "data-playlist": p.id, onclick: async () => {
      done();
      report(await attempt(() => post(`/playlists/${p.id}/tracks`, { from_zone: z.id })), p.name, "Added");
    } }, icon("list"), h("span", { class: "grow ellipsis" }, p.name), h("span", { class: "small muted" }, `${p.track_count}`)))]
    : [])));
  setTimeout(() => { input.focus(); input.select?.(); }, 0);
  return [
    h("div", { class: "small muted sq-hint" }, `${savable} track${savable === 1 ? "" : "s"}`,
      others ? ` · ${others} item${others === 1 ? "" : "s"} (radio, inputs or streaming) can't go into a playlist and will be left out` : ""),
    h("div", { class: "pfoot sq-new" }, input, h("button", { class: "btn primary small", onclick: create }, "Save")),
    list,
  ];
}
function saveQueuePicker(anchor, z) {
  popover(anchor, (pop) => {
    pop.classList.add("save-queue");
    pop.append(h("div", { class: "ph" }, "Save queue as playlist"), ...saveQueueBody(z, closePopover));
  });
}

// ---------- Your Spotify (Spotify Connect plan, phase 5) ----------
// ---------- Spotify tracks as rows (Spotify library plan) ----------
/// A Spotify track's id from its uri (spotify:track:<id>).
const spId = (uri) => (uri || "").split(":")[2] || "";
/// A Spotify track in the shape Hearth sends and takes (QueueTrack): from the catalogue's track
/// objects (`id`), album pages (`album` given) or already in shape (`uri`).
function spTrack(t, album) {
  if (t.uri) return t;
  return { uri: `spotify:track:${t.id}`, title: t.title, artist: t.artist, album: album?.title ?? t.album ?? "", cover: album?.cover ?? t.cover ?? null,
    duration_ms: t.duration_ms || 0, album_id: album?.id ?? t.album_id ?? null, artist_id: t.artist_id ?? album?.artist_id ?? null };
}
const isSpFav = (uri) => S.favs.spotify?.has(uri);
/// Heart for a Spotify track: a favourite in Hearth (nothing is saved in Spotify).
function spFavButton(t) {
  const b = h("button", { class: "icon-btn sm fav-btn", "data-need": "favorites" });
  const paint = () => {
    const on = isSpFav(t.uri);
    b.classList.toggle("fav-on", on);
    b.title = on ? "Remove from favourites" : "Add to favourites";
    b.replaceChildren(icon(on ? "heart-fill" : "heart"));
  };
  b.addEventListener("click", async (e) => {
    e.stopPropagation();
    const on = isSpFav(t.uri);
    if (await attempt(() => post("/favorites", { kind: "spotify", item: t, remove: on }).then(() => true))) {
      S.favs.spotify = S.favs.spotify || new Set();
      on ? S.favs.spotify.delete(t.uri) : S.favs.spotify.add(t.uri);
      paint();
    }
  });
  paint();
  return b;
}
/// A Spotify track's details: what Spotify tells about it, with its album and artist.
function spotifyDetail(t) {
  modal((panel) => {
    panel.classList.add("sp-detail");
    panel.append(
      h("div", { class: "sp-detail-head" },
        urlArt(t.cover, t.album || t.title),
        h("div", { style: { minWidth: 0 } },
          h("div", { class: "kicker" }, "Track", srcPill("spotify")),
          h("h2", { class: "ellipsis" }, t.title),
          h("div", {}, t.artist_id ? h("a", { href: `#/artist/spotify:${encodeURIComponent(t.artist_id)}`, onclick: closeModal }, t.artist) : t.artist),
          h("div", { class: "muted" }, t.album_id ? h("a", { href: `#/album/spotify:${encodeURIComponent(t.album_id)}`, onclick: closeModal }, t.album) : t.album),
          h("div", { class: "small muted" }, [t.duration_ms ? fmtTime(t.duration_ms) : null, "streams from Spotify (not stored locally)"].filter(Boolean).join(" · ")))),
      h("div", { class: "actions" },
        h("button", { class: "btn primary", onclick: () => { closeModal(); queue({ spotify_items: [t], mode: "replace" }, "Playing in %z"); } }, icon("play"), "Play"),
        h("button", { class: "btn ghost", "data-need": "add", onclick: () => { closeModal(); playNext({ spotify_items: [t] }); } }, icon("next-up"), "Play next"),
        h("button", { class: "btn ghost", "data-need": "add", onclick: () => { closeModal(); addToQueue({ spotify_items: [t] }); } }, icon("plus"), "Add to queue"),
        h("button", { class: "btn ghost", "data-need": "add", onclick: (e) => playlistPicker(e.currentTarget, { spotify_items: [t] }) }, icon("list"), "Add to playlist")));
  });
}
/// A row for a Spotify track, like a library track's: click plays from it (`onPlay`), with the
/// heart, Add to playlist, details, Play next, Add to queue and Select (for several at once).
/// `opts`: number (instead of the cover), showAlbum, extra(t) → more buttons.
function spotifyRow(t, i, onPlay, opts = {}) {
  const cover = () => { const c = urlArt(t.cover, t.album || t.title); c.style.width = "36px"; return c; };
  return h("tr", { class: "sp-track", "data-sp": t.uri, tabindex: 0, onclick: () => onPlay(i), onkeydown: (e) => { if (e.key === "Enter" && e.target === e.currentTarget) onPlay(i); } },
    h("td", { class: "num" }, spSelBox(t), opts.number != null ? h("span", { class: "n" }, opts.number) : cover()),
    h("td", {}, h("div", { class: "title" }, t.title, srcPill("spotify")),
      h("div", { class: "sub ellipsis" }, opts.showAlbum === false ? t.artist : [t.artist, t.album].filter(Boolean).join(" · "))),
    rowActions(
      spFavButton(t),
      h("button", { class: "icon-btn sm", "data-need": "add", title: "Add to playlist", onclick: (e) => { e.stopPropagation(); playlistPicker(e.currentTarget, { spotify_items: [t] }); } }, icon("list")),
      h("button", { class: "icon-btn sm", title: "Track details", onclick: (e) => { e.stopPropagation(); spotifyDetail(t); } }, icon("info")),
      h("button", { class: "icon-btn sm", "data-need": "add", "data-action": "sp-track-next", title: "Play next", onclick: (e) => { e.stopPropagation(); playNext({ spotify_items: [t] }); } }, icon("next-up")),
      h("button", { class: "icon-btn sm", "data-need": "add", "data-action": "sp-track-append", title: "Add to queue", onclick: (e) => { e.stopPropagation(); addToQueue({ spotify_items: [t] }); } }, icon("plus")),
      h("button", { class: "icon-btn sm sel-menu-only", title: "Select", onclick: (e) => { e.stopPropagation(); toggleSp(t, !SEL.sp.has(t.uri)); } }, icon("check")),
      ...(opts.extra ? opts.extra(t, i) : [])),
    h("td", { class: "dur" }, fmtTime(t.duration_ms)));
}
/// Rows of Spotify tracks (album, playlist, Liked Songs, search).
const spotifyTrackRows = (tracks, play, opts) => tracks.map((t, i) => spotifyRow(t, i, play, opts));

async function renderSpotify(arg, token) {
  if (arg === "liked") {
    const sp = await loadSpotifySaved();
    if (stale(token)) return;
    const total = sp.tracks.reduce((a, t) => a + (t.duration_ms || 0), 0);
    return show(pageHead(h("div", { class: "album-head" },
      h("div", { class: "art liked-art" }, icon("heart-fill")),
      h("div", { class: "album-meta" },
        h("div", { class: "kicker" }, "Playlist", srcPill("spotify")),
        h("h1", {}, "Liked Songs"),
        h("div", { class: "facts" }, [`${sp.tracks.length} tracks`, total ? fmtLong(total) : null].filter(Boolean).join(" · ")),
        h("div", { class: "actions" }, spotifyActions("liked", ""))))),
      sp.tracks.length ? h("table", { class: "tracks" }, h("tbody", {}, spotifyTrackRows(sp.tracks, (i) => playSpotify("liked", "", i))))
        : h("p", { class: "muted" }, "No Liked Songs (or not read yet)."));
  }
  if (arg.startsWith("playlist/")) {
    const id = arg.slice(9);
    const r = await api(`/spotify/playlists/${encodeURIComponent(id)}`);
    if (stale(token)) return;
    // like a library playlist's rows: click plays the playlist from there
    const rows = spotifyTrackRows(r.tracks.map((t) => spTrack(t)), (i) => playSpotify("playlist", id, i));
    return show(pageHead(h("div", { class: "album-head" },
      urlArt(r.playlist.cover, r.playlist.name),
      h("div", { class: "album-meta" },
        h("div", { class: "kicker" }, "Playlist", srcPill("spotify")),
        h("h1", {}, r.playlist.name),
        h("div", { class: "facts" }, [r.playlist.owner, `${r.playlist.tracks} tracks`].filter(Boolean).join(" · ")),
        h("div", { class: "actions" }, spotifyActions("playlist", id))))),
      h("table", { class: "tracks" }, h("tbody", {}, rows)));
  }
  const lib = await api("/spotify/library");
  if (stale(token)) return;
  const plCards = lib.playlists.map((p) => h("a", { class: "pl-card sp-pl", href: `#/spotify/playlist/${encodeURIComponent(p.id)}` },
    p.cover ? h("img", { class: "pl-icon", src: p.cover, alt: "", loading: "lazy" }) : h("div", { class: "pl-icon" }, icon("list")),
    h("div", { class: "grow", style: { minWidth: 0 } }, h("div", { class: "ellipsis pl-name" }, p.name), h("div", { class: "small muted" }, `${p.tracks} tracks${p.owner ? ` · ${p.owner}` : ""}`))));
  show(h("div", { class: "view-head" }, h("h1", {}, "Your Spotify"), h("span", { class: "spacer" }),
      h("button", { class: "btn ghost small", "data-action": "sp-move-here", title: "Move what Spotify plays (on your phone, elsewhere) to this zone", onclick: spotifyMoveHere }, icon("speaker"), "Move here")),
    h("div", { class: "section-title" }, "Playlists"),
    plCards.length ? h("div", { class: "pl-grid" }, plCards) : h("div", { class: "muted" }, "No playlists."),
    h("div", { class: "section-title" }, "Saved albums"),
    lib.albums.length ? h("div", { class: "grid" }, lib.albums.map(albumCard)) : h("div", { class: "muted" }, "No saved albums."));
}

async function renderPlaylists(_arg, token) {
  const [pls, favs, sp, saved] = await Promise.all([api("/playlists"), loadFavs(), api("/spotify").catch(() => null), loadSpotifySaved()]);
  if (stale(token)) return;
  const newBtn = h("button", { class: "btn primary small", "data-need": "playlists", onclick: async () => {
    const name = window.prompt("Playlist name");
    if (!name?.trim()) return;
    const r = await attempt(() => post("/playlists", { name: name.trim() }));
    if (r) location.hash = `#/playlist/${r.id}`;
  } }, icon("plus"), "New playlist");
  const cards = pls.map((p) => h("a", { class: "pl-card", href: `#/playlist/${p.id}` },
    h("div", { class: "pl-icon" }, icon("list")),
    h("div", { class: "grow", style: { minWidth: 0 } }, h("div", { class: "ellipsis pl-name" }, p.name),
      h("div", { class: "small muted" }, `${p.track_count} track${p.track_count === 1 ? "" : "s"} · ${fmtLong(p.duration_ms)}`,
        ME.mode === "users" && p.owner_name && !p.mine ? ` · ${p.owner_name}'s` : ""),
      p.visibility !== "shared" ? h("span", { class: `badge pl-vis pl-${p.visibility}` }, VIS_NAME[p.visibility]) : null)));
  const favTracks = favs?.tracks || [];
  // Spotify's playlists (yours and those you follow) next to Hearth's, marked
  const spCards = saved.playlists.map((p) => h("a", { class: "pl-card sp-pl", href: `#/spotify/playlist/${encodeURIComponent(p.id)}`, "data-source": "spotify" },
    p.cover ? h("img", { class: "pl-icon", src: p.cover, alt: "", loading: "lazy" }) : h("div", { class: "pl-icon" }, icon("list")),
    h("div", { class: "grow", style: { minWidth: 0 } }, h("div", { class: "ellipsis pl-name" }, p.name),
      h("div", { class: "small muted" }, `${p.tracks} track${p.tracks === 1 ? "" : "s"}${p.owner ? ` · ${p.owner}` : ""}`, srcPill("spotify")))));
  if (saved.tracks.length) {
    spCards.unshift(h("a", { class: "pl-card sp-pl sp-liked", href: "#/spotify/liked", "data-source": "spotify" },
      h("div", { class: "pl-icon liked-art" }, icon("heart-fill")),
      h("div", { class: "grow", style: { minWidth: 0 } }, h("div", { class: "ellipsis pl-name" }, "Liked Songs"),
        h("div", { class: "small muted" }, `${saved.tracks.length} track${saved.tracks.length === 1 ? "" : "s"}`, srcPill("spotify")))));
  }
  const items = [...pls.map(() => ({ service: null })), ...saved.playlists.map(() => ({ service: "spotify" })), ...(saved.tracks.length ? [{ service: "spotify" }] : [])];
  const box = h("div", {});
  const src = sourceFilter("playlists", [...items, ...(favTracks.length || favs?.albums.length ? [{ service: null }] : []), ...((favs?.spotify || []).length ? [{ service: "spotify" }] : [])], () => draw());
  const draw = () => {
    const showMine = src.get() === "all" || src.get() === "mine";
    const showSp = src.get() === "all" || src.get() === "spotify";
    const grid = [...(showMine ? cards : []), ...(showSp ? spCards : [])];
    fillWith(box,
      grid.length ? h("div", { class: "pl-grid" }, grid) : h("p", { class: "muted" }, showMine && !showSp ? "No playlists yet. Create one here, add tracks from any album with the list button, or save a zone's queue." : "No playlists from this source."),
      favSections(showMine, showSp));
  };
  // favourite tracks: your own and Spotify's (hearted in Hearth), as the source filter says
  const spFavs = favs?.spotify || [];
  const favSections = (mine, sp) => {
    const local = mine ? favTracks : [], spot = sp ? spFavs : [];
    if (!mine && !spot.length) return null; // Spotify alone and no Spotify favourites: nothing to show
    const all = { track_ids: local.map((t) => t.id), spotify_items: spot };
    const rows = [
      ...local.map((t, i) => trackRow(t, i, () => queue({ track_ids: local.map((x) => x.id), mode: "replace", start: i }), { showAlbum: true })),
      ...spotifyTrackRows(spot, (i) => queue({ spotify_items: spot, mode: "replace", start: i })),
    ];
    return h("div", {},
      h("div", { class: "section-title" }, "Favourite tracks"),
      rows.length
        ? [h("div", { class: "actions", style: { margin: "-4px 0 10px" } }, h("button", { class: "btn small", onclick: () => queue({ ...all, mode: "replace" }) }, icon("play"), "Play all")),
          h("table", { class: "tracks" }, h("tbody", {}, rows))]
        : h("p", { class: "muted small" }, "Tap the heart on a track to add it here."),
      mine ? favOther : null);
  };
  const favOther = h("div", {},
    favs?.albums.length ? [h("div", { class: "section-title" }, "Favourite albums"), h("div", { class: "grid" }, favs.albums.map(albumCard))] : null,
    favs?.artists.length ? [h("div", { class: "section-title" }, "Favourite artists"), h("div", { class: "chips" }, favs.artists.map((a) => h("a", { class: "chip", href: `#/artist/${a.id}` }, a.name)))] : null,
  );
  draw();
  show(
    h("div", { class: "view-head" }, h("h1", {}, "Playlists"), h("span", { class: "spacer" }), src.el,
      sp?.account?.connected ? h("a", { class: "btn ghost small", href: "#/spotify", "data-action": "your-spotify" }, "Your Spotify") : null, newBtn),
    box);
}

/// A track row with heart, playlist and details buttons (album pages, playlists, favourites).
function trackRow(t, i, onPlay, opts = {}) {
  return h("tr", { "data-track": t.id, tabindex: 0, onclick: onPlay, onkeydown: (e) => { if (e.key === "Enter") onPlay(); } },
    h("td", { class: "num" }, t.album_id ? selBox(t.id) : null, h("span", { class: "n" }, opts.number ?? (t.track_no ?? i + 1))),
    h("td", {}, h("div", { class: "title" }, t.title, h("span", { class: "ttags" })), h("div", { class: "sub" }, opts.showAlbum ? `${t.artist} · ${t.album}` : (opts.showArtist ? t.artist : ""))),
    rowActions({ track: t },
      favButton("track", t.id),
      opts.noTagButton || opts.extra ? null : trackTagButton(t),
      h("button", { class: "icon-btn sm", "data-need": "add", title: "Add to playlist", onclick: (e) => { e.stopPropagation(); playlistPicker(e.currentTarget, { track_ids: [t.id] }); } }, icon("list")),
      h("button", { class: "icon-btn sm", title: "Track details", onclick: (e) => { e.stopPropagation(); openTrackDetail(t.id); } }, icon("info")),
      t.album_id ? editInfoButton(t) : null,
      t.album_id && mayEqItems() ? eqTrackButton(t) : null,
      t.album_id ? selectButton(t) : null,
      ...(opts.extra ? opts.extra(t, i) : [])),
    h("td", { class: "dur" }, fmtTime(t.duration_ms)));
}

const VIS_NAME = { private: "Private", shared: "Shared", collaborative: "Collaborative" };
const VIS_HELP = { private: "Only you see it.", shared: "Others may play it.", collaborative: "Others may add to it (and reorder it, as their role allows)." };
async function renderPlaylist(id, token) {
  const r = await api(`/playlists/${encodeURIComponent(id)}`).catch(() => null);
  if (stale(token)) return;
  if (!r) return show(h("div", { class: "empty" }, h("h2", {}, "Playlist not found")));
  const { playlist: p, tracks } = r;
  const pc = p.can || { edit: true, add: true, reorder: true };
  // an entry: everything for those who may reorder; else the ones they added themselves
  const mayEntry = (t) => pc.reorder || (t.mine && pc.add);
  await loadFavs();
  const reload = () => renderPlaylist(id, ++renderToken);
  const refreshPlTags = () => api(`/tags/of/playlist/${p.id}`).then(fillTrackTags).catch(() => {});
  const removeBtn = (t) => mayEntry(t) ? h("button", { class: "icon-btn sm", title: "Remove from playlist", onclick: async (e) => { e.stopPropagation(); await attempt(() => api(`/playlists/${p.id}/entries/${t.entry}`, { method: "DELETE" })); reload(); } }, icon("x")) : null;
  const playFrom = (i) => queue({ playlist_id: p.id, mode: "replace", start: i });
  // Spotify tracks in a playlist get their own row (no tags: Hearth has no file for them)
  const body = tracks.map((t, i) => t.spotify
    ? spotifyRow(t.spotify, i, playFrom, { number: i + 1, extra: () => [removeBtn(t)] })
    : trackRow(t, i, () => playFrom(i), {
      number: i + 1, showAlbum: true,
      extra: (tr) => [trackTagButton(tr, () => refreshPlTags()), removeBtn(t)],
    }));
  if (ME.mode === "users") tracks.forEach((t, i) => {
    if (t.added_by_name && body[i]) body[i].querySelector(".sub")?.append(addedBy(t.added_by, t.added_by_name, t.added_at));
  });
  show(
    pageHead(h("div", { class: "album-head" },
      h("div", { class: "art pl-hero" }, icon("list")),
      h("div", { class: "album-meta" },
        h("div", { class: "kicker" }, "Playlist"),
        h("h1", {}, p.name),
        h("div", { class: "facts" }, `${tracks.length} track${tracks.length === 1 ? "" : "s"} · ${fmtLong(p.duration_ms)}`,
          ME.mode === "users" ? ` · ${p.mine ? "yours" : p.owner_name ? `${p.owner_name}'s` : "the household's"}` : ""),
        ME.mode === "users" ? (pc.edit
          ? h("div", { class: "pl-visibility" }, h("div", { class: "seg", role: "group", "aria-label": "Who may use it" }, Object.entries(VIS_NAME).map(([k, l]) => h("button", { type: "button", class: p.visibility === k ? "on" : "", "data-vis": k,
            onclick: async () => { if (await attempt(() => api(`/playlists/${p.id}`, { method: "PATCH", body: { visibility: k } }).then(() => true), `${l}: ${VIS_HELP[k].toLowerCase()}`)) reload(); } }, l))),
            h("span", { class: "small muted" }, VIS_HELP[p.visibility]))
          : h("div", { class: "small muted pl-visibility" }, `${VIS_NAME[p.visibility]}: ${VIS_HELP[p.visibility].toLowerCase()}`)) : null,
        tagLine("playlist", p.id, (r) => r.tracks && fillTrackTags(r)),
        h("div", { class: "actions" },
          h("button", { class: "btn primary", disabled: !tracks.length, onclick: () => queue({ playlist_id: p.id, mode: "replace" }) }, icon("play"), "Play"),
          h("button", { class: "btn", disabled: !tracks.length, onclick: () => playNext({ playlist_id: p.id }) }, icon("next-up"), "Play next"),
          tracks.length ? phoneActions("playlist", p.id, { playlists: [p.id] }) : null,
          pc.edit ? h("button", { class: "btn ghost", onclick: async () => {
            const name = window.prompt("Rename playlist", p.name);
            if (name?.trim() && name.trim() !== p.name) { await attempt(() => api(`/playlists/${p.id}`, { method: "PATCH", body: { name: name.trim() } })); reload(); }
          } }, icon("pencil"), "Rename") : null,
          pc.edit ? h("button", { class: "btn ghost", onclick: async () => {
            if (!window.confirm(`Delete the playlist “${p.name}”? The music itself stays.`)) return;
            await attempt(() => api(`/playlists/${p.id}`, { method: "DELETE" }), "Playlist deleted");
            location.hash = "#/playlists";
          } }, icon("x"), "Delete") : null)))),
    tracks.length ? h("table", { class: "tracks pl-tracks" }, h("tbody", {}, body)) : h("div", { class: "empty" }, "Empty. Add tracks from any album with the list button."));
  // drag to reorder: a grip at the start of each row
  const tbody = view().querySelector(".pl-tracks tbody");
  if (tbody && tracks.some(mayEntry)) {
    for (const [i, tr] of [...tbody.children].entries()) tr.prepend(h("td", { class: "drag-cell" }, mayEntry(tracks[i]) ? dragHandle(tracks[i]?.title || "track") : null));
    // by entry id ("after that one"): someone else's edit meanwhile can't misplace it
    dragSort(tbody, "tr", async (from, to) => {
      const ids = tracks.map((t) => t.entry);
      const [moved] = ids.splice(from, 1);
      ids.splice(to, 0, moved);
      await attempt(() => post(`/playlists/${p.id}/move_entry`, { uid: moved, after: to > 0 ? ids[to - 1] : null }));
      reload();
    }, `playlist:${p.id}`);
  }
  markPlayingTracks();
}

// ---------- tags ----------
const TAG_COLORS = ["#d9534f", "#e07a2f", "#d4a72c", "#5cb85c", "#2fa59a", "#3b8fd9", "#6f61d9", "#b05cc7", "#d9578f", "#8a8f98"];
let tagsCache = null, catsCache = null;
async function getTags(force) {
  if (!tagsCache || !catsCache || force) [tagsCache, catsCache] = await Promise.all([api("/tags"), api("/tags/categories")]);
  return tagsCache;
}
const tagCount = (t) => t.albums + t.tracks + t.playlists;
const plural = (n, word) => `${n} ${word}${n === 1 ? "" : "s"}`;
const catOf = (t) => catsCache?.find((c) => c.id === t.category_id);
const tagColor = (t) => t.color || catOf(t)?.color || null;
const catName = (id) => catsCache?.find((c) => c.id === id)?.name || "";
/// Tags grouped by category, in category order: [[category, tags], ...].
function byCategory(tags) {
  const cats = catsCache || [];
  const groups = cats.map((c) => [c, tags.filter((t) => t.category_id === c.id)]).filter(([, l]) => l.length);
  const orphans = tags.filter((t) => !cats.some((c) => c.id === t.category_id));
  if (orphans.length) groups.push([{ id: 0, name: "Other" }, orphans]);
  return groups;
}

// ---------- tag extras: icon, picture, description, links ----------
/// Icons a tag can have: the zone icons and a few of the app's own.
const TAG_ICONS = () => [...ZONE_ICONS.map(([id, l]) => [`z-${id}`, l]), ["i-album", "Album"], ["i-artist", "Artist"], ["i-radio", "Radio"], ["i-mic", "Microphone"], ["i-heart", "Heart"],
  ["i-tag", "Tag"], ["i-moon", "Night"], ["i-flame", "Flame"], ["i-wave", "Wave"], ["i-eq", "Equalizer"], ["i-clock", "Clock"]];
/// A tag's icon (its own, or from the tag list for chips of an item's tags).
const tagIconId = (t) => { const id = t?.icon ?? tagsCache?.find((x) => x.id === t?.id)?.icon; return id && document.getElementById(id) ? id : null; };
const symbolIcon = (id, cls = "") => h("svg", { class: `ticon ${cls}`, "aria-hidden": "true" }, h("use", { href: `#${id}` }));
const tagImageUrl = (t) => (t?.image_at ? `/api/tags/${t.id}/image?v=${t.image_at}` : null);

/// A tag description's simple formatting, built as elements (never as HTML): paragraphs
/// (blank lines), **bold**, *italic* and [links](https://…) to http/https addresses only.
function richText(text) {
  const inline = (line) => {
    const out = [];
    const re = /\[([^\]\n]{1,200})\]\((https?:\/\/[^\s)]{1,500})\)|\*\*([^*\n]{1,500})\*\*|\*([^*\n]{1,500})\*/g;
    let last = 0, m;
    while ((m = re.exec(line))) {
      if (m.index > last) out.push(document.createTextNode(line.slice(last, m.index)));
      if (m[1]) out.push(h("a", { href: m[2], target: "_blank", rel: "noopener noreferrer" }, m[1]));
      else if (m[3]) out.push(h("strong", {}, m[3]));
      else out.push(h("em", {}, m[4]));
      last = re.lastIndex;
    }
    if (last < line.length) out.push(document.createTextNode(line.slice(last)));
    return out;
  };
  return String(text || "").split(/\n\s*\n/).map((p) => p.trim()).filter(Boolean).map((p) =>
    h("p", {}, p.split("\n").flatMap((l, i) => (i ? [h("br"), ...inline(l)] : inline(l)))));
}

/// A picture scaled down in the browser before it is uploaded (at most 1600 px, WebP or JPEG).
async function scaledPicture(file, max = 1600) {
  const url = URL.createObjectURL(file);
  try {
    const img = await new Promise((res, rej) => { const i = document.createElement("img"); i.onload = () => res(i); i.onerror = () => rej(new Error("not a picture")); i.src = url; });
    const f = Math.min(1, max / Math.max(img.naturalWidth, img.naturalHeight));
    const c = Object.assign(document.createElement("canvas"), { width: Math.max(1, Math.round(img.naturalWidth * f)), height: Math.max(1, Math.round(img.naturalHeight * f)) });
    c.getContext("2d").drawImage(img, 0, 0, c.width, c.height);
    const blob = (type, q) => new Promise((res) => c.toBlob(res, type, q));
    let b = await blob("image/webp", 0.88);
    if (!b || b.type !== "image/webp") b = await blob("image/jpeg", 0.88);
    return b;
  } finally { URL.revokeObjectURL(url); }
}

/// Edit a tag: name, category, colour, icon, picture, description, links; merge, delete.
function tagEditModal(t, done) {
  modal(async (panel) => {
    await getTags();
    const save = async (body, msg) => { const r = await attempt(() => api(`/tags/${t.id}`, { method: "PATCH", body }), msg); if (r) { Object.assign(t, r); tagsCache = null; done?.(r); } return r; };
    const section = (title, ...kids) => h("section", { class: "te-section" }, h("div", { class: "ph" }, title), ...kids);
    // name, category, colour
    const name = h("input", { class: "rename-input", value: t.name, maxlength: 60, "aria-label": "Tag name" });
    const rename = () => { const v = name.value.trim(); if (v && v !== t.name) save({ name: v }, "Renamed"); };
    name.addEventListener("keydown", (e) => { if (e.key === "Enter") rename(); });
    const cat = categorySelect(t.category_id);
    cat.addEventListener("change", () => save({ category_id: +cat.value }, `Moved to ${catName(+cat.value)}`));
    // icon
    const iconGrid = h("div", { class: "te-icons", role: "radiogroup", "aria-label": "Icon" });
    const drawIcons = () => iconGrid.replaceChildren(h("button", { type: "button", class: `te-icon${t.icon ? "" : " on"}`, role: "radio", "aria-checked": String(!t.icon), title: "No icon (the colour dot)",
      onclick: async () => { if (await save({ icon: null })) drawIcons(); } }, h("span", { class: "dot", style: { background: tagColor(t) || "var(--text-3)" } })),
    ...TAG_ICONS().map(([id, label]) => h("button", { type: "button", class: `te-icon${t.icon === id ? " on" : ""}`, role: "radio", "aria-checked": String(t.icon === id), title: label, "data-icon": id,
      onclick: async () => { if (await save({ icon: id })) drawIcons(); } }, symbolIcon(id))));
    drawIcons();
    // picture
    const preview = h("div", { class: "te-picture" });
    const fileIn = h("input", { type: "file", accept: "image/jpeg,image/png,image/webp", hidden: true });
    const upload = async (file) => {
      if (!file) return;
      try {
        const blob = await scaledPicture(file);
        const res = await fetch(`/api/tags/${t.id}/image`, { method: "PUT", credentials: "same-origin", headers: { "content-type": blob.type }, body: blob });
        if (!res.ok) throw new Error((await res.text()) || res.statusText);
        Object.assign(t, await res.json()); tagsCache = null; drawPicture(); done?.(t); toast("Picture set");
      } catch (e) { toast(`Couldn't set the picture: ${e.message}`, true); }
    };
    fileIn.addEventListener("change", () => upload(fileIn.files?.[0]));
    const drawPicture = () => preview.replaceChildren(
      tagImageUrl(t) ? h("img", { src: tagImageUrl(t), alt: "" }) : h("div", { class: "te-drop-hint muted small" }, "Drop a picture here, or choose one"),
      h("div", { class: "te-picture-btns" },
        h("button", { type: "button", class: "btn small", onclick: () => fileIn.click() }, icon("plus"), t.image_at ? "Replace" : "Choose…"),
        t.image_at ? h("button", { type: "button", class: "btn ghost small", onclick: async () => {
          if (await attempt(() => api(`/tags/${t.id}/image`, { method: "DELETE" }).then(() => true), "Picture removed")) { t.image_at = null; tagsCache = null; drawPicture(); done?.(t); }
        } }, icon("x"), "Remove") : null), fileIn);
    for (const ev of ["dragover", "dragenter"]) preview.addEventListener(ev, (e) => { e.preventDefault(); preview.classList.add("drag"); });
    preview.addEventListener("dragleave", () => preview.classList.remove("drag"));
    preview.addEventListener("drop", (e) => { e.preventDefault(); preview.classList.remove("drag"); upload(e.dataTransfer?.files?.[0]); });
    drawPicture();
    // description
    const desc = h("textarea", { class: "te-desc", rows: 5, maxlength: 10000, placeholder: "What this tag is about. **bold**, *italic*, [a link](https://…); a blank line starts a new paragraph.", "aria-label": "Description" }, t.description || "");
    const descPreview = h("div", { class: "te-desc-preview tag-desc" }, richText(t.description));
    desc.addEventListener("input", () => descPreview.replaceChildren(...richText(desc.value)));
    // links
    const linkRows = h("div", { class: "te-links" });
    const linkRow = (l = { name: "", url: "" }) => h("div", { class: "te-link" },
      h("input", { class: "rename-input", placeholder: "Name", value: l.name, maxlength: 80, "aria-label": "Link name" }),
      h("input", { class: "rename-input", placeholder: "https://…", value: l.url, maxlength: 500, "aria-label": "Link address" }),
      h("button", { type: "button", class: "icon-btn sm", title: "Remove this link", onclick: (e) => e.currentTarget.parentNode.remove() }, icon("x")));
    linkRows.append(...(t.links || []).map(linkRow));
    const saveText = async () => {
      const links = [...linkRows.querySelectorAll(".te-link")].map((r) => { const [n, u] = r.querySelectorAll("input"); return { name: n.value.trim(), url: u.value.trim() }; }).filter((l) => l.name || l.url);
      await save({ description: desc.value.trim() || null, links }, "Saved");
    };
    // merge, delete (as in the small settings popover)
    const others = tagsCache.filter((x) => x.id !== t.id);
    const into = h("select", { class: "select", "aria-label": "Merge into" }, h("option", { value: "" }, "Merge into…"), others.map((x) => h("option", { value: x.id }, `${x.name} (${catName(x.category_id)})`)));
    into.addEventListener("change", async () => {
      const target = others.find((x) => x.id === +into.value);
      if (!target || !window.confirm(`Merge “${t.name}” into “${target.name}”? Everything tagged “${t.name}” gets “${target.name}”, and “${t.name}” is removed. Its icon, picture, description and links fill in where “${target.name}” has none.`)) { into.value = ""; return; }
      closeModal();
      if (await attempt(() => post(`/tags/${t.id}/merge`, { into: target.id }), `Merged into ${target.name}`)) { tagsCache = null; location.hash = `#/tag/${target.id}`; }
    });
    panel.append(h("h2", {}, "Edit tag"),
      h("div", { class: "te-grid" },
        h("div", {},
          section("Name", h("div", { class: "te-row" }, name, h("button", { class: "btn small", onclick: rename }, "Rename"))),
          section("Category", cat),
          section("Colour", swatchRow(t.color, (c) => save({ color: c }))),
          section("Icon", iconGrid)),
        h("div", {}, section("Picture", preview))),
      section("Description", desc, descPreview),
      section("Links", linkRows, h("button", { type: "button", class: "btn ghost small", onclick: () => { if (linkRows.childElementCount < 10) linkRows.append(linkRow()); } }, icon("plus"), "Add a link")),
      h("div", { class: "te-actions" }, h("button", { class: "btn primary", onclick: saveText }, "Save description and links")),
      section("More", h("div", { class: "te-row" }, into,
        h("button", { class: "btn ghost small danger", onclick: async () => {
          if (!window.confirm(`Delete the tag “${t.name}” everywhere?`)) return;
          closeModal();
          if (await attempt(() => api(`/tags/${t.id}`, { method: "DELETE" }).then(() => true), "Tag deleted")) { tagsCache = null; location.hash = "#/tags"; }
        } }, icon("x"), "Delete"))));
  }, "tag-edit");
}

// ---------- editing metadata: one track, a whole album ----------
const META_LABEL = { title: "Title", artist: "Artist", album: "Album", album_artist: "Album artist", track_no: "Track", disc_no: "Disc", year: "Year", genre: "Genre" };
const META_NUM = new Set(["track_no", "disc_no", "year"]);
const metaStr = (v) => (v == null ? "" : String(v));
const editInfoButton = (t) => h("button", { class: "icon-btn sm", "data-need": "metadata", title: "Edit info…", onclick: (e) => { e.stopPropagation(); trackEditModal(t.id); } }, icon("pencil"));

/// Where an edit took the albums: follow a regrouped album, redraw pages that show them.
function onMetaChanged(albums = [], moved = []) {
  const r = route();
  if (r.name === "album") {
    const to = moved.find(([from]) => from === +r.arg);
    // a regrouped album: show it under its new id, unless the old one still has tracks
    if (to) api(`/albums/${r.arg}`).then(() => render(), () => location.replace(`#/album/${to[1]}`));
    else if (albums.includes(+r.arg)) render();
    return;
  }
  if (["albums", "artists", "artist", "search", "tag", "playlist", "favorites", "now"].includes(r.name)) render();
}

/// Save edits; return the server's answer (tracks → albums, moved albums).
async function saveMeta(changes, msg = "Saved") {
  if (!changes.length) return { tracks: {}, moved: [], albums: [] };
  return attempt(() => api("/tracks/meta", { method: "PATCH", body: { changes } }), msg);
}

/// "Edit info": all fields of one track, edited ones marked, each with a reset to the file's value.
function trackEditModal(trackId) {
  modal(async (panel) => {
    let m;
    try { m = await api(`/tracks/${trackId}/meta`); } catch (e) { panel.append(h("p", { class: "muted" }, `Couldn't read the track: ${e.message}`)); return; }
    const inputs = {};
    const resets = new Set();
    const row = (f) => {
      const edited = m.edited.includes(f);
      const input = h("input", { class: "rename-input", name: f, value: metaStr(m.current[f]), inputmode: META_NUM.has(f) ? "numeric" : null, "aria-label": META_LABEL[f],
        placeholder: META_NUM.has(f) ? "—" : "" });
      inputs[f] = input;
      const reset = edited ? h("button", { type: "button", class: "icon-btn sm me-reset", title: `Back to the file's value: ${metaStr(m.original[f]) || "(none)"}`, "aria-label": `Reset ${META_LABEL[f]}`,
        onclick: () => { input.value = metaStr(m.original[f]); resets.add(f); wrap.classList.remove("edited"); reset.remove(); } }, icon("undo")) : null;
      input.addEventListener("input", () => resets.delete(f));
      const wrap = h("label", { class: `me-field${edited ? " edited" : ""}`, "data-field": f }, h("span", { class: "me-label" }, META_LABEL[f], edited ? h("span", { class: "me-dot", title: "Edited in Hearth" }) : null),
        h("span", { class: "me-input" }, input, reset));
      return wrap;
    };
    const save = async () => {
      const set = {};
      for (const [f, input] of Object.entries(inputs)) {
        if (resets.has(f)) continue;
        const v = input.value.trim();
        if (v !== metaStr(m.current[f])) set[f] = META_NUM.has(f) ? (v === "" ? null : v) : (f === "genre" && v === "" ? null : v);
      }
      const reset = [...resets];
      if (!Object.keys(set).length && !reset.length) return closeModal();
      const r = await attempt(() => api(`/tracks/${trackId}/meta`, { method: "PATCH", body: { set, reset } }), "Saved");
      if (r) closeModal();
    };
    panel.addEventListener("keydown", (e) => { if (e.key === "Enter" && e.target.tagName === "INPUT") { e.preventDefault(); save(); } });
    panel.append(h("h2", {}, "Edit info"),
      h("p", { class: "small muted", style: { marginTop: 0 } }, "Changes are kept in Hearth; your music files stay as they are."),
      h("div", { class: "me-grid" }, row("title"), row("artist"), row("album"), row("album_artist"),
        h("div", { class: "me-nums" }, row("track_no"), row("disc_no"), row("year")), row("genre")),
      h("div", { class: "cv-actions" }, h("button", { class: "btn ghost", onclick: closeModal }, "Cancel"), h("button", { class: "btn primary", onclick: save }, "Save")));
    inputs.title.focus();
  }, "meta-edit");
}

/// "Edit album": the album's fields on top, a grid of all its tracks below (edit in place,
/// Enter goes down a row, like a spreadsheet).
function albumEditModal(album, tracks, edits = {}) {
  modal((panel) => {
    const genres = [...new Set(tracks.map((t) => t.genre || ""))];
    const top = {
      album: album.title, album_artist: album.artist, year: album.year ?? "", genre: genres.length === 1 ? genres[0] : null,
    };
    const topIn = {};
    const field = (f, mixed) => {
      const input = h("input", { class: "rename-input", name: f, value: mixed ? "" : metaStr(top[f]), placeholder: mixed ? "(several)" : (META_NUM.has(f) ? "—" : ""), "aria-label": META_LABEL[f], inputmode: META_NUM.has(f) ? "numeric" : null });
      topIn[f] = input;
      return h("label", { class: "me-field", "data-field": f }, h("span", { class: "me-label" }, META_LABEL[f]), h("span", { class: "me-input" }, input));
    };
    const COLS = ["disc_no", "track_no", "title", "artist"];
    const multiDisc = tracks.some((t) => (t.disc_no || 1) > 1);
    const cols = multiDisc ? COLS : COLS.slice(1);
    const cells = new Map(); // track id → {field: input}
    const body = h("tbody", {}, tracks.map((t, r) => {
      const ed = new Set(edits[t.id] || []);
      const ins = {};
      cells.set(t.id, ins);
      const resetBtn = ed.size ? h("button", { type: "button", class: "icon-btn sm me-reset", title: `Back to the file's values (${[...ed].map((f) => META_LABEL[f]).join(", ")})`, "aria-label": `Reset track ${r + 1}`,
        onclick: () => { ins.__reset = true; tr.classList.add("me-will-reset"); resetBtn.disabled = true; } }, icon("undo")) : null;
      const tr = h("tr", { "data-track": t.id }, cols.map((f, c) => {
        const input = h("input", { class: `me-cell${ed.has(f) ? " edited" : ""}`, name: f, value: metaStr(t[f]), "aria-label": `${META_LABEL[f]}, track ${r + 1}`, inputmode: META_NUM.has(f) ? "numeric" : null,
          "data-row": r, "data-col": c });
        input.addEventListener("keydown", (e) => {
          if (e.key === "Enter" || e.key === "ArrowDown" || e.key === "ArrowUp") {
            e.preventDefault();
            const next = body.querySelector(`input[data-row="${r + (e.key === "ArrowUp" ? -1 : 1)}"][data-col="${c}"]`);
            if (next) { next.focus(); next.select(); }
          }
        });
        ins[f] = input;
        return h("td", { class: `me-col-${f}` }, input);
      }), h("td", { class: "me-col-reset" }, resetBtn));
      return tr;
    }));
    const save = async () => {
      const albumSet = {};
      for (const [f, input] of Object.entries(topIn)) {
        const v = input.value.trim();
        const was = top[f] == null ? null : metaStr(top[f]);
        if (was === null && v === "") continue; // "(several)" left alone
        if (v !== was) albumSet[f] = META_NUM.has(f) ? (v === "" ? null : v) : (f === "genre" && v === "" ? null : v);
      }
      const changes = [];
      for (const t of tracks) {
        const ins = cells.get(t.id);
        const set = { ...albumSet };
        for (const f of cols) {
          const v = ins[f].value.trim();
          if (v !== metaStr(t[f])) set[f] = META_NUM.has(f) ? (v === "" ? null : v) : v;
        }
        const ch = { id: t.id, set };
        if (ins.__reset) ch.reset = [...(edits[t.id] || [])].filter((f) => !(f in set));
        if (Object.keys(set).length || ch.reset?.length) changes.push(ch);
      }
      if (!changes.length) return closeModal();
      const r = await saveMeta(changes, "Album saved");
      if (!r) return;
      closeModal();
      const to = r.tracks?.[tracks[0].id];
      if (to && to !== album.id) location.hash = `#/album/${to}`;
    };
    const resetAll = Object.keys(edits).length ? h("button", { type: "button", class: "btn ghost small", onclick: async () => {
      if (!window.confirm("Undo all edits of this album's tracks? They show what the files say again.")) return;
      const r = await saveMeta(tracks.filter((t) => edits[t.id]).map((t) => ({ id: t.id, reset: edits[t.id] })), "Back to the files' values");
      if (!r) return;
      closeModal();
      const to = r.tracks?.[tracks[0].id];
      if (to && to !== album.id) location.hash = `#/album/${to}`;
    } }, icon("undo"), "Undo all edits") : null;
    panel.append(h("h2", {}, "Edit album"),
      h("p", { class: "small muted", style: { marginTop: 0 } }, "Changes are kept in Hearth; your music files stay as they are. Album fields apply to every track."),
      h("div", { class: "me-grid me-album" }, field("album"), field("album_artist"), h("div", { class: "me-nums" }, field("year"), field("genre", top.genre === null))),
      h("div", { class: "me-table-wrap" }, h("table", { class: "me-table" },
        h("thead", {}, h("tr", {}, cols.map((f) => h("th", { class: `me-col-${f}` }, META_LABEL[f])), h("th", { class: "me-col-reset" }))), body)),
      h("div", { class: "cv-actions" }, resetAll,
        Object.keys(edits).length ? h("button", { type: "button", class: "btn ghost small", onclick: () => writeFilesModal(tracks.map((t) => t.id), album.id) }, "Write to files…") : null,
        h("span", { class: "spacer" }), h("button", { class: "btn ghost", onclick: closeModal }, "Cancel"), h("button", { class: "btn primary", onclick: save }, "Save")));
    topIn.album.focus();
  }, "meta-edit album-edit");
}

// ---------- selecting tracks, editing several at once ----------
/// Selected tracks of the page (cleared when the page changes). Rows show a check box in their
/// number cell; shift-click selects a range; the selection bar acts on them.
const SEL = { ids: new Set(), last: null, page: "", sp: new Map() }; // sp: Spotify tracks by uri
const pageKey = () => { const r = route(); return `${r.name}/${r.arg ?? ""}`; };
const rowIds = () => [...view().querySelectorAll("tr[data-track]")].map((tr) => +tr.dataset.track);
function selBox(id) {
  return h("input", { type: "checkbox", class: "sel-box", checked: SEL.ids.has(id), "aria-label": "Select this track", tabindex: -1,
    onclick: (e) => { e.stopPropagation(); toggleSel(id, e.currentTarget.checked, e.shiftKey); } });
}
/// For phones: "Select" in a row's ⋯ menu (on desktops the check box does it).
const selectButton = (t) => h("button", { class: "icon-btn sm sel-menu-only", title: "Select", onclick: (e) => { e.stopPropagation(); toggleSel(t.id, !SEL.ids.has(t.id), false); } }, icon("check"));
function toggleSel(id, on, range) {
  if (SEL.page !== pageKey()) { SEL.ids.clear(); SEL.page = pageKey(); }
  if (range && SEL.last != null) {
    const ids = rowIds(), a = ids.indexOf(SEL.last), b = ids.indexOf(id);
    if (a >= 0 && b >= 0) for (const x of ids.slice(Math.min(a, b), Math.max(a, b) + 1)) on ? SEL.ids.add(x) : SEL.ids.delete(x);
  } else if (on) SEL.ids.add(id); else SEL.ids.delete(id);
  SEL.last = id;
  syncSel();
}
function clearSel() { SEL.ids.clear(); SEL.sp.clear(); SEL.last = null; syncSel(); }
/// A Spotify row's check box (Spotify tracks are selected by uri, next to library tracks).
function spSelBox(t) {
  return h("input", { type: "checkbox", class: "sel-box", checked: SEL.sp.has(t.uri), "aria-label": "Select this track", tabindex: -1,
    onclick: (e) => { e.stopPropagation(); toggleSp(t, e.currentTarget.checked); } });
}
function toggleSp(t, on) {
  if (SEL.page !== pageKey()) { SEL.ids.clear(); SEL.sp.clear(); SEL.page = pageKey(); }
  if (on) SEL.sp.set(t.uri, t); else SEL.sp.delete(t.uri);
  syncSel();
}
/// The Spotify rows on the page, as tracks (for Select all).
const spRows = () => [...view().querySelectorAll("tr[data-sp]")].map((tr) => tr.dataset.sp);
/// Check boxes, row highlight and the selection bar follow the selection.
function syncSel() {
  for (const tr of view().querySelectorAll("tr[data-track]")) {
    const on = SEL.ids.has(+tr.dataset.track);
    tr.classList.toggle("selected", on);
    const b = tr.querySelector(".sel-box"); if (b) b.checked = on;
  }
  for (const tr of view().querySelectorAll("tr[data-sp]")) {
    const on = SEL.sp.has(tr.dataset.sp);
    tr.classList.toggle("selected", on);
    const b = tr.querySelector(".sel-box"); if (b) b.checked = on;
  }
  const count = SEL.ids.size + SEL.sp.size;
  document.body.classList.toggle("selecting", count > 0);
  let bar = document.getElementById("selbar");
  if (!count) { bar?.remove(); return; }
  if (!bar) {
    bar = h("div", { id: "selbar", class: "selbar", role: "toolbar", "aria-label": "Selected tracks" });
    document.body.append(bar);
  }
  const ids = () => rowIds().filter((x) => SEL.ids.has(x));
  // Spotify tracks in the page's order, with the library ones (each kind in its own list)
  const sp = () => spRows().filter((u) => SEL.sp.has(u)).map((u) => SEL.sp.get(u));
  const body = () => ({ track_ids: ids(), spotify_items: sp() });
  const rowsOf = new Map([...view().querySelectorAll("tr[data-sp]")].map((tr) => [tr.dataset.sp, tr]));
  bar.replaceChildren(
    h("span", { class: "sel-count" }, `${count} selected`),
    h("button", { class: "btn ghost small", title: "Select all", onclick: () => {
      for (const x of rowIds()) SEL.ids.add(x);
      for (const [u, tr] of rowsOf) if (!SEL.sp.has(u)) tr.querySelector(".sel-box")?.click();
      syncSel();
    } }, icon("check"), h("span", { class: "sel-label" }, "Select all")),
    SEL.ids.size ? h("button", { class: "btn small primary", onclick: () => multiEditModal(ids()) }, icon("pencil"), "Edit…") : null,
    h("button", { class: "btn ghost small", title: "Play next", onclick: () => playNext(body()) }, icon("next-up"), h("span", { class: "sel-label" }, "Play next")),
    h("button", { class: "btn ghost small", title: "Add to queue", onclick: () => addToQueue(body()) }, icon("plus"), h("span", { class: "sel-label" }, "Add to queue")),
    Phone.ok() && S.zoneId !== PHONE_ZONE && !SEL.sp.size ? h("button", { class: "btn ghost small sel-phone", title: "Play on this phone", onclick: () => Phone.play({ tracks: ids() }) }, icon("phone"), h("span", { class: "sel-label" }, "On phone")) : null,
    h("button", { class: "btn ghost small", "data-need": "add", title: "Add to playlist", onclick: (e) => playlistPicker(e.currentTarget, body()) }, icon("list"), h("span", { class: "sel-label" }, "Playlist")),
    h("button", { class: "icon-btn sm", title: "Clear the selection", "aria-label": "Clear the selection", onclick: clearSel }, icon("x")));
  placeSelbar();
}
function placeSelbar() {
  const bar = document.getElementById("selbar");
  if (!bar) return;
  const pl = document.querySelector(".player, .phone-bar");
  const top = pl && pl.getBoundingClientRect().height ? pl.getBoundingClientRect().top : innerHeight;
  bar.style.bottom = `${Math.max(12, innerHeight - top + 12)}px`;
}
addEventListener("resize", placeSelbar);
addEventListener("hashchange", () => { if ((SEL.ids.size || SEL.sp.size) && SEL.page !== pageKey()) clearSel(); });

// text tools for the multi-edit window
const SMALL_WORDS = new Set(["a", "an", "and", "as", "at", "but", "by", "for", "from", "in", "into", "nor", "of", "on", "or", "the", "to", "vs", "via", "with"]);
const keepWord = (w) => /\d/.test(w) || (w.length > 1 && w.length <= 4 && w === w.toUpperCase() && /[A-Z]/.test(w)) || /[a-z][A-Z]/.test(w);
function titleCase(str) {
  const words = str.split(/(\s+|-|\/|\()/);
  const real = words.filter((w) => /\w/.test(w));
  let n = 0;
  return words.map((w) => {
    if (!/\w/.test(w)) return w;
    const first = n === 0, last = n === real.length - 1; n++;
    if (keepWord(w)) return w;
    const lw = w.toLowerCase();
    if (!first && !last && SMALL_WORDS.has(lw)) return lw;
    return lw.replace(/^(\W*)(\w)/, (_, p, c) => p + c.toUpperCase());
  }).join("");
}
function sentenceCase(str) {
  let done = false;
  return str.split(/(\s+)/).map((w) => {
    if (!/\w/.test(w)) return w;
    if (keepWord(w) || w === "I") { done = true; return w; }
    const lw = w.toLowerCase();
    if (!done) { done = true; return lw.replace(/^(\W*)(\w)/, (_, p, c) => p + c.toUpperCase()); }
    return lw;
  }).join("");
}
/// "%n - %t" → a matcher of file names (without extension): fields it fills.
const FN_TOKENS = { n: ["track_no", "(\\d{1,4})"], d: ["disc_no", "(\\d{1,3})"], y: ["year", "(\\d{4})"], t: ["title", "(.+?)"], a: ["artist", "(.+?)"], A: ["album", "(.+?)"] };
function fileNameParser(pattern) {
  const fields = [];
  let re = "";
  for (let i = 0; i < pattern.length; i++) {
    const c = pattern[i];
    if (c === "%" && FN_TOKENS[pattern[i + 1]]) { const [f, r] = FN_TOKENS[pattern[++i]]; fields.push(f); re += r; continue; }
    re += c.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
  }
  if (!fields.length) return null;
  const rx = new RegExp(`^\\s*${re}\\s*$`);
  return (file) => {
    const m = rx.exec(file.replace(/\.[^.]+$/, ""));
    if (!m) return null;
    const out = {};
    fields.forEach((f, i) => { out[f] = META_NUM.has(f) ? String(+m[i + 1]) : m[i + 1].replace(/_/g, " ").trim(); });
    return out;
  };
}

/// Edit several tracks at once: common fields, tools (find and replace, numbering, case, file
/// names, MusicBrainz) and a preview of every change before anything is saved.
function multiEditModal(ids) {
  if (!ids.length) return;
  modal(async (panel) => {
    let rows;
    try { rows = await api("/tracks/meta/list", { method: "POST", body: { ids } }); } catch (e) { panel.append(h("p", {}, `Couldn't read the tracks: ${e.message}`)); return; }
    const draft = new Map(rows.map((r) => [r.id, { ...r.values }]));
    const note = h("div", { class: "small muted me-note", role: "status" });
    const say = (t) => { note.textContent = t; };
    const COMMON = ["artist", "album", "album_artist", "year", "genre", "disc_no"];
    const commonIn = {};
    const commonOf = (f) => { const vals = new Set(rows.map((r) => metaStr(draft.get(r.id)[f]))); return vals.size === 1 ? [...vals][0] : null; };
    const fieldBox = (f) => {
      const c = commonOf(f);
      const input = h("input", { class: "rename-input", name: f, value: c ?? "", placeholder: c === null ? "(several)" : (META_NUM.has(f) ? "—" : ""), "aria-label": META_LABEL[f], inputmode: META_NUM.has(f) ? "numeric" : null });
      input.addEventListener("input", () => { for (const r of rows) draft.get(r.id)[f] = input.value.trim() === "" ? (META_NUM.has(f) || f === "genre" ? null : r.values[f]) : input.value.trim(); input.dataset.touched = "1"; drawPreview(); });
      commonIn[f] = input;
      return h("label", { class: "me-field", "data-field": f }, h("span", { class: "me-label" }, META_LABEL[f]), h("span", { class: "me-input" }, input));
    };
    const refreshCommon = () => { for (const [f, input] of Object.entries(commonIn)) { const c = commonOf(f); input.value = c ?? ""; input.placeholder = c === null ? "(several)" : (META_NUM.has(f) ? "—" : ""); } };
    // the preview: every track with what changes
    const preview = h("div", { class: "me-preview" });
    const changesOf = (r) => FIELDS_ALL.filter((f) => metaStr(draft.get(r.id)[f]) !== metaStr(r.values[f]));
    const drawPreview = () => {
      const n = rows.filter((r) => changesOf(r).length).length;
      preview.replaceChildren(h("div", { class: "me-preview-head" }, n ? `${n} of ${rows.length} tracks change` : `${rows.length} tracks · nothing changed yet`),
        ...rows.map((r) => {
          const ch = changesOf(r), d = draft.get(r.id);
          return h("div", { class: `me-prow${ch.length ? " changed" : ""}`, "data-track": r.id },
            h("div", { class: "me-ptitle" }, h("span", { class: "me-pnum" }, metaStr(d.track_no) || "·"), h("span", { class: "ellipsis" }, d.title), h("span", { class: "me-pfile ellipsis small muted" }, r.file)),
            ch.length ? h("ul", { class: "me-pchanges" }, ch.map((f) => h("li", { "data-field": f }, h("span", { class: "me-pf" }, META_LABEL[f]), h("s", {}, metaStr(r.values[f]) || "—"), " → ", h("b", {}, metaStr(d[f]) || "—")))) : null);
        }));
      save.disabled = !n;
    };
    // tools
    const tool = (name, label, ...kids) => h("details", { class: "me-tool", "data-tool": name }, h("summary", {}, label), h("div", { class: "me-tool-body" }, ...kids));
    const fieldSelect = (fields, sel = fields[0]) => h("select", { class: "select small" }, fields.map((f) => h("option", { value: f, selected: f === sel }, META_LABEL[f])));
    const TEXT_FIELDS = ["title", "artist", "album", "album_artist", "genre"];
    // find and replace
    const frField = fieldSelect(TEXT_FIELDS), frFind = h("input", { class: "rename-input", placeholder: "Find", "aria-label": "Find" }), frRepl = h("input", { class: "rename-input", placeholder: "Replace with", "aria-label": "Replace with" });
    const frRegex = h("input", { type: "checkbox" }), frCase = h("input", { type: "checkbox" });
    const findReplace = () => {
      const f = frField.value, find = frFind.value;
      if (!find) return say("Type what to find.");
      let rx;
      try { rx = new RegExp(frRegex.checked ? find : find.replace(/[.*+?^${}()|[\]\\]/g, "\\$&"), frCase.checked ? "g" : "gi"); } catch (e) { return say(`Not a valid regular expression: ${e.message}`); }
      let n = 0;
      for (const r of rows) {
        const d = draft.get(r.id), v = metaStr(d[f]);
        const nv = v.replace(rx, frRegex.checked ? frRepl.value : () => frRepl.value).trim();
        if (nv !== v) { d[f] = nv || (f === "genre" ? null : v); n++; }
      }
      say(n ? `Replaced in ${n} track${n === 1 ? "" : "s"}.` : "Not found."); refreshCommon(); drawPreview();
    };
    // numbering
    const numStart = h("input", { class: "rename-input", type: "number", min: 1, value: 1, style: { width: "80px" }, "aria-label": "Start at" }), numDisc = h("input", { type: "checkbox", checked: true });
    const number = () => {
      const start = Math.max(1, +numStart.value || 1);
      const per = new Map();
      for (const r of rows) {
        const d = draft.get(r.id), disc = numDisc.checked ? (d.disc_no || 1) : 1;
        const n = per.has(disc) ? per.get(disc) + 1 : start;
        per.set(disc, n);
        d.track_no = n;
      }
      say(`Numbered ${rows.length} tracks in the order shown${numDisc.checked ? ", per disc" : ""}.`); drawPreview();
    };
    // capitalisation
    const capField = fieldSelect(TEXT_FIELDS), capMode = h("select", { class: "select small" }, h("option", { value: "title" }, "Title Case"), h("option", { value: "sentence" }, "Sentence case"));
    const capitalise = () => {
      let n = 0;
      for (const r of rows) { const d = draft.get(r.id), v = metaStr(d[capField.value]); if (!v) continue; const nv = capMode.value === "title" ? titleCase(v) : sentenceCase(v); if (nv !== v) { d[capField.value] = nv; n++; } }
      say(n ? `Changed ${n} track${n === 1 ? "" : "s"}.` : "Already like that."); refreshCommon(); drawPreview();
    };
    // from the file name
    const fnPat = h("input", { class: "rename-input", value: "%n - %t", "aria-label": "File name pattern" });
    const fromFile = () => {
      const parse = fileNameParser(fnPat.value);
      if (!parse) return say("Use at least one of %n %d %t %a %A %y in the pattern.");
      let n = 0;
      for (const r of rows) { const m = parse(r.file); if (!m) continue; Object.assign(draft.get(r.id), Object.fromEntries(Object.entries(m).map(([k, v]) => [k, META_NUM.has(k) ? +v : v]))); n++; }
      say(`${n} of ${rows.length} file names matched.`); refreshCommon(); drawPreview();
    };
    // MusicBrainz
    const first = rows[0].values;
    const mbArtist = h("input", { class: "rename-input", value: commonOf("album_artist") ?? first.album_artist, "aria-label": "Artist" }), mbAlbum = h("input", { class: "rename-input", value: commonOf("album") ?? first.album, "aria-label": "Album" });
    const mbList = h("div", { class: "me-mb-list" });
    const mbSearch = async () => {
      mbList.replaceChildren(h("div", { class: "small muted" }, "Searching MusicBrainz…"));
      let list;
      try { list = await api(`/musicbrainz/releases?${new URLSearchParams({ artist: mbArtist.value.trim(), album: mbAlbum.value.trim() })}`); } catch (e) { mbList.replaceChildren(h("div", { class: "small muted" }, `Couldn't search: ${e.message}`)); return; }
      if (!list.length) return mbList.replaceChildren(h("div", { class: "small muted" }, "No releases found."));
      mbList.replaceChildren(...list.map((rel) => h("button", { type: "button", class: "me-mb-rel", "data-release": rel.id, onclick: () => mbUse(rel.id) },
        h("span", { class: "ellipsis", style: { fontWeight: 600 } }, rel.title), h("span", { class: "ellipsis small muted" }, [rel.artist, rel.date, rel.country, rel.format, plural(rel.tracks, "track")].filter(Boolean).join(" · ")))));
    };
    const mbUse = async (id) => {
      let rel;
      try { rel = await api(`/musicbrainz/releases/${encodeURIComponent(id)}`); } catch (e) { return say(`Couldn't read the release: ${e.message}`); }
      const byPos = new Map(rel.tracks.map((t) => [`${t.disc}/${t.number}`, t]));
      const numbered = rows.every((r) => draft.get(r.id).track_no);
      let n = 0;
      rows.forEach((r, i) => {
        const d = draft.get(r.id);
        const t = numbered ? byPos.get(`${d.disc_no || 1}/${d.track_no}`) : rel.tracks[i];
        if (!t) return;
        Object.assign(d, { title: t.title, artist: t.artist, track_no: t.number, album: rel.title, album_artist: rel.artist });
        if (rel.discs > 1 || d.disc_no) d.disc_no = t.disc;
        if (rel.year) d.year = rel.year;
        n++;
      });
      say(`Matched ${n} of ${rows.length} tracks with “${rel.title}”${numbered ? " by track number" : " in the order shown"}. Check the changes below.`); refreshCommon(); drawPreview();
    };
    const save = h("button", { class: "btn primary", disabled: true }, "Save changes");
    save.addEventListener("click", async () => {
      const changes = rows.map((r) => {
        const set = {};
        for (const f of changesOf(r)) set[f] = draft.get(r.id)[f];
        return { id: r.id, set };
      }).filter((c) => Object.keys(c.set).length);
      const res = await saveMeta(changes, `${changes.length} track${changes.length === 1 ? "" : "s"} saved`);
      if (res) { closeModal(); clearSel(); }
    });
    const anyEdited = rows.some((r) => r.edited.length);
    panel.append(h("h2", {}, `Edit ${rows.length} tracks`),
      h("p", { class: "small muted", style: { marginTop: 0 } }, "Nothing is saved until you press Save; check the changes below first. Your music files stay as they are."),
      h("div", { class: "me-grid me-multi" }, COMMON.map(fieldBox)),
      h("div", { class: "me-tools" },
        tool("replace", "Find and replace", h("div", { class: "te-row" }, frField, frFind, frRepl), h("div", { class: "te-row small" }, h("label", {}, frRegex, " Regular expression"), h("label", {}, frCase, " Match case"), h("span", { class: "spacer" }), h("button", { class: "btn small", onclick: findReplace }, "Replace"))),
        tool("number", "Number the tracks", h("div", { class: "te-row" }, h("span", { class: "small" }, "Start at"), numStart, h("label", { class: "small" }, numDisc, " Start again on each disc"), h("span", { class: "spacer" }), h("button", { class: "btn small", onclick: number }, "Number"))),
        tool("case", "Capitalisation", h("div", { class: "te-row" }, capField, capMode, h("span", { class: "spacer" }), h("button", { class: "btn small", onclick: capitalise }, "Apply"))),
        tool("filename", "From the file names", h("div", { class: "te-row" }, fnPat, h("button", { class: "btn small", onclick: fromFile }, "Fill in")), h("div", { class: "small muted" }, "%n track · %d disc · %t title · %a artist · %A album · %y year; for example “%n - %a - %t”.")),
        !featureOn("core.metadata") ? null : tool("musicbrainz", "Fill from MusicBrainz", h("div", { class: "te-row" }, mbArtist, mbAlbum, h("button", { class: "btn small", onclick: mbSearch }, icon("search"), "Search")), mbList)),
      note,
      preview,
      h("div", { class: "cv-actions" },
        anyEdited ? h("button", { type: "button", class: "btn ghost small", onclick: async () => {
          if (!window.confirm("Undo all edits of these tracks? They show what the files say again.")) return;
          const r = await saveMeta(rows.filter((x) => x.edited.length).map((x) => ({ id: x.id, reset: x.edited })), "Back to the files' values");
          if (r) { closeModal(); clearSel(); }
        } }, icon("undo"), "Undo their edits") : null,
        h("button", { type: "button", class: "btn ghost small", onclick: () => { for (const r of rows) draft.set(r.id, { ...r.values }); refreshCommon(); say("Started over."); drawPreview(); } }, "Start over"),
        anyEdited ? h("button", { type: "button", class: "btn ghost small", title: "Write these tracks' saved edits into their files", onclick: () => writeFilesModal(rows.map((r) => r.id)) }, "Write to files…") : null,
        h("span", { class: "spacer" }), h("button", { class: "btn ghost", onclick: closeModal }, "Cancel"), save));
    drawPreview();
  }, "meta-edit multi-edit");
}
const FIELDS_ALL = ["title", "artist", "album", "album_artist", "track_no", "disc_no", "year", "genre"];

// ---------- writing edits into the files (only when asked) ----------
/// "Write to files": shows what goes into which file (and the album's own cover, if any), asks,
/// writes, and reports per file.
function writeFilesModal(ids, albumId = null) {
  modal(async (panel) => {
    let plan;
    try { plan = await api("/tracks/write/plan", { method: "POST", body: { ids, album_id: albumId } }); } catch (e) { panel.append(h("p", {}, `Couldn't prepare it: ${e.message}`)); return; }
    panel.append(h("h2", {}, "Write to files"));
    if (!plan.files.length && !plan.cover) {
      panel.append(h("p", { class: "muted" }, "Nothing to write: these tracks have no edits in Hearth, and there's no own cover."),
        h("div", { class: "cv-actions" }, h("button", { class: "btn", onclick: closeModal }, "Close")));
      return;
    }
    const ready = plan.files.filter((f) => !f.problem);
    const fmt = (f, v) => (v == null || v === "" ? "(empty)" : String(v));
    const list = h("div", { class: "wf-list" }, plan.files.map((f) => h("div", { class: `wf-file${f.problem ? " problem" : ""}`, "data-file": f.file },
      h("div", { class: "wf-name" }, h("span", { class: "ellipsis", style: { fontWeight: 600 } }, f.file), h("span", { class: "ellipsis small muted" }, f.folder)),
      h("div", { class: "small wf-fields" }, Object.entries(f.fields).map(([k, v]) => h("span", { class: "wf-field" }, h("span", { class: "muted" }, `${META_LABEL[k] || k}: `), fmt(k, v)))),
      f.problem ? h("div", { class: "small wf-problem" }, f.problem) : null)));
    // the cover
    let coverChoice = "none";
    const replace = h("input", { type: "checkbox" });
    const coverPart = plan.cover ? (() => {
      const c = plan.cover, exists = c.folders.filter((x) => x.exists);
      const opt = (value, label, hint) => h("label", { class: "wf-opt" }, h("input", { type: "radio", name: "wf-cover", value, checked: value === "none", onchange: () => { coverChoice = value; update(); } }),
        h("span", {}, label, hint ? h("span", { class: "small muted" }, ` ${hint}`) : null));
      const folderOk = c.mime === "image/jpeg" || c.mime === "image/png";
      return h("section", { class: "wf-cover" }, h("div", { class: "ph" }, "The album's own cover"),
        opt("none", "Keep it in Hearth only"),
        folderOk ? opt("folder", `Save it as ${c.folders[0]?.file} in the album's folder${c.folders.length > 1 ? `s (${c.folders.length})` : ""}`) : null,
        folderOk && exists.length ? h("label", { class: "wf-opt wf-sub small" }, replace, ` Replace the ${exists[0].file} that's already there`) : null,
        opt("embed", `Embed it into the album's ${plural(c.tracks, "file")}`, `(${Math.round(c.bytes / 1024)} KB each)`));
    })() : null;
    const go = h("button", { class: "btn primary" });
    const update = () => {
      const n = ready.length + (coverChoice === "embed" ? 1 : 0);
      go.textContent = ready.length ? `Write ${plural(ready.length, "file")}${coverChoice !== "none" ? " and the cover" : ""}` : (coverChoice !== "none" ? "Write the cover" : "Nothing to write");
      go.disabled = !n && coverChoice === "none";
    };
    const report = h("div", { class: "wf-report", role: "status" });
    go.addEventListener("click", async () => {
      if (!window.confirm("This changes your music files. Only the fields listed are written; every other tag stays. Go ahead?")) return;
      go.disabled = true; go.textContent = "Writing…";
      const r = await attempt(() => post("/tracks/write", { ids, album_id: albumId, cover: coverChoice, replace_cover: replace.checked }));
      if (!r) { update(); return; }
      const failed = r.results.filter((x) => !x.ok);
      const coverMsg = r.cover ? (r.cover === "folder" ? "The cover is in the folder." : r.cover === "embedded" ? "The cover is in the files." : `Cover ${r.cover}`) : "";
      if (!failed.length && !(r.cover || "").startsWith("skipped")) {
        toast(`Written: ${plural(r.written, "file")}${coverMsg ? ". " + coverMsg : ""}`);
        closeModal();
        const to = r.moved?.find(([from]) => from === +route().arg);
        if (route().name === "album" && to) location.hash = `#/album/${to[1]}`;
        return;
      }
      report.replaceChildren(h("div", {}, `Written: ${plural(r.written, "file")}. ${failed.length ? `Not written: ${failed.length} (their edits stay in Hearth).` : ""} ${coverMsg}`),
        h("ul", {}, failed.map((x) => h("li", {}, h("b", {}, x.file), `: ${x.error}`))));
      go.textContent = "Done"; go.disabled = true;
    });
    panel.append(...[
      h("p", { class: "small", style: { marginTop: 0 } }, "This writes Hearth's edits into your music files' tags, so other players see them too. Only the fields listed below are written; every other tag stays as it is. Afterwards these tracks show what their files say."),
      plan.files.length ? h("div", { class: "ph" }, `${plural(plan.files.length, "file")} with edits`) : null,
      plan.files.length ? list : null,
      coverPart, report,
      h("div", { class: "cv-actions" }, h("span", { class: "spacer" }), h("button", { class: "btn ghost", onclick: closeModal }, "Cancel"), go)].filter(Boolean));
    update();
  }, "meta-edit write-files");
}

// ---------- album covers: upload or search online ----------
const COVER_FROM = { upload: "an upload", caa: "the Cover Art Archive", itunes: "iTunes", deezer: "Deezer", discogs: "Discogs" };
const COVER_MAX = 10 << 20;

async function restoreCover(albumId) {
  if (!window.confirm("Go back to the original cover (from the files, the folder or online)?")) return;
  const r = await attempt(() => api(`/albums/${albumId}/cover`, { method: "DELETE" }), "Original cover restored");
  if (r) { closeModal(); onCoverChanged(albumId, r.v); }
}

/// A picture file ready to upload: kept as it is when it's a JPEG, PNG or WebP of at most
/// 3000 px and 10 MB, otherwise scaled down in the browser.
async function coverUploadBlob(file) {
  const ok = ["image/jpeg", "image/png", "image/webp"].includes(file.type) && file.size <= COVER_MAX;
  if (ok) {
    const dims = await new Promise((res) => { const url = URL.createObjectURL(file); const i = document.createElement("img"); i.onload = () => { URL.revokeObjectURL(url); res([i.naturalWidth, i.naturalHeight]); }; i.onerror = () => { URL.revokeObjectURL(url); res(null); }; i.src = url; });
    if (!dims) throw new Error("not a picture");
    if (Math.max(...dims) <= 3000 || !dims[0]) return file;
  }
  return scaledPicture(file, 3000);
}

/// An artist's picture changed: show the new one (or none) wherever it shows.
function onArtistPictureChanged(id, removed = false) {
  if (removed) artMissing.add(`artist:${id}`); else artMissing.delete(`artist:${id}`);
  for (const box of document.querySelectorAll(`.art[data-art="artist:${id}"]`)) {
    box.querySelector("img")?.remove();
    if (!removed) attachImage(box, "artist", id, `?v=${Date.now()}`);
    else if (!box.querySelector(".initials")) box.prepend(h("span", { class: "initials" }, initials(box.dataset.title || "")));
  }
}

/// The "Change picture" window for an artist: drop a picture or pick a file; or remove it.
function artistPictureModal(id, name) {
  modal((panel) => {
    const fileIn = h("input", { type: "file", accept: "image/jpeg,image/png,image/webp", hidden: true });
    const status = h("div", { class: "small muted", role: "status" });
    const upload = async (file) => {
      if (!file) return;
      status.textContent = "Uploading…";
      try {
        const blob = await coverUploadBlob(file).then((b) => (b.size > (4 << 20) ? scaledPicture(file, 1600) : b));
        const res = await fetch(`/api/artists/${id}/image`, { method: "PUT", credentials: "same-origin", headers: { "content-type": blob.type || "application/octet-stream" }, body: blob });
        if (!res.ok) { let m = res.statusText; try { m = (await res.json()).error || m; } catch { /* text */ } throw new Error(m); }
        toast("Picture changed"); closeModal(); onArtistPictureChanged(id);
      } catch (e) { status.textContent = ""; toast(`Couldn't set the picture: ${e.message}`, true); }
    };
    const drop = h("button", { type: "button", class: "cv-drop artist-drop", onclick: () => fileIn.click() },
      icon("plus"), h("div", {}, "Drop a picture here, or click to choose a file"), h("div", { class: "small muted" }, "JPEG, PNG or WebP"));
    fileIn.addEventListener("change", () => upload(fileIn.files?.[0]));
    for (const ev of ["dragover", "dragenter"]) drop.addEventListener(ev, (e) => { e.preventDefault(); drop.classList.add("drag"); });
    drop.addEventListener("dragleave", () => drop.classList.remove("drag"));
    drop.addEventListener("drop", (e) => { e.preventDefault(); drop.classList.remove("drag"); upload(e.dataTransfer?.files?.[0]); });
    const remove = async () => {
      if (!window.confirm(`Remove the picture of ${name}? Hearth won't download one for this artist again.`)) return;
      const ok = await attempt(() => api(`/artists/${id}/image`, { method: "DELETE" }).then(() => true), "Picture removed");
      if (ok) { closeModal(); onArtistPictureChanged(id, true); }
    };
    panel.append(h("h2", {}, `Picture of ${name}`),
      h("div", { class: "cv-top" }, artistArt(id, name, "cv-current"), h("div", { class: "grow", style: { minWidth: 0 } }, drop, fileIn, status)),
      h("div", { class: "cv-actions" },
        artMissing.has(`artist:${id}`) ? null : h("button", { class: "btn ghost", "data-action": "remove", onclick: remove }, icon("x"), "Remove picture"),
        h("span", { class: "spacer" }), h("button", { class: "btn ghost", onclick: closeModal }, "Close")));
  }, "artist-picture");
}

// ---------- Review: recordings and rips waiting to be imported (ripping plan, phase 1) ----------

const REVIEW = { changed: null };
const DRAFT_KIND = { recording: "Recording", rip: "CD", test: "Test" };
const DRAFT_STATE = { recording: "Recording…", ripping: "Ripping…", cutting: "Cutting…", ready: "Ready", problem: "Needs a look" };
function setDraftBadge(n) {
  const a = document.querySelector('#nav a[data-route="review"]');
  if (!a) return;
  let b = a.querySelector(".nav-badge");
  if (!b) { b = h("b", { class: "nav-badge", "aria-label": "waiting" }); a.append(b); }
  b.textContent = n > 99 ? "99+" : String(n || "");
  b.hidden = !n;
}
async function refreshDraftBadge() {
  if (!can("import")) return setDraftBadge(0);
  try { setDraftBadge((await api("/drafts")).drafts.length); } catch { /* not allowed */ }
}
const draftCoverUrl = (d) => (d.cover ? `/api/drafts/${d.id}/cover?v=${d.cover_v}` : null);
const draftTitle = (d) => d.album?.trim() || (d.kind === "recording" ? "Untitled recording" : d.kind === "rip" ? "Audio CD" : "Untitled");
function draftWhen(ms) {
  const d = new Date(ms);
  return d.toLocaleDateString(undefined, { day: "numeric", month: "short" }) + " " + d.toLocaleTimeString(undefined, { hour: "2-digit", minute: "2-digit" });
}

async function renderReview(arg, token) {
  REVIEW.changed = null;
  if (arg === "suggestions") return renderSuggestions(token);
  if (arg) return renderDraft(+arg, token);
  const sug = can("metadata") ? await api("/suggestions").catch(() => null) : null;
  if (stale(token)) return;
  if (!can("import")) {
    if (sug) return renderSuggestions(token);
    return show(h("div", { class: "empty" }, h("h2", {}, "Review"), "Your role may not review recordings and rips."));
  }
  const r = await api("/drafts");
  if (stale(token)) return;
  setDraftBadge(r.drafts.length);
  const card = (d) => h("a", { class: "rv-card", href: `#/review/${d.id}`, "data-draft": d.id },
    urlArt(draftCoverUrl(d), draftTitle(d), "rv-cover"),
    h("div", { class: "grow", style: { minWidth: 0 } },
      h("div", { class: "ellipsis rv-title" }, draftTitle(d)),
      h("div", { class: "ellipsis small" }, d.album_artist || "Unknown artist"),
      h("div", { class: "ellipsis small muted" }, d.kind === "recording" && d.source ? d.source : [d.source || DRAFT_KIND[d.kind] || d.kind, draftWhen(d.created)].join(" · ")),
      d.recording ? h("div", { class: "small rv-live" }, d.recording.cutting ? "Cutting into tracks…" : `Recording · ${fmtTime(d.recording.elapsed_ms)}${d.recording.tracks ? ` · ${d.recording.tracks} track${d.recording.tracks === 1 ? "" : "s"} so far` : ""}`)
        : h("div", { class: "small muted" }, `${d.track_count} track${d.track_count === 1 ? "" : "s"} · ${fmtTime(d.duration_ms)}`),
      d.extra?.stopped ? h("div", { class: "small muted rv-stopped" }, `Stopped: ${d.extra.stopped}`) : null),
    h("span", { class: `badge rv-state rv-${d.state}` }, DRAFT_STATE[d.state] || d.state));
  show(
    h("div", { class: "view-head" }, h("h1", {}, "Review")),
    h("p", { class: "muted small", style: { maxWidth: "680px", marginTop: 0 } },
      "Recordings and CDs Hearth isn't sure about wait here. Check the names and the cover, then import them into your music folder."),
    sug && sug.open ? h("a", { class: "rv-sug-link", href: "#/review/suggestions", "data-open": sug.open },
      icon("list"), ` ${sug.open} suggestion${sug.open === 1 ? "" : "s"} waiting (library fixes, room correction)`) : null,
    ripCards(),
    r.drafts.length ? h("div", { class: "rv-list" }, r.drafts.map(card))
      : h("div", { class: "empty rv-empty" }, h("h2", {}, "Nothing to review"), "New recordings and rips show up here."),
    r.free != null ? h("p", { class: "small muted rv-space" }, `${(r.free / 2 ** 30).toFixed(1)} GB free for drafts`) : null);
}

// ---------- Review → Suggestions (AI plan): proposed fixes that change nothing until accepted ----------
const SUG = { status: "open" };
const SUG_FIELD = { title: "Title", artist: "Artist", album: "Album", album_artist: "Album artist", track_no: "Track", disc_no: "Disc", year: "Year", genre: "Genre" };
async function renderSuggestions(token) {
  if (!can("metadata")) return show(h("div", { class: "empty" }, h("h2", {}, "Suggestions"), "Your role may not change metadata, so it can't decide suggestions."));
  let r;
  try { r = await api(`/suggestions?status=${SUG.status}`); } catch (e) { if (!stale(token)) show(h("div", { class: "empty" }, h("h2", {}, "Suggestions"), e.message)); return; }
  if (stale(token)) return;
  const decide = async (s, how, btn) => {
    btn.disabled = true;
    const ok = await attempt(() => api(`/suggestions/${s.id}/${how}`, { method: "POST" }), how === "accept" ? "Accepted: changed (undo in Settings → Change log)" : "Rejected");
    if (!ok) btn.disabled = false;
    render();
  };
  const val = (v) => (v == null || v === "" ? "—" : String(v));
  const body = (s) => {
    if (s.kind === "metadata") {
      const set = s.changes?.set || {};
      const fields = Object.keys(set);
      const rows = (Array.isArray(s.before) ? s.before : []).map((b) => h("tr", { "data-id": b.id },
        h("td", {}, h("a", { href: s.target.kind === "album" ? `#/album/${b.id}` : `#/search/${encodeURIComponent(`id:${b.id}`)}` }, `${s.target.kind === "album" ? "Album" : "Track"} ${b.id}`)),
        ...fields.map((f) => h("td", {}, b.missing ? "(gone)" : val(b[f]), h("span", { class: "muted" }, " → "), h("b", {}, val(set[f]))))));
      return h("table", { class: "sug-table small" },
        h("thead", {}, h("tr", {}, h("th", {}, ""), ...fields.map((f) => h("th", {}, SUG_FIELD[f] || f)))),
        h("tbody", {}, rows));
    }
    return h("div", { class: "small" }, "Room correction for ", h("code", {}, s.target.output), ": ",
      h("pre", { class: "sug-json small" }, JSON.stringify(s.changes, null, 2)));
  };
  const card = (s) => h("div", { class: "sug-card", "data-suggestion": s.id, "data-kind": s.kind },
    h("div", { class: "sug-head" },
      h("b", {}, s.kind === "metadata" ? "Library fix" : "Room correction"),
      h("span", { class: "small muted" }, ` · ${s.source || "Someone"} · ${draftWhen(s.created_at)}`),
      s.status !== "open" ? h("span", { class: `badge sug-${s.status}` }, s.status === "accepted" ? `accepted by ${s.decided_by || "?"}` : `rejected by ${s.decided_by || "?"}`) : null),
    s.reason ? h("div", { class: "small sug-reason" }, s.reason) : null,
    body(s),
    s.status === "open" ? h("div", { class: "actions" },
      h("button", { class: "btn small", "data-action": "accept", onclick: (e) => decide(s, "accept", e.currentTarget) }, "Accept"),
      h("button", { class: "btn small ghost", "data-action": "reject", onclick: (e) => decide(s, "reject", e.currentTarget) }, "Reject")) : null);
  const tab = (id, label) => h("a", { href: "#/review/suggestions", class: SUG.status === id ? "active" : "", onclick: (e) => { e.preventDefault(); SUG.status = id; render(); } }, label);
  show(
    h("div", { class: "view-head" }, h("h1", {}, "Suggestions"), h("span", { class: "spacer" }), can("import") ? h("a", { class: "btn ghost small", href: "#/review" }, "Back to Review") : null),
    h("p", { class: "muted small", style: { maxWidth: "680px", marginTop: 0 } },
      "Fixes proposed by AI tools (or people) wait here. Nothing changes until you accept one; accepting is a normal edit, so it's written to the files and can be undone in Settings → Change log."),
    h("nav", { class: "tabs" }, tab("open", `Waiting (${r.open})`), tab("all", "All")),
    r.suggestions.length ? h("div", { class: "sug-list" }, r.suggestions.map(card))
      : h("div", { class: "empty sug-empty" }, h("h2", {}, "Nothing waiting"), "Suggestions from AI tools show up here."));
}

async function renderDraft(id, token) {
  let d;
  try { d = await api(`/drafts/${id}`); } catch (e) {
    if (stale(token)) return;
    return show(h("div", { class: "empty" }, h("h2", {}, "Not here any more"), "This draft was imported or discarded. ", h("a", { href: "#/review" }, "Back to Review")));
  }
  if (stale(token)) return;
  const say = (msg) => { status.textContent = msg; };
  const status = h("div", { class: "small muted rv-status", role: "status" });
  const save = async (body) => {
    try { d = await api(`/drafts/${id}`, { method: "PUT", body }); drawTarget(); return true; } catch (e) { toast(`Couldn't save: ${e.message}`, true); return false; }
  };
  // album fields
  const field = (key, label, attrs = {}) => {
    const i = h("input", { class: "rename-input", value: d[key] ?? "", "aria-label": label, "data-field": key, ...attrs });
    i.addEventListener("change", () => {
      const v = i.value.trim();
      save({ [key]: key === "year" ? (v ? +v : null) : v });
    });
    return h("label", { class: "rv-field" }, h("span", { class: "small muted" }, label), i);
  };
  const comp = h("input", { type: "checkbox", checked: d.compilation, "data-field": "compilation" });
  comp.addEventListener("change", () => save({ compilation: comp.checked }));
  // cover
  const coverBox = h("div", { class: "rv-cover-edit" });
  const drawCover = () => {
    const c = urlArt(draftCoverUrl(d), draftTitle(d), "rv-big-cover");
    c.append(h("button", { class: "cover-change", title: "Change cover…", "aria-label": "Change cover", onclick: (e) => {
      e.stopPropagation();
      coverModal({ id, artist: d.album_artist, title: d.album }, { custom: false }, async () => { d = await api(`/drafts/${id}`); drawCover(); },
        { base: `/drafts/${id}`, current: urlArt(draftCoverUrl(d), draftTitle(d), "cv-current") });
    } }, icon("pencil")));
    coverBox.replaceChildren(c);
  };
  drawCover();
  // where it goes
  const target = h("div", { class: "rv-target small" });
  const drawTarget = () => {
    const t = d.target;
    target.replaceChildren(...(t ? [h("span", { class: "muted" }, "Goes to "), h("code", {}, `${t.folder}/`),
      t.exists ? h("span", { class: "rv-exists" }, " · this folder already exists") : ""] : [h("span", { class: "muted" }, "No music folder to import into.")]));
    // the MusicBrainz search follows the album fields until someone types there
    if (!mbArtist.dataset.typed) mbArtist.value = d.album_artist || d.target?.album_artist || "";
    if (!mbAlbum.dataset.typed) mbAlbum.value = d.album || "";
    duration.textContent = `${d.tracks.filter((x) => x.keep).length} of ${d.tracks.length} tracks · ${fmtTime(d.duration_ms)}`;
  };
  const duration = h("span", { class: "small muted" });
  // tracks
  const audio = h("audio", { preload: "none", class: "rv-audio" });
  let playing = null;
  const playBtn = (t) => {
    const b = h("button", { class: "icon-btn rv-play", title: `Listen to ${t.title || `track ${t.pos + 1}`}`, "aria-label": "Listen" }, icon("play"));
    b.addEventListener("click", () => {
      if (playing === t.id && !audio.paused) { audio.pause(); return; }
      audio.src = `/api/drafts/${id}/tracks/${t.id}/audio`; playing = t.id;
      audio.play().catch(() => {});
    });
    return b;
  };
  audio.addEventListener("play", () => { for (const b of tbody.querySelectorAll(".rv-play")) b.replaceChildren(icon(b.closest("tr").dataset.track == playing ? "pause" : "play")); });
  audio.addEventListener("pause", () => { for (const b of tbody.querySelectorAll(".rv-play")) b.replaceChildren(icon("play")); });
  const trackInput = (t, key, label, attrs = {}) => {
    const i = h("input", { class: "rename-input", value: t[key] ?? "", "aria-label": label, "data-field": key, ...attrs });
    i.addEventListener("change", () => {
      const v = i.value.trim();
      save({ tracks: [{ id: t.id, [key]: key === "number" || key === "disc_no" ? (v ? +v : null) : v }] });
    });
    return i;
  };
  const tbody = h("tbody");
  const drawTracks = () => tbody.replaceChildren(...d.tracks.map((t) => {
    const keep = h("input", { type: "checkbox", checked: t.keep, "aria-label": "Keep this track", "data-field": "keep" });
    keep.addEventListener("change", async () => { if (await save({ tracks: [{ id: t.id, keep: keep.checked }] })) row.classList.toggle("off", !keep.checked); });
    const row = h("tr", { "data-track": t.id, class: t.keep ? "" : "off" },
      h("td", {}, keep),
      h("td", { class: "rv-num" }, trackInput(t, "number", "Track number", { type: "number", min: 1, max: 999 })),
      h("td", { class: "rv-num" }, trackInput(t, "disc_no", "Disc", { type: "number", min: 1, max: 999, placeholder: "–" })),
      h("td", {}, trackInput(t, "title", "Title", { placeholder: `Track ${t.number || t.pos + 1}` }),
        t.incomplete ? h("span", { class: "badge rv-incomplete", title: "Cut off at the start or end of the recording" }, "incomplete") : null, arChip(t)),
      h("td", {}, trackInput(t, "artist", "Artist", { placeholder: d.album_artist || "Artist" })),
      h("td", { class: "small muted rv-dur" }, fmtTime(t.duration_ms)),
      h("td", {}, playBtn(t)));
    return row;
  }));
  drawTracks();
  // MusicBrainz
  const mbArtist = h("input", { class: "rename-input", value: d.album_artist, placeholder: "Artist", "aria-label": "Artist" });
  const mbAlbum = h("input", { class: "rename-input", value: d.album, placeholder: "Album", "aria-label": "Album" });
  const mbList = h("div", { class: "me-mb-list" });
  const mbSearch = async () => {
    mbList.replaceChildren(h("div", { class: "small muted" }, "Searching MusicBrainz…"));
    let list;
    try { list = await api(`/musicbrainz/releases?${new URLSearchParams({ artist: mbArtist.value.trim(), album: mbAlbum.value.trim() })}`); } catch (e) { return mbList.replaceChildren(h("div", { class: "small muted" }, `Couldn't search: ${e.message}`)); }
    if (!list.length) return mbList.replaceChildren(h("div", { class: "small muted" }, "No releases found."));
    mbList.replaceChildren(...list.map((rel) => h("button", { type: "button", class: "me-mb-rel", "data-release": rel.id, onclick: () => mbUse(rel) },
      h("span", { class: "ellipsis", style: { fontWeight: 600 } }, rel.title), h("span", { class: "ellipsis small muted" }, [rel.artist, rel.date, rel.country, rel.format, `${rel.tracks} tracks`].filter(Boolean).join(" · ")))));
  };
  const mbUse = async (rel, disc) => {
    say(`Reading “${rel.title}”…`);
    try { d = await post(`/drafts/${id}/musicbrainz`, { release: rel.id, ...(disc ? { disc } : {}) }); } catch (e) { return say(`Couldn't read the release: ${e.message}`); }
    say(`Filled ${d.matched} of ${d.tracks.length} tracks from “${rel.title}”, in order.${rel.tracks !== d.tracks.length ? ` The release has ${rel.tracks} tracks: check the names.` : ""}`);
    redraw();
  };
  for (const i of [mbArtist, mbAlbum]) {
    i.addEventListener("keydown", (e) => { if (e.key === "Enter") mbSearch(); });
    i.addEventListener("input", () => { i.dataset.typed = "1"; });
  }
  // import, discard
  const doImport = async (conflict) => {
    const res = await fetch(`/api/drafts/${id}/import`, { method: "POST", credentials: "same-origin", headers: { "content-type": "application/json" }, body: JSON.stringify(conflict ? { conflict } : {}) });
    const body = await res.json().catch(() => ({}));
    if (res.status === 409) return askConflict(body.folder);
    if (!res.ok) return toast(`Couldn't import: ${body.error || res.statusText}`, true);
    toast(`Imported into ${body.folder}`);
    location.hash = "#/review";
  };
  const askConflict = (folder) => modal((panel) => {
    panel.append(h("h2", {}, "The album folder exists"),
      h("p", {}, "There is already a folder ", h("code", {}, folder), ". Add these tracks to it, or put them in a new folder?"),
      h("div", { class: "cv-actions" }, h("button", { class: "btn ghost", onclick: closeModal }, "Cancel"),
        h("span", { class: "spacer" }),
        h("button", { class: "btn", "data-conflict": "new", onclick: () => { closeModal(); doImport("new"); } }, "New folder"),
        h("button", { class: "btn primary", "data-conflict": "add", onclick: () => { closeModal(); doImport("add"); } }, "Add to it")));
  }, "rv-conflict");
  const discard = async () => {
    if (!window.confirm(`Discard “${draftTitle(d)}”? Its audio is deleted.`)) return;
    if (await attempt(() => api(`/drafts/${id}`, { method: "DELETE" }).then(() => true), "Discarded")) location.hash = "#/review";
  };
  const busy = d.state === "recording" || d.state === "ripping" || d.state === "cutting";
  // a recording whose cut failed (a full disk): its session is still whole, cut it again
  const recut = d.kind === "recording" && d.state === "problem" && !d.tracks.length
    ? h("button", { class: "btn", "data-action": "recut", onclick: async () => { if (await attempt(() => api(`/drafts/${id}/recut`, { method: "POST" }).then(() => true), "Cutting it into tracks…")) REVIEW.changed?.(); } }, "Cut again")
    : null;
  const redraw = () => {
    for (const i of panelFields.querySelectorAll("input[data-field]")) {
      const k = i.dataset.field;
      if (k === "compilation") i.checked = !!d.compilation; else if (document.activeElement !== i) i.value = d[k] ?? "";
    }
    drawCover(); drawTracks(); drawTarget();
  };
  const panelFields = h("div", { class: "rv-fields" },
    field("album", "Album"), field("album_artist", "Album artist"), field("year", "Year", { type: "number", min: 1000, max: 9999, placeholder: "–" }), field("genre", "Genre"),
    h("label", { class: "rv-check small" }, comp, "Compilation (various artists)"));
  REVIEW.changed = async () => {
    // changed elsewhere: follow unless someone is typing here
    if (panelFields.contains(document.activeElement) || tbody.contains(document.activeElement)) return;
    try { d = await api(`/drafts/${id}`); redraw(); } catch { location.hash = "#/review"; }
  };
  show(
    h("div", { class: "view-head" }, h("a", { class: "btn ghost small", href: "#/review" }, "← Review"), h("h1", { class: "ellipsis" }, draftTitle(d)), h("span", { class: "spacer" }),
      h("span", { class: `badge rv-state rv-${d.state}` }, DRAFT_STATE[d.state] || d.state)),
    h("div", { class: "small muted", style: { marginTop: "-6px", marginBottom: "12px" } }, d.kind === "recording" && d.source ? d.source : [d.source || DRAFT_KIND[d.kind], draftWhen(d.created)].filter(Boolean).join(" · "),
      d.problem ? h("span", { class: "rv-problem" }, ` · ${d.problem}`) : null,
      d.extra?.stopped ? h("span", {}, ` · stopped: ${d.extra.stopped}`) : null),
    h("div", { class: "rv-editor" }, coverBox, h("div", { class: "grow", style: { minWidth: 0 } }, panelFields, target)),
    d.extra?.releases?.length > 1 ? h("div", { class: "rv-releases" }, h("div", { class: "section-title" }, "Which release is it?"),
      h("div", { class: "me-mb-list" }, d.extra.releases.map((r) => h("button", { type: "button", class: "me-mb-rel", "data-release": r.id, onclick: () => mbUse({ id: r.id, title: r.title, tracks: r.tracks }, r.disc) },
        h("span", { class: "ellipsis", style: { fontWeight: 600 } }, r.title), h("span", { class: "ellipsis small muted" }, [r.artist, r.date, r.country, r.discs > 1 ? `disc ${r.disc} of ${r.discs}` : null, `${r.tracks} tracks`].filter(Boolean).join(" · ")))))) : null,
    d.extra?.session && !busy ? [h("div", { class: "section-title" }, "Recording"), recEditor(d, (nd) => { d = nd; drawTracks(); drawTarget(); })] : null,
    h("div", { class: "section-title" }, "Tracks ", duration),
    h("table", { class: "tracks rv-tracks" }, h("thead", {}, h("tr", {}, h("th", {}, ""), h("th", {}, "#"), h("th", {}, "Disc"), h("th", {}, "Title"), h("th", {}, "Artist"), h("th", {}, ""), h("th", {}, ""))), tbody),
    audio,
    h("details", { class: "rv-mb" }, h("summary", {}, "Fill from MusicBrainz"),
      h("div", { class: "cv-search" }, mbArtist, mbAlbum, h("button", { class: "btn small", onclick: mbSearch }, icon("search"), "Search")), mbList),
    status,
    h("div", { class: "rv-actions" }, h("button", { class: "btn ghost", "data-action": "discard", onclick: discard }, icon("x"), "Discard"), h("span", { class: "spacer" }), recut,
      h("button", { class: "btn primary", "data-action": "import", disabled: busy, onclick: () => doImport() }, "Import into the library")));
  drawTarget();
}

/// A recording's parts on its waveform (ripping plan, phase 3): move a cut (drag it, or focus it
/// and use the arrow keys), split at the playhead, merge with the next part, delete a part, trim
/// silence; listen from the playhead here or in the zone. Nothing changes until Save cuts.
function recEditor(draft, onSaved) {
  const id = draft.id;
  const SVGNS = "http://www.w3.org/2000/svg";
  const svgEl = (tag, attrs = {}) => { const e = document.createElementNS(SVGNS, tag); for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v); return e; };
  const fromTracks = (d) => d.tracks.filter((t) => t.start_sample != null).map((t) => ({ id: t.id, start: t.start_sample, end: t.end_sample, title: t.title, keep: t.keep }));
  // cut: the selected marker {i, edge} (there's always one once parts exist); stopAt: where a
  // preview of it ends (seconds)
  const st = { rate: 44100, total: 1, from: 0, to: 1, peaks: [], parts: fromTracks(draft), saved: JSON.stringify(fromTracks(draft)), sel: null, head: 0, cut: null, stopAt: null };
  const box = h("div", { class: "rv-rec" });
  const svg = svgEl("svg", { class: "rv-wave", viewBox: "0 0 1000 100", preserveAspectRatio: "none", role: "slider", tabindex: "0", "aria-label": "Playhead", "aria-valuemin": "0" });
  const headLabel = h("span", { class: "small muted rv-head" });
  const over = h("div", { class: "rv-over" });
  const status = h("span", { class: "small muted rv-rec-status", role: "status" });
  const audio = h("audio", { preload: "none", class: "rv-audio rv-session-audio" });
  const secs = (n) => n / st.rate;
  const x = (n) => ((n - st.from) / Math.max(1, st.to - st.from)) * 1000;
  const sampleAt = (clientX) => { const r = svg.getBoundingClientRect(); return Math.round(st.from + ((clientX - r.left) / Math.max(1, r.width)) * (st.to - st.from)); };
  const dirty = () => JSON.stringify(st.parts) !== st.saved;
  const minLen = () => Math.round(st.rate / 2);
  // every marker once, in order (a cut shared by two parts is the earlier part's end)
  const markers = () => st.parts.flatMap((p, i) => {
    const prev = st.parts[i - 1];
    return [...(prev && prev.end === p.start ? [] : [{ i, edge: "start" }]), { i, edge: "end" }];
  });
  const at = (c) => st.parts[c.i]?.[c.edge];
  const sameCut = (a, b) => a && b && a.i === b.i && a.edge === b.edge;
  // the selected marker, or the one nearest the playhead
  const curCut = () => {
    const ms = markers();
    if (!ms.length) return null;
    if (!ms.some((m) => sameCut(m, st.cut))) st.cut = ms.reduce((b, m) => (Math.abs(at(m) - st.head) < Math.abs(at(b) - st.head) ? m : b));
    return st.cut;
  };
  const draw = () => {
    svg.replaceChildren();
    const n = st.peaks.length;
    let d = "";
    st.peaks.forEach(([lo, hi], i) => { const px = (i + 0.5) * (1000 / n); d += `M${px.toFixed(1)} ${(50 - (hi / 127) * 48).toFixed(1)}V${(50 - (lo / 127) * 48 + 0.5).toFixed(1)}`; });
    st.parts.forEach((p, i) => {
      const r = svgEl("rect", { class: `rv-part${st.sel === i ? " sel" : ""}${p.keep === false ? " off" : ""}`, x: x(p.start), y: 0, width: Math.max(0.5, x(p.end) - x(p.start)), height: 100, "data-part": i });
      r.addEventListener("pointerdown", (e) => { e.stopPropagation(); st.sel = i; st.head = sampleAt(e.clientX) || p.start; st.cut = null; seekAudio(); sync(); });
      svg.append(r);
    });
    svg.append(svgEl("path", { class: "rv-peaks", d }));
    // labels, cuts and the playhead are HTML on top (the SVG is stretched)
    over.replaceChildren();
    const pct = (n) => `${(x(n) / 10).toFixed(3)}%`;
    st.parts.forEach((p, i) => {
      if (p.end < st.from || p.start > st.to) return;
      const lab = h("span", { class: "rv-part-label ellipsis", style: { left: pct(Math.max(p.start, st.from)), width: `${Math.max(0, (x(Math.min(p.end, st.to)) - x(Math.max(p.start, st.from))) / 10).toFixed(3)}%` } }, `${i + 1}${p.title ? ` ${p.title}` : ""}`);
      over.append(lab);
    });
    st.parts.forEach((p, i) => {
      for (const edge of ["start", "end"]) {
        const prev = st.parts[i - 1];
        if (edge === "start" && prev && prev.end === p.start) continue; // one handle for a shared cut
        if (p[edge] < st.from || p[edge] > st.to) continue;
        const hnd = h("span", { class: `rv-cut${sameCut(st.cut, { i, edge }) ? " on" : ""}`, style: { left: pct(p[edge]) }, tabindex: "0", role: "slider", "data-part": i, "data-edge": edge,
          "aria-label": `${edge === "start" ? "Start" : "End"} of part ${i + 1}`, "aria-valuenow": secs(p[edge]).toFixed(2), title: `${edge === "start" ? "Start" : "Cut"} at ${fmtTime(secs(p[edge]) * 1000)}: drag, or arrow keys` });
        hnd.addEventListener("pointerdown", (e) => startDrag(e, i, edge));
        hnd.addEventListener("keydown", (e) => {
          if (e.key !== "ArrowLeft" && e.key !== "ArrowRight") return;
          e.preventDefault();
          st.cut = { i, edge };
          nudge(Math.round((e.key === "ArrowLeft" ? -1 : 1) * (e.shiftKey ? 1 : 0.1) * st.rate));
          over.querySelector(`.rv-cut[data-part="${i}"][data-edge="${edge}"]`)?.focus();
        });
        over.append(hnd);
      }
    });
    if (st.head >= st.from && st.head <= st.to) over.append(h("span", { class: "rv-playhead", style: { left: pct(st.head) } }));
    svg.setAttribute("aria-valuemax", secs(st.total).toFixed(2));
    svg.setAttribute("aria-valuenow", secs(st.head).toFixed(2));
  };
  // move one edge, and the neighbour's when they share the cut; never past the neighbours
  const moveEdge = (i, edge, delta) => {
    const p = st.parts[i], prev = st.parts[i - 1], next = st.parts[i + 1];
    if (edge === "end") {
      const shared = next && next.start === p.end;
      const max = shared ? next.end - minLen() : next ? next.start : st.total;
      p.end = Math.max(p.start + minLen(), Math.min(max, p.end + delta));
      if (shared) next.start = p.end;
    } else {
      const min = prev ? prev.end : 0;
      p.start = Math.min(p.end - minLen(), Math.max(min, p.start + delta));
    }
  };
  const startDrag = (e, i, edge) => {
    e.preventDefault(); e.stopPropagation();
    st.cut = { i, edge };
    const at0 = st.parts[i][edge], x0 = sampleAt(e.clientX);
    let moved = false;
    const move = (ev) => { moved = true; moveEdge(i, edge, sampleAt(ev.clientX) - x0 - (st.parts[i][edge] - at0)); st.head = st.parts[i][edge]; draw(); paintButtons(); };
    const up = () => {
      window.removeEventListener("pointermove", move); window.removeEventListener("pointerup", up);
      st.head = st.parts[i][edge]; sync();
      if (moved) preview(); else seekAudio();
    };
    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", up);
  };
  svg.addEventListener("pointerdown", (e) => { st.head = Math.max(0, Math.min(st.total, sampleAt(e.clientX))); st.sel = partAt(st.head); st.cut = null; seekAudio(); sync(); });
  svg.addEventListener("keydown", (e) => {
    if (e.target !== svg || (e.key !== "ArrowLeft" && e.key !== "ArrowRight")) return;
    e.preventDefault();
    st.head = Math.max(0, Math.min(st.total, st.head + Math.round((e.key === "ArrowLeft" ? -1 : 1) * (e.shiftKey ? 1 : 0.1) * st.rate)));
    st.sel = partAt(st.head); st.cut = null; seekAudio(); sync();
  });
  const partAt = (n) => { const i = st.parts.findIndex((p) => n >= p.start && n < p.end); return i < 0 ? null : i; };
  // listening from the playhead
  const play = h("button", { class: "btn small", "data-action": "listen", onclick: () => {
    if (!audio.paused && st.stopAt == null) return audio.pause();
    playFrom(secs(st.head), null);
  } }, icon("play"), "Listen");
  const seekAudio = () => { if (audio.src) try { audio.currentTime = secs(st.head); } catch { /* not loaded */ } };
  // play from `from` (s), until `to` (s; null: on), loading the audio first if needed
  const playFrom = (from, to) => {
    if (!audio.src) audio.src = `/api/drafts/${id}/session/audio`;
    st.stopAt = to;
    const go = () => { try { audio.currentTime = Math.max(0, from); } catch { /* not seekable yet */ } audio.play().catch(() => {}); };
    if (audio.readyState >= 1) go(); else { audio.addEventListener("loadedmetadata", go, { once: true }); audio.load(); }
  };
  // hear the selected marker: a start its first second, an end its last second, a cut shared by
  // two parts the second before and after it; then the playhead goes back to the marker
  const preview = () => {
    const c = curCut(); if (!c) return;
    const p = st.parts[c.i], next = st.parts[c.i + 1], t = secs(p[c.edge]);
    const shared = c.edge === "end" && next && next.start === p.end;
    if (c.edge === "start") playFrom(t, t + 1);
    else playFrom(Math.max(0, t - 1), shared ? t + 1 : t);
  };
  let previewTimer = null;
  // move the selected marker and hear it (a short wait, so quick presses play once)
  const nudge = (delta) => {
    const c = curCut(); if (!c) return;
    moveEdge(c.i, c.edge, delta);
    st.head = at(c); st.sel = c.i; sync();
    clearTimeout(previewTimer); previewTimer = setTimeout(preview, 180);
  };
  const stepCut = (dir) => {
    const ms = markers(), c = curCut(); if (!c) return;
    const k = ms.findIndex((m) => sameCut(m, c)) + dir;
    if (k < 0 || k >= ms.length) return;
    st.cut = ms[k]; st.head = at(st.cut); st.sel = st.cut.i;
    if (!audio.paused) audio.pause();
    seekAudio(); sync();
  };
  const watchStop = () => {
    if (st.stopAt != null && audio.currentTime >= st.stopAt) {
      audio.pause(); st.stopAt = null;
      const c = curCut(); if (c) { st.head = at(c); seekAudio(); }
      sync(); return;
    }
    if (!audio.paused) requestAnimationFrame(watchStop);
  };
  audio.addEventListener("playing", () => requestAnimationFrame(watchStop));
  audio.addEventListener("timeupdate", () => { if (!audio.paused) { st.head = Math.round(audio.currentTime * st.rate); draw(); headLabel.textContent = fmtTime(secs(st.head) * 1000); } });
  audio.addEventListener("play", () => play.replaceChildren(icon("pause"), "Pause"));
  audio.addEventListener("pause", () => play.replaceChildren(icon("play"), "Listen"));
  const inZone = h("button", { class: "btn ghost small", "data-action": "play-zone", onclick: async () => {
    const z = needZone(); if (!z || !(await awayOk(z))) return;
    const i = partAt(st.head), p = i == null ? null : st.parts[i];
    await attempt(() => post(`/drafts/${id}/play`, { zone: z.id, track: p?.id, position_ms: p ? Math.round(secs(st.head - p.start) * 1000) : 0 }), `Playing in ${z.name}`);
  } }, icon("speaker"), "Play in the zone");
  // editing
  const split = h("button", { class: "btn ghost small", "data-action": "split", onclick: () => {
    const i = partAt(st.head); if (i == null) return;
    const p = st.parts[i];
    if (st.head - p.start < minLen() || p.end - st.head < minLen()) return toast("Too close to the part's edge to split", true);
    st.parts.splice(i + 1, 0, { start: st.head, end: p.end, title: "", keep: p.keep });
    p.end = st.head; st.sel = i + 1; sync();
  } }, "Split at playhead");
  const merge = h("button", { class: "btn ghost small", "data-action": "merge", onclick: () => {
    const i = st.sel; if (i == null || i + 1 >= st.parts.length) return;
    st.parts[i].end = st.parts[i + 1].end; st.parts.splice(i + 1, 1); sync();
  } }, "Merge with next");
  const del = h("button", { class: "btn ghost small", "data-action": "delete-part", onclick: () => {
    if (st.sel == null || st.parts.length < 2) return;
    st.parts.splice(st.sel, 1); st.sel = null; sync();
  } }, "Delete part");
  const trim = h("button", { class: "btn ghost small", "data-action": "trim", onclick: async () => {
    if (dirty()) return toast("Save or undo your changes first", true);
    let r; try { r = await api(`/drafts/${id}/trim`); } catch (e) { return toast(`Couldn't trim: ${e.message}`, true); }
    const by = new Map(r.parts.map((p) => [p.id, p]));
    let n = 0;
    for (const p of st.parts) { const t = by.get(p.id); if (t && (t.start !== p.start || t.end !== p.end)) { p.start = t.start; p.end = t.end; n++; } }
    status.textContent = n ? `Silence trimmed from ${n} part${n === 1 ? "" : "s"}: check, then save.` : "No silence to trim.";
    sync();
  } }, "Trim silence");
  const undo = h("button", { class: "btn ghost small", "data-action": "undo", onclick: () => { st.parts = JSON.parse(st.saved); st.sel = null; sync(); } }, "Undo");
  const save = h("button", { class: "btn primary small", "data-action": "save-cuts", onclick: async () => {
    save.disabled = true; status.textContent = "Cutting…";
    try {
      const d = await api(`/drafts/${id}/parts`, { method: "PUT", body: { parts: st.parts.map((p) => ({ ...(p.id ? { id: p.id } : { title: p.title || "" }), start: p.start, end: p.end })) } });
      st.parts = fromTracks(d); st.saved = JSON.stringify(st.parts);
      status.textContent = "Saved."; onSaved(d); sync();
    } catch (e) { status.textContent = ""; toast(`Couldn't save the cuts: ${e.message}`, true); paintButtons(); }
  } }, "Save cuts");
  // zoom around the playhead
  const load = async () => {
    try {
      const w = await api(`/drafts/${id}/waveform?from=${st.from}&to=${st.to}&n=1000`);
      Object.assign(st, { rate: w.rate, total: w.samples, from: w.from, to: w.to, peaks: w.peaks });
      draw(); paintButtons();
    } catch (e) { box.replaceChildren(h("p", { class: "small muted" }, `No waveform: ${e.message}`)); }
  };
  const zoom = (f) => {
    const span = Math.min(st.total, Math.max(st.rate * 2, Math.round((st.to - st.from) * f)));
    const from = Math.max(0, Math.min(st.total - span, Math.round(st.head - span / 2)));
    st.from = from; st.to = from + span; load();
  };
  const zIn = h("button", { class: "icon-btn sm", title: "Zoom in", "aria-label": "Zoom in", "data-action": "zoom-in", onclick: () => zoom(0.25) }, icon("plus"));
  const zOut = h("button", { class: "icon-btn sm rv-zoom-out", title: "Zoom out", "aria-label": "Zoom out", "data-action": "zoom-out", onclick: () => { st.from = 0; st.to = st.total; load(); } }, "–");
  const markerLabel = h("span", { class: "small rv-marker", role: "status" });
  const mBtn = (action, label, title, fn) => h("button", { class: "btn ghost small", "data-action": action, title, "aria-label": title, onclick: fn }, label);
  const markerBar = h("div", { class: "rv-rec-bar rv-marker-bar" },
    mBtn("marker-prev", "⏮", "Previous marker", () => stepCut(-1)),
    markerLabel,
    mBtn("marker-next", "⏭", "Next marker", () => stepCut(1)),
    h("span", { class: "rv-nudge" },
      mBtn("nudge--1", "−1 s", "Marker 1 s earlier", () => nudge(-st.rate)),
      mBtn("nudge--0.1", "−0.1 s", "Marker 0.1 s earlier", () => nudge(-Math.round(st.rate / 10))),
      mBtn("nudge-0.1", "+0.1 s", "Marker 0.1 s later", () => nudge(Math.round(st.rate / 10))),
      mBtn("nudge-1", "+1 s", "Marker 1 s later", () => nudge(st.rate))),
    mBtn("marker-hear", h("span", {}, icon("play"), " Hear"), "Hear the marker (a start: its first second; an end: its last second)", preview));
  const paintButtons = () => {
    const c = curCut();
    markerLabel.textContent = c ? `${c.edge === "start" ? "Start" : st.parts[c.i + 1]?.start === st.parts[c.i].end ? "Cut" : "End"} of part ${c.i + 1} · ${fmtTime(secs(at(c)) * 1000)}.${String(Math.floor((secs(at(c)) % 1) * 10))}` : "No marker";
    for (const b of markerBar.querySelectorAll("button")) b.disabled = !c;
    const i = partAt(st.head), changed = dirty();
    split.disabled = i == null;
    merge.disabled = st.sel == null || st.sel + 1 >= st.parts.length;
    del.disabled = st.sel == null || st.parts.length < 2;
    save.disabled = !changed; undo.disabled = !changed;
    box.classList.toggle("dirty", changed);
    headLabel.textContent = fmtTime(secs(st.head) * 1000);
  };
  const sync = () => { draw(); paintButtons(); };
  box.append(
    h("div", { class: "rv-rec-bar" }, play, headLabel, h("span", { class: "spacer" }), zIn, zOut, inZone),
    h("div", { class: "rv-wave-box" }, svg, over),
    markerBar,
    h("div", { class: "rv-rec-bar" }, split, merge, del, trim, h("span", { class: "spacer" }), status, undo, save),
    audio);
  st.to = Number.MAX_SAFE_INTEGER;
  load();
  return box;
}

// ---------- CD drives and rips (ripping plan, phase 4) ----------
const RIPS = { drives: [], tools: true, prev: new Map() };
async function loadRips() {
  try { Object.assign(RIPS, await api("/rips")); } catch { RIPS.drives = []; }
  // a toast when a rip starts or ends (on any page)
  for (const d of RIPS.drives) {
    const was = RIPS.prev.get(d.id);
    if (was && was !== d.state) {
      if ((d.state === "reading" || d.state === "ripping") && was !== "reading" && was !== "ripping") toast(`Ripping the CD in ${d.name}`);
      else if (d.state === "done") toast(`${d.name}: ${d.message || "done"}`);
      else if (d.state === "error") toast(`${d.name}: ${d.message || "couldn't rip"}`, true);
    }
    RIPS.prev.set(d.id, d.state);
  }
  paintRipCards();
}
const RIP_TOOLS_MISSING = "Install libcdio's tools on that machine (Debian and Raspberry Pi OS: libcdio-utils and cd-paranoia). On the Hearth Pi image: readonly = no in hearth.txt, restart, install, readonly = yes, restart. The drive can rip within a minute, no restart of Hearth needed.";
const RIP_STATE = { idle: "No rip", reading: "Reading the disc…", ripping: "Ripping", done: "Done", error: "Couldn't rip", cancelled: "Cancelled" };
function ripCard(d) {
  const j = d.job;
  const busy = d.state === "reading" || d.state === "ripping";
  const pct = j && j.tracks ? Math.round(((j.track - 1 + (j.fraction || 0)) / j.tracks) * 100) : 0;
  const act = (path, msg) => attempt(() => post(`/rips/${encodeURIComponent(d.id)}/${path}`), msg).then(loadRips);
  return h("div", { class: `rip-card rip-${d.state}`, "data-drive": d.id },
    h("div", { class: "rip-icon" }, icon("album")),
    h("div", { class: "grow", style: { minWidth: 0 } },
      h("div", { class: "ellipsis rip-name" }, d.name, d.enabled ? "" : h("span", { class: "small muted" }, " · ripping off")),
      h("div", { class: "small ellipsis rip-what", title: d.tools_missing ? RIP_TOOLS_MISSING : null }, d.tools_missing ? "Can't rip: cd-info and cd-paranoia aren't installed there" : !d.disc && !busy ? "No disc" : busy && j
        ? [j.album ? `${j.album}: ` : "", `track ${j.track || 1} of ${j.tracks}`, j.speed ? ` · ${j.speed.toFixed(1)}×` : "", j.errors ? ` · ${j.errors} read problem${j.errors === 1 ? "" : "s"}` : ""].join("")
        : d.message || RIP_STATE[d.state] || d.state),
      busy ? h("div", { class: "rip-bar", role: "progressbar", "aria-valuenow": pct, "aria-valuemin": 0, "aria-valuemax": 100 }, h("i", { style: { width: `${pct}%` } })) : null),
    h("div", { class: "rip-actions" },
      busy ? h("button", { class: "btn ghost small", "data-action": "cancel-rip", "data-need": "import", onclick: () => act("cancel", "Cancelled") }, "Cancel")
        : d.disc && !d.tools_missing ? h("button", { class: "btn small", "data-action": "rip", "data-need": "import", onclick: () => act("rip", null) }, "Rip") : null,
      d.disc ? h("button", { class: "btn ghost small", "data-action": "eject", "data-need": "import", onclick: () => act("eject", null) }, "Eject") : null));
}
/// Where the drive cards go (Review, Inputs): filled now and whenever the drives change.
function ripCards() {
  const box = h("div", { class: "rip-cards" });
  paintRipBox(box);
  return box;
}
function paintRipBox(box) {
  box.replaceChildren(...(RIPS.drives.length ? [h("div", { class: "section-title" }, "CD drives"), ...RIPS.drives.map(ripCard),
    RIPS.tools ? null : h("p", { class: "small muted" }, "Ripping needs libcdio's tools on the server (cd-info, cd-paranoia; Debian: libcdio-utils and cd-paranoia; Gentoo: dev-libs/libcdio and dev-libs/libcdio-paranoia).")].filter(Boolean) : []));
}
function paintRipCards() { for (const b of document.querySelectorAll(".rip-cards")) paintRipBox(b); }

/// A ripped track's AccurateRip result, as a small chip.
function arChip(t) {
  let n = null;
  try { n = t.note ? JSON.parse(t.note) : null; } catch { return null; }
  if (!n || !("accuraterip" in n)) return null;
  const cls = n.accuraterip === true ? "ok" : n.accuraterip === false ? "bad" : "none";
  return h("span", { class: `badge ar-chip ar-${cls}`, title: `${n.text} (CRC v1 ${n.crc_v1}, v2 ${n.crc_v2})` },
    n.accuraterip === true ? `accurate ${n.confidence}` : n.accuraterip === false ? "not accurate" : "not in AccurateRip", n.problems ? ` · ${n.problems} problem${n.problems === 1 ? "" : "s"}` : "");
}

/// Settings → Recording and ripping: ripping.
function rippingSettings() {
  const box = h("div", { class: "settings-group", id: "ripping-settings" });
  const draw = async () => {
    let r, rips;
    try { [r, rips] = await Promise.all([api("/settings/ripping"), api("/rips")]); } catch { return box.replaceChildren(); }
    const save = (patch, msg = "Saved") => attempt(() => api("/settings/ripping", { method: "PUT", body: { ...r, ...patch } }), msg).then((x) => { if (x) draw(); });
    const review = h("div", { class: "seg", role: "group", "aria-label": "Review rips" }, [["always", "Always"], ["unsure", "When unsure"], ["never", "Never"]].map(([v, l]) =>
      h("button", { class: r.review === v ? "on" : "", "data-value": v, "aria-pressed": String(r.review === v), onclick: () => save({ review: v }) }, l)));
    const eject = h("input", { type: "checkbox", checked: r.eject, "data-key": "eject" });
    eject.addEventListener("change", () => save({ eject: eject.checked }));
    const secure = h("input", { type: "checkbox", checked: r.secure, "data-key": "secure" });
    secure.addEventListener("change", () => save({ secure: secure.checked }));
    const offset = h("input", { class: "rename-input", type: "number", min: -3000, max: 3000, step: 1, value: r.offset ?? "", placeholder: "0", style: { width: "90px" }, "aria-label": "Drive read offset (samples)" });
    offset.addEventListener("change", () => save({ offset: offset.value === "" ? null : +offset.value }));
    fillWith(box, h("h3", {}, "Ripping CDs"),
      h("p", { class: "muted small", style: { maxWidth: "640px" } }, "An audio CD put into a drive is ripped to FLAC, named from MusicBrainz and checked against AccurateRip. Rips Hearth is sure about go straight into the music folder (as set above); the others wait in Review."),
      rips.tools ? null : h("p", { class: "small" }, "The server needs libcdio's tools for this: cd-info and cd-paranoia (Debian: libcdio-utils and cd-paranoia; Gentoo: dev-libs/libcdio and dev-libs/libcdio-paranoia)."),
      rips.drives.length ? h("div", { class: "rip-drives" }, rips.drives.map((d) => {
        const on = h("input", { type: "checkbox", checked: d.enabled, "data-drive": d.id });
        on.addEventListener("change", () => save({ off: on.checked ? r.off.filter((x) => x !== d.id) : [...r.off, d.id] }));
        return h("label", { class: "te-row small" }, on, `Rip discs put into ${d.name}`,
          d.tools_missing ? h("span", { class: "muted", title: RIP_TOOLS_MISSING }, " · can't rip yet: cd-info and cd-paranoia aren't installed there") : null);
      })) : h("p", { class: "small muted" }, "No CD drive on this server."),
      h("div", { class: "te-row small", style: { marginTop: "8px" } }, "Review rips", review),
      h("label", { class: "te-row small" }, eject, "Eject the disc when done"),
      h("label", { class: "te-row small" }, secure, "Secure reading (slower, retries damaged parts; off: fast)"),
      h("div", { class: "te-row small" }, "Drive read offset", offset, "samples", h("span", { class: "muted" }, "(from AccurateRip's list of drives; needed for its checks to match)")));
  };
  draw();
  return box;
}

/// Settings → Recording and ripping: when a recording stops by itself.
function recordingSettings() {
  const box = h("div", { class: "settings-group", id: "recording-settings" });
  const draw = async () => {
    let r;
    try { r = await api("/settings/recording"); } catch { return box.replaceChildren(); }
    const sil = h("input", { class: "rename-input", type: "number", min: 1, max: 600, step: 1, value: Math.max(1, Math.round(r.silence_stop_s / 60)), style: { width: "80px" }, "aria-label": "Stop after this many minutes of silence" });
    const max = h("input", { class: "rename-input", type: "number", min: 1, max: 24, step: 0.5, value: Math.round(r.max_s / 360) / 10, style: { width: "80px" }, "aria-label": "Longest recording in hours" });
    const saveIt = () => attempt(() => api("/settings/recording", { method: "PUT", body: { silence_stop_s: Math.round(+sil.value * 60), max_s: Math.round(+max.value * 3600) } }), "Saved");
    box.replaceChildren(h("h3", {}, "Recording"),
      h("p", { class: "muted small", style: { maxWidth: "640px" } }, "The record button on an input records it into Review, cut into tracks and named by what the source reports or AcoustID. It stops by itself after a long silence, at the longest length, or when the disk gets full."),
      h("div", { class: "te-row small" }, "Stop after", sil, "minutes of silence, or after", max, "hours",
        h("button", { class: "btn small primary", onclick: saveIt }, "Save")));
  };
  draw();
  return box;
}

/// Settings → Music folders: where imports go and how files are named.
function importSettings() {
  const box = h("div", { class: "settings-group", id: "import-settings" });
  const draw = async () => {
    let r;
    try { r = await api("/settings/import"); } catch { return box.replaceChildren(); }
    const s = r.settings;
    const dir = h("select", { class: "select", "aria-label": "Music folder for imports" }, r.music_dirs.map((m, i) => h("option", { value: m, selected: (s.music_dir || r.music_dir || r.music_dirs[0]) === m }, m)));
    const pat = h("input", { class: "rename-input", value: s.pattern, "aria-label": "Naming pattern", style: { width: "min(420px, 100%)" } });
    const fc = h("input", { type: "checkbox", checked: s.folder_cover });
    const saveIt = async () => { if (await attempt(() => api("/settings/import", { method: "PUT", body: { music_dir: dir.value || null, pattern: pat.value, folder_cover: fc.checked } }), "Saved")) draw(); };
    box.replaceChildren(h("h3", {}, "Importing recordings and rips"),
      h("p", { class: "muted small", style: { maxWidth: "640px" } }, "Where reviewed recordings and CDs go, and how their files are named. ",
        h("code", {}, "{albumartist} {album} {year} {genre} {disc} {track} {title} {artist}"), ". Sets of several discs get “Disc N” folders unless the pattern has {disc}."),
      r.music_dirs.length ? h("div", { class: "te-row" }, h("span", { class: "small" }, "Music folder"), dir) : h("p", { class: "small" }, "There is no music folder yet (music_dirs in hearth.toml)."),
      h("div", { class: "te-row", style: { marginTop: "8px" } }, h("span", { class: "small" }, "Files"), pat,
        h("button", { class: "btn ghost small", onclick: () => { pat.value = r.default_pattern; } }, "Default")),
      h("label", { class: "te-row small", style: { marginTop: "8px" } }, fc, "Also put the cover in the album folder (it's always in the files)"),
      h("div", { class: "te-row", style: { marginTop: "8px" } }, h("button", { class: "btn small primary", onclick: saveIt }, "Save"),
        h("span", { class: "small muted" }, `Drafts wait in ${r.staging}${r.free != null ? ` (${(r.free / 2 ** 30).toFixed(1)} GB free)` : ""}`)));
  };
  draw();
  return box;
}

/// The "Change cover" window: search online (filled in with the album's artist and title) or upload.
/// `opts.base`: whose cover (default the album's API path), `opts.current`: the picture shown.
function coverModal(album, cover, done, opts = {}) {
  const base = opts.base || `/albums/${album.id}`;
  const changed = (v) => { if (!opts.base) onCoverChanged(album.id, v); };
  modal(async (panel) => {
    const sources = await api("/covers/sources").catch(() => []);
    const on = new Set(sources.filter((x) => x.available).map((x) => x.id));
    const artistIn = h("input", { class: "rename-input", value: album.artist || "", placeholder: "Artist", "aria-label": "Artist" });
    const albumIn = h("input", { class: "rename-input", value: album.title || "", placeholder: "Album", "aria-label": "Album" });
    const grid = h("div", { class: "cv-grid", role: "listbox", "aria-label": "Covers found" });
    const status = h("div", { class: "small muted cv-status" });
    const useBtn = h("button", { class: "btn primary", disabled: true }, "Use this cover");
    let token = null, picked = null, seq = 0;
    const chips = h("div", { class: "cv-sources" }, sources.map((x) => {
      const b = h("button", { type: "button", class: `chip${on.has(x.id) ? " on" : ""}`, "data-source": x.id, disabled: !x.available, "aria-pressed": String(on.has(x.id)),
        title: x.available ? `Search ${x.name}` : "Needs your Discogs token (Settings → Metadata and recognition)",
        onclick: () => { on.has(x.id) ? on.delete(x.id) : on.add(x.id); b.classList.toggle("on", on.has(x.id)); b.setAttribute("aria-pressed", String(on.has(x.id))); search(); } }, x.name);
      return b;
    }), sources.some((x) => x.id === "discogs" && !x.available) ? h("a", { class: "small", href: "#/settings/metadata", onclick: () => closeModal() }, "Add a Discogs token") : null);
    const search = async () => {
      const my = ++seq;
      picked = null; useBtn.disabled = true;
      if (!on.size) { grid.replaceChildren(); status.textContent = "Choose at least one source."; return; }
      status.textContent = "Searching…"; grid.classList.add("busy");
      const q = new URLSearchParams({ artist: artistIn.value.trim(), album: albumIn.value.trim(), sources: [...on].join(",") });
      let r;
      try { r = await api(`${base}/cover/search?${q}`); } catch (e) { if (my === seq) { status.textContent = `Search failed: ${e.message}`; grid.classList.remove("busy"); } return; }
      if (my !== seq) return;
      grid.classList.remove("busy");
      token = r.token;
      const name = (id) => sources.find((x) => x.id === id)?.name || id;
      status.textContent = [r.results.length ? `${r.results.length} found` : "Nothing found. Try fewer words, or other sources.",
        ...r.errors.map((e) => `${name(e.source)}: ${e.error}`)].join(" · ");
      grid.replaceChildren(...r.results.map((c) => {
        const tile = h("button", { type: "button", class: "cv-tile", role: "option", "aria-selected": "false", "data-n": c.n, "data-source": c.source, title: `${c.artist} – ${c.title}${c.year ? ` (${c.year})` : ""}` },
          h("img", { src: c.thumb, alt: "", loading: "lazy" }),
          h("span", { class: "cv-cap" }, h("span", { class: "ellipsis cv-title" }, c.title), h("span", { class: "ellipsis small muted" }, [c.artist, c.year].filter(Boolean).join(" · ")),
            h("span", { class: "ellipsis small muted cv-size" }, c.size)),
          h("span", { class: "cv-badge" }, name(c.source)));
        tile.querySelector("img").addEventListener("error", () => tile.remove());
        tile.addEventListener("click", () => {
          picked = c.n; useBtn.disabled = false;
          for (const t of grid.children) { t.classList.toggle("on", t === tile); t.setAttribute("aria-selected", String(t === tile)); }
        });
        tile.addEventListener("dblclick", () => use());
        return tile;
      }));
    };
    const use = async () => {
      if (picked == null || !token) return;
      useBtn.disabled = true; useBtn.textContent = "Downloading…";
      const r = await attempt(() => post(`${base}/cover/pick`, { token, n: picked }), "Cover changed");
      useBtn.textContent = "Use this cover"; useBtn.disabled = false;
      if (r) { closeModal(); changed(r.v); done?.(r.v); }
    };
    useBtn.addEventListener("click", use);
    for (const i of [artistIn, albumIn]) i.addEventListener("keydown", (e) => { if (e.key === "Enter") search(); });
    // upload
    const fileIn = h("input", { type: "file", accept: "image/jpeg,image/png,image/webp", hidden: true });
    const drop = h("div", { class: "cv-drop" }, h("div", { class: "muted" }, "Drop a picture here"), h("button", { type: "button", class: "btn small", onclick: () => fileIn.click() }, icon("plus"), "Choose a file…"), fileIn);
    const upload = async (file) => {
      if (!file) return;
      try {
        const blob = await coverUploadBlob(file);
        const res = await fetch(`/api${base}/cover`, { method: "PUT", credentials: "same-origin", headers: { "content-type": blob.type || "application/octet-stream" }, body: blob });
        if (!res.ok) { let m = res.statusText; try { m = (await res.json()).error || m; } catch { /* text */ } throw new Error(m); }
        const r = await res.json();
        toast("Cover changed"); closeModal(); changed(r.v); done?.(r.v);
      } catch (e) { toast(`Couldn't set the cover: ${e.message}`, true); }
    };
    fileIn.addEventListener("change", () => upload(fileIn.files?.[0]));
    for (const ev of ["dragover", "dragenter"]) drop.addEventListener(ev, (e) => { e.preventDefault(); drop.classList.add("drag"); });
    drop.addEventListener("dragleave", () => drop.classList.remove("drag"));
    drop.addEventListener("drop", (e) => { e.preventDefault(); drop.classList.remove("drag"); upload(e.dataTransfer?.files?.[0]); });
    const current = opts.current || art(album.id, album.title, "cv-current");
    panel.append(h("h2", {}, "Change cover"),
      h("div", { class: "cv-top" }, current,
        h("div", { class: "grow", style: { minWidth: 0 } },
          h("div", { class: "ph" }, "Upload"), drop,
          cover?.custom ? h("button", { type: "button", class: "btn ghost small", style: { marginTop: "8px" }, onclick: () => restoreCover(album.id) }, icon("x"), "Restore original") : null)),
      h("div", { class: "ph" }, "Search online"),
      h("div", { class: "cv-search" }, artistIn, albumIn, h("button", { class: "btn small", onclick: search }, icon("search"), "Search")),
      chips, status, grid,
      h("div", { class: "cv-actions" }, h("button", { class: "btn ghost", onclick: closeModal }, "Cancel"), useBtn));
    search();
  }, "cover-edit");
}

/// Settings → Metadata and recognition: AcoustID, to recognise what plays on line inputs (turntable, CD).
function acoustidSettings() {
  const box = h("div", { class: "settings-group", id: "acoustid" });
  const draw = async () => {
    const st = await api("/recognition").catch(() => null);
    if (!st) return box.replaceChildren();
    const input = h("input", { class: "rename-input", type: "password", autocomplete: "off", placeholder: st.key ? "A key is saved" : "Your AcoustID API key", "aria-label": "AcoustID API key" });
    const save = async (body, msg) => { if (await attempt(() => api("/recognition", { method: "PUT", body }), msg)) draw(); };
    const db = h("input", { class: "rename-input", type: "number", min: -80, max: -20, step: 1, value: st.silence_db, style: { width: "80px" }, "aria-label": "Silence threshold (dBFS)" });
    const ms = h("input", { class: "rename-input", type: "number", min: 300, max: 10000, step: 100, value: st.silence_ms, style: { width: "90px" }, "aria-label": "Silence length (ms)" });
    box.replaceChildren(...[
      h("h3", {}, "AcoustID (recognising records and CDs)"),
      h("p", { class: "muted small", style: { maxWidth: "640px" } },
        "Recognises what plays on an audio input (a turntable, a CD player) by a fingerprint of the sound, with your own free key from acoustid.org (Register an application). Only the fingerprint and the track's length are sent. A track is known once it has ended; after that the next tracks of the same record show as they start."),
      h("div", { class: `small acoustid-fpcalc${st.fpcalc ? " ok" : ""}` }, st.fpcalc ? "fpcalc (Chromaprint) found." : "fpcalc isn't installed on the server: install Chromaprint's tools (Gentoo: media-libs/chromaprint[tools]; Debian: libchromaprint-tools)."),
      h("div", { class: "te-row", style: { marginTop: "8px" } }, input,
        h("button", { class: "btn small primary", onclick: () => { if (input.value.trim()) save({ key: input.value.trim() }, "AcoustID key saved"); } }, "Save"),
        st.key ? h("button", { class: "btn ghost small", onclick: () => save({ key: null }, "AcoustID key removed") }, "Remove") : null),
      h("div", { class: "te-row small", style: { marginTop: "8px" } }, "A new track starts after silence below", db, "dBFS lasting", ms, "ms",
        h("button", { class: "btn ghost small", onclick: () => save({ silence_db: +db.value, silence_ms: +ms.value }, "Saved") }, "Save")),
      st.key && st.fpcalc ? h("p", { class: "muted small" }, "On for every input; switch it off per input in the Inputs view.") : null,
    ].filter(Boolean));
  };
  draw();
  return box;
}

/// Settings → Metadata and recognition: the Discogs token for the cover search (never shown again once saved).
function discogsSettings() {
  const box = h("div", { class: "settings-group", id: "discogs" });
  const draw = async () => {
    const src = await api("/covers/sources").catch(() => []);
    const set = !!src.find((x) => x.id === "discogs")?.available;
    const input = h("input", { class: "rename-input", type: "password", autocomplete: "off", placeholder: set ? "A token is saved" : "Personal access token", "aria-label": "Discogs token" });
    const save = async (token) => { if (await attempt(() => api("/settings/discogs", { method: "PUT", body: { token } }), token ? "Discogs token saved" : "Discogs token removed")) draw(); };
    box.replaceChildren(h("h3", {}, "Discogs (cover search)"),
      h("p", { class: "muted small", style: { maxWidth: "640px" } }, "The cover search can also look on Discogs. It needs your own free token: on discogs.com, Settings → Developers → Generate new token. It is stored on this server and only sent to Discogs."),
      h("div", { class: "te-row" }, input, h("button", { class: "btn small primary", onclick: () => { if (input.value.trim()) save(input.value.trim()); } }, "Save"),
        set ? h("button", { class: "btn ghost small", onclick: () => save(null) }, "Remove") : null));
  };
  draw();
  return box;
}

/// A tag pill: links to the tag's page, or (with onRemove) shows a remove button.
function tagChip(t, opts = {}) {
  const removable = !!opts.onRemove;
  const color = tagColor(t);
  const el = h(removable ? "span" : "a", {
    class: `tchip${t.auto ? " auto" : ""}${opts.small ? " sm" : ""}`,
    href: removable ? null : `#/tag/${t.id}`,
    title: `${catName(t.category_id) ? catName(t.category_id) + ": " : ""}${t.name}${t.auto ? " (from the genre)" : ""}`,
    onclick: (e) => e.stopPropagation(),
  },
  tagIconId(t) ? symbolIcon(tagIconId(t), "tchip-icon") : h("span", { class: "dot", style: { background: color || "var(--text-3)" } }),
  h("span", { class: "ellipsis" }, t.name),
  opts.count != null ? h("span", { class: "n" }, opts.count) : null,
  removable ? h("button", { class: "x", title: t.auto ? `Remove ${t.name} here (the genre itself stays)` : `Remove ${t.name}`,
    onclick: (e) => { e.stopPropagation(); opts.onRemove(t); } }, icon("x")) : null);
  if (color) el.style.setProperty("--tc", color);
  return el;
}

/// Chips grouped under small category labels.
function groupedChips(tags, chip = (t) => tagChip(t)) {
  return byCategory(tags).map(([c, list]) => h("span", { class: "tag-group" }, h("span", { class: "tg-label" }, c.name), list.map(chip)));
}

function categorySelect(selected) {
  const sel = h("select", { class: "select small", "aria-label": "Category" },
    (catsCache || []).map((c) => h("option", { value: c.id, selected: c.id === selected }, c.name)));
  return sel;
}

/// Popover to add/remove tags on an album, track or playlist; existing tags are suggested,
/// a new name creates the tag in the chosen category. `onChange` gets the item's tags.
function tagEditor(anchor, kind, id, onChange) {
  popover(anchor, async (pop) => {
    pop.classList.add("tag-pop");
    const current = h("div", { class: "tchips" }, h("span", { class: "muted small" }, "Loading…"));
    const input = h("input", { class: "rename-input", placeholder: "Add or create a tag…", maxlength: 60, "aria-label": "Add a tag" });
    const sugg = h("div", { class: "tag-sugg" });
    const catBox = h("span");
    pop.append(h("div", { class: "ph" }, "Tags"), current, h("div", { class: "pfoot" }, input, catBox), sugg);
    let mine = [];
    let cat = null;
    const all = () => tagsCache || [];
    const chosenCat = () => +(catBox.firstChild?.value || 0);
    const suggest = () => {
      const raw = input.value.trim(), q = raw.toLowerCase();
      const have = new Set(mine.map((t) => t.id));
      const list = all().filter((t) => !have.has(t.id) && (!q || t.name.toLowerCase().includes(q)))
        .sort((a, b) => (q && b.name.toLowerCase().startsWith(q)) - (q && a.name.toLowerCase().startsWith(q)) || tagCount(b) - tagCount(a)).slice(0, 8);
      const exact = all().some((t) => t.name.toLowerCase() === q && t.category_id === chosenCat());
      sugg.replaceChildren(...[
        ...list.map((t) => h("button", { class: "pi", onclick: () => add({ id: t.id }) },
          h("span", { class: "dot", style: { background: tagColor(t) || "var(--text-3)" } }), h("span", { class: "grow ellipsis" }, t.name),
          h("span", { class: "small muted" }, catName(t.category_id)))),
        raw && !exact ? h("button", { class: "pi", onclick: () => add({ name: raw, category_id: chosenCat() }) }, icon("plus"),
          h("span", { class: "grow ellipsis" }, `Create “${raw}” in ${catName(chosenCat())}`)) : null,
        !list.length && !raw ? h("div", { class: "pi muted small" }, all().length ? "All tags are on here" : "Type a name to create the first tag") : null,
      ].filter(Boolean));
    };
    const paint = (r) => {
      mine = r.tags;
      current.replaceChildren(...(mine.length ? groupedChips(mine, (t) => tagChip(t, { onRemove: remove })) : [h("span", { class: "muted small" }, "No tags yet")]));
      suggest();
      placePopover(pop, anchor);
    };
    const changed = async (r) => {
      if (!r) return;
      input.value = "";
      await getTags(true).catch(() => {});
      paint(r);
      onChange?.(r);
      input.focus();
    };
    const add = async (body) => {
      if (body.category_id) store.set("hearth.tagCat", body.category_id);
      changed(await attempt(() => post(`/tags/of/${kind}/${id}`, body)));
    };
    const remove = async (t) => changed(await attempt(() => api(`/tags/of/${kind}/${id}/${t.id}`, { method: "DELETE" })));
    input.addEventListener("input", suggest);
    input.addEventListener("keydown", (e) => {
      if (e.key !== "Enter" || !input.value.trim()) return;
      const q = input.value.trim().toLowerCase();
      const ex = all().find((t) => t.name.toLowerCase() === q && t.category_id === chosenCat()) || all().find((t) => t.name.toLowerCase() === q);
      add(ex ? { id: ex.id } : { name: input.value.trim(), category_id: chosenCat() });
    });
    const [r] = await Promise.all([api(`/tags/of/${kind}/${id}`), getTags()]);
    const remembered = +store.get("hearth.tagCat", 0);
    cat = catsCache.find((c) => c.id === remembered) || catsCache.find((c) => c.kind === "other") || catsCache[0];
    const sel = categorySelect(cat?.id);
    sel.title = "Category for new tags";
    sel.addEventListener("change", () => { store.set("hearth.tagCat", +sel.value); suggest(); });
    catBox.replaceChildren(sel);
    paint(r);
    input.focus();
  });
}

/// The tag line under an album or playlist title: chips grouped by category, and a button.
function tagLine(kind, id, onChange) {
  const box = h("div", { class: "tag-line" });
  const fill = (r) => {
    box.replaceChildren(...groupedChips(r.tags),
      h("button", { class: "tchip add", "data-need": "metadata", title: "Add or remove tags", onclick: (e) => tagEditor(e.currentTarget, kind, id, (nr) => { fill(nr); onChange?.(nr); }) },
        icon("tag"), r.tags.length ? "Edit" : "Add tags"));
  };
  fill({ tags: [] });
  Promise.all([api(`/tags/of/${kind}/${id}`), getTags()]).then(([r]) => { fill(r); onChange?.(r); }).catch(() => {});
  return box;
}

/// Show each track's tags in its row (skipping ones the album/playlist already shows).
function fillTrackTags(r, skip = []) {
  const hide = new Set(skip.map((t) => t.id));
  for (const row of view().querySelectorAll("tr[data-track]")) {
    const slot = row.querySelector(".ttags");
    if (!slot) continue;
    const tags = (r.tracks?.[row.dataset.track] || []).filter((t) => !hide.has(t.id));
    slot.replaceChildren(...tags.map((t) => tagChip(t, { small: true })));
  }
}

function trackTagButton(t, onChange) {
  return h("button", { class: "icon-btn sm", "data-need": "metadata", title: "Tags", onclick: (e) => { e.stopPropagation(); tagEditor(e.currentTarget, "track", t.id, onChange); } }, icon("tag"));
}

async function renderTags(_arg, token) {
  const all = await getTags(true);
  if (stale(token)) return;
  let f = store.get("hearth.tagFilter", "all");
  if (f !== "all" && !catsCache.some((c) => String(c.id) === String(f))) f = "all";
  let s = store.get("hearth.tagSort", "name");
  const body = h("div");
  const seg = (opts, val, set) => h("div", { class: "seg", role: "group" }, opts.map(([v, l]) =>
    h("button", { class: String(v) === String(val()) ? "on" : "", "aria-pressed": String(String(v) === String(val())), onclick: (e) => { set(v); for (const b of e.currentTarget.parentNode.children) b.classList.toggle("on", b === e.currentTarget); draw(); } }, l)));
  const sorted = (list) => list.sort((a, b) => s === "count" ? tagCount(b) - tagCount(a) || a.name.localeCompare(b.name) : a.name.localeCompare(b.name, undefined, { sensitivity: "base" }));
  const draw = () => {
    store.set("hearth.tagFilter", f); store.set("hearth.tagSort", s);
    const list = all.filter((t) => f === "all" || String(t.category_id) === String(f));
    if (!list.length) return body.replaceChildren(h("p", { class: "muted" }, f === "all" ? "No tags yet. Genres appear here after a scan or once they're looked up; add your own on any album, track or playlist." : "No tags in this category yet."));
    body.replaceChildren(...byCategory(list).map(([c, l]) => h("section", { class: "tag-section" },
      f === "all" ? h("div", { class: "section-title" }, c.name, h("span", { class: "muted small", style: { marginLeft: "8px", fontWeight: 400 } }, `${l.length}`)) : null,
      l.some((t) => t.image_at) ? h("div", { class: "tag-tiles" }, sorted(l.filter((t) => t.image_at)).map((t) => h("a", { class: "tag-tile", href: `#/tag/${t.id}`, "data-tag": t.id },
        h("img", { src: tagImageUrl(t), alt: "", loading: "lazy" }), h("span", { class: "tag-tile-name ellipsis" }, tagIconId(t) ? symbolIcon(tagIconId(t)) : null, t.name), h("span", { class: "n" }, tagCount(t))))) : null,
      h("div", { class: "tag-cloud" }, sorted(l.filter((t) => !t.image_at)).map((t) => tagChip(t, { count: tagCount(t) }))))));
  };
  const newBtn = h("button", { class: "btn small", "data-need": "metadata", onclick: async () => {
    const name = window.prompt("New tag");
    if (!name?.trim()) return;
    const r = await attempt(() => post("/tags", { name: name.trim(), category_id: f === "all" ? undefined : +f }));
    if (r) location.hash = `#/tag/${r.id}`;
  } }, icon("plus"), "New tag");
  draw();
  show(h("div", { class: "view-head" }, h("h1", {}, "Tags"), h("span", { class: "muted" }, `${all.length}`), h("span", { class: "spacer" }),
    h("a", { class: "btn ghost small", href: "#/settings/tags" }, "Manage"), newBtn),
  h("div", { class: "tag-tools" },
    seg([["all", "All"], ...catsCache.map((c) => [c.id, c.name])], () => f, (v) => (f = v)),
    seg([["name", "A–Z"], ["count", "Most used"]], () => s, (v) => (s = v))),
  body);
}

async function renderTag(id, token) {
  const [r] = await Promise.all([api(`/tags/${encodeURIComponent(id)}`).catch(() => null), getTags().catch(() => null)]);
  if (stale(token)) return;
  if (!r) return show(h("div", { class: "empty" }, h("h2", {}, "Tag not found"), h("a", { href: "#/tags" }, "All tags")));
  await loadFavs();
  const { tag: t, albums, tracks, playlists } = r;
  const ids = tracks.map((x) => x.id);
  const hero = tagImageUrl(t) ? h("div", { class: "art tag-hero has-picture" }, h("img", { src: tagImageUrl(t), alt: "" }))
    : h("div", { class: "art pl-hero tag-hero" }, tagIconId(t) ? symbolIcon(tagIconId(t)) : icon("tag"));
  if (tagColor(t)) hero.style.setProperty("--tc", tagColor(t));
  const reload = () => renderTag(id, ++renderToken);
  show(
    pageHead(h("div", { class: "album-head" }, hero,
      h("div", { class: "album-meta" },
        h("div", { class: "kicker" }, catName(t.category_id) || "Tag"),
        h("h1", {}, t.name),
        h("div", { class: "facts" }, [plural(t.albums, "album"), plural(t.tracks, "track"), t.playlists ? plural(t.playlists, "playlist") : null, t.genre ? "from genres" : null].filter(Boolean).join(" · ")),
        t.description ? h("div", { class: "tag-desc" }, richText(t.description)) : null,
        t.links?.length ? h("div", { class: "tag-links" }, t.links.map((l) => h("a", { class: "tchip tag-link", href: l.url, target: "_blank", rel: "noopener noreferrer", title: l.url }, icon("link"), h("span", { class: "ellipsis" }, l.name)))) : null,
        h("div", { class: "actions" },
          h("button", { class: "btn primary", disabled: !t.tracks, onclick: () => queue({ tag_id: t.id, mode: "replace" }) }, icon("play"), "Play"),
          h("button", { class: "btn", disabled: !t.tracks, onclick: () => queue({ tag_id: t.id, mode: "append" }) }, icon("plus"), "Add to queue"),
          h("button", { class: "btn ghost", "data-need": "metadata", onclick: () => tagEditModal(t, reload) }, icon("pencil"), "Edit"))))),
    albums.length ? [h("div", { class: "section-title" }, "Albums"), h("div", { class: "grid" }, albums.map(albumCard))] : null,
    playlists.length ? [h("div", { class: "section-title" }, "Playlists"), h("div", { class: "pl-grid" }, playlists.map((p) => h("a", { class: "pl-card", href: `#/playlist/${p.id}` },
      h("div", { class: "pl-icon" }, icon("list")), h("div", { class: "grow", style: { minWidth: 0 } }, h("div", { class: "ellipsis pl-name" }, p.name),
        h("div", { class: "small muted" }, plural(p.track_count, "track"))))))] : null,
    tracks.length ? [h("div", { class: "section-title" }, "Tracks"), h("table", { class: "tracks" }, h("tbody", {}, tracks.map((x, i) =>
      trackRow(x, i, () => queue({ track_ids: ids, mode: "replace", start: i }), { showAlbum: true, number: i + 1, extra: (tr) => [trackTagButton(tr, reload)] }))))] : null,
    !albums.length && !tracks.length && !playlists.length ? h("div", { class: "empty" }, "Nothing carries this tag yet.") : null,
  );
  markPlayingTracks();
}

function swatchRow(current, onPick) {
  return h("div", { class: "swatches" },
    h("button", { class: `sw none${current ? "" : " on"}`, title: "No colour", onclick: () => onPick(null) }),
    TAG_COLORS.map((c) => h("button", { class: `sw${current === c ? " on" : ""}`, title: c, style: { background: c }, onclick: () => onPick(c) })));
}

/// Rename / colour / category / merge / delete a tag (tag page and Settings).
function tagSettingsPopover(anchor, t, done) {
  popover(anchor, async (pop) => {
    pop.classList.add("tag-pop");
    await getTags();
    const name = h("input", { class: "rename-input", value: t.name, maxlength: 60, "aria-label": "Tag name" });
    const save = async (body, msg) => { const r = await attempt(() => api(`/tags/${t.id}`, { method: "PATCH", body }), msg); if (r) { Object.assign(t, r); tagsCache = null; done?.(r); } return r; };
    const cat = categorySelect(t.category_id);
    cat.addEventListener("change", async () => { if (await save({ category_id: +cat.value }, `Moved to ${catName(+cat.value)}`)) closePopover(); else cat.value = t.category_id; });
    const others = tagsCache.filter((x) => x.id !== t.id);
    const into = h("select", { class: "select", "aria-label": "Merge into" }, h("option", { value: "" }, "Merge into…"),
      others.map((x) => h("option", { value: x.id }, `${x.name} (${catName(x.category_id)})`)));
    into.addEventListener("change", async () => {
      const target = others.find((x) => x.id === +into.value);
      if (!target || !window.confirm(`Merge “${t.name}” into “${target.name}”? Everything tagged “${t.name}” gets “${target.name}”, and “${t.name}” is removed.`)) { into.value = ""; return; }
      closePopover();
      if (await attempt(() => post(`/tags/${t.id}/merge`, { into: target.id }), `Merged into ${target.name}`)) {
        tagsCache = null;
        if (route().name === "tag") location.hash = `#/tag/${target.id}`; else done?.();
      }
    });
    const rename = async () => { const v = name.value.trim(); if (v && v !== t.name && await save({ name: v }, "Renamed")) closePopover(); };
    name.addEventListener("keydown", (e) => { if (e.key === "Enter") rename(); });
    pop.append(h("div", { class: "ph" }, "Name"), h("div", { class: "pfoot", style: { borderTop: 0 } }, name, h("button", { class: "btn primary small", onclick: rename }, "Rename")),
      h("div", { class: "ph" }, "Category"), h("div", { style: { padding: "2px 10px 6px" } }, cat),
      h("div", { class: "ph" }, "Colour"), swatchRow(t.color, async (c) => { if (await save({ color: c })) closePopover(); }),
      h("div", { class: "ph" }, "Merge"), h("div", { style: { padding: "2px 10px 6px" } }, into),
      h("div", { class: "pfoot" }, h("span", { class: "small muted grow" }, t.genre ? "Filled from genres; changes stick after rescans." : ""),
        h("button", { class: "btn ghost small danger", onclick: async () => {
          if (!window.confirm(`Delete the tag “${t.name}” everywhere?${t.genre ? " The genre itself stays in your files, but Hearth won't turn it into a tag again unless you create it." : ""}`)) return;
          closePopover();
          if (await attempt(() => api(`/tags/${t.id}`, { method: "DELETE" }).then(() => true), "Tag deleted")) { tagsCache = null; if (route().name === "tag") location.hash = "#/tags"; else done?.(); }
        } }, icon("x"), "Delete")));
    placePopover(pop, anchor);
    name.focus();
  });
}

function categorySettingsPopover(anchor, c, done) {
  popover(anchor, (pop) => {
    pop.classList.add("tag-pop");
    const name = h("input", { class: "rename-input", value: c.name, maxlength: 60, "aria-label": "Category name" });
    const save = async (body, msg) => { const r = await attempt(() => api(`/tags/categories/${c.id}`, { method: "PATCH", body }), msg); if (r) { closePopover(); catsCache = null; done?.(); } };
    const rename = () => { const v = name.value.trim(); if (v && v !== c.name) save({ name: v }, "Renamed"); };
    name.addEventListener("keydown", (e) => { if (e.key === "Enter") rename(); });
    pop.append(h("div", { class: "ph" }, "Name"), h("div", { class: "pfoot", style: { borderTop: 0 } }, name, h("button", { class: "btn primary small", onclick: rename }, "Rename")),
      h("div", { class: "ph" }, "Colour (for its tags without their own)"), swatchRow(c.color, (col) => save({ color: col })),
      h("div", { class: "pfoot" }, h("span", { class: "small muted grow" }, c.kind ? "Built in: can be renamed, not deleted." : ""),
        c.kind ? null : h("button", { class: "btn ghost small danger", onclick: async () => {
          if (!window.confirm(`Delete the category “${c.name}”? Its ${plural(c.tags, "tag")} move to Other.`)) return;
          closePopover();
          if (await attempt(() => api(`/tags/categories/${c.id}`, { method: "DELETE" }).then(() => true), "Category deleted")) { catsCache = null; tagsCache = null; done?.(); }
        } }, icon("x"), "Delete")));
    placePopover(pop, anchor);
    name.focus();
  });
}

function settingsTags() {
  const box = h("div", { class: "settings-group" }, h("div", { class: "loading" }, "Loading…"));
  const fill = async () => {
    const all = await getTags(true);
    const newRow = (placeholder, onCreate) => {
      const input = h("input", { class: "rename-input", placeholder, maxlength: 60, "aria-label": placeholder });
      const go = async () => { const v = input.value.trim(); if (v && await onCreate(v)) fill(); };
      input.addEventListener("keydown", (e) => { if (e.key === "Enter") go(); });
      return [input, go];
    };
    const [catInput, catGo] = newRow("New category, e.g. Mood", (v) => attempt(() => post("/tags/categories", { name: v }), `Created ${v}`));
    const [tagInput, tagGo] = newRow("New tag name", (v) => attempt(() => post("/tags", { name: v, category_id: +tagCat.value }), `Created ${v}`));
    const tagCat = categorySelect(+store.get("hearth.tagCat", 0) || catsCache.find((c) => c.kind === "other")?.id);
    tagCat.addEventListener("change", () => store.set("hearth.tagCat", +tagCat.value));
    box.replaceChildren(
      h("p", { class: "muted", style: { marginTop: 0, maxWidth: "640px" } },
        "Tags are shared across the library and sorted into categories. Genres from your files, or looked up on MusicBrainz when the files have none, fill the Genre category on their own; renaming, moving, merging or deleting them sticks. Removing a genre tag from one album or track only affects that item."),
      h("div", { class: "section-title" }, "Categories"),
      h("div", { class: "tag-admin" }, catsCache.map((c) => h("div", { class: "tag-admin-row" },
        h("span", { class: "cat-name" }, h("span", { class: "dot", style: { background: c.color || "var(--text-3)" } }), c.name),
        h("span", { class: "small muted grow" }, [c.kind ? "built in" : null, plural(c.tags, "tag")].filter(Boolean).join(" · ")),
        h("button", { class: "btn ghost small", onclick: (e) => categorySettingsPopover(e.currentTarget, c, fill) }, icon("pencil"), "Edit")))),
      h("div", { class: "tag-new" }, catInput, h("button", { class: "btn small", onclick: catGo }, icon("plus"), "Add category")),
      h("div", { class: "section-title" }, "Tags"),
      h("div", { class: "tag-new" }, tagInput, tagCat, h("button", { class: "btn primary small", onclick: tagGo }, icon("plus"), "Create")),
      ...(all.length ? byCategory(all).map(([c, list]) => h("div", { class: "tag-admin" },
        h("div", { class: "tg-label", style: { margin: "12px 0 4px" } }, c.name),
        list.map((t) => h("div", { class: "tag-admin-row" },
          tagChip(t),
          h("span", { class: "small muted grow" }, [t.genre ? "from genres" : null, plural(t.albums, "album"), plural(t.tracks, "track"), t.playlists ? plural(t.playlists, "playlist") : null].filter(Boolean).join(" · ")),
          h("button", { class: "btn ghost small", onclick: (e) => tagSettingsPopover(e.currentTarget, t, fill) }, icon("pencil"), "Edit")))))
        : [h("p", { class: "muted" }, "No tags yet.")]));
  };
  fill().catch((e) => box.replaceChildren(e.message));
  return box;
}

// ---------- playback settings ----------
function settingsPlayback() {
  const box = h("div", { class: "settings-group" }, h("div", { class: "loading" }, "Loading…"));
  api("/settings/playback").then((r) => fillPlayback(box, r.replaygain)).catch((e) => box.replaceChildren(e.message));
  return box;
}
function fillPlayback(box, cfg) {
  box.replaceChildren();
  const modes = [["off", "Off"], ["track", "Track"], ["album", "Album"], ["auto", "Auto (album when an album plays in order)"]];
  const sel = h("select", { class: "rg-select", "aria-label": "ReplayGain mode" }, modes.map(([v, l]) => h("option", { value: v, selected: cfg.mode === v }, l)));
  const pre = h("input", { type: "range", min: -6, max: 12, step: 0.5, value: cfg.preamp_db, "aria-label": "ReplayGain preamp" });
  const preVal = h("span", { class: "eq-num" }, fmtDb(cfg.preamp_db));
  setRangeFill(pre);
  const save = throttle(() => attempt(() => api("/settings/playback", { method: "PUT", body: { replaygain: { mode: sel.value, preamp_db: +pre.value } } })), 300);
  sel.addEventListener("change", save);
  pre.addEventListener("input", () => { setRangeFill(pre); preVal.textContent = fmtDb(+pre.value); save(); });
  box.append(
    h("div", { class: "section-title", style: { marginTop: 0 } }, "ReplayGain"),
    h("p", { class: "muted small", style: { maxWidth: "640px", margin: "-6px 0 12px" } },
      "Evens out loudness using the gain values stored in your files' tags, so quiet and loud albums play at a similar level. Peaks are respected, so nothing clips. Files without tags play unchanged."),
    h("div", { class: "device-list" },
      h("div", { class: "device-row" }, h("div", { class: "grow" }, h("div", { style: { fontWeight: 600 } }, "Mode")), sel),
      h("div", { class: "device-row" }, h("div", { class: "grow" }, h("div", { style: { fontWeight: 600 } }, "Preamp"),
        h("div", { class: "small muted" }, "ReplayGain aims fairly low; +3 to +6 dB is common.")), pre, preVal)));
}

// ---------- sleep timer ----------
function sleepLabel(z) {
  const s = z?.sleep;
  if (!s) return "";
  if (s.end_of_track) return "Sleep after this track";
  const min = Math.max(1, Math.round((s.until_ms - Date.now()) / 60000));
  return `Sleep in ${min} min`;
}
function zpSleep(zone) {
  const set = async (body, msg) => { await attempt(() => post(`/zones/${zone.id}/sleep`, body), msg); zpMode("list"); };
  return [
    zpHead(`Sleep timer · ${zone.name}`),
    h("div", { class: "small muted", style: { padding: "0 10px 8px" } }, zone.sleep ? sleepLabel(zone) : "Fades out over 10 seconds, then pauses."),
    h("div", { class: "sleep-grid" },
      [15, 30, 45, 60, 90].map((m) => h("button", { class: "btn ghost small", onclick: () => set({ minutes: m }, `Sleep in ${m} min`) }, `${m} min`)),
      h("button", { class: "btn ghost small", onclick: () => set({ end_of_track: true }, "Sleep after this track") }, "End of track")),
    zone.sleep ? h("div", { class: "pfoot" }, h("button", { class: "btn small", onclick: () => set({}, "Sleep timer off") }, "Turn off")) : null,
  ];
}

// ---------- alarms ----------
const DAY_NAMES = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
function alarmDays(days) {
  if (!days.length || days.length === 7) return "Every day";
  if (days.join() === "1,2,3,4,5") return "Weekdays";
  if (days.join() === "6,7") return "Weekends";
  return days.map((d) => DAY_NAMES[d - 1]).join(", ");
}
function alarmSource(src, ctx) {
  if (src.kind === "album") return ctx.albums.find((a) => a.id === src.id)?.title || "Album";
  if (src.kind === "playlist") return ctx.playlists.find((p) => p.id === src.id)?.name || "Playlist";
  if (src.kind === "radio") return src.station?.name || "Radio";
  return ctx.inputs.find((i) => i.id === src.id)?.name || "Live input";
}
const outputName = (id) => S.outputs.find((o) => o.id === id)?.name || id;

function settingsAlarms() {
  const box = h("div", { class: "settings-group" }, h("div", { class: "loading" }, "Loading…"));
  const load = async () => {
    const [alarms, albums, playlists, stations, inputs] = await Promise.all([
      api("/alarms"), getAlbums(), api("/playlists"), api("/radio/stations").catch(() => []), api("/inputs").catch(() => []),
    ]);
    const ctx = { albums: albums.filter((a) => !a.service), playlists, stations, inputs };
    const rows = alarms.map((a) => {
      const sw = h("input", { type: "checkbox", checked: a.enabled, "aria-label": "Alarm on" });
      sw.addEventListener("change", async () => { await attempt(() => post("/alarms", { ...a, enabled: sw.checked })); load(); });
      return h("div", { class: `device-row alarm-row${a.enabled ? "" : " off"}` },
        h("div", { class: "alarm-time" }, a.time),
        h("div", { class: "grow", style: { minWidth: 0 } },
          h("div", { class: "ellipsis", style: { fontWeight: 600 } }, `${alarmDays(a.days)} · ${alarmSource(a.source, ctx)}`),
          h("div", { class: "small muted ellipsis" }, `${a.outputs.map(outputName).join(" + ")} · volume ${a.volume}${a.fade_s ? ` · fade in ${a.fade_s} s` : ""}`)),
        h("button", { class: "btn ghost small", onclick: () => attempt(() => post(`/alarms/${a.id}/test`), "Alarm started") }, "Test"),
        h("button", { class: "icon-btn sm", title: "Edit", onclick: () => alarmEditor(a, ctx, load) }, icon("pencil")),
        h("button", { class: "icon-btn sm", title: "Delete", onclick: async () => { if (window.confirm(`Delete the ${a.time} alarm?`)) { await attempt(() => api(`/alarms/${a.id}`, { method: "DELETE" })); load(); } } }, icon("x")),
        h("label", { class: "switch" }, sw, h("span", { class: "track" })));
    });
    box.replaceChildren(
      h("p", { class: "muted", style: { marginTop: 0, maxWidth: "640px" } }, "Start music at a set time: speakers are grouped if needed, the volume is set, and it fades in."),
      rows.length ? h("div", { class: "device-list" }, rows) : h("p", { class: "muted small" }, "No alarms yet."),
      h("div", { class: "actions", style: { marginTop: "12px" } }, h("button", { class: "btn primary small", onclick: () => alarmEditor(null, ctx, load) }, icon("plus"), "New alarm")));
  };
  load().catch((e) => box.replaceChildren(e.message));
  return box;
}

function alarmEditor(alarm, ctx, done) {
  const a = alarm ? JSON.parse(JSON.stringify(alarm)) : { time: "07:00", days: [1, 2, 3, 4, 5], outputs: [], source: { kind: "album", id: ctx.albums[0]?.id }, volume: 25, fade_s: 30, enabled: true };
  modal((p) => {
    const time = h("input", { type: "time", value: a.time, class: "rename-input", style: { maxWidth: "140px" } });
    const days = h("div", { class: "chips" }, DAY_NAMES.map((n, i) => {
      const b = h("button", { type: "button", class: `chip day${a.days.includes(i + 1) ? " on" : ""}` }, n);
      b.addEventListener("click", () => { const d = i + 1; a.days = a.days.includes(d) ? a.days.filter((x) => x !== d) : [...a.days, d]; b.classList.toggle("on"); });
      return b;
    }));
    const speakers = h("div", { class: "alarm-speakers" }, S.outputs.filter((o) => o.enabled).map((o) => {
      const cb = h("input", { type: "checkbox", checked: a.outputs.includes(o.id), value: o.id });
      return h("label", { class: "pi" }, cb, h("span", { class: "grow ellipsis" }, o.name), h("span", { class: "small muted" }, KIND_LABEL[o.kind] || o.kind));
    }));
    const kind = h("select", { class: "rg-select" }, [["album", "Album"], ["playlist", "Playlist"], ["radio", "Radio station"], ["input", "Live input"]]
      .map(([v, l]) => h("option", { value: v, selected: a.source.kind === v }, l)));
    const which = h("select", { class: "rg-select", style: { flex: 1, minWidth: 0 } });
    const fillWhich = () => {
      const opts = { album: ctx.albums.map((x) => [x.id, `${x.title} · ${x.artist}`]), playlist: ctx.playlists.map((x) => [x.id, x.name]),
        radio: ctx.stations.map((x) => [x.uuid, x.name]), input: ctx.inputs.map((x) => [x.id, x.name]) }[kind.value];
      const cur = a.source.kind === kind.value ? (a.source.id ?? a.source.station?.uuid) : null;
      which.replaceChildren(...(opts.length ? opts.map(([v, l]) => h("option", { value: v, selected: String(v) === String(cur) }, l)) : [h("option", { value: "" }, "Nothing available")]));
    };
    kind.addEventListener("change", fillWhich);
    fillWhich();
    const vol = h("input", { type: "range", min: 0, max: 100, value: a.volume });
    const volVal = h("span", { class: "eq-num" }, `${a.volume}`);
    setRangeFill(vol);
    vol.addEventListener("input", () => { setRangeFill(vol); volVal.textContent = vol.value; });
    const fade = h("select", { class: "rg-select" }, [0, 10, 30, 60, 120, 300].map((s) => h("option", { value: s, selected: a.fade_s === s }, s ? `${s < 60 ? s + " s" : s / 60 + " min"}` : "No fade")));
    const err = h("div", { class: "small", style: { color: "var(--danger)" } });
    const save = async () => {
      const outputs = [...speakers.querySelectorAll("input:checked")].map((c) => c.value);
      const k = kind.value;
      const source = k === "radio" ? { kind: k, station: ctx.stations.find((x) => x.uuid === which.value) }
        : k === "input" ? { kind: k, id: which.value } : { kind: k, id: +which.value };
      if (!outputs.length) return (err.textContent = "Choose at least one speaker.");
      if (!which.value) return (err.textContent = "Choose what to play.");
      try {
        await post("/alarms", { ...a, time: time.value, outputs, source, volume: +vol.value, fade_s: +fade.value });
        closeModal(); toast("Alarm saved"); done();
      } catch (e) { err.textContent = e.message; }
    };
    p.append(
      h("div", { class: "kicker" }, alarm ? "Edit alarm" : "New alarm"),
      h("h2", {}, "Alarm"),
      h("div", { class: "alarm-form" },
        h("label", {}, h("span", {}, "Time"), time),
        h("div", {}, h("span", { class: "lbl" }, "Days (none = every day)"), days),
        h("div", {}, h("span", { class: "lbl" }, "Speakers"), speakers),
        h("div", {}, h("span", { class: "lbl" }, "Play"), h("div", { style: { display: "flex", gap: "8px" } }, kind, which)),
        h("label", { class: "eq-pre" }, h("span", {}, "Volume"), vol, volVal),
        h("label", {}, h("span", {}, "Fade in"), fade)),
      err,
      h("div", { class: "pfoot" }, h("button", { class: "btn ghost small", onclick: closeModal }, "Cancel"), h("button", { class: "btn primary small", onclick: save }, "Save")));
  }, "alarm-detail");
}

// ---------- queue ----------
/// The queue rows' covers, kept between redraws (the page redraws on every zone event, about
/// once a second while playing; new images each time would reload and flicker). Keyed by cover,
/// several rows of one album each keep their own element.
let Q_ARTS = new Map();
/// What the queue page shows: zone events come about once a second while playing (position,
/// volume) and only redraw it when this changes, so the page stays put (it used to creep).
let Q_SIG = "";
function renderQueue(fromEvent = false) {
  const z = currentZone();
  if (z?.phone) return renderPhoneQueue();
  if (fromEvent === true) {
    if (DRAG.active) return; // not under the finger of someone dragging
    const sig = queueSig(z);
    if (sig === Q_SIG && view().querySelector(".queue-page")) return;
  }
  Q_SIG = queueSig(z);
  if (!z) return show(h("div", { class: "empty" }, h("h2", {}, "No zones"), "Start an endpoint or check your outputs."));
  const head = h("div", { class: "view-head" },
    h("h1", {}, "Queue"), h("span", { class: "muted queue-zone" }, zoneIcon(z), zoneLabel(z)), h("span", { class: "spacer" }),
    z.queue.some((q) => q.track_id > 0 || q.uri) ? h("button", { class: "btn ghost small", "data-need": "playlists", "data-action": "save-queue", onclick: (e) => saveQueuePicker(e.currentTarget, z) }, icon("list"), "Save as playlist") : null,
    !z.external && !z.party && can("replace") && featureOn("core.party") ? h("button", { class: "btn ghost small", "data-action": "party-on", title: "What listeners add becomes a request; requests take turns", onclick: () => attempt(() => api(`/zones/${z.id}/party`, { method: "PUT", body: { on: true } }), "Party mode on") }, icon("users"), "Party mode") : null,
    Plugins.slot("queue.actions", { zone: z }),
    z.queue.length && (can("replace") || (z.state === "stopped" && can("reorder"))) ? h("button", { class: "btn ghost small", onclick: () => attempt(() => api(`/zones/${z.id}/queue`, { method: "DELETE" })) }, "Clear") : null);
  const party = z.party ? partyPanel(z) : null;
  if (z.spotify) {
    const np = shownItem(z);
    return show(head, h("div", { class: "muted small", style: { margin: "-10px 0 14px" } }, `Spotify plays on ${z.spotify.name}; the queue is Spotify's (change it in the Spotify app).`),
      h("ol", { class: "queue-list queue-page sp-queue" },
        np ? h("li", { class: "current" }, itemArt(np), h("div", { class: "qbody" }, h("div", { class: "qt ellipsis" }, np.title, srcPill("spotify")), h("div", { class: "qs ellipsis" }, [np.artist, np.album].filter(Boolean).join(" · "))), h("span", { class: "qd" }, np.duration_ms ? fmtTime(np.duration_ms) : "")) : null,
        z.spotify.next.map((t) => h("li", {}, h("div", { class: "qbody" }, h("div", { class: "qt ellipsis" }, t.title), h("div", { class: "qs ellipsis" }, t.artist))))));
  }
  if (!z.queue.length) return show(head, party, h("div", { class: "empty queue-page" }, h("h2", {}, "The queue is empty"), z.party ? "Add something: in party mode it's a request, and requests take turns." : "Pick an album to start playing."));
  const remaining = z.queue.slice((z.index ?? 0) + 1).reduce((a, q) => a + q.duration_ms, 0);
  const list = h("ol", { class: "queue-list queue-page" });
  const pool = new Map([...Q_ARTS].map(([k, v]) => [k, [...v]]));
  const kept = new Map();
  const rowArt = (q) => {
    const key = q.art_url || `album:${q.album_id || ""}:${coverV.get(q.album_id) ?? ""}:${q.album || q.title}`;
    const a = pool.get(key)?.shift() || itemArt(q);
    if (!kept.has(key)) kept.set(key, []);
    kept.get(key).push(a);
    return a;
  };
  z.queue.forEach((q, i) => {
    const cls = i === z.index ? "current" : z.index != null && i < z.index ? "played" : "";
    list.append(h("li", { class: cls, tabindex: 0, onclick: () => control("jump", { index: i }),
      onkeydown: (e) => { if (e.key === "Enter" && e.target === e.currentTarget) control("jump", { index: i }); } },
    z.external || !mayEditItem(q) ? null : dragHandle(q.title),
    rowArt(q),
    h("div", { class: "qbody" }, h("div", { class: "qt ellipsis" }, q.title, SERVICE_NAME[q.source] ? srcPill(q.source) : null),
      h("div", { class: "qs ellipsis" }, isLive(q) ? (z.live_title || q.artist) : [q.artist, q.album].filter(Boolean).join(" · "),
        ME.mode === "users" && q.added_by_name ? addedBy(q.added_by, q.added_by_name, q.added_at) : null)),
    h("span", { class: "qd" }, q.duration_ms ? fmtTime(q.duration_ms) : h("span", { class: "live-pill" }, "LIVE")),
    q.track_id > 0 ? h("button", { class: "icon-btn sm q-info", title: "Track details", onclick: (e) => { e.stopPropagation(); openTrackDetail(q.track_id); } }, icon("info")) : null,
    z.external || !mayEditItem(q) ? null : h("button", { class: "icon-btn sm", title: "Remove", onclick: (e) => { e.stopPropagation(); attempt(() => api(q.uid ? `/zones/${z.id}/queue/item/${q.uid}` : `/zones/${z.id}/queue/${i}`, { method: "DELETE" })); } }, icon("x"))));
  });
  Q_ARTS = kept;
  // moves by item id ("after that one"), so someone else's edit meanwhile can't misplace it
  if (!z.external && z.queue.some(mayEditItem)) dragSort(list, "li", (from, to) => {
    const uids = z.queue.map((q) => q.uid);
    const [moved] = uids.splice(from, 1);
    uids.splice(to, 0, moved);
    return attempt(() => post(`/zones/${z.id}/queue/move_item`, { uid: moved, after: to > 0 ? uids[to - 1] : null }));
  }, `queue:${z.id}`);
  const keep = keepScroll();
  show(head, h("div", { class: "muted small", style: { margin: "-10px 0 14px" } },
    z.external ? `${z.external}: the speakers play from their own queue; Hearth controls it.` : `${z.queue.length} tracks · ${fmtLong(remaining)} remaining`), party, list);
  keep();
}
function queueSig(z) {
  if (!z) return "";
  return JSON.stringify([z.id, z.index, z.external, z.live_title, z.name, z.party, ME.voter, PEOPLE.v, z.spotify, z.recognized?.title, z.queue.map((q) => [q.uid, q.track_id, q.title, q.artist, q.album, q.duration_ms, q.art_url, q.source, q.added_by, coverV.get(q.album_id)])]);
}
/// May this person reorder or remove this queue item? (everything with "reorder"; else what
/// they queued themselves)
const mayEditItem = (q) => can("reorder") || (meUser() && q.added_by === meUser().id);

// ---------- party mode (requests that take turns, votes, approving) ----------
/// The queue page's party panel: its settings (for those who may replace), the requests that
/// wait for approval, and the approved ones in the order they'll play, with votes.
function partyPanel(z) {
  const pt = z.party;
  const setParty = (body, msg) => attempt(() => api(`/zones/${z.id}/party`, { method: "PUT", body: { on: true, ...body } }), msg);
  const approver = ME.mode !== "users" || ME.admin || (pt.approvers === "users" && meUser()?.role === "user");
  const mine = (r) => r.by_key === ME.voter;
  const seg = (label, cur, opts, key) => h("div", { class: "seg party-seg", role: "group", "aria-label": label, "data-key": key }, opts.map(([v, l]) =>
    h("button", { type: "button", class: cur === v ? "on" : "", "data-value": v, onclick: () => setParty({ [key]: v }) }, l)));
  const auto = h("input", { type: "checkbox", checked: pt.auto_approve, "aria-label": "Approve every request automatically" });
  auto.addEventListener("change", () => setParty({ auto_approve: auto.checked }, auto.checked ? "Every request goes in now" : "Requests wait for approval again"));
  const settings = can("replace") ? h("div", { class: "party-settings" },
    h("label", { class: "party-auto small" }, h("span", { class: "switch" }, auto, h("span", { class: "track" })), "Approve automatically"),
    h("span", { class: "small muted" }, "Requests from"), seg("Requests from", pt.from, [["listeners", "Listeners"], ["everyone", "Everyone"]], "from"),
    h("span", { class: "small muted" }, "Approved by"), seg("Approved by", pt.approvers, [["admins", "Admins"], ["users", "Admins and users"]], "approvers"),
    h("button", { class: "btn ghost small", "data-action": "party-off", onclick: () => attempt(() => api(`/zones/${z.id}/party`, { method: "PUT", body: { on: false } }), "Party mode off: approved requests stay in the queue") }, "End party")) : null;
  const who = (r) => r.by_name || (mine(r) ? "you" : "a guest");
  const row = (r, i, waiting) => {
    const voted = r.voters.includes(ME.voter);
    return h("li", { class: `party-req${mine(r) ? " mine" : ""}`, "data-request": r.id },
      waiting ? null : h("span", { class: "party-n small muted" }, `${i + 1}`),
      r.art_url ? urlArt(r.art_url, r.album || r.title) : art(r.album_id || null, r.album || r.title),
      h("div", { class: "grow", style: { minWidth: 0 } },
        h("div", { class: "ellipsis", style: { fontWeight: 500 } }, r.title, r.tracks > 1 ? h("span", { class: "small muted" }, ` · ${r.tracks} tracks`) : null),
        h("div", { class: "small muted ellipsis" }, [r.artist, `asked by ${who(r)}`].filter(Boolean).join(" · "))),
      waiting ? null : h("button", { class: `btn ghost small party-vote${voted ? " on" : ""}`, "aria-pressed": String(voted), title: voted ? "Take your vote back" : "Vote it up",
        onclick: () => attempt(() => post(`/zones/${z.id}/party/requests/${r.id}/vote`)) }, icon("heart"), `${r.votes}`),
      waiting && approver ? h("button", { class: "btn primary small", "data-action": "approve", onclick: () => attempt(() => post(`/zones/${z.id}/party/requests/${r.id}/approve`)) }, "Approve") : null,
      approver || mine(r) ? h("button", { class: "icon-btn sm", "data-action": "drop", title: mine(r) && !approver ? "Take it back" : "Skip this request", onclick: () => attempt(() => api(`/zones/${z.id}/party/requests/${r.id}`, { method: "DELETE" })) }, icon("x")) : null);
  };
  return h("section", { class: "party-panel" },
    h("div", { class: "party-head" }, icon("users"), h("strong", {}, "Party mode"),
      h("span", { class: "small muted grow" }, pt.auto_approve ? "Requests go in at once and take turns." : "Requests wait for approval, then take turns.")),
    settings,
    pt.pending.length ? h("div", { class: "party-group" }, h("div", { class: "section-title" }, `Waiting for approval (${pt.pending.length})`), h("ol", { class: "party-list pending" }, pt.pending.map((r, i) => row(r, i, true)))) : null,
    h("div", { class: "party-group" }, h("div", { class: "section-title" }, "Requests, in turn"),
      pt.upcoming.length ? h("ol", { class: "party-list upcoming" }, pt.upcoming.map((r, i) => row(r, i, false)))
        : h("div", { class: "small muted" }, "No requests waiting. What listeners add shows up here; everyone gets a turn.")));
}

// ---------- drag to reorder (queue, playlists) ----------
/// While a row is dragged, redraws wait (they would pull the row away from the finger).
const DRAG = { active: false, refocus: null };
/// The grip a row is dragged by (mouse or finger); with the keyboard ↑/↓ move it by one.
function dragHandle(label) {
  return h("button", { type: "button", class: "drag-handle icon-btn sm", title: "Drag to move (or ↑/↓)", "aria-label": `Move ${label}`, onclick: (e) => e.stopPropagation() },
    icon("grip"));
}
/// Rows (children of `list` matching `sel`) reorder by their `.drag-handle`: the row follows
/// the pointer and the others make room; on release `onMove(from, to)` saves it. `key` names
/// the list so a keyboard move can put the focus back on the moved row after the redraw.
function dragSort(list, sel, onMove, key) {
  const rows = () => [...list.children].filter((el) => el.matches(sel));
  const save = async (from, to, handleFocus) => {
    if (from === to) return;
    if (handleFocus) DRAG.refocus = { key, index: to };
    await onMove(from, to);
  };
  list.addEventListener("keydown", (e) => {
    const handle = e.target.closest?.(".drag-handle");
    if (!handle || !["ArrowUp", "ArrowDown"].includes(e.key)) return;
    e.preventDefault(); e.stopPropagation();
    const all = rows(), row = handle.closest(sel), from = all.indexOf(row);
    const to = Math.max(0, Math.min(all.length - 1, from + (e.key === "ArrowUp" ? -1 : 1)));
    if (to === from) return;
    // at once on screen; the redraw after saving confirms it
    if (to < from) list.insertBefore(row, all[to]); else list.insertBefore(row, all[to].nextSibling);
    handle.focus();
    save(from, to, true);
  });
  list.addEventListener("pointerdown", (e) => {
    const handle = e.target.closest?.(".drag-handle");
    if (!handle || (e.button ?? 0) > 0) return;
    const row = handle.closest(sel);
    const from = rows().indexOf(row);
    if (from < 0) return;
    e.preventDefault();
    try { handle.setPointerCapture(e.pointerId); } catch { /* not supported */ }
    DRAG.active = true;
    row.classList.add("dragging");
    list.classList.add("drag-on");
    const scroller = view();
    let lastY = e.clientY, raf = 0;
    const place = () => {
      const others = rows().filter((r) => r !== row);
      const before = others.find((r) => { const b = r.getBoundingClientRect(); return lastY < b.top + b.height / 2; });
      if (before) { if (row.nextSibling !== before) list.insertBefore(row, before); }
      else if (others.length && list.lastElementChild !== row) others.at(-1).after(row);
    };
    // near the top or bottom edge: scroll along
    const edge = () => {
      const r = scroller.getBoundingClientRect(), top = Math.max(r.top, 0), bottom = Math.min(r.bottom, innerHeight);
      const d = lastY < top + 48 ? -(top + 48 - lastY) : lastY > bottom - 48 ? lastY - (bottom - 48) : 0;
      if (d) {
        const step = Math.max(-24, Math.min(24, d / 2));
        if (scroller.scrollHeight > scroller.clientHeight) scroller.scrollTop += step; else window.scrollBy(0, step);
        place();
      }
      raf = requestAnimationFrame(edge);
    };
    raf = requestAnimationFrame(edge);
    const move = (ev) => { lastY = ev.clientY; place(); };
    const end = () => {
      cancelAnimationFrame(raf);
      window.removeEventListener("pointermove", move);
      window.removeEventListener("pointerup", end);
      window.removeEventListener("pointercancel", end);
      row.classList.remove("dragging");
      list.classList.remove("drag-on");
      DRAG.active = false;
      save(from, rows().indexOf(row), false);
    };
    // on the window: the row moves under the pointer, so the pointer leaves the grip
    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", end);
    window.addEventListener("pointercancel", end);
  });
  // after a keyboard move and the redraw: the focus back on the moved row's grip
  if (DRAG.refocus?.key === key) {
    const r = DRAG.refocus;
    DRAG.refocus = null;
    setTimeout(() => rows()[r.index]?.querySelector(".drag-handle")?.focus(), 0);
  }
}

// ---------- zones ----------
/// A zone card's cover: the same element while the album (and its cover version) stays. The
/// page redraws on every zone event; a new image each time would reload and flicker.
const ZV_ARTS = new Map();
function zoneCardArt(z, np) {
  if (!np) { ZV_ARTS.delete(z.id); return h("div", { class: "art" }); }
  const key = np.art_url || `album:${np.album_id}:${coverV.get(np.album_id) ?? ""}`;
  let a = ZV_ARTS.get(z.id);
  if (!a || a.dataset.coverKey !== key) {
    a = itemArt(np);
    a.dataset.coverKey = key;
    ZV_ARTS.set(z.id, a);
  }
  return a;
}

function renderZones() {
  const zones = sortedZones();
  if (!zones.length) return show(h("div", { class: "empty" }, h("h2", {}, "No zones"), "No outputs were found. Check your sound cards, or run hearth-bridge on a machine with speakers."));
  const cards = zones.map((z) => {
    const np = z.now_playing;
    return h("div", { class: `zone-card${z.id === S.zoneId ? " selected" : ""}` },
      h("header", {},
        zoneIcon(z),
        h("h3", { title: z.custom_name ? `Custom name (default: ${z.default_name})` : "" }, zoneLabel(z)),
        h("span", { class: `badge${z.state === "playing" ? " playing" : ""}` }, z.state),
        h("button", { class: "icon-btn sm", title: "Edit name and icon", onclick: (e) => editZonePopover(e.currentTarget, z) }, icon("pencil"))),
      h("div", { class: "zone-np" },
        zoneCardArt(z, np),
        h("div", { style: { minWidth: 0 } },
          h("div", { class: "ellipsis", style: { fontWeight: 500 } }, np ? np.title : "Nothing queued"),
          h("div", { class: "small muted ellipsis" }, np ? `${np.artist} · ${np.album}` : `${z.queue.length} in queue`))),
      h("div", { class: "zone-outputs" }, z.outputs.map((o) => outputRow(o, z))),
      z.in_sync === false
        ? h("div", { class: "small", style: { color: "var(--accent-2)" } },
          "Not in sync: this group mixes devices that keep time separately (for example Sonos and a sound card), so they can drift by a second or more.")
        : null,
      h("div", { class: "zone-actions" },
        z.id === S.zoneId
          ? h("span", { class: "btn small", style: { background: "var(--accent-soft)", color: "var(--accent)", cursor: "default" } }, "Selected")
          : h("button", { class: "btn small", onclick: () => pickZone(z.id) }, "Select"),
        h("button", { class: "btn ghost small", "data-need": "zones", disabled: zones.length < 2 && z.outputs.length < 2, onclick: (e) => openZonePanel(e.currentTarget, "group", z.id) }, icon("link"), "Group"),
        z.outputs.length > 1 ? h("button", { class: "btn ghost small", "data-need": "zones", onclick: () => attempt(() => post(`/zones/${z.id}/ungroup`), "Ungrouped") }, icon("unlink"), "Ungroup") : null,
        z.queue.length && zones.length > 1 ? h("button", { class: "btn ghost small", "data-need": "zones", onclick: (e) => openZonePanel(e.currentTarget, "transfer", z.id) }, icon("move"), "Transfer") : null));
  });
  // Re-rendering while a slider is being dragged would drop the drag; skip until released.
  if (view().querySelector('input[type="range"]:active')) return;
  show(h("div", { class: "view-head" }, h("h1", {}, "Zones"), h("span", { class: "muted" }, `${zones.length}`)), h("div", { class: "zones" }, cards), hiddenNote());
}

function hiddenNote() {
  const n = S.outputs.filter((o) => !o.enabled).length;
  if (!n) return null;
  return h("div", { class: "hidden-note" }, `${n} hidden device${n === 1 ? "" : "s"} · `, h("a", { href: "#/settings/devices" }, "Manage"));
}

// ---------- settings ----------
const DEVICE_GROUPS = [
  ["upnp", "Network players", "UPnP / DLNA renderers and Sonos speakers found on your network."],
  ["cast", "Google Cast", "Chromecast, Nest speakers and Cast-enabled TVs or receivers. They buffer on their own; calibrate them in the app to group them with other speakers."],
  ["mpd", "MPD players", "Music Player Daemon on HiFiBerry OS, Volumio, moOde and similar players."],
  ["ha", "Home Assistant players", "Media players Home Assistant reaches, chosen in Settings → Home Assistant. They buffer on their own, like MPD."],
  ["endpoint", "Other endpoints", "The Android app and other programs playing as Hearth speakers. They stay sample-synced with Hearth's other speakers."],
  ["browser", "Browsers", "Web browsers playing as speakers while Hearth is open in them. They stay in sync with the other Hearth speakers."],
  ["null", "Virtual outputs", "Silent test outputs."],
];

/// Settings in groups (settings plan): each page's id (its address, #/settings/<id>), its name,
/// and words the search finds it by (its section titles and main labels; tests check every
/// section title of a page is in here). Which pages show depends on permissions, built-ins
/// switched off, and whether there's a Sonos or the Android app (renderSettings).
const SETTINGS_GROUPS = [
  ["you", "You", [
    ["account", "Account", "password pin sessions logged in api tokens notifications"],
    ["appearance", "Appearance", "themes theme editor colours colors fonts icon set icons cards backgrounds now playing display wave bar waveform"],
    ["layout", "Layout", "sidebar phone bottom bar start page player bar now playing zone control zone panel album cards track lists columns"],
    ["device", "This device", "this browser as a speaker speaker name secure address https phone app server calibration capture notifications up next updates access from away wireguard vpn"],
  ]],
  ["speakers", "Speakers", [
    ["devices", "Speakers", "devices sound cards shown hidden bridges snapcast buffer sync offset calibration network speakers upnp cast mpd endpoints virtual outputs room correction speaker setup parametric eq bands convolution filter crossover subwoofer level polarity distance test signal"],
    ["zones", "Zones", "zone names icons announcements groups"],
    ["sonos", "Sonos", "stereo pairs pair speaker levels balance left right households"],
  ]],
  ["listening", "Listening", [
    ["playback", "Playback", "replaygain loudness preamp eq presets equalizer curves"],
    ["alarms", "Alarms", "alarm wake up sleep timer"],
    ["streaming", "Streaming and radio", "tidal spotify radio services"],
  ]],
  ["library", "Library", [
    ["library", "Music folders", "music folders scan sound analysis library"],
    ["tags", "Tags and genres", "tags categories genres"],
    ["metadata", "Metadata and recognition", "discogs acoustid recognition metadata lookups token key"],
    ["import", "Recording and ripping", "importing recordings and rips recording ripping cds review naming pattern music folder drives accuraterip eject secure reading read offset"],
  ]],
  ["home", "Home and add-ons", [
    ["homeassistant", "Home Assistant", "connection players announcements media players"],
    ["plugins", "Plugins", "plugins add-ons permissions built-ins features"],
  ]],
  ["household", "Household", [
    ["users", "Users and roles", "people users accounts roles permissions device tokens multi-user"],
    ["changelog", "Change log", "changes history audit who changed"],
    ["about", "About and updates", "about version updates release licence server"],
  ]],
];
/// Where a plugin's settings page goes: the group it asks for (`settings.tab({ group })`), else
/// Home and add-ons.
const pluginGroupOf = (t) => t.group || "home";
/// Pages that moved (settings plan, phase 2): their old addresses still work (links in the docs
/// and in the change log), and land on the section they became.
const SETTINGS_MOVED = { eqpresets: ["playback", "eq-presets"], browser: ["device"], app: ["device"] };
/// The words search finds each page by, learned from the pages as they're shown (their section
/// titles), on top of SETTINGS_GROUPS' own.
const SETTINGS_SEEN = new Map();

function renderSettings() {
  if (route().name !== "settings") return;
  if (route().arg === "correction") {
    const outs = S.outputs.filter((o) => o.enabled);
    const id = outs.some((o) => o.id === corrSel) ? corrSel : outs[0]?.id;
    renderSettings.focus = "speaker-correction";
    location.replace(id ? `#/settings/speaker/${encodeURIComponent(id)}` : "#/settings/devices");
    return;
  }
  const moved = SETTINGS_MOVED[route().arg];
  if (moved) {
    renderSettings.focus = moved[1] || null;
    location.replace(`#/settings/${moved[0]}`);
    return;
  }
  const outs = S.outputs;
  const hasSonos = outs.some((o) => o.kind === "upnp");
  const inApp = !!window.HearthApp;
  const TAB_NEED = { appearance: "appearance", layout: "appearance", zones: "settings", playback: "settings", alarms: "alarms", tags: "metadata", metadata: "settings", devices: "settings", correction: "settings", sonos: "settings", streaming: "settings", homeassistant: "settings", import: "settings", library: "settings" };
  const plugTabs = Plugins.settingsTabs().filter((t) => !t.need || can(t.need));
  const shown = (id) => {
    if (id === "account") return !!meUser();
    if (id === "users" || id === "changelog") return ME.admin && can("users");
    if (id === "plugins") return ME.admin && can("settings");
    if (id === "device") return true;
    if (id === "sonos" && !hasSonos) return false;
    return (!TAB_NEED[id] || can(TAB_NEED[id])) && settingsTabOn(id);
  };
  // a plugin's settings that go into one of these pages as a section (`settings.tab({ page })`),
  // when that page shows here; the others get a page of their own in their group
  const corePages = new Set(SETTINGS_GROUPS.flatMap(([, , pages]) => pages.map(([id]) => id)).filter(shown));
  const inPage = (t) => (t.page && corePages.has(t.page) ? t.page : null);
  const sectionsOf = (id) => plugTabs.filter((t) => inPage(t) === id);
  // a plugin page that's now a section of a core page: its old address lands there
  const nowSection = plugTabs.find((t) => t.key === route().arg && inPage(t));
  if (nowSection) {
    location.replace(`#/settings/${inPage(nowSection)}`);
    return;
  }
  // the groups with the pages this person sees here; plugin pages placed in their group
  const groups = SETTINGS_GROUPS.map(([gid, glabel, pages]) => [gid, glabel, [
    ...pages.filter(([id]) => shown(id)).map(([id, label, words]) => ({ id, label, words: [words, ...sectionsOf(id).map((t) => t.title)].join(" ") })),
    ...plugTabs.filter((t) => !inPage(t) && pluginGroupOf(t) === gid).map((t) => ({ id: t.key, label: t.title, words: "" })),
  ]]).filter(([, , pages]) => pages.length);
  const all = groups.flatMap(([, , pages]) => pages);
  const arg = route().arg;
  const phone = window.matchMedia?.("(max-width: 760px)").matches;
  // one speaker's page (settings plan, phase 3): shown under Speakers
  const speakerId = arg.startsWith("speaker/") ? arg.slice(8) : null;
  const speaker = speakerId && all.some((p) => p.id === "devices") ? outs.find((o) => o.id === speakerId) : null;
  const tab = speakerId && all.some((p) => p.id === "devices") ? "devices" : all.some((p) => p.id === arg) ? arg : phone ? null : all[0]?.id || "device";
  const page = speakerId && tab === "devices" ? { id: "devices", label: speaker ? speaker.name : "Speaker" } : all.find((p) => p.id === tab);

  // the search: page names and the words they're found by
  const search = h("input", { type: "search", class: "settings-search", placeholder: "Find a setting", "aria-label": "Find a setting", value: renderSettings.query || "" });
  const groupsBox = h("div", { class: "settings-groups" });
  const link = (p, extra) => h("a", { href: `#/settings/${p.id}`, role: "tab", class: p.id === tab ? "active" : "", "aria-selected": String(p.id === tab), "data-page": p.id }, p.label, extra || null);
  const hay = (p) => `${p.label} ${p.words} ${SETTINGS_SEEN.get(p.id) || ""}`.toLowerCase();
  const paintGroups = () => {
    const q = search.value.trim().toLowerCase();
    renderSettings.query = search.value;
    if (!q) {
      groupsBox.replaceChildren(...groups.map(([gid, glabel, pages]) => h("div", { class: "settings-group-nav", "data-group": gid },
        h("div", { class: "settings-group-title" }, glabel), ...pages.map((p) => link(p)))));
      return;
    }
    const words = q.split(/\s+/);
    const hits = all.filter((p) => words.every((w) => hay(p).includes(w)));
    const groupOf = (p) => groups.find(([, , pages]) => pages.includes(p))?.[1];
    groupsBox.replaceChildren(hits.length
      ? h("div", { class: "settings-group-nav settings-results" }, h("div", { class: "settings-group-title" }, `${hits.length} found`), ...hits.map((p) => link(p, h("span", { class: "small muted" }, ` · ${groupOf(p)}`))))
      : h("p", { class: "small muted settings-none" }, "Nothing found."));
  };
  search.addEventListener("input", paintGroups);
  search.addEventListener("keydown", (e) => {
    if (e.key !== "Enter") return;
    const first = groupsBox.querySelector("a[data-page]");
    if (first) { location.hash = first.getAttribute("href"); }
  });
  paintGroups();
  const bar = h("nav", { class: "tabs settings-nav", role: "tablist", "aria-label": "Settings" }, search, groupsBox);

  const logout = S.auth && !KIOSK && ME.mode !== "users" ? h("button", { class: "btn ghost small", onclick: async () => { await fetch("/api/logout", { method: "POST" }); location.reload(); } }, "Log out") : null;
  const head = h("div", { class: "view-head" }, h("h1", {}, "Settings"), h("span", { class: "spacer" }), logout);
  if (!page) {
    // a phone with no page picked: the list of pages
    renderSettings.lastTab = null;
    show(head, h("div", { class: "settings-wrap settings-list-only" }, bar));
    return;
  }
  const plugTab = plugTabs.find((t) => t.key === tab && !inPage(t));
  const body = speakerId && tab === "devices" ? settingsSpeaker(speakerId) : plugTab ? pluginTabBody(plugTab) : {
    layout: settingsLayout, appearance: settingsAppearance, zones: settingsZones, devices: settingsDevices,
    playback: () => [settingsPlayback(), h("div", { class: "section-title", id: "eq-presets-title" }, "EQ presets"), settingsEqPresets()],
    alarms: settingsAlarms, tags: settingsTags, sonos: settingsSonos, streaming: settingsStreaming, metadata: () => [discogsSettings(), acoustidSettings()],
    homeassistant: settingsHomeAssistant, import: () => [importSettings(), recordingSettings(), rippingSettings()],
    // the phone's settings in the app, this browser's elsewhere
    device: inApp ? settingsApp : settingsBrowser,
    users: settingsUsers, account: settingsAccount, changelog: settingsChangelog, plugins: settingsPlugins, library: settingsLibrary, about: settingsAbout,
  }[tab]();
  // a plugin's settings that belong on this page, as sections at its end
  const extra = plugTab || speakerId ? [] : sectionsOf(tab).flatMap((t) => [h("div", { class: "section-title plugin-section", "data-plugin": t.owner }, t.title), pluginTabBody(t)]);
  // Re-rendering the same page (a switch was toggled, a device came or went) keeps the place.
  const same = renderSettings.lastTab === arg && view().querySelector(".tab-body");
  const keep = same ? keepScroll() : null;
  renderSettings.lastTab = arg;
  const panel = h("div", { class: "tab-body", role: "tabpanel", "data-page": tab },
    h("div", { class: "settings-page-head" },
      speakerId ? h("a", { class: "settings-back speaker-back", href: "#/settings/devices", "aria-label": "All speakers" }, icon("chevron"), "Speakers")
        : h("a", { class: "settings-back", href: "#/settings", "aria-label": "All settings" }, icon("chevron"), "Settings"),
      h("h2", { class: "settings-page-title" }, page.label)),
    body, ...extra);
  show(head, h("div", { class: "settings-wrap" }, bar, panel));
  keep?.();
  if (same) search.blur?.();
  // an old address of what's now a section here: show that section
  if (renderSettings.focus) {
    const id = renderSettings.focus;
    renderSettings.focus = null;
    setTimeout(() => document.getElementById(id)?.scrollIntoView?.({ block: "start" }), 300);
  }
  // what this page shows becomes findable (section titles that load later too)
  const learn = () => { if (panel.isConnected) SETTINGS_SEEN.set(tab, [...panel.querySelectorAll(".section-title, h3, label, .dname")].map((e) => e.textContent).join(" ").slice(0, 4000)); };
  setTimeout(learn, 1500);
}

/** Remember where the page is scrolled; the returned function scrolls back there. */
function keepScroll() {
  const el = view(), top = el.scrollTop, win = window.scrollY;
  return () => {
    el.scrollTop = top;
    if (win) window.scrollTo(0, win);
  };
}

/// Speaker calibration (Android app): the phone's microphone measures each speaker's delay so
/// mixed groups (e.g. Sonos with a sound card) play together.
function calibrationRows(only = null) {
  const box = h("div", { class: "device-row calib" });
  const paint = () => {
    const outs = S.outputs.filter((o) => o.enabled && (!only || o.id === only));
    box.replaceChildren(h("div", { class: "grow" },
      h("div", { style: { fontWeight: 600 } }, "Speaker calibration"),
      h("div", { class: "small muted", style: { margin: "4px 0 8px", maxWidth: "560px" } },
        "Hold the phone near a speaker and tap Measure: it plays five short chirps and the microphone times them. Hearth then delays the faster speakers so mixed groups (Sonos, MPD and sound cards together) play in sync. The speaker must be alone in its zone and not playing."),
      h("div", { class: "calib-list" }, outs.map((o) => {
        const status = h("span", { class: "small muted" }, o.latency_ms ? `${o.latency_ms} ms` : "not measured");
        const btn = h("button", { class: "btn ghost small" }, "Measure");
        btn.addEventListener("click", () => {
          btn.disabled = true; status.textContent = "Listening…";
          window.hearthCalibration = (raw) => {
            const r = JSON.parse(raw);
            btn.disabled = false;
            if (r.error) { status.textContent = "Failed"; toast(r.error, true); return; }
            status.textContent = `${r.latency_ms} ms`;
            toast(`${o.name}: ${r.latency_ms} ms (±${Math.round(r.spread_ms)} ms, ${r.matched} of 5 chirps)`);
            loadOutputs();
          };
          window.HearthApp.calibrate(o.id);
        });
        const reset = o.latency_ms ? h("button", { class: "icon-btn sm", title: "Forget measurement", onclick: async () => {
          await attempt(() => api(`/outputs/${encodeURIComponent(o.id)}/calibration`, { method: "DELETE" }));
          await loadOutputs(); paint();
        } }, icon("x")) : null;
        return h("div", { class: "calib-item" }, h("span", { class: "grow ellipsis" }, o.name), status, reset, btn);
      }))));
  };
  paint();
  return box;
}

/// Playing on the phone itself (offline plan): inside the Android app with its own player, an
/// album, a playlist or picked tracks play on the phone (original files, the next ones loaded
/// ahead for bad reception) and albums and playlists can be kept offline. The app either is a
/// speaker (a zone of the server, in sync with the rooms) or has its own player, never both
/// (Settings → This device → How this phone plays). With its own player, "This phone" is in the zone picker
/// like a room, and the player bar, the play buttons and the queue page then work on it. The
/// app's bridge: playbackMode/setPlaybackMode, phonePlay/phoneAdd/phoneControl/phoneState,
/// offlineAdd/offlineRemove/offlineState; it tells the page about changes through
/// window.hearthPhone(state) and window.hearthOffline(state).
/// "Play on phone" and "Keep offline" on an album's or playlist's page (inside the app, with its
/// own player). "Play on phone" is there while a room is picked; with the phone picked, Play does it.
function phoneActions(kind, id, body) {
  if (!Phone.ok()) return null;
  const keep = h("button", { class: "btn ghost phone-offline", "data-kind": kind, "data-id": String(id) });
  keep._paint = () => {
    const it = Phone.kept(kind, id);
    const busy = it && it.have < it.tracks;
    keep.replaceChildren(icon(it ? "check" : "download"), it ? (busy ? `Offline ${it.have}/${it.tracks}` : "Offline") : "Keep offline");
    keep.title = it ? "Kept on this phone to play without the server. Tap to remove the copy." : "Download to this phone to play without the server";
    keep.classList.toggle("on", !!it);
  };
  keep.onclick = () => {
    if (!Phone.kept(kind, id)) return Phone.keep(kind, id);
    if (window.confirm("Remove the offline copy from this phone? The music stays in Hearth.")) Phone.remove(kind, id);
  };
  keep._paint();
  return [S.zoneId === PHONE_ZONE ? null : h("button", { class: "btn ghost phone-play", title: "Play on this phone, loading ahead for bad reception", onclick: () => Phone.play(body) }, icon("phone"), "Play on phone"), keep];
}

/// The phone's queue (the queue page and Now playing while the phone is picked).
function renderPhoneQueue() {
  const z = Phone.zone(), np = z.now_playing;
  const rows = z.queue.map((q, i) => h("div", { class: `q-row phone-q${i === z.index ? " current" : ""}`, "data-index": String(i), onclick: () => Phone.ctl("jump", i) },
    h("span", { class: "q-num small muted" }, i === z.index ? icon(z.state === "playing" ? "play" : "pause") : `${i + 1}`),
    h("div", { class: "grow", style: { minWidth: 0 } }, h("div", { class: "ellipsis" }, q.title), h("div", { class: "small muted ellipsis" }, [q.artist, q.album].filter(Boolean).join(" · "))),
    h("span", { class: "small muted phone-q-state", title: q.offline ? "Kept offline" : q.ready ? "Loaded on the phone" : "Loads when it's its turn" }, q.offline ? icon("check") : q.ready ? icon("download") : ""),
    h("span", { class: "small muted" }, fmtTime(q.duration_ms)),
    i === z.index ? h("span", { class: "zp-spacer" }) : h("button", { class: "icon-btn sm", title: "Remove", "aria-label": `Remove ${q.title}`, onclick: (e) => { e.stopPropagation(); Phone.ctl("remove", i); } }, icon("x"))));
  show(pageHead(h("h1", {}, "This phone"),
      z.queue.length ? h("button", { class: "btn ghost small", onclick: () => Phone.ctl("stop") }, "Stop and clear") : null),
    h("p", { class: "muted small", style: { margin: "-6px 0 12px", maxWidth: "640px" } },
      np ? "Plays on the phone on its own, not in sync with your rooms. The next tracks are loaded ahead, so dead spots pass unheard." : "Nothing playing on this phone. Pick an album or a playlist and press Play."),
    h("div", { class: "queue-page phone-queue" }, rows));
}

if (Phone.has()) {
  window.hearthPhone = (st) => {
    if (st && typeof st === "object") { Phone.st = st; Phone.stAt = performance.now(); }
    if (!Phone.ok()) return;
    renderZoneCtl();
    renderZonePanel();
    if (S.zoneId !== PHONE_ZONE) return;
    renderPlayer();
    if (["queue", "now"].includes(route().name)) renderPhoneQueue();
  };
  window.hearthOffline = () => {
    for (const el of document.querySelectorAll(".phone-offline")) el._paint?.();
    document.querySelector(".phone-offline-list")?._paint?.();
  };
}

/// Settings → This device: playing on the phone and the offline music (cache, read-ahead, downloads).
function phoneSettingsRows() {
  const app = window.HearthApp;
  const mb = (b) => b >= 1 << 30 ? `${(b / (1 << 30)).toFixed(1)} GB` : `${Math.round(b / (1 << 20))} MB`;
  const st = Phone.json("phoneSettings", {});
  const set = (k, v) => { try { app.setPhoneSetting(k, String(v)); } catch { /* old app */ } };
  const cache = h("select", { "aria-label": "Read-ahead cache size", onchange: (e) => { set("cache_mb", e.target.value); toast("The new size applies when the app starts again"); } },
    [256, 512, 1024, 2048, 4096, 8192].map((v) => h("option", { value: v, selected: v === st.cache_mb }, mb(v * (1 << 20)))));
  const ahead = h("select", { "aria-label": "Tracks loaded ahead", onchange: (e) => set("read_ahead", e.target.value) },
    [0, 1, 2, 3, 5, 10].map((v) => h("option", { value: v, selected: v === st.read_ahead }, v === 0 ? "only the playing one" : plural(v, "next track"))));
  const wifi = h("input", { type: "checkbox", checked: st.wifi_only !== false, "aria-label": "Download only on Wi-Fi", onchange: (e) => set("wifi_only", e.target.checked) });
  const list = h("div", { class: "phone-offline-list" });
  const STATE = { downloading: (d) => `Downloading ${d.done + 1} of ${d.total}: ${d.detail}`, waiting_wifi: () => "Waiting for Wi-Fi", offline: (d) => `Stopped: the server can't be reached (${d.detail})`,
    login: () => "The server refused the download: log in again", done: () => "All downloaded", error: (d) => `Stopped: ${d.detail}` };
  list._paint = () => {
    const o = Phone.offline();
    const s = Phone.json("phoneSettings", {});
    const d = o.downloading || {};
    list.replaceChildren(...[
      h("div", { class: "small muted" }, `Offline music uses ${mb(s.offline_used || 0)} · read-ahead cache ${mb(s.cache_used || 0)} of ${mb((s.cache_mb || 0) * (1 << 20))}`),
      STATE[d.state] ? h("div", { class: "small phone-dl-state", role: "status" }, STATE[d.state](d)) : null,
      ...(o.items || []).map((i) => h("div", { class: "phone-offline-item", "data-kind": i.kind, "data-id": String(i.id) },
        h("a", { href: `#/${i.kind}/${i.id}` }, i.title),
        h("span", { class: "small muted" }, ` ${i.kind === "album" ? "album" : "playlist"} · ${i.have < i.tracks ? `${i.have} of ${i.tracks}` : plural(i.tracks, "track")} · ${mb(i.bytes || 0)}`),
        h("button", { class: "icon-btn sm", title: "Remove from this phone", "aria-label": `Remove ${i.title} from this phone`, onclick: () => Phone.remove(i.kind, i.id) }, icon("x")))),
      (o.items || []).length ? null : h("div", { class: "small muted" }, "Nothing kept offline yet: open an album or playlist and choose Keep offline.")].filter(Boolean));
  };
  list._paint();
  return [
    h("div", { class: "device-row phone-play-row" },
      h("div", { class: "grow" },
        h("div", { style: { fontWeight: 600 } }, "Playing on this phone"),
        h("div", { class: "small muted", style: { marginTop: "4px", maxWidth: "560px" } },
          "With “This phone” picked in the player bar, Play on an album, a playlist or picked tracks plays them on the phone itself, for listening on the go over VPN or mobile data. The playing track and the next ones are loaded completely ahead, so dead spots pass unheard. It plays alone, not in sync with your rooms."),
        h("div", { class: "phone-opts" }, h("label", {}, "Load ahead ", ahead), h("label", {}, "Cache ", cache),
          h("button", { class: "btn ghost small", onclick: () => { set("clear_cache", 1); toast("Read-ahead cache emptied"); setTimeout(list._paint, 800); } }, "Empty cache")))),
    h("div", { class: "device-row phone-offline-row" },
      h("div", { class: "grow" },
        h("div", { style: { fontWeight: 600 } }, "Offline music"),
        h("div", { class: "small muted", style: { marginTop: "4px", maxWidth: "560px" } },
          "Albums and playlists kept on this phone play without the server; when Hearth can't be reached, the app opens them by itself. Playlists are brought up to date when the server is back. Files stay in their original quality."),
        h("label", { class: "phone-wifi" }, wifi, " Download only on Wi-Fi"),
        list,
        h("div", { class: "phone-opts" },
          h("button", { class: "btn ghost small", onclick: () => app.showOffline() }, icon("phone"), "Open offline music"),
          h("button", { class: "btn ghost small", onclick: () => { if (window.confirm("Remove all offline music from this phone?")) app.offlineRemoveAll(); } }, "Remove all")))),
  ];
}

/// Only inside the Android app (window.HearthApp is its bridge).
function settingsApp() {
  const app = window.HearthApp;
  const call = (fn, d) => { try { return app[fn] ? app[fn]() : d; } catch { return d; } };
  const STATUS = { off: "Off", connecting: "Connecting…", connected: "Available as a speaker" };
  const sw = h("input", { type: "checkbox", checked: call("speakerEnabled", false), "aria-label": "Use this phone as a speaker" });
  const status = h("div", { class: "small muted" });
  const paint = () => {
    const st = call("speakerStatus", "off");
    status.textContent = STATUS[st] || st;
    sw.checked = call("speakerEnabled", false);
  };
  sw.addEventListener("change", () => { app.setSpeaker(sw.checked); setTimeout(paint, 300); });
  const share = h("input", { type: "checkbox", checked: call("captureEnabled", false), "aria-label": "Share this phone's audio with Hearth" });
  share.addEventListener("change", () => { app.setCapture(share.checked); setTimeout(() => { share.checked = call("captureEnabled", false); }, 1500); });
  paint();
  // Keep the status fresh while this tab is open.
  const timer = setInterval(() => { if (!sw.isConnected) return clearInterval(timer); paint(); }, 1500);
  // speaker (a zone of the server) or its own player: one or the other, never both
  const modes = typeof app.setPlaybackMode === "function";
  const mode = Phone.mode();
  const speakerSupported = typeof app.setSpeaker === "function" && (!modes || mode === "speaker");
  const setMode = (m) => {
    if (m === mode) return;
    if (m === "speaker" && Phone.state().active && !window.confirm("Stop what plays on this phone? As a speaker, the phone plays what the server sends to its zone.")) return renderSettings();
    if (m === "phone" && call("speakerEnabled", false) && !window.confirm("The phone stops being a speaker zone. Play on it with its own player instead?")) return renderSettings();
    app.setPlaybackMode(m);
    Phone.st = null;
    if (m !== "phone" && S.zoneId === PHONE_ZONE) S.zoneId = store.get("hearth.lastzone", null);
    toast(m === "phone" ? "This phone plays with its own player: pick “This phone” in the player bar" : "This phone can be a speaker now");
    renderPlayer();
    renderSettings();
  };
  const modeRow = modes ? h("div", { class: "device-row phone-mode-row" },
    h("div", { class: "grow" },
      h("div", { style: { fontWeight: 600 } }, "How this phone plays"),
      h("div", { class: "phone-mode", role: "radiogroup", "aria-label": "How this phone plays" },
        [["phone", "Own player", "For on the go: “This phone” in the player bar plays your library here on its own, with read-ahead for bad reception and offline music."],
          ["speaker", "Speaker in a room", "The phone shows up as a zone of the server and plays what Hearth sends it, in sync with your other speakers."]].map(([v, label, help]) =>
          h("label", { class: `phone-mode-opt${mode === v ? " on" : ""}` },
            h("input", { type: "radio", name: "phone-mode", value: v, checked: mode === v, onchange: () => setMode(v) }),
            h("span", {}, h("span", { class: "pm-label" }, label), h("span", { class: "small muted pm-help" }, help))))),
      h("div", { class: "small muted", style: { marginTop: "6px" } }, "One or the other: the phone is never a speaker zone and its own player at the same time."))) : null;
  return h("div", { class: "settings-group" },
    h("p", { class: "muted", style: { marginTop: 0, maxWidth: "640px" } },
      "The Hearth app shows this interface and adds Android's media controls for the zone selected here: notification, quick settings, lock screen and the volume keys."),
    h("div", { class: "device-list" },
      modeRow,
      speakerSupported ? h("div", { class: "device-row" },
        h("div", { class: "grow" },
          h("div", { style: { fontWeight: 600 } }, `Use this phone as a speaker (${call("deviceName", "phone")})`),
          status,
          h("div", { class: "small muted", style: { marginTop: "4px", maxWidth: "560px" } },
            "The phone shows up as a zone and plays in sync with your other Hearth endpoints. A notification shows while it is available. Over Bluetooth, sync is approximate.")),
        h("label", { class: "switch" }, sw, h("span", { class: "track" }))) : null,
      typeof app.setCapture === "function" ? h("div", { class: "device-row" },
        h("div", { class: "grow" },
          h("div", { style: { fontWeight: 600 } }, "Share this phone's audio"),
          h("div", { class: "small muted", style: { marginTop: "4px", maxWidth: "560px" } },
            `What this phone plays (music and video apps) appears under Inputs as “${call("deviceName", "phone")} system audio”. When a zone plays it, Android asks for permission to record; recording stops with it. Some apps don't allow being recorded, calls never are, and the phone keeps playing the sound itself.`)),
        h("label", { class: "switch" }, share, h("span", { class: "track" }))) : null,
      typeof app.mediaInfoAllowed === "function" ? mediaInfoRow(app, call) : null,
      Phone.ok() ? phoneSettingsRows() : null,
      typeof app.calibrate === "function" ? calibrationRows() : null,
      typeof app.openAway === "function" ? awayRow(app) : null,
      h("div", { class: "device-row" }, h("div", { class: "grow" }, h("div", { style: { fontWeight: 600 } }, "Server"), h("div", { class: "small muted" }, location.origin)),
        h("button", { class: "btn ghost small", onclick: () => app.changeServer() }, "Change server")),
      appVersionRow(app, call)));
}

/// Settings → This device: access from away (in-app WireGuard). The app reaches the server directly at home and
/// through its own WireGuard connection elsewhere; its native screen imports the connection and holds the options.
/// The app pushes route changes through `window.hearthAway`.
function awayRow(app) {
  const read = () => { try { return JSON.parse(app.awayStatus()); } catch { return {}; } };
  const state = h("div", { class: "small muted away-state", role: "status" });
  const paint = (st) => {
    st = st || read();
    const detail = st.configured ? [st.network, st.detail !== st.label ? st.detail : null].filter(Boolean).join(" · ") : "Not set up: away from home, the app can't reach the server.";
    state.textContent = st.configured ? `${st.label}${detail ? ` · ${detail}` : ""}` : detail;
  };
  AWAY.paint = (st) => { if (state.isConnected) paint(st); };
  paint();
  return h("div", { class: "device-row away-row" },
    h("div", { class: "grow" },
      h("div", { style: { fontWeight: 600 } }, "Access from away"),
      state,
      h("div", { class: "small muted", style: { marginTop: "4px", maxWidth: "560px" } },
        "On mobile data or another Wi-Fi the app reaches Hearth through a WireGuard connection of your router (e.g. the FRITZ!Box), for this app only. Everything keeps working: the web interface, playing on the phone with its read-ahead, downloads.")),
    h("button", { class: "btn ghost small", onclick: () => app.openAway() }, "Set up…"));
}

/// Settings → This device: the app's version, and a check for a newer one on the server now (the app also looks
/// once a day by itself). The app answers through `window.hearthUpdateResult`.
function appVersionRow(app, call) {
  const state = h("div", { class: "small muted app-update-state", role: "status" });
  const MSG = { current: (v) => `Up to date${v ? ` (${v} is the newest)` : ""}.`, available: (v) => `Version ${v} is available: the app offers to download it.`, failed: () => "Couldn't reach the server." };
  const check = h("button", { class: "btn ghost small", "data-action": "check-update", onclick: () => {
    state.textContent = "Checking…";
    check.disabled = true;
    clearTimeout(appVersionRow.timer);
    appVersionRow.timer = setTimeout(() => { if (state.textContent === "Checking…") { state.textContent = MSG.failed(); check.disabled = false; } }, 15000);
    try { app.checkForUpdates(); } catch { state.textContent = MSG.failed(); check.disabled = false; }
  } }, "Check for updates");
  window.hearthUpdateResult = (r) => {
    clearTimeout(appVersionRow.timer);
    check.disabled = false;
    state.textContent = (MSG[r?.state] || MSG.failed)(r?.version || "");
  };
  return h("div", { class: "device-row app-version" },
    h("div", { class: "grow" }, h("div", { style: { fontWeight: 600 } }, "App version"), h("div", { class: "small muted" }, call("appVersion", "?")), state),
    typeof app.checkForUpdates === "function" ? check : null);
}

/// Settings → This device: show what the phone plays while its audio is shared. Android only lets an app see
/// other apps' media sessions with "notification access", granted once in its settings.
function mediaInfoRow(app, call) {
  const sw = h("input", { type: "checkbox", checked: call("mediaInfoEnabled", true), "aria-label": "Show what this phone plays" });
  const state = h("div", { class: "small media-info-state" });
  const allow = h("button", { class: "btn small", onclick: () => app.allowMediaInfo() }, "Allow…");
  const paint = () => {
    const ok = call("mediaInfoAllowed", false);
    state.textContent = ok ? "Notification access: allowed" : "Needs notification access (Android asks for it so an app can see what other apps play)";
    state.classList.toggle("muted", ok);
    allow.hidden = ok;
  };
  sw.addEventListener("change", () => app.setMediaInfo(sw.checked));
  paint();
  // coming back from Android's settings: the page becomes visible again
  document.addEventListener("visibilitychange", () => { if (!document.hidden && sw.isConnected) paint(); });
  return h("div", { class: "device-row media-info-row" },
    h("div", { class: "grow" },
      h("div", { style: { fontWeight: 600 } }, "Show what this phone plays"),
      h("div", { class: "small muted", style: { marginTop: "4px", maxWidth: "560px" } },
        "While the phone's audio is shared, Hearth shows the title, artist, album and cover from the app that plays (Spotify, YouTube, podcasts …), like an album from your library. Only that is read; nothing from your notifications."),
      state, allow),
    h("label", { class: "switch" }, sw, h("span", { class: "track" })));
}

function settingsAppearance() {
  const box = h("div", { class: "settings-group", id: "themes" });
  loadThemes(box);
  return box;
}

/// Settings → Playback, EQ presets: your own presets (rename, delete, start one from a built-in).
function settingsEqPresets() {
  const box = h("div", { class: "settings-group", id: "eq-presets" });
  const draw = async () => {
    const list = await getEqPresets(true);
    const fromBuiltin = h("select", { class: "select small", "aria-label": "Start from a built-in preset" }, h("option", { value: "" }, "New from a built-in preset…"),
      EQ_PRESETS.map(([n]) => h("option", { value: n }, n)));
    fromBuiltin.addEventListener("change", async () => {
      const b = EQ_PRESETS.find(([n]) => n === fromBuiltin.value);
      fromBuiltin.value = "";
      if (b && await savePresetFromEq({ enabled: true, preamp_db: 0, auto_preamp: true, bands: b[1]() }, `My ${b[0].toLowerCase()}`)) draw();
    });
    box.replaceChildren(
      h("p", { class: "muted", style: { marginTop: 0, maxWidth: "640px" } }, "Your own EQ curves, next to the built-in ones on the Equalizer page. Make one there with “Save as preset…”, or start from a built-in one here. To change a curve, use it on the Equalizer page, adjust it, and press “Update”."),
      list.length ? h("div", { class: "device-list" }, list.map((p) => {
        const name = h("input", { class: "rename-input", value: p.name, maxlength: 60, "aria-label": "Preset name" });
        const rename = async () => { const v = name.value.trim(); if (v && v !== p.name && await attempt(() => api(`/eq/presets/${p.id}`, { method: "PATCH", body: { name: v } }), "Renamed")) { eqPresetsCache = null; draw(); } else name.value = p.name; };
        name.addEventListener("keydown", (e) => { if (e.key === "Enter") rename(); });
        name.addEventListener("blur", rename);
        return h("div", { class: "device-row eq-preset-row", "data-preset": p.id }, eqMiniCurve(p.eq),
          h("div", { class: "grow", style: { minWidth: 0 } }, name, h("div", { class: "small muted" }, `${p.eq.bands.filter((b) => b.enabled).length} bands${eqLevel(p.eq) === "matched" ? " · equally loud" : eqLevel(p.eq) === "safe" ? " · safe headroom" : ` · preamp ${fmtDb(p.eq.preamp_db)}`}`)),
          h("button", { class: "btn ghost small danger", title: `Delete “${p.name}”`, onclick: async () => {
            if (!window.confirm(`Delete the preset “${p.name}”? Speakers using its curve keep it.`)) return;
            if (await attempt(() => api(`/eq/presets/${p.id}`, { method: "DELETE" }).then(() => true), "Preset deleted")) { eqPresetsCache = null; draw(); }
          } }, icon("x"), "Delete"));
      })) : h("div", { class: "empty" }, "No presets of your own yet."),
      h("div", { class: "te-row", style: { marginTop: "12px" } }, fromBuiltin, h("a", { class: "btn ghost small", href: "#/eq" }, icon("eq"), "Open the Equalizer")));
  };
  draw();
  return box;
}

// ---------- Settings → Home Assistant (Home Assistant plan, phase 5) ----------
/// Home Assistant's address and access token, and which of its media players Hearth uses as
/// outputs. The token is kept on the server and never shown again.
function settingsHomeAssistant() {
  const box = h("div", { id: "ha-settings", class: "settings-section" });
  const paint = async () => {
    let i;
    try { i = await api("/homeassistant"); } catch (e) { box.replaceChildren(h("div", { class: "muted" }, e.message)); return; }
    const url = h("input", { class: "rename-input ha-url", value: i.url, placeholder: "http://homeassistant.local:8123", "aria-label": "Home Assistant address" });
    const token = h("input", { class: "rename-input ha-token", type: "password", autocomplete: "off", placeholder: i.token_set ? "saved (leave empty to keep it)" : "long-lived access token", "aria-label": "Access token" });
    const status = h("div", { class: `small ha-status${i.error ? " zp-warn" : ""}`, "data-connected": i.connected ? "1" : "0" },
      i.connected ? `Connected to Home Assistant ${i.version || ""}${i.location ? ` · ${i.location}` : ""}` : i.error ? `Not connected: ${i.error}` : i.status === "not set up" ? "Not set up yet." : `Status: ${i.status}`);
    const result = h("div", { class: "small muted ha-test" });
    const save = h("button", { class: "btn", "data-action": "ha-save", onclick: async () => {
      const body = { url: url.value.trim() };
      if (token.value.trim()) body.token = token.value.trim();
      if (await attempt(() => api("/homeassistant", { method: "PUT", body }), "Saved")) setTimeout(paint, 800);
    } }, "Save");
    const test = h("button", { class: "btn ghost", "data-action": "ha-test", onclick: async () => {
      result.textContent = "Testing…";
      try {
        const r = await api("/homeassistant/test", { method: "POST", body: { url: url.value.trim(), token: token.value.trim() } });
        result.textContent = r.ok ? `Works: Home Assistant ${r.version}${r.location ? ` · ${r.location}` : ""}` : `Doesn't work: ${r.error}`;
      } catch (e) { result.textContent = e.message; }
    } }, "Test connection");
    const forget = i.token_set ? h("button", { class: "btn ghost", "data-action": "ha-forget", onclick: async () => {
      if (!confirm("Remove the saved token? Home Assistant's players leave Hearth.")) return;
      if (await attempt(() => api("/homeassistant", { method: "PUT", body: { url: url.value.trim(), token: "" } }), "Token removed")) paint();
    } }, "Remove token") : null;
    const chosen = new Set(i.entities.filter((e) => e.enabled).map((e) => e.entity_id));
    const players = i.entities.length ? h("div", { class: "ha-players" }, i.entities.map((e) => {
      const cb = h("input", { type: "checkbox", checked: e.enabled, "data-entity": e.entity_id, "aria-label": `Use ${e.name} as a Hearth output` });
      cb.addEventListener("change", async () => {
        if (cb.checked) chosen.add(e.entity_id); else chosen.delete(e.entity_id);
        await attempt(() => api("/homeassistant/outputs", { method: "PUT", body: { entity_ids: [...chosen] } }), cb.checked ? `${e.name} is a Hearth speaker now` : `${e.name} removed`);
      });
      return h("label", { class: "device-row ha-player", "data-entity": e.entity_id }, cb, h("div", { class: "grow" },
        h("div", { style: { fontWeight: 600 } }, e.name),
        h("div", { class: "small muted" }, [e.entity_id, e.platform ? `integration ${e.platform}` : null, e.state].filter(Boolean).join(" · ")),
        e.native ? h("div", { class: "small ha-native" }, `Hearth already plays to ${e.native} speakers directly: use this only if Hearth doesn't find it itself.`) : null));
    })) : h("div", { class: "muted small ha-players-none" }, i.connected ? "Home Assistant has no media players Hearth could use." : "Connect Home Assistant above; its media players are listed here then.");
    box.replaceChildren(
      h("div", { class: "section-title" }, "Connection"),
      h("div", { class: "small muted", style: { maxWidth: "620px", margin: "0 0 10px" } },
        "Hearth can play to media players that only Home Assistant reaches. In Home Assistant, open your profile → Security → Long-lived access tokens, create one for Hearth and paste it here. The token stays on this server and isn't shown again."),
      h("div", { class: "ha-form" }, h("label", {}, h("span", { class: "small muted" }, "Address"), url), h("label", {}, h("span", { class: "small muted" }, "Access token"), token)),
      h("div", { class: "row-actions", style: { margin: "8px 0" } }, save, test, forget),
      result, status,
      h("div", { class: "section-title", style: { marginTop: "18px" } }, "Players as Hearth speakers"),
      h("div", { class: "small muted", style: { maxWidth: "620px", margin: "0 0 8px" } },
        `Each one you choose becomes a speaker in Hearth. Home Assistant tells it to play Hearth's stream; it buffers on its own, so it isn't sample-synced with Hearth's own speakers (calibrate it like MPD players).${i.hidden_hearth ? ` Hearth's own zones in Home Assistant (${i.hidden_hearth}) aren't listed.` : ""}`),
      players);
  };
  settingsHomeAssistant.paint = paint;
  paint();
  return box;
}

function settingsStreaming() {
  const box = h("div", { class: "settings-group", id: "services" });
  renderServicesSettings(box);
  return box; // Discogs and AcoustID: Metadata and recognition
}

function settingsSonos() {
  const box = h("div", { class: "settings-group", id: "sonos-pairs" });
  loadHousehold(box);
  return box;
}

function settingsZones() {
  const zones = [...S.zones.values()].sort((a, b) => a.name.localeCompare(b.name));
  return [
    h("p", { class: "muted", style: { marginTop: 0, maxWidth: "640px" } },
      "Give zones a name and an icon. A name or icon set for a group is kept for that exact set of speakers; a speaker's own icon is used for groups that don't have one."),
    zones.length
      ? h("div", { class: "device-list" }, zones.map((z) => h("div", { class: "device-row" },
        h("div", { class: "zone-row-icon" }, zoneIcon(z)),
        h("div", { class: "grow", style: { minWidth: 0 } },
          h("div", { class: "ellipsis", style: { fontWeight: 600 } }, z.name),
          h("div", { class: "small muted ellipsis" },
            [z.custom_name ? `Default: ${z.default_name}` : null, z.outputs.length > 1 ? `${z.outputs.length} speakers` : (KIND_LABEL[z.outputs[0]?.kind] || "")].filter(Boolean).join(" · "))),
        can("settings") ? h("button", { class: "btn ghost small zone-announce-btn", "data-zone": z.id, title: `How announcements play in ${z.name}`, onclick: (e) => announcePopover(e.currentTarget, z) }, icon("mic"), "Announcements") : null,
        h("button", { class: "btn ghost small", onclick: (e) => editZonePopover(e.currentTarget, z) }, icon("pencil"), "Edit"))))
      : h("div", { class: "empty" }, "No zones yet."),
  ];
}

/// How announcements (Home Assistant, TTS, `POST /api/zones/{id}/announce`) play in a zone: duck
/// the music or pause it, how much quieter, a chime first, and their volume (capped by the
/// server's announce_max_volume). Saved as each field changes.
function announcePopover(anchor, zone) {
  popover(anchor, (pop) => {
    pop.classList.add("announce-pop");
    const body = h("div", { class: "announce-form" }, h("div", { class: "muted small" }, "Loading…"));
    pop.append(h("div", { class: "ph" }, `Announcements · ${zone.name}`), body);
    const url = `/zones/${encodeURIComponent(zone.id)}/announce/settings`;
    let st = null, max = 60;
    const save = async (patch) => {
      try {
        const out = await api(url, { method: "PUT", body: { ...st, ...patch } });
        st = { ...out.settings };
        draw();
      } catch (e) { toast(e.message); draw(); }
    };
    const draw = () => {
      const mode = h("select", { class: "announce-mode", "aria-label": "While an announcement plays" },
        h("option", { value: "duck", selected: st.mode === "duck" }, "Turn the music down"),
        h("option", { value: "pause", selected: st.mode === "pause" }, "Pause the music"));
      mode.addEventListener("change", () => save({ mode: mode.value }));
      const duck = h("input", { type: "number", class: "announce-duck", min: -60, max: 0, step: 1, value: Math.round(st.duck_db), "aria-label": "How much quieter (dB)" });
      duck.addEventListener("change", () => save({ duck_db: Number(duck.value) }));
      const chime = h("input", { type: "checkbox", class: "announce-chime", checked: !!st.chime, "aria-label": "A chime first" });
      chime.addEventListener("change", () => save({ chime: chime.checked }));
      const own = h("input", { type: "checkbox", class: "announce-own", checked: st.volume == null, "aria-label": "At the speaker's volume" });
      own.addEventListener("change", () => save({ volume: own.checked ? null : Math.min(max, 40) }));
      const vol = h("input", { type: "number", class: "announce-volume", min: 0, max: 100, step: 1, value: st.volume ?? 0, "aria-label": "Announcement volume" });
      vol.addEventListener("change", () => save({ volume: Math.max(0, Math.min(100, Number(vol.value))) }));
      fillWith(body,
        h("label", { class: "device-row", style: { borderTop: 0 } }, h("span", { class: "grow" }, "While it plays"), mode),
        st.mode === "duck" ? h("label", { class: "device-row" }, h("span", { class: "grow" }, "Music quieter by (dB)"), duck) : null,
        h("label", { class: "device-row" }, chime, h("span", { class: "grow" }, "A short chime first")),
        h("label", { class: "device-row" }, own, h("span", { class: "grow" }, "At the speaker's current volume")),
        st.volume != null ? h("label", { class: "device-row" }, h("span", { class: "grow" }, "Volume (%)"), vol) : null,
        h("div", { class: "small muted", style: { marginTop: "8px", maxWidth: "320px" } }, `Announcements never play louder than ${max} % (announce_max_volume in hearth.toml) and never turn up a speaker that keeps its own volume.`));
      placePopover(pop, anchor);
    };
    api(url).then((r) => { st = { ...r.settings }; max = r.max_volume; draw(); })
      .catch((e) => body.replaceChildren(h("div", { class: "muted small" }, e.message)));
  });
}

function settingsDevices() {
  const outs = S.outputs;
  const groups = DEVICE_GROUPS.map(([kind, title, help]) => {
    const list = outs.filter((o) => o.kind === kind && !o.bridge).sort((a, b) => a.name.localeCompare(b.name));
    if (!list.length) return null;
    return h("div", { class: "settings-group" },
      h("div", { class: "section-title", style: { marginTop: 0 } }, title),
      h("p", { class: "muted small", style: { margin: "-6px 0 10px" } }, help),
      h("div", { class: "device-list" }, list.map((o) => deviceRow(o))));
  });
  const shown = outs.filter((o) => o.enabled).length;
  const bridges = h("div", { class: "bridges-settings" });
  const snap = h("div", { class: "settings-group snapcast-settings" });
  refreshDevices = () => { if (bridges.isConnected) { fillBridges(bridges); fillSnapcast(snap); } else refreshDevices = null; };
  fillBridges(bridges);
  fillSnapcast(snap);
  return [
    h("div", { class: "view-head", style: { marginBottom: "10px" } },
      h("span", { class: "muted" }, `${shown} shown · ${outs.length - shown} hidden`)),
    h("p", { class: "muted", style: { marginTop: 0, maxWidth: "640px" } },
      "Hidden devices don't appear as zones anywhere and Hearth leaves them alone: sound cards aren't opened and network speakers get no commands. The choice is saved on the server, so it applies to every client."),
    bridges,
    snap,
    groups,
  ];
}

/// Settings → Speakers: Hearth as a Snapcast server, and the Snapcast clients connected to it.
let snapCache = null;
async function fillSnapcast(box) {
  const draw = (st) => {
    const sw = h("input", { type: "checkbox", checked: st.enabled, "aria-label": "Snapcast server" });
    const port = h("input", { type: "number", min: 1, max: 65535, value: st.port, class: "snap-port", "aria-label": "Snapcast port" });
    const codec = h("select", { class: "snap-codec", "aria-label": "Snapcast audio format" },
      h("option", { value: "flac", selected: st.codec === "flac" }, "FLAC (lossless, 24-bit)"),
      h("option", { value: "pcm", selected: st.codec === "pcm" }, "PCM 16-bit (for slow clients)"));
    const ann = h("input", { type: "checkbox", checked: st.announce, "aria-label": "Announce on the network" });
    const save = async (body, msg) => {
      sw.disabled = port.disabled = codec.disabled = ann.disabled = true;
      const r = await attempt(() => api("/settings/snapcast", { method: "PUT", body }), msg);
      if (r) snapCache = r;
      draw(r || snapCache || st);
    };
    sw.addEventListener("change", () => save({ enabled: sw.checked, port: +port.value }, sw.checked ? "Snapcast server on" : "Snapcast server off"));
    port.addEventListener("change", () => save({ enabled: sw.checked, port: +port.value }, `Snapcast port ${port.value}`));
    codec.addEventListener("change", () => save({ codec: codec.value }, codec.value === "flac" ? "Clients get FLAC" : "Clients get 16-bit PCM"));
    ann.addEventListener("change", () => save({ announce: ann.checked }, ann.checked ? "Announced on the network" : "No longer announced"));
    const clients = S.outputs.filter((o) => o.kind === "snapcast").sort((a, b) => a.name.localeCompare(b.name));
    const info = new Map(st.clients.map((c) => [c.output_id, c]));
    const state = st.error ? `Not running: ${st.error}` : !st.enabled ? "Off" : st.running ? `Running on port ${st.port}${st.announced ? ", announced on the network" : ""} · ${plural(st.clients.length, "client")} connected` : "Starting…";
    box.replaceChildren(
      h("div", { class: "section-title", style: { marginTop: 0 } }, "Snapcast clients"),
      h("p", { class: "muted small", style: { margin: "-6px 0 10px", maxWidth: "640px" } },
        "Hearth can be the server for Snapcast clients (snapclient on HiFiBerry OS, moOde, Raspberry Pi players, phones and desktops). Each client becomes a speaker here and plays in sync with Hearth's own speakers; its volume follows Hearth's slider and the other way round. Clients connect to Hearth: with the announcement on, a client started without a server address finds it by itself; otherwise point it at this machine and the port below."),
      h("div", { class: "device-list" },
        h("div", { class: `device-row stack${st.enabled ? "" : " off"}`, "data-snapcast": "server" },
          h("div", { class: "drow-main" },
            icon("speaker"),
            h("div", { class: "dbody" }, h("div", { class: "dname" }, "Snapcast server"),
              h("div", { class: `dmeta${st.error ? " error-text" : ""}` }, state)),
            port,
            h("label", { class: "switch" }, sw, h("span", { class: "track" }))),
          h("div", { class: "dcontrols" },
            codec,
            h("label", { class: "snap-announce" }, ann, " Announce on the network"))),
        clients.map((o) => {
          const c = info.get(o.id);
          return deviceRow(c ? { ...o, model: [c.address, c.client && c.version ? `${c.client} ${c.version}` : c.version].filter(Boolean).join(" · ") } : o);
        })));
  };
  if (snapCache && !box.childElementCount) draw(snapCache);
  try {
    snapCache = await api("/settings/snapcast");
    draw(snapCache);
  } catch (e) {
    if (!box.childElementCount) box.replaceChildren(e.message);
  }
}

/// Set while Settings → Speakers is open: refills this server's and the bridges' devices.
let refreshDevices = null;

/// Change a card (`kind: "output"`) or input of a bridge or this server. The kind matters: ALSA
/// gives duplex devices (e.g. `alsa:default`) the same id as a card and as an input.
const putDevice = (bridge, dev, body, msg, kind = "output") =>
  attempt(() => api(`/bridges/${encodeURIComponent(bridge)}/devices/${encodeURIComponent(dev)}`, { method: "PUT", body: { ...body, kind } }), msg);

/// "Volume: card mixer “PCM”" or "Volume: software" for a card with its own volume control.
function volumeSelect(name, control, on, set) {
  if (!control) return null;
  const sel = h("select", { class: "vol-source", "aria-label": `Volume control for ${name}`, title: "Where Hearth's volume is applied" },
    h("option", { value: "device", selected: on }, `Volume: ${control}`),
    h("option", { value: "software", selected: !on }, "Volume: software (Hearth)"));
  sel.addEventListener("change", async () => {
    sel.disabled = true;
    await set(sel.value === "device");
    sel.disabled = false;
  });
  return sel;
}

/// This server's sound cards and inputs, then every bridge (connected or remembered).
let bridgesCache = null;
async function fillBridges(box) {
  const draw = (list) => box.replaceChildren(...list.map((b) => (b.this_server ? serverSection(b) : bridgeSection(b))).filter(Boolean));
  // Draw what was there at once, so the page keeps its height (and scroll position) while
  // the fresh list loads.
  if (bridgesCache && !box.childElementCount) draw(bridgesCache);
  let list;
  try { list = await api("/bridges"); } catch { list = bridgesCache || []; }
  bridgesCache = list;
  if (!box.isConnected) return;
  const keep = keepScroll();
  draw(list);
  keep();
}

function serverSection(b) {
  const cards = b.outputs.map((c) => S.outputs.find((o) => o.id === c.output_id)).filter(Boolean).sort((x, y) => x.name.localeCompare(y.name));
  const inputs = b.inputs.map((i) => ({ id: i.source_id, device_id: i.dev, name: i.name, device_name: i.device_name, rate: i.rate, channels: i.channels, bits: i.bits, enabled: i.enabled, active: i.active }))
    .sort((x, y) => x.name.localeCompare(y.name));
  if (!cards.length && !inputs.length) return null;
  return h("div", { class: "settings-group bridge", "data-bridge": "server" },
    h("div", { class: "section-title", style: { marginTop: 0 } }, "This server"),
    h("p", { class: "muted small", style: { margin: "-6px 0 10px", maxWidth: "640px" } },
      "Sound cards and audio inputs of the machine Hearth runs on. hw: devices bypass the system mixer for bit-perfect playback. Cards with a volume control of their own use it for Hearth's volume; on the system output that is the machine's system volume, which also changes everything else playing there."),
    cards.length ? h("div", { class: "device-list" }, cards.map((o) => deviceRow(o, {
      extra: [volumeSelect(o.name, o.volume_control, o.device_volume, (on) => putDevice("server", o.id.replace(/^local:/, ""), { device_volume: on }, on ? "Volume through the card" : "Software volume"))],
    }))) : null,
    inputs.length ? [
      h("div", { class: "sub-title" }, "Audio inputs"),
      h("p", { class: "muted small", style: { margin: "0 0 10px", maxWidth: "640px" } },
        "Line in, microphones and USB converters. Switch one on to play it in any zone (Inputs); it is recorded only while a zone plays it, at the device's own rate and bit depth. A microphone near a speaker that plays it will feed back."),
      h("div", { class: "device-list input-settings" }, inputs.map((i) => inputRow(i)))] : null);
}

const ago = (ms) => {
  const s = Math.max(0, (Date.now() - ms) / 1000);
  return s < 90 ? "just now" : s < 5400 ? `${Math.round(s / 60)} min ago` : s < 129600 ? `${Math.round(s / 3600)} h ago` : `${Math.round(s / 86400)} days ago`;
};

function bridgeSection(b) {
  const rename = h("button", { class: "icon-btn sm", title: "Rename", "aria-label": `Rename ${b.name}`, onclick: async () => {
    const name = window.prompt("Name for this bridge (empty: the name it reports)", b.name);
    if (name === null) return;
    await attempt(() => api(`/bridges/${encodeURIComponent(b.id)}`, { method: "PUT", body: { name } }), "Renamed");
    refreshDevices?.();
  } }, icon("pencil"));
  const forget = b.online ? null : h("button", { class: "btn ghost small", onclick: async () => {
    if (!window.confirm(`Forget ${b.name}? Its settings (cards and inputs switched on, names, formats) are deleted. If it connects again it starts with the defaults.`)) return;
    await attempt(() => api(`/bridges/${encodeURIComponent(b.id)}`, { method: "DELETE" }), `${b.name} forgotten`);
    refreshDevices?.();
  } }, "Forget");
  const meta = b.online ? [b.address, b.version ? `version ${b.version}` : null].filter(Boolean).join(" · ") : `offline · last seen ${ago(b.last_seen)}`;
  const cards = b.outputs.map((c) => bridgeCardRow(b, c));
  const inputs = b.inputs.map((i) => bridgeInputRow(b, i));
  return h("div", { class: "settings-group bridge", "data-bridge": b.id },
    h("div", { class: "bridge-head" },
      h("span", { class: `status-dot${b.online ? " on" : ""}`, title: b.online ? "Connected" : "Offline", role: "img", "aria-label": b.online ? "Connected" : "Offline" }),
      h("div", { class: "dbody" }, h("div", { class: "section-title bridge-name", style: { margin: 0 } }, b.name), h("div", { class: "dmeta" }, meta)),
      rename, forget),
    b.online ? bridgeUpdate(b) : null,
    b.same_machine && b.outputs.length ? h("p", { class: "small warn-note" }, "This bridge runs on the server's own machine, so its cards are also listed under This server. Use one of them, or start the bridge with --only-device.") : null,
    b.online && !cards.length && !inputs.length ? h("p", { class: "muted small" }, "It offers no devices.") : null,
    cards.length ? h("div", { class: "device-list" }, cards) : null,
    inputs.length ? [h("div", { class: "sub-title" }, "Inputs"), h("div", { class: "device-list" }, inputs)] : null,
    b.online ? bridgeDisplay(b) : null,
    b.online ? bridgeControls(b) : null,
    b.online ? bridgePower(b) : null,
    !b.online ? h("p", { class: "muted small" }, "Its cards and inputs appear when it connects again; the choices made here are kept.") : null);
}

const UPDATE_STATES = { requested: "asked to update…", downloading: "downloading…", restarting: "restarting with the new version…" };

/// "Update to …" for a bridge that runs another version than the server offers, and how an
/// update is going (bridges started with --update-dir, like the Pi image).
function bridgeUpdate(b) {
  const st = b.update_status;
  if (st && UPDATE_STATES[st.state]) return h("p", { class: "small muted bridge-update", "data-update-state": st.state }, `Version ${st.version}: ${UPDATE_STATES[st.state]}`);
  const failed = st?.state === "failed" ? h("p", { class: "small warn-note", "data-update-state": "failed" }, `Update to ${st.version} failed: ${st.message || "unknown reason"}`) : null;
  if (!b.update) return failed;
  const btn = h("button", { class: "btn small", "data-update": b.update.version, onclick: async () => {
    btn.disabled = true;
    await attempt(() => post(`/bridges/${encodeURIComponent(b.id)}/update`), `${b.name}: updating to ${b.update.version}`);
    refreshDevices?.();
  } }, `Update to ${b.update.version}`);
  return h("div", { class: "bridge-update" }, failed,
    h("p", { class: "small muted" }, `It runs ${b.version || "an older version"}; this server offers ${b.update.version} (${fmtBytes(b.update.size)}). It restarts with it and goes back to the current one if the new one doesn't start.`), btn);
}

/// Change a bridge's screen (`null` puts a setting back to its default).
const putDisplay = (b, body, msg) => attempt(() => api(`/bridges/${encodeURIComponent(b.id)}/display`, { method: "PUT", body }), msg);

const SLEEP_CHOICES = [[0, "Never"], [1, "1 min"], [2, "2 min"], [5, "5 min"], [10, "10 min"], [30, "30 min"], [60, "1 hour"]];

/// A bridge's screen (bridges that show Hearth on a screen of their own, like the Pi image).
function bridgeDisplay(b) {
  if (!(b.features || []).includes("display")) return null;
  const d = b.display || {};
  const sw = h("input", { type: "checkbox", checked: d.on !== false, "aria-label": `Screen of ${b.name} on` });
  sw.addEventListener("change", async () => {
    sw.disabled = true;
    if (!(await putDisplay(b, { on: sw.checked }, `Screen ${sw.checked ? "on" : "off"}`))) sw.checked = !sw.checked;
    sw.disabled = false;
    refreshDevices?.();
  });
  const sel = (label, options, value, onchange) => {
    const s = h("select", { "aria-label": `${label} (${b.name})` }, options.map(([v, l]) => h("option", { value: String(v), selected: String(v) === String(value) }, l)));
    s.addEventListener("change", () => onchange(s.value));
    return h("label", { class: "display-field" }, h("span", { class: "muted small" }, label), s);
  };
  // Which zone it shows: its own card's (default) or any other speaker's.
  const own = b.outputs.filter((c) => c.enabled).map((c) => c.output_id);
  const others = S.outputs.filter((o) => !own.includes(o.id)).sort((x, y) => x.name.localeCompare(y.name));
  const shows = sel("Shows", [["", "Its own speaker's zone"], ...b.outputs.filter((c) => c.enabled).slice(1).map((c) => [c.output_id, `${c.name}'s zone`]), ...others.map((o) => [o.id, `${o.name}'s zone`])],
    d.output || "", (v) => putDisplay(b, { output: v || null }, "Screen follows another zone"));
  const rotate = sel("Rotation", [["", "As set on the device"], [0, "0°"], [90, "90°"], [180, "180°"], [270, "270°"]], d.rotate ?? "",
    (v) => putDisplay(b, { rotate: v === "" ? null : Number(v) }, "Rotation set"));
  const view = sel("View", [["", "Like the profile"], ["cover", "Always Now Playing"], ["vu", "Always the VU meter"]], d.view || "",
    (v) => putDisplay(b, { view: v || null }, v === "vu" ? "This screen shows the VU meter" : v === "cover" ? "This screen shows Now Playing" : "This screen follows the profile"));
  const ap = h("input", { type: "checkbox", checked: d.appliance !== false, "aria-label": `Appliance look on ${b.name}'s screen` });
  ap.addEventListener("change", async () => {
    ap.disabled = true;
    if (!(await putDisplay(b, { appliance: ap.checked }, ap.checked ? "Appliance look on" : "Appliance look off"))) ap.checked = !ap.checked;
    ap.disabled = false;
  });
  const appliance = h("label", { class: "display-field display-check", title: "The VU view fills this screen, edge to edge, without buttons" }, h("span", { class: "muted small" }, "Appliance look"),
    h("span", { class: "check-row" }, ap, h("span", { class: "small" }, "VU view edge to edge, no buttons")));
  const sleep = sel("Off when idle", SLEEP_CHOICES, d.sleep_minutes || 0, (v) => putDisplay(b, { sleep_minutes: Number(v) }, Number(v) ? "The screen goes off when idle" : "The screen stays on"));
  let brightness = null;
  if ((b.features || []).includes("brightness")) {
    const r = h("input", { type: "range", min: 5, max: 100, step: 5, value: d.brightness ?? 100, "aria-label": `Brightness of ${b.name}'s screen` });
    let timer;
    r.addEventListener("input", () => {
      clearTimeout(timer);
      timer = setTimeout(() => putDisplay(b, { brightness: Number(r.value) }), 250);
    });
    brightness = h("label", { class: "display-field" }, h("span", { class: "muted small" }, "Brightness"), r);
  }
  return [
    h("div", { class: "sub-title" }, "Screen"),
    h("div", { class: "device-list" },
      h("div", { class: `device-row stack${d.on === false ? " off" : ""}`, "data-display": b.id },
        h("div", { class: "drow-main" },
          icon("speaker"),
          h("div", { class: "dbody" }, h("div", { class: "dname" }, "Shows Hearth"),
            h("div", { class: "dmeta" }, d.on === false ? "off" : "Now Playing; wakes when its zone plays or when touched")),
          h("label", { class: "switch" }, sw, h("span", { class: "track" }))),
        h("div", { class: "dcontrols display-controls" }, shows, view, rotate, sleep, brightness, appliance))),
  ];
}

const CONTROL_NAMES = { play_pause: "play/pause", next: "next", previous: "previous", play: "play", pause: "pause", stop: "stop", mute: "mute" };

/// Buttons, a knob and an IR remote on a bridge (started with --controls, like the Pi image):
/// on/off, and what was used last.
function bridgeControls(b) {
  if (!(b.features || []).includes("controls")) return null;
  const c = b.controls || { enabled: true };
  const sw = h("input", { type: "checkbox", checked: c.enabled, "aria-label": `Buttons and remote of ${b.name}` });
  sw.addEventListener("change", async () => {
    sw.disabled = true;
    const ok = await attempt(() => api(`/bridges/${encodeURIComponent(b.id)}/controls`, { method: "PUT", body: { enabled: sw.checked } }),
      sw.checked ? "Buttons and remote on" : "Buttons and remote ignored");
    if (!ok) sw.checked = !sw.checked;
    sw.disabled = false;
    refreshDevices?.();
  });
  const last = c.last ? `last: ${CONTROL_NAMES[c.last.action] || c.last.action} ${ago(c.last.at)}` : null;
  const zone = b.display?.shown_output ? S.outputs.find((o) => o.id === b.display.shown_output)?.name : null;
  const meta = [c.enabled ? (zone ? `control ${zone}'s zone` : "control its zone") : "ignored", last].filter(Boolean).join(" · ");
  return h("div", { class: "device-list" },
    h("div", { class: `device-row${c.enabled ? "" : " off"}`, "data-controls": b.id },
      icon("speaker"),
      h("div", { class: "dbody" }, h("div", { class: "dname" }, "Buttons, knob and remote"), h("div", { class: "dmeta ellipsis" }, meta)),
      h("label", { class: "switch" }, sw, h("span", { class: "track" }))));
}

/// Restart or shut down a bridge's machine (bridges started with --power-cmd, like the Pi image).
function bridgePower(b) {
  if (!(b.features || []).includes("power")) return null;
  const act = (action, label, question) => h("button", { class: "btn ghost small", "data-power": action, onclick: async () => {
    if (!window.confirm(question)) return;
    await attempt(() => post(`/bridges/${encodeURIComponent(b.id)}/power`, { action }), `${b.name}: ${label.toLowerCase()}…`);
  } }, label);
  return h("div", { class: "bridge-power" },
    act("reboot", "Restart", `Restart ${b.name}? Its speakers stop for about a minute.`),
    act("poweroff", "Shut down", `Shut down ${b.name}? It stays off until its power is switched off and on again.`));
}

const FORMATS = [["f32", "32-bit float"], ["s24", "24-bit"], ["s16", "16-bit (half the traffic)"], ["flac", "FLAC (lossless, less traffic)"]];

function bridgeCardRow(b, c) {
  const o = S.outputs.find((x) => x.id === c.output_id);
  const sw = h("input", { type: "checkbox", checked: c.enabled, "aria-label": `Use ${c.name}` });
  sw.addEventListener("change", async () => {
    sw.disabled = true;
    const ok = await putDevice(b.id, c.dev, { enabled: sw.checked }, `${c.name} ${sw.checked ? "on" : "off"}`);
    if (!ok) sw.checked = !sw.checked;
    sw.disabled = false;
    refreshDevices?.();
  });
  const fmt = h("select", { class: "fmt-select", "aria-label": `Audio format for ${c.name}`, title: "How the audio travels to the bridge" },
    FORMATS.map(([v, l]) => h("option", { value: v, selected: v === (c.format || "f32") }, l)));
  fmt.addEventListener("change", () => putDevice(b.id, c.dev, { format: fmt.value }, `${c.name}: ${FORMATS.find((f) => f[0] === fmt.value)[1]}`));
  const rename = h("button", { class: "icon-btn sm", title: "Rename", "aria-label": `Rename ${c.name}`, onclick: async () => {
    const name = window.prompt("Name for this card (empty: its own name)", c.name);
    if (name === null) return;
    await putDevice(b.id, c.dev, { name }, "Renamed");
    refreshDevices?.();
  } }, icon("pencil"));
  const meta = [c.name !== c.device_name ? c.device_name : null, c.max_rate ? `up to ${fmtRate(c.max_rate)}` : null,
    c.enabled && !o ? "connecting…" : null, !c.enabled ? "off" : null].filter(Boolean).join(" · ");
  const controls = [
    c.enabled ? fmt : null,
    c.enabled ? volumeSelect(c.name, c.volume_control, c.device_volume, (on) => putDevice(b.id, c.dev, { device_volume: on }, on ? "Volume through the card" : "Software volume")) : null,
    o ? syncButton(o) : null, o ? rangeButton(o) : null,
  ].filter(Boolean);
  return h("div", { class: `device-row stack${c.enabled ? "" : " off"}`, "data-dev": c.dev },
    h("div", { class: "drow-main" },
      icon("speaker"),
      h("div", { class: "dbody" }, h("div", { class: "dname ellipsis" }, c.name), h("div", { class: "dmeta ellipsis", title: c.output_id }, meta || c.dev)),
      rename,
      h("label", { class: "switch" }, sw, h("span", { class: "track" }))),
    controls.length ? h("div", { class: "dcontrols" }, controls) : null);
}

function bridgeInputRow(b, i) {
  const sw = h("input", { type: "checkbox", checked: i.enabled, "aria-label": `Use ${i.name} as a live input` });
  sw.addEventListener("change", async () => {
    sw.disabled = true;
    const ok = await putDevice(b.id, i.dev, { enabled: sw.checked }, `${i.name} ${sw.checked ? "switched on" : "switched off"}`, "input");
    if (!ok) sw.checked = !sw.checked;
    sw.disabled = false;
    refreshDevices?.();
  });
  const rename = h("button", { class: "icon-btn sm", title: "Rename", "aria-label": `Rename ${i.name}`, onclick: async () => {
    const name = window.prompt("Name for this input (empty: the default)", i.name);
    if (name === null) return;
    await putDevice(b.id, i.dev, { name }, "Renamed", "input");
    refreshDevices?.();
  } }, icon("pencil"));
  const system = i.kind === "system";
  const meta = [system ? "what this machine plays" : i.name !== i.device_name ? i.device_name : null, inputQuality(i), i.active ? "recording" : null, !i.enabled ? "off" : null].filter(Boolean).join(" · ");
  return h("div", { class: `device-row stack${i.enabled ? "" : " off"}`, "data-dev": i.dev },
    h("div", { class: "drow-main" },
      icon(system ? "speaker" : "mic"),
      h("div", { class: "dbody" }, h("div", { class: "dname ellipsis" }, i.name, recDot(i)), h("div", { class: "dmeta ellipsis" }, meta)),
      rename,
      h("label", { class: "switch" }, sw, h("span", { class: "track" }))));
}

function inputRow(i) {
  const sw = h("input", { type: "checkbox", checked: i.enabled, "aria-label": `Use ${i.name} as a live input` });
  sw.addEventListener("change", async () => {
    sw.disabled = true;
    const enabled = sw.checked;
    const ok = await attempt(() => post(`/inputs/${encodeURIComponent(i.id)}/enabled`, { enabled }), `${i.name} ${enabled ? "switched on" : "switched off"}`);
    if (!ok) sw.checked = !enabled;
    sw.disabled = false;
    refreshDevices?.();
  });
  const rename = h("button", { class: "icon-btn sm", title: "Rename", "aria-label": `Rename ${i.name}`, onclick: async () => {
    const name = window.prompt("Name for this input (empty: the device's name)", i.name);
    if (name === null) return;
    await attempt(() => post(`/inputs/${encodeURIComponent(i.id)}/name`, { name }), "Renamed");
    refreshDevices?.();
  } }, icon("pencil"));
  const meta = [i.name !== i.device_name ? i.device_name : null, inputQuality({ ...i, kind: "input" }), i.channels > 2 ? `${i.channels} channels` : null, i.active ? "recording" : null, !i.enabled ? "off" : null].filter(Boolean).join(" · ");
  return h("div", { class: `device-row stack${i.enabled ? "" : " off"}`, "data-input": i.id },
    h("div", { class: "drow-main" },
      icon("mic"),
      h("div", { class: "dbody" }, h("div", { class: "dname ellipsis" }, i.name, recDot(i)), h("div", { class: "dmeta ellipsis", title: i.id }, meta)),
      rename,
      h("label", { class: "switch" }, sw, h("span", { class: "track" }))));
}

// ---------- streaming service settings ----------
const SERVICE_HELP = {
  tidal: ["developer.tidal.com", "https://developer.tidal.com/dashboard", "Create an app in the TIDAL developer dashboard and copy its Client ID and Client Secret."],
};

async function renderServicesSettings(box) {
  await loadServices();
  const region = (navigator.language || "").split("-")[1]?.toUpperCase() || "US";
  const cards = S.services.filter((s) => SERVICE_HELP[s.service]).map((s) => {
    const [host, url, help] = SERVICE_HELP[s.service];
    const id = h("input", { placeholder: "Client ID", value: "", autocomplete: "off", "aria-label": `${s.name} client ID` });
    const secret = h("input", { type: "password", placeholder: s.configured ? "Client secret (unchanged)" : "Client secret", autocomplete: "new-password", "aria-label": `${s.name} client secret` });
    const country = h("input", { value: s.country || region, maxlength: 2, style: { width: "70px", textTransform: "uppercase" }, "aria-label": `${s.name} country` });
    const save = h("button", { class: "btn primary small" }, s.configured ? "Update" : "Connect");
    save.addEventListener("click", async () => {
      save.disabled = true;
      save.textContent = "Checking…";
      const ok = await attempt(() => post(`/services/${s.service}`, { client_id: id.value, client_secret: secret.value, country: country.value }), `${s.name} connected`);
      save.disabled = false;
      if (ok) renderServicesSettings(box);
      else save.textContent = s.configured ? "Update" : "Connect";
    });
    const remove = s.configured ? h("button", { class: "btn ghost small", onclick: async () => {
      if (!window.confirm(`Disconnect ${s.name}? Linked albums and artists stay in your library but can't be opened until you reconnect.`)) return;
      await attempt(() => api(`/services/${s.service}`, { method: "DELETE" }), `${s.name} disconnected`);
      renderServicesSettings(box);
    } }, "Disconnect") : null;
    return h("div", { class: "service-card" },
      h("h3", {}, s.name, s.configured ? h("span", { class: "badge playing" }, "connected") : h("span", { class: "badge" }, "not set up")),
      s.configured ? h("div", { class: "small muted" }, `App ${s.client_id_hint} · catalog country ${s.country}`) : null,
      h("div", { class: "small muted" }, help, " ", h("a", { href: url, target: "_blank", rel: "noopener noreferrer", style: { color: "var(--accent)" } }, host)),
      h("label", {}, "Client ID", id),
      h("label", {}, "Client secret", secret),
      h("label", {}, "Country (catalog region)", country),
      h("div", { class: "actions" }, save, remove));
  });
  const spotify = h("div", { class: "service-card", id: "spotify-settings" });
  box.replaceChildren(
    h("div", { class: "section-title", style: { marginTop: 0 } }, "Streaming services"),
    h("p", { class: "muted small", style: { margin: "-6px 0 12px", maxWidth: "720px" } },
      "Search and browse TIDAL and Spotify next to your library, and add albums and artists as links. TIDAL plays on Sonos speakers, which stream it with the account linked in the Sonos app (Settings → Services in the Sonos app). Spotify plays through Hearth itself: your zones appear as speakers in the Spotify app."),
    h("div", { class: "service-cards" }, cards, spotify));
  renderSpotifySettings(spotify);
}

/// Settings → Streaming and radio → Spotify: your Spotify developer app's client ID, the address to
/// register in it, and the account login (Spotify's own page; Hearth never sees the password).
async function renderSpotifySettings(card) {
  let info;
  try { info = await api("/spotify"); } catch (e) { card.replaceChildren(h("h3", {}, "Spotify"), h("div", { class: "small muted" }, e.message)); return; }
  const a = info.account;
  const loopback = /^(127\.|\[::1\]|localhost$)/.test(location.hostname) || location.hostname === "::1";
  const secure = location.protocol === "https:" || loopback;
  const redirect = `${location.origin}/api/spotify/callback`;
  const httpsUrl = info.https_port ? `https://${location.hostname}:${info.https_port}/#/settings/streaming` : null;
  const copy = h("button", { class: "btn ghost small", onclick: async () => { try { await navigator.clipboard.writeText(redirect); toast("Copied"); } catch { toast("Copy not available here", true); } } }, "Copy");
  const id = h("input", { placeholder: "Client ID", value: a.client_id || "", autocomplete: "off", "aria-label": "Spotify client ID", spellcheck: "false" });
  const save = h("button", { class: "btn small" }, "Save");
  save.addEventListener("click", async () => {
    if (await attempt(() => api("/spotify", { method: "PUT", body: { client_id: id.value } }), "Client ID saved")) renderSpotifySettings(card);
  });
  const connect = h("button", { class: "btn primary small", disabled: !a.client_id || !secure }, a.connected ? "Log in again" : "Connect your Spotify account");
  connect.addEventListener("click", () => { location.href = `/api/spotify/login?origin=${encodeURIComponent(location.origin)}`; });
  const disconnect = a.connected ? h("button", { class: "btn ghost small", onclick: async () => {
    if (!window.confirm("Log out of Spotify? Hearth's Spotify devices disappear from the Spotify app, and Spotify search stops, until you connect again.")) return;
    await attempt(() => api("/spotify/account", { method: "DELETE" }), "Spotify disconnected");
    await loadServices();
    renderSpotifySettings(card);
  } }, "Disconnect") : null;
  const who = a.user ? (a.user.display_name || a.user.id) : "";
  const premium = a.user?.product === "premium";
  const checkOut = h("div", { class: "sp-check-out" });
  const checkBtn = h("button", { class: "btn ghost small", "data-action": "spotify-check", onclick: spotifyCheck(checkOut) }, "Check access");
  // (replaceChildren would print a null as the text "null")
  fillWith(card,
    h("h3", {}, "Spotify", a.connected ? h("span", { class: "badge playing" }, "connected") : h("span", { class: "badge" }, "not set up")),
    a.connected ? h("div", { class: "small muted sp-who" }, `Logged in as ${who}${a.user?.product ? ` · ${premium ? "Premium" : a.user.product}` : ""}${a.user?.country ? ` · catalog ${a.user.country}` : ""}`) : null,
    a.connected && a.user && !premium ? h("div", { class: "small", style: { color: "var(--danger)" } }, "Playing on Hearth's Spotify devices needs Spotify Premium. Search and browsing work without it.") : null,
    a.error ? h("div", { class: "small sp-error", style: { color: "var(--danger)" } }, a.error) : null,
    h("div", { class: "small muted" },
      "Hearth appears in the Spotify app as a speaker (Spotify Connect) and searches Spotify next to your library. You need Spotify Premium and your own free Spotify developer app (up to 5 Spotify users). ",
      h("a", { href: "https://developer.spotify.com/dashboard", target: "_blank", rel: "noopener noreferrer", style: { color: "var(--accent)" } }, "developer.spotify.com")),
    h("ol", { class: "small sp-steps" },
      h("li", {}, "Create an app in the Spotify developer dashboard, with the Web API and the Web Playback SDK."),
      h("li", {}, "Add this Redirect URI to it: ", h("code", { class: "sp-redirect" }, redirect), " ", copy,
        secure ? null : h("div", { class: "sp-insecure", style: { color: "var(--danger)" } },
          "Spotify only accepts https addresses (or http://127.0.0.1). ",
          httpsUrl ? h("a", { href: httpsUrl, style: { color: "var(--accent)" } }, "Open Hearth over https") : "Turn on https_listen in hearth.toml and open Hearth over https",
          " and connect from there.")),
      h("li", {}, "Copy the app's Client ID here (no secret is needed)."),
      h("li", {}, "Connect your account: you log in on Spotify's own page.")),
    h("label", {}, "Client ID", id),
    a.connected && info.missing_scopes?.length ? h("div", { class: "small sp-scopes", style: { color: "var(--danger)" } },
      "Hearth needs more permissions from Spotify for your library (saved albums, followed artists, playlists, Liked Songs). Press Log in again.") : null,
    h("div", { class: "actions" }, save, connect, disconnect, a.connected ? checkBtn : null),
    checkOut,
    a.connected ? spotifySyncLine() : null,
    spotifyDevicesBox(info));
}

/// Settings → Streaming and radio → Spotify: what of the account's library Hearth shows (saved albums, followed
/// artists, playlists), when it last looked, and Sync now.
function spotifySyncLine() {
  const line = h("div", { class: "small sp-sync" });
  const draw = (st) => {
    if (!line.isConnected && SPSYNC.draw === draw && line.dataset.drawn) { SPSYNC.draw = null; return; }
    line.dataset.drawn = "1";
    const when = st.synced_at ? `synced ${ago(st.synced_at)}` : "not read yet";
    line.replaceChildren(
      h("span", {}, `In your library: ${st.albums || 0} saved albums · ${st.artists || 0} followed artists · ${st.playlists || 0} playlists · ${st.tracks || 0} Liked Songs · ${st.syncing ? "reading…" : when}`),
      " ",
      h("button", { class: "btn ghost small", "data-action": "spotify-sync", disabled: !!st.syncing, onclick: () => attempt(() => post("/spotify/sync", {}), "Reading your Spotify library…") }, "Sync now"),
      st.error ? h("div", { style: { color: "var(--danger)" } }, `Last sync failed: ${st.error}`) : null);
  };
  SPSYNC.draw = draw;
  loadSpotifySaved().then((sp) => draw(sp.state || {}));
  return line;
}

/// Settings → Streaming and radio → Spotify → Check access: which Web API calls Spotify allows this account (and the
/// developer app), tried read-only.
function spotifyCheck(out) {
  return async () => {
    out.replaceChildren(h("div", { class: "small muted" }, "Checking…"));
    let r;
    try { r = await api("/spotify/check"); } catch (e) { out.replaceChildren(h("div", { class: "small", style: { color: "var(--danger)" } }, e.message)); return; }
    out.replaceChildren(h("table", { class: "small sp-check" },
      h("tbody", {}, r.checks.map((c) => h("tr", { "data-check": c.name },
        h("td", {}, c.ok ? "✓" : "✗"), h("td", {}, c.name), h("td", { class: "muted" }, c.ok ? "" : c.result))))),
      r.missing_scopes.length ? h("div", { class: "small", style: { color: "var(--danger)" } }, `Not granted yet: ${r.missing_scopes.join(", ")} (log in again)`) : h("div", { class: "small muted" }, "All permissions granted."));
  };
}

const SP_STATE = { waiting: "Waits for the Spotify login", starting: "Starting…", running: "Starting Spotify…", ready: "In the Spotify app", restarting: "Restarting", error: "Not working" };

/// Which speakers appear in the Spotify app (one hidden browser each), with their names.
function spotifyDevicesBox(info) {
  const zones = [...S.zones.values()].filter((z) => z.outputs.length).sort((a, b) => a.name.localeCompare(b.name));
  const byOutput = new Map(info.devices.map((d) => [d.output, d]));
  const rows = zones.map((z) => ({ output: z.outputs[0].id, label: z.name, sub: z.outputs.length > 1 ? `plays on ${z.outputs[0].name}` : "" }));
  for (const d of info.devices) if (!rows.some((r) => r.output === d.output)) rows.push({ output: d.output, label: d.output, sub: "speaker not connected" });
  const lines = rows.map((r) => {
    const d = byOutput.get(r.output);
    const on = h("input", { type: "checkbox", checked: !!d, "aria-label": `${r.label} in Spotify` });
    const name = h("input", { value: d?.name || `Hearth – ${r.label}`, maxlength: 60, "aria-label": `Spotify name for ${r.label}` });
    return { r, on, name, el: h("div", { class: "device-row sp-dev", "data-output": r.output },
      h("label", { class: "switch" }, on, h("span", { class: "track" })),
      h("div", { class: "grow", style: { minWidth: 0 } },
        h("div", { class: "ellipsis", style: { fontWeight: 600 } }, r.label, r.sub ? h("span", { class: "small muted" }, ` · ${r.sub}`) : null),
        name),
      h("div", { class: "small sp-dev-state", "data-output": r.output }, spotifyStateText(d))) };
  });
  const save = h("button", { class: "btn small primary" }, "Save devices");
  save.addEventListener("click", async () => {
    const list = lines.filter((l) => l.on.checked).map((l) => ({ output: l.r.output, name: l.name.value }));
    await attempt(() => api("/spotify/devices", { method: "PUT", body: list }), list.length ? "Spotify devices saved" : "Spotify devices removed");
  });
  return h("div", { class: "sp-devices" },
    h("div", { class: "section-title" }, "Speakers in the Spotify app"),
    h("p", { class: "small muted" },
      "Each speaker you pick appears in the Spotify app under its name and plays what you start there. Each one runs a hidden browser with Spotify's own player (150–250 MB of memory): on a Raspberry Pi 3, pick one."),
    info.account.connected ? null : h("p", { class: "small muted" }, "They start once your Spotify account is connected."),
    rows.length ? h("div", { class: "device-list" }, lines.map((l) => l.el)) : h("div", { class: "empty" }, "No speakers yet."),
    h("div", { class: "actions" }, save),
    (() => {
      const follows = h("input", { type: "checkbox", "data-option": "volume_follows", checked: info.options?.volume_follows !== false, "aria-label": "Spotify controls the zone volume" });
      follows.addEventListener("change", () => attempt(() => api("/spotify/options", { method: "PUT", body: { volume_follows: follows.checked } }), follows.checked ? "Spotify's volume slider moves the zone's volume" : "Spotify's volume slider changes nothing in Hearth"));
      return h("label", { class: "device-row", style: { borderTop: 0, paddingLeft: 0 } }, follows, h("div", { class: "grow" },
        h("div", { style: { fontWeight: 600 } }, "Spotify controls the zone volume"),
        h("div", { class: "small muted" }, "The volume slider in the Spotify app moves the zone's volume, and Hearth's volume moves the slider. Off: the slider changes nothing.")));
    })(),
    (() => {
      const rec = h("input", { type: "checkbox", "data-option": "allow_recording", checked: !!info.options?.allow_recording, "aria-label": "Allow recording Spotify" });
      rec.addEventListener("change", () => attempt(() => api("/spotify/options", { method: "PUT", body: { allow_recording: rec.checked } }).then(() => loadInputs().then(paintRecSlots)), rec.checked ? "Spotify devices can be recorded" : "Spotify devices are only listened to"));
      return h("label", { class: "device-row", style: { borderTop: 0, paddingLeft: 0 } }, rec, h("div", { class: "grow" },
        h("div", { style: { fontWeight: 600 } }, "Allow recording Spotify"),
        h("div", { class: "small muted" }, "Shows Record on the Spotify devices' inputs, for private copies. German law allows those (§ 53 UrhG); Spotify's terms of use forbid recording, so Spotify may close the account or block your app's Client ID. Off by default.")));
    })(),
    ME.mode === "users" ? (() => {
      // the account is one person's: its plays go into their history ("Me")
      const cur = info.options?.listener ?? "";
      const sel = h("select", { class: "select small", "data-option": "listener", "aria-label": "Spotify plays count for" },
        h("option", { value: "", selected: cur === "" }, "No one (the household)"));
      api("/users").then((list) => {
        for (const u of list) sel.append(h("option", { value: String(u.id), selected: String(cur) === String(u.id) }, u.name));
      }).catch(() => {});
      sel.addEventListener("change", () => attempt(() => api("/spotify/options", { method: "PUT", body: { listener: sel.value ? +sel.value : null } }),
        sel.value ? `Spotify plays go into ${sel.selectedOptions[0].textContent}'s history` : "Spotify plays belong to no one"));
      return h("div", { class: "device-row", style: { borderTop: 0, paddingLeft: 0 } }, h("div", { class: "grow" },
        h("div", { style: { fontWeight: 600 } }, "Spotify plays count for"),
        h("div", { class: "small muted" }, "Whose listening history (Me) gets what the Spotify devices play. Choosing someone also gives them the earlier Spotify plays that belong to no one. Set to whoever connected the account.")), sel);
    })() : null);
}

function spotifyStateText(d) {
  if (!d) return "";
  const s = SP_STATE[d.state] || d.state;
  return d.error && d.state !== "ready" ? `${s}: ${d.error}` : s;
}

/// Refresh the devices' states on the Spotify card (keeps what is being typed).
async function paintSpotifyDevices(card) {
  let info;
  try { info = await api("/spotify"); } catch { return; }
  const byOutput = new Map(info.devices.map((d) => [d.output, d]));
  for (const el of card.querySelectorAll(".sp-dev-state")) el.textContent = spotifyStateText(byOutput.get(el.dataset.output));
}

// ---------- themes ----------
const THEME_KEY = "hearth.theme";
const DERIVED = {
  "bg-sunk": (c) => c.bg,
  "bg-hover": (c) => `color-mix(in srgb, ${c.text} 9%, ${c.bg})`,
  line: (c) => `color-mix(in srgb, ${c.text} 16%, ${c.bg})`,
  "text-2": (c) => `color-mix(in srgb, ${c.text} 72%, ${c.bg})`,
  "text-3": (c) => `color-mix(in srgb, ${c.text} 50%, ${c.bg})`,
  "accent-2": (c) => c.accent,
  "accent-ink": (c) => c.bg,
  "accent-soft": (c) => `color-mix(in srgb, ${c.accent} 15%, transparent)`,
};
const ALL_TOKENS = ["bg", "bg-raised", "bg-sunk", "bg-hover", "line", "text", "text-2", "text-3", "accent", "accent-2", "accent-ink", "accent-soft", "danger", "ok", "shadow"];

function themeVars(theme) {
  const c = { ...theme.colors };
  for (const [k, f] of Object.entries(DERIVED)) if (!c[k]) c[k] = f(c);
  if (!c.shadow) c.shadow = theme.variant === "light" ? "0 10px 30px rgba(60,40,20,.15)" : "0 10px 30px rgba(0,0,0,.45)";
  return c;
}

// Look settings (theme format v2): section → key → [kind, name, unit]. "var" sets the CSS
// variable --name, "attr" the attribute data-name on <html> (CSS in app.css picks it up).
// Values arrive validated by the server (fixed words, numbers in range).
const LOOK_MAP = {
  shape: { radius: ["var", "radius", "px"], "radius-small": ["var", "radius-sm", "px"], pills: ["attr", "pills"], density: ["attr", "density"], font: ["attr", "font"], "heading-font": ["attr", "heading-font"], "font-fallback": ["attr", "font-fallback"], "font-scale": ["var", "font-scale", ""] },
  surface: { style: ["attr", "surface"], blur: ["var", "blur", "px"], opacity: ["var", "surface-alpha", ""], border: ["attr", "border"], shadow: ["attr", "shadow"], noise: ["var", "noise", ""] },
  background: { style: ["attr", "backdrop"], angle: ["var", "backdrop-angle", "deg"], dim: ["var", "backdrop-dim", ""] },
  cards: { style: ["attr", "card"], title: ["attr", "card-title"], hover: ["attr", "card-hover"], size: ["attr", "card-size"], "cover-radius": ["var", "cover-radius", "px"], reflection: ["attr", "reflection"], header: ["attr", "album-header"] },
  icons: { set: ["attr", "icons"] },
  motion: { page: ["attr", "page-motion"], speed: ["var", "page-speed", "ms"] },
};
const LOOK_VARS = [...Object.values(LOOK_MAP).flatMap((s) => Object.values(s)).filter((m) => m[0] === "var").map((m) => m[1]), "backdrop-image"];
const LOOK_ATTRS = Object.values(LOOK_MAP).flatMap((s) => Object.values(s)).filter((m) => m[0] === "attr").map((m) => m[1]);

// Each card style's own title placement and hover effect, unless the theme sets them.
const CARD_DEFAULTS = { wall: { title: "hover", hover: "zoom" }, floating: { hover: "tilt" }, vinyl: { hover: "none" }, spotlight: { hover: "lift" }, glass: { hover: "lift" } };

/** CSS variables, data attributes and font files for a theme's look. Asset URLs are built
 *  here from the theme id and the (server-checked) asset name; theme files never hold URLs. */
function lookProps(look, themeId = "") {
  const vars = {}, attrs = {}, fonts = {};
  const base = encodeURIComponent(String(themeId).split(":")[0]);
  const cardStyle = look?.cards?.style;
  if (cardStyle && CARD_DEFAULTS[cardStyle]) look = { ...look, cards: { ...CARD_DEFAULTS[cardStyle], ...look.cards } };
  const img = look?.background?.image;
  if (img && /^wallpaper\.(webp|jpg|png|avif)$/.test(img)) vars["backdrop-image"] = `url("/api/themes/${base}/${img}")`;
  if (look?.shape?.font === "file" || look?.shape?.["heading-font"] === "file") {
    fonts.regular = `/api/themes/${base}/font.woff2`;
    if (look.assets?.includes?.("font-bold.woff2")) fonts.bold = `/api/themes/${base}/font-bold.woff2`;
  }
  for (const section of Object.keys(LOOK_MAP)) {
    for (const [key, value] of Object.entries(look?.[section] || {})) {
      const m = LOOK_MAP[section]?.[key];
      if (!m) continue;
      if (m[0] === "var" && typeof value === "number") vars[m[1]] = `${value}${m[2]}`;
      else if (m[0] === "attr" && (typeof value === "string" || typeof value === "boolean")) attrs[m[1]] = String(value);
    }
  }
  return { vars, attrs, fonts };
}

/** The theme's font files, registered as the family "Hearth Theme" (used through --font-file). */
const themeFonts = [...(window.hearthFirstFonts || [])];
function loadThemeFonts(fonts) {
  if (typeof FontFace === "undefined" || !document.fonts) return;
  for (const f of themeFonts.splice(0)) document.fonts.delete(f);
  const add = (url, weight) => {
    const f = new FontFace("Hearth Theme", `url("${url}") format("woff2")`, { weight, display: "swap" });
    themeFonts.push(f);
    document.fonts.add(f);
    f.load().catch(() => {});
  };
  if (fonts?.regular) add(fonts.regular, fonts.bold ? "100 549" : "100 900");
  if (fonts?.bold) add(fonts.bold, "550 900");
}

function applyTheme(theme, persist = true) {
  const r = document.documentElement;
  for (const k of [...ALL_TOKENS, ...LOOK_VARS]) r.style.removeProperty(`--${k}`);
  for (const a of LOOK_ATTRS) r.removeAttribute(`data-${a}`);
  if (!theme) {
    delete r.dataset.theme;
    r.style.colorScheme = "";
    if (persist) try { localStorage.removeItem(THEME_KEY); } catch { /* ignore */ }
    UI_WAVE.current = {};
  } else {
    const look = lookProps({ ...theme.look, assets: theme.assets }, theme.id);
    const vars = { ...themeVars(theme), ...look.vars };
    for (const [k, v] of Object.entries(vars)) r.style.setProperty(`--${k}`, v);
    for (const [k, v] of Object.entries(look.attrs)) r.setAttribute(`data-${k}`, v);
    r.dataset.theme = theme.variant;
    r.style.colorScheme = theme.variant;
    // The first-paint script in index.html applies this copy before the app loads.
    if (persist) store.set(THEME_KEY, JSON.stringify({ id: theme.id, variant: theme.variant, vars, attrs: look.attrs, fonts: look.fonts, wave: theme.wave || {} }));
    UI_WAVE.current = theme.wave || {};
  }
  loadThemeFonts(theme ? lookProps({ ...theme.look, assets: theme.assets }, theme.id).fonts : null);
  IC.themeSet = theme?.look?.icons?.set === "custom" && !theme.assets?.includes?.("icons.svg") ? "" : theme?.look?.icons?.set || "";
  IC.themeId = theme ? String(theme.id).split(":")[0] : "";
  refreshIcons();
  updateBackdrop(true);
  for (const g of document.querySelectorAll(".card[data-tint-key]")) applyTint(g);
  const meta = document.querySelector('meta[name="theme-color"]');
  if (meta) meta.content = getComputedStyle(r).getPropertyValue("--bg-raised").trim() || "#16130f";
}

function currentThemeId() {
  try { return JSON.parse(localStorage.getItem(THEME_KEY) || "null")?.id || null; } catch { return null; }
}

function themeCard(theme, active, onPick) {
  const c = theme ? themeVars(theme) : null;
  const col = (k, fallback) => (c ? c[k] : fallback);
  const preview = h("div", { class: "preview", style: { background: col("bg", "linear-gradient(90deg,#16130f 50%,#faf6f0 50%)") } },
    h("div", { class: "side", style: { background: col("bg-sunk", "transparent") } },
      h("i", { style: { background: col("accent", "#e8743b"), width: "70%" } }),
      h("i", { style: { background: col("text-3", "#85796b"), width: "85%" } }),
      h("i", { style: { background: col("text-3", "#998a79"), width: "60%" } })),
    h("div", { class: "main" },
      h("b", { style: { background: col("text", "#f1e9de"), width: "70%" } }),
      h("b", { style: { background: col("text-2", "#b6a999"), width: "45%" } }),
      h("span", { class: "pill", style: { background: col("accent", "#e8743b") } })));
  return h("button", { class: `theme-card${active ? " active" : ""}`, title: theme?.author ? `by ${theme.author}` : "", onclick: onPick },
    preview,
    h("div", { class: "meta" }, h("span", {}, theme ? theme.name : "System (Hearth)"), active ? icon("check") : null));
}

/** What sets a look apart, in a few words ("glass cards · ambient background"). */
function lookSummary(look = {}) {
  const words = [];
  const c = look.cards || {}, su = look.surface || {}, bg = look.background || {}, sh = look.shape || {}, ic = look.icons || {};
  const CARD = { glass: "glass cards", floating: "floating covers", wall: "cover wall", vinyl: "vinyl sleeves", spotlight: "glowing covers" };
  const BG = { gradient: "gradient", ambient: "playing cover behind", image: "wallpaper" };
  const ICONS = { "hearth-bold": "bold icons", "hearth-thin": "thin icons", lucide: "Lucide icons", custom: "own icons" };
  if (CARD[c.style]) words.push(CARD[c.style]);
  if (su.style && su.style !== "solid") words.push(`${su.style} panels`);
  if (BG[bg.style]) words.push(BG[bg.style]);
  if (sh.density && sh.density !== "comfortable") words.push(sh.density);
  if (sh.font && sh.font !== "system") words.push(sh.font === "file" ? "own font" : `${sh.font} font`);
  else if (sh["heading-font"] === "file") words.push("display headings");
  if (ICONS[ic.set]) words.push(ICONS[ic.set]);
  return words.slice(0, 4).join(" · ");
}

/** A theme card. Themes with variants get a "N looks" button on the card that opens a list of
 *  them; the card shows the chosen one's name and keeps the same size as the others. */
function themeItem(theme, active, pick) {
  const current = theme.variants?.find((v) => v.id === active);
  const mine = active === theme.id || !!current;
  const card = themeCard(current ? { ...current, name: `${theme.name} · ${current.name}`, author: theme.author } : theme, mine, () => pick(theme));
  if (!theme.variants?.length) return card;
  const looks = h("button", { type: "button", class: "theme-looks", title: `Choose a look of ${theme.name}`, "aria-haspopup": "dialog",
    onclick: (e) => { e.stopPropagation(); openThemeLooks(e.currentTarget, theme, active, pick); } },
  `${theme.variants.length + 1} looks`, icon("chevron"));
  return h("div", { class: "theme-item" }, card, looks);
}

function openThemeLooks(anchor, theme, active, pick) {
  const all = [{ ...theme, id: theme.id, name: "Standard", summary: "the original look" },
    ...theme.variants.map((v) => ({ ...v, author: theme.author, base: theme.name, assets: theme.assets, summary: lookSummary(v.look) }))];
  popover(anchor, (pop) => {
    pop.classList.add("theme-looks-pop");
    pop.append(h("div", { class: "ph" }, `${theme.name}: looks`),
      ...all.map((t) => {
        const c = themeVars(t);
        return h("button", { type: "button", class: `pi theme-look${t.id === active ? " sel" : ""}`, "data-look": t.id,
          onclick: () => { closePopover(); pick(t.name === "Standard" && t.id === theme.id ? theme : t); } },
        h("span", { class: "look-swatch", style: { background: c.bg }, "aria-hidden": "true" },
          h("i", { style: { background: c["bg-raised"] } }), h("i", { style: { background: c.accent } }), h("i", { style: { background: c["accent-2"] } })),
        h("span", { class: "grow" }, h("b", {}, t.name), t.summary ? h("span", { class: "small muted look-sum" }, t.summary) : null),
        t.id === active ? icon("check") : null);
      }));
  });
}

async function loadThemes(box) {
  AP.box = box;
  const themes = await themeList(true);
  const active = currentThemeId();
  // Keep the stored copy in sync if the theme file was edited on the server.
  const all = themes.flatMap((t) => [t, ...(t.variants || []).map((v) => ({ ...v, base: t.name, assets: t.assets }))]);
  const live = all.find((t) => t.id === active);
  for (const t of all) THEME_NAMES.set(t.id, t.base ? `${t.base} · ${t.name}` : t.name);
  if (live) applyTheme(live);
  const pick = (t) => { applyTheme(t); savePref({ theme: t ? t.id : null }); loadThemes(box); toast(t ? `Theme: ${t.base ? `${t.base} · ` : ""}${t.name}` : "Theme: System (Hearth)"); };
  box.replaceChildren(...[
    profileSection(),
    h("div", { class: "section-title" }, "Theme"),
    h("p", { class: "muted small", style: { margin: "-6px 0 12px" } },
      "Themes are files in the server's themes folder. Add your own .toml file there and it appears here (format in themes/README.md). Some themes come in variants with a different look."),
    live?.layout_preset && layoutData().preset !== live.layout_preset ? layoutSuggestion(live, () => loadThemes(box)) : null,
    themeToolbar(live),
    h("div", { class: "theme-grid" },
      themeCard(null, !active || !live, () => pick(null)),
      themes.map((t) => themeItem(t, live ? active : null, pick))),
    ...iconSection(themes),
    h("div", { class: "section-title" }, "Now Playing colours"),
    h("p", { class: "muted small", style: { margin: "-6px 0 12px" } },
      "Where the accent colour of Now Playing comes from (the glow around the cover, the play button's shadow, the spectrum and the wave): the album cover's own colour, or the theme's accent. Everything else stays the same. C switches it in Now Playing."),
    npColorsControl(),
    ...vuSection(),
    ...waveSection(box)].flat(Infinity).filter((n) => n != null && n !== false));
}

/// Settings → Appearance → Wave bar: what Now Playing and the player bar show and how they
/// look (wave theme), each on its own.
function waveSection(box) {
  if (!WAVES.list) loadWaves().then(() => { if (box.isConnected) loadThemes(box); });
  return [
    h("div", { class: "section-title" }, "Wave bar"),
    waveSuggestion(box),
    h("p", { class: "muted small", style: { margin: "-6px 0 12px" } },
      "Waveform shows the loudness of the whole track (once it has been analysed). Live wave draws the sound that is playing right now. Now Playing and the player bar each have their own source and look; W switches the source of the one you're looking at. Looks are wave themes: files in the themes/waves folder (format in themes/README.md)."),
    h("div", { class: "wave-places" }, WAVE_PLACES.map(([place, label]) =>
      h("div", { class: "wave-place", "data-place": place },
        h("div", { class: "wave-place-head" },
          h("span", { class: "wave-place-label" }, label),
          h("div", { class: "seg wave-source", role: "group", "aria-label": `Wave bar: ${label}`, "data-place": place }, WAVE_SOURCES.map(([v, l]) =>
            h("button", { type: "button", class: waveSource(place) === v ? "on" : "", "data-source": v, onclick: () => { setWaveSource(place, v); loadThemes(box); } }, l)))),
        waveSource(place) === "plain" ? null : h("div", { class: "wave-picker", role: "group", "aria-label": `Look: ${label}`, "data-place": place },
          waveChoices().map((c) => waveChoice(place, c))),
        waveSource(place) === "plain" ? null : waveColorRow(place, box),
        waveSource(place) === "plain" ? null : waveToolbar(place, box)))),
  ];
}

/// Customise / edit, import and export the wave theme a place uses.
function waveToolbar(place, box) {
  const id = waveThemeId(place);
  const c = waveChoices().find((x) => x.id === id);
  const base = id.split(":")[0];
  const own = (WAVES.list || []).find((w) => w.id === base)?.custom && !id.includes(":");
  const importer = h("input", { type: "file", accept: ".toml,text/plain", hidden: true, onchange: async () => {
    const f = importer.files[0];
    if (!f) return;
    const w = await attempt(async () => api("/waves/import", { method: "POST", body: await f.text(), headers: { "content-type": "text/plain" } }), "Wave theme imported");
    if (w) { await loadWaves(true); setWaveTheme(place, w.id); if (box?.isConnected) loadThemes(box); }
  } });
  return h("div", { class: "wave-toolbar", "data-place": place },
    h("button", { class: "btn small", onclick: () => openWaveEditor(place, c, box) }, icon("pencil"), own ? "Edit wave theme" : "Customise"),
    h("button", { class: "btn ghost small", onclick: () => importer.click() }, icon("plus"), "Import .toml"),
    h("a", { class: "btn ghost small", href: `/api/waves/${encodeURIComponent(base)}/export`, download: `${base}.toml` }, "Export"),
    importer);
}

// ---------- wave theme editor ----------
// Like the theme editor: a draft with a live preview (both places draw it while the editor is
// open), saved by the server from checked values. Bundled wave themes are saved as a copy.
const RANGE = (min, max, step, def, unit = "") => ({ min, max, step, def, unit });
const WAVE_SCHEMA = {
  shape: { label: "Shape", keys: [
    ["renderer", "Renderer", Wave.RENDERERS],
    ["live-renderer", "Live wave renderer", Wave.RENDERERS],
    ["bar-width", "Bar width", RANGE(1, 12, 1, 2, "px")],
    ["gap", "Gap", RANGE(0, 8, 1, 1, "px")],
    ["radius", "Corner radius", RANGE(0, 6, 0.5, 1, "px")],
    ["height", "Height", RANGE(0.2, 1, 0.02, 0.92)],
    ["baseline", "Baseline", ["center", "bottom"]],
    ["smooth", "Smoothing", RANGE(0, 1, 0.05, 0.6)],
    ["line-width", "Line width", RANGE(0.5, 6, 0.1, 1.8, "px")],
    ["center-line", "Line behind the wave", ["none", "played", "full"]],
  ] },
  colors: { label: "Colours", keys: [
    ["played", "Played", "color"],
    ["played-2", "Second colour", "color"],
    ["rest", "Rest", "color"],
    ["rest-opacity", "Rest opacity", RANGE(0, 1, 0.05, 0.55)],
    ["glow", "Glow colour", "color"],
    ["gradient", "Gradient", ["none", "horizontal", "vertical", "brightness"]],
    ["cover", "Cover colour in Now Playing", "bool"],
  ] },
  effects: { label: "Effects", keys: [
    ["glow", "Glow", RANGE(0, 20, 1, 6, "px")],
    ["playhead", "Playhead", ["none", "line", "dot", "glow"]],
    ["bass-pulse", "Bass pulse", RANGE(0, 1, 0.05, 0)],
    ["sparks", "Sparks", RANGE(0, 1, 0.05, 0)],
    ["particle", "Spark shape", ["dot", "star", "sprite"]],
    ["trail", "Live wave trails", RANGE(0, 1, 0.05, 0)],
    ["shimmer", "Shimmer", RANGE(0, 1, 0.05, 0)],
    ["reflection", "Reflection (bottom baseline)", RANGE(0, 1, 0.05, 0)],
  ] },
};

function openWaveEditor(place, choice, box) {
  closeWaveEditor(false);
  const id = choice?.id || "hearth";
  const base = (WAVES.list || []).find((w) => w.id === id.split(":")[0]);
  const custom = !!base?.custom && !id.includes(":");
  Object.assign(WE, {
    open: true, place, box, custom,
    id: custom ? id : null,
    assets: [...(base?.assets || [])],
    draft: { name: custom ? choice.name : choice?.name || "Hearth", look: structuredClone(choice?.look || {}) },
  });
  WE.el = h("aside", { class: "theme-editor wave-editor", role: "dialog", "aria-label": "Wave theme editor" });
  document.body.append(WE.el);
  document.documentElement.classList.add("editing-theme");
  drawWaveEditor();
  tick();
}

function closeWaveEditor(redraw = true) {
  if (!WE.open) return;
  WE.open = false;
  WE.el?.remove();
  document.documentElement.classList.remove("editing-theme");
  tick();
  if (redraw && WE.box?.isConnected) loadThemes(WE.box);
}

/** The two previews inside the editor: the track waveform and the live wave. */
function drawWaveEditorPreviews() {
  for (const cv of WE.el?.querySelectorAll("canvas.we-preview") || []) {
    const ctx = cv.getContext?.("2d");
    if (!ctx) continue;
    const look = Wave.fullLook(WE.draft.look);
    const col = Wave.resolveColors(look, waveTokens(document.body, false), { uiWave: UI_WAVE.current });
    const data = cv.dataset.source === "live" ? { source: "live", trace: DEMO_TRACE, gain: 1 } : { source: "waveform", bars: Wave.demoBars };
    Wave.paintWave(ctx, Wave.fitCanvas(cv), data, 0.45, look, col);
  }
}

function drawWaveEditor() {
  const d = WE.draft, el = WE.el;
  const scroll = el.scrollTop;
  const focusLabel = el.contains(document.activeElement) ? document.activeElement.getAttribute("aria-label") : null;
  WE.openSecs = WE.openSecs || new Set(["shape"]);
  const sec = (id, summary, ...body) => {
    const det = h("details", { class: "te-sec", "data-section": id, open: WE.openSecs.has(id) }, h("summary", {}, summary), ...body);
    det.addEventListener("toggle", () => { if (det.open) WE.openSecs.add(id); else WE.openSecs.delete(id); });
    return det;
  };
  const changed = () => { drawWaveEditorPreviews(); tick(); };
  const put = (section, key, v) => {
    d.look[section] = { ...(d.look[section] || {}) };
    if (v === undefined) delete d.look[section][key]; else d.look[section][key] = v;
    if (!Object.keys(d.look[section]).length) delete d.look[section];
    changed();
  };
  const row = (section, [key, label, spec]) => {
    const aria = `${WAVE_SCHEMA[section].label}: ${label}`;
    const cur = d.look[section]?.[key];
    let control;
    if (spec === "color") {
      const isToken = typeof cur === "string" && WAVE_TOKEN_NAMES.includes(cur);
      const custom = typeof cur === "string" && !isToken;
      const sel = h("select", { class: "select", "aria-label": aria, onchange: (e) => {
        const v = e.target.value;
        put(section, key, v === "" ? undefined : v === "#custom" ? (custom ? cur : "#ff3cac") : v);
        drawWaveEditor();
      } },
        h("option", { value: "", selected: cur == null }, "Default"),
        WAVE_TOKEN_NAMES.map((t) => h("option", { value: t, selected: cur === t }, t)),
        h("option", { value: "#custom", selected: custom }, "Own colour"));
      const shown = Wave.parseColor(cur);
      control = h("span", { class: "te-range" }, sel,
        custom ? h("input", { type: "color", value: shown ? hexOf(shown) : "#ff3cac", "aria-label": `${aria} (own colour)`, oninput: (e) => put(section, key, e.target.value) }) : null);
    } else if (Array.isArray(spec)) {
      const options = key === "particle" ? spec.filter((o) => o !== "sprite" || WE.assets.includes("sprite.png")) : spec;
      control = h("select", { class: "select", "aria-label": aria, onchange: (e) => { put(section, key, e.target.value || undefined); drawWaveEditor(); } },
        h("option", { value: "", selected: cur == null }, "Default"), options.map((o) => h("option", { value: o, selected: cur === o }, o)));
    } else if (spec === "bool") {
      control = h("select", { class: "select", "aria-label": aria, onchange: (e) => put(section, key, e.target.value === "" ? undefined : e.target.value === "yes") },
        h("option", { value: "", selected: cur == null }, "Default"), h("option", { value: "yes", selected: cur === true }, "yes"), h("option", { value: "no", selected: cur === false }, "no"));
    } else {
      const fmt = (v) => `${Math.round(v * 100) / 100}${spec.unit}`;
      const out = h("span", { class: "te-val" }, cur == null ? "default" : fmt(cur));
      control = h("span", { class: "te-range" },
        h("input", { type: "range", min: spec.min, max: spec.max, step: spec.step, value: cur ?? spec.def, "aria-label": aria, class: cur == null ? "unset" : "",
          oninput: (e) => { const v = +e.target.value; out.textContent = fmt(v); e.target.classList.remove("unset"); put(section, key, v); } }),
        out,
        cur != null ? h("button", { class: "icon-btn sm", title: "Default", "aria-label": `${aria}: default`, onclick: () => { put(section, key, undefined); drawWaveEditor(); } }, icon("x")) : null);
    }
    return h("div", { class: "te-row", "data-wave-key": `${section}.${key}` }, h("span", { class: "grow" }, label), control);
  };
  const save = async (asCopy) => {
    const name = d.name.trim() || "My wave";
    const body = { name: asCopy && WE.custom && name === waveChoices().find((c) => c.id === WE.id)?.name ? `${name} (copy)` : name, look: d.look };
    if (!asCopy) body.id = WE.id;
    const w = await attempt(() => post("/waves", body), asCopy ? "Saved as a new wave theme" : "Wave theme saved");
    if (!w) return;
    await loadWaves(true);
    setWaveTheme(WE.place, w.id);
    Object.assign(WE, { custom: true, id: w.id, assets: [...(w.assets || [])] });
    d.name = w.name;
    drawWaveEditor();
  };
  const remove = async () => {
    if (!window.confirm(`Remove the wave theme “${d.name}”?`)) return;
    const ok = await attempt(() => api(`/waves/${encodeURIComponent(WE.id)}`, { method: "DELETE" }), "Wave theme removed");
    if (ok === undefined) return;
    await loadWaves(true);
    const dd = waveData();
    for (const [p] of WAVE_PLACES) if (dd[p]?.theme === WE.id) dd[p] = { ...dd[p], theme: "hearth" };
    setWaveData(dd);
    closeWaveEditor(true);
  };
  el.replaceChildren(...[
    h("div", { class: "te-head" }, h("b", {}, WE.custom ? "Edit wave theme" : "Customise wave theme"), h("span", { class: "grow" }),
      h("button", { class: "icon-btn sm", title: "Close without saving", "aria-label": "Close without saving", onclick: () => closeWaveEditor(true) }, icon("x"))),
    WE.custom ? null : h("p", { class: "small muted te-note" }, "Bundled wave themes stay as they are: your changes are saved as a new wave theme."),
    h("div", { class: "te-row" }, h("span", { class: "grow" }, "Name"),
      h("input", { class: "rename-input", value: d.name, "aria-label": "Wave theme name", maxlength: 60, oninput: (e) => { d.name = e.target.value; } })),
    h("div", { class: "we-previews" },
      h("span", { class: "small muted" }, "Waveform"), h("canvas", { class: "we-preview", "data-source": "waveform", "aria-hidden": "true" }),
      h("span", { class: "small muted" }, "Live wave"), h("canvas", { class: "we-preview", "data-source": "live", "aria-hidden": "true" })),
    h("p", { class: "small muted te-note" }, "Now Playing and the player bar show your draft while this is open. Colours left on Default follow the UI theme."),
    Object.entries(WAVE_SCHEMA).map(([section, def]) => sec(section, def.label, def.keys.map((k) => row(section, k)))),
    h("div", { class: "te-foot" },
      WE.custom ? h("button", { class: "btn primary small", onclick: () => save(false) }, "Save") : null,
      h("button", { class: `btn ${WE.custom ? "" : "primary "}small`, onclick: () => save(true) }, "Save as copy"),
      h("button", { class: "btn ghost small", onclick: () => closeWaveEditor(true) }, "Cancel"),
      WE.custom ? h("button", { class: "btn ghost small te-delete", onclick: remove }, "Remove") : null),
  ].flat(Infinity).filter((n) => n != null && n !== false));
  el.scrollTop = scroll;
  if (focusLabel) [...el.querySelectorAll("[aria-label]")].find((x) => x.getAttribute("aria-label") === focusLabel)?.focus({ preventScroll: true });
  requestAnimationFrame(drawWaveEditorPreviews);
}

/// The UI theme suggests a wave theme ([wave] theme): offered, not forced.
function waveSuggestion(box) {
  const sug = UI_WAVE.current?.theme, themeId = currentThemeId();
  const choice = waveChoices().find((c) => c.id === sug);
  if (!sug || !choice || WAVE_PLACES.every(([p]) => waveThemeId(p) === sug)) return null;
  const key = `${themeId}:${sug}`;
  try { if (localStorage.getItem("hearth.waveSuggestDismissed") === key) return null; } catch { /* ignore */ }
  const name = findThemeName(themeId);
  const el = h("div", { class: "wave-suggest" },
    icon("wave"),
    h("div", { class: "grow" }, h("b", {}, name || "This theme"), ` suggests the ${choice.name} wave bar.`),
    h("button", { class: "btn primary small", onclick: () => {
      const d = waveData();
      setWaveData({ ...d, now: { ...(d.now || {}), theme: sug }, bar: { ...(d.bar || {}), theme: sug } });
      toast(`Wave bar: ${choice.name}`); el.remove(); if (box?.isConnected) loadThemes(box);
    } }, "Apply"),
    h("button", { class: "btn ghost small", onclick: () => { store.set("hearth.waveSuggestDismissed", key); el.remove(); } }, "No thanks"));
  return el;
}
const findThemeName = (id) => { try { const t = JSON.parse(localStorage.getItem("hearth.theme") || "null"); return t?.id === id ? (THEME_NAMES.get(id) || null) : null; } catch { return null; } };
const THEME_NAMES = new Map();

const WAVE_ROLES = [["played", "Played"], ["played-2", "Second"], ["rest", "Rest"], ["glow", "Glow"]];
const hexOf = (c) => `#${c.slice(0, 3).map((v) => Math.round(v).toString(16).padStart(2, "0")).join("")}`;

/// Colours of a place's wave theme for this profile: each role shows the colour it gets now
/// (theme default) and can be changed or reset; saved per wave theme in the profile.
function waveColorRow(place, box) {
  const id = waveThemeId(place);
  const look = waveLook(place);
  const over = waveOverrides(id);
  const defaults = Wave.resolveColors(look, waveTokens(document.body, false), { uiWave: UI_WAVE.current });
  const set = (role, v) => {
    const d = waveData(), cols = { ...(d.colors || {}) }, mine = { ...(cols[id] || {}) };
    if (v === null) delete mine[role]; else mine[role] = v;
    if (Object.keys(mine).length) cols[id] = mine; else delete cols[id];
    setWaveData({ ...d, colors: cols });
  };
  const roleEl = ([role, label]) => {
    const now = over[role] ? Wave.parseColor(over[role]) || defaults[role === "played-2" ? "played2" : role] : defaults[role === "played-2" ? "played2" : role];
    const input = h("input", { type: "color", value: hexOf(now), "aria-label": `${label} colour (${WAVE_PLACES.find(([p]) => p === place)[1]})` });
    input.addEventListener("change", () => { set(role, input.value); loadThemes(box); });
    return h("label", { class: `wave-color${over[role] ? " set" : ""}`, "data-role": role }, input, h("span", {}, label),
      over[role] ? h("button", { type: "button", class: "icon-btn sm", title: "Back to the theme's colour", "aria-label": `Reset ${label}`, onclick: (e) => { e.preventDefault(); set(role, null); loadThemes(box); } }, icon("x")) : null);
  };
  const op = h("input", { type: "range", min: 0, max: 1, step: 0.05, value: over["rest-opacity"] ?? defaults.restA, "aria-label": `Rest opacity (${WAVE_PLACES.find(([p]) => p === place)[1]})` });
  op.addEventListener("change", () => { set("rest-opacity", +op.value); loadThemes(box); });
  const any = Object.keys(over).length > 0;
  return h("div", { class: "wave-colors", "data-place": place },
    h("span", { class: "small muted" }, "Colours", any ? " (yours)" : " (from the themes)"),
    WAVE_ROLES.map(roleEl),
    h("label", { class: `wave-color${over["rest-opacity"] != null ? " set" : ""}`, "data-role": "rest-opacity" }, op, h("span", {}, "Rest opacity")),
    any ? h("button", { type: "button", class: "btn ghost small", onclick: () => { const d = waveData(), cols = { ...(d.colors || {}) }; delete cols[id]; setWaveData({ ...d, colors: cols }); loadThemes(box); } }, "Reset all") : null);
}

/// A made-up live trace for previews.
const DEMO_TRACE = Float32Array.from({ length: 96 }, (_, i) => 0.55 * Math.sin(i / 4.2) + 0.25 * Math.sin(i / 1.7) * Math.sin(i / 9));

function waveChoice(place, c) {
  const on = (waveData()[place]?.theme || "hearth") === c.id;
  const cv = h("canvas", { class: "wave-preview", "aria-hidden": "true" });
  const btn = h("button", { type: "button", class: `wave-choice${on ? " on" : ""}`, "data-wave": c.id, "aria-pressed": String(on), title: c.name, onclick: () => {
    setWaveTheme(place, c.id);
    for (const b of btn.parentNode.querySelectorAll(".wave-choice")) { const sel = b === btn; b.classList.toggle("on", sel); b.setAttribute("aria-pressed", String(sel)); }
    toast(`${WAVE_PLACES.find(([p]) => p === place)[1]}: ${c.name}`);
  } }, cv, h("span", { class: "wave-choice-name ellipsis" }, c.name));
  requestAnimationFrame(() => {
    const ctx = cv.getContext?.("2d");
    if (!ctx || !cv.isConnected) return;
    const look = Wave.fullLook(c.look);
    const col = Wave.resolveColors(look, waveTokens(document.body, false), { override: waveOverrides(c.id), uiWave: UI_WAVE.current });
    const data = waveSource(place) === "live" ? { source: "live", trace: DEMO_TRACE, gain: 1 } : { source: "waveform", bars: Wave.demoBars };
    Wave.paintWave(ctx, Wave.fitCanvas(cv), data, 0.45, look, col);
  });
  return btn;
}

function iconSection(themes) {
  const theme = findTheme(themes, currentThemeId() || "");
  const themeSet = theme?.look?.icons?.set;
  const names = Object.fromEntries(ICON_SETS);
  const label = (v) => v === "" ? `From the theme (${themeSet === "custom" ? "its own icons" : names[themeSet || "hearth"] || "Hearth"})` : names[v];
  const preview = ["play", "pause", "prev", "next", "shuffle", "repeat", "album", "artist", "search", "radio", "heart", "queue", "gear", "speaker"];
  return [
    h("div", { class: "section-title" }, "Icons"),
    h("p", { class: "muted small", style: { margin: "-6px 0 12px", maxWidth: "720px" } },
      "Hearth's own line icons, bolder or thinner, or Lucide (an open icon set). Some themes bring their own; icons a set doesn't have stay Hearth's."),
    h("div", { class: "seg icon-set", role: "group", "aria-label": "Icon set" }, ICON_SETS.map(([v]) =>
      h("button", { type: "button", class: iconChoice() === v ? "on" : "", "data-set": v, onclick: () => { setIconChoice(v); if (AP.box?.isConnected) loadThemes(AP.box); } }, label(v)))),
    h("div", { class: "icon-preview", "aria-hidden": "true" }, preview.map((n) => icon(n))),
  ];
}

// ---------- layout: what is shown where ----------
// Slots and their items; the server checks the same ids (crate::appearance). A layout stores
// only what differs from the defaults: nav {order, hidden}, "nav.mobile" (up to 5 ids; none =
// all items), player / card / tracks / now (lists of visible items), start (first page).
const NAV_ITEMS = [["albums", "Albums"], ["artists", "Artists"], ["search", "Search"], ["radio", "Radio"], ["inputs", "Inputs"], ["review", "Review"], ["playlists", "Playlists"], ["tags", "Tags"], ["history", "History"], ["queue", "Queue"], ["zones", "Zones"], ["eq", "EQ"], ["settings", "Settings"]];
const LAYOUT_SLOTS = {
  player: { label: "Player bar", help: "Controls next to play/pause and the seek bar.", items: [["cover", "Cover"], ["shuffle", "Shuffle"], ["repeat", "Repeat"], ["signal", "Signal path (format and quality)"], ["zone", "Zone button"], ["volume", "Volume"]] },
  card: { label: "Album cards", help: "The lines under each cover.", items: [["title", "Title"], ["artist", "Artist"], ["year", "Year"], ["tracks", "Number of tracks"], ["length", "Length"]], off: ["tracks", "length"] },
  tracks: { label: "Track lists", help: "Columns of an album's track list.", items: [["num", "Track number"], ["artist", "Artist on every track"], ["quality", "Quality (bit depth / sample rate)"], ["tags", "Tags"], ["dur", "Duration"]], off: ["artist", "quality"] },
  zone: { label: "Zone control", help: "The zone button in the player bar: its parts, its style and width (below).", items: [["icon", "Zone icon"], ["name", "Zone name"], ["chevron", "Arrow to the zone panel"], ["track", "What plays there"], ["pulse", "A pulse while it plays"], ["group", "Group size (+2)"], ["volume", "Its volume"]], off: ["track", "pulse", "group", "volume"] },
  zonepanel: { label: "Zone panel", help: "The panel the zone control opens: what it shows for each zone, and how (below).", items: [["playing", "What plays there"], ["cover", "Album cover instead of the zone icon"], ["volume", "Volume slider"], ["speakers", "Volume per speaker (groups)"], ["actions", "Actions of the selected zone (which ones: below)"], ["all", "\u201cAll zones\u201d link"]], off: ["cover"] },
  now: { label: "Now Playing", help: "Parts of the Now Playing view.", items: [["background", "Artist picture behind it"], ["glow", "Glow around the cover"], ["quality", "Format and quality chips"], ["waveform", "Waveform seek bar"], ["spectrum", "Spectrum"]] },
};
const START_PAGES = [["albums", "Albums"], ["artists", "Artists"], ["search", "Search"], ["radio", "Radio"], ["inputs", "Inputs"], ["playlists", "Playlists"], ["tags", "Tags"], ["history", "History"], ["queue", "Queue"], ["zones", "Zones"], ["now", "Now Playing"]];
const LAYOUT_PRESETS = [
  ["classic", "Classic", "Hearth as it comes.", {}],
  ["minimal", "Minimal", "Fewer controls and links, covers with titles only.",
    { nav: { hidden: ["radio", "inputs", "tags", "eq"] }, "nav.mobile": ["albums", "search", "queue", "zones", "settings"], player: ["cover", "zone", "volume"], card: ["title"], tracks: ["num", "dur"], now: ["background", "glow"], "zone.style": "compact" }],
  ["power", "Power user", "Everything shown, with quality details.",
    { "nav.mobile": ["albums", "search", "queue", "zones", "settings"], card: ["title", "artist", "year", "tracks", "length"], tracks: ["num", "artist", "quality", "tags", "dur"], zone: ["icon", "name", "chevron", "track", "pulse", "group", "volume"] }],
  ["cover-wall", "Cover wall", "Covers without text; the albums are the page.",
    { card: [], "nav.mobile": ["albums", "artists", "search", "queue", "settings"] }],
];
const LAYOUT_KEY = "hearth.layout";
function layoutData() {
  try { const v = JSON.parse(localStorage.getItem(LAYOUT_KEY) || "{}"); return v && typeof v === "object" ? v : {}; } catch { return {}; }
}
function layoutVisible(slot) {
  const d = layoutData()[slot];
  const def = LAYOUT_SLOTS[slot];
  return new Set(Array.isArray(d) ? d : def.items.map(([id]) => id).filter((id) => !(def.off || []).includes(id)));
}
const layoutHas = (slot, id) => layoutVisible(slot).has(id);
function navOrder() {
  const order = (layoutData().nav?.order || []).filter((id) => NAV_ITEMS.some(([k]) => k === id));
  // an order saved before Inputs existed: Inputs goes right after Radio, where it came from
  if (order.includes("radio") && !order.includes("inputs")) order.splice(order.indexOf("radio") + 1, 0, "inputs");
  return [...order, ...NAV_ITEMS.map(([id]) => id).filter((id) => !order.includes(id))];
}
const navHidden = () => {
  const s = new Set((layoutData().nav?.hidden || []).filter((id) => id !== "settings"));
  // pages of built-in plugins switched off in Settings → Plugins
  if (!featureOn("core.radio")) s.add("radio");
  if (!featureOn("core.recording")) s.add("review");
  return s;
};
function startPage() { const s = layoutData().start; return START_PAGES.some(([k]) => k === s) ? s : "albums"; }

/** Apply the layout to the persistent parts (sidebar, phone bar, player); views read it when
 *  they render. */
function applyLayout(rerender = false) {
  const nav = $("#nav");
  if (nav) {
    const hidden = navHidden();
    const links = new Map([...nav.querySelectorAll("a[data-route]")].map((a) => [a.dataset.route, a]));
    for (const id of navOrder()) { const a = links.get(id); if (a) { nav.append(a); a.hidden = hidden.has(id); } }
    const inBar = phoneBar();
    // (Activity, shown only with accounts, isn't part of the layout: on phones it's under More)
    for (const [id, a] of links) a.classList.toggle("nav-extra", !!inBar && !inBar.has(id) && !(id === "activity" && a.hidden));
    // plugin pages' links come after the app's own (on phones: under More)
    syncPluginNav();
    const plugLinks = [...nav.querySelectorAll("a.nav-plugin")];
    for (const a of plugLinks) { nav.append(a); a.classList.toggle("nav-extra", !!inBar); }
    let more = $("#nav-more");
    const extras = inBar ? [...navOrder().filter((id) => !inBar.has(id) && !hidden.has(id)), ...plugLinks] : [];
    if (extras.length && !more) {
      more = h("a", { id: "nav-more", href: "#", class: "nav-more", title: "More", onclick: (e) => { e.preventDefault(); openNavMore(e.currentTarget); } }, icon("list"), h("span", {}, "More"));
    }
    if (more) { if (extras.length) nav.append(more); else more.remove(); }
  }
  const pl = $("#player");
  if (pl) pl.dataset.hide = PLAYER_ITEMS().filter((id) => !layoutHas("player", id)).join(" ");
  renderZoneCtl(); // its parts, style and width are part of the layout
  if (rerender) render();
}
const PLAYER_ITEMS = () => LAYOUT_SLOTS.player.items.map(([id]) => id);
/// The links in a phone's bottom bar: the chosen ones, else the first five once there are more
/// than six (eleven links don't fit a phone); `null`: all of them. The rest go under More.
function phoneBar() {
  const mobile = layoutData()["nav.mobile"];
  if (Array.isArray(mobile) && mobile.length) return new Set(mobile);
  const hidden = navHidden();
  const shown = navOrder().filter((id) => !hidden.has(id));
  return shown.length > 6 ? new Set(shown.slice(0, 5)) : null;
}
/// A nav link this person may use (some need an ability: EQ, Review).
function navAllowed(id) {
  const need = document.querySelector(`#nav a[data-route="${id}"]`)?.dataset.need;
  return !need || can(need);
}
function openNavMore(anchor) {
  const inBar = phoneBar() || new Set();
  const hidden = navHidden();
  popover(anchor, (pop) => {
    pop.append(h("div", { class: "ph" }, "More"),
      ...navOrder().filter((id) => !inBar.has(id) && !hidden.has(id) && navAllowed(id)).map((id) =>
        h("a", { class: "pi", href: `#/${id}`, onclick: () => closePopover() }, icon({ albums: "album", artists: "artist", search: "search", radio: "radio", inputs: "mic", review: "inbox", playlists: "list", tags: "tag", history: "clock", queue: "queue", zones: "speaker", eq: "eq", settings: "gear" }[id]), h("span", { class: "grow" }, NAV_ITEMS.find(([k]) => k === id)[1]))),
      ME.mode === "users" && ME.who ? h("a", { class: "pi", href: "#/activity", onclick: () => closePopover() }, icon("users"), h("span", { class: "grow" }, "Activity")) : null,
      Plugins.navRoutes().map((r) => h("a", { class: "pi", href: r.href, onclick: () => closePopover() }, icon(r.icon), h("span", { class: "grow" }, r.title))));
  });
}

/** Change the layout (saved per browser and to the appearance profile). */
function setLayout(next, fromProfile = false) {
  store.set(LAYOUT_KEY, JSON.stringify(next || {}));
  if (!fromProfile) savePref({ layout: next || null });
  applyLayout(true);
}
function editLayout(fn) {
  const next = structuredClone(layoutData());
  fn(next);
  delete next.preset; // edited by hand
  setLayout(next);
}

/// Settings → Layout → Zone control: style, style on phones, width, only playing zones.
function zoneLayoutOptions(d, draw) {
  const seg = (label, key, items, cur) => h("div", { class: "zl-row" }, h("span", { class: "zl-label" }, label),
    h("div", { class: "seg", role: "group", "aria-label": label, "data-key": key }, items.map(([k, l]) => h("button", { type: "button", class: cur === k ? "on" : "", "data-value": k,
      onclick: () => { editLayout((x) => { if (k === null) delete x[key]; else x[key] = k; }); renderZoneCtl(); draw(); } }, l))));
  const only = h("input", { type: "checkbox", checked: d["zone.playing_only"] === true, "aria-label": "Chips: only zones that are playing" });
  only.addEventListener("change", () => { editLayout((x) => { if (only.checked) x["zone.playing_only"] = true; else delete x["zone.playing_only"]; }); renderZoneCtl(); });
  return h("div", { class: "zone-layout" },
    seg("Style", "zone.style", ZONE_STYLES, d["zone.style"] || "button"),
    seg("On phones", "zone.mobile", [[null, "Same"], ...ZONE_STYLES], d["zone.mobile"] || null),
    seg("Width", "zone.width", ZONE_WIDTHS, d["zone.width"] || "auto"),
    h("label", { class: "zl-row zl-check" }, only, h("span", {}, "Chips: only the zones that are playing (and the selected one)")));
}

/// Settings → Layout → Zone panel: style, order, width, speakers expanded, which actions.
const ZP_STYLES = [["list", "List"], ["tiles", "Tiles"], ["compact", "Compact"]];
const ZP_ACTIONS = [["group", "Group"], ["transfer", "Transfer"], ["save", "Save queue"], ["ungroup", "Ungroup"], ["sleep", "Sleep timer"], ["edit", "Edit"], ["eq", "EQ"]];
/// The actions the panel offers (all unless chosen).
function zpActions() {
  const a = layoutData()["zonepanel.actions"];
  return new Set(Array.isArray(a) ? a.filter((x) => ZP_ACTIONS.some(([k]) => k === x)) : ZP_ACTIONS.map(([k]) => k));
}
function zonePanelOptions(d, draw) {
  const seg = (label, key, items, cur) => h("div", { class: "zl-row" }, h("span", { class: "zl-label" }, label),
    h("div", { class: "seg", role: "group", "aria-label": label, "data-key": key }, items.map(([k, l]) => h("button", { type: "button", class: cur === k ? "on" : "", "data-value": k,
      onclick: () => { editLayout((x) => { x[key] = k; }); draw(); } }, l))));
  const exp = h("input", { type: "checkbox", checked: d["zonepanel.expand"] === true, "aria-label": "Speakers of groups shown at once" });
  exp.addEventListener("change", () => editLayout((x) => { if (exp.checked) x["zonepanel.expand"] = true; else delete x["zonepanel.expand"]; }));
  return h("div", { class: "zone-layout zone-panel-layout" },
    seg("Style", "zonepanel.style", ZP_STYLES, d["zonepanel.style"] || "list"),
    seg("Order", "zonepanel.sort", [["name", "By name"], ["playing", "Playing first"]], d["zonepanel.sort"] || "name"),
    seg("Width", "zonepanel.width", [["normal", "Normal"], ["wide", "Wide"]], d["zonepanel.width"] || "normal"),
    seg("Action buttons", "zonepanel.labels", [["both", "Icon and text"], ["icons", "Icons"], ["text", "Text"]], d["zonepanel.labels"] || "both"),
    h("label", { class: "zl-row zl-check" }, exp, h("span", {}, "Speakers of grouped zones shown at once")),
    h("div", { class: "zl-row" }, h("span", { class: "zl-label" }, "Actions"),
      h("div", { class: "layout-chips", "data-slot": "zonepanel.actions" }, ZP_ACTIONS.map(([k, l]) => {
        const on = zpActions().has(k);
        return h("button", { type: "button", class: `chip-toggle${on ? " on" : ""}`, "data-item": k, "aria-pressed": String(on),
          onclick: () => { editLayout((x) => { const set = zpActions(); set.has(k) ? set.delete(k) : set.add(k); x["zonepanel.actions"] = ZP_ACTIONS.map(([id]) => id).filter((id) => set.has(id)); }); draw(); } }, l);
      }))));
}

function settingsLayout() {
  const box = h("div", { class: "settings-group", id: "layout" });
  const draw = () => {
    const d = layoutData();
    const order = navOrder(), hidden = navHidden();
    const mobile = Array.isArray(d["nav.mobile"]) ? d["nav.mobile"] : [];
    const theme = findTheme(AP.themes || [], currentThemeId() || "");
    const move = (id, dir) => editLayout((l) => {
      const o = navOrder(); const i = o.indexOf(id); const j = i + dir;
      if (j < 0 || j >= o.length) return;
      [o[i], o[j]] = [o[j], o[i]];
      l.nav = { ...(l.nav || {}), order: o };
    });
    const sw = (checked, label, onchange, disabled = false) => {
      const input = h("input", { type: "checkbox", checked, disabled, "aria-label": label, onchange: () => onchange(input.checked) });
      return h("label", { class: "switch" }, input, h("span", { class: "track" }));
    };
    box.replaceChildren(...[
      h("div", { class: "section-title", style: { marginTop: 0 } }, "Layout"),
      h("p", { class: "muted small", style: { margin: "-6px 0 12px", maxWidth: "720px" } },
        "Choose what is shown where. The layout belongs to this browser's appearance profile, so devices on the same profile share it."),
      theme?.layout_preset && d.preset !== theme.layout_preset ? layoutSuggestion(theme, draw) : null,
      h("div", { class: "layout-presets" }, LAYOUT_PRESETS.map(([id, name, help, l]) =>
        h("button", { class: `layout-preset${d.preset === id || (id === "classic" && !Object.keys(d).length) ? " on" : ""}`, "data-preset": id, title: help,
          onclick: () => { setLayout({ ...structuredClone(l), preset: id }); toast(`Layout: ${name}`); draw(); } },
        h("b", {}, name), h("span", { class: "small muted" }, help)))),

      h("div", { class: "section-title" }, "Sidebar"),
      h("div", { class: "device-list layout-list", "data-slot": "nav" }, order.map((id, i) => h("div", { class: "device-row", "data-item": id },
        h("div", { class: "grow" }, NAV_ITEMS.find(([k]) => k === id)[1], id === "settings" ? h("span", { class: "small muted" }, "  · always shown") : null),
        h("button", { class: "icon-btn sm", title: "Move up", "aria-label": `Move ${id} up`, disabled: i === 0, onclick: () => { move(id, -1); draw(); } }, h("svg", { style: { transform: "rotate(180deg)" } }, h("use", { href: "#i-chevron" }))),
        h("button", { class: "icon-btn sm", title: "Move down", "aria-label": `Move ${id} down`, disabled: i === order.length - 1, onclick: () => { move(id, 1); draw(); } }, icon("chevron")),
        sw(!hidden.has(id), `Show ${id}`, (on) => { editLayout((l) => { const hs = new Set(navHidden()); on ? hs.delete(id) : hs.add(id); l.nav = { ...(l.nav || {}), hidden: [...hs] }; }); draw(); }, id === "settings")))),

      h("div", { class: "section-title" }, "Phone bottom bar"),
      h("p", { class: "muted small", style: { margin: "-6px 0 10px" } }, "Up to five links in the bar at the bottom of a phone screen; the rest go under More. None chosen: the first five in the sidebar order (all of them when there are six or fewer)."),
      h("div", { class: "layout-chips", "data-slot": "nav.mobile" }, order.filter((id) => !hidden.has(id)).map((id) =>
        h("button", { class: `chip-toggle${mobile.includes(id) ? " on" : ""}`, "data-item": id, disabled: !mobile.includes(id) && mobile.length >= 5,
          onclick: () => { editLayout((l) => { const m = new Set(mobile); m.has(id) ? m.delete(id) : m.add(id); l["nav.mobile"] = navOrder().filter((x) => m.has(x)); }); draw(); } },
        NAV_ITEMS.find(([k]) => k === id)[1]))),

      Object.entries(LAYOUT_SLOTS).map(([slot, def]) => {
        const vis = layoutVisible(slot);
        return [
          h("div", { class: "section-title" }, def.label),
          h("div", { class: "device-list layout-list", "data-slot": slot },
            def.items.map(([id, label]) => h("div", { class: "device-row", "data-item": id }, h("div", { class: "grow" }, label),
              sw(vis.has(id), `${def.label}: ${label}`, (on) => { editLayout((l) => { const v = layoutVisible(slot); on ? v.add(id) : v.delete(id); l[slot] = def.items.map(([k]) => k).filter((k) => v.has(k)); }); draw(); })))),
          slot === "zone" ? zoneLayoutOptions(d, draw) : null,
          slot === "zonepanel" ? zonePanelOptions(d, draw) : null,
        ];
      }),

      h("div", { class: "section-title" }, "Start page"),
      h("select", { class: "select", "aria-label": "Start page", onchange: (e) => { const v = e.target.value; editLayout((l) => { l.start = v; }); } },
        START_PAGES.map(([id, label]) => h("option", { value: id, selected: id === startPage() }, label))),

      h("div", { style: { marginTop: "22px" } },
        h("button", { class: "btn ghost small", onclick: () => { setLayout({}); toast("Layout reset"); draw(); } }, "Reset to Hearth's layout"))].flat(Infinity).filter((n) => n != null && n !== false));
  };
  if (!AP.themes) themeList().then(draw);
  draw();
  return box;
}

/** "This theme suggests a layout": offered, never forced. */
function layoutSuggestion(theme, after) {
  const preset = LAYOUT_PRESETS.find(([id]) => id === theme.layout_preset);
  if (!preset) return null;
  try { if (localStorage.getItem("hearth.layoutSuggestDismissed") === `${theme.id}:${preset[0]}`) return null; } catch { /* ignore */ }
  const el = h("div", { class: "layout-suggest" },
    icon("info"),
    h("div", { class: "grow" }, h("b", {}, `${theme.base ? `${theme.base} · ` : ""}${theme.name}`), ` suggests the ${preset[1]} layout: ${preset[2].toLowerCase()}`),
    h("button", { class: "btn primary small", onclick: () => { setLayout({ ...structuredClone(preset[3]), preset: preset[0] }); toast(`Layout: ${preset[1]}`); el.remove(); after?.(); } }, "Apply"),
    h("button", { class: "btn ghost small", onclick: () => { store.set("hearth.layoutSuggestDismissed", `${theme.id}:${preset[0]}`); el.remove(); } }, "No thanks"));
  return el;
}


// ---------- theme editor ----------
// Customise any theme (bundled ones are saved as a copy) with a live preview: the draft is
// applied to the real UI without being remembered until it's saved. The server writes the
// file from checked values; only themes made here ("custom-…") can be changed or removed.
const LOOK_SCHEMA = {
  shape: { label: "Shape and text", keys: [
    ["radius", "Corner radius (cards, panels)", { min: 0, max: 28, step: 1, unit: "px", def: 10 }],
    ["radius-small", "Corner radius (buttons)", { min: 0, max: 16, step: 1, unit: "px", def: 6 }],
    ["pills", "Pill buttons", ["round", "match"]],
    ["density", "Spacing", ["compact", "comfortable", "spacious"]],
    ["font", "Font", ["system", "rounded", "serif", "mono", "condensed", "file"]],
    ["heading-font", "Heading font", ["system", "rounded", "serif", "mono", "condensed", "file"]],
    ["font-fallback", "Fallback font", ["system", "rounded", "serif", "mono", "condensed"]],
    ["font-scale", "Text size", { min: 0.85, max: 1.25, step: 0.01, unit: "×", def: 1 }]] },
  surface: { label: "Panels", keys: [
    ["style", "Style", ["solid", "glass", "outline", "soft"]],
    ["blur", "Glass blur", { min: 0, max: 40, step: 1, unit: "px", def: 18 }],
    ["opacity", "Panel opacity", { min: 0.2, max: 1, step: 0.01, unit: "", def: 0.62 }],
    ["border", "Borders", ["none", "subtle", "strong"]],
    ["shadow", "Shadows", ["none", "soft", "deep", "glow"]],
    ["noise", "Film grain", { min: 0, max: 0.15, step: 0.01, unit: "", def: 0 }]] },
  background: { label: "Background", keys: [
    ["style", "Style", ["plain", "gradient", "ambient", "image"]],
    ["angle", "Gradient angle", { min: 0, max: 360, step: 5, unit: "°", def: 135 }],
    ["image", "Wallpaper", ["wallpaper.webp", "wallpaper.jpg", "wallpaper.png", "wallpaper.avif"]],
    ["dim", "Dim", { min: 0, max: 0.9, step: 0.01, unit: "", def: 0.35 }]] },
  cards: { label: "Album cards", keys: [
    ["style", "Style", ["plain", "glass", "floating", "wall", "vinyl", "spotlight"]],
    ["title", "Title", ["below", "overlay", "hover", "hidden"]],
    ["hover", "Hover effect", ["none", "lift", "zoom", "tilt", "glow"]],
    ["size", "Size", ["small", "medium", "large"]],
    ["cover-radius", "Cover corners", { min: 0, max: 50, step: 1, unit: "px", def: 6 }],
    ["reflection", "Reflection (floating)", "bool"],
    ["header", "Album page header", ["classic", "hero", "centred"]]] },
  icons: { label: "Icons", keys: [["set", "Icon set", ["hearth", "hearth-bold", "hearth-thin", "lucide", "custom"]]] },
  motion: { label: "Page changes", keys: [
    ["page", "Animation", ["none", "fade", "slide", "rise", "zoom"]],
    ["speed", "Duration", { min: 100, max: 800, step: 10, unit: "ms", def: 260 }]] },
};
const COLOR_TOKENS = [
  ["bg", "Background", true], ["bg-raised", "Cards and player", true], ["bg-sunk", "Sidebar"], ["bg-hover", "Hover"], ["line", "Lines"],
  ["text", "Text", true], ["text-2", "Secondary text"], ["text-3", "Hints"], ["accent", "Accent", true], ["accent-2", "Second accent"],
  ["accent-ink", "Text on accent"], ["accent-soft", "Accent tint"], ["danger", "Errors"], ["ok", "Success"],
  ["sp-lossless", "Signal path: lossless"], ["sp-enhanced", "Signal path: enhanced"], ["sp-high", "Signal path: high"], ["sp-low", "Signal path: low"],
];
const ED = { open: false, el: null };

function themeToolbar(live) {
  const importer = h("input", { type: "file", accept: ".toml,text/plain", hidden: true, onchange: async () => {
    const f = importer.files[0];
    if (!f) return;
    const t = await attempt(async () => api("/themes/import", { method: "POST", body: await f.text(), headers: { "content-type": "text/plain" } }), "Theme imported");
    if (t) { AP.themes = null; applyTheme(t); savePref({ theme: t.id }); if (AP.box?.isConnected) loadThemes(AP.box); }
  } });
  const baseId = live ? String(live.id).split(":")[0] : null;
  return h("div", { class: "theme-toolbar" },
    h("button", { class: "btn small", onclick: () => openThemeEditor(live) }, icon("pencil"), live?.custom ? "Edit theme" : "Customise"),
    h("button", { class: "btn ghost small", onclick: () => importer.click() }, icon("plus"), "Import .toml"),
    baseId ? h("a", { class: "btn ghost small", href: `/api/themes/${encodeURIComponent(baseId)}/export`, download: `${baseId}.toml` }, "Export") : null,
    importer);
}

/** Hearth's own palette (the "System" look), read from the stylesheet. */
function systemColors() {
  const cs = getComputedStyle(document.documentElement);
  const out = {};
  for (const [k] of COLOR_TOKENS) { const v = cs.getPropertyValue(`--${k}`).trim(); if (v) out[k] = v; }
  return out;
}

function openThemeEditor(source) {
  closeThemeEditor(false);
  const orig = currentThemeId();
  const src = source || { id: null, name: "Hearth", variant: document.documentElement.dataset.theme || (window.matchMedia?.("(prefers-color-scheme: light)").matches ? "light" : "dark"), colors: systemColors(), look: {}, assets: [] };
  const custom = !!src.custom && !String(src.id).includes(":");
  Object.assign(ED, {
    open: true, orig, custom,
    id: custom ? src.id : null,
    from: src.id || null,
    assets: [...(src.assets || [])],
    previewId: custom ? src.id : (src.id ? String(src.id).split(":")[0] : "custom-draft"),
    draft: {
      name: custom ? src.name : `${src.base ? `${src.base} ${src.name}` : src.name}`,
      variant: src.variant || "dark",
      colors: { ...(src.colors || {}) },
      look: structuredClone(src.look || {}),
      layout_preset: src.layout_preset || null,
      wave: src.wave || {},
    },
  });
  ED.el = h("aside", { class: "theme-editor", role: "dialog", "aria-label": "Theme editor" });
  document.body.append(ED.el);
  document.documentElement.classList.add("editing-theme");
  drawThemeEditor();
  previewDraft();
}

function closeThemeEditor(restore = true) {
  if (!ED.open) return;
  ED.open = false;
  ED.el?.remove();
  document.documentElement.classList.remove("editing-theme");
  if (restore) {
    const t = ED.orig ? findTheme(AP.themes || [], ED.orig) : null;
    if (t || !ED.orig) applyTheme(t);
  }
  if (AP.box?.isConnected) loadThemes(AP.box);
}

function draftTheme() {
  const d = ED.draft;
  return { id: ED.previewId, name: d.name, variant: d.variant, colors: { ...d.colors }, look: d.look, assets: ED.assets };
}
function previewDraft() {
  applyTheme(draftTheme(), false);
  const c = ED.el?.querySelector(".te-contrast");
  if (c) c.replaceWith(contrastReport());
}

/** A CSS colour as #rrggbb for <input type=color> (null when it can't be resolved). */
function toHex(css) {
  const probe = h("span", { style: { color: css, display: "none" } });
  document.body.append(probe);
  const rgb = parseColor(getComputedStyle(probe).color);
  probe.remove();
  return rgb ? `#${rgb.slice(0, 3).map((x) => Math.round(x).toString(16).padStart(2, "0")).join("")}` : null;
}
/** "rgb(…)", "rgba(…)" or "color(srgb …)" → [r, g, b, a] in 0..255. */
function parseColor(s) {
  let m = /rgba?\(\s*([\d.]+)[ ,]+([\d.]+)[ ,]+([\d.]+)(?:[ ,/]+([\d.]+))?/.exec(s || "");
  if (m) return [+m[1], +m[2], +m[3], m[4] === undefined ? 1 : +m[4]];
  m = /color\(srgb\s+([\d.]+)\s+([\d.]+)\s+([\d.]+)(?:\s*\/\s*([\d.]+))?/.exec(s || "");
  if (m) return [m[1] * 255, m[2] * 255, m[3] * 255, m[4] === undefined ? 1 : +m[4]];
  return null;
}
/** The colour a token resolves to right now (the preview is applied), as [r, g, b]. */
function tokenRgb(token) {
  const probe = h("span", { style: { color: `var(--${token})`, display: "none" } });
  document.body.append(probe);
  const c = parseColor(getComputedStyle(probe).color);
  probe.remove();
  return c;
}
function contrast(a, b) {
  if (!a || !b) return null;
  const lum = ([r, g, bl]) => {
    const f = (v) => { v /= 255; return v <= 0.03928 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4; };
    return 0.2126 * f(r) + 0.7152 * f(g) + 0.0722 * f(bl);
  };
  const [x, y] = [lum(a), lum(b)].sort((p, q) => q - p);
  return (x + 0.05) / (y + 0.05);
}
const CONTRAST_PAIRS = [["text", "bg", 4.5, "Text on the background"], ["text", "bg-raised", 4.5, "Text on cards and the player"], ["text-2", "bg", 4.5, "Secondary text"],
  ["text-3", "bg", 3, "Hints"], ["accent-ink", "accent", 4.5, "Text on accent buttons"], ["accent", "bg", 3, "Accent against the background"]];
function contrastReport() {
  const rows = CONTRAST_PAIRS.map(([fg, bg, min, label]) => {
    const r = contrast(tokenRgb(fg), tokenRgb(bg));
    return { label, r, ok: r == null || r >= min, min };
  });
  const bad = rows.filter((x) => !x.ok).length;
  return h("div", { class: "te-contrast", "data-warnings": bad },
    h("div", { class: `te-contrast-head ${bad ? "warn" : "ok"}` }, bad ? `${bad} contrast warning${bad > 1 ? "s" : ""}` : "Contrast OK (WCAG AA)"),
    rows.map((x) => h("div", { class: `te-contrast-row${x.ok ? "" : " warn"}` }, h("span", { class: "grow" }, x.label),
      h("b", {}, x.r == null ? "?" : `${x.r.toFixed(1)}:1`), h("span", { class: "small muted" }, ` (min ${x.min})`))));
}

function drawThemeEditor() {
  const d = ED.draft;
  const el = ED.el;
  // A redraw keeps what the user had: open groups, scroll position and the focused control.
  const scroll = el.scrollTop;
  const focusLabel = el.contains(document.activeElement) ? document.activeElement.getAttribute("aria-label") : null;
  ED.openSecs = ED.openSecs || new Set(["colours"]);
  const sec = (id, summary, ...body) => {
    const det = h("details", { class: "te-sec", "data-section": id, open: ED.openSecs.has(id) }, h("summary", {}, summary), ...body);
    det.addEventListener("toggle", () => { if (det.open) ED.openSecs.add(id); else ED.openSecs.delete(id); });
    return det;
  };
  const set = (fn) => { fn(); previewDraft(); };
  const nameInput = h("input", { class: "rename-input", value: d.name, "aria-label": "Theme name", maxlength: 60, oninput: (e) => { d.name = e.target.value; } });

  const colorRow = ([k, label, required]) => {
    const has = d.colors[k] != null && d.colors[k] !== "";
    const text = h("input", { class: "te-text", value: has ? d.colors[k] : "", placeholder: has ? "" : "auto", "aria-label": `${label} colour value`,
      onchange: (e) => set(() => { const v = e.target.value.trim(); if (v) d.colors[k] = v; else if (!required) delete d.colors[k]; drawThemeEditor(); }) });
    const pick = h("input", { type: "color", value: (has && toHex(d.colors[k])) || toHex(`var(--${k})`) || "#000000", "aria-label": `${label} colour`,
      oninput: (e) => set(() => { d.colors[k] = e.target.value; text.value = e.target.value; text.placeholder = ""; }) });
    return h("div", { class: "te-row", "data-token": k }, h("span", { class: "grow" }, label, required ? null : h("span", { class: "small muted" }, has ? "" : " · auto")),
      pick, text,
      !required && has ? h("button", { class: "icon-btn sm", title: "Back to automatic", "aria-label": `${label}: automatic`, onclick: () => set(() => { delete d.colors[k]; drawThemeEditor(); }) }, icon("x")) : null);
  };

  const lookRow = (section, [key, label, spec]) => {
    const aria = `${LOOK_SCHEMA[section].label}: ${label}`;
    const cur = d.look[section]?.[key];
    const put = (v) => set(() => {
      d.look[section] = { ...(d.look[section] || {}) };
      if (v === undefined) delete d.look[section][key]; else d.look[section][key] = v;
      if (!Object.keys(d.look[section]).length) delete d.look[section];
    });
    let control;
    if (Array.isArray(spec)) {
      let options = spec;
      if (key === "image") options = spec.filter((o) => ED.assets.includes(o));
      if (key === "font" || key === "heading-font") options = spec.filter((o) => o !== "file" || ED.assets.includes("font.woff2"));
      if (section === "icons") options = spec.filter((o) => o !== "custom" || ED.assets.includes("icons.svg"));
      control = h("select", { class: "select", "aria-label": aria, onchange: (e) => { put(e.target.value || undefined); drawThemeEditor(); } },
        h("option", { value: "", selected: cur == null }, "Default"), options.map((o) => h("option", { value: o, selected: cur === o }, o === "file" ? "the theme's font" : o === "custom" ? "the theme's own" : o)));
    } else if (spec === "bool") {
      control = h("select", { class: "select", "aria-label": aria, onchange: (e) => { put(e.target.value === "" ? undefined : e.target.value === "yes"); } },
        h("option", { value: "", selected: cur == null }, "Default"), h("option", { value: "yes", selected: cur === true }, "yes"), h("option", { value: "no", selected: cur === false }, "no"));
    } else {
      const out = h("span", { class: "te-val" }, cur == null ? "default" : `${cur}${spec.unit}`);
      control = h("span", { class: "te-range" },
        h("input", { type: "range", min: spec.min, max: spec.max, step: spec.step, value: cur ?? spec.def, "aria-label": aria, class: cur == null ? "unset" : "",
          oninput: (e) => { const v = +e.target.value; out.textContent = `${v}${spec.unit}`; e.target.classList.remove("unset"); put(v); } }),
        out,
        cur != null ? h("button", { class: "icon-btn sm", title: "Default", "aria-label": `${aria}: default`, onclick: () => { put(undefined); drawThemeEditor(); } }, icon("x")) : null);
    }
    return h("div", { class: "te-row", "data-look": `${section}.${key}` }, h("span", { class: "grow" }, label), control);
  };

  const wallpaper = h("input", { type: "file", accept: "image/webp,image/jpeg,image/png,image/avif", hidden: true, onchange: async () => {
    const f = wallpaper.files[0];
    if (!f || !ED.id) return;
    const t = await attempt(async () => {
      const r = await fetch(`/api/themes/${encodeURIComponent(ED.id)}/wallpaper`, { method: "PUT", body: f, headers: { "content-type": f.type } });
      if (!r.ok) throw new Error((await r.json().catch(() => ({}))).error || r.statusText);
      return r.json();
    }, "Wallpaper added");
    if (t) { ED.assets = [...(t.assets || [])]; d.look.background = { ...(d.look.background || {}), ...t.look.background }; AP.themes = null; previewDraft(); drawThemeEditor(); }
  } });

  const save = async (asCopy) => {
    const body = { ...d, name: d.name.trim() || "My theme", layout_preset: d.layout_preset || undefined };
    if (asCopy) { body.from = ED.from || undefined; if (ED.custom && body.name === findTheme(AP.themes || [], ED.id)?.name) body.name = `${body.name} (copy)`; }
    else body.id = ED.id;
    const t = await attempt(() => post("/themes", body), asCopy ? "Saved as a new theme" : "Theme saved");
    if (!t) return;
    AP.themes = null;
    await themeList(true);
    applyTheme(t);
    savePref({ theme: t.id });
    Object.assign(ED, { custom: true, id: t.id, from: t.id, previewId: t.id, orig: t.id, assets: [...(t.assets || [])] });
    d.name = t.name;
    drawThemeEditor();
  };
  const remove = async () => {
    if (!window.confirm(`Remove the theme “${d.name}”?`)) return;
    const ok = await attempt(() => api(`/themes/${encodeURIComponent(ED.id)}`, { method: "DELETE" }), "Theme removed");
    if (ok === undefined) return;
    AP.themes = null;
    ED.orig = null;
    closeThemeEditor(true);
    savePref({ theme: null });
  };

  el.replaceChildren(...[
    h("div", { class: "te-head" }, h("b", {}, ED.custom ? "Edit theme" : "Customise"), h("span", { class: "grow" }),
      h("button", { class: "icon-btn sm", title: "Close without saving", "aria-label": "Close without saving", onclick: () => closeThemeEditor(true) }, icon("x"))),
    ED.custom ? null : h("p", { class: "small muted te-note" }, "Bundled themes stay as they are: your changes are saved as a new theme."),
    h("div", { class: "te-row" }, h("span", { class: "grow" }, "Name"), nameInput),
    h("div", { class: "te-row" }, h("span", { class: "grow" }, "Light or dark"),
      h("div", { class: "seg", role: "group", "aria-label": "Light or dark" }, [["dark", "Dark"], ["light", "Light"]].map(([v, l]) =>
        h("button", { type: "button", class: d.variant === v ? "on" : "", onclick: () => set(() => { d.variant = v; drawThemeEditor(); }) }, l)))),
    contrastReport(),
    sec("colours", "Colours", COLOR_TOKENS.map(colorRow)),
    Object.entries(LOOK_SCHEMA).map(([section, def]) => sec(section, def.label,
      def.keys.map((k) => lookRow(section, k)),
      section === "background" ? h("div", { class: "te-row" }, h("span", { class: "grow small muted" }, ED.id ? "Your own wallpaper (WebP, JPEG, PNG or AVIF, up to 8 MB)" : "Save the theme first to add your own wallpaper."),
        ED.id ? h("button", { class: "btn ghost small", onclick: () => wallpaper.click() }, "Upload…") : null, wallpaper) : null,
      section === "motion" ? h("div", { class: "te-row" }, h("span", { class: "grow small muted" }, "Plays when you open another page; the back way slides the other way."),
        h("button", { class: "btn ghost small", onclick: () => pageDemo("fwd") }, "Try it"), h("button", { class: "btn ghost small", onclick: () => pageDemo("back") }, "Back")) : null)),
    sec("layout", "Suggested layout",
      h("div", { class: "te-row" }, h("span", { class: "grow" }, "Offer this layout with the theme"),
        h("select", { class: "select", "aria-label": "Suggested layout", onchange: (e) => { d.layout_preset = e.target.value || null; } },
          h("option", { value: "", selected: !d.layout_preset }, "None"), LAYOUT_PRESETS.map(([id, name]) => h("option", { value: id, selected: d.layout_preset === id }, name))))),
    h("div", { class: "te-foot" },
      ED.custom ? h("button", { class: "btn primary small", onclick: () => save(false) }, "Save") : null,
      h("button", { class: `btn ${ED.custom ? "" : "primary "}small`, onclick: () => save(true) }, "Save as copy"),
      h("button", { class: "btn ghost small", onclick: () => closeThemeEditor(true) }, "Cancel"),
      ED.custom ? h("button", { class: "btn ghost small te-delete", onclick: remove }, "Remove") : null),
  ].flat(Infinity).filter((n) => n != null && n !== false));
  el.scrollTop = scroll;
  if (focusLabel) [...el.querySelectorAll("[aria-label]")].find((x) => x.getAttribute("aria-label") === focusLabel)?.focus({ preventScroll: true });
}

// ---------- appearance profiles ----------
// A browser follows one profile on the server (theme, seek bar style, cover size), or none
// ("local": only this browser). Choices made here are saved to the profile; changes from other
// devices arrive as "appearance_changed" events and are applied right away.
const PROFILE_KEY = "hearth.profile";
const AP = { list: [], themes: null, box: null, ready: false };
const profileId = () => store.get(PROFILE_KEY, "default");
const currentProfile = () => AP.list.find((p) => p.id === profileId()) || null;

async function themeList(force = false) {
  if (!AP.themes || force) {
    try { AP.themes = await api("/themes"); } catch { AP.themes = AP.themes || []; }
  }
  return AP.themes;
}
function findTheme(themes, id) {
  for (const t of themes) {
    if (t.id === id) return t;
    const v = (t.variants || []).find((x) => x.id === id);
    if (v) return { ...v, base: t.name, author: t.author, assets: t.assets };
  }
  return null;
}

/** Save choices to this browser's profile (nothing when it follows none). */
/// Saves go to the server one after the other, in the order they were made: sent at once,
/// quick changes could arrive out of order, and an earlier save would overwrite a later one.
/// Changes made while a save is on its way are combined and sent together right after it.
let prefInFlight = null, prefNext = null;
function savePref(patch) {
  const id = profileId();
  if (id === "local" || !AP.ready) return Promise.resolve();
  if (prefNext && prefNext.id === id) { Object.assign(prefNext.patch, patch); return prefNext.done; }
  const send = async (pid, data) => {
    let p = null;
    try {
      p = await api(`/appearance/profiles/${encodeURIComponent(pid)}`, { method: "PUT", body: { data } });
      upsertProfile(p);
    } catch (e) { toast(`Couldn't save to the profile: ${e.message}`, true); }
    return p;
  };
  const after = async (p) => {
    if (prefNext) {
      const next = prefNext;
      prefNext = null;
      return send(next.id, next.patch).then(after);
    }
    prefInFlight = null;
    // the last save of a run comes back with the profile as the server has it, including what
    // another device changed meanwhile (whose announcement may now look older): follow it
    if (p && p.id === profileId()) applyProfileData(p.data);
    return p;
  };
  if (!prefInFlight) {
    prefInFlight = send(id, { ...patch }).then(after);
    return prefInFlight;
  }
  prefNext = { id, patch: { ...patch } };
  prefNext.done = prefInFlight;
  return prefInFlight;
}
/// The newest state of each profile seen (its updated_at): several quick changes here are saved
/// one after the other, and the server announces each; a late announcement of an earlier save
/// must not undo a later change.
const profileSeen = new Map();
function upsertProfile(p) {
  const i = AP.list.findIndex((x) => x.id === p.id);
  if (i >= 0) AP.list[i] = p; else AP.list.push(p);
  if (p.updated_at) profileSeen.set(p.id, Math.max(profileSeen.get(p.id) || 0, p.updated_at));
}

/** Apply a profile's choices here (keys it doesn't have are left as they are). */
async function applyProfileData(data = {}) {
  let changed = false;
  if ("theme" in data && data.theme !== currentThemeId()) {
    if (data.theme === null) { applyTheme(null); changed = true; }
    else {
      let t = findTheme(await themeList(), data.theme);
      if (!t) t = findTheme(await themeList(true), data.theme); // a theme added since
      if (t) { applyTheme(t); changed = true; } // a removed theme: keep the current look
    }
  }
  // The wave bar per place; a profile from before places only has the one style.
  const wave = data.wave && typeof data.wave === "object" ? data.wave
    : legacySource(data.seek_style) ? { now: { source: legacySource(data.seek_style) }, bar: { source: legacySource(data.seek_style) } } : null;
  const same = (p) => (validSource(wave[p]?.source) || "waveform") === waveSource(p) && (wave[p]?.theme || "hearth") === (waveData()[p]?.theme || "hearth");
  if (wave && (!WAVE_PLACES.every(([p]) => same(p)) || JSON.stringify(wave.colors || {}) !== JSON.stringify(waveData().colors || {}))) { setWaveData(wave, true); changed = true; }
  if (typeof data.icon_set === "string" && data.icon_set !== iconChoice()) { setIconChoice(data.icon_set, true); changed = true; }
  if ("layout" in data && JSON.stringify(data.layout || {}) !== JSON.stringify(layoutData())) {
    setLayout(data.layout || {}, true);
    const lb = $("#layout");
    if (lb?.isConnected) lb.replaceWith(settingsLayout());
  }
  if (typeof data.np_colors === "string" && data.np_colors !== npColors()) { setNpColors(data.np_colors, true); changed = true; }
  if (typeof data.np_display === "string" && data.np_display !== npDisplay()) { setNpDisplay(data.np_display, true); changed = true; }
  if (typeof data.np_side === "string" && data.np_side !== npSide()) { setNpSide(data.np_side, true); changed = true; }
  if (typeof data.np_spectrum === "string" && data.np_spectrum !== npSpectrum()) { setNpSpectrum(data.np_spectrum, true); changed = true; }
  if (typeof data.np_background === "string" && data.np_background !== store.get("hearth.npBackground", "cover")) { setNpBackground(data.np_background, true); changed = true; }
  if (typeof data.np_next === "number" && data.np_next !== npNextCount()) { setNpNext(data.np_next, true); changed = true; }
  if (data.vu && typeof data.vu === "object" && JSON.stringify(Vu.settings(data.vu)) !== JSON.stringify(vuSettings())) { setVuSettings(data.vu, true); changed = true; }
  if (typeof data.grid_size === "string" && data.grid_size !== gridSize()) {
    store.set("hearth.gridSize", data.grid_size);
    applyGridSize(data.grid_size);
    for (const b of document.querySelectorAll(".seg.grid-size button")) b.classList.toggle("on", (GRID_SIZES.find(([, l]) => l === b.textContent)?.[0] ?? null) === data.grid_size);
    changed = true;
  }
  if (changed && AP.box?.isConnected) loadThemes(AP.box);
}

/** What this browser has chosen itself (used to fill a profile that has nothing yet). */
function localPrefs() {
  const out = {};
  try {
    if (localStorage.getItem(THEME_KEY) !== null) out.theme = currentThemeId();
    if (waveChosen()) out.wave = waveForProfile();
    if (localStorage.getItem("hearth.gridSize") !== null) out.grid_size = gridSize();
    if (localStorage.getItem("hearth.npColors") !== null) out.np_colors = npColors();
    if (localStorage.getItem("hearth.npDisplay") !== null) out.np_display = npDisplay();
    if (localStorage.getItem("hearth.npSide") !== null) out.np_side = npSide();
    if (localStorage.getItem("hearth.npSpectrum") !== null) out.np_spectrum = npSpectrum();
    if (localStorage.getItem("hearth.npBackground") !== null) out.np_background = store.get("hearth.npBackground", "cover");
    if (localStorage.getItem("hearth.npNext") !== null) out.np_next = npNextCount();
    if (localStorage.getItem("hearth.vu") !== null) out.vu = vuSettings();
    if (localStorage.getItem(ICON_KEY) !== null) out.icon_set = iconChoice();
    if (localStorage.getItem(LAYOUT_KEY) !== null) out.layout = layoutData();
  } catch { /* storage unavailable */ }
  return out;
}

/** Load the profiles and follow this browser's one. A profile without a choice yet takes
 *  this browser's, so nobody's look changes when profiles first appear. */
async function initProfiles() {
  try { AP.list = await api("/appearance/profiles"); } catch { return; }
  AP.ready = true;
  if (profileId() !== "local" && !currentProfile()) store.set(PROFILE_KEY, "default");
  await followProfile();
}
async function followProfile() {
  const p = currentProfile();
  if (!p) { if (AP.box?.isConnected) loadThemes(AP.box); return; }
  const seed = Object.fromEntries(Object.entries(localPrefs()).filter(([k]) => !(k in p.data)));
  if (Object.keys(seed).length) await savePref(seed);
  await applyProfileData(currentProfile().data);
}
function onProfileEvent(m) {
  if (m.type === "appearance_changed") {
    if (m.profile.updated_at && m.profile.updated_at < (profileSeen.get(m.profile.id) || 0)) return; // older than what is known
    upsertProfile(m.profile);
    if (m.profile.id === profileId()) applyProfileData(m.profile.data);
    else if (AP.box?.isConnected) loadThemes(AP.box);
  } else if (m.type === "appearance_removed") {
    AP.list = AP.list.filter((p) => p.id !== m.id);
    if (m.id === profileId()) {
      store.set(PROFILE_KEY, "default");
      toast("This browser's appearance profile was removed: back to Default");
      followProfile();
    } else if (AP.box?.isConnected) loadThemes(AP.box);
  }
}

async function switchProfile(id) {
  store.set(PROFILE_KEY, id);
  if (meUser() && !KIOSK) { ME.prefs = { ...(ME.prefs || {}), profile: id }; api("/me/prefs", { method: "PUT", body: { profile: id } }).catch(() => {}); }
  if (id === "local") { if (AP.box?.isConnected) loadThemes(AP.box); return; }
  await followProfile();
  toast(`Appearance profile: ${currentProfile()?.name || id}`);
}

function profileSection() {
  const id = profileId();
  const sel = h("select", { class: "select", "aria-label": "Appearance profile", onchange: () => switchProfile(sel.value) },
    AP.list.map((p) => h("option", { value: p.id, selected: p.id === id }, p.name)),
    h("option", { value: "local", selected: id === "local" }, "Only this browser"));
  const p = currentProfile();
  const create = async () => {
    const name = window.prompt("Name of the new profile (e.g. Phone, Kitchen tablet)");
    if (!name?.trim()) return;
    const np = await attempt(() => post("/appearance/profiles", p ? { name: name.trim(), from: p.id } : { name: name.trim() }));
    if (!np) return;
    upsertProfile(np);
    store.set(PROFILE_KEY, np.id);
    if (!p) await savePref({ theme: currentThemeId(), wave: waveForProfile(), grid_size: gridSize(), np_colors: npColors(), np_display: npDisplay(), vu: vuSettings(), icon_set: iconChoice(), layout: layoutData() }); // from "only this browser"
    if (AP.box?.isConnected) loadThemes(AP.box);
    toast(`Appearance profile: ${np.name}`);
  };
  const rename = async () => {
    const name = window.prompt("New name", p.name);
    if (!name?.trim() || name.trim() === p.name) return;
    const r = await attempt(() => api(`/appearance/profiles/${encodeURIComponent(p.id)}`, { method: "PUT", body: { name: name.trim() } }));
    if (r) { upsertProfile(r); if (AP.box?.isConnected) loadThemes(AP.box); }
  };
  const remove = async () => {
    if (!window.confirm(`Remove the profile “${p.name}”? Devices using it switch to Default.`)) return;
    const r = await attempt(() => api(`/appearance/profiles/${encodeURIComponent(p.id)}`, { method: "DELETE" }), "Profile removed");
    if (r === undefined) return;
    AP.list = AP.list.filter((x) => x.id !== p.id);
    await switchProfile("default");
  };
  const others = p ? AP.list.length > 1 : false;
  return h("div", { class: "profile-section" },
    h("div", { class: "section-title", style: { marginTop: 0 } }, "Appearance profile"),
    h("p", { class: "muted small", style: { margin: "-6px 0 12px", maxWidth: "720px" } },
      "Devices on the same profile share the theme, the icons, the layout, the wave bar (sources, wave themes, colours) and the cover size, and changes show up on all of them right away. Make one per kind of device (say Desktop and Phone), or choose “Only this browser” to keep this browser's look to itself."),
    h("div", { class: "profile-row" }, sel,
      h("button", { class: "btn ghost small", onclick: create }, icon("plus"), "New profile"),
      p ? h("button", { class: "btn ghost small", onclick: rename }, "Rename") : null,
      p && p.id !== "default" ? h("button", { class: "btn ghost small", onclick: remove }, "Remove") : null,
      others ? h("span", { class: "small muted" }, `${AP.list.length} profiles`) : null),
    AP.ready ? null : h("p", { class: "small muted" }, "Profiles are unavailable while the server can't be reached; changes stay in this browser."));
}

// ---------- Sonos stereo pairs ----------
async function loadHousehold(box) {
  let hh;
  try {
    hh = await api("/sonos/household");
  } catch {
    box.remove(); // no Sonos (or discovery disabled)
    return;
  }
  const byUuid = new Map(hh.players.map((p) => [p.uuid, p]));
  const pairedUuids = new Set(hh.pairs.flatMap((p) => [p.left, p.right]));
  const eligible = hh.players.filter((p) => p.visible && p.output_id && !pairedUuids.has(p.uuid));
  const models = new Map();
  for (const p of eligible) models.set(p.model, (models.get(p.model) || 0) + 1);
  const canPair = [...models.values()].some((n) => n >= 2);

  const rows = hh.pairs.flatMap((pr) => {
    const l = byUuid.get(pr.left), r = byUuid.get(pr.right);
    return [h("div", { class: "device-row" },
      icon("speaker"),
      h("div", { class: "dbody" },
        h("div", { class: "dname ellipsis" }, pr.name),
        h("div", { class: "dmeta ellipsis" }, `Left: ${l?.name || pr.left} · Right: ${r ? (r.visible ? r.name : "paired speaker") : pr.right}${l?.model ? " · " + l.model : ""}`)),
      pr.output_id
        ? h("button", { class: "btn ghost small", onclick: () => {
          if (!window.confirm(`Separate the stereo pair “${pr.name}” into two speakers?`)) return;
          attempt(() => post("/sonos/separate", { output: pr.output_id }), "Separating… the second speaker reappears in a few seconds")
            .then(() => setTimeout(() => loadHousehold(box), 2500));
        } }, icon("unlink"), "Separate")
        : null), pr.output_id && pr.levels ? pairLevels(pr, l, r) : null].filter(Boolean);
  });

  box.replaceChildren(...[
    h("div", { class: "section-title", style: { marginTop: 0 } }, "Sonos stereo pairs"),
    h("p", { class: "muted small", style: { margin: "-6px 0 10px" } },
      "Two identical Sonos speakers can be bonded into one stereo room: one plays the left channel, the other the right. Sonos does the channel split and keeps both in sync."),
    rows.length ? h("div", { class: "device-list", style: { marginBottom: "10px" } }, rows) : null,
    h("button", {
      class: "btn small", disabled: !canPair,
      title: canPair ? "" : "Needs two unpaired speakers of the same model",
      onclick: (e) => pairPicker(e.currentTarget, eligible, () => setTimeout(() => loadHousehold(box), 2500)),
    }, icon("link"), "Create stereo pair"),
    !canPair ? h("span", { class: "muted small", style: { marginLeft: "10px" } }, "Needs two unpaired speakers of the same model.") : null,
  ].filter(Boolean));
}

/// How loud each speaker of a stereo pair plays, under the pair's volume (Sonos' channel
/// volumes: 100 = fully). Turn the nearer or louder one down; the pair's volume stays as it is.
function pairLevels(pr, l, r) {
  const lv = { ...pr.levels };
  const box = h("div", { class: "pair-levels", "data-pair": pr.output_id });
  const save = async () => {
    const got = await attempt(() => api("/sonos/pair/levels", { method: "PUT", body: { output: pr.output_id, left: lv.left, right: lv.right } }), null);
    if (got) { lv.left = got.left; lv.right = got.right; paint(); }
  };
  const side = (key, label) => {
    const slider = h("input", { type: "range", min: 0, max: 100, step: 1, value: lv[key], "data-side": key, "aria-label": `${label} speaker level` });
    const val = h("span", { class: "pair-level-val small" });
    slider.addEventListener("input", () => { lv[key] = +slider.value; paint(); });
    slider.addEventListener("change", save);
    return { slider, val, row: h("label", { class: "pair-level" }, h("span", { class: "small" }, label), slider, val) };
  };
  const L = side("left", `Left${l?.name && l.name !== pr.name ? ` (${l.name})` : ""}`);
  const R = side("right", `Right${r?.visible && r.name !== pr.name ? ` (${r.name})` : ""}`);
  const even = h("button", { class: "btn ghost small", "data-action": "even", onclick: () => { lv.left = lv.right = 100; paint(); save(); } }, "Both 100 %");
  const note = h("div", { class: "muted small" });
  const paint = () => {
    for (const [s, k] of [[L, "left"], [R, "right"]]) { s.slider.value = lv[k]; setRangeFill(s.slider); s.val.textContent = `${lv[k]} %`; }
    even.hidden = lv.left === 100 && lv.right === 100;
    note.textContent = lv.left === lv.right ? (lv.left === 100 ? "Both speakers play at the pair's volume." : `Both play at ${lv.left} % of the pair's volume.`)
      : `The ${lv.left < lv.right ? "left" : "right"} speaker plays quieter. The pair's volume (player, zone) stays as it is.`;
  };
  // measuring them: the Room correction plugin (when it's on) adds "Match by measuring…"
  const measure = Plugins.hasSlot("sonos.pair.actions")
    ? h("span", { class: "pair-level-measure" }, Plugins.slot("sonos.pair.actions", { output: pr.output_id }))
    : h("span", { class: "muted small pair-level-measure" }, "To set them by measuring from your seat with a phone, switch on the Room correction plugin (Settings → Plugins).");
  box.append(h("div", { class: "small", style: { fontWeight: 600 } }, "Speaker levels"), L.row, R.row, h("div", { class: "pair-level-foot" }, note, h("span", {}, even, measure)));
  paint();
  return box;
}

function pairPicker(anchor, eligible, done) {
  popover(anchor, (pop) => {
    const opts = (sel) => eligible.map((p) => h("option", { value: p.output_id, selected: sel === p.output_id }, `${p.name}${p.model ? " (" + p.model + ")" : ""}`));
    const left = h("select", { class: "select", "aria-label": "Left speaker", style: { width: "100%" } }, opts(eligible[0]?.output_id));
    const right = h("select", { class: "select", "aria-label": "Right speaker", style: { width: "100%" } }, opts(eligible[1]?.output_id));
    const err = h("div", { class: "small", style: { color: "var(--danger)", minHeight: "16px", padding: "0 10px" } });
    const check = () => {
      const l = eligible.find((p) => p.output_id === left.value), r = eligible.find((p) => p.output_id === right.value);
      err.textContent = left.value === right.value ? "Pick two different speakers." : l?.model !== r?.model ? "Sonos only pairs identical models." : "";
      go.disabled = !!err.textContent;
    };
    const go = h("button", {
      class: "btn primary small",
      onclick: async () => {
        closePopover();
        await attempt(() => post("/sonos/pair", { left: left.value, right: right.value }), "Pairing… the right speaker's zone disappears in a few seconds");
        done();
      },
    }, "Create pair");
    left.addEventListener("change", check);
    right.addEventListener("change", check);
    pop.append(
      h("div", { class: "ph" }, "Create stereo pair"),
      h("label", { class: "pi", style: { flexDirection: "column", alignItems: "stretch", cursor: "default" } }, h("span", { class: "small muted" }, "Left channel"), left),
      h("label", { class: "pi", style: { flexDirection: "column", alignItems: "stretch", cursor: "default" } }, h("span", { class: "small muted" }, "Right channel"), right),
      err,
      h("div", { class: "pfoot" }, h("button", { class: "btn ghost small", onclick: closePopover }, "Cancel"), go));
    check();
  });
}

function syncButton(o) {
  return h("button", { class: `btn ghost small sync-btn${o.sync_offset_ms ? " on" : ""}`, title: "Sync fine-tuning", onclick: (e) => syncPopover(e.currentTarget, o) },
    icon("clock"), o.sync_offset_ms ? `${o.sync_offset_ms > 0 ? "+" : ""}${o.sync_offset_ms} ms` : "Sync");
}

function rangeButton(o) {
  const lo = o.volume_min ?? 0, hi = o.volume_max ?? 100;
  const limited = lo !== 0 || hi !== 100;
  return h("button", { class: `btn ghost small range-btn${limited ? " on" : ""}`, title: "Volume range", onclick: (e) => rangePopover(e.currentTarget, o) },
    icon("volume"), limited ? `${lo}–${hi}` : "Full range");
}

/// One output: show/hide, rename, and its controls on a second line (sync, volume range, and
/// e.g. the volume source for sound cards).
function deviceRow(o, { extra = [], page = true } = {}) {
  const input = h("input", { type: "checkbox", checked: o.enabled, "aria-label": `Show ${o.name}` });
  input.addEventListener("change", async () => {
    input.disabled = true;
    const enabled = input.checked;
    const res = await attempt(() => post(`/outputs/${encodeURIComponent(o.id)}/enabled`, { enabled }), `${o.name} ${enabled ? "shown" : "hidden"}`);
    if (!res) input.checked = !enabled; // failed: revert
    input.disabled = false;
    await loadOutputs();
  });
  const rename = h("button", { class: "icon-btn sm", title: "Rename", "aria-label": `Rename ${o.name}`, onclick: async () => {
    const name = window.prompt("Name for this speaker (empty: the device's own name)", o.name);
    if (name === null) return;
    await attempt(() => api(`/outputs/${encodeURIComponent(o.id)}/name`, { method: "PUT", body: { name } }), "Renamed");
    await loadOutputs();
  } }, icon("pencil"));
  const zone = o.zone_id && S.zones.get(o.zone_id);
  const meta = [o.device_name && o.device_name !== o.name ? o.device_name : null, o.model, zone && zone.outputs.length > 1 ? `grouped in ${zone.name}` : null, o.eq_active ? "EQ on" : null, o.correction_active ? "correction on" : null, o.recalibrate ? "calibrated the old way: calibrate again" : o.latency_ms ? `calibrated ${o.latency_ms} ms${o.latency_basis === "position" ? " after its position" : ""}` : null, o.sync_offset_ms ? `sync ${o.sync_offset_ms > 0 ? "+" : ""}${o.sync_offset_ms} ms` : null, !o.enabled ? "hidden" : null].filter(Boolean).join(" · ");
  return h("div", { class: `device-row stack${o.enabled ? "" : " off"}`, "data-output": o.id },
    h("div", { class: "drow-main" },
      icon("speaker"),
      h("div", { class: "dbody" }, page ? h("a", { class: "dname ellipsis speaker-link", href: `#/settings/speaker/${encodeURIComponent(o.id)}`, title: `Everything about ${o.name}` }, o.name) : h("div", { class: "dname ellipsis" }, o.name), h("div", { class: "dmeta ellipsis", title: o.id }, meta || o.id)),
      rename,
      h("label", { class: "switch" }, input, h("span", { class: "track" }))),
    h("div", { class: "dcontrols" }, ...extra.filter(Boolean), syncButton(o), rangeButton(o), bufferButton(o), correctionButton(o)));
}

// ---------- buffer per speaker (playback fine-tuning plan) ----------
const BUFFER_MODES = [["fast", "Fast"], ["balanced", "Balanced"], ["stable", "Stable"], ["auto", "Auto"], ["custom", "Custom"]];
const fmtBufMs = (ms) => (ms >= 1000 ? `${String(+(ms / 1000).toFixed(1))} s` : `${ms} ms`);
function bufferButton(o) {
  const mode = o.buffer_mode || "balanced";
  const label = BUFFER_MODES.find(([k]) => k === mode)?.[1] || "Balanced";
  return h("button", { class: `btn ghost small buffer-btn${mode !== "balanced" ? " on" : ""}`, "data-mode": mode, title: "Buffer: quicker reactions or fewer dropouts", onclick: (e) => bufferPopover(e.currentTarget, o) },
    icon("clock"), mode === "balanced" ? "Buffer" : `${label} · ${fmtBufMs(o.buffer_ms || 0)}`);
}
function bufferPopover(anchor, o) {
  popover(anchor, async (pop) => {
    pop.classList.add("buffer-pop");
    pop.append(h("div", { class: "ph" }, `Buffer · ${o.name}`), h("p", { class: "small muted", style: { margin: "2px 10px 8px" } }, "Loading…"));
    let b;
    try { b = await api(`/outputs/${encodeURIComponent(o.id)}/buffer`); } catch (e) { pop.lastChild.textContent = e.message; return; }
    const what = { hearth: "how long from decoding to playback", network: "how much audio the speaker holds ahead", browser: "how much audio the browser holds ahead" }[b.class];
    const custom = h("input", { type: "number", class: "buffer-ms", min: b.custom_range[0], max: b.custom_range[1], step: 50, value: b.custom_ms ?? b.ms, "aria-label": "Buffer in milliseconds" });
    const choose = async (mode) => {
      const body = mode === "custom" ? { mode, ms: +custom.value } : { mode };
      closePopover();
      await attempt(() => api(`/outputs/${encodeURIComponent(o.id)}/buffer`, { method: "PUT", body }), `${o.name}: buffer ${BUFFER_MODES.find(([k]) => k === mode)[1].toLowerCase()}`);
      await loadOutputs();
    };
    const desc = { fast: `${fmtBufMs(b.presets.fast)}: quick reactions, may stutter on weak Wi-Fi`, balanced: `${fmtBufMs(b.presets.balanced)}: the default`, stable: `${fmtBufMs(b.presets.stable)}: rides out Wi-Fi stalls, slower reactions`,
      auto: `starts at ${fmtBufMs(b.auto_range[0])}, grows when this speaker drops out (up to ${fmtBufMs(b.auto_range[1])}), shrinks again after 30 quiet minutes` };
    const rows = BUFFER_MODES.filter(([k]) => k !== "custom").map(([k, label]) =>
      h("button", { class: `pi buffer-mode${b.mode === k ? " on" : ""}`, "data-mode": k, onclick: () => choose(k) }, h("span", { class: "grow" }, h("b", {}, label), h("div", { class: "small muted" }, desc[k]))));
    const autoLine = b.auto ? h("div", { class: "small muted buffer-auto", style: { margin: "6px 10px" } },
      `Auto is at ${fmtBufMs(b.auto.ms)}` + (b.auto.history.length ? ` · ${b.auto.history.at(-1).what} after ${b.auto.history.at(-1).why}` : "")) : null;
    pop.lastChild.remove();
    pop.append(
      h("p", { class: "small muted", style: { margin: "2px 10px 8px" } }, `The buffer is ${what}. Now ${fmtBufMs(b.ms)}: volume and EQ changes are heard after about ${fmtBufMs(b.reaction_ms)}.${b.applies === "next_start" ? " Changes apply from the next start or track change." : ""}`),
      ...rows,
      h("div", { class: "pi buffer-custom" }, h("span", { class: "grow" }, h("b", {}, "Custom"), " ", custom, " ms"), h("button", { class: "btn small", "data-mode": "custom", onclick: () => choose("custom") }, "Set")),
      autoLine);
    if (pop.isConnected) placePopover(pop, anchor); // filled after loading: place it again
  });
}

function correctionButton(o) {
  return h("button", { class: `btn ghost small corr-btn${o.correction_active ? " on" : ""}`, title: "Room correction and speaker setup", onclick: () => openCorrection(o.id) },
    icon("eq"), o.correction_active ? "Correction on" : "Correction");
}

// ---------- correction and speaker setup (room correction plan, part A) ----------
// Per speaker: the correction chain after the content EQ — headroom, parametric EQ per channel,
// later speaker setup and convolution. On each speaker's page (Settings → Speakers → the speaker).

const CORR_KINDS = [["peak", "Peak"], ["low_shelf", "Low shelf"], ["high_shelf", "High shelf"], ["low_pass", "Low pass"], ["high_pass", "High pass"]];
const CORR_CHANNELS = [["both", "Both"], ["left", "Left"], ["right", "Right"]];
const corrDefault = () => ({ version: 1, enabled: true, headroom: { auto: true, db: 0 }, peq: [], speakers: {}, source: "manual" });
let corrSel = null;
try { corrSel = localStorage.getItem("hearth.correction.output"); } catch { /* storage blocked */ }

function openCorrection(outputId) {
  corrSel = outputId;
  try { localStorage.setItem("hearth.correction.output", outputId); } catch { /* storage blocked */ }
  const to = `#/settings/speaker/${encodeURIComponent(outputId)}`;
  renderSettings.focus = "speaker-correction";
  if (location.hash === to) renderSettings();
  else location.hash = to;
}

/// One speaker's correction and speaker setup (on its speaker page), with a plugin's Measure….
function correctionFor(id) {
  const body = h("div", { class: "corr-body" }, h("p", { class: "muted" }, "Loading…"));
  const box = h("div", { class: "correction-settings" },
    h("p", { class: "muted", style: { marginTop: 0, maxWidth: "680px" } },
      "They apply after the album, track and speaker EQ, to everything this speaker plays. Switching correction off keeps the settings, so you can compare."),
    Plugins.hasSlot("correction.actions") ? h("div", { class: "corr-pick" }, h("span", { class: "corr-plugin-actions" }, Plugins.slot("correction.actions", { output: id }))) : null,
    body);
  corrSel = id;
  try { localStorage.setItem("hearth.correction.output", id); } catch { /* storage blocked */ }
  fillCorrection(body, id);
  return box;
}

/// The speaker's row at the top of its page, redrawn when the speaker changed (shown, name,
/// buffer, sync); a speaker that's gone redraws the page, which then says so.
function refreshSpeakerRow(id) {
  const box = view().querySelector(".speaker-row");
  const o = S.outputs.find((x) => x.id === id);
  if (!box || !o) { renderSettings(); return; }
  box.replaceChildren(deviceRow(o, { page: false }));
}

/// Everything about one speaker in one place (settings plan, phase 3): shown or hidden, its name,
/// buffer, sync and range (its row); its zone (name and icon, announcements, EQ); correction and
/// speaker setup; a Sonos stereo pair's speaker levels; calibration inside the Android app.
function settingsSpeaker(id) {
  const o = S.outputs.find((x) => x.id === id);
  if (!o) return h("p", { class: "muted" }, "This speaker isn't there (any more). ", h("a", { href: "#/settings/devices" }, "All speakers"));
  const z = o.zone_id && S.zones.get(o.zone_id);
  const parts = [h("div", { class: "device-list speaker-row" }, deviceRow(o, { page: false }))];
  if (z) {
    parts.push(h("div", { class: "section-title" }, "Zone"),
      h("div", { class: "device-list" }, h("div", { class: "device-row speaker-zone" },
        h("div", { class: "zone-row-icon" }, zoneIcon(z)),
        h("div", { class: "grow", style: { minWidth: 0 } },
          h("div", { class: "ellipsis", style: { fontWeight: 600 } }, z.name),
          h("div", { class: "small muted" }, z.outputs.length > 1 ? `Grouped with ${z.outputs.length - 1} other speaker${z.outputs.length > 2 ? "s" : ""}` : "This speaker on its own")),
        can("settings") ? h("button", { class: "btn ghost small zone-announce-btn", "data-zone": z.id, onclick: (e) => announcePopover(e.currentTarget, z) }, icon("mic"), "Announcements") : null,
        h("button", { class: "btn ghost small", "data-action": "zone-edit", onclick: (e) => editZonePopover(e.currentTarget, z) }, icon("pencil"), "Name and icon"),
        h("a", { class: "btn ghost small", href: `#/eq/${encodeURIComponent(o.id)}` }, icon("eq"), "EQ"))));
  }
  parts.push(h("div", { class: "section-title", id: "speaker-correction" }, "Correction and speaker setup"), correctionFor(o.id));
  if (o.kind === "upnp") {
    const box = h("div", { class: "speaker-pair" });
    parts.push(box);
    api("/sonos/household").then((hh) => {
      const pr = (hh.pairs || []).find((p) => p.output_id === o.id);
      if (!pr || !pr.levels || !box.isConnected) return;
      const by = new Map(hh.players.map((p) => [p.uuid, p]));
      box.replaceChildren(h("div", { class: "section-title" }, "Stereo pair"), pairLevels(pr, by.get(pr.left), by.get(pr.right)));
    }).catch(() => { /* no Sonos household */ });
  }
  if (typeof window.HearthApp?.calibrate === "function") parts.push(h("div", { class: "section-title" }, "Calibration"), calibrationRows(o.id));
  return parts;
}

/// The response of the bands on one channel (dB), as the server computes it.
function corrResponse(c, ch, f, rate = 48000) {
  let db = 0;
  for (const b of c.peq || []) {
    if (b.enabled === false || !(b.channel === "both" || b.channel === (ch === 0 ? "left" : "right"))) continue;
    if (!b.gain_db && !["low_pass", "high_pass"].includes(b.kind)) continue;
    db += eqMagDb(eqCoef(b, rate), f, rate);
  }
  return db;
}

function corrCurve(c) {
  const W = 560, H = 150, DB = 15;
  const x = (f) => ((Math.log10(f) - Math.log10(20)) / 3) * W;
  const y = (db) => H / 2 - (Math.max(-DB, Math.min(DB, db)) / DB) * (H / 2);
  const line = (ch) => Array.from({ length: 121 }, (_, i) => { const f = 20 * Math.pow(1000, i / 120); return `${i ? "L" : "M"}${x(f).toFixed(1)},${y(corrResponse(c, ch, f)).toFixed(1)}`; }).join("");
  const ns = "http://www.w3.org/2000/svg";
  const svg = document.createElementNS(ns, "svg");
  svg.setAttribute("viewBox", `0 0 ${W} ${H}`);
  svg.setAttribute("class", "corr-curve");
  svg.setAttribute("role", "img");
  svg.setAttribute("aria-label", "Correction response, left and right");
  const add = (tag, attrs) => { const e = document.createElementNS(ns, tag); for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v); svg.append(e); return e; };
  for (const f of [100, 1000, 10000]) add("line", { x1: x(f), x2: x(f), y1: 0, y2: H, class: "grid" });
  add("line", { x1: 0, x2: W, y1: H / 2, y2: H / 2, class: "grid zero" });
  add("path", { d: line(0), class: "left" });
  add("path", { d: line(1), class: "right" });
  return svg;
}

async function fillCorrection(body, id) {
  let data;
  try { data = await api(`/outputs/${encodeURIComponent(id)}/correction`); } catch (e) { body.replaceChildren(h("p", { class: "error-text" }, e.message)); return; }
  const out = S.outputs.find((o) => o.id === id);
  let c = data.correction || corrDefault();
  let info = data;
  const hmode = () => c.headroom.mode || (c.headroom.auto ? "matched" : "manual");
  const status = h("div", { class: "small muted corr-status" });
  const curveBox = h("div", { class: "corr-curve-box" });
  const table = h("div", { class: "corr-bands" });
  const paintStatus = () => {
    const parts = [info.active ? "On" : c.enabled ? "Nothing set yet" : "Off (bypassed)"];
    if (info.headroom_db) parts.push(`level ${info.headroom_db > 0 ? "+" : ""}${info.headroom_db.toFixed(1)} dB${hmode() === "matched" ? " (equally loud)" : hmode() === "safe" ? " (safe)" : ""}`);
    if (info.latency_ms) parts.push(`adds ${info.latency_ms.toFixed(1)} ms (group sync counts it)`);
    parts.push(info.clips ? `clipped ${info.clips} time${info.clips === 1 ? "" : "s"} since Hearth started` : "no clipping");
    status.textContent = parts.join(" · ");
    curveBox.replaceChildren(corrCurve(c), h("div", { class: "corr-legend small muted" }, h("span", { class: "left" }, "Left"), h("span", { class: "right" }, "Right")));
  };
  const save = async () => {
    try {
      info = await api(`/outputs/${encodeURIComponent(id)}/correction`, { method: "PUT", body: c });
      // the page keeps editing its own copy (the server clamps; what it stored is shown on reload)
      paintStatus();
      loadOutputs();
    } catch (e) { toast(e.message, true); }
  };
  const saveSoon = throttle(save, 400);
  const changed = (rebuild = false) => { paintStatus(); if (rebuild) paintBands(); saveSoon(); };

  const onSw = h("input", { type: "checkbox", checked: c.enabled, "aria-label": "Correction on" });
  onSw.addEventListener("change", () => { c.enabled = onSw.checked; save(); });
  // the level mode (playback fine-tuning plan): matched loudness with the peak limiter, safe, or
  // manual; corrections saved before modes existed read their automatic switch
  const auto = h("select", { class: "corr-level", "aria-label": "Level" },
    [["matched", "Equally loud (with peak limiter)"], ["safe", "Safe: lower by the largest boost"], ["manual", "Manual"]].map(([v, l]) => h("option", { value: v, selected: hmode() === v }, l)));
  const manual = h("input", { type: "number", min: -24, max: 0, step: 0.5, value: c.headroom.db, class: "corr-num", disabled: hmode() !== "manual", "aria-label": "Headroom in dB" });
  auto.addEventListener("change", () => { c.headroom.mode = auto.value; c.headroom.auto = auto.value !== "manual"; manual.disabled = auto.value !== "manual"; changed(); });
  manual.addEventListener("change", () => { c.headroom.db = Math.min(0, +manual.value || 0); changed(); });

  const num = (b, key, attrs, label) => {
    const el = h("input", { type: "number", value: b[key], class: "corr-num", "aria-label": label, ...attrs });
    el.addEventListener("change", () => { b[key] = +el.value; changed(); });
    return el;
  };
  const paintBands = () => {
    const rows = c.peq.map((b, i) => {
      const kind = h("select", { "aria-label": `Band ${i + 1} type` }, CORR_KINDS.map(([v, l]) => h("option", { value: v, selected: b.kind === v }, l)));
      kind.addEventListener("change", () => { b.kind = kind.value; changed(); });
      const chan = h("select", { "aria-label": `Band ${i + 1} channel` }, CORR_CHANNELS.map(([v, l]) => h("option", { value: v, selected: (b.channel || "both") === v }, l)));
      chan.addEventListener("change", () => { b.channel = chan.value; changed(); });
      const on = h("input", { type: "checkbox", checked: b.enabled !== false, "aria-label": `Band ${i + 1} on` });
      on.addEventListener("change", () => { b.enabled = on.checked; changed(); });
      const del = h("button", { class: "icon-btn sm", title: "Remove band", "aria-label": `Remove band ${i + 1}`, onclick: () => { c.peq.splice(i, 1); changed(true); } }, icon("x"));
      return h("div", { class: "corr-band", "data-band": i }, on, kind,
        num(b, "freq", { min: 10, max: 24000, step: 1 }, `Band ${i + 1} frequency`), h("span", { class: "small muted" }, "Hz"),
        num(b, "gain_db", { min: -24, max: 24, step: 0.1 }, `Band ${i + 1} gain`), h("span", { class: "small muted" }, "dB"),
        h("span", { class: "small muted" }, "Q"), num(b, "q", { min: 0.1, max: 18, step: 0.1 }, `Band ${i + 1} Q`),
        chan, del);
    });
    const perCh = (ch) => c.peq.filter((b) => (b.channel || "both") === "both" || b.channel === ch).length;
    const full = perCh("left") >= info.max_bands_per_channel && perCh("right") >= info.max_bands_per_channel;
    const add = h("button", { class: "btn ghost small", disabled: full, onclick: () => { c.peq.push({ kind: "peak", freq: 100, gain_db: -3, q: 2, enabled: true, channel: "both" }); changed(true); } }, icon("plus"), "Add band");
    table.replaceChildren(...(rows.length ? rows : [h("p", { class: "small muted" }, "No bands yet. Cuts are safest: room modes are peaks in the bass.")]), add);
  };
  const remove = h("button", { class: "btn ghost small", onclick: async () => {
    if (!window.confirm(`Remove all correction and speaker settings of ${out?.name || id}?`)) return;
    try { await api(`/outputs/${encodeURIComponent(id)}/correction`, { method: "DELETE" }); loadOutputs(); toast("Correction removed"); fillCorrection(body, id); } catch (e) { toast(e.message, true); }
  } }, "Remove all");

  paintBands();
  paintStatus();
  body.replaceChildren(
    h("div", { class: "settings-group" },
      h("div", { class: "corr-head" }, h("label", { class: "corr-on" }, h("span", { class: "switch" }, onSw, h("span", { class: "track" })), "Correction on"), h("span", { class: "spacer" }), remove),
      status),
    h("div", { class: "settings-group" },
      h("div", { class: "section-title" }, "Level"),
      h("p", { class: "muted small", style: { margin: "-6px 0 10px", maxWidth: "640px" } }, "Equally loud: the correction is compensated for how much louder or quieter it makes music (weighted like hearing), so switching it on and off is a fair comparison; the rare peaks that would clip are caught by the peak limiter. Safe lowers the level by the largest boost of the whole chain. Manual uses the value set."),
      h("div", { class: "corr-headroom" }, h("label", {}, auto), h("label", {}, "Manual ", manual, " dB"))),
    h("div", { class: "settings-group" },
      h("div", { class: "section-title" }, "Parametric EQ"),
      h("p", { class: "muted small", style: { margin: "-6px 0 10px", maxWidth: "640px" } }, `Up to ${info.max_bands_per_channel} bands per channel, each on both channels or one.`),
      curveBox, table),
    corrFirSection(c, info, id, () => changed(), () => fillCorrection(body, id)),
    corrSpeakersSection(c, info, id, () => changed()));
}

/// A speaker's correction, speaker setup: what the speaker is (full range, mains, sub), the
/// crossover, per-channel level, distance and polarity, routing, and the level test signal.
function corrSpeakersSection(c, info, id, changed) {
  const s = c.speakers = { role: "full", crossover: { freq: 80, order: 4 }, channels: [], swap: false, mono: false, ...(c.speakers || {}) };
  s.crossover = { freq: 80, order: 4, ...(s.crossover || {}) };
  const namesOf = () => (s.role === "sub" ? ["Sub"] : ["Left", "Right"]);
  while (s.channels.length < namesOf().length) s.channels.push({ level_db: 0, distance_cm: 0, invert: false });
  const box = h("div", { class: "settings-group corr-speakers" });
  const paint = () => {
    const names = namesOf();
    const role = h("select", { class: "corr-role", "aria-label": "What this speaker is" },
      [["full", "Full range"], ["mains", "Main speakers (with a sub)"], ["sub", "Subwoofer"]].map(([v, l]) => h("option", { value: v, selected: s.role === v }, l)));
    role.addEventListener("change", () => { s.role = role.value; if (s.role === "sub") s.channels = s.channels.slice(0, 1); else while (s.channels.length < 2) s.channels.push({ level_db: 0, distance_cm: 0, invert: false }); changed(); paint(); });
    const xf = h("input", { type: "number", min: 40, max: 200, step: 1, value: s.crossover.freq, class: "corr-num", "aria-label": "Crossover frequency" });
    xf.addEventListener("change", () => { s.crossover.freq = Math.max(40, Math.min(200, +xf.value || 80)); changed(); });
    const xo = h("select", { "aria-label": "Crossover slope" }, [[2, "LR2 · 12 dB/oct"], [4, "LR4 · 24 dB/oct"], [8, "LR8 · 48 dB/oct"]].map(([v, l]) => h("option", { value: v, selected: s.crossover.order === v }, l)));
    xo.addEventListener("change", () => { s.crossover.order = +xo.value; changed(); paint(); });
    const rows = s.channels.slice(0, names.length).map((ch, i) => {
      const lvl = h("input", { type: "number", min: -20, max: 6, step: 0.5, value: ch.level_db || 0, class: "corr-num", "aria-label": `${names[i]} level` });
      lvl.addEventListener("change", () => { ch.level_db = Math.max(-20, Math.min(6, +lvl.value || 0)); changed(); });
      const dist = h("input", { type: "number", min: 0, max: 3000, step: 1, value: ch.distance_cm || 0, class: "corr-num", "aria-label": `${names[i]} distance` });
      dist.addEventListener("change", () => { ch.distance_cm = Math.max(0, Math.min(3000, +dist.value || 0)); changed(); });
      const inv = h("input", { type: "checkbox", checked: !!ch.invert, "aria-label": `${names[i]} polarity inverted` });
      inv.addEventListener("change", () => { ch.invert = inv.checked; changed(); });
      return h("div", { class: "corr-chan", "data-channel": i }, h("b", {}, names[i]),
        h("label", {}, "Level ", lvl, " dB"), h("label", {}, "Distance ", dist, " cm"), h("label", {}, inv, " Inverted"));
    });
    const swap = h("input", { type: "checkbox", checked: !!s.swap, "aria-label": "Swap left and right" });
    swap.addEventListener("change", () => { s.swap = swap.checked; changed(); });
    const mono = h("input", { type: "checkbox", checked: !!s.mono, "aria-label": "Mono" });
    mono.addEventListener("change", () => { s.mono = mono.checked; changed(); });
    fillWith(box, 
      h("div", { class: "section-title" }, "Speaker setup"),
      h("p", { class: "muted small", style: { margin: "-6px 0 10px", maxWidth: "640px" } },
        "Distances are from your seat: nearer speakers are delayed so every speaker's sound arrives together, and group sync counts the farthest one. A subwoofer on another speaker output gets the mono sum below the crossover; set the main speakers to “Main speakers” with the same crossover and group them with it."),
      h("div", { class: "corr-row" }, h("label", {}, "This speaker is ", role)),
      s.role !== "full" ? h("div", { class: "corr-row" }, h("label", {}, "Crossover ", xf, " Hz"), xo,
        s.crossover.order === 2 ? h("span", { class: "small muted" }, "LR2: invert the sub's polarity for a flat sum") : null) : null,
      ...rows,
      s.role !== "sub" ? h("div", { class: "corr-row" }, h("label", {}, swap, " Swap left and right"), h("label", {}, mono, " Mono")) : null,
      corrTestTone(s, info, id, names));
  };
  paint();
  return box;
}

/// The level test signal: pink noise on one channel, at a level the person confirms.
function corrTestTone(s, info, id, names) {
  const t = info.test_tone || { max_level_db: -20, default_level_db: -30, max_seconds: 30 };
  const chan = h("select", { "aria-label": "Test signal channel" }, (s.role === "sub" ? [["both", "Sub"]] : [["left", "Left"], ["right", "Right"], ["both", "Both"]]).map(([v, l]) => h("option", { value: v }, l)));
  const level = h("input", { type: "number", min: -60, max: t.max_level_db, step: 1, value: t.default_level_db, class: "corr-num", "aria-label": "Test signal level" });
  const start = h("button", { class: "btn ghost small", onclick: async () => {
    const db = Math.min(t.max_level_db, +level.value || t.default_level_db);
    if (!window.confirm(`Play pink noise at ${db} dBFS on ${names.length === 1 ? "the sub" : chan.options[chan.selectedIndex].text.toLowerCase()} for 10 seconds? Turn your amplifier down first.`)) return;
    await attempt(() => post(`/outputs/${encodeURIComponent(id)}/test-tone`, { channel: chan.value, level_db: db, seconds: 10, confirm: true }), "Test signal playing");
  } }, icon("play"), "Test signal");
  const stop = h("button", { class: "btn ghost small", onclick: () => attempt(() => api(`/outputs/${encodeURIComponent(id)}/test-tone`, { method: "DELETE" })) }, "Stop");
  return h("div", { class: "corr-row corr-tone" }, chan, h("label", {}, level, " dBFS"), start, stop,
    h("span", { class: "small muted" }, `at most ${t.max_level_db} dBFS and ${t.max_seconds} s; the speaker must be alone and not playing`));
}

/// A speaker's correction, convolution: upload an impulse response (WAV/FLAC), see it, switch it
/// off, remove it.
function corrFirSection(c, info, id, changed, reload) {
  const box = h("div", { class: "settings-group corr-fir" });
  const file = h("input", { type: "file", accept: ".wav,.flac,audio/wav,audio/flac", class: "corr-fir-file", "aria-label": "Impulse response file" });
  file.addEventListener("change", async () => {
    const f = file.files?.[0];
    if (!f) return;
    try {
      const res = await fetch(`/api/outputs/${encodeURIComponent(id)}/correction/fir`, { method: "PUT", headers: { "x-filename": f.name }, body: f });
      if (!res.ok) { let msg = `${res.status}`; try { msg = (await res.json()).error || msg; } catch { /* not JSON */ } throw new Error(msg); }
      toast(`Filter ${f.name} applied`);
      loadOutputs();
      reload();
    } catch (e) { toast(e.message, true); }
  });
  const f = c.fir;
  const rows = [h("div", { class: "section-title" }, "Convolution"),
    h("p", { class: "muted small", style: { margin: "-6px 0 10px", maxWidth: "640px" } },
      `An impulse response from a room correction tool, as a WAV or FLAC file: mono applies to both speakers, stereo to left and right. Up to ${Math.round((info.fir_max_taps || 262144) / 48000 * 10) / 10} s at 48 kHz; other rates are converted. It adds about 5 ms, which group sync counts.`)];
  if (f) {
    const on = h("input", { type: "checkbox", checked: f.enabled !== false, "aria-label": "Convolution on" });
    on.addEventListener("change", () => { f.enabled = on.checked; changed(); });
    const del = h("button", { class: "btn ghost small", onclick: async () => {
      try { await api(`/outputs/${encodeURIComponent(id)}/correction/fir`, { method: "DELETE" }); toast("Filter removed"); loadOutputs(); reload(); } catch (e) { toast(e.message, true); }
    } }, "Remove filter");
    rows.push(h("div", { class: "corr-row corr-fir-info" },
      h("label", { class: "corr-on" }, h("span", { class: "switch" }, on, h("span", { class: "track" })), h("b", {}, f.name)),
      h("span", { class: "small muted" }, `${f.channels === 1 ? "mono" : "stereo"} · ${f.taps} taps at ${f.rate / 1000} kHz (${(f.taps / f.rate * 1000).toFixed(0)} ms) · peak ${f.peak_db >= 0 ? "+" : ""}${f.peak_db.toFixed(1)} dB`),
      del));
  }
  rows.push(h("div", { class: "corr-row" }, h("label", {}, f ? "Replace with " : "Upload ", file)));
  box.append(...rows);
  return box;
}

/// Device volume range: the 0–100 slider everywhere else is mapped onto [min, max].
function rangePopover(anchor, o) {
  popover(anchor, (pop) => {
    pop.classList.add("range-pop");
    let lo = o.volume_min ?? 0, hi = o.volume_max ?? 100;
    const minIn = h("input", { type: "range", min: 0, max: 100, value: lo, "aria-label": "Lowest device volume" });
    const maxIn = h("input", { type: "range", min: 0, max: 100, value: hi, "aria-label": "Highest device volume" });
    const minVal = h("span", { class: "range-val" }), maxVal = h("span", { class: "range-val" });
    const band = h("div", { class: "range-band" });
    const map = h("div", { class: "small muted range-map" });
    const paint = () => {
      minIn.value = lo; maxIn.value = hi;
      setRangeFill(minIn); setRangeFill(maxIn);
      minVal.textContent = lo; maxVal.textContent = hi;
      band.style.setProperty("--lo", `${lo}%`);
      band.style.setProperty("--hi", `${hi}%`);
      map.textContent = `Slider 1 → device ${lo + Math.round((hi - lo) / 100)} · slider 50 → device ${lo + Math.round((hi - lo) / 2)} · slider 100 → device ${hi}`;
    };
    minIn.addEventListener("input", () => { lo = Math.min(+minIn.value, 99); if (hi <= lo) hi = lo + 1; paint(); });
    maxIn.addEventListener("input", () => { hi = Math.max(+maxIn.value, 1); if (lo >= hi) lo = hi - 1; paint(); });
    const save = async (full) => {
      const body = full ? { min: null, max: null } : { min: lo, max: hi };
      closePopover();
      await attempt(() => post(`/outputs/${encodeURIComponent(o.id)}/range`, body), full ? `${o.name}: full volume range` : `${o.name}: volume ${lo}–${hi}`);
      await loadOutputs();
    };
    pop.append(
      h("div", { class: "ph" }, `Volume range · ${o.name}`),
      h("p", { class: "small muted", style: { margin: "2px 10px 10px" } },
        "For devices that are too loud or too quiet in parts of their range. Volume sliders everywhere still go from 0 to 100 and use this range: 0 is always silent, 100 is the highest level set here."),
      h("div", { class: "range-track" }, band),
      h("label", { class: "range-row" }, h("span", {}, "Lowest"), minIn, minVal),
      h("label", { class: "range-row" }, h("span", {}, "Highest"), maxIn, maxVal),
      map,
      h("p", { class: "small muted", style: { margin: "8px 10px 0" } }, "If the device is currently louder than the new highest level, it is turned down right away."),
      h("div", { class: "pfoot" },
        h("button", { class: "btn ghost small", onclick: () => save(true) }, "Full range"),
        h("span", { class: "grow" }),
        h("button", { class: "btn ghost small", onclick: closePopover }, "Cancel"),
        h("button", { class: "btn primary small", onclick: () => save(false) }, "Save")));
    paint();
  });
}

// ---------- global wiring ----------
async function rescan() {
  await attempt(() => post("/library/scan"), "Scanning library…");
  S.scanning = true;
  renderStats();
}

function setNavCollapsed(on) {
  document.documentElement.classList.toggle("nav-collapsed", on);
  store.set("hearth.nav", on ? "collapsed" : "open");
  const b = $("#nav-toggle");
  b.title = on ? "Expand sidebar" : "Collapse sidebar";
  b.setAttribute("aria-label", b.title);
  b.setAttribute("aria-expanded", String(!on));
}

function wire() {
  $("#rescan").addEventListener("click", rescan);
  setNavCollapsed(document.documentElement.classList.contains("nav-collapsed"));
  $("#nav-toggle").addEventListener("click", () => setNavCollapsed(!document.documentElement.classList.contains("nav-collapsed")));
  const search = $("#search");
  let t;
  search.addEventListener("input", () => {
    clearTimeout(t);
    t = setTimeout(() => {
      const q = search.value.trim();
      const target = q ? `#/search/${encodeURIComponent(q)}` : "#/search";
      if (location.hash !== target) history.replaceState(null, "", target), render();
    }, 220);
  });
  search.addEventListener("focus", () => { if (route().name !== "search" && search.value.trim()) location.hash = `#/search/${encodeURIComponent(search.value.trim())}`; });
  addEventListener("hashchange", () => { closePopover(); render(); view().scrollTop = 0; });
  document.addEventListener("keydown", (e) => {
    const typing = e.target.closest?.("input, select, textarea");
    if (typing || e.ctrlKey || e.metaKey || e.altKey) return;
    if (e.key === " ") { e.preventDefault(); control("play_pause"); }
    else if (e.key === "ArrowRight" && e.shiftKey) control("next");
    else if (e.key === "ArrowLeft" && e.shiftKey) control("previous");
    else if (e.key === "/") { e.preventDefault(); search.focus(); }
  });
  // Media keys / lock-screen controls where supported.
  if ("mediaSession" in navigator) {
    const ms = navigator.mediaSession;
    try {
      ms.setActionHandler("play", () => control("play"));
      ms.setActionHandler("pause", () => control("pause"));
      ms.setActionHandler("nexttrack", () => control("next"));
      ms.setActionHandler("previoustrack", () => control("previous"));
    } catch { /* unsupported action */ }
  }
}

// ---------- plugins (web/plugins.js holds the registries) ----------

/** A plugin's page: #/p/<plugin>/<name>/<rest>. */
async function renderPluginPage(arg) {
  const [owner = "", name = "", ...rest] = String(arg || "").split("/");
  if (!Plugins.routeFor(owner, name)) {
    return show(h("div", { class: "empty" }, h("h2", {}, "Page not available"), "It belongs to a plugin that isn't loaded or is switched off."));
  }
  const box = h("div", { class: "plugin-page", "data-plugin": owner });
  show(box);
  await Plugins.renderRoute(owner, name, rest.join("/"), box);
}

/** The nav links of plugin pages (registered with nav: true), kept in step with the registry. */
function syncPluginNav() {
  const nav = $("#nav");
  if (!nav) return;
  const want = new Map(Plugins.navRoutes().map((r) => [`p/${r.owner}/${r.name}`, r]));
  const have = [...nav.querySelectorAll("a.nav-plugin")];
  for (const a of have) if (!want.has(a.dataset.route)) a.remove();
  for (const [route, r] of want) {
    if (have.some((a) => a.dataset.route === route && a.isConnected)) continue;
    nav.append(h("a", { href: r.href, "data-route": route, class: "nav-plugin", title: r.title }, icon(r.icon), h("span", {}, r.title)));
  }
}

/** A Settings tab a plugin added. */
function pluginTabBody(t) {
  const box = h("div", { class: "plugin-tab", "data-plugin": t.owner });
  const fail = (e) => { Plugins.reportError(t.owner, e); box.append(h("p", { class: "muted" }, `This plugin's page failed: ${e?.message || e}`)); };
  try { Promise.resolve(t.render(box)).catch(fail); } catch (e) { fail(e); }
  return box;
}

/** Now Playing's panel and overlay slots (nothing when no plugin fills them). */
function npPluginPanel(z, np) {
  return Plugins.hasSlot("now.panel") ? h("div", { class: "np-plugin-panel" }, Plugins.slot("now.panel", { zone: z, item: np })) : null;
}
function npPluginOverlay(z, np) {
  return Plugins.hasSlot("now.overlay") ? h("div", { class: "np-plugin-overlay" }, Plugins.slot("now.overlay", { zone: z, item: np })) : null;
}

/** What a visualizer reads each frame: the live analysis of the zone, timed to what is heard. */
function npFeed(owner) {
  const pcmOk = pluginMay(owner, "audio.waveform");
  return Object.freeze({
    /** The raw waveform being heard: { left, right } (Uint8Array, 128 = silence, like a Web
     *  Audio analyser's byte time-domain data), rate, live. Null without audio.waveform. */
    waveform: () => {
      const p = pcmOk && NP.pcm;
      if (!p) return null;
      return { left: p.bytes.subarray(0, p.n), right: p.bytes.subarray(p.n), rate: NP.spec?.rate || 48000, live: performance.now() - p.last < 1200 };
    },
    spectrum: () => (NP.spec ? { centers: NP.spec.centers, bands: NP.spec.shown, live: performance.now() - NP.spec.last < 1200 } : null),
    levels: () => (NP.spec && performance.now() - NP.spec.last < 1200 ? NP.levels || null : null),
    wave: () => SCOPE.shown || null,
    zone: () => currentZone(),
    item: () => shownItem(currentZone()),
  });
}

/** A plugin's visualizer as the Now Playing view. Its canvas (and state) survive redraws of the
 *  view, e.g. on a new track; it's dropped when another view is picked or the page is left. */
function npPluginView(root, viz, z, np) {
  root.dataset.display = "plugin";
  root.append(npViewButtons());
  let canvas = NP.viz?.id === viz.id && NP.viz.mode === "view" ? NP.viz.canvas : null;
  if (!canvas) {
    npDropViz();
    canvas = h("canvas", { class: "np-viz-canvas", role: "img", "aria-label": `${viz.name}: ${np.title} · ${np.artist}` });
  }
  // (a plain append would print a null as "null" when no plugin fills the overlay slot)
  root.append(...[h("div", { class: "np-viz", "data-viz": viz.id }, canvas), npPluginOverlay(z, np)].filter(Boolean));
  NP.ui = { root, viz: true, canvas };
  show(root);
  npConnect(z.id, !!viz.waveform && pluginMay(viz.owner, "audio.waveform"));
  if (!NP.viz) {
    let inst = null;
    try { inst = viz.create(canvas, npFeed(viz.owner), { mode: "view" }) || {}; } catch (e) { Plugins.reportError(viz.owner, e); inst = { failed: true }; }
    NP.viz = { id: viz.id, owner: viz.owner, canvas, inst, w: 0, h: 0, mode: "view" };
  }
  cancelAnimationFrame(NP.raf);
  NP.raf = requestAnimationFrame(npFrame);
}
function npVizFrame(dt, t) {
  const v = NP.viz;
  if (!v || v.inst.failed) return;
  const dpr = Math.min(2, window.devicePixelRatio || 1);
  const w = Math.round((v.canvas.clientWidth || 0) * dpr), hgt = Math.round((v.canvas.clientHeight || 0) * dpr);
  try {
    if (w && hgt && (w !== v.w || hgt !== v.h)) { v.w = v.canvas.width = w; v.h = v.canvas.height = hgt; v.inst.resize?.(w, hgt); }
    v.inst.frame?.(dt, t);
  } catch (e) { v.inst.failed = true; Plugins.reportError(v.owner, e); }
}
function npDropViz() {
  const v = NP.viz;
  NP.viz = null;
  if (v) try { v.inst.destroy?.(); } catch (e) { Plugins.reportError(v.owner, e); }
}

/** Start a plugin's frontend: its activate(hearth) gets the API for its id. A plugin that throws
 *  is left out (and its error shown in Settings → Plugins). */
async function activatePlugin(owner, activate, extra = {}) {
  if (!/^[a-z0-9][a-z0-9-]{0,40}$/.test(owner) || owner === "core") throw new Error(`bad plugin id: ${owner}`);
  deactivatePlugin(owner);
  Plugins.clearError(owner);
  try {
    await activate(Plugins.makeApi(owner, extra));
    return true;
  } catch (e) {
    Plugins.reportError(owner, e);
    Plugins.removeOwner(owner);
    return false;
  }
}
function deactivatePlugin(owner) {
  if (NP.viz?.owner === owner) npDropViz();
  Plugins.removeOwner(owner);
}

// ---------- plugins: loading them, Settings → Plugins (plugins plan, phase 2) ----------

/** Safe mode (`#/?noplugins`, or `?noplugins`): no plugins in this tab, to switch off one
 *  that breaks the app. */
/** Built-in plugins switched off in Settings → Plugins (plugins plan, phase 7): their pages,
 *  tabs and buttons are hidden. Filled from /api/plugins/active. */
const BUILTINS = { off: new Set() };
function featureOn(id) { return !BUILTINS.off.has(id); }
function settingsTabOn(id) {
  if (id === "alarms") return featureOn("core.alarms");
  if (id === "import") return featureOn("core.recording");
  if (id === "homeassistant") return featureOn("core.homeassistant");
  if (id === "sonos") return featureOn("core.upnp");
  if (id === "streaming") return featureOn("core.tidal") || featureOn("core.spotify");
  return true;
}
/** Take in which built-ins are off; when that changed, redraw what depends on it. */
function setBuiltinsOff(list) {
  const off = new Set(list || []);
  if (off.size === BUILTINS.off.size && [...off].every((x) => BUILTINS.off.has(x))) return;
  BUILTINS.off = off;
  if (featureOn("core.vu")) { if (!Plugins.visualizer("vu")) addVuView(); } else Plugins.removeOwner("core.vu");
  try { applyLayout(true); } catch { /* before the layout exists */ }
}
const PLUG = { loaded: new Map(), mods: new Map(), queue: Promise.resolve(), safe: (() => {
  const asked = /[?&#/]noplugins\b/.test(`${location.search}${location.hash}`);
  try {
    if (asked) window.sessionStorage.setItem("hearth.noplugins", "1");
    return window.sessionStorage.getItem("hearth.noplugins") === "1";
  } catch { return asked; }
})() };

/** `hearth.kiosk`: on a bridge's screen, its output and its bridge (from `screen`, or the
 *  bridge part of a `br:<bridge>:<card>` output); null elsewhere. */
function kioskInfo() {
  if (!KIOSK) return null;
  const fromOutput = /^br:([^:]+):/.exec(KIOSK.output || "")?.[1] || null;
  return { output: KIOSK.output || null, bridge: KIOSK.screen || fromOutput };
}

/** Whether a running plugin was allowed a permission (built-in parts: everything). */
function pluginMay(owner, perm) {
  if (!owner || owner === "core") return true;
  return !!PLUG.loaded.get(owner)?.permissions?.includes(perm);
}

/** `hearth.audio`: a zone's live analysis as async iterators of frames (timed to what is
 *  heard). spectrum frames: { bands, centers, levels }; waveform frames: { left, right, rate }. */
function pluginAudio(perms) {
  const stream = (zoneId, pcm) => {
    const queue = [], waiting = [];
    let centers = null, rate = 48000, done = false;
    const ws = new WebSocket(`${location.protocol === "https:" ? "wss" : "ws"}://${location.host}/api/zones/${encodeURIComponent(zoneId)}/spectrum${pcm ? "?pcm=1" : ""}`);
    const push = (v) => { const w = waiting.shift(); if (w) w({ value: v, done: false }); else { queue.push(v); if (queue.length > 8) queue.shift(); } };
    const end = () => { done = true; for (const w of waiting.splice(0)) w({ value: undefined, done: true }); };
    ws.onmessage = (ev) => {
      let m; try { m = JSON.parse(ev.data); } catch { return; }
      if (m.type === "init") { rate = m.rate; centers = m.edges.slice(0, -1).map((lo, i) => Math.sqrt(lo * m.edges[i + 1])); return; }
      if (m.type !== "frame") return;
      if (pcm) {
        const b = typeof m.pcm === "string" ? pcmBytes(m.pcm) : null;
        if (b && b.length === m.pcm_samples * 2) push({ left: b.subarray(0, m.pcm_samples), right: b.subarray(m.pcm_samples), rate });
      } else push({ bands: m.bands, centers, levels: { rms: m.ch_rms_db, peak: m.ch_peak_db }, rate });
    };
    ws.onclose = end;
    ws.onerror = end;
    const close = () => { try { ws.close(); } catch { /* closed */ } end(); return Promise.resolve({ value: undefined, done: true }); };
    return {
      [Symbol.asyncIterator]() { return this; },
      next: () => (queue.length ? Promise.resolve({ value: queue.shift(), done: false }) : done ? Promise.resolve({ value: undefined, done: true }) : new Promise((r) => waiting.push(r))),
      return: close,
      close,
    };
  };
  const spec = perms?.includes("audio.spectrum"), wave = perms?.includes("audio.waveform");
  if (!spec && !wave) return null;
  return Object.freeze({
    spectrum: spec ? (zoneId) => stream(zoneId, false) : undefined,
    waveform: wave ? (zoneId) => stream(zoneId, true) : undefined,
  });
}

/** A plugin's own values (`hearth.storage`): per person and shared, kept on the server. */
function pluginStorage(id, perms) {
  if (!perms?.includes("storage")) return null;
  const url = (sc, k) => `/plugins/${id}/storage/${sc}${k === undefined ? "" : `/${encodeURIComponent(k)}`}`;
  const scope = (sc) => Object.freeze({
    get: async (k) => (await api(url(sc, k))).value,
    set: (k, value) => api(url(sc, k), { method: "PUT", body: { value } }),
    delete: (k) => api(url(sc, k), { method: "DELETE" }),
    keys: async () => (await api(url(sc))).keys,
  });
  return Object.freeze({ user: scope("user"), shared: scope("shared") });
}

/** Run the plugins this person may use (and stop those switched off or changed). */
function loadPlugins() {
  if (PLUG.safe) return Promise.resolve();
  PLUG.queue = PLUG.queue.then(loadPluginsNow, loadPluginsNow);
  return PLUG.queue;
}
async function loadPluginsNow() {
  // not through api(): before logging in this isn't allowed, and that mustn't open the login
  let list;
  try {
    const r = await fetch("/api/plugins/active");
    if (!r.ok) return;
    const j = await r.json();
    list = j.plugins || [];
    setBuiltinsOff(j.builtins_off);
  } catch { return; }
  const want = new Map(list.map((p) => [p.id, p]));
  const stop = (id) => {
    try { PLUG.mods.get(id)?.deactivate?.(); } catch (e) { Plugins.reportError(id, e); }
    deactivatePlugin(id);
    PLUG.loaded.delete(id);
    PLUG.mods.delete(id);
  };
  for (const id of [...PLUG.loaded.keys()]) if (!want.has(id)) stop(id);
  for (const p of list) {
    if (JSON.stringify(PLUG.loaded.get(p.id)) === JSON.stringify(p)) continue;
    if (PLUG.loaded.has(p.id)) stop(p.id);
    PLUG.loaded.set(p.id, p);
    try {
      const load = window.hearthImport || ((u) => import(u));
      const mod = await load(`${p.entry}?v=${encodeURIComponent(p.version)}`);
      if (typeof mod.activate !== "function") throw new Error("its module has no activate(hearth)");
      PLUG.mods.set(p.id, mod);
      await activatePlugin(p.id, mod.activate, { settings: { values: () => ({ ...(PLUG.loaded.get(p.id)?.settings || {}) }) }, storage: pluginStorage(p.id, p.permissions), audio: pluginAudio(p.permissions), kiosk: kioskInfo() });
    } catch (e) {
      Plugins.reportError(p.id, e);
      deactivatePlugin(p.id);
    }
  }
}

/** Settings → Plugins: what is installed, switching on (approving what a plugin asks for),
 *  who may use it, its settings, uploading and removing. */
function settingsPlugins() {
  const box = h("div", { class: "settings-group plugins-settings" }, h("div", { class: "muted small" }, "Loading…"));
  // the page is redrawn often (zones and devices change): draw what was read last at once
  const paint = (r) => {
    const file = h("input", { type: "file", accept: ".zip,application/zip", hidden: true, "aria-label": "Plugin .zip file" });
    file.addEventListener("change", async () => {
      const f = file.files?.[0];
      file.value = "";
      if (f) await uploadPlugin(await f.arrayBuffer(), draw);
    });
    fillWith(box, 
      h("div", { class: "section-title" }, "Plugins"),
      h("p", { class: "muted small", style: { maxWidth: "680px", margin: "-6px 0 12px" } },
        `Plugins add pages, buttons and views to Hearth. Install one by putting its folder into “${r.dir}”, or upload its .zip here. A plugin starts switched off; switching it on approves what it asks for. Plugins run in everyone's browser with the app's rights: install only plugins you trust. If one breaks the app, open Hearth with #/?noplugins to start without plugins.`),
      h("div", { class: "actions", style: { marginBottom: "12px" } },
        h("button", { class: "btn small", "data-action": "upload-plugin", onclick: () => file.click() }, icon("plus"), "Upload .zip"), file,
        h("a", { class: "btn ghost small plugins-docs", href: "https://github.com/RomanoZumbe/Hearth/tree/main/docs/plugins", target: "_blank", rel: "noopener noreferrer" }, "Writing plugins"),
        PLUG.safe ? h("span", { class: "muted small plugins-safe" }, "Safe mode: plugins are off in this tab.") : null),
      ...(r.plugins.length ? r.plugins.map((p) => pluginRow(p, draw)) : [h("p", { class: "muted plugins-empty" }, "No plugins installed.")]),
      r.builtins?.length ? h("div", { class: "section-title", style: { marginTop: "18px" } }, "Built into Hearth") : null,
      r.builtins?.length ? h("p", { class: "muted small", style: { maxWidth: "680px", margin: "-6px 0 12px" } },
        "Parts of Hearth you can switch off when you don't use them. Their pages and buttons disappear and their background work stops; what they saved stays.") : null,
      ...(r.builtins || []).map((b) => builtinRow(b, draw)));
  };
  const draw = async () => {
    try { PLUG.admin = await api("/plugins"); } catch (e) { box.replaceChildren(h("p", { class: "muted" }, e.message)); return; }
    if (box.isConnected || !box.parentNode) paint(PLUG.admin);
  };
  if (PLUG.admin) paint(PLUG.admin);
  draw();
  return box;
}

function builtinRow(b, redraw) {
  const sw = h("input", { type: "checkbox", checked: !!b.enabled, "aria-label": `${b.name}: on` });
  sw.addEventListener("change", async () => {
    const r = await attempt(() => api(`/plugins/${b.id}`, { method: "PUT", body: { enabled: sw.checked } }),
      `${b.name} switched ${sw.checked ? "on" : "off"}${b.restart ? ": fully after Hearth restarts" : ""}`);
    if (!r) sw.checked = !sw.checked;
    redraw();
  });
  return h("div", { class: "device-row plugin-row builtin-row", "data-plugin": b.id },
    h("div", { class: "grow" },
      h("div", { style: { fontWeight: 600 } }, b.name),
      h("div", { class: "small muted" }, b.description, b.restart ? " Some of it starts with Hearth: switching takes full effect after a restart." : "")),
    h("label", { class: "switch", title: b.enabled ? "On" : "Off" }, sw, h("span", { class: "track" })));
}

function pluginRow(p, redraw) {
  const put = async (body, msg) => { const r = await attempt(() => api(`/plugins/${p.id}`, { method: "PUT", body }), msg); if (r) redraw(); return r; };
  const sw = h("input", { type: "checkbox", checked: !!p.enabled, disabled: !!p.error, "aria-label": `${p.name}: on` });
  sw.addEventListener("change", () => {
    if (!sw.checked) return put({ enabled: false }, `${p.name} switched off`);
    if (p.missing?.length) {
      sw.checked = false;
      return approvePlugin(p, p.permissions.filter((x) => p.missing.includes(x.id)), () => put({ approve: p.permissions.map((x) => x.id), enabled: true }, `${p.name} switched on`));
    }
    put({ enabled: true }, `${p.name} switched on`);
  });
  const err = p.error || (p.enabled ? Plugins.lastError(p.id) : null);
  const role = (k, label) => {
    const cb = h("input", { type: "checkbox", checked: !!p.roles?.[k], "data-role": k, "aria-label": `${p.name}: ${label} may use it` });
    cb.addEventListener("change", () => put({ roles: { [k]: cb.checked } }, "Saved"));
    return h("label", { class: "plugin-role" }, cb, ` ${label}`);
  };
  return h("div", { class: "device-row plugin-row", "data-plugin": p.id },
    h("div", { class: "grow" },
      h("div", { style: { fontWeight: 600 } }, p.name, p.version ? h("span", { class: "muted small" }, ` ${p.version}`) : null),
      p.description ? h("div", { class: "small muted" }, p.description) : null,
      p.permissions?.length ? h("div", { class: "small muted plugin-perms" }, `Asks to: ${p.permissions.map((x) => x.text.charAt(0).toLowerCase() + x.text.slice(1)).join("; ")}.`) : null,
      p.backend ? pluginBackendLine(p) : null,
      p.devices?.serial?.length ? pluginDevices(p) : null,
      err ? h("div", { class: "small zp-warn plugin-error" }, err) : null,
      p.backend_error ? h("div", { class: "small zp-warn plugin-backend-error" }, `Server part: ${p.backend_error}`) : null,
      p.backend_log?.length ? h("details", { class: "plugin-log" }, h("summary", { class: "small" }, "Log"),
        h("pre", { class: "small muted", style: { whiteSpace: "pre-wrap", maxHeight: "12em", overflow: "auto" } }, p.backend_log.slice(-20).join("\n"))) : null,
      p.error ? null : h("div", { class: "small plugin-roles" }, "Who may use it: admins,", role("user", "users"), role("listener", "listeners")),
      !p.error && p.settings_schema?.length ? pluginSettingsForm(p, put) : null),
    h("label", { class: "switch", title: p.enabled ? "On" : "Off" }, sw, h("span", { class: "track" })),
    h("button", { class: "icon-btn sm", title: `Remove ${p.name}`, "aria-label": `Remove ${p.name}`, "data-action": "remove-plugin", onclick: () => removePlugin(p, redraw) }, icon("x")));
}

/** The USB devices a plugin names (on bridges), which are plugged in now, and how a firmware
 *  update goes. */
const FLASH_STATES = { requested: "Update requested", downloading: "Sending the firmware", connecting: "Connecting", writing: "Writing the firmware", verifying: "Checking", done: "Firmware updated", failed: "Update failed" };
function pluginDevices(p) {
  const s = p.serial || { devices: [], flashes: [] };
  const flashLine = (f) => {
    const pct = f.total ? Math.min(100, Math.round((f.done / f.total) * 100)) : 0;
    const busy = !["done", "failed"].includes(f.state);
    return h("div", { class: `small plugin-flash${f.state === "failed" ? " zp-warn" : ""}`, "data-device": f.device, "data-state": f.state },
      `${FLASH_STATES[f.state] || f.state}${busy && f.state === "writing" ? ` · ${pct} %` : ""}${f.message ? ` · ${f.message}` : ""}`,
      busy ? h("progress", { max: 100, value: pct, "aria-label": "Firmware update" }) : null);
  };
  return h("div", { class: "small muted plugin-devices" },
    `USB devices it uses on bridges: ${p.devices.serial.join(", ")}.`,
    p.enabled
      ? (s.devices.length
        ? s.devices.map((d) => h("div", { class: "plugin-device", "data-device": d.id },
          `${d.product || d.id} on ${d.bridge_name || d.bridge} (${d.port})${d.open_by ? " · in use" : ""}`,
          ...s.flashes.filter((f) => f.device === d.id).map(flashLine)))
        : [h("div", { class: "plugin-device none" }, "None plugged in.")])
      : null,
    ...s.flashes.filter((f) => !s.devices.some((d) => d.id === f.device)).map(flashLine));
}
/** Settings → Plugins again after a plugin or device event: at most every 0.4 s, and only while
 *  that tab is still the one shown (events can come in bursts). */
function redrawPluginsTab() {
  clearTimeout(redrawPluginsTab.timer);
  redrawPluginsTab.timer = setTimeout(() => {
    if (route().name === "settings" && route().arg === "plugins") renderSettings();
  }, 400);
}

/** A plugin's server part (WASM, plugins plan phase 4): running or not, what it handled. */
function pluginBackendLine(p) {
  const st = p.backend_status || {};
  if (!p.enabled) return h("div", { class: "small muted plugin-backend" }, "Has a server part (runs while it is on).");
  if (!st.running) return h("div", { class: "small muted plugin-backend" }, "Server part: not running.");
  const bits = [`${st.events || 0} events`, `${st.calls || 0} calls`];
  if (st.dropped) bits.push(`${st.dropped} events dropped (too slow)`);
  return h("div", { class: "small muted plugin-backend", "data-running": "1" }, `Server part running · ${bits.join(" · ")}`);
}

/** A plugin's settings form, built from its typed settings. */
function pluginSettingsForm(p, put) {
  const fields = p.settings_schema.map((d) => {
    const v = p.settings[d.key];
    let input;
    if (d.kind === "bool") input = h("input", { type: "checkbox", checked: !!v });
    else if (d.kind === "num") input = h("input", { type: "number", class: "rename-input", value: v, min: d.min ?? "", max: d.max ?? "", step: "any" });
    else if (d.kind === "choice") input = h("select", {}, d.options.map(([val, label]) => h("option", { value: val, selected: val === v }, label)));
    else if ((d.lines || 1) > 1) input = h("textarea", { class: "rename-input", rows: d.lines, maxlength: d.max_len }, v);
    else input = h("input", { class: "rename-input", value: v, maxlength: d.max_len });
    input.dataset.setting = d.key;
    input.setAttribute("aria-label", d.label);
    const read = () => (d.kind === "bool" ? input.checked : d.kind === "num" ? Number(input.value) : input.value);
    return { d, input, read, row: h("label", { class: "plugin-setting" }, h("span", { class: "small" }, d.label), input) };
  });
  const save = () => put({ settings: Object.fromEntries(fields.map((f) => [f.d.key, f.read()])) }, "Settings saved");
  return h("details", { class: "plugin-settings" }, h("summary", { class: "small" }, "Settings"),
    h("div", { class: "plugin-setting-list" }, fields.map((f) => f.row)),
    h("button", { class: "btn small primary", "data-action": "save-plugin-settings", onclick: save }, "Save"));
}

/** Ask an admin to approve what a plugin asks for. */
function approvePlugin(p, perms, onAllow) {
  modal((panel) => {
    panel.classList.add("plugin-approve");
    panel.append(h("h2", {}, `Switch on ${p.name}?`),
      h("p", { class: "muted" }, "It asks to:"),
      h("ul", {}, perms.map((x) => h("li", { "data-perm": x.id }, x.text))),
      h("p", { class: "muted small" }, "Its pages run in everyone's browser with the app's rights."),
      h("div", { class: "cv-actions" }, h("span", { class: "spacer" }),
        h("button", { class: "btn ghost", onclick: closeModal }, "Cancel"),
        h("button", { class: "btn primary", "data-action": "approve-plugin", onclick: () => { closeModal(); onAllow(); } }, "Allow and switch on")));
  });
}

async function uploadPlugin(bytes, redraw) {
  try {
    const res = await fetch("/api/plugins", { method: "POST", headers: { "content-type": "application/zip" }, body: bytes });
    const r = await res.json().catch(() => ({}));
    if (!res.ok) throw new Error(r.error || `${res.status} ${res.statusText}`);
    const p = r.plugin;
    toast(`${p.name} ${p.version} installed`);
    await redraw();
    if (r.new_permissions?.length && p.compatible) {
      approvePlugin(p, p.permissions.filter((x) => r.new_permissions.includes(x.id)), async () => {
        if (await attempt(() => api(`/plugins/${p.id}`, { method: "PUT", body: { approve: p.permissions.map((x) => x.id), enabled: true } }), `${p.name} switched on`)) redraw();
      });
    }
  } catch (e) { toast(e.message, true); }
}

function removePlugin(p, redraw) {
  modal((panel) => {
    const keep = h("input", { type: "checkbox", checked: true, "aria-label": "Keep its data" });
    panel.append(h("h2", {}, `Remove ${p.name}?`),
      h("p", { class: "muted" }, "Its files are deleted from the plugins folder."),
      h("label", { class: "small" }, keep, " Keep what it stored (for installing it again)"),
      h("div", { class: "cv-actions" }, h("span", { class: "spacer" }),
        h("button", { class: "btn ghost", onclick: closeModal }, "Cancel"),
        h("button", { class: "btn danger", "data-action": "confirm-remove-plugin", onclick: async () => {
          closeModal();
          if (await attempt(() => api(`/plugins/${p.id}?keep_data=${keep.checked}`, { method: "DELETE" }), `${p.name} removed`)) redraw();
        } }, "Remove")));
  });
}

/** Users → Permissions: one row per plugin, who may use it (admins always). */
function pluginRoleRows() {
  const rows = h("tbody", { class: "pm-plugins" });
  api("/plugins").then((r) => {
    rows.replaceChildren(...r.plugins.filter((p) => !p.error).map((p) => {
      const cell = (k, label) => {
        const cb = h("input", { type: "checkbox", checked: !!p.roles?.[k], "aria-label": `${label}: plugin ${p.name}`, "data-plugin-role": k });
        cb.addEventListener("change", () => attempt(() => api(`/plugins/${p.id}`, { method: "PUT", body: { roles: { [k]: cb.checked } } }), "Permissions saved"));
        return h("td", { class: "pm-cell" }, cb);
      };
      return h("tr", { "data-plugin": p.id }, h("td", {}, `Plugin: ${p.name}`), h("td", { class: "pm-cell" }, h("input", { type: "checkbox", checked: true, disabled: true, "aria-label": `Admins: plugin ${p.name}` })), cell("user", "Users"), cell("listener", "Listeners"));
    }));
  }).catch(() => {});
  return rows;
}

/** Something was registered or removed: the nav, the player bar and pages that show plugin
 *  content follow. */
function pluginsChanged() {
  applyLayout(false);
  renderPlayer();
  if (["p", "settings", "now", "album", "artist", "queue"].includes(route().name)) { NP.key = null; render(); }
}

Plugins.setHost({ h, icon, toast, modal, menu: popover, render: () => { NP.key = null; render(); }, api: pluginApi, zone: () => currentZone() });
window.hearthPlugins = { activate: activatePlugin, deactivate: deactivatePlugin, owners: () => [...Plugins.owners()], error: Plugins.lastError };
buildPlayer();
wire();
renderPlayer();
setTimeout(() => Plugins.onChange(pluginsChanged), 0); // registrations before start need no redraw
if (PLUG.safe) setTimeout(() => toast("Safe mode: plugins are off in this tab"), 800);
applyGridSize();
applyLayout();
if (!location.hash || location.hash === "#" || location.hash === "#/") history.replaceState(null, "", `#/${startPage()}`);
(() => { // icons of the stored theme, before the theme list is loaded
  try {
    const t = JSON.parse(localStorage.getItem(THEME_KEY) || "null");
    IC.themeSet = t?.attrs?.icons || "";
    IC.themeId = t?.id ? String(t.id).split(":")[0] : "";
  } catch { /* no stored theme */ }
  refreshIcons();
})();
/// Kiosk: select the zone that holds the bridge's output (its id changes when it is grouped).
function kioskFollow() {
  if (!KIOSK?.output) return;
  const z = [...S.zones.values()].find((z) => z.outputs.some((o) => o.id === KIOSK.output));
  if (z && S.zoneId !== z.id) {
    S.zoneId = z.id;
    store.set("hearth.zone", z.id);
    rerenderIfZoneDependent();
  }
}

/// The web app's files as they are now (their ETags): when they change, a kiosk reloads itself.
const KIOSK_FILES = ["/", "/app.js", "/plugins.js", "/vu.js", "/wave.js", "/app.css", "/look.css"];
async function kioskStamp() {
  try {
    const r = await Promise.all(KIOSK_FILES.map((f) => fetch(f, { method: "HEAD", cache: "no-store" })));
    return r.every((x) => x.ok) ? r.map((x) => x.headers.get("etag") || x.headers.get("last-modified") || "").join("|") : null;
  } catch { return null; } // the server is away: check again later
}
let kioskLoaded = null;
async function kioskCheckUpdate() {
  const now = await kioskStamp();
  if (!now) return;
  if (!kioskLoaded) { kioskLoaded = now; return; }
  if (now !== kioskLoaded) (window.hearthReload || (() => location.reload()))();
}

/// A bridge's screen: take its view and appliance look from the server (and again whenever
/// bridges change), without reloading the page.
async function kioskScreen() {
  if (!KIOSK?.screen) return;
  let b;
  try { b = (await api("/bridges")).find((x) => x.id === KIOSK.screen); } catch { return; }
  if (!b) return;
  const d = b.display || {};
  const view = ["cover", "vu"].includes(d.view) ? d.view : null, appliance = d.appliance !== false;
  if (view === KIOSK.view && appliance === KIOSK.appliance) return;
  KIOSK.view = view;
  KIOSK.appliance = appliance;
  document.documentElement.classList.toggle("appliance", appliance);
  if (route().name === "now") { NP.key = null; render(); }
}

function kioskStart() {
  document.documentElement.classList.add("kiosk");
  document.documentElement.classList.toggle("appliance", KIOSK.appliance);
  kioskScreen();
  kioskCheckUpdate();
  setInterval(kioskCheckUpdate, KIOSK.updateMs);
  const home = () => {
    if (route().name !== "now") location.hash = "#/now";
    if (!document.documentElement.classList.contains("np-expanded")) setTimeout(() => npSetExpanded(true), 0);
  };
  home();
  // hearth:input: someone used the screen another way (a knob moving the focus, hearth.ui.focus)
  for (const ev of ["pointerdown", "keydown", "touchstart", "wheel", "hearth:input"]) addEventListener(ev, () => { KIOSK.lastTouch = Date.now(); }, { passive: true, capture: true });
  // back to Now Playing, expanded, after a while without a touch
  setInterval(() => {
    const away = route().name !== "now" || !document.documentElement.classList.contains("np-expanded");
    if (away && Date.now() - KIOSK.lastTouch > KIOSK.idleMs) {
      document.querySelector(".backdrop")?.click();
      home();
    }
  }, 1000);
}

/// Log in with the bridge's kiosk token, then drop it from the address.
async function kioskLogin() {
  try {
    await fetch("/api/login", { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ key: KIOSK.token }) });
  } catch { /* the server is still starting; the login screen will show */ }
  const q = new URLSearchParams(location.search);
  q.delete("token");
  try { history.replaceState(null, "", `${location.pathname}?${q}${location.hash}`); } catch { /* ignore */ }
}

const boot = () => {
  applyNpColors();
  loadMedia();
  loadCoverVersions();
  if (KIOSK) kioskStart();
  loadMe().then(maybeOpenSetup);
  render();
  connect();
};

// ---------- first-run setup and the music folders (release plan, phase 2) ----------
/// A fresh server (nothing set up, no music) opens the setup wizard once, for admins, not on
/// kiosk screens or in the Android app; Settings → About and updates opens it again.
async function maybeOpenSetup() {
  if (KIOSK || window.HearthApp || !ME.admin || (ME.mode === "users" && !ME.who)) return;
  if (route().name === "setup") return;
  try {
    const st = await api("/setup/state");
    if (!st.done) location.hash = "#/setup";
  } catch { /* an older server, or not allowed */ }
}

const SETUP = { step: 0, state: null, folders: null, browse: null };
const SETUP_STEPS = [["admin", "Admin"], ["music", "Music"], ["name", "Name"], ["speakers", "Speakers"], ["phones", "Phones & apps"], ["done", "Done"]];

async function renderSetup() {
  SETUP.state = await api("/setup/state").catch(() => ({}));
  const step = SETUP_STEPS[Math.min(SETUP.step, SETUP_STEPS.length - 1)][0];
  const go = (n) => { SETUP.step = Math.max(0, Math.min(SETUP_STEPS.length - 1, n)); renderSetup(); };
  const finish = async () => {
    await api("/setup/done", { method: "POST" }).catch(() => {});
    SETUP.step = 0;
    location.hash = "#/albums";
  };
  const steps = h("ol", { class: "setup-steps" }, SETUP_STEPS.map(([id, label], i) =>
    h("li", { class: `${i === SETUP.step ? "on" : ""}${i < SETUP.step ? " past" : ""}`, "data-step": id }, label)));
  const body = h("div", { class: "setup-body", "data-step": step });
  const nav = h("div", { class: "setup-nav" },
    SETUP.step > 0 ? h("button", { class: "btn ghost", "data-action": "back", onclick: () => go(SETUP.step - 1) }, "Back") : null,
    h("span", { class: "spacer" }),
    step !== "done" ? h("button", { class: "btn ghost small", "data-action": "skip", title: "Close the setup; Settings → About and updates opens it again", onclick: finish }, "Skip setup") : null,
    step !== "done" ? h("button", { class: "btn primary", "data-action": "next", onclick: () => go(SETUP.step + 1) }, "Next") : h("button", { class: "btn primary", "data-action": "finish", onclick: finish }, "Start listening"));
  const fill = { admin: setupAdmin, music: setupMusic, name: setupName, speakers: setupSpeakers, phones: setupPhones, done: setupDone }[step];
  show(h("div", { class: "setup-view" },
    h("div", { class: "view-head" }, h("svg", { class: "setup-flame" }, h("use", { href: "#i-flame" })), h("h1", {}, "Set up Hearth")),
    steps, body, nav));
  await fill(body, go);
}

function setupAdmin(body) {
  if (ME.mode === "users") {
    body.append(h("h2", {}, "Admin account"), h("p", { class: "muted" }, `Logins are on${meUser() ? `: you're ${meUser().name}` : ""}. People and their roles are in Settings → Users and roles.`));
    return;
  }
  const name = h("input", { class: "rename-input", placeholder: "Your name", autocomplete: "username", "aria-label": "Name", "data-field": "name" });
  const pw = h("input", { class: "rename-input", type: "password", placeholder: "Password (6 characters or more)", autocomplete: "new-password", "aria-label": "Password", "data-field": "password" });
  const err = h("div", { class: "small setup-err" });
  body.append(h("h2", {}, "Admin account"),
    h("p", { class: "muted" }, "Without accounts, everyone on your network can use and change Hearth. With an admin account, people log in, and you decide what others may do. You can also add one later (Settings → Users and roles)."),
    h("div", { class: "setup-form" }, name, pw,
      h("button", { class: "btn small", "data-action": "create-admin", onclick: async () => {
        err.textContent = "";
        const r = await fetch("/api/setup", { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ name: name.value.trim(), password: pw.value }) });
        if (!r.ok) { err.textContent = (await r.json().catch(() => ({}))).error || "That didn't work."; return; }
        await refreshMe();
        applyCaps();
        renderUserMenu();
        toast(`Welcome, ${name.value.trim()}: logins are on`);
        SETUP.step = 1;
        renderSetup();
      } }, "Create admin")),
    err, h("p", { class: "small muted" }, "Or press Next to keep Hearth open for everyone on your network."));
}

/// The music folders: a list (from the config, added here), and a browser of the server's folders.
async function setupMusic(body) {
  body.append(h("h2", {}, "Music"), h("p", { class: "muted" }, "Where is your music? Pick one or more folders on the server; Hearth reads them (it never changes your files unless you edit tags) and keeps watching them."));
  body.append(musicFolders());
}

function musicFolders() {
  const box = h("div", { class: "music-folders" });
  const list = h("div", { class: "folder-list" });
  const browser = h("div", { class: "folder-browser" });
  const draw = async () => {
    let r;
    try { r = await api("/library/folders"); } catch (e) { list.replaceChildren(h("p", { class: "muted" }, e.message)); return; }
    list.replaceChildren(...(r.folders.length ? r.folders.map((f) => h("div", { class: "device-row folder-row", "data-path": f.path, "data-source": f.source },
      icon("album"),
      h("div", { class: "grow" }, h("div", { class: "ellipsis", style: { fontWeight: 600 } }, f.path),
        h("div", { class: "small muted" }, f.source === "config" ? "from the config (hearth.toml or HEARTH_MUSIC)" : "added here", f.readable ? "" : " · can't be read now")),
      f.source === "added" ? h("button", { class: "btn ghost small", "data-action": "remove-folder", onclick: async () => {
        if (!confirm(`Stop using ${f.path}? Its tracks leave the library (the files stay).`)) return;
        if (await attempt(() => api("/library/folders", { method: "DELETE", body: { path: f.path } }), "Folder removed")) draw();
      } }, "Remove") : null))
      : [h("p", { class: "muted folders-none" }, "No music folder yet.")]));
  };
  const open = async (path) => {
    let r;
    try { r = await api(`/library/browse${path ? `?path=${encodeURIComponent(path)}` : ""}`); } catch (e) { browser.replaceChildren(h("p", { class: "muted" }, e.message)); return; }
    browser.replaceChildren(
      h("div", { class: "folder-here" },
        r.parent ? h("button", { class: "btn ghost small", "data-action": "up", onclick: () => open(r.parent) }, "Up") : r.path ? h("button", { class: "btn ghost small", "data-action": "up", onclick: () => open("") }, "Up") : null,
        h("span", { class: "grow ellipsis small" }, r.path || "Choose a starting point"),
        r.path ? h("button", { class: "btn small primary", "data-action": "add-folder", onclick: async () => {
          const res = await attempt(() => api("/library/folders", { method: "PUT", body: { path: r.path } }), "Folder added: scanning");
          if (res) draw();
        } }, "Use this folder") : null),
      h("div", { class: "folder-dirs" }, r.dirs.length ? r.dirs.map((d) => h("button", { class: "folder-dir", "data-path": d.path, onclick: () => open(d.path) }, icon("chevron"), h("span", { class: "ellipsis" }, d.name)))
        : h("p", { class: "small muted" }, "No folders in here.")));
  };
  box.append(list, h("div", { class: "section-title" }, "Add a folder"), browser);
  draw();
  open("");
  return box;
}

async function setupName(body) {
  const input = h("input", { class: "rename-input", maxlength: 60, value: SETUP.state?.name || "Hearth", "aria-label": "Server name", "data-field": "server-name" });
  body.append(h("h2", {}, "Name"), h("p", { class: "muted" }, "How Hearth shows up on your network: in apps, Home Assistant and on other speakers' screens."),
    h("div", { class: "setup-form" }, input,
      h("button", { class: "btn small", "data-action": "save-name", onclick: () => attempt(() => api("/setup/name", { method: "PUT", body: { name: input.value } }), "Saved: from the next start") }, "Save")));
}

/// The speakers Hearth found: names only (nothing plays).
async function setupSpeakers(body) {
  const outs = await api("/outputs").catch(() => []);
  body.append(h("h2", {}, "Speakers"),
    h("p", { class: "muted" }, "These are the speakers Hearth found so far. More appear as they're found (Sonos, Chromecast, network players, Hearth bridges); Settings → Speakers manages them."),
    h("div", { class: "setup-speakers" }, outs.length ? outs.map((o) => h("div", { class: "device-row", "data-output": o.id }, icon("speaker"),
      h("div", { class: "grow" }, h("div", { style: { fontWeight: 600 } }, o.name), h("div", { class: "small muted" }, o.kind))))
      : h("p", { class: "muted" }, "None yet. A Raspberry Pi with the Hearth image, the Android app, or this browser (Settings → This device) can be one.")));
}

function setupPhones(body) {
  const st = SETUP.state || {};
  const https = st.https_port ? `https://${location.hostname}:${st.https_port}/` : null;
  body.append(h("h2", {}, "Phones & apps"),
    h("ul", { class: "setup-list" },
      h("li", {}, "Open ", h("code", {}, location.origin), " on any phone or computer in your network."),
      h("li", {}, https ? ["Some features (this browser as a speaker, Spotify login, measuring with a phone) need ", h("a", { href: https }, https), " (your browser asks once about the certificate)."]
        : "Some features (this browser as a speaker, Spotify login, measuring with a phone) need https: set https_listen in the config."),
      h("li", {}, "The Android app: ", h("a", { href: `/app/hearth.apk?t=${Date.now()}` }, "download it here"), " when the server offers it, or from the GitHub release."),
      h("li", {}, "Home Assistant: install the Hearth integration via HACS; it finds this server by itself.")));
}

function setupDone(body) {
  const st = SETUP.state || {};
  body.append(h("h2", {}, "Ready"),
    h("p", { class: "muted" }, st.music_dirs ? `Hearth is reading your music (${st.tracks || 0} tracks so far); albums appear as they're found.` : "No music folder yet: you can add one later in Settings → Music folders."));
}

function settingsLibrary() {
  return [h("div", { class: "section-title" }, "Music folders"),
    h("p", { class: "muted small", style: { maxWidth: "720px" } }, "Hearth reads these folders and watches them for changes. Folders from the config file or HEARTH_MUSIC are changed there; the others here."),
    musicFolders(),
    h("div", { class: "actions" }, h("button", { class: "btn small", "data-action": "rescan", onclick: () => attempt(() => post("/library/scan"), "Scanning the library") }, "Scan now")),
    h("div", { class: "section-title" }, "Sound analysis"),
    analysisProgress()];
}

/** How far the background audio analysis (loudness, waveform, tempo, key, energy, moods) has
 *  got; refreshed while the tab is open. */
function analysisProgress() {
  const box = h("p", { class: "small muted analysis-progress", style: { maxWidth: "720px" } }, "…");
  const paint = () => api("/status").then((st) => {
    const a = st.analysis || { analysed: 0, total: 0 };
    const done = a.total > 0 && a.analysed >= a.total;
    box.textContent = a.total === 0
      ? "No tracks yet."
      : done
        ? `All ${a.total} tracks analysed: loudness, waveform, tempo, key, energy and moods.`
        : `${a.analysed} of ${a.total} tracks analysed. Hearth works through the rest in the background, without disturbing playback (tempo, key, energy and moods become searchable as it goes).`;
    box.dataset.done = done ? "1" : "0";
    if (!done && box.isConnected !== false) setTimeout(() => { if (box.isConnected) paint(); }, 10_000);
  }).catch(() => {});
  paint();
  return box;
}

/** Settings → About and updates (release plan, phases 1–2): which Hearth this is (release builds show the
 *  plain version, 0.9.0; other builds the build they come from, 0.9.0-dev+<commit>), the
 *  library, the protocol and plugin API numbers, and the setup wizard for admins. */
function settingsAbout() {
  const box = h("div", { class: "about-hearth" });
  const row = (label, value, key) => h("div", { class: "device-row about-row" }, h("div", { class: "grow", style: { fontWeight: 600 } }, label), h("div", { class: "small muted", "data-about": key }, value ?? "–"));
  const link = (href, text) => h("a", { href, target: "_blank", rel: "noopener noreferrer", style: { color: "var(--accent)" } }, text);
  api("/status").then((st) => box.replaceChildren(...[
    h("div", { class: "section-title" }, "About Hearth"),
    h("div", { class: "settings-about" },
      row("Version", st.version ? `${st.version}${st.release ? "" : " (development build)"}` : null, "version"),
      row("Server name", st.server_name, "server name"),
      row("Library", st.library ? `${st.library.tracks} tracks · ${st.library.albums} albums · ${st.library.artists} artists` : null, "library"),
      st.protocol != null ? row("Bridge protocol", `version ${st.protocol}`, "bridge protocol") : null,
      st.plugin_api != null ? row("Plugin API", `version ${st.plugin_api}`, "plugin api") : null),
    ME.admin ? h("div", { class: "actions" }, h("button", { class: "btn small", "data-action": "open-setup", onclick: () => { SETUP.step = 0; location.hash = "#/setup"; } }, "Open the setup")) : null,
    h("p", { class: "small muted" }, "Hearth uses one version for the server, the bridges, the web app, the Android app and the Home Assistant integration. ",
      link("https://github.com/RomanoZumbe/Hearth/blob/main/CHANGELOG.md", "What changed"), " · ",
      link("https://github.com/RomanoZumbe/Hearth/blob/main/docs/releases.md", "Versions and releases"), " · ",
      link("https://github.com/RomanoZumbe/Hearth", "Hearth on GitHub")),
    ME.admin ? updatesCard(link) : null,
  ].filter(Boolean))).catch((e) => box.replaceChildren(h("p", { class: "muted" }, e.message)));
  return box;
}

/** Settings → About and updates, for admins (release plan, phase 7): whether a newer Hearth is out (a daily
 *  look at the GitHub releases, which can be switched off), how to update this kind of install,
 *  and the bridge builds taken from this version's release. */
function updatesCard(link) {
  const box = h("div", { class: "settings-group updates", "data-updates": "" });
  const paint = (u) => {
    const head = !u.enabled
      ? h("p", { class: "small muted", "data-update": "off" }, u.config_off ? "Update checks are switched off in the server's config (update_check)." : "Update checks are off.")
      : u.available
        ? h("div", { "data-update": "available" },
          h("div", { style: { fontWeight: 600 } }, `Hearth ${u.latest.version} is available`),
          h("div", { class: "small muted" }, `${u.latest.name}${u.latest.prerelease ? " · pre-release" : ""} · `, link(u.latest.url, "Release page")))
        : h("p", { class: "small muted", "data-update": u.error ? "error" : u.checked ? "current" : "unchecked" },
          u.error ? `The last check failed: ${u.error}` : u.checked ? `Hearth ${u.current} is up to date (checked ${new Date(u.checked).toLocaleString()}).` : "Not checked yet.");
    const notes = u.available && u.latest.notes ? h("details", {}, h("summary", { class: "small" }, "What's new"), h("pre", { class: "small update-notes", style: { whiteSpace: "pre-wrap" } }, u.latest.notes)) : null;
    const how = u.available ? h("div", { class: "update-how", "data-install": u.install.type },
      h("div", { class: "sub-title" }, `How to update (${u.install.label})`),
      h("pre", { class: "small", style: { whiteSpace: "pre-wrap", overflowWrap: "anywhere" } }, u.install.steps.join("\n")),
      h("p", { class: "small muted" }, u.install.note)) : null;
    const state = (b) => b.state === "ready" ? `${b.arch} ready` : b.state === "kept" ? `${b.arch}: ${b.message}` : `${b.arch} failed: ${b.message}`;
    const bridges = u.bridges?.length ? h("p", { class: "small muted", "data-update-bridges": "" },
      `Bridge builds from the ${u.bridges[0].version} release: ${u.bridges.map(state).join(" · ")}. Settings → Speakers offers them to bridges that run an older version.`) : null;
    const toggle = h("input", { type: "checkbox", checked: u.enabled, disabled: u.config_off, "aria-label": "Check for new versions" });
    toggle.addEventListener("change", async () => {
      const r = await attempt(() => api("/updates", { method: "PUT", body: { enabled: toggle.checked } }), toggle.checked ? "Update checks on" : "Update checks off");
      if (r) paint(r); else toggle.checked = !toggle.checked;
    });
    const check = u.enabled ? h("button", { class: "btn small", "data-action": "check-updates", onclick: async () => {
      check.disabled = true;
      const r = await attempt(() => post("/updates/check"));
      if (r) paint(r); else check.disabled = false;
    } }, "Check now") : null;
    // (replaceChildren would print a null as "null": leave out what isn't there)
    box.replaceChildren(...[h("div", { class: "section-title" }, "Updates"), head, notes, how, bridges,
      h("div", { class: "actions" }, h("label", { class: "check-row small" }, toggle, " Look for new versions daily (asks GitHub's releases; nothing else is sent)"), check)].filter(Boolean));
  };
  api("/updates").then(paint).catch(() => box.remove());
  return box;
}
if (KIOSK?.token) kioskLogin().finally(boot);
else boot();

// ---------- This Browser: the web app as a speaker (web/endpoint.js) ----------
// On per browser (`hearth.endpoint.enabled`), never inside the Android app (it has its own
// speaker) unless forced with ?webendpoint=1 for testing; ?webendpoint=0 turns it off.
// Only one tab of a browser plays: tabs agree over a BroadcastChannel.
const WEP_STATE = { off: "Off", connecting: "Connecting…", blocked: "Waiting for a click on this page", connected: "Ready", playing: "Playing" };
function webEndpointWanted() {
  const q = new URLSearchParams(location.search).get("webendpoint");
  if (q === "0") return false;
  if (q === "1") return true;
  return !window.HearthApp && store.get("hearth.endpoint.enabled", "0") === "1";
}
const WEP_TAB = Math.random().toString(36).slice(2);
const wepChannel = typeof BroadcastChannel === "function" ? new BroadcastChannel("hearth-endpoint") : null;
if (wepChannel) {
  wepChannel.onmessage = ({ data: m }) => {
    if (!m || m.tab === WEP_TAB) return;
    if (m.t === "who" && WEP.ep) wepChannel.postMessage({ t: "mine", tab: WEP_TAB });
    else if (m.t === "mine") { WEP.otherTab = true; WEP.heard = true; wepRefresh(); }
    else if (m.t === "take" && WEP.ep) { stopWebEndpoint(); WEP.otherTab = true; wepRefresh(); }
    else if (m.t === "released") { WEP.otherTab = false; if (!WEP.ep && webEndpointWanted()) startWebEndpoint(); else wepRefresh(); }
  };
  addEventListener("pagehide", () => { if (WEP.ep) wepChannel.postMessage({ t: "released", tab: WEP_TAB }); });
}
/// Start unless another tab of this browser already plays (`force`: take over from it).
async function startWebEndpoint({ force = false } = {}) {
  const AC = window.AudioContext || window.webkitAudioContext;
  if (WEP.ep || !AC) return;
  if (wepChannel) {
    if (force) { wepChannel.postMessage({ t: "take", tab: WEP_TAB }); await new Promise((r) => setTimeout(r, 400)); }
    else {
      WEP.heard = false;
      wepChannel.postMessage({ t: "who", tab: WEP_TAB });
      await new Promise((r) => setTimeout(r, 250));
      if (WEP.heard) return; // another tab is the speaker
    }
  }
  if (WEP.ep) return;
  WEP.otherTab = false;
  const mod = await import("./endpoint.js");
  let id = store.get("hearth.endpoint.id", "");
  if (!id) { id = mod.newId(); store.set("hearth.endpoint.id", id); }
  WEP.ep = new mod.WebEndpoint({
    url: `${location.protocol === "https:" ? "wss" : "ws"}://${location.host}/api/endpoint`,
    id, name: mod.defaultName(), AudioContext: AC, WebSocket,
    onChange: (s) => { WEP.state = s; document.documentElement.dataset.webEndpoint = s; wepRefresh(); },
  });
  WEP.ep.start();
  if (!WEP.unlockWired) {
    // Browsers only start audio after a user gesture: any click or key will do.
    WEP.unlockWired = true;
    const unlock = () => WEP.ep?.unlock();
    addEventListener("pointerdown", unlock, true);
    addEventListener("keydown", unlock, true);
  }
}
function stopWebEndpoint() {
  WEP.ep?.stop();
  WEP.ep = null;
  WEP.state = "off";
  delete document.documentElement.dataset.webEndpoint;
  wepRefresh();
}
/// The zone of this browser's speaker, once the server has made it.
const myZone = () => [...S.zones.values()].find(isMyZone) || null;
/// Banner, auto-select, labels and the settings page follow the speaker's state.
function wepRefresh() {
  webEndpointBanner();
  if (WEP.autoSelect && myZone()) { WEP.autoSelect = false; selectZone(myZone().id); toast("Playing here: This Browser is selected"); }
  renderPlayer();
  if (route().name === "settings" && route().arg === "device") renderSettings();
}
/// While audio is blocked: a banner asking for the click browsers need before they play.
function webEndpointBanner() {
  let b = document.getElementById("wep-banner");
  if (WEP.state !== "blocked") { b?.remove(); return; }
  if (b) return;
  b = h("button", { id: "wep-banner", type: "button", class: "wep-banner", onclick: () => WEP.ep?.unlock() },
    icon("speaker"), h("span", {}, "Click to let this browser play as a speaker"));
  document.body.append(b);
}

function settingsBrowser() {
  const box = h("div", { class: "settings-group" });
  const intro = h("p", { class: "muted", style: { marginTop: 0, maxWidth: "640px" } },
    "Use this browser as a speaker: it shows up as a zone on every device, plays in sync with your other Hearth speakers, and has volume, EQ and the signal path like any other. Keep this page open; it keeps playing in a background tab.");
  if (window.HearthApp) {
    box.append(intro, h("p", { class: "muted small" }, "In the Hearth app, use Settings → This device → \"Use this phone as a speaker\" instead: it keeps playing with the screen off."));
    return box;
  }
  if (!(window.AudioContext || window.webkitAudioContext)) {
    box.append(intro, h("p", { class: "muted small" }, "This browser can't play audio from web pages (no Web Audio)."));
    return box;
  }
  const on = store.get("hearth.endpoint.enabled", "0") === "1";
  const sw = h("input", { type: "checkbox", checked: on, "aria-label": "Use this browser as a speaker" });
  sw.addEventListener("change", () => {
    store.set("hearth.endpoint.enabled", sw.checked ? "1" : "0");
    if (sw.checked) { WEP.autoSelect = true; startWebEndpoint(); }
    else { stopWebEndpoint(); }
    renderSettings();
  });
  const zone = myZone();
  const ep = WEP.ep;
  const status = WEP.otherTab ? "Playing in another tab of this browser" : WEP_STATE[WEP.state] || WEP.state;
  const rows = [
    h("div", { class: "device-row" },
      h("div", { class: "grow" },
        h("div", { style: { fontWeight: 600 } }, "Use this browser as a speaker"),
        h("div", { class: `small ${WEP.state === "blocked" ? "wep-warn" : "muted"}`, "data-wep-status": WEP.state }, on ? status : "Off")),
      h("label", { class: "switch" }, sw, h("span", { class: "track" }))),
  ];
  if (on && WEP.otherTab) {
    rows.push(h("div", { class: "device-row" },
      h("div", { class: "grow small muted" }, "Another tab of this browser is the speaker. Only one tab plays at a time."),
      h("button", { class: "btn ghost small", onclick: () => startWebEndpoint({ force: true }) }, "Play in this tab instead")));
  }
  if (on && zone) {
    const input = h("input", { class: "rename-input", value: zone.custom_name ? zone.name : "", placeholder: zone.default_name || zone.name, maxlength: 80, "aria-label": "Speaker name" });
    const save = h("button", { class: "btn ghost small", onclick: async () => {
      await attempt(() => post(`/zones/${zone.id}/name`, { name: input.value.trim() }), input.value.trim() ? "Renamed" : "Name reset");
    } }, "Save");
    input.addEventListener("keydown", (e) => { if (e.key === "Enter") save.click(); });
    const lat = ep?.ctx ? Math.round(((ep.ctx.baseLatency || 0) + (ep.ctx.outputLatency || 0)) * 1000) : null;
    rows.push(h("div", { class: "device-row wep-name" },
      h("div", { class: "grow" },
        h("div", { style: { fontWeight: 600 } }, "Name"),
        h("div", { class: "small muted" }, `Other devices see this browser as "${zone.name}". Here it's called This Browser.`),
        h("div", { class: "rename-row", style: { marginTop: "6px" } }, input, save))));
    rows.push(h("div", { class: "device-row" },
      h("div", { class: "grow small muted" },
        [ep?.format === "flac" ? "Audio: FLAC, lossless (decoded by the browser)" : "Audio: 24-bit PCM, lossless", ep?.ctx ? `played at ${fmtRate(ep.ctx.sampleRate)} by the browser` : null, lat ? `output latency ${lat} ms` : null].filter(Boolean).join(" · ")),
      h("button", { class: "btn ghost small", onclick: () => pickZone(zone.id) }, S.zoneId === zone.id ? "Selected" : "Select")));
  }
  if (!window.isSecureContext && S.httpsPort && location.protocol === "http:") {
    const url = `https://${location.hostname}:${S.httpsPort}/#/settings/device`;
    rows.push(h("div", { class: "device-row wep-https" },
      h("div", { class: "grow" },
        h("div", { style: { fontWeight: 600 } }, "Secure address available"),
        h("div", { class: "small muted", style: { maxWidth: "560px" } },
          "Browsers decode FLAC only on https pages: there this browser gets the music as FLAC, about half the network traffic, still lossless. With Hearth's own certificate the browser asks once to confirm. The secure page keeps its own settings, so switch the speaker on there.")),
      h("a", { class: "btn ghost small", href: url }, "Open securely")));
  }
  box.append(intro, h("div", { class: "device-list" }, rows),
    h("p", { class: "muted small", style: { maxWidth: "640px" } },
      "Browsers only start audio after a click or key press on the page, so after reloading, click once anywhere. Each browser has its own speaker; the choice is remembered in this browser."));
  return box;
}

// Media Session: what's playing for the OS (media keys, lock screen, desktop media widgets).
function updateMediaSession(z) {
  if (!("mediaSession" in navigator) || typeof MediaMetadata !== "function") return;
  const np = z?.now_playing;
  const key = np ? `${np.title}|${np.artist}|${np.album}` : "";
  if (key !== updateMediaSession.key) {
    updateMediaSession.key = key;
    try {
      navigator.mediaSession.metadata = np ? new MediaMetadata({ title: np.title, artist: np.artist || "", album: np.album || "",
        artwork: np.art_url ? [{ src: new URL(np.art_url, location.href).href, sizes: "512x512" }] : [] }) : null;
    } catch { /* unsupported artwork */ }
  }
  try { navigator.mediaSession.playbackState = z?.state === "playing" ? "playing" : np ? "paused" : "none"; } catch { /* old browsers */ }
}

window.hearthEndpoint = () => WEP.ep;
if (webEndpointWanted()) startWebEndpoint();
