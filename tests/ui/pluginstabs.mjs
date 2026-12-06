// UI test "pluginstabsgui": Settings → Plugins with the plugins that come with Hearth (Milkdrop and
// the rotary knob, both switched on) must not trap the settings tabs: after opening the Plugins
// tab, every other tab (and the knob's own tab) can be opened again.
import "./lib.mjs";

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

for (const p of (await call("/plugins")).json.plugins || []) {
  await call(`/plugins/${p.id}`, "PUT", { approve: (p.permissions || []).map((x) => (typeof x === "string" ? x : x.id)), enabled: true });
}
await import(fileUrl(`${WEB}/app.js`));
await sleep(1200);
const active = () => text($(".tabs a.active"));
const tab = (label) => [...$$(".tabs a")].find((a) => text(a) === label);

// count the events the server pushes while the tab is open (it must not feed itself)
const counts = {};
const ws = new globalThis.WebSocket(`${BASE.replace(/^http/, "ws")}/api/ws`);
ws.onmessage = (e) => { try { const t = JSON.parse(e.data).type; counts[t] = (counts[t] || 0) + 1; } catch { /* binary */ } };
await sleep(500);
await go("#/settings/plugins"); await sleep(1500);
check("the Plugins tab opens", active() === "Plugins", active());
const before = counts.serial_changed || 0;
await sleep(3000);
check("…and doesn't keep redrawing itself (no stream of serial_changed)", (counts.serial_changed || 0) - before <= 2, JSON.stringify(counts));
for (const label of ["Appearance", "Playback", "Plugins", "Speakers"]) {
  const a = tab(label);
  if (!a) { check(`tab ${label} exists`, false, $$(".tabs a").map(text).join(",")); continue; }
  a.click();
  check(`from the Plugins tab, ${label} opens`, await until(() => active() === label && w.location.hash === `#/settings/${a.getAttribute("href").split("/").pop()}`, 4000), `${active()} ${w.location.hash}`);
  await sleep(300);
}
// stays where it was put, even while plugin events come in
await sleep(4000);
check("…and stays there", active() === "Speakers", active());
const knob = tab("Rotary knob");
if (knob) {
  knob.click();
  check("the knob's own tab opens", await until(() => active() === "Rotary knob", 4000), active());
  await sleep(3500);
  tab("Appearance").click();
  check("…and can be left again", await until(() => active() === "Appearance", 4000), active());
}
ws.close();
check("no JS errors", errors.length === 0, errors.join(" | "));
console.log(JSON.stringify({ failures }));
process.exit(0);
