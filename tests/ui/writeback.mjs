// UI test "writebackgui" (metadata plan phase 4): the album page says when tracks are edited
// in Hearth and offers "Write to files…". The window lists each file with the fields it would
// write, offers the own cover (keep / folder / embed), asks before writing, and reports. A
// read-only file is shown as a problem and reported. Private copy of the test music only.
import "./lib.mjs";
import { chmodSync } from "node:fs";

const MUSIC = process.env.WB_MUSIC;
const call = (method, path, body) => nativeFetch(`${BASE}/api${path}`, { method, headers: { "content-type": "application/json", ...authHeaders }, body: body ? JSON.stringify(body) : undefined }).then(async (r) => { const t = await r.text(); try { return JSON.parse(t); } catch { return t; } });
await import(fileUrl(`${WEB}/app.js`));
await sleep(1200);
const until = async (cond, ms = 5000) => { for (let t = 0; t < ms; t += 50) { if (await cond()) return true; await sleep(50); } return !!(await cond()); };
const btn = (root, label) => [...root.querySelectorAll("button")].find((b) => text(b).trim().startsWith(label));
const link = (root, label) => [...root.querySelectorAll("a")].find((a) => text(a).trim() === label);

let album = (await call("GET", "/albums")).find((a) => a.title === "First Light");
let d = await call("GET", `/albums/${album.id}`);
await go(`#/album/${album.id}`); await sleep(900);
check("no edits: no 'edited in Hearth' note", !$(".edits-note"));
await call("PATCH", `/tracks/${d.tracks[0].id}/meta`, { set: { title: "Dawn" } });
await call("PATCH", `/tracks/${d.tracks[1].id}/meta`, { set: { genre: "Drone" } });
check("edits: the album page says so and offers Write to files", await until(() => /2 tracks edited in Hearth/.test(text($(".edits-note") || { textContent: "" })) && !!link($(".edits-note"), "Write to files…")));

link($(".edits-note"), "Write to files…").click();
const m = () => $(".modal.write-files");
check("the window lists the 2 edited files with what they'd get", await until(() => m()?.querySelectorAll(".wf-file").length === 2) &&
  /Title: Dawn/.test(text(m().querySelector('.wf-file[data-file="01.flac"]'))) && /Genre: Drone/.test(text(m().querySelector('.wf-file[data-file="02.flac"]'))));
check("…no cover part without an own cover; the button says what it does", !m().querySelector(".wf-cover") && btn(m(), "Write 2 files"));
check("…no stray text in the window", !/\bnull\b|undefined/.test(text(m())));
let asked = null;
w.confirm = (msg) => { asked = msg; return false; };
btn(m(), "Write 2 files").click();
await sleep(300);
check("…it asks first; saying no writes nothing", /changes your music files/.test(asked || "") && (await call("POST", "/tracks/meta/list", { ids: [d.tracks[0].id] }))[0].edited.length === 1);
w.confirm = () => true;
btn(m(), "Write 2 files").click();
check("…yes: written, the window closes", await until(() => !m(), 8000));
check("…the edits are now in the files: no note any more, the title stays", await until(() => !$(".edits-note") && text($$("table.tracks tr[data-track]")[0].querySelector(".title")).startsWith("Dawn"), 8000));

// the own cover: keep, folder, embed
const png = Uint8Array.from(atob("iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAIAAAD91JpzAAAAFklEQVR4nGP4z8DwHwyBNIQBxlDmfwB/RQ/xp6YScQAAAABJRU5ErkJggg=="), (c) => c.charCodeAt(0));
await nativeFetch(`${BASE}/api/albums/${album.id}/cover`, { method: "PUT", headers: { "content-type": "image/png", ...authHeaders }, body: png });
check("with an own cover the note offers Write to files too", await until(() => !!$(".cover-note") && !!link($(".cover-note"), "Write to files…")));
link($(".cover-note"), "Write to files…").click();
check("…the window offers the cover: keep, folder (cover.png), embed", await until(() => m()?.querySelectorAll(".wf-cover input[type=radio]").length === 3) &&
  /cover\.png/.test(text(m().querySelector(".wf-cover"))) && m().querySelector('input[value="none"]').checked);
check("…nothing to write while 'keep' is chosen", btn(m(), "Nothing to write")?.disabled);
const folder = m().querySelector('input[value="folder"]');
folder.checked = true; folder.dispatchEvent(new w.Event("change", { bubbles: true }));
check("…choosing the folder enables it", btn(m(), "Write the cover") && !btn(m(), "Write the cover").disabled);
btn(m(), "Write the cover").click();
check("…written: the cover is in the folder, no longer an own cover", await until(async () => !(await call("GET", `/albums/${album.id}`)).cover.custom, 8000) && await until(() => !m()));

// a read-only file
d = await call("GET", `/albums/${album.id}`);
await call("PATCH", `/tracks/${d.tracks[2].id}/meta`, { set: { title: "Locked" } });
chmodSync(`${MUSIC}/a1/03.flac`, 0o444);
try {
  await until(() => !!$(".edits-note"));
  link($(".edits-note"), "Write to files…").click();
  check("a read-only file is shown as a problem", await until(() => !!m()?.querySelector(".wf-file.problem")) && /permission/.test(text(m().querySelector(".wf-problem"))));
  check("…nothing else to write: the button says so", btn(m(), "Nothing to write")?.disabled);
  w.document.querySelector(".modal .modal-x").click(); await sleep(200);
} finally { chmodSync(`${MUSIC}/a1/03.flac`, 0o644); }

// from the multi-edit window
await until(() => !!$(".edits-note"));
for (const b of $$("table.tracks tr[data-track] .sel-box")) b.dispatchEvent(new w.MouseEvent("click", { bubbles: true }));
btn($("#selbar"), "Edit…").click();
await until(() => $$(".modal.multi-edit .me-prow").length === 3);
check("the multi-edit window offers Write to files for tracks with edits", !!btn($(".modal.multi-edit"), "Write to files…"));
btn($(".modal.multi-edit"), "Write to files…").click();
check("…it opens with the edited file", await until(() => m()?.querySelectorAll(".wf-file").length === 1 && /Locked/.test(text(m()))));
btn(m(), "Write 1 file").click();
check("…and writes it", await until(async () => (await call("GET", `/albums/${album.id}`)).edits && Object.keys((await call("GET", `/albums/${album.id}`)).edits).length === 0, 8000));

check("no JS errors", errors.length === 0, errors.join("\n"));
console.log(JSON.stringify({ failures }));
process.exit(0);
