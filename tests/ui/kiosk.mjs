// UI test "kioskgui" (Pi image phase 2): the page a bridge's screen opens,
// `?kiosk=1&output=<id>&idle=<s>`. It shows the zone of that output even if another zone was
// selected, follows it when the output is grouped and ungrouped, opens Now Playing expanded,
// and goes back there after the idle time without a touch.
import "./lib.mjs";

const post = (p, b) => nativeFetch(BASE + "/api" + p, { method: "POST", headers: { "content-type": "application/json", ...authHeaders }, body: JSON.stringify(b) });
const until = async (cond, ms = 5000) => { for (let t = 0; t < ms && !(await cond()); t += 100) await sleep(100); return cond(); };
const zoneOf = async (oid) => (await api("/zones")).find((z) => z.outputs.some((o) => o.id === oid));

// a bridge with a screen whose page this is (screen=pi1): its view and look come live
const { spawn } = await import("node:child_process");
const FAKE = new URL("../fakes/run_fake_bridge.py", import.meta.url).pathname;
const fb = spawn("python3", [FAKE, process.env.HEARTH_EP_PORT || "19371", JSON.stringify({ id: "pi1", name: "Pi", features: ["display"], outputs: [] })], { stdio: ["ignore", "pipe", "inherit"] });
await new Promise((r) => fb.stdout.once("data", r));
const putDisplay = (body) => nativeFetch(BASE + "/api/bridges/pi1/display", { method: "PUT", headers: { "content-type": "application/json", ...authHeaders }, body: JSON.stringify(body) });

const z1 = await zoneOf("null-1");
w.localStorage.setItem("hearth.zone", z1.id); // another zone was selected before
w.history.replaceState(null, "", "/?kiosk=1&output=null-2&idle=5&update=1&screen=pi1#/albums");
let reloads = 0;
w.hearthReload = () => { reloads++; };
await import(fileUrl(`${WEB}/app.js`));
await sleep(1500);
const html = w.document.documentElement;
const selected = () => w.localStorage.getItem("hearth.zone");
check("kiosk mode on", html.classList.contains("kiosk"));
check("Now Playing, expanded", await until(() => w.location.hash === "#/now" && html.classList.contains("np-expanded")), `${w.location.hash} ${html.className}`);
const z2 = await zoneOf("null-2");
check("the bridge's zone is selected, not the one stored before", await until(() => selected() === z2.id), selected());

// grouped into another zone: follows it
await post(`/zones/${z1.id}/group`, { zones: [z2.id] });
const g = await zoneOf("null-2");
check("grouped: follows the group", g.id === z1.id && await until(() => selected() === g.id), [g.id, selected()]);
await post(`/zones/${g.id}/ungroup`, {});
const back = await until(async () => { const z = await zoneOf("null-2"); return z && z.id !== g.id ? z : null; });
check("ungrouped: follows its own zone again", back && await until(() => selected() === back.id), [back?.id, selected()]);

// someone browses: after the idle time it goes back to Now Playing, expanded
await go("#/albums");
check("browsing is possible", w.location.hash === "#/albums" && !html.classList.contains("np-expanded"));
w.dispatchEvent(new w.Event("pointerdown"));
await sleep(3000);
check("…still there before the idle time", w.location.hash === "#/albums");
check("…back to Now Playing, expanded, after it", await until(() => w.location.hash === "#/now" && html.classList.contains("np-expanded"), 6000), `${w.location.hash} ${html.className}`);

// the screen's settings change on another device: the page follows live, without reloading
const zs = await zoneOf("null-2");
const albums = await api("/albums");
await post(`/zones/${zs.id}/queue`, { album_id: albums[0].id, mode: "replace" });
check("the screen's appliance look (on by default)", await until(() => html.classList.contains("appliance")));
await putDisplay({ view: "vu" });
check("its own view set elsewhere: the VU meter, live", await until(() => w.document.querySelector(".np-view")?.dataset.display === "vu", 6000), w.document.querySelector(".np-view")?.dataset.display);
check("…without buttons (appliance look)", !w.document.querySelector(".np-view-btns"));
await putDisplay({ appliance: false });
check("appliance look switched off: live, the buttons are back", await until(() => !html.classList.contains("appliance") && !!w.document.querySelector(".np-view-btns"), 6000));
await putDisplay({ view: "cover", appliance: true });
check("…back to Now Playing", await until(() => w.document.querySelector(".np-view")?.dataset.display === "cover", 6000));
check("…all without reloading the page", reloads === 0, reloads);
await post(`/zones/${zs.id}/control`, { action: "stop" });
fb.kill();

// a new version of the web app: the kiosk reloads itself (nobody is there to press reload)
await sleep(2500);
check("no reload while nothing changes", reloads === 0, reloads);
const { utimesSync } = await import("node:fs");
const css = `${WEB}/look.css`, later = new Date(Date.now() + 5000);
utimesSync(css, later, later); // same content, new date: a new ETag, like an update
check("the web app changed: it reloads by itself", await until(() => reloads > 0, 4000), reloads);

check("no JS errors", errors.length === 0, errors.join("\n"));
console.log(JSON.stringify({ failures }));
process.exit(0);
