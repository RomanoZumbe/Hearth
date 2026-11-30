// UI test "metamultigui" (metadata plan phase 3): select tracks (check box, shift-click range,
// Select all, "Select" in the row menu), the selection bar, and the multi-edit window: common
// fields, find and replace, numbering, capitalisation, file names, Fill from MusicBrainz (fake),
// a preview of every change, Save, Undo their edits. Leaving the page clears the selection.
import "./lib.mjs";

const call = (method, path, body) => nativeFetch(`${BASE}/api${path}`, { method, headers: { "content-type": "application/json", ...authHeaders }, body: body ? JSON.stringify(body) : undefined }).then(async (r) => { const t = await r.text(); try { return JSON.parse(t); } catch { return t; } });
await import(fileUrl(`${WEB}/app.js`));
await sleep(1200);
const until = async (cond, ms = 5000) => { for (let t = 0; t < ms; t += 50) { if (await cond()) return true; await sleep(50); } return !!(await cond()); };
const set = (input, v) => { input.value = v; input.dispatchEvent(new w.Event("input", { bubbles: true })); };
const btn = (root, label) => [...root.querySelectorAll("button")].find((b) => text(b).trim() === label || b.title === label);
const click = (el, opts = {}) => el.dispatchEvent(new w.MouseEvent("click", { bubbles: true, cancelable: true, ...opts }));

const album = (await call("GET", "/albums")).find((a) => a.title === "First Light");
await go(`#/album/${album.id}`); await sleep(900);
const rows = () => [...$$("table.tracks tr[data-track]")];
const ids = rows().map((r) => +r.dataset.track);
check("track rows have a check box in the number cell", rows().every((r) => r.querySelector("td.num .sel-box")));
check("…and 'Select' for the row menu (phones)", rows().every((r) => r.querySelector(".sel-menu-only[title='Select']")));
const box = (i) => rows()[i].querySelector(".sel-box");
click(box(0));
const bar = () => $("#selbar");
check("a click selects: the selection bar says 1 selected", await until(() => text(bar()?.querySelector(".sel-count") || { textContent: "" }) === "1 selected") && rows()[0].classList.contains("selected"));
check("…selecting doesn't play the track", !rows()[0].classList.contains("playing"));
click(box(2), { shiftKey: true });
check("shift-click selects the range", text(bar().querySelector(".sel-count")) === "3 selected" && rows().every((r) => r.classList.contains("selected")));
click(box(1));
check("a click again unselects", text(bar().querySelector(".sel-count")) === "2 selected" && !rows()[1].classList.contains("selected"));
bar().querySelector('button[title="Select all"]').click();
check("Select all", text(bar().querySelector(".sel-count")) === "3 selected");
check("the bar offers Edit, Play next, Add to queue, Playlist and clearing", ["Edit…"].every((l) => btn(bar(), l)) && btn(bar(), "Play next") && btn(bar(), "Add to queue") && btn(bar(), "Add to playlist") && btn(bar(), "Clear the selection"));

// the multi-edit window
btn(bar(), "Edit…").click();
const m = () => $(".modal.multi-edit");
check("Edit… opens the window for 3 tracks", await until(() => m()?.querySelectorAll(".me-prow").length === 3) && text(m().querySelector("h2")) === "Edit 3 tracks");
const common = (f) => m().querySelector(`.me-field[data-field="${f}"] input`);
check("…common fields show the shared values", common("artist").value === "Test Band" && common("album").value === "First Light" && common("year").value === "2021" && common("genre").value === "Ambient");
const save = () => btn(m(), "Save changes");
check("…nothing to save yet", save().disabled && /nothing changed/.test(text(m().querySelector(".me-preview-head"))));
const tool = (name) => { const d = m().querySelector(`.me-tool[data-tool="${name}"]`); d.open = true; return d; };

// find and replace
let t = tool("replace");
const [frFind, frRepl] = t.querySelectorAll("input.rename-input");
set(frFind, "tone"); set(frRepl, "Track");
btn(t, "Replace").click();
check("find and replace (case-insensitive): every title changes, shown in the preview", text(m().querySelector(".me-preview-head")) === "3 of 3 tracks change" &&
  [...m().querySelectorAll(".me-prow")].every((p) => p.querySelector('li[data-field="title"] b')?.textContent.startsWith("Track ")) && !save().disabled);
t.querySelector('input[type="checkbox"]').checked = true; // regular expression
set(frFind, "Track (\\d)"); set(frRepl, "Part $1");
btn(t, "Replace").click();
check("…with a regular expression and groups", text(m().querySelectorAll(".me-prow")[1].querySelector('li[data-field="title"] b')) === "Part 2");
set(frFind, "(");
btn(t, "Replace").click();
check("…a broken expression is explained, nothing changes", /Not a valid regular expression/.test(text(m().querySelector(".me-note"))));

// numbering
t = tool("number");
set(t.querySelector('input[type="number"]'), "5");
btn(t, "Number").click();
check("numbering from 5 in the order shown", [...m().querySelectorAll(".me-prow .me-pnum")].map((x) => text(x)).join() === "5,6,7");

// common field + capitalisation
set(common("album"), "the art of quiet noise");
t = tool("case");
const [capField] = t.querySelectorAll("select");
capField.value = "album";
btn(t, "Apply").click();
check("a common field set for all, then Title Case (small words lower-case)", common("album").value === "The Art of Quiet Noise" &&
  [...m().querySelectorAll('.me-prow li[data-field="album"] b')].every((b) => text(b) === "The Art of Quiet Noise"));

// file names
t = tool("filename");
set(t.querySelector("input.rename-input"), "%n");
btn(t, "Fill in").click();
check("from the file names: %n takes the numbers from 01.flac …", /3 of 3 file names matched/.test(text(m().querySelector(".me-note"))) && [...m().querySelectorAll(".me-prow .me-pnum")].map((x) => text(x)).join() === "1,2,3");

// Start over
btn(m(), "Start over").click();
check("Start over: nothing changes any more", save().disabled && common("album").value === "First Light");

// MusicBrainz
t = tool("musicbrainz");
const [mbA, mbB] = t.querySelectorAll("input.rename-input");
check("Fill from MusicBrainz: filled in with the album artist and the album", mbA.value === "Test Band" && mbB.value === "First Light");
btn(t, "Search").click();
check("…releases listed with date, country, format and tracks", await until(() => t.querySelectorAll(".me-mb-rel").length === 2, 8000) && /2021-03-01 · DE · CD · 3 tracks/.test(text(t.querySelector(".me-mb-rel"))));
t.querySelector('.me-mb-rel[data-release="rel-1"]').click();
check("…picking one fills titles, artists, album and year by track number", await until(() => /Matched 3 of 3/.test(text(m().querySelector(".me-note"))), 8000) &&
  [...m().querySelectorAll('.me-prow li[data-field="title"] b')].map((b) => text(b)).join("|") === "Sunrise|Midday|Sunset" &&
  text(m().querySelectorAll(".me-prow")[1].querySelector('li[data-field="artist"] b')) === "Test Band feat. Guest" && common("album").value === "First Light (Deluxe)");
save().click();
let newAlbum;
check("Save: all three saved, the window closes, the selection is cleared", await until(async () => {
  const a = (await call("GET", "/albums")).find((x) => x.title === "First Light (Deluxe)");
  newAlbum = a;
  return a && !m() && !bar();
}, 8000));
check("…the page follows the renamed album and shows the new titles", await until(() => location.hash === `#/album/${newAlbum.id}` && rows().map((r) => text(r.querySelector(".title")).trim()).join("|").startsWith("Sunrise"), 8000), location.hash);

// Undo their edits
rows().forEach((r) => { click(r.querySelector(".sel-box")); });
btn(bar(), "Edit…").click();
await until(() => m()?.querySelectorAll(".me-prow").length === 3);
w.confirm = () => true;
btn(m(), "Undo their edits").click();
check("Undo their edits: back to the files' album and titles", await until(async () => {
  const a = (await call("GET", "/albums")).find((x) => x.title === "First Light");
  return a && location.hash === `#/album/${a.id}`;
}, 8000));

// leaving the page clears the selection
await until(() => rows().length === 3);
click(rows()[0].querySelector(".sel-box"));
check("selected again", !!bar());
await go("#/"); await sleep(600);
check("leaving the page clears the selection", !bar() && !w.document.body.classList.contains("selecting"));

// search results can be selected too
await go("#/search/Tone"); await sleep(1200);
const sr = [...$$("table.tracks tr[data-track]")];
const sb = sr[0]?.querySelector(".sel-box");
if (sb) click(sb);
check("search results can be selected", !!sb && text(bar()?.querySelector(".sel-count") || { textContent: "" }) === "1 selected");

check("no JS errors", errors.length === 0, errors.join("\n"));
console.log(JSON.stringify({ failures }));
process.exit(0);
