// UI test "kioskgui" (Pi image phase 2): the page a bridge's screen opens,
// `?kiosk=1&output=<id>&idle=<s>`. It shows the zone of that output even if another zone was
// selected, follows it when the output is grouped and ungrouped, opens Now Playing expanded,
// and goes back there after the idle time without a touch.
import "./lib.mjs";

const post = (p, b) => nativeFetch(BASE + "/api" + p, { method: "POST", headers: { "content-type": "application/json", ...authHeaders }, body: JSON.stringify(b) });
const until = async (cond, ms = 5000) => { for (let t = 0; t < ms && !(await cond()); t += 100) await sleep(100); return cond(); };
const zoneOf = async (oid) => (await api("/zones")).find((z) => z.outputs.some((o) => o.id === oid));

const z1 = await zoneOf("null-1");
w.localStorage.setItem("hearth.zone", z1.id); // another zone was selected before
w.history.replaceState(null, "", "/?kiosk=1&output=null-2&idle=5#/albums");
await import(`${WEB}/app.js`);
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

check("no JS errors", errors.length === 0, errors.join("\n"));
console.log(JSON.stringify({ failures }));
process.exit(0);
