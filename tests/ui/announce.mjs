// UI test "announcegui": Settings → Zones → Announcements, a zone's announcement settings (duck
// or pause, how much quieter, a chime, the volume or the speaker's own), saved as they change and
// read back from the API. Nothing is played.
import "./lib.mjs";

await import(fileUrl(`${WEB}/app.js`));
await sleep(1200);
const zone = (await api("/zones"))[0];
const get = async () => (await api(`/zones/${encodeURIComponent(zone.id)}/announce/settings`)).settings;
const until = async (cond, ms = 4000) => { for (let t = 0; t < ms; t += 50) { if (await cond()) return true; await sleep(50); } return !!(await cond()); };
const change = (el, v) => { if (el.type === "checkbox") el.checked = v; else el.value = String(v); el.dispatchEvent(new w.Event("change", { bubbles: true })); };
const pop = () => $(".announce-pop");

await go("#/settings/zones"); await sleep(500);
const btn = $(`.zone-announce-btn[data-zone="${zone.id}"]`);
check("each zone has an Announcements button", !!btn && $$(".zone-announce-btn").length === (await api("/zones")).length);
btn.click();
check("the window opens with the zone's settings (duck, −20 dB, no chime, speaker's volume)", await until(() => !!pop()?.querySelector(".announce-mode"))
  && $(".announce-mode").value === "duck" && Number($(".announce-duck").value) === -20 && !$(".announce-chime").checked && $(".announce-own").checked && !$(".announce-volume"),
  text(pop()));
check("…and names the server's cap", /never play louder than 60 %/.test(text(pop())), text(pop()));

change($(".announce-duck"), -30);
check("how much quieter is saved", await until(async () => (await get()).duck_db === -30));
change($(".announce-chime"), true);
check("the chime is saved", await until(async () => (await get()).chime === true));
change($(".announce-own"), false);
check("own volume off: a volume field appears, starting at 40", await until(() => !!$(".announce-volume")) && Number($(".announce-volume").value) === 40 && (await get()).volume === 40);
change($(".announce-volume"), 55);
check("the volume is saved", await until(async () => (await get()).volume === 55));
change($(".announce-mode"), "pause");
check("pause instead of ducking: saved, and the dB field goes", await until(async () => (await get()).mode === "pause") && await until(() => !$(".announce-duck")));
change($(".announce-own"), true);
check("back to the speaker's volume", await until(async () => (await get()).volume === null) && await until(() => !$(".announce-volume")));
check("no stray text", !/null|undefined/.test(text(pop())), text(pop()));

check("no JS errors", errors.length === 0, errors.join(" | "));
console.log(JSON.stringify({ failures }));
process.exit(0);
