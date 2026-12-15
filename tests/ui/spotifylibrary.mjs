// UI test "spotifylibrarygui" (Spotify library plan, phase 1): the Spotify account's saved
// albums, followed artists and playlists in Albums, Artists and Playlists, marked with the
// Spotify mark, and the source filter (All · Mine · Spotify) on each page, remembered. An
// artist you have and follow is one entry with both sources; its page shows your saved
// Spotify albums of theirs. Settings → Spotify shows what was read and Sync now.
import "./lib.mjs";

const jsend = (p, b, method = "POST") => nativeFetch(`${BASE}/api${p}`, { method, headers: { "content-type": "application/json", ...authHeaders }, body: JSON.stringify(b) });
await jsend("/spotify", { client_id: "testclient" }, "PUT");
{
  const r1 = await nativeFetch(`${BASE}/api/spotify/login?origin=${encodeURIComponent(BASE)}`, { redirect: "manual", headers: authHeaders });
  const r2 = await nativeFetch(r1.headers.get("location"), { redirect: "manual" });
  await nativeFetch(r2.headers.get("location"), { redirect: "manual" });
}
const until = async (cond, ms = 12000) => {
  for (let t = 0; t < ms; t += 100) { try { if (await cond()) return true; } catch { /* not yet */ } await sleep(100); }
  try { return !!(await cond()); } catch { return false; }
};
check("the Spotify library is read after the login", await until(async () => (await api("/spotify/saved")).albums.length === 3));
// a Spotify device (on the first speaker) to play the queue's Spotify tracks through
await jsend("/spotify/devices", [{ output: "null-1", name: "Hearth – Kitchen" }], "PUT");
check("a Spotify device, ready", await until(async () => (await api("/spotify")).devices[0]?.state === "ready"));
// the current zone: one without a Spotify device of its own (Play goes into its queue)
const zid = (await api("/zones")).find((z) => z.outputs.some((o) => o.id === "null-2")).id;
w.localStorage.setItem("hearth.zone", zid);
await import(`${WEB}/app.js`);
await sleep(1200);
const seg = () => [...$$(".src-filter button")].map((b) => b.textContent);
const pick = (v) => $(`.src-filter button[data-source="${v}"]`).click();
const titles = () => [...$$(".grid .card .t")].map((t) => t.textContent);

// ---- Albums
await go("#/albums"); await sleep(1000);
check("Albums: a source filter All · Mine · Spotify", JSON.stringify(seg()) === JSON.stringify(["All", "Mine", "Spotify"]), seg());
check("…all of them: yours and Spotify's saved albums", titles().includes("First Light") && titles().includes("OK Computer") && titles().includes("Live in Spotify"), titles());
check("…Spotify's marked on the cover (mark and name)", !!$('.card .src-badge.src-spotify svg.svc-mark'));
check("…a saved album has no Add to library button", !$$(".card").find((c) => /OK Computer/.test(text(c)))?.querySelector(".add-fab"));
pick("spotify"); await sleep(300);
check("Spotify: only Spotify's albums", titles().length === 3 && !titles().includes("First Light"), titles());
check("…the count follows", text($(".view-head .muted")) === "3", text($(".view-head .muted")));
pick("mine"); await sleep(300);
check("Mine: only your own", titles().includes("First Light") && !titles().includes("OK Computer"), titles());
await go("#/artists"); await sleep(600);
await go("#/albums"); await sleep(800);
check("…the choice is remembered", $('.src-filter button[data-source="mine"]').classList.contains("on") && !titles().includes("OK Computer"));
pick("all"); await sleep(200);

// ---- one album from two sources: shown once, your own copy first, switchable on its page
await nativeFetch("http://127.0.0.1:18600/spotify/control", { method: "POST", body: JSON.stringify({ library: { dup: true } }) });
const synced0 = (await api("/spotify/saved")).state.synced_at;
await jsend("/spotify/sync", {});
check("Spotify saves an album you have yourself (a remaster)", await until(async () => { const x = await api("/spotify/saved"); return x.state.synced_at > synced0 && x.albums.some((a) => a.id === "flr"); }));
await go("#/artists"); await sleep(300);
await go("#/albums"); await sleep(1000);
const fl = () => $$(".grid .card").filter((c) => /First Light/.test(text(c.querySelector(".t"))));
check("Albums: it shows once (your copy), marked as also on Spotify", fl().length === 1 && !fl()[0].querySelector(".src-badge") && !!fl()[0].querySelector(".alt-srcs .svc-mark"), fl().map((c) => text(c)));
pick("spotify"); await sleep(300);
check("…the Spotify filter shows its Spotify version", fl().length === 1 && !!fl()[0].querySelector(".src-badge.src-spotify"), titles());
pick("mine"); await sleep(300);
check("…the Mine filter your own copy", fl().length === 1 && !fl()[0].querySelector(".src-badge"), titles());
pick("all"); await sleep(200);
fl()[0].click(); await sleep(1200);
check("its page: Source Mine · Spotify, Mine chosen", /Source/.test(text($(".album-source"))) && $('.album-source button[data-source="mine"]')?.classList.contains("on") && !!$('.album-source button[data-source="spotify:flr"]'), text($(".album-source")));
$('.album-source button[data-source="spotify:flr"]').click(); await sleep(1300);
check("…switching opens the Spotify version, Spotify chosen there", w.location.hash === "#/album/spotify:flr" && $('.album-source button[data-source="spotify:flr"]')?.classList.contains("on"), w.location.hash);
await go("#/albums"); await sleep(1000);
check("…and the album's card now is the Spotify version (your copy marked as the other)", fl().length === 1 && !!fl()[0].querySelector(".src-badge.src-spotify") && !!fl()[0].querySelector(".alt-srcs"), fl().map((c) => c.outerHTML.slice(0, 200)));
fl()[0].querySelector(".t").click?.();
await go("#/album/spotify:flr"); await sleep(1200);
$('.album-source button[data-source="mine"]').click(); await sleep(1300);
check("…back to Mine", /^#\/album\/\d+$/.test(w.location.hash), w.location.hash);
await nativeFetch("http://127.0.0.1:18600/spotify/control", { method: "POST", body: JSON.stringify({ library: { dup: false } }) });
await jsend("/spotify/sync", {});
await until(async () => !(await api("/spotify/saved")).albums.some((a) => a.id === "flr"));

// ---- Artists
await go("#/artists"); await sleep(1000);
const names = () => [...$$(".artist-item")].map((a) => a.querySelector(".ellipsis").textContent);
check("Artists: the filter too", JSON.stringify(seg()) === JSON.stringify(["All", "Mine", "Spotify"]), seg());
check("…followed artists among yours", names().includes("Radiohead") && names().includes("Test Band"), names());
check("…an artist you have and follow is one entry, with the Spotify mark", names().filter((n) => n === "Test Band").length === 1 && /Spotify/.test(text($$(".artist-item").find((a) => /Test Band/.test(text(a))))), names());
pick("spotify"); await sleep(300);
check("Spotify: the followed ones (Test Band included)", names().includes("Test Band") && names().includes("Radiohead") && names().length === 3, names());
pick("mine"); await sleep(300);
check("Mine: yours only (Test Band included)", names().includes("Test Band") && !names().includes("Radiohead"), names());
pick("all"); await sleep(200);
$$(".artist-item").find((a) => /Test Band/.test(text(a))).click();
await sleep(1500);
check("the artist's page: an On Spotify section with your saved album of theirs", /On Spotify/.test(text($(".artist-spotify"))) && /Live in Spotify/.test(text($(".artist-spotify"))), text($(".artist-spotify")));
check("…and a link to all their releases", $(".artist-spotify a.btn")?.getAttribute("href") === "#/artist/spotify:tb");

// ---- Playlists
await go("#/playlists"); await sleep(1000);
const pls = () => [...$$(".pl-card .pl-name")].map((p) => p.textContent);
check("Playlists: Spotify's next to Hearth's, with the filter", pls().includes("Road Trip") && pls().includes("Chill") && pls().includes("Morning") && !!$(".src-filter"), pls());
check("…marked", !!$('.pl-card[data-source="spotify"] .src-pill.src-spotify'));
pick("spotify"); await sleep(300);
check("Spotify: only Spotify's playlists, no favourites", pls().length === 4 && pls()[0] === "Liked Songs" && !/Favourite tracks/.test(text($(".view"))), pls());
pick("mine"); await sleep(300);
check("Mine: no Spotify playlists", !pls().includes("Road Trip"), pls());
pick("all"); await sleep(200);

// ---- Liked Songs (phase 5)
await go("#/playlists"); await sleep(900);
check("Playlists: Liked Songs as a Spotify playlist", /Liked Songs/.test(text($(".pl-card.sp-liked"))) && /2 tracks/.test(text($(".pl-card.sp-liked"))), text($(".pl-card.sp-liked")));
await go("#/spotify/liked"); await sleep(900);
check("…its page lists them with Play, Play next, Add to queue", [...$$(".sp-track .title")].map((t) => t.firstChild.textContent).join(",") === "Short Two,Short Three" && !!$('[data-action="sp-play"]') && !!$('[data-action="sp-next"]') && !!$('[data-action="sp-append"]'), text($(".view")).slice(0, 300));

// ---- playing into Hearth's queue (phases 2–3)
await go("#/album/spotify:shorts"); await sleep(1200);
check("a Spotify album page: Play, Play next, Add to queue", !!$('[data-action="sp-play"]') && !!$('[data-action="sp-next"]') && !!$('[data-action="sp-append"]'));
check("…and on each track", $$('[data-action="sp-track-next"]').length === 3 && $$('[data-action="sp-track-append"]').length === 3);
// rows like a library album's: heart, Add to playlist, details, select
const spRow = (title) => $$("tr[data-sp]").find((tr) => text(tr.querySelector(".title")).startsWith(title));
const r2 = spRow("Short Two");
check("…each track row has the heart, Add to playlist, details and a check box", r2 && r2.querySelector(".fav-btn") && r2.querySelector('[title="Add to playlist"]') && r2.querySelector('[title="Track details"]') && r2.querySelector(".sel-box"));
r2.querySelector('[title="Track details"]').click(); await sleep(400);
check("…details: title, artist, album, length", /Short Two/.test(text($(".sp-detail"))) && /Short Player/.test(text($(".sp-detail"))) && /Short Pieces/.test(text($(".sp-detail"))) && /0:04/.test(text($(".sp-detail"))), text($(".sp-detail")));
$(".modal-backdrop").click(); await sleep(200);
r2.querySelector(".fav-btn").click();
check("…the heart makes it a favourite (in Hearth)", await until(async () => (await api("/favorites")).spotify.some((t) => t.uri === "spotify:track:s2")));
spRow("Short One").querySelector(".sel-box").click();
spRow("Short Three").querySelector(".sel-box").click();
await sleep(200);
check("selecting two Spotify tracks: the selection bar", /2 selected/.test(text($("#selbar"))) && ![...$$("#selbar button")].some((b) => /Edit/.test(text(b))), text($("#selbar")));
[...$$("#selbar button")].find((b) => b.title === "Add to queue").click();
check("…Add to queue puts both in", await until(async () => (await api(`/zones/${zid}`)).queue.map((q) => q.title).join(",") === "Short One,Short Three"));
$("#selbar .icon-btn").click();
await jsend(`/zones/${zid}/control`, { action: "stop" });
$('[data-action="sp-play"]').click();
check("Play: the album's tracks go into Hearth's queue", await until(async () => (await api(`/zones/${zid}`)).queue.map((q) => q.title).join(",") === "Short One,Short Two,Short Three"));
check("…the playing track is marked on the album page, like a library track", await until(() => spRow("Short One")?.classList.contains("playing") && !spRow("Short Three")?.classList.contains("playing")), $$("tr[data-sp]").map((tr) => tr.className).join(" | "));
await go("#/queue"); await sleep(900);
check("the queue shows them with the Spotify mark", $$(".queue-page li .src-pill.src-spotify").length === 3, text($(".queue-page")).slice(0, 200));
await jsend(`/zones/${zid}/control`, { action: "stop" });

// ---- the favourites and a Hearth playlist with Spotify tracks
await go("#/playlists"); await sleep(1000);
check("Playlists: a Spotify favourite among the favourite tracks", !!$("tr[data-sp='spotify:track:s2']"), text($(".view")).slice(0, 300));
const pl = await (await jsend("/playlists", { name: "With Spotify" })).json();
await jsend(`/playlists/${pl.id}/tracks`, { spotify_items: [{ uri: "spotify:track:s3", title: "Short Three", artist: "Short Player", album: "Short Pieces", cover: null, duration_ms: 4000 }] });
await go(`#/playlist/${pl.id}`); await sleep(1000);
check("a Hearth playlist shows its Spotify track as a Spotify row (heart, remove)", !!$("tr[data-sp='spotify:track:s3'] .fav-btn") && !!$("tr[data-sp='spotify:track:s3'] [title='Remove from playlist']"), text($(".view")).slice(0, 300));

// ---- search (phase 5): your Spotify library first, and the source filter
await go("#/search/short"); await sleep(1500);
check("search: what of your Spotify library matches", /In your Spotify library/.test(text($(".sp-saved-results"))) && /Short Two/.test(text($(".sp-saved-results"))), text($(".view")).slice(0, 300));
check("…with the source filter", JSON.stringify(seg()) === JSON.stringify(["All", "Mine", "Spotify"]), seg());
pick("mine"); await sleep(200);
check("Mine: Spotify's results hidden", $('.src-box[data-source="spotify"]').hidden && !$('.src-box[data-source="mine"]').hidden);
pick("spotify"); await sleep(200);
check("Spotify: only Spotify's", !$('.src-box[data-source="spotify"]').hidden && $('.src-box[data-source="mine"]').hidden);
pick("all"); await sleep(200);

// ---- Settings → Spotify
await go("#/settings/streaming"); await sleep(1500);
check("Settings: what Hearth read from Spotify", await until(() => /3 saved albums · 3 followed artists · 3 playlists · 2 Liked Songs/.test(text($(".sp-sync")))), text($(".sp-sync")));
check("…with Sync now", !!$('[data-action="spotify-sync"]'));

check("no JS errors", errors.length === 0, errors.join(" | "));
console.log(JSON.stringify({ failures }));
process.exit(0);
