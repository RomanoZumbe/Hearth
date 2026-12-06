// Layout checks "layoutshots" (UI plan phase 0b): the web app in a real browser (headless
// Chromium in Docker, image hearth-shot from tools/ui-shot) at real screen sizes, measured with
// element boxes, not pixels. Screenshots go to the log folder for a look.
//   HEARTH_URL=http://127.0.0.1:9350 node tests/ui/shots.mjs LOGDIR
// Something plays on a virtual output (silent) for the Now Playing views.
import { spawn, execFileSync } from "node:child_process";
import { writeFileSync } from "node:fs";

const BASE = process.env.HEARTH_URL || "http://127.0.0.1:9350";
const OUT = process.argv[2] || ".";
const PORT = 29400 + (process.pid % 500); // well away from the ports the test servers use
let failures = 0;
const check = (name, cond, info = "") => {
  if (!cond) failures++;
  console.log(cond ? "PASS" : "FAIL", name, cond ? "" : JSON.stringify(info).slice(0, 600));
};
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const api = async (p, body) => {
  const t = await (await fetch(BASE + "/api" + p, body ? { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify(body) } : {})).text();
  return t ? JSON.parse(t) : null;
};

// the browser
const name = `hearth-shot-${process.pid}`;
execFileSync("docker", ["run", "-d", "--rm", "--name", name, "--network", "host", "hearth-shot", "chromium", "--headless=new", "--no-sandbox",
  "--disable-gpu", "--hide-scrollbars", `--remote-debugging-port=${PORT}`, "--remote-debugging-address=127.0.0.1", "about:blank"]);
const stop = () => { try { execFileSync("docker", ["rm", "-f", name], { stdio: "ignore" }); } catch { /* gone */ } };
process.on("exit", stop);
let ver = null;
for (let i = 0; i < 60 && !ver; i++) { try { ver = await (await fetch(`http://127.0.0.1:${PORT}/json/version`)).json(); } catch { await sleep(250); } }
if (!ver) { console.log("FAIL the browser starts"); console.log(JSON.stringify({ failures: 1 })); process.exit(0); }

/** A page at a size: open, wait, measure with `probe` (runs in the page), screenshot. */
async function page(label, url, width, height, probe, settle = 2500, opts = {}) {
  const t = await (await fetch(`http://127.0.0.1:${PORT}/json/new?about:blank`, { method: "PUT" })).json();
  const ws = new WebSocket(t.webSocketDebuggerUrl);
  await new Promise((r) => ws.addEventListener("open", r, { once: true }));
  let id = 0;
  const pending = new Map();
  ws.addEventListener("message", (e) => { const m = JSON.parse(e.data); if (m.id && pending.has(m.id)) { pending.get(m.id)(m); pending.delete(m.id); } });
  const send = (method, params = {}) => new Promise((r) => { const i = ++id; pending.set(i, r); ws.send(JSON.stringify({ id: i, method, params })); });
  await send("Emulation.setDeviceMetricsOverride", { width, height, deviceScaleFactor: 1, mobile: width <= 760 });
  await send("Emulation.setEmulatedMedia", { features: [{ name: "prefers-color-scheme", value: opts.scheme || "dark" }] });
  await send("Page.enable");
  // a logged-in person (multi-user): their session cookie
  await send("Network.clearBrowserCookies");
  if (opts.cookie) await send("Network.setCookie", { name: opts.cookie.split("=")[0], value: opts.cookie.split("=")[1], url: BASE });
  // stored choices of this browser, before the app starts (e.g. Now Playing colours)
  const ls = Object.entries(opts.storage || {}).map(([k, v]) => `localStorage.setItem(${JSON.stringify(k)}, ${JSON.stringify(v)});`).join("");
  await send("Page.addScriptToEvaluateOnNewDocument", { source: `try { localStorage.clear(); ${ls} } catch {}` });
  await send("Page.navigate", { url });
  await sleep(settle);
  // input before measuring (a drag with the mouse): gets `send` and an evaluator
  if (opts.before) await opts.before(send, async (expr) => (await send("Runtime.evaluate", { expression: expr, returnByValue: true, awaitPromise: true })).result?.result?.value);
  const r = await send("Runtime.evaluate", { expression: `(${probe})()`, returnByValue: true, awaitPromise: true });
  const shot = await send("Page.captureScreenshot", { format: "png" });
  if (shot.result?.data) writeFileSync(`${OUT}/shot-${label}.png`, Buffer.from(shot.result.data, "base64"));
  ws.close();
  await fetch(`http://127.0.0.1:${PORT}/json/close/${t.id}`).catch(() => {});
  if (r.result?.exceptionDetails) return { error: r.result.exceptionDetails.text };
  return r.result?.result?.value;
}

// measuring helpers, defined in the page
const H = `
  const box = (el) => { if (!el) return null; const r = el.getBoundingClientRect(); return { l: r.left, t: r.top, r: r.right, b: r.bottom, w: r.width, h: r.height }; };
  const q = (s) => document.querySelector(s);
  const shown = (el) => !!el && getComputedStyle(el).visibility !== "hidden" && getComputedStyle(el).display !== "none" && el.getClientRects().length > 0;
  const hit = (a, b) => a && b && a.l < b.r && b.l < a.r && a.t < b.b && b.t < a.b;
`;

// something plays on a virtual output (silent)
const outputs = await api("/outputs");
const oid = outputs.find((o) => o.kind === "null")?.id || outputs[0].id;
const zone = (await api("/zones")).find((z) => z.outputs.some((o) => o.id === oid));
const albums = await api("/albums");
const album = albums.find((a) => a.title === "Origin of Symmetry") || albums[0];
await api(`/zones/${zone.id}/queue`, { album_id: album.id, mode: "replace" });
for (let i = 0; i < 40 && (await api(`/zones/${zone.id}`)).state !== "playing"; i++) await sleep(250);
const kiosk = `${BASE}/?kiosk=1&output=${encodeURIComponent(oid)}#/now`;

const npProbe = `() => { ${H}
  const view = q(".np-view"), cover = q(".np-cover"), ctl = q(".np-controls"), title = q(".np-title");
  const lh = title ? parseFloat(getComputedStyle(title).lineHeight) || parseFloat(getComputedStyle(title).fontSize) * 1.1 : 0;
  return {
    expanded: document.documentElement.classList.contains("np-expanded"),
    shell: { sidebar: shown(q(".sidebar")), topbar: shown(q(".topbar")), player: shown(q(".player")) },
    cover: box(cover), controls: box(ctl), title: box(title), lineHeight: lh, zone: box(q(".np-zone")),
    info: box(q(".np-info")), vw: innerWidth, vh: innerHeight,
    scrolls: view ? view.scrollHeight - view.clientHeight : null,
    hscroll: document.documentElement.scrollWidth > innerWidth + 1,
    menu: box(q(".sidebar .nav")),
    below: view ? [...view.querySelectorAll("*")].filter((el) => shown(el) && el.getBoundingClientRect().bottom > innerHeight + 1 && !el.closest(".np-bg, .np-shade")).slice(0, 6)
      .map((el) => el.tagName.toLowerCase() + "." + [...el.classList].join(".") + "@" + Math.round(el.getBoundingClientRect().top) + "-" + Math.round(el.getBoundingClientRect().bottom)) : [],
  };
}`;

// 1920×480 bar display (the Pi's), kiosk
let m = await page("1920x480-kiosk", kiosk, 1920, 480, npProbe, 3500);
check("1920×480: Now Playing expanded", m?.expanded, m);
check("…the menu, top bar and player bar are hidden", m && !m.shell.sidebar && !m.shell.topbar && !m.shell.player, m?.shell);
check("…the cover fits the height", m?.cover && m.cover.t >= 0 && m.cover.b <= m.vh && m.cover.h >= 250, m?.cover);
check("…the controls are on screen", m?.controls && m.controls.b <= m.vh, { controls: m?.controls, vh: m?.vh });
check("…the title takes at most two lines", m?.title && m.title.h <= m.lineHeight * 2.3, { title: m?.title, lh: m?.lineHeight });
check("…the cover and the text don't overlap", m?.cover && m.info && !hitJs(m.cover, m.info), { cover: m?.cover, info: m?.info });
// (the blurred background is drawn larger than the view on purpose, so the view's scroll
// height says nothing: look for content that ends below the screen)
check("…nothing is cut off", m && m.below.length === 0 && !m.hscroll, { below: m?.below, h: m?.hscroll });

// 1280×800, expanded
m = await page("1280x800-kiosk", kiosk, 1280, 800, npProbe, 3000);
check("1280×800 expanded: the app around it is hidden", m && !m.shell.sidebar && !m.shell.topbar && !m.shell.player, m?.shell);
check("…the cover is on screen", m?.cover && m.cover.b <= m.vh && m.cover.l >= 0, m?.cover);

// 480×1920 portrait bar, and a phone: stacked
for (const [w, h] of [[480, 1920], [390, 844]]) {
  m = await page(`${w}x${h}-kiosk`, kiosk, w, h, npProbe, 3000);
  check(`${w}×${h} expanded: the cover above the text`, m?.cover && m.info && m.cover.b <= m.info.t + 1, { cover: m?.cover, info: m?.info });
  check(`…nothing wider than the screen`, m && !m.hscroll && m.cover.r <= m.vw + 1, m);
  check(`…the zone name fits`, m?.zone && m.zone.r <= m.vw + 1, m?.zone);
}

// album page on a phone and on a desktop
const albumProbe = `() => { ${H}
  const head = q(".album-head"), art = head?.querySelector(":scope > .art"), meta = head?.querySelector(".album-meta");
  const row = q(".tracks tr"), tt = row?.querySelector(".title");
  const visibleBtns = row ? [...row.querySelectorAll(".row-actions .icon-btn")].filter(shown).map((b) => b.title || b.className) : [];
  const labels = [...(meta?.querySelectorAll(".actions .btn-label") || [])].filter(shown).length;
  return { art: box(art), meta: box(meta), title: box(tt), titleLines: tt ? Math.round(tt.getBoundingClientRect().height / (parseFloat(getComputedStyle(tt).lineHeight) || 20)) : 0,
    visibleBtns, labels, more: shown(q(".head-more-btn")), vw: innerWidth, hscroll: document.documentElement.scrollWidth > innerWidth + 1,
    navLinks: [...document.querySelectorAll("#nav > a")].filter(shown).map((a) => { const r = a.getBoundingClientRect(); const sp = a.querySelector("span"); return { id: a.dataset.route || a.id, l: r.left, r: r.right, cut: sp ? sp.scrollWidth > sp.clientWidth + 1 : false }; }) };
}`;
m = await page("390x844-album", `${BASE}/#/album/${album.id}`, 390, 844, albumProbe);
check("phone album page: cover above the information", m?.art && m.meta && m.art.b <= m.meta.t + 1, m);
check("…the Details toggle shows", m?.more);
check("…secondary buttons as icons only (one label: Play)", m?.labels === 1, m?.labels);
check("…track rows: the favourite and ⋯ only", m && m.visibleBtns.length === 2 && m.visibleBtns.includes("More"), m?.visibleBtns);
check("…the track title on one line", m?.titleLines === 1, { lines: m?.titleLines, title: m?.title });
check("…nothing wider than the screen", m && !m.hscroll);
check("…the phone bar: five links and More, all fitting", m && m.navLinks.length === 6 && m.navLinks.at(-1).id === "nav-more" && m.navLinks.every((n) => n.r <= m.vw + 1 && !n.cut), m?.navLinks);
m = await page("1280x800-album", `${BASE}/#/album/${album.id}`, 1280, 800, albumProbe);
check("desktop album page: cover beside the information", m?.art && m.meta && m.art.r <= m.meta.l + 1, m);
check("…buttons with their labels, no Details toggle", m && m.labels >= 3 && !m.more, m);

// Now Playing colours: from the theme, dark and light
const colorProbe = `() => { ${H}
  const view = q(".np-view"), title = q(".np-title"), bg = q(".np-bg");
  const css = (el, p) => getComputedStyle(el).getPropertyValue(p).trim();
  const lum = (c) => { const m = c.match(/[\\d.]+/g); if (!m) return 0; const [r, g, b] = m.map(Number).map((x) => x / 255).map((x) => x <= 0.03928 ? x / 12.92 : ((x + 0.055) / 1.055) ** 2.4); return 0.2126 * r + 0.7152 * g + 0.0722 * b; };
  const contrast = (a, b) => { const [x, y] = [lum(a), lum(b)].sort((p, q) => q - p); return (x + 0.05) / (y + 0.05); };
  const viewBg = getComputedStyle(view).backgroundColor;
  return { mode: document.documentElement.dataset.npColors, accent: css(view, "--np-accent"), themeAccent: css(document.documentElement, "--accent"),
    coverBg: shown(bg) && getComputedStyle(bg).backgroundImage !== "none", titleColor: getComputedStyle(title).color, viewBg,
    pageBg: css(document.documentElement, "--bg"), contrast: contrast(getComputedStyle(title).color, viewBg) };
}`;
// (the choice lives in the appearance profile, which wins over this browser's stored one)
const setProfile = (data) => fetch(BASE + "/api/appearance/profiles/default", { method: "PUT", headers: { "content-type": "application/json" }, body: JSON.stringify({ data }) });
await setProfile({ np_colors: "theme" });
for (const scheme of ["dark", "light"]) {
  m = await page(`np-theme-${scheme}`, kiosk, 1280, 800, colorProbe, 3000, { scheme });
  check(`theme colours (${scheme}): chosen`, m?.mode === "theme", m);
  check(`…the theme's accent, not the cover's`, m && m.accent === m.themeAccent, m);
  check(`…the backdrop stays (the blurred cover, transparent over the page)`, m && m.coverBg && /rgba\(0, 0, 0, 0\)|transparent/.test(m.viewBg), m);
  check(`…readable title (contrast ≥ 4.5)`, m && m.contrast >= 4.5, m);
}
await setProfile({ np_colors: "cover" });
m = await page("np-cover", kiosk, 1280, 800, colorProbe, 3000);
check("cover colours: the blurred cover behind", m?.mode === "cover" && m.coverBg, m);

// the VU view: only the meter, filling Now Playing; every style draws something
const vuProbe = `() => { ${H}
  const c = q(".np-vu-canvas"), view = q(".np-view");
  let ink = 0;
  if (c && c.width) { const d = c.getContext("2d").getImageData(0, 0, c.width, c.height).data; for (let i = 3; i < d.length; i += 16) if (d[i] > 20) ink++; }
  return { display: view?.dataset.display, meter: box(c), cover: shown(q(".np-cover")), info: shown(q(".np-info")), vw: innerWidth, vh: innerHeight, ink,
    below: view ? [...view.querySelectorAll("*")].filter((el) => shown(el) && el.getBoundingClientRect().bottom > innerHeight + 1 && !el.closest(".np-bg, .np-shade")).map((el) => el.className).slice(0, 4) : [] };
}`;
await api(`/zones/${zone.id}/queue`, { album_id: album.id, mode: "replace" });
for (const [style, size] of [["vintage", [1920, 480]], ["led", [1280, 800]], ["ppm", [1920, 480]], ["neon", [390, 844]]]) {
  await setProfile({ np_display: "vu", vu: { style, channels: "stereo" } });
  m = await page(`vu-${style}-${size.join("x")}`, kiosk, size[0], size[1], vuProbe, 3500);
  check(`VU view (${style}, ${size.join("×")}): only the meter`, m?.display === "vu" && m.meter && !m.cover && !m.info, m);
  check(`…filling the view`, m?.meter && m.meter.w >= m.vw * 0.8 && m.meter.h >= m.vh * 0.5, m?.meter);
  check(`…on screen, nothing cut off`, m?.meter && m.meter.b <= m.vh + 1 && m.meter.r <= m.vw + 1 && m.below.length === 0, m);
  check(`…drawn`, m?.ink > 50, m?.ink);
}
// the zone control: chips on wide screens, its own (compact) style on phones; nothing overflows
await setProfile({ layout: { "zone.style": "chips", "zone.mobile": "compact", zone: ["icon", "name", "chevron", "pulse", "group"] } });
const zoneProbe = `() => { ${H}
  const ctl = q("#player .zone-ctl"), bar = q("#player");
  return { chips: [...document.querySelectorAll("#player .zc-chip")].filter(shown).length, compact: shown(q("#player .zone-btn.compact")), ctl: box(ctl), bar: box(bar),
    hscroll: document.documentElement.scrollWidth > innerWidth + 1, vw: innerWidth };
}`;
m = await page("zone-chips-1280", `${BASE}/#/albums`, 1280, 800, zoneProbe, 2500);
check("zone control as chips on a wide screen", m?.chips >= 2 && !m.compact, m);
check("…inside the player bar, nothing wider than the screen", m?.ctl && m.ctl.r <= m.vw + 1 && !m.hscroll, m);
m = await page("zone-compact-390", `${BASE}/#/albums`, 390, 844, zoneProbe, 2500);
check("on a phone: its own style (compact)", m && m.compact && m.chips === 0, m);
check("…nothing wider than the screen", m && !m.hscroll, m);
await setProfile({ layout: null });

// Phones: the page itself never scrolls (only the view inside it); the hidden icon sprite once
// added 20 px below the app, so the whole app could be dragged up on a phone
const pageProbe = `() => ({ docH: document.documentElement.scrollHeight, docW: document.documentElement.scrollWidth, vw: innerWidth, vh: innerHeight })`;
m = await page("page-height-390", `${BASE}/#/albums`, 390, 844, pageProbe, 2500);
check("on a phone the page is exactly the screen (nothing to drag the app out of view)", m && m.docH <= m.vh && m.docW <= m.vw, m);
// Some Android WebViews make the page taller than the screen (100dvh larger than the view);
// a drag on the player bar then scrolled the page and the whole app went out of view. Even with
// a page taller than the screen and scrolled, the app stays on screen, and the bars take no drags.
const pinnedProbe = `() => { ${H}
  const extra = document.createElement("div"); extra.style.height = "400px"; document.body.append(extra);
  window.scrollTo(0, 300); document.scrollingElement.scrollTop = 300;
  const app = box(q(".app")), player = box(q(".player")), nav = box(q(".sidebar"));
  const ta = (s) => getComputedStyle(q(s)).touchAction;
  return { app, player, nav, vh: innerHeight, scrolled: document.scrollingElement.scrollTop, touch: { player: ta(".player"), nav: ta(".sidebar"), topbar: ta(".topbar") } }; }`;
m = await page("pinned-app-390", `${BASE}/#/albums`, 390, 844, pinnedProbe, 2500);
check("phone, page made taller and scrolled: the app stays on screen (player and bottom bar at the bottom)",
  m?.app && m.scrolled === 0 && m.app.t === 0 && Math.abs(m.nav.b - m.vh) <= 1 && m.player.b <= m.nav.t + 1, m);
check("…a drag on the player bar, bottom bar or top bar moves nothing (touch-action none)",
  m && m.touch.player === "none" && m.touch.nav === "none" && m.touch.topbar === "none", m?.touch);
// A pinch-zoomed phone shows only part of the page: a panel opens inside that part
const zoomPopProbe = `() => { ${H} const p = box(q(".popover")); const v = visualViewport;
  return { pop: p, vv: { l: v.offsetLeft, t: v.offsetTop, r: v.offsetLeft + v.width, b: v.offsetTop + v.height, scale: v.scale } }; }`;
m = await page("zoomed-zone-panel-390", `${BASE}/#/albums`, 390, 844, zoomPopProbe, 2500, {
  before: async (send, ev) => {
    // headless Chromium ignores a synthesized pinch: zoom the page as a pinch would
    await send("Emulation.setPageScaleFactor", { pageScaleFactor: 2 });
    await sleep(500);
    await ev(`document.querySelector(".zone-btn")?.click(), 1`); await sleep(600);
  },
});
check("pinch-zoomed phone: the zone panel opens inside the zoomed-in part of the screen",
  m?.pop && m.vv.scale > 1.5 && m.pop.l >= m.vv.l - 1 && m.pop.r <= m.vv.r + 1 && m.pop.t >= m.vv.t - 1 && m.pop.b <= m.vv.b + 1, m);

// wide, short screens: the right side (up next, album tracks, clock, VU meters) and the
// spectrum behind; other screens don't show the right side
const sideProbe = `() => { ${H}
  const side = q(".np-side"), view = q(".np-view");
  return { side: box(side), shown: shown(side), info: box(q(".np-info")), cover: box(q(".np-cover")), vw: innerWidth, vh: innerHeight,
    items: side ? side.querySelectorAll("li").length : 0, clock: side?.querySelector(".np-clock-time")?.textContent || "",
    below: view ? [...view.querySelectorAll("*")].filter((el) => shown(el) && el.getBoundingClientRect().bottom > innerHeight + 1 && !el.closest(".np-bg, .np-shade")).map((el) => el.className).slice(0, 4) : [] };
}`;
await api(`/zones/${zone.id}/queue`, { album_id: album.id, mode: "replace" });
let coverBottom = 0;
for (const side of ["next", "album", "clock", "vu"]) {
  await setProfile({ np_display: "cover", np_side: side, np_spectrum: "bottom" });
  m = await page(`side-${side}-1920x480`, kiosk, 1920, 480, sideProbe, 3000);
  check(`right side (${side}) on the bar display: shown, on screen`, m?.shown && m.side.r <= m.vw + 1 && m.side.b <= m.vh + 1 && m.below.length === 0, m);
  check(`…beside the track information, not over it`, m?.side && m.info && m.side.l >= m.info.r - 1, { side: m?.side, info: m?.info });
  if (side === "album") check(`…the album's tracks listed`, m?.items >= 1, m?.items);
  if (side === "clock") check(`…the time`, /\d/.test(m?.clock || ""), m?.clock);
  coverBottom = m?.cover?.h || coverBottom;
}
const nextProbe = `() => { ${H} const li = [...document.querySelectorAll(".np-next li")]; return { n: li.length, art: box(li[0]?.querySelector(".art")), side: box(q(".np-side")), vh: innerHeight }; }`;
// a queue long enough for Up next: every album of the test library
for (const a of albums) if (a.id !== album.id) await fetch(`${BASE}/api/zones/${zone.id}/queue`, { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ album_id: a.id, mode: "append" }) });
await setProfile({ np_side: "next", np_next: 4 });
const four = await page("side-next4-1920x480", kiosk, 1920, 480, nextProbe, 3000);
await setProfile({ np_next: 2 });
const two = await page("side-next2-1920x480", kiosk, 1920, 480, nextProbe, 3000);
check("Up next: as many as chosen", four?.n <= 4 && two?.n <= 2 && two.n >= 1, [four?.n, two?.n]);
check("…fewer means bigger", two?.art && four?.art && two.art.w > four.art.w + 10, [two?.art, four?.art]);
check("…still on screen", two?.side && two.side.b <= two.vh + 1, two?.side);
await setProfile({ np_side: "clock", np_spectrum: "behind" });
m = await page("side-behind-1920x480", kiosk, 1920, 480, sideProbe, 3000);
check("spectrum behind: the cover grows to the height", m?.cover && m.cover.h > coverBottom + 20 && m.cover.b <= m.vh, { now: m?.cover, before: coverBottom });
check("…nothing cut off", m && m.below.length === 0, m?.below);
m = await page("side-1280x800", kiosk, 1280, 800, sideProbe, 3000);
check("a usual screen (1280×800): no right side", m && !m.shown, m);
await setProfile({ np_side: "none", np_spectrum: "bottom" });

// the Change cover window: search results in a grid that fits, on a desktop and a phone
const coverAlbum = (await (await fetch(BASE + "/api/albums")).json()).find((x) => x.title === "First Light");
const coverProbe = `async () => { ${H}
  const wait = (ms) => new Promise((r) => setTimeout(r, ms));
  const btn = q(".album-head .cover-change"); const btnBox = box(btn); btn?.click();
  for (let i = 0; i < 60 && document.querySelectorAll(".cv-tile img").length < 6; i++) await wait(100);
  await wait(600);
  const m = q(".modal.cover-edit"), tiles = [...document.querySelectorAll(".cv-tile")];
  const loaded = tiles.filter((t) => t.querySelector("img").naturalWidth > 0).length;
  const tb = tiles.map((t) => t.getBoundingClientRect());
  return { btn: btnBox, modal: box(m), tiles: tiles.length, loaded, tileW: tb[0] ? Math.round(tb[0].width) : 0,
    tilesInside: m ? tb.every((r) => r.left >= m.getBoundingClientRect().left - 1 && r.right <= m.getBoundingClientRect().right + 1) : false,
    use: box([...document.querySelectorAll(".cv-actions button")].find((b) => b.textContent.includes("Use this cover"))),
    hscroll: document.documentElement.scrollWidth > innerWidth + 1, mscroll: m ? m.scrollWidth > m.clientWidth + 1 : null, vw: innerWidth, vh: innerHeight };
}`;
for (const [w2, h2] of [[1280, 800], [390, 844]]) {
  m = await page(`cover-dialog-${w2}x${h2}`, `${BASE}/#/album/${coverAlbum.id}`, w2, h2, coverProbe, 2500);
  check(`cover window (${w2}×${h2}): the Change cover button on the album cover`, m?.btn && m.btn.w >= 28, m);
  check(`…six results, thumbnails loaded through the server`, m?.tiles === 6 && m.loaded === 6, m);
  check(`…the window fits the screen, nothing wider than it`, m?.modal && m.modal.r <= m.vw + 1 && m.modal.l >= -1 && m.modal.b <= m.vh + 1 && !m.hscroll && !m.mscroll && m.tilesInside, m);
  check(`…tiles big enough to judge a cover (≥ 100 px)`, m?.tileW >= 100, m);
  check(`…'Use this cover' visible in the window`, m?.use && m.use.b <= m.modal.b + 1 && m.use.t >= m.modal.t, m);
}

// Edit album and Edit info windows: everything inside the window, nothing wider than the screen
const meProbe = `async () => { ${H}
  const wait = (ms) => new Promise((r) => setTimeout(r, ms));
  q(".album-edit-btn")?.click();
  for (let i = 0; i < 40 && !q(".modal.album-edit .me-table tbody tr"); i++) await wait(100);
  await wait(400);
  const m = q(".modal.album-edit"), mb = m?.getBoundingClientRect();
  const inside = (el) => { const r = el.getBoundingClientRect(); return r.left >= mb.left - 1 && r.right <= mb.right + 1; };
  const out = { modal: box(m), fieldsInside: m ? [...m.querySelectorAll(".me-field input")].every(inside) : false,
    wrapInside: m ? inside(m.querySelector(".me-table-wrap")) : false, titleCell: box(m?.querySelector('.me-table tbody input[name="title"]')),
    save: box([...(m?.querySelectorAll(".cv-actions button") || [])].find((b) => b.textContent === "Save")),
    hscroll: document.documentElement.scrollWidth > innerWidth + 1, mscroll: m ? m.scrollWidth > m.clientWidth + 1 : null, vw: innerWidth, vh: innerHeight };
  m?.querySelector(".modal-x")?.click(); await wait(300);
  document.querySelector('table.tracks tr[data-track] button[title="Edit info…"]')?.click();
  for (let i = 0; i < 40 && document.querySelectorAll(".modal.meta-edit .me-field").length < 8; i++) await wait(100);
  await wait(300);
  const t = q(".modal.meta-edit"), tb = t?.getBoundingClientRect();
  out.track = box(t); out.trackInside = t ? [...t.querySelectorAll(".me-field input")].every((el) => { const r = el.getBoundingClientRect(); return r.left >= tb.left - 1 && r.right <= tb.right + 1 && r.width >= 40; }) : false;
  out.tscroll = t ? t.scrollWidth > t.clientWidth + 1 : null;
  return out;
}`;
for (const [w2, h2] of [[1280, 800], [390, 844]]) {
  m = await page(`meta-edit-${w2}x${h2}`, `${BASE}/#/album/${coverAlbum.id}`, w2, h2, meProbe, 2500);
  check(`Edit album (${w2}×${h2}): the window fits the screen`, m?.modal && m.modal.r <= m.vw + 1 && m.modal.l >= -1 && m.modal.b <= m.vh + 1 && !m.hscroll && !m.mscroll, m);
  check(`…fields and the track grid inside it, title cells usable (≥ 120 px)`, m?.fieldsInside && m.wrapInside && m.titleCell?.w >= 120, m);
  check(`…Save visible`, m?.save && m.save.b <= m.modal.b + 1, m);
  check(`Edit info (${w2}×${h2}): fits, every field inside and usable`, m?.track && m.track.r <= m.vw + 1 && m.track.l >= -1 && m.trackInside && !m.tscroll, m);
}

// selecting tracks: the selection bar sits above the player and fits; the multi-edit window fits
const multiProbe = `async () => { ${H}
  const wait = (ms) => new Promise((r) => setTimeout(r, ms));
  for (const b of document.querySelectorAll("table.tracks tr[data-track] .sel-box")) b.click();
  await wait(300);
  const bar = q("#selbar"), pl = q(".player, .phone-bar");
  const plTop = pl && pl.getBoundingClientRect().height ? pl.getBoundingClientRect().top : innerHeight;
  const btns = bar ? [...bar.querySelectorAll("button")].map((b) => box(b)) : [];
  const out = { bar: box(bar), plTop, btnsInside: bar ? btns.every((b) => b.l >= box(bar).l - 1 && b.r <= box(bar).r + 1) : false, count: bar?.querySelector(".sel-count")?.textContent,
    boxShown: getComputedStyle(q("table.tracks tr[data-track] .sel-box")).opacity === "1", vw: innerWidth, vh: innerHeight };
  [...bar.querySelectorAll("button")].find((b) => b.textContent.includes("Edit"))?.click();
  for (let i = 0; i < 40 && document.querySelectorAll(".modal.multi-edit .me-prow").length < 3; i++) await wait(100);
  for (const d of document.querySelectorAll(".modal.multi-edit details")) d.open = true;
  await wait(300);
  const m = q(".modal.multi-edit"), mb = m?.getBoundingClientRect();
  out.modal = box(m); out.mscroll = m ? m.scrollWidth > m.clientWidth + 1 : null; out.hscroll = document.documentElement.scrollWidth > innerWidth + 1;
  out.inputsInside = m ? [...m.querySelectorAll("input.rename-input, select")].every((el) => { const r = el.getBoundingClientRect(); return r.left >= mb.left - 1 && r.right <= mb.right + 1; }) : false;
  out.rows = document.querySelectorAll(".modal.multi-edit .me-prow").length;
  return out;
}`;
for (const [w2, h2] of [[1280, 800], [390, 844]]) {
  m = await page(`multi-edit-${w2}x${h2}`, `${BASE}/#/album/${coverAlbum.id}`, w2, h2, multiProbe, 2500);
  check(`selection (${w2}×${h2}): the bar shows above the player, all its buttons inside the screen`, m?.bar && m.bar.b <= m.plTop + 1 && m.bar.l >= 0 && m.bar.r <= m.vw && m.btnsInside && m.count === "3 selected", m);
  check(`…check boxes shown while selecting`, m?.boxShown, m);
  check(`multi-edit window (${w2}×${h2}): fits, tools open, every field inside`, m?.modal && m.modal.r <= m.vw + 1 && m.modal.l >= -1 && m.modal.b <= m.vh + 1 && !m.mscroll && !m.hscroll && m.inputsInside && m.rows === 3, m);
}

// Write to files: the window fits (a plan for the album's tracks; nothing is written here)
const wfProbe = `async () => { ${H}
  const wait = (ms) => new Promise((r) => setTimeout(r, ms));
  for (let i = 0; i < 30 && !q(".edits-note a"); i++) await wait(100);
  q(".edits-note a")?.click();
  for (let i = 0; i < 40 && !document.querySelector(".modal.write-files .cv-actions"); i++) await wait(100);
  await wait(300);
  const m = q(".modal.write-files"), mb = m?.getBoundingClientRect();
  return { modal: box(m), mscroll: m ? m.scrollWidth > m.clientWidth + 1 : null, hscroll: document.documentElement.scrollWidth > innerWidth + 1,
    inside: m ? [...m.querySelectorAll(".wf-file, .wf-opt, .cv-actions button")].every((el) => { const r = el.getBoundingClientRect(); return r.left >= mb.left - 1 && r.right <= mb.right + 1; }) : false,
    files: document.querySelectorAll(".modal.write-files .wf-file").length, vw: innerWidth, vh: innerHeight };
}`;
// an edit in Hearth's database only (the window shows it; nothing is written)
const wfTracks = (await (await fetch(`${BASE}/api/albums/${coverAlbum.id}`)).json()).tracks;
for (const t of wfTracks) await fetch(`${BASE}/api/tracks/${t.id}/meta`, { method: "PATCH", headers: { "content-type": "application/json" }, body: JSON.stringify({ set: { genre: "Layout Check Genre With A Long Name" } }) });
for (const [w2, h2] of [[1280, 800], [390, 844]]) {
  m = await page(`write-files-${w2}x${h2}`, `${BASE}/#/album/${coverAlbum.id}`, w2, h2, wfProbe, 2500);
  check(`Write to files (${w2}×${h2}): the window fits, its files listed, everything inside`, m?.modal && m.modal.r <= m.vw + 1 && m.modal.l >= -1 && m.modal.b <= m.vh + 1 && !m.mscroll && !m.hscroll && m.inside && m.files === 3, m);
}
// back to the files' values for the checks after this
for (const t of wfTracks) await fetch(`${BASE}/api/tracks/${t.id}/meta`, { method: "PATCH", headers: { "content-type": "application/json" }, body: JSON.stringify({ reset: ["genre"] }) });
// own EQ presets: the Equalizer page's preset rows wrap, nothing wider than the screen
for (const n of ["Living room evening", "Late night jazz", "Kitchen radio"]) await fetch(`${BASE}/api/eq/presets`, { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ name: n, eq: { enabled: true, preamp_db: 0, auto_preamp: true, bands: [{ kind: "low_shelf", freq: 100, gain_db: 4, q: 0.7, enabled: true }] } }) });
const eqpProbe = `async () => { ${H}
  for (let i = 0; i < 30 && document.querySelectorAll(".eq-own-preset").length < 3; i++) await new Promise((r) => setTimeout(r, 100));
  const own = [...document.querySelectorAll(".eq-own > *")].map((el) => box(el));
  const tg = [...document.querySelectorAll(".eq-target")].map((el) => box(el));
  return { own: own.length, inside: own.every((b) => b.l >= -1 && b.r <= innerWidth + 1), targets: tg.length, targetsInside: tg.every((b) => b.l >= -1 && b.r <= innerWidth + 1 && b.w >= 80), hscroll: document.documentElement.scrollWidth > innerWidth + 1, vw: innerWidth };
}`;
for (const [w2, h2] of [[1280, 800], [390, 844]]) {
  m = await page(`eq-presets-${w2}x${h2}`, `${BASE}/#/eq`, w2, h2, eqpProbe, 2500);
  check(`Equalizer (${w2}×${h2}): your presets shown and wrapped inside the screen`, m?.own >= 5 && m.inside && !m.hscroll, m);
  check(`…the Speaker / This album / This track choice fits`, m?.targets === 3 && m.targetsInside, m);
}

// EQ for this album: the window fits, with an assignment listed
const eaOut = (await (await fetch(`${BASE}/api/outputs`)).json())[0];
await fetch(`${BASE}/api/eq/assignments`, { method: "PUT", headers: { "content-type": "application/json" }, body: JSON.stringify({ album_id: coverAlbum.id, output_id: eaOut.id, eq: { enabled: true, preamp_db: -3, auto_preamp: false, bands: [] }, label: "A long name for a curve, to see it shortened" }) });
const eaProbe = `async () => { ${H}
  const wait = (ms) => new Promise((r) => setTimeout(r, ms));
  for (let i = 0; i < 30 && !q(".album-eq-btn"); i++) await wait(100);
  const chips = [...document.querySelectorAll(".eq-assign-chips .eq-item-chip")].map((c) => box(c));
  q(".album-eq-btn")?.click();
  for (let i = 0; i < 40 && !document.querySelector(".modal.eq-assign .ea-form"); i++) await wait(100);
  await wait(400);
  const m = q(".modal.eq-assign"), mb = m?.getBoundingClientRect();
  return { modal: box(m), chips: chips.length, chipsInside: chips.every((c) => c.l >= -1 && c.r <= innerWidth + 1), mscroll: m ? m.scrollWidth > m.clientWidth + 1 : null, hscroll: document.documentElement.scrollWidth > innerWidth + 1,
    inside: m ? [...m.querySelectorAll(".ea-row, select, .cv-actions button")].every((el) => { const r = el.getBoundingClientRect(); return r.left >= mb.left - 1 && r.right <= mb.right + 1; }) : false, vw: innerWidth, vh: innerHeight };
}`;
for (const [w2, h2] of [[1280, 800], [390, 844]]) {
  m = await page(`eq-assign-${w2}x${h2}`, `${BASE}/#/album/${coverAlbum.id}`, w2, h2, eaProbe, 2500);
  check(`album EQ (${w2}×${h2}): its chip inside the screen; the window fits, everything inside`, m?.chips === 1 && m.chipsInside && m.modal && m.modal.r <= m.vw + 1 && m.modal.l >= -1 && m.modal.b <= m.vh + 1 && !m.mscroll && !m.hscroll && m.inside, m);
}
await fetch(`${BASE}/api/eq/assignments?album_id=${coverAlbum.id}&output_id=${encodeURIComponent(eaOut.id)}`, { method: "DELETE" });

// Recently heard (Inputs view): rows with long titles stay inside the screen
{
  const net = await import("node:net");
  const EP = +(process.env.HEARTH_EP_PORT || 19377);
  const fr = (ty, payload) => { const b = Buffer.from(payload); const hd = Buffer.alloc(5); hd.writeUInt32LE(b.length + 1, 0); hd.writeUInt8(ty, 4); return Buffer.concat([hd, b]); };
  const sk = net.connect(EP, "127.0.0.1");
  await new Promise((r) => sk.once("connect", r));
  sk.on("data", () => {});
  sk.write(fr(1, JSON.stringify({ protocol: 1, id: "shots-phone", name: "Shots Phone", version: "t", playback: false, capture: true })));
  await new Promise((r) => setTimeout(r, 600));
  const inp = (await (await fetch(`${BASE}/api/inputs`)).json()).find((x) => x.name.startsWith("Shots Phone"));
  const z0 = (await (await fetch(`${BASE}/api/zones`)).json())[0];
  await fetch(`${BASE}/api/zones/${z0.id}/input`, { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ id: inp.id }) });
  for (const t of ["A song with a really quite long title that goes on and on", "Second", "Third"]) {
    sk.write(fr(28, JSON.stringify({ dev: "capture", source: "android", playing: true, title: t, artist: "An artist with a long name too", album: "And an album", player: "Some Podcast App" })));
    await new Promise((r) => setTimeout(r, 400));
  }
  const histProbe = `() => { ${H}
    const rows = [...document.querySelectorAll(".heard-row")].map((r) => box(r));
    const whens = [...document.querySelectorAll(".heard-when")].map((r) => box(r));
    return { rows: rows.length, inside: rows.every((b) => b.l >= -1 && b.r <= innerWidth + 1) && whens.every((b) => b.r <= innerWidth + 1), hscroll: document.documentElement.scrollWidth > innerWidth + 1, vw: innerWidth };
  }`;
  for (const [w2, h2] of [[1280, 800], [390, 844]]) {
    m = await page(`history-${w2}x${h2}`, `${BASE}/#/inputs`, w2, h2, histProbe, 2500);
    check(`Recently heard (${w2}×${h2}): rows and their times inside the screen`, m?.rows === 3 && m.inside && !m.hscroll, m);
  }
  await fetch(`${BASE}/api/zones/${z0.id}/control`, { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ action: "stop" }) });
  sk.destroy();
}

// Inputs: the medium chip fits in each input row (a phone too)
{
  // a phone-like input (this test server has no audio inputs of its own)
  const netm = await import("node:net");
  const frm = (ty, payload) => { const b = Buffer.from(payload); const hd = Buffer.alloc(5); hd.writeUInt32LE(b.length + 1, 0); hd.writeUInt8(ty, 4); return Buffer.concat([hd, b]); };
  const skm = netm.connect(+(process.env.HEARTH_EP_PORT || 19377), "127.0.0.1");
  await new Promise((r) => skm.once("connect", r));
  skm.on("data", () => {});
  skm.write(frm(1, JSON.stringify({ protocol: 1, id: "shots-media", name: "Turntable corner with a long name", version: "t", playback: false, capture: true })));
  await new Promise((r) => setTimeout(r, 600));
  const inpList = await (await fetch(`${BASE}/api/inputs`)).json();
  if (inpList[0]) await fetch(`${BASE}/api/inputs/${encodeURIComponent(inpList[0].id)}/media`, { method: "PUT", headers: { "content-type": "application/json" }, body: JSON.stringify({ default: "reel", allowed: ["reel", "cassette"] }) });
  const medProbe = `async () => { ${H}
    for (let i = 0; i < 30 && !document.querySelector(".input-medium"); i++) await new Promise((r) => setTimeout(r, 100));
    const rows = [...document.querySelectorAll(".live-inputs li")];
    const parts = rows.flatMap((r) => [...r.children].map((c) => box(c)));
    return { rows: rows.length, chips: document.querySelectorAll(".input-medium").length, inside: parts.every((b) => b.l >= -1 && b.r <= innerWidth + 1), hscroll: document.documentElement.scrollWidth > innerWidth + 1, vw: innerWidth };
  }`;
  for (const [w2, h2] of [[1280, 800], [390, 844]]) {
    m = await page(`inputs-media-${w2}x${h2}`, `${BASE}/#/inputs`, w2, h2, medProbe, 2500);
    check(`Inputs (${w2}×${h2}): each row with its medium chip, all inside the screen`, m?.rows >= 1 && m.chips === m.rows && m.inside && !m.hscroll, m);
  }
  skm.destroy();
}

// Reports: a month of varied plays written into the database, then Overview, Time and Places
if (process.env.REPORTS_DB) {
  const { DatabaseSync } = await import("node:sqlite");
  const outsR = await (await fetch(`${BASE}/api/outputs`)).json();
  const albumsR = await (await fetch(`${BASE}/api/albums`)).json();
  const libR = [];
  for (const a of albumsR) for (const t of (await (await fetch(`${BASE}/api/albums/${a.id}`)).json()).tracks) libR.push({ ...t, album: a.title, album_id: a.id, album_artist: a.artist });
  const dbR = new DatabaseSync(process.env.REPORTS_DB);
  const insR = dbR.prepare(`INSERT INTO plays(kind, started, ended, played_ms, counted, skipped, track_id, title, artist, album, album_artist, album_id, duration_ms, zone_id, zone_name, outputs, lossless, rate, bits, medium, input_id, input_name)
    VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)`);
  let seed = 7;
  const rnd = () => ((seed = (seed * 16807) % 2147483647) / 2147483647);
  const zonesR = [[outsR[0].id, outsR[0].name], [outsR[1]?.id || outsR[0].id, outsR[1]?.name || outsR[0].name]];
  for (let day = 120; day >= 0; day--) {
    if (rnd() < 0.3) continue;
    let t = new Date(); t.setHours(0, 0, 0, 0); t = t.getTime() - day * 86400000 + (7 + Math.floor(rnd() * 15)) * 3600000;
    for (let i = 0, n = 2 + Math.floor(rnd() * 10); i < n; i++) {
      const z = zonesR[Math.floor(rnd() * 2)];
      const r = rnd(), played = [20000, 90000, 180000, 240000][Math.floor(rnd() * 4)], counted = played >= 30000 ? 1 : 0;
      const outs = JSON.stringify([{ id: z[0], name: z[1], kind: "null" }]);
      if (r < 0.65) {
        const tr = libR[Math.floor(rnd() * libR.length)];
        insR.run("library", t, t + played, played, counted, 1 - counted, tr.id, tr.title, tr.artist, tr.album, tr.album_artist, tr.album_id, 300000, z[0], z[1], outs, 1, tr.sample_rate || 44100, tr.bit_depth || 16, null, null, null);
      } else if (r < 0.85) {
        insR.run("radio", t, t + played, played, counted, 1 - counted, null, `Song ${Math.floor(rnd() * 20)}`, ["DJ Aurora", "Night Shift"][Math.floor(rnd() * 2)], "Hearth FM", "", null, null, z[0], z[1], outs, 0, null, null, null, null, null);
      } else {
        const m = ["vinyl", "cassette", "reel"][Math.floor(rnd() * 3)];
        insR.run("input", t, t + played * 3, played * 3, 1, 0, null, m[0].toUpperCase() + m.slice(1), "", "Line in", "", null, null, z[0], z[1], outs, null, null, null, m, "local", "Line in");
      }
      t += played + Math.floor(rnd() * 900000);
    }
  }
  dbR.close();
  const repProbe = (sel) => `async () => { ${H}
    for (let i = 0; i < 40 && !document.querySelector("${sel}"); i++) await new Promise((r) => setTimeout(r, 150));
    await new Promise((r) => setTimeout(r, 400));
    const cards = [...document.querySelectorAll(".viz-card, .stat-tile, .report-filters, .yr-chapter, .yr-cover, .yr-chip")].map((c) => box(c));
    return { found: !!document.querySelector("${sel}"), cards: cards.length, inside: cards.every((b) => b.l >= -1 && b.r <= innerWidth + 1), hscroll: document.documentElement.scrollWidth > innerWidth + 1, vw: innerWidth,
      error: document.querySelector(".reports .empty")?.textContent || null };
  }`;
  for (const [tab, sel] of [["overview", ".time-bars"], ["time", ".heatmap"], ["places", ".viz-ring"], ["top", ".rank-bars"], ["year", ".yr-hours"]]) {
    for (const [w2, h2] of [[1280, 900], [390, 844]]) {
      m = await page(`reports-${tab}-${w2}x${h2}`, `${BASE}/#/history/${tab}`, w2, h2, repProbe(sel), 2500);
      check(`Reports ${tab} (${w2}×${h2}): its charts drawn, every card inside the screen`, m?.found && m.cards >= 2 && m.inside && !m.hscroll && !m.error, m);
    }
  }
  // the whole story in one tall picture (to look at)
  m = await page("reports-year-tall", `${BASE}/#/history/year`, 1280, 5200, repProbe(".yr-hours"), 2500);
  check("Reports year (tall): every chapter inside the screen", m?.found && m.inside && !m.hscroll, m);
}

// History (Recently played): rows inside the screen on a desktop and a phone
{
  const zh = (await (await fetch(`${BASE}/api/zones`)).json())[0];
  await fetch(`${BASE}/api/zones/${zh.id}/queue`, { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ album_id: coverAlbum.id, mode: "replace" }) });
  await new Promise((r) => setTimeout(r, 2500));
  await fetch(`${BASE}/api/zones/${zh.id}/control`, { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ action: "next" }) });
  await new Promise((r) => setTimeout(r, 1500));
  await fetch(`${BASE}/api/zones/${zh.id}/control`, { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ action: "stop" }) });
  const playsProbe = `async () => { ${H}
    for (let i = 0; i < 30 && document.querySelectorAll(".play-row").length < 2; i++) await new Promise((r) => setTimeout(r, 100));
    const rows = [...document.querySelectorAll(".play-row, .play-day-head, .plays-tools, .view-head")].map((r) => box(r));
    return { rows: document.querySelectorAll(".play-row").length, inside: rows.every((b) => b.l >= -1 && b.r <= innerWidth + 1), hscroll: document.documentElement.scrollWidth > innerWidth + 1, vw: innerWidth };
  }`;
  for (const [w2, h2] of [[1280, 800], [390, 844]]) {
    m = await page(`plays-${w2}x${h2}`, `${BASE}/#/history`, w2, h2, playsProbe, 2500);
    check(`History (${w2}×${h2}): plays, day heads and filters inside the screen`, m?.rows >= 2 && m.inside && !m.hscroll, m);
  }
}

// tag extras: the tag page with its picture, description and links; the overview's tiles;
// the Edit window, on a desktop and a phone
const tagJson = (method, path, body) => fetch(BASE + "/api" + path, { method, headers: { "content-type": "application/json" }, body: body ? JSON.stringify(body) : undefined }).then((r) => r.json());
const tg = await tagJson("POST", "/tags", { name: "Dream pop" });
await tagJson("PATCH", `/tags/${tg.id}`, { icon: "z-music", description: "Ethereal, **reverb-soaked** pop.\n\nSee [Wikipedia](https://en.wikipedia.org/wiki/Dream_pop) for more.", links: [{ name: "Wikipedia", url: "https://en.wikipedia.org/wiki/Dream_pop" }, { name: "Discogs", url: "https://www.discogs.com/style/dream+pop" }] });
// a 64×64 gradient PNG as its picture
const { deflateSync } = await import("node:zlib");
const crc = (b) => { let c = ~0; for (const x of b) { c ^= x; for (let k = 0; k < 8; k++) c = (c >>> 1) ^ (0xedb88320 & -(c & 1)); } return ~c >>> 0; };
const chunk = (t, d) => { const len = Buffer.alloc(4); len.writeUInt32BE(d.length); const td = Buffer.concat([Buffer.from(t), d]); const c = Buffer.alloc(4); c.writeUInt32BE(crc(td)); return Buffer.concat([len, td, c]); };
const raw = Buffer.concat(Array.from({ length: 64 }, (_, y) => Buffer.concat([Buffer.from([0]), ...Array.from({ length: 64 }, (_, x) => Buffer.from([x * 4, 80, y * 4]))])));
const ihdr = Buffer.alloc(13); ihdr.writeUInt32BE(64, 0); ihdr.writeUInt32BE(64, 4); ihdr.set([8, 2, 0, 0, 0], 8);
const pngBytes = Buffer.concat([Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]), chunk("IHDR", ihdr), chunk("IDAT", deflateSync(raw)), chunk("IEND", Buffer.alloc(0))]);
await fetch(`${BASE}/api/tags/${tg.id}/image`, { method: "PUT", headers: { "content-type": "image/png" }, body: pngBytes });
const tagProbe = `async () => { ${H}
  const wait = (ms) => new Promise((r) => setTimeout(r, ms));
  const hero = q(".tag-hero img"), out = { hero: box(q(".tag-hero")), heroLoaded: !!hero && hero.naturalWidth > 0, desc: box(q(".tag-desc")), links: document.querySelectorAll(".tag-links .tag-link").length,
    hscroll: document.documentElement.scrollWidth > innerWidth + 1, vw: innerWidth, vh: innerHeight };
  [...document.querySelectorAll(".actions .btn")].find((b) => b.textContent.includes("Edit"))?.click(); await wait(900);
  out.modal = box(q(".modal.tag-edit")); out.modalScroll = q(".modal.tag-edit") ? q(".modal.tag-edit").scrollHeight > q(".modal.tag-edit").clientHeight : null;
  out.modalPicture = !!q(".modal.tag-edit .te-picture img") && q(".modal.tag-edit .te-picture img").naturalWidth > 0;
  return out;
}`;
for (const [w2, h2] of [[1280, 800], [390, 844]]) {
  m = await page(`tag-page-${w2}x${h2}`, `${BASE}/#/tag/${tg.id}`, w2, h2, tagProbe, 2500);
  check(`tag page (${w2}×${h2}): the picture loaded in the header`, m?.heroLoaded, m);
  check(`…nothing wider than the screen`, m && !m.hscroll, m);
  check(`…the Edit window fits the screen (scrolls inside if needed), with the picture`, m?.modal && m.modal.r <= m.vw + 1 && m.modal.b <= m.vh + 1 && m.modal.l >= -1 && m.modalPicture, m);
  if (w2 > 760) check(`…description and links shown`, m?.desc && m.links === 2, m);
}
const tilesProbe = `() => { ${H} const t = q('.tag-tile[data-tag="${tg.id}"]'); const img = t?.querySelector("img"); return { tile: box(t), loaded: !!img && img.naturalWidth > 0, hscroll: document.documentElement.scrollWidth > innerWidth + 1 }; }`;
m = await page("tags-overview", `${BASE}/#/tags`, 1280, 800, tilesProbe, 2500);
check("tag overview: tags with a picture as tiles", m?.tile && m.loaded && m.tile.w > 100 && Math.abs(m.tile.w - m.tile.h) < 2, m);

// the Display panel stays at its button when a choice redraws Now Playing
const panelProbe = `async () => { ${H}
  const wait = (ms) => new Promise((r) => setTimeout(r, ms));
  q(".np-view-btns .np-display-btn").click(); await wait(800);
  const btn = box(q(".np-view-btns .np-display-btn")), p1 = box(q(".popover.display-panel"));
  q('.popover.display-panel .seg.dp-style [data-value="led"]').click(); await wait(800);
  const p2 = box(q(".popover.display-panel")), btn2 = box(q(".np-view-btns .np-display-btn"));
  return { btn, btn2, p1, p2, vw: innerWidth };
}`;
await setProfile({ np_display: "vu", vu: { style: "vintage" } });
m = await page("display-panel", kiosk, 1280, 800, panelProbe, 3000);
check("Display panel: opens at its button (top right)", m?.p1 && m.btn && m.p1.r > m.vw / 2 && Math.abs(m.p1.t - m.btn2.b) < 40, m);
check("…another meter chosen: still at its button, not in the corner", m?.p2 && Math.abs(m.p2.l - m.p1.l) < 2 && Math.abs(m.p2.t - m.p1.t) < 2 && m.p2.l > 20, m);

// the appliance look (a Hearth Pi's screen): the VU view edge to edge, no buttons
await setProfile({ np_display: "vu", vu: { style: "vintage", channels: "stereo" } });
const appProbe = `() => { ${H} const c = q(".np-vu-canvas"); return { meter: box(c), btns: shown(q(".np-view-btns")), vw: innerWidth, vh: innerHeight, appliance: document.documentElement.classList.contains("appliance") }; }`;
m = await page("vu-appliance-1920x480", kiosk.replace("kiosk=1", "kiosk=1&appliance=1"), 1920, 480, appProbe, 3500);
check("appliance look: the VU view fills the whole screen", m?.appliance && m.meter && m.meter.l <= 0.5 && m.meter.t <= 0.5 && m.meter.r >= m.vw - 0.5 && m.meter.b >= m.vh - 0.5, m);
check("…without buttons", m && !m.btns, m);
// a screen with its own view: the VU meter although the profile says Now Playing
await setProfile({ np_display: "cover" });
m = await page("vu-own-view", kiosk.replace("kiosk=1", "kiosk=1&appliance=1&view=vu"), 1920, 480, appProbe, 3500); // (a manual address; Pis get theirs from the server)
check("a screen with its own view: the VU meter, the profile says Now Playing", m?.meter && m.appliance && !m.btns, m);
await setProfile({ np_display: "vu" });
m = await page("vu-panel-1920x480", kiosk, 1920, 480, appProbe, 3500);
check("without it (other devices): the panel with a margin, and the buttons", m && !m.appliance && m.btns && m.meter && m.meter.t > 4, m);
await setProfile({ np_display: "cover" });

// drag and drop with the mouse: a queue row and a playlist row by their grips
const drag = (rowSel, from, to) => async (send, ev) => {
  const pts = await ev(`(() => { if (!document.querySelectorAll(${JSON.stringify(rowSel)}).length) return null; const rows = [...document.querySelectorAll(${JSON.stringify(rowSel)})];
    const g = rows[${from}].querySelector(".drag-handle").getBoundingClientRect(), t = rows[${to}].getBoundingClientRect();
    return { x: g.left + g.width / 2, y: g.top + g.height / 2, ty: ${to} < ${from} ? t.top + 4 : t.bottom - 4 }; })()`);
  if (!pts) return;
  await ev(`window.__moves = []; { const f = window.fetch; window.fetch = (u, i) => { if (String(u).includes("/move")) window.__moves.push(i && i.body); return f(u, i); }; }`);
  const mouse = (type, y, buttons = 1) => send("Input.dispatchMouseEvent", { type, x: pts.x, y, button: "left", buttons, clickCount: 1 });
  await mouse("mousePressed", pts.y);
  for (let i = 1; i <= 8; i++) { await mouse("mouseMoved", pts.y + ((pts.ty - pts.y) * i) / 8); await sleep(40); }
  await mouse("mouseReleased", pts.ty, 0);
  await sleep(900);
};
for (const a of albums.filter((a) => a.id !== album.id)) await api(`/zones/${zone.id}/queue`, { album_id: a.id, mode: "append" });
await sleep(500);
const zq = async () => (await api(`/zones/${zone.id}`)).queue.map((q) => q.track_id);
const q0 = await zq();
if (q0.length >= 4) {
  m = await page("queue-drag", `${BASE}/#/queue`, 1280, 800, `() => [...document.querySelectorAll(".queue-list li")].length`, 2000, { before: drag(".queue-list li", 3, 1), storage: { "hearth.zone": zone.id } });
  const q1 = await zq();
  check("queue: dragging a row by its grip with the mouse moves it", JSON.stringify(q1) === JSON.stringify([q0[0], q0[3], q0[1], q0[2], ...q0.slice(4)]), { q0, q1 });
}
const plTracks = [];
for (const a of albums) { if (plTracks.length < 3) plTracks.push(...(await api(`/albums/${a.id}`)).tracks.slice(0, 3 - plTracks.length)); }
const plNew = await api("/playlists", { name: "Drag me", track_ids: plTracks.map((t) => t.id) });
m = await page("playlist-drag", `${BASE}/#/playlist/${plNew.id}`, 1280, 800, `() => window.__moves`, 2000, { before: drag(".pl-tracks tr", 0, 2) });
const plAfter = (await api(`/playlists/${plNew.id}`)).tracks.map((t) => t.id);
check("playlist: dragging the first row to the end", JSON.stringify(plAfter) === JSON.stringify([plTracks[1].id, plTracks[2].id, plTracks[0].id]), { plAfter, before: plTracks.map((t) => t.id), moves: m });
m = await page("playlist-drag-390", `${BASE}/#/playlist/${plNew.id}`, 390, 844, `() => { ${H} return { hscroll: document.documentElement.scrollWidth > innerWidth + 1, grip: box(document.querySelector(".pl-tracks .drag-handle")), vw: innerWidth }; }`, 2000);
check("…on a phone the grips show and nothing is wider than the screen", m?.grip && m.grip.w > 0 && !m.hscroll, m);
// the artist page: the pencil on the picture
const artistId = album.artist_id;
m = await page("artist-pencil", `${BASE}/#/artist/${artistId}`, 1280, 800, `() => { ${H} const a = q(".artist-hero .art"); a.dispatchEvent(new MouseEvent("mouseover", { bubbles: true })); return { art: box(a), pen: box(q(".artist-hero .cover-change")) }; }`, 2000);
check("artist page: the pencil sits on the picture", m?.pen && m.art && m.pen.l >= m.art.l && m.pen.r <= m.art.r && m.pen.b <= m.art.b + 1 && m.pen.t >= m.art.t, m);

await api(`/zones/${zone.id}/control`, { action: "stop" });

// the Review page (ripping and recording plan, phase 1): the list and a draft's editor
const rvDraft = await api("/drafts/test", { source: "Turntable in the living room, 26 Nov", album: "A rather long album title for the layout check", album_artist: "Somebody With A Long Name",
  tracks: [{ title: "First track with quite a long title indeed", artist: "Somebody With A Long Name", seconds: 1 }, { title: "Second", seconds: 1 }, { title: "Cut off", seconds: 1, incomplete: true }] });
await api("/drafts/test", { tracks: [{ seconds: 1 }] });
const reviewProbe = `() => { ${H}
  const cards = [...document.querySelectorAll(".rv-card")].map(box), inputs = [...document.querySelectorAll(".rv-editor input:not([type=checkbox]), .rv-tracks input:not([type=checkbox])")].filter(shown).map(box);
  const nav = q('#nav a[data-route="review"]'), badge = q('#nav a[data-route="review"] .nav-badge');
  return { hscroll: document.documentElement.scrollWidth > innerWidth + 1, vw: innerWidth, cards: cards.length, maxCard: Math.max(0, ...cards.map((c) => c.r)), inputs: inputs.length,
    maxInput: Math.max(0, ...inputs.map((c) => c.r)), minInputW: Math.min(9999, ...inputs.map((c) => c.w)), badge: badge && !badge.hidden ? box(badge) : null, navLink: box(nav), navShown: shown(nav),
    actions: box(q(".rv-actions")), table: box(q(".rv-tracks")) };
}`;
for (const [w2, h2] of [[1280, 800], [390, 844]]) {
  m = await page(`review-${w2}`, `${BASE}/#/review`, w2, h2, reviewProbe);
  check(`Review list (${w2}px): two drafts, nothing wider than the screen${w2 > 760 ? ", the count on the nav link" : ""}`, m && m.cards === 2 && !m.hscroll && m.maxCard <= m.vw + 1 && (w2 <= 760 || (m.badge && m.badge.r <= m.navLink.r + 1)), m);
  m = await page(`review-draft-${w2}`, `${BASE}/#/review/${rvDraft.id}`, w2, h2, reviewProbe);
  check(`a draft's editor (${w2}px): fields and tracks fit, inputs usable`, m && m.inputs >= 13 && !m.hscroll && m.maxInput <= m.vw + 1 && m.minInputW >= 40 && m.table.r <= m.vw + 1, m);
}
// a recording's waveform (phase 3): fits the screen, and a cut drags with the mouse
const rvRec = await api("/drafts/test", { session: true, tail: 1, album: "Cut with the mouse", tracks: [{ title: "One", gap: 0.5, seconds: 2, freq: 440 }, { title: "Two", gap: 1, seconds: 2, freq: 660 }] });
const recProbe = `() => { ${H}
  const wb = box(q(".rv-wave-box")), cuts = [...document.querySelectorAll(".rv-cut")].map(box), labels = [...document.querySelectorAll(".rv-part-label")].map(box);
  const bars = [...document.querySelectorAll(".rv-rec-bar")].map(box);
  return { hscroll: document.documentElement.scrollWidth > innerWidth + 1, vw: innerWidth, wave: wb, cuts: cuts.length, cutInBox: cuts.every((c) => c.l >= wb.l - 8 && c.r <= wb.r + 8 && c.h >= wb.h - 2),
    minCutW: Math.min(99, ...cuts.map((c) => c.w)), labels: labels.length, maxBar: Math.max(0, ...bars.map((b) => b.r)), end: q('.rv-cut[data-part="0"][data-edge="end"]')?.getAttribute("aria-valuenow"),
    dirty: !!q(".rv-rec.dirty"), peaks: (q(".rv-peaks")?.getAttribute("d") || "").length };
}`;
const dragCut = async (send, ev) => {
  await ev(`document.querySelector(".rv-wave-box")?.scrollIntoView({ block: "center" })`);
  await sleep(300);
  const pts = await ev(`(() => { const c = document.querySelector('.rv-cut[data-part="0"][data-edge="end"]'); if (!c) return null; const r = c.getBoundingClientRect(), w = document.querySelector(".rv-wave-box").getBoundingClientRect();
    return { x: r.left + r.width / 2, y: r.top + r.height / 2, dx: w.width * 0.5 / 6.5 }; })()`);
  if (!pts) return;
  const mouse = (type, x, buttons = 1) => send("Input.dispatchMouseEvent", { type, x, y: pts.y, button: "left", buttons, clickCount: 1 });
  await mouse("mousePressed", pts.x);
  for (let k = 1; k <= 8; k++) await mouse("mouseMoved", pts.x + (pts.dx * k) / 8);
  await mouse("mouseReleased", pts.x + pts.dx, 0);
  await sleep(200);
};
for (const [w2, h2] of [[1280, 800], [390, 844]]) {
  m = await page(`review-recording-${w2}`, `${BASE}/#/review/${rvRec.id}`, w2, h2, recProbe, 3000, { before: dragCut });
  check(`a recording's waveform (${w2}px): fits, cuts on it, big enough to grab, labels, the bars fit`, m && !m.hscroll && m.wave && m.wave.r <= m.vw + 1 && m.cuts === 4 && m.cutInBox && m.minCutW >= 12 && m.labels === 2 && m.maxBar <= m.vw + 1 && m.peaks > 1000, m);
  check(`…dragging a cut with the mouse moves it (2.5 s → about 3 s) and offers Save (${w2}px)`, m && Math.abs(+m.end - 3.0) < 0.15 && m.dirty, m);
}
// a CD ripping (phase 4): the drive's card with its progress fits
if (process.env.RIP_STATUS) {
  (await import("node:fs")).writeFileSync(`${process.env.RIP_STATUS}/fakesr0.inserted`, "");
  for (let i = 0; i < 40 && (await api("/rips")).drives[0]?.state !== "ripping"; i++) await sleep(250);
  const ripProbe = `() => { ${H}
    const c = q(".rip-card"), bar = q(".rip-card .rip-bar"), acts = q(".rip-card .rip-actions");
    return { hscroll: document.documentElement.scrollWidth > innerWidth + 1, vw: innerWidth, card: box(c), bar: box(bar), acts: box(acts), text: c?.textContent, stray: /\b(null|undefined)\b/.test(q("#view").textContent) };
  }`;
  for (const [w2, h2] of [[1280, 800], [390, 844]]) {
    m = await page(`review-rip-${w2}`, `${BASE}/#/review`, w2, h2, ripProbe, 2500);
    check(`a CD ripping (${w2}px): the drive's card with progress and Cancel, fitting`, m && !m.hscroll && m.card && m.card.r <= m.vw + 1 && m.bar && m.bar.w > 40 && m.acts.r <= m.card.r + 1 && /track [12] of 2/.test(m.text) && !m.stray, m);
  }
  await fetch(`${BASE}/api/rips/fakesr0/cancel`, { method: "POST" });
  for (let i = 0; i < 40 && (await api("/rips")).drives[0]?.state === "ripping"; i++) await sleep(250);
}
for (const d of (await api("/drafts")).drafts) await fetch(`${BASE}/api/drafts/${d.id}`, { method: "DELETE" });

// people (multi-user phase 1), last: creating the admin turns logins on for this server
const peopleProbe = `() => { ${H}
  const rows = [...document.querySelectorAll(".users-settings .device-row, .users-settings form, .account-settings .device-row")].map(box);
  const ub = q("#user-btn"), sb = q(".topbar .search-box");
  return { hscroll: document.documentElement.scrollWidth > innerWidth + 1, vw: innerWidth, rows, maxR: Math.max(0, ...rows.map((r) => r.r)),
    user: shown(ub) ? box(ub) : null, search: box(sb), login: box(q(".login-card")), loginShown: shown(q(".login-screen")), forms: document.querySelectorAll(".users-settings form").length };
}`;
for (const [w, hgt] of [[1280, 900], [390, 844]]) {
  m = await page(`users-setup-${w}`, `${BASE}/#/settings/users`, w, hgt, peopleProbe, 2500);
  check(`Settings → Users and roles before any user (${w}px): the setup form, nothing wider than the screen`, m && m.forms === 1 && !m.hscroll && m.maxR <= m.vw + 1 && !m.user, m);
}
const setup = await fetch(`${BASE}/api/setup`, { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ name: "Anna Example", password: "shots-pass-1", pin: "1357" }) });
const sess = (setup.headers.getSetCookie?.() || []).map((c) => c.split(";")[0]).find((c) => c.startsWith("hearth_session="));
const asAdmin = (p, b, method = "POST") => fetch(`${BASE}/api${p}`, { method, headers: { "content-type": "application/json", cookie: sess }, body: JSON.stringify(b) });
await asAdmin("/users", { name: "Ben", role: "user", password: "shots-pass-2", pin: "2468" });
await asAdmin("/users", { name: "Lisa with a rather long name", role: "listener", password: "shots-pass-3" });
await asAdmin("/devices", { label: "Kitchen Pi" });
for (const [w, hgt] of [[1280, 900], [390, 844]]) {
  m = await page(`users-admin-${w}`, `${BASE}/#/settings/users`, w, hgt, peopleProbe, 2800, { cookie: sess });
  check(`Settings → Users and roles as admin (${w}px): people and devices fit the screen`, m && m.rows.length >= 5 && !m.hscroll && m.maxR <= m.vw + 1, m);
  check(`…the person in the top bar, beside the search box, not over it (${w}px)`, m?.user && m.search && m.user.l >= m.search.r - 1 && m.user.r <= m.vw + 1, m);
  m = await page(`account-${w}`, `${BASE}/#/settings/account`, w, hgt, peopleProbe, 2500, { cookie: sess });
  check(`Settings → Account (${w}px): fits the screen`, m && m.rows.length >= 2 && !m.hscroll && m.maxR <= m.vw + 1, m);
}
await asAdmin("/settings/access", { guests: false }, "PUT");
for (const [w, hgt] of [[1280, 900], [390, 844]]) {
  m = await page(`login-${w}`, `${BASE}/#/albums`, w, hgt, peopleProbe, 2500);
  check(`the login page (${w}px): shown, the card on screen`, m?.loginShown && m.login && m.login.l >= 0 && m.login.r <= m.vw + 1 && m.login.t >= 0, m);
}
await asAdmin("/settings/access", { guests: true }, "PUT");
// History → People (admins; the fixture's plays are from before accounts, so one row)
const pplProbe = `() => { ${H} const cards = [...document.querySelectorAll(".people-report .viz-card")].map(box);
  return { hscroll: document.documentElement.scrollWidth > innerWidth + 1, vw: innerWidth, cards, maxR: Math.max(0, ...cards.map((c) => c.r)) }; }`;
for (const [w, hgt] of [[1280, 900], [390, 844]]) {
  m = await page(`people-${w}`, `${BASE}/#/history/people`, w, hgt, pplProbe, 3000, { cookie: sess, storage: { "hearth.reports": JSON.stringify({ period: "all" }) } });
  check(`History → People (${w}px): the cards, nothing wider than the screen`, m && m.cards.length === 5 && !m.hscroll && m.maxR <= m.vw + 1, m);
}
// The focus ring a knob moves on a bridge's screen (knob plan, phase 5; hearth.ui.focus): on an
// album card on a kiosk-sized screen, clearly drawn and not clipped by the grid
const focusProbe = `() => { ${H} const el = q(".hearth-focus"); const cs = el && getComputedStyle(el);
  return { vw: innerWidth, vh: innerHeight, box: box(el), outline: cs && cs.outlineStyle, width: cs && parseFloat(cs.outlineWidth), shadow: cs && cs.boxShadow }; }`;
m = await page("focus-ring-1280", `${BASE}/#/albums`, 1280, 800, focusProbe, 2800, {
  cookie: sess,
  before: async (_send, ev) => { await ev(`(() => { const a = document.querySelector("#view .card[data-album]"); a?.classList.add("hearth-focus"); a?.scrollIntoView({ block: "nearest" }); return !!a; })()`); await sleep(300); },
});
check("the knob's focus ring: drawn round an album card (3 px outline and a glow), on screen", m?.box && m.outline === "solid" && m.width >= 3 && m.shadow && m.shadow !== "none" && m.box.l >= 0 && m.box.r <= m.vw + 1 && m.box.t >= 0 && m.box.b <= m.vh + 1, m);
function hitJs(a, b) { return a.l < b.r - 1 && b.l < a.r - 1 && a.t < b.b - 1 && b.t < a.b - 1; }
console.log(JSON.stringify({ failures }));
process.exit(0);
