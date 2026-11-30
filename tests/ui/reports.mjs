// UI test "reportsgui" (listening plan phase 3): the History view's reports. Plays written into
// the test server's database (this year, known numbers): Overview tiles with the change from the
// period before, listening per day, top artists and albums with links; Top tabs; Time: the hour ×
// weekday heatmap, the year as days, bars per day/week/month; Places: rings with legends; every
// chart as a table; filters (speaker, source, medium, measure, periods); a click on a day opens
// it in the Played list. The speaker list fills in once the speakers are known.
import "./lib.mjs";
import { DatabaseSync } from "node:sqlite";

const DB = process.env.REPORTS_DB;
const call = (method, path, body) => nativeFetch(`${BASE}/api${path}`, { method, headers: { "content-type": "application/json", ...authHeaders }, body: body ? JSON.stringify(body) : undefined }).then(async (r) => { const t = await r.text(); try { return JSON.parse(t); } catch { return t; } });
const until = async (cond, ms = 6000) => { for (let t = 0; t < ms; t += 50) { if (await cond()) return true; await sleep(50); } return !!(await cond()); };

// known plays: this month (today and the days before), and the month before, in two zones
const outs = await call("GET", "/outputs");
const albums = await call("GET", "/albums");
const first = albums.find((a) => a.title === "First Light");
const tracks = (await call("GET", `/albums/${first.id}`)).tracks;
const db = new DatabaseSync(DB);
const ins = db.prepare(`INSERT INTO plays(kind, started, ended, played_ms, counted, skipped, track_id, title, artist, album, album_artist, album_id, duration_ms, zone_id, zone_name, outputs, codec, rate, bits, lossless, medium, input_id, input_name)
  VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)`);
const now = new Date();
const at = (daysAgo, hour) => { const d = new Date(now.getFullYear(), now.getMonth(), now.getDate() - daysAgo, hour, 15); return d.getTime(); };
const o1 = JSON.stringify([{ id: outs[0].id, name: outs[0].name, kind: "null" }]);
let n = 0;
const add = (kind, t, played, extra = {}) => {
  const counted = played >= 30000 ? 1 : 0;
  ins.run(kind, t, t + played, played, counted, 1 - counted, extra.track_id ?? null, extra.title ?? "T", extra.artist ?? "", extra.album ?? "", extra.album_artist ?? "", extra.album_id ?? null, extra.duration ?? null,
    "zone-x", outs[0].name, o1, extra.codec ?? null, extra.rate ?? null, extra.bits ?? null, extra.lossless ?? null, extra.medium ?? null, extra.input_id ?? null, extra.input_name ?? null);
  n++;
};
// this month: today 3 library plays at 08:15 (Test Band), 2 radio at 21:15 (DJ A), vinyl yesterday
for (let i = 0; i < 3; i++) add("library", at(0, 8) + i * 60000, 120000, { track_id: tracks[i].id, title: tracks[i].title, artist: "Test Band", album: "First Light", album_artist: "Test Band", album_id: first.id, duration: 200000, codec: "FLAC", rate: 44100, bits: 16, lossless: 1 });
for (let i = 0; i < 2; i++) add("radio", at(0, 21) + i * 60000, 60000, { title: `Song ${i}`, artist: "DJ A", album: "Hearth FM", lossless: 0 });
if (now.getDate() > 1) add("input", at(1, 19), 1800000, { title: "Vinyl", album: "Line in", medium: "vinyl", input_id: "local", input_name: "Line in" });
else add("input", at(0, 19), 1800000, { title: "Vinyl", album: "Line in", medium: "vinyl", input_id: "local", input_name: "Line in" });
add("library", at(0, 9), 10000, { track_id: tracks[0].id, title: tracks[0].title, artist: "Test Band", album: "First Light", album_artist: "Test Band", album_id: first.id, duration: 200000, lossless: 1 }); // a skip
db.close();

await import(fileUrl(`${WEB}/app.js`));
await sleep(1000);
w.localStorage.setItem("hearth.reports", JSON.stringify({ period: "month" }));
await go("#/history/overview"); await sleep(1200);
const tiles = () => Object.fromEntries([...$$(".stat-tile")].map((t) => [t.dataset.stat, text(t.querySelector(".stat-value"))]));
check("History has report tabs: Played, Overview, Top, Time, Places, Year in review", [...$$(".history-tabs a")].map((a) => text(a)).join() === "Played,Overview,Top,Time,Places,Year in review");
check("Overview: tiles with plays (counted), listening time, artists, days", await until(() => tiles().plays === "6" && tiles().artists === "2"), JSON.stringify(tiles()) + " | " + text($(".reports") || { textContent: "none" }).slice(0, 300));
check("…listening time adds everything heard (skips too)", /h|min/.test(tiles().time));
check("…the change from the period before (nothing then)", [...$$(".stat-delta")].every((d) => !/▲|▼/.test(text(d))));
check("…listening per day as bars, with a tooltip per bar", await until(() => $$(".time-bars .viz-bar").length >= 1 && $$(".time-bars .viz-hit[data-tip]").length >= 1));
const tipEl = $$(".time-bars .viz-hit").find((r) => /plays/.test(r.dataset.tip) && !/ 0 plays/.test(r.dataset.tip));
check("…a bar's tooltip names the day, plays and time", !!tipEl && /\d+ plays? · /.test(tipEl.dataset.tip), tipEl?.dataset.tip);
const ranks = () => [...$$(".viz-card")].find((c) => /Top artists/.test(text(c.querySelector("h3"))));
check("…top artists with links to the artist", await until(() => !!ranks()?.querySelector(".rank-row")) && /Test Band/.test(text(ranks())) && !!ranks().querySelector('a.rank-row[href^="#/artist/"]'));
const albumsCard = [...$$(".viz-card")].find((c) => /Top albums/.test(text(c.querySelector("h3"))));
check("…top albums with covers and links", albumsCard && !!albumsCard.querySelector(`a.rank-row[href="#/album/${first.id}"]`) && !!albumsCard.querySelector(".rank-art"));
ranks().querySelector(".viz-table-btn").click();
check("every chart has a table view: top artists as a table", !!ranks().querySelector("table.viz-table") && /Test Band/.test(text(ranks().querySelector("table"))));

// Top
await go("#/history/top"); await sleep(900);
const topBtns = () => [...$$(".top-by button")].map((b) => text(b));
check("Top: artists, albums, tracks, genres and your tag categories", await until(() => topBtns().slice(0, 4).join() === "Artists,Albums,Tracks,Genres"), topBtns());
[...$$(".top-by button")].find((b) => text(b) === "Tracks").click();
check("…tracks ranked with bars (three tracks, two radio songs, the vinyl session)", await until(() => $$(".rank-bars .rank-row").length === 6 && $$(".rank-bar").length === 6), $$(".rank-bars .rank-row").length);
[...$$(".rep-measure button")].find((b) => text(b) === "Time").click();
check("…measured by time: the vinyl half hour leads", await until(() => /Vinyl/.test(text($(".rank-bars .rank-row"))) && /h|min/.test(text($(".rank-v")))));
[...$$(".rep-measure button")].find((b) => text(b) === "Plays").click();

// Time
await go("#/history/time"); await sleep(900);
check("Time: the hour × weekday heatmap (7 × 24 cells, with a legend)", await until(() => $$(".heatmap .hm-cell").length === 168 && !!$(".hm-legend")));
const today = (now.getDay() + 6) % 7;
const cell = $$(".heatmap .hm-cell")[today * 24 + 8];
check("…this morning's 08:00 cell is coloured, its tooltip says 3 plays", cell && !cell.classList.contains("l0") && /08:00–09:00: 3 plays/.test(cell.dataset.tip), cell?.dataset.tip);
check("…the last year as days", await until(() => $$(".calendar .cal-day").length >= 360));
const iso = `${now.getFullYear()}-${String(now.getMonth() + 1).padStart(2, "0")}-${String(now.getDate()).padStart(2, "0")}`;
const todayCell = $(`.calendar .cal-day[data-key="${iso}"]`);
check("…today's square is coloured", todayCell && !todayCell.classList.contains("l0"), todayCell?.className);
[...$$(".rep-by button")].find((b) => text(b) === "Months").click();
check("…bars per month on request", await until(() => $$(".time-bars .viz-hit").length >= 1 && $$(".rep-by button.on").map((b) => text(b)).join() === "Months"));
todayCell?.click?.();
await sleep(300);
const todayAgain = $(`.calendar .cal-day[data-key="${iso}"]`);
todayAgain?.dispatchEvent(new w.MouseEvent("click", { bubbles: true }));
check("a click on a day opens it in the Played list", await until(() => location.hash === "#/history/played" && /Only Today/.test(text($(".plays") || { textContent: "" }))), location.hash);
check("…with that day's plays (the vinyl was yesterday)", await until(() => $$(".play-row").length === n - (now.getDate() > 1 ? 1 : 0)), $$(".play-row").length);
[...$$(".plays-day-filter a")][0]?.click();

// Places
await go("#/history/places"); await sleep(1000);
const card = (cls) => $(`.viz-card.place-${cls}`);
check("Places: rings for zones, speakers, sources, media, quality", await until(() => ["zone", "speaker", "source", "medium", "quality"].every((c) => card(c))));
check("…sources: library, radio, live inputs, with shares", await until(() => [...card("source").querySelectorAll(".ring-legend li")].map((li) => text(li.querySelector(".ellipsis"))).sort().join() === "Library,Live inputs,Radio") && /%/.test(text(card("source").querySelector(".ring-legend"))));
check("…media: vinyl", /Vinyl/.test(text(card("medium"))));
check("…quality: lossless and lossy", /Lossless/.test(text(card("quality"))) && /Lossy/.test(text(card("quality"))));
check("…ring segments carry tooltips", [...card("source").querySelectorAll(".ring-seg")].every((s) => /%\)$/.test(s.getAttribute("data-tip"))));

// filters
const src = $('.report-filters select[aria-label="Source"]');
src.value = "radio"; src.dispatchEvent(new w.Event("change"));
check("filtered to radio: only radio left", await until(() => [...(card("source")?.querySelectorAll(".ring-legend li") || [])].length === 1 && /Radio/.test(text(card("source")))));
src.value = ""; src.dispatchEvent(new w.Event("change"));
const spk = $('.report-filters select[aria-label="Speaker"]');
check("the speaker list has the speakers", await until(() => [...spk.options].some((o) => o.value === outs[0].id)), [...spk.options].map((o) => o.value));
[...$$(".rep-period button")].find((b) => text(b) === "Custom").click();
check("a custom period shows date fields", await until(() => $$(".rep-dates input[type=date]").length === 2));
[...$$(".rep-period button")].find((b) => text(b) === "All time").click();
check("…All time: no comparison", await until(() => !$(".rep-dates")));

check("no JS errors", errors.length === 0, errors.join("\n"));
console.log(JSON.stringify({ failures }));
process.exit(0);
