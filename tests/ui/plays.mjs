// UI test "playsgui" (listening plan phase 1): the History view. "Recently played" grouped by
// day, the playing track marked, new plays appearing by themselves, skips dimmed; filters (kind,
// zone, counted only); removing a play and a day; pausing the history. Silent virtual outputs,
// the Last.fm rule shortened by 10 for the test.
import "./lib.mjs";

const call = (method, path, body) => nativeFetch(`${BASE}/api${path}`, { method, headers: { "content-type": "application/json", ...authHeaders }, body: body ? JSON.stringify(body) : undefined }).then(async (r) => { const t = await r.text(); try { return JSON.parse(t); } catch { return t; } });
const until = async (cond, ms = 8000) => { for (let t = 0; t < ms; t += 50) { if (await cond()) return true; await sleep(50); } return !!(await cond()); };
await import(fileUrl(`${WEB}/app.js`));
await sleep(1000);

check("History is in the navigation", !!$('#nav a[data-route="history"]'));
await go("#/history"); await sleep(700);
check("an empty history says what will show up", /Nothing played yet/.test(text($(".plays"))));
const zone = (await call("GET", "/zones"))[0];
const album = (await call("GET", "/albums")).find((a) => a.title === "First Light");
await call("POST", `/zones/${zone.id}/queue`, { album_id: album.id, mode: "replace" });
const rows = () => [...$$(".play-row")];
check("a play appears by itself, marked as playing", await until(() => rows().length >= 1 && rows()[0].classList.contains("now") && /Tone 1/.test(text(rows()[0]))));
check("…under Today, with artist · album, zone and the kind", /Today/.test(text($(".play-day-head"))) && /Test Band · First Light/.test(text(rows()[0])) && text(rows()[0]).includes(zone.name) && !!rows()[0].querySelector(".play-when svg"));
check("…the album's cover", await until(() => !!rows()[0]?.querySelector(".art img")));
await call("POST", `/zones/${zone.id}/control`, { action: "next" });
await sleep(700);
await call("POST", `/zones/${zone.id}/control`, { action: "next" });
check("skipped tracks are dimmed and labelled", await until(() => rows().some((r) => r.classList.contains("skipped") && /skipped/.test(text(r)))));
check("the day head counts plays and time", /played ·/.test(text($(".play-day-head"))));
await sleep(5000);
await call("POST", `/zones/${zone.id}/control`, { action: "stop" });
check("a track played long enough isn't skipped", await until(() => rows().some((r) => /Tone 3/.test(text(r)) && !r.classList.contains("skipped") && !r.classList.contains("now"))));

// filters
$('.plays-counted input').click();
check("counted plays only: the skips go", await until(() => rows().length >= 1 && rows().every((r) => !r.classList.contains("skipped"))));
$('.plays-counted input').click();
[...$$(".plays-kind button")].find((b) => b.dataset.value === "radio").click();
check("only radio: none here", await until(() => rows().length === 0 && /Nothing played yet/.test(text($(".plays")))));
[...$$(".plays-kind button")].find((b) => b.dataset.value === "").click();
await until(() => rows().length >= 3);

// removing
const n = rows().length;
rows()[0].querySelector(".play-del").click();
check("a play removed", await until(() => rows().length === n - 1));
w.confirm = () => true;
[...$$(".play-day-head button")].find((b) => text(b) === "Remove day").click();
check("the day removed", await until(() => rows().length === 0));

// pausing
const rec = $('.history-rec input');
check("the history records (switch on)", rec.checked);
rec.click();
check("…switched off: paused", await until(async () => (await call("GET", "/plays/settings")).paused));
await call("POST", `/zones/${zone.id}/queue`, { album_id: album.id, mode: "replace" });
await sleep(1500);
await call("POST", `/zones/${zone.id}/control`, { action: "stop" });
check("…nothing recorded while paused", (await call("GET", "/plays")).length === 0 && rows().length === 0);
rec.click();
check("…and on again", await until(async () => !(await call("GET", "/plays/settings")).paused));

check("no JS errors", errors.length === 0, errors.join("\n"));
console.log(JSON.stringify({ failures }));
process.exit(0);
