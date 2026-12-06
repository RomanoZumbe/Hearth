// UI test "tagsgui": genre tags, tag editor on albums/tracks/playlists, Tags view, tag page,
// Settings → Tags and genres (rename, colour, delete), search (run via tests/run.sh).
import "./lib.mjs";

w.prompt = (_msg, def) => (w.__nextPrompt !== undefined ? w.__nextPrompt : def);
w.confirm = () => true;
const zone = (await api("/zones")).find((z) => z.name === "Virtual Output 1");
w.localStorage.setItem("hearth.zone", zone.id);
await import(fileUrl(`${WEB}/app.js`));
await sleep(1200);
const btn = (root, label) => [...root.querySelectorAll("button")].find((b) => text(b) === label);
const chips = (root) => [...root.querySelectorAll(".tchip:not(.add)")].map((c) => text(c.querySelector(".ellipsis")));
const type = async (input, value) => { input.value = value; input.dispatchEvent(new w.Event("input")); await sleep(50); };
const enter = (input) => input.dispatchEvent(new w.KeyboardEvent("keydown", { key: "Enter" }));

// Tags view: the genre from the files
check("nav entry", !!$('#nav a[data-route="tags"]'));
await go("#/tags"); await sleep(600);
check("genre tag listed with count", chips($(".tag-cloud")).includes("Ambient") && text($(".tag-cloud")).includes("Ambient4"), text($(".tag-cloud")));

// album page: auto genre tag, then add a new tag via the editor
const fl = (await api("/albums")).find((a) => a.title === "First Light");
await go(`#/album/${fl.id}`); await sleep(700);
check("album shows its genre tag", chips($(".tag-line")).includes("Ambient") && $(".tag-line .tchip.auto") !== null);
$(".tag-line .tchip.add").click(); await sleep(500);
check("tag editor opens", !!$(".popover.tag-pop") && chips($(".popover .tchips")).includes("Ambient"));
await type($(".popover .rename-input"), "Sunday morning");
check("offers to create", text($(".popover .tag-sugg")).includes("Create “Sunday morning”") && !text($(".popover")).includes("null"), text($(".popover .tag-sugg")));
enter($(".popover .rename-input")); await sleep(700);
check("new tag on the album", chips($(".popover .tchips")).includes("Sunday morning") && chips($(".tag-line")).includes("Sunday morning"));
const sunday = (await api("/tags")).find((t) => t.name === "Sunday morning");
check("tag created centrally", sunday && sunday.albums === 1 && !sunday.genre);
w.document.querySelector(".backdrop").click(); await sleep(100);

// track: add an existing tag from the suggestions
$$('tr[data-track] button[title="Tags"]')[1].click(); await sleep(500);
await type($(".popover .rename-input"), "sun");
[...$$(".popover .tag-sugg .pi")].find((b) => text(b).includes("Sunday morning")).click(); await sleep(700);
check("track tagged", chips($(".popover .tchips")).includes("Sunday morning"));
w.document.querySelector(".backdrop").click(); await sleep(400);
check("track row shows only tags the album doesn't", $$("tr[data-track] .ttags .tchip").length === 0);
$$('tr[data-track] button[title="Tags"]')[2].click(); await sleep(500);
await type($(".popover .rename-input"), "Loud");
enter($(".popover .rename-input")); await sleep(700);
w.document.querySelector(".backdrop").click(); await sleep(400);
check("track-only tag shown in its row", chips($$("tr[data-track]")[2].querySelector(".ttags")).join() === "Loud");

// remove the genre tag from this album only
$(".tag-line .tchip.add").click(); await sleep(500);
[...$$(".popover .tchips .tchip")].find((c) => text(c).includes("Ambient")).querySelector(".x").click(); await sleep(700);
w.document.querySelector(".backdrop").click(); await sleep(300);
check("genre removed from the album", !chips($(".tag-line")).includes("Ambient"));
check("its tracks keep the genre", (await api(`/tags/of/track/${(await api(`/albums/${fl.id}`)).tracks[0].id}`)).tags.some((t) => t.name === "Ambient"));

// tag page and playing a tag
await go(`#/tag/${sunday.id}`); await sleep(700);
check("tag page", text($(".album-meta h1")) === "Sunday morning" && $$(".grid .card").length === 1 && $$("tr[data-track]").length === 1, text($(".album-meta .facts")));
check("nav highlights Tags", !!$('#nav a[data-route="tags"].active'));
btn($(".album-meta"), "Play").click(); await sleep(800);
const z = await api(`/zones/${zone.id}`);
check("play a tag", z.state === "playing" && z.queue.length === 1, `${z.state} ${z.queue.length}`);
await control2("stop");

// playlist tags
const pl = await (await nativeFetch(BASE + "/api/playlists", { method: "POST", headers: { "content-type": "application/json", ...authHeaders }, body: JSON.stringify({ name: "Weekend" }) })).json();
await go(`#/playlist/${pl.id}`); await sleep(600);
$(".tag-line .tchip.add").click(); await sleep(500);
await type($(".popover .rename-input"), "sun");
[...$$(".popover .tag-sugg .pi")].find((b) => text(b).includes("Sunday morning")).click(); await sleep(700);
w.document.querySelector(".backdrop").click(); await sleep(200);
check("playlist tagged", chips($(".tag-line")).includes("Sunday morning"));

// Settings → Tags and genres: colour, rename, delete
await go("#/settings/tags"); await sleep(700);
const tagRows = () => [...$$(".tag-admin-row")].filter((r) => r.querySelector(".tchip"));
check("tags settings tab", text($(".tabs a.active")) === "Tags and genres" && tagRows().length === 3, tagRows().length);
check("categories listed", [...$$(".tag-admin-row .cat-name")].map(text).join() === "Genre,Other");
const row = () => tagRows().find((r) => text(r).includes("Sunday") || text(r).includes("Lazy"));
btn(row(), "Edit").click(); await sleep(500);
$$(".popover .sw")[2].click(); await sleep(700);
check("colour set", (await api("/tags")).find((t) => t.id === sunday.id).color === "#e07a2f");
btn(row(), "Edit").click(); await sleep(500);
$(".popover .rename-input").value = "Lazy Sunday";
btn($(".popover"), "Rename").click(); await sleep(800);
check("renamed", text(row()).includes("Lazy Sunday") && row().querySelector(".tchip").style.getPropertyValue("--tc") === "#e07a2f");

// search finds tags
await go("#/search/lazy"); await sleep(700);
check("search lists tags", [...$$(".section-title")].some((s) => text(s) === "Tags") && chips($("#view .tag-line")).includes("Lazy Sunday"));

await go("#/settings/tags"); await sleep(600);
const loud = tagRows().find((r) => text(r).includes("Loud"));
btn(loud, "Edit").click(); await sleep(500);
btn($(".popover"), "Delete").click(); await sleep(800);
check("deleted", !(await api("/tags")).some((t) => t.name === "Loud") && tagRows().length === 2);

// categories: create "Mood", tag an album in it, grouped display, filter in the Tags view
const catIn = [...$$(".tag-new .rename-input")].find((i) => i.placeholder.startsWith("New category"));
catIn.value = "Mood";
btn(catIn.parentNode, "Add category").click(); await sleep(800);
const cats = await api("/tags/categories");
const mood = cats.find((c) => c.name === "Mood");
check("category created", !!mood && [...$$(".tag-admin-row .cat-name")].map(text).join() === "Genre,Mood,Other", [...$$(".tag-admin-row .cat-name")].map(text).join());
await go(`#/album/${fl.id}`); await sleep(700);
$(".tag-line .tchip.add").click(); await sleep(600);
const sel = $(".popover .pfoot select");
sel.value = String(mood.id); sel.dispatchEvent(new w.Event("change"));
await type($(".popover .rename-input"), "Mellow");
check("create offer names the category", text($(".popover .tag-sugg")).includes("Create “Mellow” in Mood"), text($(".popover .tag-sugg")));
enter($(".popover .rename-input")); await sleep(800);
w.document.querySelector(".backdrop").click(); await sleep(300);
const mellow = (await api("/tags")).find((t) => t.name === "Mellow");
check("tag created in Mood", mellow?.category_id === mood.id);
const groups = [...$$(".tag-line .tag-group")].map((g) => text(g.querySelector(".tg-label")));
check("album tags grouped by category", groups.join() === "Mood,Other", groups.join());
await go("#/tags"); await sleep(700);
check("Tags view: a section per category", [...$$(".tag-section .section-title")].map((t) => text(t).replace(/\d+$/, "")).join() === "Genre,Mood,Other", [...$$(".tag-section .section-title")].map(text).join());
[...$$(".tag-tools .seg button")].find((b) => text(b) === "Mood").click(); await sleep(300);
check("category filter", chips($("#view")).join() === "Mellow", chips($("#view")).join());
[...$$(".tag-tools .seg button")].find((b) => text(b) === "All").click(); await sleep(200);
check("no JS errors", errors.length === 0, errors.join("\n"));
console.log(errors.length ? "ERRORS:\n" + errors.join("\n") : "no JS errors");
console.log(JSON.stringify({ failures }));
process.exit(0);
