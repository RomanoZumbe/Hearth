// UI test "searchgui": advanced search page and filter builder (run via tests/run.sh).
import "./lib.mjs";

w.prompt = () => null;
w.confirm = () => true;
const zone = (await api("/zones")).find((z) => z.name === "Virtual Output 1");
w.localStorage.setItem("hearth.zone", zone.id);
await import(fileUrl(`${WEB}/app.js`));
await sleep(1200);
const btn = (root, label) => [...root.querySelectorAll("button")].find((b) => text(b).startsWith(label));
const q = () => decodeURIComponent(w.location.hash.replace(/^#\/search\/?/, ""));
const rows = () => [...$$(".qb-row")];
const setVal = async (el, v) => { el.value = v; el.dispatchEvent(new w.Event("change")); await sleep(700); };
const titles = () => [...$$(".tracks tr[data-track] .title")].map((t) => t.firstChild.textContent).sort();

// plain search: no builder until asked
await go("#/search/tone"); await sleep(700);
check("plain search results", titles().join() === "Long Tone,Tone 1,Tone 2,Tone 3" && !$(".qb"), titles().join());
check("count shown", text($(".view-head")).includes("4 tracks"));
btn($(".view-head"), "Filters").click(); await sleep(700);
check("filters on demand show the words as a row", rows().length === 1 && rows()[0].querySelector(".qb-val").value === "tone");

// advanced query → builder rows
await go("#/search/genre:ambient"); await sleep(700);
let r = rows()[0];
check("builder from the query", rows().length === 1 && r.querySelectorAll("select")[0].value === "genre" && r.querySelector(".qb-val").value === "ambient");
check("results", titles().join() === "Tone 1,Tone 2,Tone 3");
await setVal(r.querySelector(".qb-val"), "alternative rock");
check("editing a row rewrites the query", q() === 'genre:"alternative rock"' && $("#search").value === 'genre:"alternative rock"', q());
check("and searches again", titles().join() === "Track 1,Track 2", titles().join());

// add a condition: format
btn($(".qb"), "Add condition").click(); await sleep(200);
r = rows()[1];
await setVal(r.querySelectorAll("select")[0], "format");
check("enum field commits its first value", q() === 'genre:"alternative rock" format:flac', q());
rows()[1].querySelector(".qb-not").click(); await sleep(700);
check("NOT toggle", q() === 'genre:"alternative rock" -format:flac' && text($("#view")).includes("No matches."), q());
const mode = $(".qb-head select");
await setVal(mode, "any");
check("match any = OR", q() === 'genre:"alternative rock" OR -format:flac' && titles().length === 4, `${q()} ${titles().length}`);

// numbers: range
await go("#/search/format:flac"); await sleep(700);
await setVal(rows()[0].querySelectorAll("select")[0], "year");
r = rows()[0];
await setVal(r.querySelectorAll("select")[1], "range"); r = rows()[0];
const [a, b] = r.querySelectorAll(".qb-val");
a.value = "2000"; a.dispatchEvent(new w.Event("change")); await sleep(700);
r = rows()[0]; r.querySelectorAll(".qb-val")[1].value = "2010"; r.querySelectorAll(".qb-val")[1].dispatchEvent(new w.Event("change")); await sleep(700);
check("range row", q() === "year:2000..2010" && titles().join() === "Track 1,Track 2", q());

// tag category with "contains"
await go("#/search/genre:~amb"); await sleep(700);
check("tag contains (~) shown as operator", rows()[0].querySelectorAll("select")[1].value === "contains" && rows()[0].querySelector(".qb-val").value === "amb" && titles().length === 3);

// nested groups: text only
await go(`#/search/${encodeURIComponent("(genre:ambient OR format:mp3) -title:2")}`); await sleep(700);
check("nested query: builder steps aside", !!$(".qb-note") && rows().length === 0 && titles().join() === "Lossy 1,Tone 1,Tone 3", titles().join());

// errors
await go(`#/search/${encodeURIComponent('artist:"open')}`); await sleep(700);
check("error shown", text($(".query-error")).includes("quote"));
await go(`#/search/${encodeURIComponent("colour:red")}`); await sleep(700);
check("unknown field explained", text($(".query-error")).includes("unknown field"));

// play everything that matches
await go("#/search/format:flac"); await sleep(700);
btn($("#view"), "Play all").click(); await sleep(900);
const z = await api(`/zones/${zone.id}`);
check("play all results", z.queue.length === 8 && z.state === "playing", `${z.queue.length} ${z.state}`);
await control2("stop");

// help
btn($(".qb"), "Syntax help").click(); await sleep(300);
check("syntax help", text($(".popover")).includes("genre:rock OR genre:metal"));
w.document.querySelector(".backdrop").click();

check("no JS errors", errors.length === 0, errors.join("\n"));
console.log(errors.length ? "ERRORS:\n" + errors.join("\n") : "no JS errors");
console.log(JSON.stringify({ failures }));
process.exit(0);
