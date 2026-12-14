// UI test "spotifyplaygui" (Spotify Connect plan, phases 4 and 5): a zone playing one of
// Hearth's Spotify devices, in the player bar and the queue, controlled from Hearth; "Your
// Spotify" (playlists, saved albums), playing a playlist and "Move here". The fake browser
// (tests/run.sh spotify_server) plays like the SDK; what "the Spotify app" does goes into its
// control file; the fake Web API logs player requests. Virtual outputs only.
import "./lib.mjs";
import { appendFileSync, readFileSync } from "node:fs";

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
await jsend("/spotify/devices", [{ output: "null-1", name: "Hearth – Kitchen" }], "PUT");
check("a Spotify device, ready", await until(async () => (await api("/spotify")).devices[0]?.state === "ready"));
const dev = (await api("/spotify")).devices[0];
const appDo = (o) => appendFileSync(`${process.env.SINKS}/app-${dev.id}.jsonl`, JSON.stringify(o) + "\n");
const puts = () => JSON.parse(readFileSync(process.env.APILOG, "utf8")).filter((c) => c.method === "PUT");
const zoneOf = async () => (await api("/zones")).find((z) => z.outputs.some((o) => o.id === "null-1"));

const z0 = await zoneOf();
w.localStorage.setItem("hearth.zone", z0.id);
await import(fileUrl(`${WEB}/app.js`));
await sleep(1200);
appDo({ do: "play" });
check("Spotify starts in the app: the zone plays the device", await until(async () => (await zoneOf()).spotify?.playing === true));
await go("#/albums"); await sleep(800);
check("the player bar: the track, with a Spotify pill instead of LIVE", await until(() => text($("#player .np-t")) === "New Born" && /Spotify/.test(text($("#player .np-s"))) && !/LIVE/.test(text($("#player .np-s")))), `${text($("#player .np-t"))} | ${text($("#player .np-s"))}`);
check("…shuffle and repeat usable (Spotify's), seeking too", !$("#player .p-shuffle").disabled && !$("#player .p-repeat").disabled && !$("#player input[aria-label=Seek]").disabled);
await go("#/queue"); await sleep(800);
check("the queue: Spotify's upcoming tracks, read-only", await until(() => /Bliss/.test(text($(".sp-queue"))) && /Space Dementia/.test(text($(".sp-queue"))) && !$(".sp-queue .icon-btn")), text($(".view")).slice(0, 200));
$("#player button[title=Next]").click();
check("Hearth's next button: Spotify skips", await until(() => text($("#player .np-t")) === "Bliss"), text($("#player .np-t")));

// ---- Your Spotify
await go("#/playlists"); await sleep(900);
check("the playlists page links to Your Spotify", !!$('[data-action="your-spotify"]'));
await go("#/spotify"); await sleep(1200);
check("Your Spotify: the account's playlists and saved albums", /Road Trip/.test(text($(".view"))) && /Origin of Symmetry/.test(text($(".view"))), text($(".view")).slice(0, 300));
const before = puts().length;
$('[data-action="sp-move-here"]').click();
check("Move here: Spotify's Web API moves playback to this zone's device", await until(() => puts().slice(before).some((p) => p.path === "/spotify/v1/me/player" && p.body.device_ids[0] === `fake-${dev.id}`)));
await go("#/spotify/playlist/p1"); await sleep(1200);
check("a playlist: its tracks", /New Born/.test(text($(".view"))) && /Bliss/.test(text($(".view"))));
$$('[data-action="sp-play-from"]')[1].click();
// Spotify library plan: Play goes into Hearth's queue; the device plays the queue's track
check("…played from the second track: Hearth's queue gets the playlist", await until(async () => { const z = await zoneOf(); return z.queue.map((q) => q.title).join(",") === "New Born,Bliss" && z.index === 1; }));
check("…and the zone's device plays that track", await until(() => puts().some((p) => p.path.startsWith(`/spotify/v1/me/player/play?device_id=fake-${dev.id}`) && p.body.uris?.[0] === "spotify:track:t2")));
await jsend(`/zones/${(await zoneOf()).id}/control`, { action: "stop" });

check("no JS errors", errors.length === 0, errors.join(" | "));
console.log(JSON.stringify({ failures }));
process.exit(0);
