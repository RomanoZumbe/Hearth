// UI test "pluginsgui" / "pluginsafegui" (plugins plan, phase 2): plugin packages in the web app.
// The example plugin (examples/plugins/links) sits in the server's plugins folder, switched off.
// Settings → Plugins lists it; switching it on asks to approve its permission; then the app
// loads it (its module fetched from /plugins/links/web/main.js): its nav link, page, player bar
// button and per-person storage work; its settings form changes it live; switching it off
// removes it. With "safe" (argv[3]) the app starts in safe mode (#/?noplugins): the plugin is on
// but not loaded.
import "./lib.mjs";

const SAFE = process.argv[3] === "safe";
// node can't import modules over http: fetch the plugin's file from the server (as the browser
// would) and import its text
w.hearthImport = async (u) => {
  const r = await nativeFetch(new URL(u, BASE));
  if (!r.ok) throw new Error(`${u}: ${r.status}`);
  return import(`data:text/javascript;base64,${Buffer.from(await r.text()).toString("base64")}`);
};
const call = async (path, method = "GET", body) => {
  const r = await nativeFetch(`${BASE}/api${path}`, { method, headers: { "content-type": "application/json", ...authHeaders }, body: body ? JSON.stringify(body) : undefined });
  const t = await r.text();
  return { status: r.status, json: t ? JSON.parse(t) : null };
};
const until = async (cond, ms = 5000) => { for (let t = 0; t < ms; t += 50) { if (await cond()) return true; await sleep(50); } return !!(await cond()); };
const link = () => $('#nav a.nav-plugin[data-route="p/links/page"]');

if (SAFE) {
  await call("/plugins/links", "PUT", { approve: ["storage"], enabled: true });
  w.history.replaceState(null, "", "/#/?noplugins");
  await import(fileUrl(`${WEB}/app.js`));
  await sleep(1500);
  check("safe mode: the plugin is on but not loaded", (await call("/plugins/active")).json.plugins.length === 1 && !link() && !w.hearthPlugins.owners().includes("links"));
  check("…it says so", /Safe mode/.test(toastText()), toastText());
  await go("#/settings/plugins");
  check("…and Settings → Plugins too", await until(() => !!$(".plugins-safe") && !!$('.plugin-row[data-plugin="links"]')));
  await go("#/albums"); await sleep(300);
  check("…for the rest of the visit (other pages)", !link() && w.sessionStorage.getItem("hearth.noplugins") === "1");
  check("no JS errors", errors.length === 0, errors.join(" | "));
  console.log(JSON.stringify({ failures }));
  process.exit(0);
}

w.confirm = () => true;
await import(fileUrl(`${WEB}/app.js`));
await sleep(1200);
check("an installed plugin that is off isn't loaded", !link() && !w.hearthPlugins.owners().includes("links"));

// ---- Settings → Plugins
await go("#/settings/plugins");
const row = () => $('.plugin-row[data-plugin="links"]');
await until(() => !!row());
check("Settings → Plugins lists it: name, version, what it asks for", !!row() && /Links/.test(text(row())) && /1\.0\.0/.test(text(row())) && /keep its own data/i.test(text(row())), text(row()));
const sw = () => row().querySelector('.switch input[type="checkbox"]');
check("…switched off", sw() && !sw().checked);
sw().checked = true; sw().dispatchEvent(new w.Event("change", { bubbles: true })); await sleep(200);
const dlg = () => $(".modal.plugin-approve");
check("switching it on asks to approve its permission", !!dlg() && !!dlg().querySelector('[data-perm="storage"]') && !sw().checked);
dlg().querySelector('[data-action="approve-plugin"]').click();
check("…approved: it is on", await until(async () => (await call("/plugins")).json.plugins.find((p) => p.id === "links")?.enabled === true));
check("…and loaded: its nav link appears", await until(() => !!link()) && text(link()) === "Links");
check("…and its player bar button", await until(() => !!$("#player .p-plugins .links-bar-btn")));

// ---- its page and storage
await go("#/p/links/page"); await sleep(600);
const anchors = () => $$(".view .links-list a");
check("its page shows the links from its settings", anchors().map((a) => text(a)).join("|") === "Hearth on GitHub|MusicBrainz" && anchors()[0].getAttribute("href") === "https://github.com/RomanoZumbe/Hearth");
anchors()[1].dispatchEvent(new w.MouseEvent("click", { bubbles: true, cancelable: true }));
check("…opening a link is remembered for this person", await until(async () => (await call("/plugins/links/storage/user/last")).json?.value === "MusicBrainz"));
await go("#/albums"); await go("#/p/links/page"); await sleep(500);
check("…and shown when the page opens again", /opened last/.test(text($$(".view .links-list li")[1])));

// ---- its settings form
await go("#/settings/plugins"); await until(() => !!row()?.querySelector(".plugin-settings"));
const form = () => row().querySelector(".plugin-settings");
check("its settings form: title, links, the bar button", !!form() && !!form().querySelector('[data-setting="title"]') && form().querySelector('[data-setting="links"]').tagName === "TEXTAREA" && form().querySelector('[data-setting="bar_button"]').type === "checkbox");
form().querySelector('[data-setting="title"]').value = "Favourites";
form().querySelector('[data-setting="bar_button"]').checked = false;
form().querySelector('[data-action="save-plugin-settings"]').click();
check("…saved", await until(async () => (await call("/plugins")).json.plugins.find((p) => p.id === "links")?.settings.title === "Favourites"));
check("…and the plugin follows: its link's new title, no bar button", await until(() => text(link()) === "Favourites" && !$("#player .links-bar-btn")), text(link()));

// ---- a track row action
const album = (await call("/albums")).json[0];
await go(`#/album/${album.id}`); await sleep(500);
check("its track row action is there", !!$('tr[data-track] .row-plugin[title="Find on MusicBrainz"]'));

// ---- off again
await go("#/settings/plugins"); await until(() => !!row());
sw().checked = false; sw().dispatchEvent(new w.Event("change", { bubbles: true }));
check("switched off: its link and actions are gone", await until(() => !link()) && !w.hearthPlugins.owners().includes("links"));

check("no JS errors", errors.length === 0, errors.join(" | "));
console.log(JSON.stringify({ failures }));
process.exit(0);
