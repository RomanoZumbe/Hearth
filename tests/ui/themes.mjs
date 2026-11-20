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
