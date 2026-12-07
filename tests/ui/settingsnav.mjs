// UI test "settingsnavgui" (settings plan, phase 1): Settings in groups with a search. The groups
// in order; a page opens with its name as the title; the search finds pages by name and by the
// words they're found by (Enter opens the first); every section title of every page is findable
// through its page's own words (SETTINGS_GROUPS in web/app.js); on a phone, the list of pages
// first, then a page on its own with a way back.
import "./lib.mjs";
import { readFileSync } from "node:fs";

// the words each page is found by, as web/app.js has them
const src = readFileSync(`${WEB}/app.js`, "utf8");
const block = src.slice(src.indexOf("const SETTINGS_GROUPS = ["), src.indexOf("];\n/// Plugin pages that belong"));
const WORDS = new Map([...block.matchAll(/\["([a-z]+)", "([^"]+)", "([^"]*)"\]/g)].map((m) => [m[1], `${m[2]} ${m[3]}`.toLowerCase()]));

await import(`${WEB}/app.js`);
await sleep(1500);
await go("#/settings"); await sleep(600);
const groupTitles = () => $$(".settings-group-title").map(text);
check("Settings in six groups, in order", groupTitles().join() === "You,Speakers,Listening,Library,Home and add-ons,Household", groupTitles().join());
check("…the first page opens, its name as the title", text($(".tabs a.active")) === "Appearance" && text($(".settings-page-title")) === "Appearance" && !!$("#themes"), text($(".settings-page-title")));
const pages = $$(".settings-nav a[data-page]").map((a) => a.dataset.page);
check("…every page has its words", pages.every((id) => WORDS.has(id)), pages.filter((id) => !WORDS.has(id)));

// the search
const search = () => $(".settings-search");
const find = async (q) => { search().value = q; search().dispatchEvent(new w.Event("input")); await sleep(50); return $$(".settings-results a[data-page]").map((a) => a.dataset.page); };
check("search: ReplayGain finds Playback", (await find("replaygain")).join() === "playback", await find("replaygain"));
check("…by a page's name, with its group", (await find("zones")).includes("zones") && /Speakers/.test(text($('.settings-results a[data-page="zones"]'))));
check("…several words: all of them", (await find("naming pattern")).join() === "import", await find("naming pattern"));
check("…nothing", (await find("xyzzy")).length === 0 && /Nothing found/.test(text($(".settings-groups"))));
await find("replaygain");
search().dispatchEvent(new w.KeyboardEvent("keydown", { key: "Enter" }));
const opened = async () => { for (let i = 0; i < 30; i++) { if (w.location.hash === "#/settings/playback" && text($(".settings-page-title")) === "Playback") return true; await sleep(100); } return false; };
check("…Enter opens the first", await opened(), w.location.hash);
await find("");

// every section title is findable through its page's own words
const missing = [], leaked = [];
for (const id of pages) {
  await go(`#/settings/${id}`); await sleep(700);
  // a value printed as text by mistake (the Home Assistant page once said "null")
  const walker = w.document.createTreeWalker($(".tab-body"), w.NodeFilter.SHOW_TEXT);
  for (let n; (n = walker.nextNode()); ) if (/^\s*(null|undefined)\s*$/.test(n.nodeValue)) leaked.push(`${id}: ${n.nodeValue.trim()}`);
  // text with a space between elements ("TIDAL" + "not set up" isn't one word)
  const spaced = (el) => { const parts = []; const walk = (n) => { if (n.nodeType === 3) parts.push(n.nodeValue); else n.childNodes.forEach(walk); }; walk(el); return parts.join(" ").replace(/\s+/g, " ").trim(); };
  const titles = $$(".tab-body .section-title, .tab-body h3").map(spaced).filter(Boolean);
  for (const t of titles) {
    const words = t.toLowerCase().match(/[a-z0-9]{4,}/g) || [];
    if (words.length && !words.some((x) => WORDS.get(id).includes(x))) missing.push(`${id}: ${t}`);
  }
}
check("every section title is findable through its page's words", missing.length === 0, missing.join(" | "));
check("no page shows a bare null or undefined", leaked.length === 0, leaked.join(" | "));

// old addresses
await go("#/settings/devices"); await sleep(400);
check("old addresses still open their page (#/settings/devices → Speakers)", text($(".settings-page-title")) === "Speakers");
await go("#/settings/eqpresets"); await sleep(600);
check("…moved pages forward: EQ presets → Playback, its section", w.location.hash === "#/settings/playback" && text($(".settings-page-title")) === "Playback" && !!$("#eq-presets"), w.location.hash);
await go("#/settings/browser"); await sleep(500);
check("…This browser → This device", w.location.hash === "#/settings/device" && text($(".settings-page-title")) === "This device", w.location.hash);
check("…Discogs and AcoustID in Metadata and recognition, not in Streaming", (await find("acoustid")).join() === "metadata" && (await find("discogs")).join() === "metadata", await find("acoustid"));
await find("");

// a speaker's page: everything about one speaker (settings plan, phase 3)
await go("#/settings/devices"); await sleep(500);
const link = $(".device-row a.speaker-link");
const spName = text(link);
link.click(); await sleep(900);
check("Speakers: a speaker's name opens its page", /^#\/settings\/speaker\//.test(w.location.hash) && text($(".settings-page-title")) === spName && text($(".tabs a.active")) === "Speakers", w.location.hash);
const sections = $$(".tab-body .section-title").map(text);
check("…its row, its zone (name and icon, EQ) and its correction", !!$(".tab-body .speaker-row .device-row") && sections.includes("Zone") && sections.includes("Correction and speaker setup") && !!$('.speaker-zone [data-action="zone-edit"]') && !!$(".corr-bands"), sections.join(","));
check("…and a way back to the speakers", $(".speaker-back")?.getAttribute("href") === "#/settings/devices");
await go("#/settings/speaker/nothing-here"); await sleep(400);
check("…a speaker that isn't there says so", /isn't there/.test(text($(".tab-body"))));

// a phone: the list first, then a page with a way back
w.matchMedia = (q) => ({ matches: /max-width: 760px/.test(q), addEventListener() {}, removeEventListener() {} });
await go("#/settings"); await sleep(500);
check("phone: the list of pages, no page yet", !!$(".settings-list-only") && !$(".tab-body") && $$(".settings-nav a[data-page]").length === pages.length);
$('.settings-nav a[data-page="playback"]').click(); await sleep(500);
check("…a page opens on its own, with a way back", text($(".settings-page-title")) === "Playback" && $(".settings-back")?.getAttribute("href") === "#/settings", text($(".settings-page-head")));
delete w.matchMedia;

check("no JS errors", errors.filter((e) => !/getContext|Not implemented/.test(e)).length === 0, errors.join(" | "));
console.log(JSON.stringify({ failures }));
process.exit(0);
