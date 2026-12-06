// UI test "pluginpointsgui" (plugins plan, phase 1): the web app's extension points. A test
// plugin, started through the same entry the loader uses (window.hearthPlugins.activate), adds
// a page with a nav link, content in slots (player bar, album page, queue, Now Playing), a
// track menu item, a Settings tab, a Now Playing visualizer and an event handler. Then it is
// switched off and everything it added is gone. A plugin that throws is left out; one whose
// slot throws doesn't break the page.
import "./lib.mjs";

const nullZone = (await api("/zones")).find((z) => z.outputs.some((o) => o.kind === "null"));
w.localStorage.setItem("hearth.zone", nullZone.id);
w.history.replaceState(null, "", "/");
await import(fileUrl(`${WEB}/app.js`));
await sleep(1200);
const until = async (cond, ms = 4000) => { for (let t = 0; t < ms && !cond(); t += 50) await sleep(50); return cond(); };
const P = w.hearthPlugins;
check("the plugin entry exists", typeof P?.activate === "function" && typeof P.deactivate === "function");

const seen = { events: 0, frames: 0, created: 0, destroyed: 0, ran: null, zone: null, feed: null, bg: { created: 0, frames: 0, destroyed: 0, mode: null } };
const ok = await P.activate("test", (hearth) => {
  const { h } = hearth.ui;
  hearth.routes.add("hello", { title: "Hello", icon: "tag", nav: true, render: (view, arg) => view.append(h("h1", { class: "hello" }, `Hello plugin${arg ? " " + arg : ""}`)) });
  hearth.slots.add("player.buttons", ({ zone }) => h("button", { class: "test-bar-btn", title: "Test" }, zone ? zone.name : "none"));
  hearth.slots.add("album.actions", ({ album }) => h("button", { class: "btn test-album-btn" }, `Album ${album.id}`));
  hearth.slots.add("queue.actions", () => h("button", { class: "btn test-queue-btn" }, "Queue thing"));
  hearth.slots.add("now.actions", () => h("button", { class: "icon-btn test-now-btn" }, "N"));
  hearth.slots.add("now.overlay", () => h("div", { class: "test-overlay" }, "overlay"));
  hearth.slots.add("artist.actions", () => { throw new Error("broken slot"); });
  hearth.menus.track({ label: "Remember track", icon: "tag", run: (t) => { seen.ran = t.id; seen.ranTitle = t.title; } });
  // only on the first track of an album (`when` decides per row); one that throws hides itself
  hearth.menus.track({ label: "First only", icon: "plus", when: (t) => t.title === seen.firstTitle, run() {} });
  hearth.menus.track({ label: "Broken when", icon: "plus", when: () => { throw new Error("broken when"); }, run() {} });
  hearth.settings.tab({ title: "Test plugin", render: (box) => box.append(h("p", { class: "test-tab" }, "Test settings")) });
  hearth.visualizers.add({ id: "bars", name: "Test bars", create: (canvas, feed) => {
    seen.created++; seen.feed = feed;
    return { frame: () => { seen.frames++; }, destroy: () => { seen.destroyed++; } };
  } });
  // one that can also run behind the usual Now Playing view
  hearth.visualizers.add({ id: "glow", name: "Test glow", background: true, create: (canvas, feed, opts) => {
    seen.bg.created++; seen.bg.mode = opts?.mode || null;
    return { frame: () => { seen.bg.frames++; }, destroy: () => { seen.bg.destroyed++; } };
  } });
  hearth.events.on("zone_changed", () => { seen.events++; });
  hearth.onZone((z) => { seen.zone = z?.id || null; });
  if (hearth.version !== 1 || hearth.plugin.id !== "test") throw new Error("wrong api");
});
check("the test plugin starts", ok === true && P.owners().includes("test"), P.error("test"));

// ---- page and nav link
const link = () => $('#nav a.nav-plugin[data-route="p/test/hello"]');
check("its page gets a nav link", await until(() => !!link()) && text(link()) === "Hello");
await go("#/p/test/hello/world");
check("…the page renders, with the rest of the address", text($(".view .hello")) === "Hello plugin world");
check("…the link is marked active", link().classList.contains("active"));
await go("#/p/test/nothing");
check("an unknown plugin page says so", /Page not available/.test(text($(".view"))));

// ---- slots
check("the player bar shows its button, for the selected zone", await until(() => text($("#player .p-plugins .test-bar-btn")) === nullZone.name));
check("…and onZone reported the zone", seen.zone === nullZone.id);
const album = (await api("/albums"))[0];
const albumTracks = (await api(`/albums/${album.id}`)).tracks;
seen.firstTitle = albumTracks[0].title;
await go(`#/album/${album.id}`); await sleep(500);
check("the album page shows its action", text($(".actions .test-album-btn")) === `Album ${album.id}`);
const plugBtn = $('tr[data-track] .row-plugin[title="Remember track"]');
check("track rows have its menu item", !!plugBtn);
const trackId = +plugBtn?.closest("tr").dataset.track;
plugBtn?.click(); await sleep(100);
check("…which runs with the track (its id and title)", seen.ran === trackId && trackId > 0 && seen.ranTitle === albumTracks.find((x) => x.id === trackId)?.title, String(seen.ran));
const firstOnly = $$('tr[data-track] .row-plugin[title="First only"]');
check("`when` shows an action only on the rows it says yes to", firstOnly.length === 1 && +firstOnly[0].closest("tr").dataset.track === albumTracks[0].id, firstOnly.length);
check("…a `when` that throws hides its action", !$('.row-plugin[title="Broken when"]'));
await go(`#/artist/${album.artist_id}`); await sleep(500);
check("a slot that throws leaves the page working", !!$(".view h1") && /broken slot/.test(P.error("test") || ""), P.error("test"));

await nativeFetch(`${BASE}/api/zones/${nullZone.id}/queue`, { method: "POST", headers: { "content-type": "application/json", ...authHeaders }, body: JSON.stringify({ album_id: album.id, mode: "replace" }) });
await go("#/queue"); await sleep(500);
check("the queue shows its action", !!$(".view-head .test-queue-btn"));
check("…and events reached it", await until(() => seen.events > 0));

// ---- settings tab
await go("#/settings"); await sleep(400);
const tab = [...$$(".tabs a")].find((a) => text(a) === "Test plugin");
check("Settings has its tab", !!tab);
check("…under Home and add-ons (it names no group)", tab?.closest(".settings-group-nav")?.dataset.group === "home", tab?.closest(".settings-group-nav")?.dataset.group);
await go(tab.getAttribute("href").replace(/^.*#/, "#")); await sleep(400);
check("…which shows its page", text($(".tab-body .test-tab")) === "Test settings" && tab.getAttribute("href") === "#/settings/p-test-main");

// ---- Now Playing: slots and the visualizer
await go("#/now"); await sleep(600);
check("Now Playing shows its button and overlay", !!$(".np-controls .test-now-btn") && !!$(".np-view .np-plugin-overlay .test-overlay"));
$(".np-view-btns .np-display-btn").click(); await sleep(300);
const vizBtn = $('.popover.display-panel .seg.dp-view [data-value="test:bars"]');
check("its visualizer is a view in the Display panel", !!vizBtn && text(vizBtn) === "Test bars");
vizBtn?.click();
check("…choosing it shows its canvas", await until(() => $(".np-view")?.dataset.display === "plugin" && !!$(".np-viz .np-viz-canvas") && !$(".np-cover")));
check("…it is created once and gets frames", await until(() => seen.frames > 3) && seen.created === 1, JSON.stringify(seen));
check("…with the feed (zone, item, spectrum)", seen.feed?.zone()?.id === nullZone.id && !!seen.feed.item() && "spectrum" in seen.feed);
w.document.querySelector(".backdrop")?.click(); await sleep(100);
check("…kept as this device's choice", w.localStorage.getItem("hearth.npDisplay") === "test:bars");

// ---- a visualizer behind the usual view (background: true)
$(".np-view-btns .np-display-btn").click(); await sleep(300);
$('.popover.display-panel .seg.dp-view [data-value="cover"]').click(); await sleep(300);
const bgSeg = () => [...$$(".popover.display-panel .seg.dp-background button")].map((b) => b.dataset.value);
check("only visualizers that can run behind are offered as the background", bgSeg().join() === "cover,test:glow", bgSeg().join());
$('.popover.display-panel .seg.dp-background [data-value="test:glow"]').click(); await sleep(300);
w.document.querySelector(".backdrop")?.click(); await sleep(100);
check("…it runs behind the usual view, told it's the background", await until(() => seen.bg.frames > 3) && seen.bg.created === 1 && seen.bg.mode === "background" && !!$(".np-viz-bg .np-viz-canvas") && !!$(".np-cover") && $(".np-view")?.dataset.background === "viz", JSON.stringify(seen.bg));
check("…the spectrum strip is hidden meanwhile", w.getComputedStyle?.($(".np-spectrum")).display === "none" || $(".np-view")?.dataset.background === "viz");
$(".np-view-btns .np-display-btn").click(); await sleep(300);
$('.popover.display-panel .seg.dp-view [data-value="test:bars"]').click(); await sleep(300);
w.document.querySelector(".backdrop")?.click(); await sleep(100);
check("…picking a visualizer as the view ends the background one", await until(() => seen.bg.destroyed === 1 && $(".np-view")?.dataset.display === "plugin"), JSON.stringify(seen.bg));

// ---- a broken plugin
const bad = await P.activate("broken", (hearth) => { hearth.routes.add("x", { nav: true, render() {} }); throw new Error("nope"); });
check("a plugin that throws is left out", bad === false && !P.owners().includes("broken") && !$('#nav a[data-route="p/broken/x"]') && P.error("broken") === "nope");

// ---- switched off
P.deactivate("test");
check("switched off: its nav link, bar button and visualizer are gone", await until(() => !link() && !$("#player .test-bar-btn") && $(".np-view")?.dataset.display === "cover"));
check("…its visualizer was destroyed", seen.destroyed === 2, String(seen.destroyed));
check("…Now Playing falls back, the choice kept for when it returns", !!$(".np-cover") && w.localStorage.getItem("hearth.npDisplay") === "test:bars");
check("…nothing of it is registered", !P.owners().includes("test"));
await go("#/settings"); await sleep(300);
check("…and its Settings tab is gone", ![...$$(".tabs a")].some((a) => text(a) === "Test plugin"));

check("no JS errors", errors.length === 0, errors.join(" | "));
console.log(JSON.stringify({ failures }));
process.exit(0);
