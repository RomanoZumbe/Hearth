// UI test "librarygui": favourites, playlists, save queue, playback settings (run via tests/run.sh).
import "./lib.mjs";

w.prompt = (_msg, def) => (w.__nextPrompt !== undefined ? w.__nextPrompt : def);
w.confirm = () => true;
const zone = (await api("/zones")).find((z) => z.name === "Virtual Output 1");
w.localStorage.setItem("hearth.zone", zone.id);
await import(fileUrl(`${WEB}/app.js`));
await sleep(1200);
const fl = (await api("/albums")).find((a) => a.title === "First Light");
await go(`#/album/${fl.id}`); await sleep(600);
const btn = (root, label) => [...root.querySelectorAll("button")].find((b) => text(b) === label);

// favourites
$$("tr[data-track] .fav-btn")[0].click(); await sleep(400);
let favs = await api("/favorites");
check("track favourite via heart", favs.tracks.length === 1 && favs.tracks[0].title === "Tone 1", JSON.stringify(favs.tracks.map((t) => t.title)));
check("heart shows state", $$("tr[data-track] .fav-btn")[0].classList.contains("fav-on"));
$(".album-meta .fav-btn").click(); await sleep(400);
favs = await api("/favorites");
check("album favourite", favs.albums.length === 1 && favs.albums[0].title === "First Light");

// add album to a new playlist
btn($(".album-meta"), "Add to playlist").click(); await sleep(400);
check("playlist picker", !!$(".popover") && text($(".popover")).includes("No playlists yet"));
$(".popover .rename-input").value = "Mix";
btn($(".popover"), "Create").click(); await sleep(800);
let pls = await api("/playlists");
check("new playlist with the album", pls.length === 1 && pls[0].name === "Mix" && pls[0].track_count === 3, JSON.stringify(pls));
// add one track to the existing playlist
$$('tr[data-track] button[title="Add to playlist"]')[2].click(); await sleep(400);
[...$$(".popover button.pi")].find((b) => text(b).startsWith("Mix")).click(); await sleep(600);
check("track added to existing playlist", (await api("/playlists"))[0].track_count === 4);

// playlists page
await go("#/playlists"); await sleep(600);
check("playlists page", !!$('#nav a[data-route="playlists"].active') && $$(".pl-card").length === 1 && text($(".pl-card")).includes("Mix"));
check("favourite tracks listed", $$(".tracks tr[data-track]").length === 1 && text($(".tracks")).includes("Tone 1"));
$(".pl-card").click(); await sleep(50); await go(w.location.hash); await sleep(600);
check("playlist page", text($(".album-meta h1")) === "Mix" && $$("tr[data-track]").length === 4);
$$("tr[data-track] .drag-handle")[0].dispatchEvent(new w.KeyboardEvent("keydown", { key: "ArrowDown", bubbles: true })); await sleep(700);
let p = (await api(`/playlists/${pls[0].id}`)).tracks.map((t) => t.title);
check("move down", p.join(",") === "Tone 2,Tone 1,Tone 3,Tone 3", p.join(","));
$$('tr[data-track] button[title="Remove from playlist"]')[3].click(); await sleep(700);
check("remove", (await api(`/playlists/${pls[0].id}`)).tracks.length === 3);
w.__nextPrompt = "Evening";
btn($(".album-meta"), "Rename").click(); await sleep(700);
check("rename", (await api("/playlists"))[0].name === "Evening");
btn($(".album-meta"), "Play").click(); await sleep(800);
let z = await api(`/zones/${zone.id}`);
check("play playlist", z.queue.length === 3 && z.queue[0].title === "Tone 2" && z.state === "playing", `${z.queue.length} ${z.state}`);

// save queue as playlist
await go("#/queue"); await sleep(400);
const toastText = () => text($("#toast"));
btn($(".view-head"), "Save as playlist").click(); await sleep(300);
let sq = $(".popover.save-queue");
const nameIn = sq?.querySelector(".sq-new input");
check("save the queue: a popover with how many tracks and a proposed name", !!sq && text(sq.querySelector(".sq-hint")) === "3 tracks" && nameIn.value.startsWith("Virtual Output 1 "), sq && text(sq));
check("…and the existing playlists to add to", sq.querySelectorAll(".sq-list [data-playlist]").length === 1 && text(sq.querySelector(".sq-list [data-playlist]")).includes("Evening"));
nameIn.value = "Saved queue";
btn(sq, "Save").click(); await sleep(800);
let saved = (await api("/playlists")).find((x) => x.name === "Saved queue");
check("queue saved as playlist", saved?.track_count === 3 && !$(".popover.save-queue"));
check("…and it says so", toastText() === "Saved 3 tracks as “Saved queue”", toastText());
btn($(".view-head"), "Save as playlist").click(); await sleep(400);
$(`.popover.save-queue .sq-list [data-playlist="${saved.id}"]`).click(); await sleep(800);
check("the queue added to an existing playlist", (await api("/playlists")).find((x) => x.id === saved.id).track_count === 6 && toastText() === "Added 3 tracks to “Saved queue”", toastText());
// the same from the zone panel
w.document.querySelector(".backdrop")?.click(); await sleep(100);
$(".zone-btn").click(); await sleep(300);
$('.popover.zone-panel .zp-actions [data-action="save"]').click(); await sleep(300);
const zpp = $(".popover.zone-panel");
check("zone panel: Save queue opens the same choice", text(zpp.querySelector(".zp-head")).includes("Save queue · Virtual Output 1") && !!zpp.querySelector(".sq-new input") && text(zpp.querySelector(".sq-hint")) === "3 tracks");
zpp.querySelector(".sq-new input").value = "From the panel";
btn(zpp, "Save").click(); await sleep(800);
check("…saved, and the panel goes back to the zones", (await api("/playlists")).some((x) => x.name === "From the panel" && x.track_count === 3) && !!$(".popover.zone-panel .zp-actions"));
w.document.querySelector(".backdrop")?.click(); await sleep(100);
await nativeFetch(`${BASE}/api/zones/${zone.id}/control`, { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ action: "stop" }) });

// delete
await go(`#/playlist/${pls[0].id}`); await sleep(600);
btn($(".album-meta"), "Delete").click(); await sleep(700);
check("delete playlist", !(await api("/playlists")).some((x) => x.id === pls[0].id) && w.location.hash === "#/playlists");

// playback settings
await go("#/settings/playback"); await sleep(600);
check("playback tab", text($(".tabs a.active")) === "Playback" && !!$(".rg-select"));
const sel = $(".rg-select"); sel.value = "album"; sel.dispatchEvent(new w.Event("change", { bubbles: true }));
await sleep(800);
check("ReplayGain mode saved", (await api("/settings/playback")).replaygain.mode === "album");
console.log(errors.length ? "ERRORS:\n" + errors.join("\n") : "no JS errors");
console.log(JSON.stringify({ failures }));
process.exit(0);
