// UI test "upnextgui": Now Playing's "Up next" follows the queue at once: a track added, moved or
// removed while the same track plays shows without waiting for the next track. Silent virtual
// output.
import "./lib.mjs";

const call = (method, path, body) => nativeFetch(`${BASE}/api${path}`, { method, headers: { "content-type": "application/json", ...authHeaders }, body: body ? JSON.stringify(body) : undefined }).then(async (r) => { const t = await r.text(); try { return JSON.parse(t); } catch { return t; } });
const until = async (cond, ms = 5000) => { for (let t = 0; t < ms; t += 50) { if (await cond()) return true; await sleep(50); } return !!(await cond()); };
const zone = (await call("GET", "/zones"))[0];
w.localStorage.setItem("hearth.zone", zone.id);
w.localStorage.setItem("hearth.npSide", "next");
const albums = await call("GET", "/albums");
const sync = albums.find((a) => a.title === "Sync"); // one 40 s track: it keeps playing
const first = albums.find((a) => a.title === "First Light");
await import(fileUrl(`${WEB}/app.js`));
await sleep(1000);
await call("POST", `/zones/${zone.id}/queue`, { album_id: sync.id, mode: "replace" });
await go("#/now"); await sleep(900);
const next = () => [...$$(".np-side-next .np-next li")].map((li) => text(li.querySelector(".np-next-t")));
check("Up next is shown, empty", await until(() => !!$(".np-side-next") && /Nothing queued/.test(text($(".np-side-next")))));
const playing = text($(".np-title"));

await call("POST", `/zones/${zone.id}/queue`, { album_id: first.id, mode: "append" });
check("tracks added to the queue show at once", await until(() => next().join() === "Tone 1,Tone 2,Tone 3"), next());
check("…the same track still plays (no redraw of the view)", text($(".np-title")) === playing);
await call("POST", `/zones/${zone.id}/queue`, { track_ids: [(await call("GET", `/albums/${first.id}`)).tracks[2].id], mode: "next" });
check("'play next' shows it first", await until(() => next()[0] === "Tone 3"), next());
await call("DELETE", `/zones/${zone.id}/queue/1`);
check("removing it shows at once", await until(() => next()[0] === "Tone 1"), next());
await call("POST", `/zones/${zone.id}/control`, { action: "stop" });

check("no JS errors", errors.length === 0, errors.join("\n"));
console.log(JSON.stringify({ failures }));
process.exit(0);
