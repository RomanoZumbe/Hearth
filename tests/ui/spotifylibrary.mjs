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
check("Spotify: only Spotify's playlists, no favourites", pls().length === 3 && !/Favourite tracks/.test(text($(".view"))), pls());
pick("mine"); await sleep(300);
check("Mine: no Spotify playlists", !pls().includes("Road Trip"), pls());
pick("all"); await sleep(200);

// ---- Settings → Spotify
await go("#/settings/streaming"); await sleep(1500);
check("Settings: what Hearth read from Spotify", await until(() => /3 saved albums · 3 followed artists · 3 playlists/.test(text($(".sp-sync")))), text($(".sp-sync")));
check("…with Sync now", !!$('[data-action="spotify-sync"]'));

check("no JS errors", errors.length === 0, errors.join(" | "));
console.log(JSON.stringify({ failures }));
process.exit(0);
