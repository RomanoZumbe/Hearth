// UI test "reordergui": the queue page stays put while something plays (no redraw for position
// updates); rows of the queue and of playlists move by their grip (here with the keyboard; the
// mouse is tested in a real browser, layoutshots); the artist picture's pencil and its window.
import "./lib.mjs";

const until = async (cond, ms = 5000) => { for (let t = 0; t < ms; t += 50) { if (await cond()) return true; await sleep(50); } return !!(await cond()); };
const call = async (path, method = "GET", body) => {
  const r = await nativeFetch(`${BASE}/api${path}`, { method, headers: { "content-type": "application/json" }, body: body ? JSON.stringify(body) : undefined });
  const t = await r.text();
  return t ? JSON.parse(t) : null;
};
const key = (el, k) => el.dispatchEvent(new w.KeyboardEvent("keydown", { key: k, bubbles: true }));
w.confirm = () => true;

const zone = (await call("/zones")).find((z) => z.name === "Virtual Output 1");
w.localStorage.setItem("hearth.zone", zone.id);
const albums = await call("/albums");
const long = albums.find((a) => a.title === "Long Tones");
await call(`/zones/${zone.id}/queue`, "POST", { album_id: long.id, mode: "replace" });
for (const a of albums.filter((a) => a.id !== long.id).slice(0, 2)) await call(`/zones/${zone.id}/queue`, "POST", { album_id: a.id, mode: "append" });
await import(fileUrl(`${WEB}/app.js`));
await sleep(1200);

// ---- the queue page while playing
await go("#/queue"); await sleep(600);
const list0 = $(".queue-list");
const first = $(".queue-list li");
check("the queue shows, a grip on every row", !!list0 && [...list0.children].every((li) => li.querySelector(".drag-handle")), list0 && list0.children.length);
await sleep(3000);
check("while playing it isn't redrawn every second (so it doesn't creep)", $(".queue-list") === list0 && $(".queue-list li") === first && (await call(`/zones/${zone.id}`)).state === "playing");
const ids = async () => (await call(`/zones/${zone.id}`)).queue.map((q) => q.track_id);
const before = await ids();
const row3 = $$(".queue-list li")[3];
row3.querySelector(".drag-handle").focus();
key(row3.querySelector(".drag-handle"), "ArrowUp");
check("↑ on a grip moves the row at once", $$(".queue-list li")[2] === row3);
const want = [before[0], before[1], before[3], before[2], ...before.slice(4)];
check("…and in the queue on the server", await until(async () => JSON.stringify(await ids()) === JSON.stringify(want)), JSON.stringify(await ids()));
check("…the page redraws with it, the focus stays on the moved row's grip", await until(() => $(".queue-list") !== list0 && w.document.activeElement === $$(".queue-list li")[2]?.querySelector(".drag-handle")),
  w.document.activeElement?.outerHTML?.slice(0, 80));
check("…the track that plays plays on", (await call(`/zones/${zone.id}`)).index === 0 && (await call(`/zones/${zone.id}`)).state === "playing");
const cur = $(".queue-list li.current");
key(cur.querySelector(".drag-handle"), "ArrowDown");
check("moving the playing track: it plays on at its new place", await until(async () => { const z = await call(`/zones/${zone.id}`); return z.index === 1 && z.now_playing.track_id === before[0] && z.state === "playing"; }));
check("…marked as playing there", await until(() => $$(".queue-list li")[1]?.classList.contains("current")));
check("a click on a grip doesn't jump to the track", (() => { $$(".queue-list li")[3].querySelector(".drag-handle").click(); return true; })() && await sleep(800) === undefined && (await call(`/zones/${zone.id}`)).index === 1);
await call(`/zones/${zone.id}/control`, "POST", { action: "stop" });

// ---- a playlist
const tracks = (await call(`/albums/${long.id}`)).tracks;
const pl = await call("/playlists", "POST", { name: "Reorder me", track_ids: tracks.map((t) => t.id) });
await go(`#/playlist/${pl.id}`); await sleep(800);
check("playlist rows have a grip (the up/down buttons are gone)", $$(".pl-tracks tr .drag-handle").length === 3 && !w.document.querySelector('button[title="Move down"]'));
key($$(".pl-tracks tr .drag-handle")[0], "ArrowDown");
const plIds = async () => (await call(`/playlists/${pl.id}`)).tracks.map((t) => t.id);
check("↓ on a grip moves it in the playlist", await until(async () => JSON.stringify(await plIds()) === JSON.stringify([tracks[1].id, tracks[0].id, tracks[2].id])), JSON.stringify(await plIds()));
check("…the focus follows the moved row", await until(() => w.document.activeElement === $$(".pl-tracks tr")[1]?.querySelector(".drag-handle")));
key($$(".pl-tracks tr .drag-handle")[1], "ArrowUp");
check("…and back", await until(async () => JSON.stringify(await plIds()) === JSON.stringify(tracks.map((t) => t.id))));

// ---- the artist picture
await go(`#/artist/${long.artist_id}`); await sleep(800);
check("the artist picture has a pencil", !!$(".artist-hero .art .cover-change") && !/Wrong picture/.test(text($(".artist-hero"))));
$(".artist-hero .cover-change").click(); await sleep(300);
const dlg = () => $(".modal.artist-picture");
check("…it opens the picture window: a place to drop a file, no online search", !!dlg() && !!dlg().querySelector(".artist-drop") && !!dlg().querySelector('input[type="file"]') && !dlg().querySelector(".cv-search, .cv-grid"));
let picked = 0;
const realClick = w.HTMLInputElement.prototype.click;
w.HTMLInputElement.prototype.click = function () { if (this.type === "file") picked++; else realClick.call(this); };
dlg().querySelector(".artist-drop").click();
w.HTMLInputElement.prototype.click = realClick;
check("…a click on it opens the file dialog", picked === 1);
check("…the drop area reacts to a dragged file", (() => { const d = dlg().querySelector(".artist-drop"); d.dispatchEvent(new w.Event("dragover", { bubbles: true, cancelable: true })); return d.classList.contains("drag"); })());
btn: {
  const close = [...dlg().querySelectorAll("button")].find((b) => text(b) === "Close");
  close.click(); await sleep(200);
}
check("…closes", !dlg());
// a picture set by another client shows here at once
const png = Uint8Array.from(atob("iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAIAAAD91JpzAAAAFklEQVR4nGP4z8DwHwyBNIQBxlDmfwB/RQ/xp6YScQAAAABJRU5ErkJggg=="), (ch) => ch.charCodeAt(0));
await nativeFetch(`${BASE}/api/artists/${long.artist_id}/image`, { method: "PUT", headers: { "content-type": "image/png" }, body: png });
const imgs = () => [...w.document.querySelectorAll(`.art[data-art="artist:${long.artist_id}"] img`)];
check("a picture uploaded elsewhere shows here at once", await until(() => imgs().length > 0 && imgs().every((i) => /\?v=\d+$/.test(i.getAttribute("src")))), imgs().map((i) => i.getAttribute("src")));
$(".artist-hero .cover-change").click(); await sleep(300);
const remove = dlg().querySelector('[data-action="remove"]');
check("the window offers to remove it", !!remove);
remove.click(); await sleep(800);
check("…removed: gone on the server and on the page, the initials back", (await nativeFetch(`${BASE}/api/artists/${long.artist_id}/image`)).status === 404 && imgs().length === 0
  && !!$(".artist-hero .art .initials") && !dlg());

// ---- an artist who is only on a compilation: a page, not "Artist not found"
const guest = (await call("/artists")).find((a) => a.name === "Other Artist");
await go(`#/artist/${guest.id}`); await sleep(900);
check("an artist only on a compilation gets a page", text($(".artist-hero h1")) === "Other Artist" && !/not found/i.test(text(w.document.querySelector(".view"))));
check("…with their songs and the album they appear on", w.document.querySelectorAll(".view .tracks tr[data-track]").length >= 1 && /Hi-Res Sampler/.test(text(w.document.querySelector(".view .grid"))));
check("…and the picture's pencil", !!$(".artist-hero .cover-change"));
await go("#/artist/999999"); await sleep(600);
check("an artist that doesn't exist: not found", /Artist not found/.test(text(w.document.querySelector(".view"))));

check("no JS errors", errors.length === 0, errors.join(" | "));
console.log(JSON.stringify({ failures }));
process.exit(0);
