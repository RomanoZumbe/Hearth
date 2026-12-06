// UI test "draftsgui" (ripping and recording plan, phase 1): the Review page. Drafts of
// generated tones come from the test-only route. The nav link with its count; the list; a
// draft's editor: album fields and tracks saved as they change, a track left out, Fill from
// MusicBrainz (fake), the cover window searching for the draft; Import (into the music folder),
// an existing folder (asked: new folder), Discard; Settings → Recording and ripping; hidden from listeners.
import "./lib.mjs";
import { existsSync, readdirSync } from "node:fs";

const MUSIC = process.env.DRAFTS_MUSIC;
const call = async (path, { method = "GET", body, cookie } = {}) => {
  const r = await nativeFetch(`${BASE}/api${path}`, { method, headers: { "content-type": "application/json", ...(cookie ? { cookie } : {}) }, body: body ? JSON.stringify(body) : undefined });
  const t = await r.text();
  return { status: r.status, json: t ? JSON.parse(t) : null, cookie: (r.headers.getSetCookie?.() || []).map((c) => c.split(";")[0]).find((c) => c.startsWith("hearth_session=")) };
};
const until = async (cond, ms = 5000) => { for (let t = 0; t < ms; t += 50) { if (await cond()) return true; await sleep(50); } return !!(await cond()); };
const hidden = (el) => !el || w.getComputedStyle(el).display === "none";
const change = (el, v) => { el.value = v; el.dispatchEvent(new w.Event("change", { bubbles: true })); };
w.HTMLMediaElement.prototype.play = function () { this.dispatchEvent(new w.Event("play")); return Promise.resolve(); };
w.HTMLMediaElement.prototype.pause = function () { this.dispatchEvent(new w.Event("pause")); };

const mk = async (body) => (await call("/drafts/test", { method: "POST", body })).json;
const a = await mk({ source: "Turntable, test", tracks: [{ seconds: 1 }, { seconds: 1 }, { seconds: 1, incomplete: true }] });
await mk({ album: "Second", album_artist: "Other Band", tracks: [{ title: "Only", seconds: 1 }] });

await import(fileUrl(`${WEB}/app.js`));
await sleep(900);
const nav = () => $('#nav a[data-route="review"]');
check("the nav: Review, with the count waiting", !hidden(nav()) && await until(() => text(nav().querySelector(".nav-badge")) === "2"), text(nav()?.querySelector(".nav-badge")));
await go("#/review"); await sleep(600);
const cards = () => $$(".rv-card");
check("the list: two drafts, untitled first named by kind, with source, tracks and length", cards().length === 2 && cards().some((c) => /Untitled/.test(text(c)) && /Turntable, test/.test(text(c)) && /3 tracks · 0:03/.test(text(c))) && cards().some((c) => /Second/.test(text(c)) && /Other Band/.test(text(c))));

// ---- the editor
await go(`#/review/${a.id}`); await sleep(700);
const field = (k) => $(`.rv-fields input[data-field="${k}"]`);
const draft = async () => (await call(`/drafts/${a.id}`)).json;
check("the editor: album fields, three tracks, the incomplete one marked, where it goes", !!field("album") && $$(".rv-tracks tbody tr").length === 3 && /incomplete/.test(text($$(".rv-tracks tbody tr")[2])) && /Goes to/.test(text($(".rv-target"))));
change(field("album"), "Tones LP"); change(field("album_artist"), "Tone Band"); change(field("year"), "2020");
check("album fields are saved as they change", await until(async () => { const d = await draft(); return d.album === "Tones LP" && d.album_artist === "Tone Band" && d.year === 2020; }));
check("…the target follows: Tone Band/Tones LP/", await until(() => /Tone Band\/Tones LP\//.test(text($(".rv-target")))), text($(".rv-target")));
const row = (i) => $$(".rv-tracks tbody tr")[i];
change(row(0).querySelector('input[data-field="title"]'), "Opening");
const keep = row(2).querySelector('input[data-field="keep"]');
keep.checked = false; keep.dispatchEvent(new w.Event("change", { bubbles: true }));
check("a track's title is saved; a track left out is dimmed and not kept", await until(async () => { const d = await draft(); return d.tracks[0].title === "Opening" && !d.tracks[2].keep; }) && await until(() => row(2).classList.contains("off")));
check("…2 of 3 tracks", /2 of 3 tracks/.test(text($(".section-title"))), text($(".section-title")));
row(0).querySelector(".rv-play").click(); await sleep(100);
check("listening: the track's audio, the button shows pause", /\/api\/drafts\/\d+\/tracks\/\d+\/audio$/.test($(".rv-audio").src) && !!row(0).querySelector('.rv-play use[href="#i-pause"]'));

// ---- MusicBrainz
$(".rv-mb").open = true;
$(".rv-mb .cv-search button").click();
check("Fill from MusicBrainz: releases found", await until(() => $$(".rv-mb .me-mb-rel").length === 2));
$('.rv-mb .me-mb-rel[data-release="rel-1"]').click();
check("…picking one fills the album and the track names", await until(async () => { const d = await draft(); return d.album === "First Light (Deluxe)" && d.tracks.map((t) => t.title).join() === "Sunrise,Midday,Sunset"; })
  && await until(() => field("album").value === "First Light (Deluxe)" && row(1).querySelector('input[data-field="title"]').value === "Midday" && row(1).querySelector('input[data-field="artist"]').value === "Test Band feat. Guest"));
check("…and says so", /Filled 3 of 3 tracks/.test(text($(".rv-status"))), text($(".rv-status")));
check("…with the release's cover", await until(() => !!$(".rv-cover-edit img")));

// ---- the cover window searches for the draft
$(".rv-cover-edit .cover-change").click(); await sleep(600);
check("the cover window: upload and search, for this draft", !!$(".modal .cv-drop") && await until(() => /found/.test(text($(".modal .cv-status")))), text($(".modal .cv-status")));
$(".modal .cv-actions .btn.ghost").click(); await sleep(200);

// ---- import
$('[data-action="import"]').click();
check("Import: back to the list, the files in the music folder", await until(() => w.location.hash === "#/review" && existsSync(`${MUSIC}/Test Band/First Light (Deluxe)`))
  && readdirSync(`${MUSIC}/Test Band/First Light (Deluxe)`).sort().join() === "01 Sunrise.flac,02 Midday.flac", toastText());
check("…the count goes down", await until(() => text(nav().querySelector(".nav-badge")) === "1"));
const imported = await until(async () => (await call("/albums")).json.some((a) => a.title === "First Light (Deluxe)"), 8000);
const alb = (await call("/albums")).json.find((a) => a.title === "First Light (Deluxe)");
await go(`#/album/${alb?.id}`); await sleep(700);
check("the album page says how it came into the library", imported && /Imported in Review/.test(text($(".album-origin"))) && $(".album-origin")?.dataset.origin === "import", text($(".album-origin")));
const c = await mk({ album: "First Light (Deluxe)", album_artist: "Test Band", tracks: [{ title: "Encore", seconds: 1 }] });
await go(`#/review/${c.id}`); await sleep(600);
$('[data-action="import"]').click();
check("an existing album folder: asked, naming it", await until(() => !!$(".rv-conflict")) && /Test Band\/First Light \(Deluxe\)/.test(text($(".rv-conflict"))));
$('.rv-conflict [data-conflict="new"]').click();
check("…a new folder", await until(() => existsSync(`${MUSIC}/Test Band/First Light (Deluxe) (2)/01 Encore.flac`)));

// ---- discard
await go("#/review"); await sleep(500);
cards()[0].click(); await sleep(700);
w.confirm = () => true;
$('[data-action="discard"]').click();
check("Discard: gone, the list is empty", await until(async () => (await call("/drafts")).json.drafts.length === 0) && await until(() => w.location.hash === "#/review" && /Nothing to review/.test(text($(".view")))));
check("…no count", await until(() => nav().querySelector(".nav-badge").hidden));

// ---- Settings → Recording and ripping
await go("#/settings/import"); await sleep(700);
const pat = $("#import-settings input.rename-input");
check("Settings → Recording and ripping: the music folder and the naming pattern", text($(".tabs a.active")) === "Recording and ripping" && pat?.value === "{albumartist}/{album}/{track} {title}" && $$("#import-settings select option").length === 1);
pat.value = "{albumartist}/{year} - {album}/{track} {title}";
[...$$("#import-settings button")].find((b) => text(b) === "Save").click();
check("…saved", await until(async () => (await call("/settings/import")).json.settings.pattern === "{albumartist}/{year} - {album}/{track} {title}"));

// ---- a listener
const admin = (await call("/setup", { method: "POST", body: { name: "Admin", password: "admin-pass-1" } })).cookie;
await call("/users", { method: "POST", body: { name: "Leo", role: "listener", password: "leo-pass-1" }, cookie: admin });
await nativeFetch(`${BASE}/api/login`, { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ name: "Leo", password: "leo-pass-1" }) }).then((r) => {
  const ck = (r.headers.getSetCookie?.() || []).map((x) => x.split(";")[0]).find((x) => x.startsWith("hearth_session="));
  const f = globalThis.fetch;
  globalThis.fetch = (url, init = {}) => f(url, { ...init, headers: { ...(init.headers || {}), cookie: ck } });
});
w.document.querySelector(".login-screen")?.remove();
await w.hearthMe(); await sleep(500);
check("a listener: no Review in the nav", hidden(nav()));

check("no JS errors", errors.length === 0, errors.join(" | "));
console.log(JSON.stringify({ failures }));
process.exit(0);
