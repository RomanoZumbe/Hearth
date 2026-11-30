// UI test "yeargui" (listening plan phase 4): the year in review. A fixture year (last year) written
// into the test server's database, plus two plays the year before: totals and the change from
// the year before, the artist of the year and the rest of the top ten, albums, songs, the main
// genre, artists new that year, the biggest month (highlighted), the busiest day, the hour you
// listen most (highlighted), the longest session, the favourite place; the year picker; an empty
// year.
import "./lib.mjs";
import { DatabaseSync } from "node:sqlite";

const call = (path) => nativeFetch(`${BASE}/api${path}`, { headers: authHeaders }).then((r) => r.json());
const until = async (cond, ms = 6000) => { for (let t = 0; t < ms; t += 50) { if (await cond()) return true; await sleep(50); } return !!(await cond()); };

const outs = await call("/outputs");
const albums = await call("/albums");
const byTitle = async (title) => { const a = albums.find((x) => x.title === title); return { album: a, tracks: (await call(`/albums/${a.id}`)).tracks }; };
const band = await byTitle("First Light"), other = await byTitle("Hi-Res Sampler"), mp3 = await byTitle("Compressed");
const Y = new Date().getFullYear() - 1;
const db = new DatabaseSync(process.env.REPORTS_DB);
const ins = db.prepare(`INSERT INTO plays(kind, started, ended, played_ms, counted, skipped, track_id, title, artist, album, album_artist, album_id, zone_id, zone_name, outputs, lossless)
  VALUES (?, ?, ?, ?, 1, 0, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)`);
const o0 = outs[0], o1 = outs[1] || outs[0];
const add = (t, played, who, i, out = o0, zone = "Living room") => {
  const tr = who?.tracks[i % who.tracks.length];
  ins.run(who ? "library" : "radio", t, t + played, played, tr?.id ?? null, tr?.title ?? "Song 1", who ? tr.artist : "DJ A", who ? who.album.title : "Hearth FM", who ? who.album.artist : "", who ? who.album.id : null,
    `zone-${out.id}`, zone, JSON.stringify([{ id: out.id, name: out.name, kind: "null" }]), who ? 1 : 0);
};
// the year before: Test Band twice (so Test Band isn't new last year)
for (let i = 0; i < 2; i++) add(new Date(Y - 1, 10, 5, 18, i * 4).getTime(), 200000, band, i);
// last year: a session of 10 Test Band plays on 14 March from 20:00 (200 s each, 10 s apart)
const session = new Date(Y, 2, 14, 20, 0).getTime();
for (let i = 0; i < 10; i++) add(session + i * 210000, 200000, band, i);
for (let i = 0; i < 3; i++) add(new Date(Y, 5, 2, 8, i * 4).getTime(), 200000, other, i);
add(new Date(Y, 5, 2, 9, 30).getTime(), 120000, null, 0, o1, "Kitchen");
for (let i = 0; i < 2; i++) add(new Date(Y, 8, 9, 21, i * 4).getTime(), 200000, mp3, i);
db.close();

await import(fileUrl(`${WEB}/app.js`));
await sleep(1000);
await go("#/history/year");
const story = () => text($(".yr") || { textContent: "" });
const ch = (cls) => $(`.yr-chapter.${cls}`);
check("History has a Year in review tab", [...$$(".history-tabs a")].some((a) => text(a) === "Year in review" && a.classList.contains("active")));
check("the year picker: the years with plays, the newest chosen", await until(() => [...$$(".yr-picker a")].map((a) => text(a)).join() === `${Y},${Y - 1}` && text($(".yr-picker a.on")) === String(Y)), [...$$(".yr-picker a")].map((a) => text(a)));
check("the year in one number: the year and how long you listened", await until(() => text($(".yr-hero")) === String(Y)) && /You listened for 52 min\./.test(text(ch("yr-hero-ch"))), text(ch("yr-hero-ch")));
check("…plays, days, artists, albums", /16 plays on 3 days: 4 artists, 3 albums/.test(text(ch("yr-hero-ch"))), text(ch("yr-hero-ch")));
check("…against the year before", new RegExp(`680% more than in ${Y - 1}\\.`).test(text(ch("yr-hero-ch"))), text(ch("yr-hero-ch")));
check("artist of the year: Test Band, with a picture and a link", text(ch("yr-artists").querySelector(".yr-star-name")) === "Test Band" && !!ch("yr-artists").querySelector("a.yr-star[href^='#/artist/'] .yr-star-art") && /12 plays/.test(text(ch("yr-artists"))) === false && /10 plays/.test(text(ch("yr-artists").querySelector(".yr-star"))));
check("…the rest of the top ten, numbered from 2", ch("yr-artists").querySelectorAll(".rank-row").length === 3 && text(ch("yr-artists").querySelector(".rank-n")) === "2");
check("albums on repeat: covers, First Light first", text(ch("yr-albums").querySelector(".yr-title")) === band.album.title && ch("yr-albums").querySelectorAll(".yr-cover").length === 3 && ch("yr-albums").querySelector(`a.yr-cover[href="#/album/${band.album.id}"]`));
check("songs of the year", ch("yr-tracks")?.querySelectorAll(".rank-row").length >= 5);
check("your sound: the main genre, as a ring", /Mostly Ambient/.test(text(ch("yr-genres"))) && !!ch("yr-genres").querySelector(".viz-ring"));
const chips = [...(ch("yr-new")?.querySelectorAll(".yr-chip") || [])].map((c) => text(c.querySelector(".ellipsis"))).sort();
check("new to you: three new artists (not Test Band)", /You discovered 3 new artists\./.test(text(ch("yr-new"))) && chips.join() === "DJ A,MP3 Person,Other Artist", chips);
const march = new Date(Y, 2, 1).toLocaleDateString([], { month: "long" });
check("month by month: March, highlighted among twelve", text(ch("yr-months")).includes(`${march} was your biggest month.`) && ch("yr-months").querySelectorAll(".viz-hit").length === 12 && ch("yr-months").querySelectorAll(".viz-bar.hi").length === 1, text(ch("yr-months")));
const dayStr = new Date(Y, 2, 14).toLocaleDateString([], { weekday: "long", day: "numeric", month: "long" });
check("the busiest day: 14 March, 10 plays", text(ch("yr-day").querySelector(".yr-title")) === dayStr && /10 plays/.test(text(ch("yr-day"))), text(ch("yr-day")));
const wd = ["Mondays", "Tuesdays", "Wednesdays", "Thursdays", "Fridays", "Saturdays", "Sundays"][(new Date(Y, 2, 14).getDay() + 6) % 7];
check("when you listen: around 20:00, 24 hours with that one highlighted", /Most often around 20:00\./.test(text(ch("yr-when"))) && ch("yr-when").querySelectorAll(".yr-hour").length === 24 && ch("yr-when").querySelectorAll(".yr-hour.hi").length === 1, text(ch("yr-when")));
check("…and the weekday", new RegExp(`${wd} are for music: 10 plays`).test(text(ch("yr-when"))), text(ch("yr-when")));
check("the longest session: 35 min, 10 plays, mostly Test Band", /35 min without a break\./.test(text(ch("yr-session"))) && /10 plays, mostly Test Band\./.test(text(ch("yr-session"))), text(ch("yr-session")));
check("your favourite place", text(ch("yr-zone").querySelector(".yr-title")) === "Living room", text(ch("yr-zone")));
check("hour bars carry tooltips", /20:00–21:00: 10 plays/.test(ch("yr-when").querySelectorAll(".yr-hour")[20].dataset.tip));

// another year from the picker; an empty year
[...$$(".yr-picker a")].find((a) => text(a) === String(Y - 1)).click();
await sleep(50);
await go(location.hash);
check("the picker opens the year before", await until(() => text($(".yr-hero")) === String(Y - 1) && /2 plays on 1 day/.test(story())), story().slice(0, 200));
await go("#/history/year/2001");
check("a year without plays says so", await until(() => /Nothing recorded in 2001/.test(story())), story());

check("no JS errors", errors.length === 0, errors.join("\n"));
console.log(JSON.stringify({ failures }));
process.exit(0);
