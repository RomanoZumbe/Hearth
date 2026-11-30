// UI test "timersgui": sleep timer in the zone panel, alarms in settings (run via tests/run.sh).
import "./lib.mjs";

w.confirm = () => true;
const zone = (await api("/zones")).find((z) => z.name === "Virtual Output 1");
w.localStorage.setItem("hearth.zone", zone.id);
await import(fileUrl(`${WEB}/app.js`));
await sleep(1200);
const btn = (root, label) => [...root.querySelectorAll("button")].find((b) => text(b) === label);

// sleep timer
$(".zone-btn").click(); await sleep(200);
const row = () => [...$$(".zone-panel .zp-zone")].find((r) => text(r.querySelector(".zp-name")).startsWith("Virtual Output 1"));
btn(row(), "Sleep").click(); await sleep(200);
check("sleep view", text($(".zone-panel")).includes("Sleep timer") && $$(".zone-panel .sleep-grid button").length === 6);
btn($(".zone-panel"), "30 min").click(); await sleep(700);
let z = await api(`/zones/${zone.id}`);
const mins = (z.sleep?.until_ms - Date.now()) / 60000;
check("sleep timer set to 30 min", mins > 29 && mins <= 30, mins);
check("panel shows the timer", !!row().querySelector(".zp-sleep") && text(row()).includes("in 30 min"), text(row()));
[...row().querySelectorAll("button")].find((b) => text(b).includes("in 30 min")).click(); await sleep(200);
btn($(".zone-panel"), "Turn off").click(); await sleep(700);
check("sleep timer off", (await api(`/zones/${zone.id}`)).sleep === null);
w.document.querySelector(".backdrop")?.click(); await sleep(100);

// alarms
await go("#/settings/alarms"); await sleep(1000);
check("alarms tab", text($(".tabs a.active")) === "Alarms" && text($(".tab-body")).includes("No alarms yet"));
btn($(".tab-body"), "New alarm").click(); await sleep(300);
check("alarm editor", !!$(".modal.alarm-detail"));
$('.modal input[type=time]').value = "06:15";
[...$$(".modal .alarm-speakers label")].find((l) => text(l).includes("Virtual Output 1")).querySelector("input").click();
btn($(".modal"), "Save").click(); await sleep(900);
let alarms = await api("/alarms");
check("alarm saved", alarms.length === 1 && alarms[0].time === "06:15" && alarms[0].days.join() === "1,2,3,4,5" && alarms[0].outputs[0] === "null-1", JSON.stringify(alarms));
check("alarm listed", text($(".alarm-row")).includes("06:15") && text($(".alarm-row")).includes("Weekdays"));
const sw = $(".alarm-row .switch input"); sw.click(); await sleep(900);
check("alarm switched off", (await api("/alarms"))[0].enabled === false);
btn($(".alarm-row"), "Test").click(); await sleep(1500);
z = await api(`/zones/${zone.id}`);
check("test plays the alarm", z.state === "playing" && z.queue.length > 0, z.state);
await nativeFetch(`${BASE}/api/zones/${zone.id}/control`, { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ action: "stop" }) });
$('.alarm-row button[title="Delete"]').click(); await sleep(900);
check("alarm deleted", (await api("/alarms")).length === 0);
console.log(errors.length ? "ERRORS:\n" + errors.join("\n") : "no JS errors");
console.log(JSON.stringify({ failures }));
process.exit(0);
