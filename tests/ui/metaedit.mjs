// UI test "metaeditgui" (metadata plan phase 2): "Edit info" for one track and "Edit album"
// with its fields and a grid of tracks. Edited fields are marked and can be reset; the album
// page follows a renamed (regrouped) album; edits made by another client redraw the page.
import "./lib.mjs";

const call = (method, path, body) => nativeFetch(`${BASE}/api${path}`, { method, headers: { "content-type": "application/json", ...authHeaders }, body: body ? JSON.stringify(body) : undefined }).then(async (r) => { const t = await r.text(); try { return JSON.parse(t); } catch { return t; } });
await import(fileUrl(`${WEB}/app.js`));
await sleep(1200);
const until = async (cond, ms = 5000) => { for (let t = 0; t < ms; t += 50) { if (await cond()) return true; await sleep(50); } return !!(await cond()); };
const modal = () => $(".modal.meta-edit");
const set = (input, v) => { input.value = v; input.dispatchEvent(new w.Event("input", { bubbles: true })); };
const btn = (root, label) => [...root.querySelectorAll("button")].find((b) => text(b) === label || b.title === label || b.getAttribute("aria-label") === label);

const album = (await call("GET", "/albums")).find((a) => a.title === "First Light");
await go(`#/album/${album.id}`); await sleep(900);
const rows = () => [...$$("table.tracks tr[data-track]")];
const firstId = +rows()[0].dataset.track;

// Edit info on a track row
const editBtn = rows()[0].querySelector('button[title="Edit info…"]');
check("track rows have an Edit info button", !!editBtn);
editBtn.click();
check("…it opens the Edit info window with all fields", await until(() => modal()?.querySelectorAll(".me-field").length === 8));
const f = (name) => modal().querySelector(`.me-field[data-field="${name}"] input`);
check("…filled in with the track's values", f("title").value === "Tone 1" && f("artist").value === "Test Band" && f("album").value === "First Light" && f("track_no").value === "1" && f("year").value === "2021");
set(f("title"), "Dawn"); set(f("genre"), "Drone");
btn(modal(), "Save").click();
check("Save: the title and genre are stored", await until(async () => (await call("GET", `/tracks/${firstId}`)).title === "Dawn"));
check("…the window closes and the album page shows the new title", await until(() => !modal() && text(rows()[0].querySelector(".title")).startsWith("Dawn")));
check("…with an 'edited' mark on the row", await until(() => !!rows()[0].querySelector(".me-mark")) && /Title/.test(rows()[0].querySelector(".me-mark").title));

// reopen: edited fields marked, reset one
rows()[0].querySelector('button[title="Edit info…"]').click();
await until(() => modal()?.querySelectorAll(".me-field").length === 8);
const titleField = () => modal().querySelector('.me-field[data-field="title"]');
check("reopened: the edited fields are marked, the others not", titleField().classList.contains("edited") && modal().querySelector('.me-field[data-field="genre"]').classList.contains("edited") && !modal().querySelector('.me-field[data-field="artist"]').classList.contains("edited"));
const reset = titleField().querySelector(".me-reset");
check("…the reset button names the file's value", /Tone 1/.test(reset.title));
reset.click();
check("…reset puts the file's value back in the field", f("title").value === "Tone 1" && !titleField().classList.contains("edited"));
btn(modal(), "Save").click();
check("…saved: the title is the file's again, the genre stays edited", await until(async () => { const m = await call("GET", `/tracks/${firstId}/meta`); return m.current.title === "Tone 1" && m.edited.join() === "genre"; }));

// Edit album: fields + grid
await until(() => !modal());
const editAlbum = $(".album-edit-btn");
check("the album page has an Edit button", !!editAlbum);
editAlbum.click();
check("…Edit album: album fields and a grid with one row per track", await until(() => !!$(".modal.album-edit") && $$(".modal.album-edit .me-table tbody tr").length === 3));
const am = () => $(".modal.album-edit");
const top = (name) => am().querySelector(`.me-field[data-field="${name}"] input`);
check("…the album fields filled in (genre mixed: '(several)')", top("album").value === "First Light" && top("album_artist").value === "Test Band" && top("year").value === "2021" && top("genre").value === "" && top("genre").placeholder === "(several)");
const cell = (r, name) => am().querySelectorAll(".me-table tbody tr")[r].querySelector(`input[name="${name}"]`);
check("…the grid has number, title and artist cells", cell(0, "track_no").value === "1" && cell(1, "title").value === "Tone 2" && cell(2, "artist").value === "Test Band");
check("…the row with an edit has a reset button", !!am().querySelectorAll(".me-table tbody tr")[0].querySelector(".me-reset") && !am().querySelectorAll(".me-table tbody tr")[1].querySelector(".me-reset"));
cell(1, "title").focus();
cell(1, "title").dispatchEvent(new w.KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
check("…Enter moves down to the same column", w.document.activeElement === cell(2, "title"));
set(cell(1, "title"), "Noon"); set(cell(2, "title"), "Dusk");
set(top("album"), "Daylight"); set(top("year"), "2023");
btn(am(), "Save").click();
let newId = null;
check("Save: the album is renamed (a new album) and the page follows it", await until(async () => {
  const a = (await call("GET", "/albums")).find((x) => x.title === "Daylight");
  newId = a?.id;
  return a && location.hash === `#/album/${a.id}`;
}, 8000), location.hash);
check("…shows the new title, year and track titles", await until(() => text($(".album-head h1")) === "Daylight" && /2023/.test(text($(".album-head .facts"))) && rows().map((r) => text(r.querySelector(".title"))).join("|").startsWith("Tone 1") && text(rows()[1].querySelector(".title")).startsWith("Noon")));
check("…the genre (several) was left alone", (await call("GET", `/tracks/${firstId}`)).genre === "Drone");

// another client edits: this page redraws
await call("PATCH", "/tracks/meta", { changes: [{ id: +rows()[2].dataset.track, set: { title: "Evening" } }] });
check("an edit by another client shows here at once", await until(() => text(rows()[2]?.querySelector(".title") || { textContent: "" }).startsWith("Evening")));

// Undo all edits: back to the files' album
$(".album-edit-btn").click();
await until(() => !!$(".modal.album-edit"));
w.confirm = () => true;
btn(am(), "Undo all edits").click();
check("Undo all edits: back to 'First Light', the page follows", await until(async () => {
  const a = (await call("GET", "/albums")).find((x) => x.title === "First Light");
  return a && location.hash === `#/album/${a.id}`;
}, 8000), location.hash);
check("…all tracks show the files' titles, no marks", await until(() => rows().map((r) => text(r.querySelector(".title"))).join("|").replace(/\s/g, "").startsWith("Tone1") && !$(".me-mark")));

// Edit info from a search result
await go("#/search/Tone 2"); await sleep(1200);
const sr = [...$$("table.tracks tr[data-track]")].find((r) => text(r).includes("Tone 2"));
check("search results have Edit info too", !!sr?.querySelector('button[title="Edit info…"]'));

check("no JS errors", errors.length === 0, errors.join("\n"));
console.log(JSON.stringify({ failures }));
process.exit(0);
