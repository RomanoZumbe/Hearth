// UI test "groupsyncgui" (group sync plan, phase 3): the signal path popover shows where a
// self-buffering speaker really is ("plays … behind Hearth's clock", its drift), measured from
// the fake MPD's position reports.
import "./lib.mjs";

w.prompt = () => null;
w.confirm = () => true;
const until = async (cond, ms = 5000) => { for (let t = 0; t < ms && !(await cond()); t += 100) await sleep(100); return cond(); };
const mpd = (await api("/outputs")).find((o) => o.kind === "mpd");
const zone = (await api("/zones")).find((z) => z.outputs.some((o) => o.id === mpd.id));
w.localStorage.setItem("hearth.zone", zone.id);
await import(fileUrl(`${WEB}/app.js`));
await sleep(1200);
const post = (p, b) => nativeFetch(BASE + "/api" + p, { method: "POST", headers: { "content-type": "application/json", ...authHeaders }, body: JSON.stringify(b) });
const album = (await api("/albums"))[0];
await post(`/zones/${zone.id}/queue`, { album_id: album.id, mode: "replace" });

const fmt = () => $(".player .fmt") || $(".fmt");
check("playing on the MPD player", await until(() => fmt() && text(fmt()).length > 0, 8000));
fmt().click(); await sleep(300);
const pop = () => $(".popover.sp-pop");
check("signal path opens", !!pop());
const detail = () => text(pop()?.querySelector(".sp-health"));
check("measured delay shown", await until(() => /plays \d+ ms behind Hearth's clock \(±\d+ ms\)/.test(detail()), 12000), detail());
check("drift shown after 20 s", await until(() => /its clock \+\d+ ppm/.test(detail()), 30000), detail());

await post(`/zones/${zone.id}/control`, { action: "stop" });
check("no JS errors", errors.length === 0, errors.join("\n"));
console.log(JSON.stringify({ failures }));
process.exit(0);
