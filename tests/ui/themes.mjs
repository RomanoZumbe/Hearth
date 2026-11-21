// UI test "themes" (run via tests/run.sh).
import "./lib.mjs";

await import(`${WEB}/app.js`);
await sleep(1000);

w.confirm = () => true;
const root = w.document.documentElement;
// ---- themes
await go("#/settings");
await sleep(600);
const cards = $$(".theme-card");
const themeFiles = (await api("/themes")).length;
check("theme cards (all theme files + system)", cards.length === themeFiles + 1, `${cards.length} vs ${themeFiles} files`);
check("system active by default", text($(".theme-card.active")).includes("System"));
const dracula = cards.find((c) => text(c).includes("Dracula"));
dracula.click();
await sleep(500);
check("dracula applied: --bg", root.style.getPropertyValue("--bg") === "#282a36", root.style.getPropertyValue("--bg"));
check("derived accent-soft set", root.style.getPropertyValue("--accent-soft").includes("color-mix"));
check("variant on root", root.dataset.theme === "dark");
const saved = JSON.parse(w.localStorage.getItem("hearth.theme"));
check("theme persisted", saved?.id === "dracula" && saved.vars.accent === "#bd93f9");
check("active card updated", text($(".theme-card.active")).includes("Dracula"));
const latte = $$(".theme-card").find((c) => text(c).includes("Catppuccin Latte"));
latte.click(); await sleep(400);
check("light theme variant", root.dataset.theme === "light" && root.style.colorScheme === "light");
// ---- format v2 look + variants (Neon Tokyo: Standard, Compact, Soft)
const neonApi = (await api("/themes")).find((t) => t.id === "neon-tokyo");
check("API: look object and variants", neonApi && typeof neonApi.look === "object" && neonApi.variants?.map((v) => v.id).join() === "neon-tokyo:compact,neon-tokyo:soft,neon-tokyo:glass,neon-tokyo:arcade,neon-tokyo:hologram,neon-tokyo:vinyl-bar,neon-tokyo:night-market", JSON.stringify(neonApi?.variants?.map((v) => v.id)));
const item = $$(".theme-item").find((i) => text(i).includes("Neon Tokyo"));
const chips = item ? [...item.querySelectorAll(".theme-variants button")] : [];
check("variant chips under the card", chips.map(text).join() === "Standard,Compact,Soft,Glass,Arcade,Hologram,Vinyl Bar,Night Market", chips.map(text).join());
check("themes without variants have no chips", !$$(".theme-item").some((i) => text(i).includes("Dracula")));
chips.find((b) => text(b) === "Compact").click(); await sleep(500);
const look = () => ({ density: root.dataset.density, font: root.dataset.font, pills: root.dataset.pills, radius: root.style.getPropertyValue("--radius"), rsm: root.style.getPropertyValue("--radius-sm"), scale: root.style.getPropertyValue("--font-scale") });
let L = look();
check("Compact: density, font, pills as attributes", L.density === "compact" && L.font === "condensed" && L.pills === "match", JSON.stringify(L));
check("Compact: radius and font scale as variables", L.radius === "4px" && L.rsm === "2px" && L.scale === "0.95", JSON.stringify(L));
check("Compact: base colours kept", root.style.getPropertyValue("--accent") === "#FF3CAC");
let st = JSON.parse(w.localStorage.getItem("hearth.theme"));
check("variant id stored with attributes for first paint", st.id === "neon-tokyo:compact" && st.attrs.density === "compact" && st.vars.radius === "4px", JSON.stringify(st));
const neonItem = () => $$(".theme-item").find((i) => text(i).includes("Neon Tokyo"));
check("card active, Compact chip on", neonItem()?.querySelector(".theme-card.active") && text(neonItem().querySelector(".theme-variants .on")) === "Compact");
// the first-paint script applies the stored copy (attributes included)
for (const a of ["density", "font", "pills"]) root.removeAttribute(`data-${a}`);
root.removeAttribute("style");
const inline = [...w.document.querySelectorAll("head script")].map((s) => s.textContent).find((t) => t.includes("hearth.theme"));
w.eval(inline);
L = look();
check("first paint restores attributes and variables", L.density === "compact" && L.font === "condensed" && L.radius === "4px" && root.style.getPropertyValue("--bg") === "#080B16", JSON.stringify(L));
[...neonItem().querySelectorAll(".theme-variants button")].find((b) => text(b) === "Soft").click(); await sleep(500);
L = look();
check("Soft replaces Compact", L.density === "spacious" && L.font === "rounded" && !L.pills && L.radius === "18px" && L.scale === "1.05", JSON.stringify(L));
// reopening the page keeps the variant selected (stored id → live variant from the API)
await go("#/albums"); await go("#/settings"); await sleep(600);
check("variant still active after reopening", text(neonItem()?.querySelector(".theme-variants .on")) === "Soft" && root.dataset.density === "spacious");
[...neonItem().querySelectorAll(".theme-variants button")].find((b) => text(b) === "Standard").click(); await sleep(500);
L = look();
check("Standard: today's look, no look attributes", !L.density && !L.font && !L.radius && JSON.parse(w.localStorage.getItem("hearth.theme")).id === "neon-tokyo", JSON.stringify(L));
[...neonItem().querySelectorAll(".theme-variants button")].find((b) => text(b) === "Compact").click(); await sleep(400);
$$(".theme-card").find((c) => text(c).includes("Dracula")).click(); await sleep(400);
L = look();
check("switching to a v1 theme clears the look", !L.density && !L.font && !L.pills && !L.radius && !L.scale && root.style.getPropertyValue("--bg") === "#282a36", JSON.stringify(L));
$$(".theme-card").find((c) => text(c).includes("System")).click(); await sleep(300);
check("system resets", !root.style.getPropertyValue("--bg") && !root.dataset.theme && !w.localStorage.getItem("hearth.theme"));
// ---- local album art (folder cover.jpg in the test library); online covers need the network
const albums = await api("/albums");
const fl = albums.find((a) => a.title === "First Light"), hr = albums.find((a) => a.title === "Hi-Res Sampler");
await go(`#/album/${fl.id}`);
await sleep(300);
check("album hero has cover img", !!$(".album-head .art img") && $(".album-head .art img").getAttribute("src").endsWith(`/api/albums/${fl.id}/art`));
check("no online-cover note for local art", !text($(".album-meta")).includes("Cover Art Archive"));
await go(`#/album/${hr.id}`);
await sleep(300);
check("placeholder without art", !!$(".album-head .art .initials"));
// ---- zone rename
await go("#/zones");
await sleep(300);
const card = $$(".zone-card").find((c) => text(c).includes("Virtual Output 1"));
card.querySelector('button[title="Edit name and icon"]').click();
await sleep(100);
const input = $(".zone-panel .rename-input");
check("rename popover", !!input && input.placeholder === "Virtual Output 1");
input.value = "Kitchen";
[...$$(".zone-panel button")].find((b) => text(b) === "Save").click();
await sleep(600);
let zs = await api("/zones");
check("renamed via API", zs.some((z) => z.name === "Kitchen" && z.custom_name && z.default_name === "Virtual Output 1"));
check("zone card shows name", $$(".zone-card h3").some((h3) => text(h3) === "Kitchen"));
// group: default group name uses the custom single-output name
const zk = zs.find((z) => z.name === "Kitchen"), z2 = zs.find((z) => z.name === "Virtual Output 2");
await nativeFetch(`${BASE}/api/zones/${zk.id}/group`, { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ zones: [z2.id] }) });
await sleep(400);
zs = await api("/zones");
check("group default uses custom name", zs.some((z) => z.name === "Kitchen + Virtual Output 2"), zs.map((z) => z.name).join(" | "));
const gz = zs.find((z) => z.outputs.length === 2);
await nativeFetch(`${BASE}/api/zones/${gz.id}/name`, { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ name: "Downstairs" }) });
await nativeFetch(`${BASE}/api/zones/${gz.id}/ungroup`, { method: "POST" });
await sleep(400);
zs = await api("/zones");
check("single name survives ungroup", zs.some((z) => z.name === "Kitchen"), zs.map((z) => z.name).join(" | "));
const zk2 = zs.find((z) => z.name === "Kitchen"), z22 = zs.find((z) => z.name === "Virtual Output 2");
await nativeFetch(`${BASE}/api/zones/${zk2.id}/group`, { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ zones: [z22.id] }) });
await sleep(400);
check("group name restored on regroup", (await api("/zones")).some((z) => z.name === "Downstairs"));

check("no runtime errors", errors.length === 0, errors.join(" | "));
console.log(JSON.stringify({ failures }));
process.exit(0);
