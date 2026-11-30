// UI test "builtinsgui" (plugins plan, phase 7): Settings → Plugins lists Hearth's built-in
// plugins with switches. Switching one off hides what belongs to it (the Radio page in the nav,
// the Alarms tab, the VU meter view, the reports tabs of History, the party button) and switching
// it on brings it back, live (through plugins_changed), without a reload.
import "./lib.mjs";

const call = async (path, method = "GET", body) => {
  const r = await nativeFetch(`${BASE}/api${path}`, { method, headers: { "content-type": "application/json", ...authHeaders }, body: body ? JSON.stringify(body) : undefined });
  const t = await r.text();
  return { status: r.status, json: t ? JSON.parse(t) : null };
};
const until = async (cond, ms = 5000) => { for (let t = 0; t < ms; t += 50) { if (await cond()) return true; await sleep(50); } return !!(await cond()); };
const hidden = (el) => !el || el.hidden || w.getComputedStyle(el).display === "none";
const navRadio = () => $('#nav a[data-route="radio"]');
const tabLabels = () => $$(".tabs a").map(text);

await import(fileUrl(`${WEB}/app.js`));
await sleep(1200);

// Settings → Plugins: the built-in section
await go("#/settings/plugins"); await sleep(1500);
const rows = () => $$(".builtin-row");
check("Settings → Plugins: the built-in plugins, all on", rows().length >= 10 && rows().every((r) => r.querySelector("input[type=checkbox]").checked), rows().length);
check("…named, with what they do", /Internet radio/.test(text($('.builtin-row[data-plugin="core.radio"]'))) && /Party mode/.test(text($('.builtin-row[data-plugin="core.party"]'))));

// switching Internet radio off in the page itself
check("the Radio page is in the nav", !hidden(navRadio()));
const radioSw = $('.builtin-row[data-plugin="core.radio"] input');
radioSw.checked = false; radioSw.dispatchEvent(new w.Event("change", { bubbles: true }));
check("Internet radio switched off: saved", await until(async () => (await call("/plugins")).json.builtins.find((b) => b.id === "core.radio")?.enabled === false));
check("…the Radio page leaves the nav", await until(() => hidden(navRadio())));

// alarms off: the tab goes
check("the Alarms tab is there", tabLabels().includes("Alarms"), tabLabels().join(","));
await call("/plugins/core.alarms", "PUT", { enabled: false });
await sleep(800); await go("#/settings/plugins"); await sleep(800);
check("Alarms off: its Settings tab is gone", !tabLabels().includes("Alarms"), tabLabels().join(","));

// VU meter off: not offered as a Now Playing view (the Display panel lists the views)
const vuOffered = async () => {
  await go("#/now"); await sleep(700);
  $(".np-display-btn")?.click(); await sleep(400);
  const found = $$("button, option, label, span, div, a").some((e) => e.children.length === 0 && text(e) === "VU meter");
  w.document.dispatchEvent(new w.KeyboardEvent("keydown", { key: "Escape", bubbles: true })); await sleep(200);
  return found;
};
check("the VU meter is offered as a Now Playing view", await vuOffered());
await call("/plugins/core.vu", "PUT", { enabled: false });
await sleep(800);
check("VU meter off: no longer offered", !(await vuOffered()));

// reports off: History keeps only "Played"
await call("/plugins/core.reports", "PUT", { enabled: false });
await sleep(800); await go("#/history"); await sleep(1000);
check("reports off: History shows only Played", tabLabels().length <= 1 || !tabLabels().some((t) => /Top|Overview|Time|Places/.test(t)), tabLabels().join(","));

// party off: no party button on the queue page
await call("/plugins/core.party", "PUT", { enabled: false });
await sleep(800); await go("#/queue"); await sleep(800);
check("party mode off: no Party mode button", !$('[data-action="party-on"]'));

// all back on: everything returns without a reload
for (const id of ["core.radio", "core.alarms", "core.vu", "core.reports", "core.party"]) await call(`/plugins/${id}`, "PUT", { enabled: true });
await sleep(1000);
check("all on again: the VU meter is offered again", await vuOffered());
check("all on again: the Radio page is back", await until(() => !hidden(navRadio())));
await go("#/settings/plugins"); await sleep(800);
check("…the Alarms tab too", tabLabels().includes("Alarms"), tabLabels().join(","));
await go("#/history"); await sleep(1000);
check("…History's report tabs", tabLabels().some((t) => /Top/.test(t)), tabLabels().join(","));
await go("#/queue"); await sleep(800);
check("…the Party mode button", !!$('[data-action="party-on"]') || !!$('[data-action="party-off"]') || $$(".view .empty").length > 0);

check("no JS errors", errors.length === 0, errors.join(" | "));
console.log(JSON.stringify({ failures }));
process.exit(0);
