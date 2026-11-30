// UI test "knobnavgui" (knob plan, phase 5): the knob driving a bridge's screen. The page is
// that screen's kiosk (`?kiosk=1&output=…&screen=pi`); the real knob plugin (plugins/knob) is
// approved and on, so its web part runs here. What the knob does reaches the page as the
// plugin backend's messages (`hearth_message` → `plugin_message`); a test-only route sends them
// as the backend would (HEARTH_TEST_PLUGIN_MESSAGES=1). Checks: "start" puts the focus ring on
// the page (hearth.ui.focus), turns move it item by item, a press opens what has it (an album
// card opens the album), a long press goes back, "stop" removes the ring; messages for another
// bridge's screen are ignored, and nothing happens once the plugin is off. Silent (null outputs).
import "./lib.mjs";

const call = async (path, method = "GET", body) => {
  const r = await nativeFetch(`${BASE}/api${path}`, { method, headers: { "content-type": "application/json", ...authHeaders }, body: body ? JSON.stringify(body) : undefined });
  const t = await r.text();
  return { status: r.status, json: t ? JSON.parse(t) : null };
};
const until = async (cond, ms = 6000) => { for (let t = 0; t < ms; t += 50) { if (await cond()) return true; await sleep(50); } return !!(await cond()); };
const say = (data) => call("/plugins/knob/test-message", "POST", { kind: "kiosk", bridge: "pi", device: "pi/303a:1001:K", ...data });
const ring = () => w.document.querySelector(".hearth-focus");

// node can't import modules over http: fetch the plugin's file as a browser would
w.hearthImport = async (u) => {
  const url = new URL(u, BASE);
  const r = await nativeFetch(url);
  if (!r.ok) throw new Error(`${u}: ${r.status}`);
  const src = (await r.text()).replaceAll("import.meta.url", JSON.stringify(url.href));
  return import(`data:text/javascript;base64,${Buffer.from(src).toString("base64")}`);
};

const listed = (await call("/plugins")).json.plugins.find((p) => p.id === "knob");
check("the knob plugin is in the plugins folder", !!listed, JSON.stringify(listed)?.slice(0, 300));
check("…approved and switched on", (await call("/plugins/knob", "PUT", { approve: listed.permissions.map((p) => p.id), enabled: true })).status === 200);

// the bridge "pi"'s screen (its kiosk page), long idle time so it stays where the knob goes
w.history.replaceState(null, "", "/?kiosk=1&output=null-1&idle=600&update=600&screen=pi#/albums");
await import(fileUrl(`${WEB}/app.js`));
await sleep(1500);
check("kiosk page up, the knob plugin's web part loaded", await until(() => w.document.documentElement.classList.contains("kiosk")));
// the kiosk opens Now Playing; the knob starts wherever the screen is: here, the albums
w.location.hash = "#/albums";
check("albums shown", await until(() => w.document.querySelectorAll("#view .card[data-album]").length > 1));
await sleep(500); // the plugin's message handler is registered once the module ran

check("before \"start\": no focus ring", !ring());
await say({ op: "start" });
check("\"start\": the focus ring is on the page, on the first item", await until(() => !!ring()), w.document.querySelector("#view")?.innerHTML.slice(0, 200));
const first = ring();
await say({ op: "move", steps: 1 });
check("a turn (1 step) moves it to the next item", await until(() => ring() && ring() !== first));
const second = ring();
await say({ op: "move", steps: -1 });
check("…and back (−1)", await until(() => ring() === first));

// another bridge's knob: not for this screen
await say({ op: "move", steps: 3, bridge: "kitchen" });
await sleep(400);
check("a message for another bridge's screen is ignored", ring() === first);

// to an album card, then open it
for (let i = 0; i < 12 && !ring()?.matches(".card[data-album]"); i++) { await say({ op: "move", steps: 1 }); await sleep(150); }
const card = ring();
check("turning on lands on an album card", card?.matches(".card[data-album]"), ring()?.outerHTML.slice(0, 120));
const albumId = card?.dataset.album;
await say({ op: "activate" });
check("a press opens it: the album page", await until(() => w.location.hash === `#/album/${albumId}`), w.location.hash);
check("…and the ring moves on to the album page", await until(() => ring() && ring() !== card && ring().isConnected));
await say({ op: "back" });
check("a long press goes back to the albums", await until(() => w.location.hash === "#/albums"), w.location.hash);
check("…with the ring on that page again", await until(() => !!ring() && ring().closest("#view")));
void second;

await say({ op: "stop" });
check("\"stop\" (double press): the ring is gone", await until(() => !ring()));
await say({ op: "move", steps: 1 });
check("…a turn after stopping starts it again (the knob is still in kiosk mode)", await until(() => !!ring()));
await say({ op: "stop" });
await until(() => !ring());

// the plugin switched off: its web part goes, messages do nothing
await call("/plugins/knob", "PUT", { enabled: false });
await sleep(1500);
await say({ op: "start" });
await sleep(600);
check("plugin off: messages no longer move anything", !ring());

check("no JS errors", errors.length === 0, errors.join(" | "));
console.log(JSON.stringify({ failures }));
process.exit(0);
