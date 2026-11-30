// UI test "details" (run via tests/run.sh).
import "./lib.mjs";

let drawCalls = 0;
const ctxStub = new Proxy({}, { get(t, k) {
  if (k in t) return t[k];
  if (k === "createLinearGradient") return () => ({ addColorStop() {} });
  if (k === "measureText") return (s) => ({ width: String(s).length * 6 });
  if (k === "getImageData") return () => ({ data: new Uint8ClampedArray(24 * 24 * 4) });
  return () => { drawCalls++; };
}, set(t, k, v) { t[k] = v; return true; } });
w.HTMLCanvasElement.prototype.getContext = () => ctxStub;
w.navigator.clipboard = { writeText: async () => {} };
const waitFor = async (fn, ms = 60000) => { const end = Date.now() + ms; while (Date.now() < end) { const v = fn(); if (v) return v; await sleep(250); } return null; };
const albums = await api("/albums"); const alb = (Array.isArray(albums) ? albums : albums.albums)[0];
const zone = (await api("/zones"))[0];
w.localStorage.setItem("hearth.zone", zone.id);
await import(fileUrl(`${WEB}/app.js`));
await sleep(1200);
const modalEl = () => $(".modal-root .modal");

// album page → cover opens the floating album view
await go(`#/album/${alb.id}`); await sleep(600);
$(".album-head .art.clickable").click(); await sleep(800);
check("album detail opens from cover", !!$(".modal.album-detail"));
const mt = () => text(modalEl());
check("folder path shown", mt().includes("/info/oos"), mt().slice(0, 200));
check("audio metrics", /FLAC/.test(mt()) && /16-bit/.test(mt()) && /44\.1 kHz/.test(mt()) && /-7\.50 dB/.test(mt()), mt().slice(0, 400));
check("copy button", !!$(".modal .copyable button"));
const about = await waitFor(() => $(".modal .wiki p") && text($(".modal .wiki p")));
check("album info from Wikipedia", about && /Muse/.test(about), about && about.slice(0, 80));
check("album genres + MusicBrainz link", $$(".modal .chip").length > 0 && $$(".modal a.ext").some((a) => text(a) === "MusicBrainz"));
$(".modal .detail-art").click();
check("cover enlarges on click", $(".modal .detail-art").classList.contains("zoom"));
w.document.dispatchEvent(new w.KeyboardEvent("keydown", { key: "Escape", bubbles: true })); await sleep(100);
check("Esc closes", !modalEl());

// track info icon
$('tr[data-track] button[title="Track details"]').click(); await sleep(800);
check("track detail opens from icon", !!$(".modal.track-detail"));
check("track tags + path", text($(".modal .tag-table")).includes("Album title") && mt().includes("01.flac"), [!!$(".modal .tag-table"), text($(".modal .tag-table")).slice(0, 120)]);
$(".modal-backdrop").click(); await sleep(100);
check("click outside closes", !modalEl());

// artist: image → enlarged + tabs
await go(`#/artist/${alb.artist_id}`); await sleep(600);
$(".artist-hero .art.clickable").click(); await sleep(300);
check("artist detail with tabs", !!$(".modal.artist-detail") && $$(".modal .modal-tabs a").map(text).join(",") === "Info,News");
const members = await waitFor(() => $(".modal .members") && text($(".modal .members")));
check("info tab: members", members && members.includes("Matt Bellamy"), members && members.slice(0, 80));
check("info tab: summary", !!$(".modal .wiki p"));
$$(".modal .modal-tabs a")[1].click();
const news = await waitFor(() => $$(".modal .news li").length > 3 && $$(".modal .news li"));
check("news tab: releases and headlines", news && text(modalEl()).includes("Latest releases") && text(modalEl()).includes("In the news"), news && news.length);
check("news links open externally", $$(".modal .news a").every((a) => a.target === "_blank" && a.rel.includes("noopener")));
const closeBtn = $(".modal-x"); closeBtn.click(); await sleep(100);

// now playing
await nativeFetch(`${BASE}/api/zones/${zone.id}/queue`, { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ album_id: alb.id, mode: "replace" }) });
await sleep(1200);
$(".player .np-t").click(); await sleep(800);
check("player title opens now playing", location.hash === "#/now" && !!$(".np-view"));
check("now playing shows track + zone", text($(".np-title")) === "Track 1" && text($(".np-zone")).includes(zone.name), text($(".np-title")));
check("cover + background", !!$(".np-cover") && /albums\/\d+\/art|artists\/\d+\/image/.test($(".np-bg").style.backgroundImage), $(".np-bg").style.backgroundImage);
await sleep(2500);
check("spectrum drawn", drawCalls > 200, drawCalls);
check("progress moves", parseFloat($(".np-progress-fill").style.width) > 0, $(".np-progress-fill").style.width);
$(".np-cover").click(); await sleep(600);
check("cover opens album detail", !!$(".modal.album-detail"));
$(".modal-x").click(); await sleep(100);
$('.np-controls button[title="Next"]').click();
await waitFor(() => text($(".np-title")) === "Track 2", 6000);
check("next track updates the view", text($(".np-title")) === "Track 2", text($(".np-title")));
await go("#/queue"); await sleep(400);
check("queue item info icon", !!$(".queue-list .q-info"));
await nativeFetch(`${BASE}/api/zones/${zone.id}/control`, { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ action: "stop" }) });
console.log(errors.length ? "ERRORS:\n" + errors.join("\n") : "no JS errors");
console.log(JSON.stringify({ failures }));
process.exit(0);
