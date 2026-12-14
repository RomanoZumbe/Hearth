// UI test "services" (run via tests/run.sh).
import "./lib.mjs";

// Setup: TIDAL configured against the fake services (client credentials), Spotify logged in
// with an account (the PKCE round trip through the fake accounts page), one TIDAL album linked.
const jpost = (p, b, method = "POST") => nativeFetch(`${BASE}/api${p}`, { method, headers: { "content-type": "application/json", ...authHeaders }, body: JSON.stringify(b) });
await jpost("/services/tidal", { client_id: "tidal-client", client_secret: "s3cret", country: "DE" });
await jpost("/spotify", { client_id: "testclient" }, "PUT");
{
  const r1 = await nativeFetch(`${BASE}/api/spotify/login?origin=${encodeURIComponent(BASE)}`, { redirect: "manual", headers: authHeaders });
  const r2 = await nativeFetch(r1.headers.get("location"), { redirect: "manual" });
  await nativeFetch(r2.headers.get("location"), { redirect: "manual" });
}
await jpost("/library/linked/albums", { service: "tidal", id: "100" });
await jpost("/library/linked/artists", { service: "spotify", id: "m" });
const station = (await api("/radio/search?q=Hearth"))[0];
await jpost("/radio/stations", station);
const zonesNow = await (await nativeFetch(BASE + "/api/zones")).json();
const ZN = zonesNow.find((z) => z.outputs.length === 1 && z.outputs[0].id === "null-1").id;
const ZA = zonesNow.find((z) => z.outputs.length === 1 && z.outputs[0].id === "upnp:RINCON_FAKEA01400").id;
w.localStorage.setItem("hearth.zone", ZN);
w.confirm = () => true;
const toastText = () => text(w.document.querySelector("#toast"));

await import(fileUrl(`${WEB}/app.js`));
await sleep(1200);

const safeZone = () => ["Fake Living", "Virtual Output 1"].includes(text($(".zone-btn .zn")));
// ---- settings
await go("#/settings/streaming"); await sleep(800);
const cards = $$(".service-card");
check("service cards", cards.length === 2 && cards.every((c) => text(c).includes("connected")), cards.map(text).map((t) => t.slice(0, 30)).join(" | "));
check("secret never shown", !text($("#services")).includes("s3cret") && cards[0].querySelector('input[type=password]').placeholder.includes("unchanged"));
await sleep(400);
const spCard = $("#spotify-settings");
check("Spotify card: logged in as the account, Premium, no client secret field", /Logged in as Test Listener · Premium/.test(text(spCard)) && !spCard.querySelector('input[type=password]') && spCard.querySelector('input[aria-label="Spotify client ID"]').value === "testclient", text(spCard).slice(0, 200));
check("…the Redirect URI to register in the Spotify app", text(spCard.querySelector(".sp-redirect")) === `${BASE}/api/spotify/callback` && !spCard.querySelector(".sp-insecure"), text(spCard.querySelector(".sp-redirect")));
// ---- search with streaming + radio sections
w.location.hash = "#/search/abraxas"; await sleep(1500);
const sections = $$(".section-title").map(text);
check("TIDAL + Spotify + radio sections", sections.includes("TIDAL") && sections.includes("Spotify") && sections.includes("Radio stations"), sections.join(","));
const tidalCard = $$(".card").find((c) => text(c).includes("Abraxas") && c.querySelector(".src-badge"));
check("TIDAL album card with badge", !!tidalCard && text(tidalCard.querySelector(".src-badge")) === "TIDAL");
check("streaming cover from URL", tidalCard?.querySelector("img")?.getAttribute("src") === "https://img.example/abraxas-640.jpg");
// ---- albums grid includes linked album
await go("#/albums"); await sleep(600);
const linkedCard = $$(".card").find((c) => text(c).includes("Abraxas"));
check("linked album in Albums", !!linkedCard && !!linkedCard.querySelector(".src-badge") && linkedCard.querySelector(".add-fab.on"));
// ---- streaming album page
linkedCard.click(); await sleep(800);
check("streaming album route", w.location.hash === "#/album/tidal:100", w.location.hash);
check("album page header", text($(".album-meta h1")) === "Abraxas" && text($(".album-meta")).includes("streams from TIDAL"));
check("track rows", $$(".tracks tbody tr").length === 2);
check("non-Sonos zone hint", text($(".album-meta")).includes("can't play it"));
[...$$(".album-meta button")].find((b) => text(b) === "Play").click(); await sleep(300);
check("play refused on non-Sonos zone", toastText().includes("Pick a Sonos zone"), toastText());
const linkBtn = [...$$(".album-meta button")].find((b) => text(b).includes("library"));
check("shows in library", text(linkBtn) === "In your library");
linkBtn.click(); await sleep(600);
check("remove from library", text(linkBtn) === "Add to library" && !(await api("/library/linked")).albums.length);
linkBtn.click(); await sleep(600);
check("add back", text(linkBtn) === "In your library" && (await api("/library/linked")).albums.length === 1);
// ---- play on the fake Sonos zone
await pickZone("Fake Living");
w.location.hash = "#/albums"; await sleep(300); w.location.hash = "#/album/tidal:100"; await sleep(800);
check("fake Sonos zone selected", text($(".zone-btn .zn")) === "Fake Living", text($(".zone-btn .zn")));
if (!safeZone()) { console.log("ABORT: unexpected zone"); process.exit(2); }
$$(".tracks tbody tr")[1].click(); await sleep(3500);
let za = await api(`/zones/${ZA}`);
check("TIDAL plays via Sonos", za.external === "TIDAL via Sonos" && za.state === "playing", `${za.external} ${za.state}`);
check("player bar shows source", text($(".fmt")) === "TIDAL via Sonos" && text($(".np-t")).length > 0, text($(".fmt")));
// ---- listening phase 6: the speaker's own report of the track; plays of kind "stream"
za = await api(`/zones/${ZA}`);
check("Now Playing shows what the speaker says it plays (title, artist, album, cover)", za.now_playing?.title === "Speaker Track 2" && za.now_playing.artist === "Speaker Artist" && za.now_playing.album === "Speaker Album"
  && za.now_playing.art_url === "http://127.0.0.1:18501/getaa?s=1&u=x", JSON.stringify(za.now_playing));
check("…in the player bar too", text($(".np-t")).includes("Speaker Track 2"), text($(".np-t")));
let sp = await api("/plays?kind=stream");
check("a stream play is recorded with the speaker's details", sp.length === 1 && sp[0].title === "Speaker Track 2" && sp[0].artist === "Speaker Artist" && sp[0].album === "Speaker Album" && sp[0].source === "tidal" && sp[0].kind === "stream"
  && JSON.stringify(sp[0].outputs).includes("RINCON_FAKEA01400") && !sp[0].ended, JSON.stringify(sp));
await control2("next"); await sleep(3500);
sp = await api("/plays?kind=stream");
check("the next track on the speaker: a new play; the one before closed and counted", sp.length === 2 && sp[0].title === "Speaker Track 3" && sp[1].title === "Speaker Track 2" && sp[1].ended && sp[1].counted, JSON.stringify(sp.map((p) => [p.title, p.ended, p.counted, p.played_ms])));
check("…shown in the History list", (await (async () => { await go("#/history/played"); await sleep(800); return text($(".plays")); })()).includes("Speaker Track 3"));
await go("#/album/tidal:100"); await sleep(600);
// ---- artists
await go("#/artists"); await sleep(600);
const muse = $$(".artist-item").find((a) => text(a).includes("Muse") && text(a).includes("Spotify"));
check("linked Spotify artist listed", !!muse);
muse.click(); await sleep(900);
check("streaming artist page", text($(".artist-hero h1")) === "Muse" && $$(".grid .card").length === 1, w.location.hash);
// ---- a Spotify album: plays through Hearth's Spotify devices, not Sonos
await go("#/album/spotify:abc"); await sleep(900);
check("Spotify album page: the hint says it plays in Hearth's queue through a Spotify device", text($(".album-meta")).includes("Hearth's queue") && text($(".album-meta")).includes("Spotify device") && !text($(".album-meta")).includes("Sonos"), text($(".album-meta")));
[...$$(".album-meta button")].find((b) => text(b) === "Play").click();
// (the zone's notice can come before or after the "Playing in" toast: watch every toast)
let sawToast = "";
for (let t = 0; t < 80 && !sawToast.includes("no Spotify device"); t++) { await sleep(50); const now = toastText(); if (!sawToast.endsWith(now)) sawToast += ` | ${now}`; }
check("…Play without any Spotify device says how to add one", sawToast.includes("no Spotify device") && sawToast.includes("Settings → Streaming and radio → Spotify"), sawToast);
// ---- radio
await control2("stop");
await pickZone("Virtual Output 1");
await go("#/radio"); await sleep(1200);
check("radio favourites", text($(".view")).includes("Favourites") && text($(".view")).includes("Hearth Test FM"));
if (!safeZone()) { console.log("ABORT: unexpected zone"); process.exit(2); }
$(".station-list li").click(); await sleep(3500);
const zn = await api(`/zones/${ZN}`);
check("radio playing on virtual output", zn.state === "playing" && zn.now_playing?.source === "radio", `${zn.state}`);
await sleep(500);
check("player bar LIVE + title", text($(".np-s")).includes("LIVE") && text($(".np-s")).includes("Test Artist - Song"), text($(".np-s")));
check("seek disabled for live", $(".seek input").disabled === true && text($(".seek span:last-child")) === "LIVE");
await nativeFetch(`${BASE}/api/zones/${ZN}/control`, { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ action: "stop" }) });

check("no runtime errors", errors.length === 0, errors.join(" | "));
console.log(failures ? `\n${failures} FAILED` : "\nALL PASSED");
process.exit(failures ? 1 : 0);
