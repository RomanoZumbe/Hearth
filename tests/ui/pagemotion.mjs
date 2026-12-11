// UI test "pagemotiongui": a theme's [motion] page sets how a page change animates (none,
// fade, slide, rise, zoom) and how fast. Only a change of page animates (not a redraw of the
// same page, not typing in the search); the old page goes out in a layer over the view while
// the new one comes in; slide goes back the other way, and up into Now Playing. The theme
// editor has the section with "Try it". Reduced motion: no animation.
import "./lib.mjs";

const root = w.document.documentElement;
const stored = () => JSON.parse(w.localStorage.getItem("hearth.theme") || "null");
const until = async (cond, ms = 5000) => { for (let t = 0; t < ms; t += 50) { if (await cond()) return true; await sleep(50); } return !!(await cond()); };
const nord = await (await nativeFetch(`${BASE}/api/themes/nord/export`)).text();
const named = (name) => nord.replace(/^name = .*$/m, `name = "${name}"`);
const imp = async (name, motion) => (await nativeFetch(`${BASE}/api/themes/import`, { method: "POST", headers: authHeaders, body: `${named(name)}\n${motion}\n` })).json();
const bad = await nativeFetch(`${BASE}/api/themes/import`, { method: "POST", headers: authHeaders, body: `${named("Bad")}\n[motion]\npage = "spin"\n` });
check("an unknown page animation is refused", bad.status === 400, `${bad.status}`);
const slide = await imp("Sliding", "[motion]\npage = \"slide\"\nspeed = 400");
check("API: the theme's motion", slide.look?.motion?.page === "slide" && slide.look.motion.speed === 400, JSON.stringify(slide.look));

await import(`${WEB}/app.js`);
await sleep(1000);
const albums = await api("/albums");
const fresh = () => !$(".page-old") && !$("#view.page-in");

await go("#/albums"); await sleep(700);
await go(`#/album/${albums[0].id}`); await sleep(700);
check("no theme motion: a page change doesn't animate", fresh());

await go("#/settings/appearance"); await sleep(700);
$$(".theme-card").find((c) => text(c).includes("Sliding")).click();
check("the theme applied: data-page-motion and the speed", await until(() => root.dataset.pageMotion === "slide") && root.style.getPropertyValue("--page-speed") === "400ms" && stored()?.attrs?.["page-motion"] === "slide",
  `${root.dataset.pageMotion} ${root.style.getPropertyValue("--page-speed")}`);

await go("#/albums"); await sleep(1000);
await until(fresh, 1500);
await go(`#/album/${albums[0].id}`);
check("album opened: the old page goes out in a layer, the new one comes in, forwards", await until(() => $("#view.page-in") && $(".page-old")) && root.dataset.pageDir === "fwd" && $(".page-old").getAttribute("aria-hidden") === "true" && !!$(".page-old .card"),
  root.dataset.pageDir);
check("…the old layer comes after the view (the new page is found first)", $("#view").nextElementSibling === $(".page-old") && !$("#view .card[data-album]"));
check("…the layer is gone after the animation", await until(fresh, 1500));
await go("#/albums");
check("back to the albums: backwards", await until(() => $("#view.page-in")) && root.dataset.pageDir === "back", root.dataset.pageDir);
await until(fresh, 1500);
await go("#/now");
check("into Now Playing: up", await until(() => $("#view.page-in")) && root.dataset.pageDir === "up", root.dataset.pageDir);
await until(fresh, 1500);
await go("#/artists");
check("out of Now Playing: down", await until(() => $("#view.page-in")) && root.dataset.pageDir === "down", root.dataset.pageDir);
await until(fresh, 1500);
await go("#/settings/appearance");
check("further down the sidebar: forwards", await until(() => $("#view.page-in")) && root.dataset.pageDir === "fwd", root.dataset.pageDir);
await until(fresh, 1500);

await go("#/albums"); await sleep(400); await until(fresh, 1500);
w.dispatchEvent(new w.HashChangeEvent("hashchange"));
await sleep(400);
check("a redraw of the same page doesn't animate", fresh());
await go("#/search/a"); await until(fresh, 1500); await sleep(400);
w.history.replaceState(null, "", "#/search/ab"); w.dispatchEvent(new w.HashChangeEvent("hashchange")); await sleep(400);
check("typing in the search doesn't animate", fresh());

// the editor: the section and Try it
await go("#/settings/appearance"); await sleep(600); await until(fresh, 1500);
[...$$(".theme-toolbar button")].find((b) => /Edit theme|Customise/.test(text(b))).click(); await sleep(400);
const row = $('[data-look="motion.page"]');
check("theme editor: Page changes, with the animation and its duration", !!row && row.querySelector("select").value === "slide" && !!$('[data-look="motion.speed"] input[type=range]'));
const sel = () => $('[data-look="motion.page"] select');
sel().value = "zoom"; sel().dispatchEvent(new w.Event("change")); await sleep(200);
check("…changing it previews at once", root.dataset.pageMotion === "zoom", root.dataset.pageMotion);
[...$$(".te-row button")].find((b) => text(b) === "Try it").click();
check("…Try it animates the page", !!$("#view.page-in") && !!$(".page-old"));
await until(fresh, 1500);
sel().value = "none"; sel().dispatchEvent(new w.Event("change")); await sleep(200);
check("…none: no animation", root.dataset.pageMotion === "none", root.dataset.pageMotion);
await go("#/albums"); await sleep(300);
check("…and page changes don't animate", fresh());

// reduced motion wins
const mm = w.matchMedia;
w.matchMedia = (q) => ({ matches: /reduced-motion/.test(q), addEventListener() {}, removeEventListener() {} });
root.dataset.pageMotion = "fade";
await go("#/artists"); await sleep(200);
check("reduced motion: no animation", fresh());
w.matchMedia = mm;

check("no JS errors", errors.length === 0, errors.join("\n"));
console.log(JSON.stringify({ failures }));
process.exit(0);
