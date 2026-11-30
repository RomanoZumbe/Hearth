// UI test "client" (run via tests/run.sh).
import "./lib.mjs";

// Setup: First Light playing (repeat all) on Virtual Output 1, selected in the client.
const post = (p, b) => nativeFetch(`${BASE}/api${p}`, { method: "POST", headers: { "content-type": "application/json", ...authHeaders }, body: JSON.stringify(b) });
const z0 = (await api("/zones")).find((z) => z.name === "Virtual Output 1");
const fl = (await api("/albums?q=First"))[0];
await post(`/zones/${z0.id}/queue`, { album_id: fl.id, mode: "replace" });
await post(`/zones/${z0.id}/control`, { action: "repeat", mode: "all" });
w.localStorage.setItem("hearth.zone", z0.id);
await sleep(500);
await import(fileUrl(`${WEB}/app.js`));
await sleep(800);

// Player bar reflects the playing zone from the WebSocket snapshot.
check("websocket connected", $("#conn").dataset.state === "open", text($("#conn")));
check("player shows zone", text($(".zone-btn")).includes("Virtual Output"), text($(".zone-btn")));
check("player shows track", /Tone \d/.test(text($(".np-t"))), text($(".np-t")));
check("format badge", text($(".fmt")).includes("kHz"), text($(".fmt")));
check("library stats", /albums/.test(text($("#lib-stats"))), text($("#lib-stats")));

// Albums
check("albums grid", $$(".grid .card").length >= 3, `${$$(".grid .card").length} cards`);
check("album titles", text($(".grid")).includes("First Light"));

// Album page
const first = await api("/albums?q=First");
await go(`#/album/${first[0].id}`);
check("album header", text($(".album-meta h1")) === "First Light", text($(".album-meta h1")));
check("album facts", /3 tracks/.test(text($(".facts"))), text($(".facts")));
check("track rows", $$("tr[data-track]").length === 3);
check("playing track highlighted", $$("tr.playing").length === 1);

// Click the third track: zone queue replaced, starting at index 2.
const zoneId = w.localStorage.getItem("hearth.zone") || (await api("/zones")).find((z) => z.state === "playing")?.id;
$$("tr[data-track]")[2].dispatchEvent(new w.MouseEvent("click", { bubbles: true }));
await sleep(500);
let z = await api(`/zones/${zoneId}`);
check("click track plays it", z.index === 2 && z.state === "playing", `index=${z.index} state=${z.state}`);
check("player follows", text($(".np-t")) === "Tone 3", text($(".np-t")));

// Transport
$(".transport .play").dispatchEvent(new w.MouseEvent("click", { bubbles: true }));
await sleep(400);
z = await api(`/zones/${zoneId}`);
check("pause button", z.state === "paused", z.state);
check("play icon shown when paused", $(".transport .play use").getAttribute("href") === "#i-play");
$(".transport .play").dispatchEvent(new w.MouseEvent("click", { bubbles: true }));
await sleep(400);
check("resume", (await api(`/zones/${zoneId}`)).state === "playing");

// Artists
await go("#/artists");
check("artists list", $$(".artist-item").length >= 3, `${$$(".artist-item").length}`);
check("letter headers", $$(".letter").length >= 2);
$$(".artist-item")[0].click();
await sleep(400);
check("artist page", w.location.hash.startsWith("#/artist/") && $$(".grid .card").length >= 1, w.location.hash);

// Search
await go("#/search/tone");
check("search tracks", $$("tr[data-track]").length >= 3, `${$$("tr[data-track]").length}`);
check("search albums", text($(".view")).includes("First Light"));
await go("#/search/zzzznomatch");
check("search empty", text($(".view")).includes("No matches"));

// Queue
await go("#/queue");
check("queue list", $$(".queue-list li").length === 3, `${$$(".queue-list li").length}`);
check("queue current", $$(".queue-list li.current").length === 1);
$$(".queue-list li")[0].click();
await sleep(500);
check("queue jump", (await api(`/zones/${zoneId}`)).index === 0);
await sleep(200);
check("queue re-rendered", text($(".queue-list li.current .qt")) === "Tone 1", text($(".queue-list li.current .qt")));

// Zones: grouped zone shows 2 outputs, split one off via the unlink button.
{
  const zsInit = await api("/zones");
  const v2 = zsInit.find((x) => x.name === "Virtual Output 2"), v3 = zsInit.find((x) => x.name === "Virtual Output 3");
  await nativeFetch(`${BASE}/api/zones/${v2.id}/group`, { method: "POST", headers: { "content-type": "application/json", ...authHeaders }, body: JSON.stringify({ zones: [v3.id] }) });
  await sleep(600);
}
await go("#/zones");
const cards = $$(".zone-card");
check("zone cards", cards.length >= 2, `${cards.length}`);
const grouped = cards.find((c) => c.querySelectorAll(".out-row").length === 2);
check("grouped zone shows 2 outputs", !!grouped);
if (grouped) {
  grouped.querySelector('.out-row button[title="Remove from group"]').click();
  await sleep(600);
  const zs = await api("/zones");
  check("split via UI", zs.length === 3 && zs.every((x) => x.outputs.length === 1), zs.map((x) => x.outputs.length).join(","));
  check("zones view updated", $$(".zone-card").length === 3, `${$$(".zone-card").length}`);
}

// Group button on a zone card opens the zone panel's group view → group two zones.
const groupBtn = [...$$(".zone-card")[0].querySelectorAll(".zone-actions button")].find((b) => b.textContent.includes("Group"));
groupBtn.click();
await sleep(150);
const joinBoxes = $$(".zone-panel label.pi").filter((l) => l.querySelector(".zone-icon")).map((l) => l.querySelector("input"));
check("group view lists other zones", joinBoxes.length === 2, `${joinBoxes.length} choices`);
joinBoxes[0].click();
[...$$(".zone-panel button")].find((b) => b.textContent === "Apply").click();
await sleep(700);
check("grouped via UI", (await api("/zones")).some((x) => x.outputs.length === 2));
w.document.querySelector(".backdrop")?.click(); await sleep(50);

// Volume slider in the player sets every output in the zone.
const vol = $(".vol input");
vol.value = 37;
vol.dispatchEvent(new w.Event("input", { bubbles: true }));
await sleep(400);
z = (await api("/zones")).find((x) => x.id === w.localStorage.getItem("hearth.zone")) || (await api(`/zones/${zoneId}`));
check("zone volume", z.outputs.every((o) => o.volume === 37), z.outputs.map((o) => o.volume).join(","));

// Position interpolation advances while playing.
const p1 = text($(".seek span"));
await sleep(1300);
const p2 = text($(".seek span"));
check("position ticks", p1 !== p2, `${p1} → ${p2}`);

check("no runtime errors", errors.length === 0, errors.join(" | "));
console.log(failures ? `\n${failures} FAILED` : "\nALL PASSED");
process.exit(failures ? 1 : 0);
