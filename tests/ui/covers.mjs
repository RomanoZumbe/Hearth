// UI test "coversgui" (metadata plan phase 1): the album page's "Change cover" window. It
// opens searching for the album's artist and title, shows results with source and size, a
// picked result becomes the cover everywhere (with a new version in its address), an upload
// works, a cover changed elsewhere reloads by itself, and "Restore original" goes back.
// Discogs is greyed out without a token. Fake cover sources only.
import "./lib.mjs";

const call = (method, path, body) => nativeFetch(`${BASE}/api${path}`, { method, headers: { "content-type": "application/json", ...authHeaders }, body: body ? JSON.stringify(body) : undefined }).then(async (r) => { const t = await r.text(); try { return JSON.parse(t); } catch { return t; } });
await import(fileUrl(`${WEB}/app.js`));
await sleep(1200);
const until = async (cond, ms = 5000) => { for (let t = 0; t < ms && !cond(); t += 50) await sleep(50); return cond(); };

const album = (await call("GET", "/albums")).find((a) => a.title === "First Light");
await go(`#/album/${album.id}`); await sleep(900);
const btn = $(".album-head .cover-change");
check("album page: a Change cover button on the cover", !!btn && btn.getAttribute("aria-label") === "Change cover");
btn.click();
const modal = () => $(".modal.cover-edit");
check("…opens the Change cover window", await until(() => !!modal()));
await until(() => modal().querySelectorAll(".cv-search input").length === 2);
const [artistIn, albumIn] = modal().querySelectorAll(".cv-search input");
check("…the search is filled in with the artist and the album", artistIn.value === "Test Band" && albumIn.value === "First Light");
check("…and runs at once: results from the Cover Art Archive, iTunes and Deezer", await until(() => modal().querySelectorAll(".cv-tile").length === 6, 8000), modal()?.querySelector(".cv-status")?.textContent);
const tiles = () => [...modal().querySelectorAll(".cv-tile")];
check("…each with a thumbnail through the server, title and source with size", tiles().every((t) => t.querySelector("img").getAttribute("src").startsWith("/api/covers/search/")) &&
  text(tiles()[0].querySelector(".cv-badge")) === "Cover Art Archive" && text(tiles()[0].querySelector(".cv-size")).includes("1200"));
const discogs = modal().querySelector('.cv-sources .chip[data-source="discogs"]');
check("…Discogs greyed out without a token, with a hint", discogs.disabled && /token/i.test(discogs.title) && !!modal().querySelector('.cv-sources a[href="#/settings/metadata"]'));
const use = () => [...modal().querySelectorAll(".cv-actions button")].find((b) => text(b).includes("Use this cover"));
check("…'Use this cover' waits for a choice", use().disabled);

// a source switched off searches again without it
modal().querySelector('.cv-sources .chip[data-source="caa"]').click();
check("switching a source off searches again without it", await until(() => tiles().length === 4 && tiles().every((t) => t.dataset.source !== "caa")));
// own words
albumIn.value = "Another"; albumIn.dispatchEvent(new w.KeyboardEvent("keydown", { key: "Enter" }));
check("Enter searches the edited words", await until(() => tiles().length === 4) && true);

// pick a Deezer result
const dz = tiles().find((t) => t.dataset.source === "deezer");
dz.click();
check("a click selects it", dz.classList.contains("on") && !use().disabled);
use().click();
check("…'Use this cover' sets it and closes the window", await until(() => !modal(), 8000));
const info = async () => (await call("GET", `/albums/${album.id}`)).cover;
let c = await info();
check("…the album's cover is now from Deezer", c.custom && c.source === "deezer", c);
await sleep(600);
const imgs = () => [...$$(`.art[data-art="album:${album.id}"] img`)];
check("…the cover on the page reloads with its new version", await until(() => imgs().length > 0 && imgs().every((i) => i.getAttribute("src") === `/api/albums/${album.id}/art?v=${c.v}`)), imgs().map((i) => i.getAttribute("src")));
check("…the page says it's an own cover, from Deezer, with Restore original", await until(() => /Your own cover \(from Deezer\)/.test(text($(".cover-note"))) && text($(".cover-note")).includes("Restore original")));

// a change made elsewhere (another client) reloads here
const png = Uint8Array.from(atob("iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAIAAAD91JpzAAAAFklEQVR4nGP4z8DwHwyBNIQBxlDmfwB/RQ/xp6YScQAAAABJRU5ErkJggg=="), (ch) => ch.charCodeAt(0));
const up = await (await nativeFetch(`${BASE}/api/albums/${album.id}/cover`, { method: "PUT", headers: { "content-type": "image/png", ...authHeaders }, body: png })).json();
check("a cover changed by another client shows here at once", await until(() => imgs().length > 0 && imgs().every((i) => i.getAttribute("src").endsWith(`?v=${up.v}`))), imgs().map((i) => i.getAttribute("src")));
check("…the note follows (from an upload)", await until(() => /from an upload/.test(text($(".cover-note")))));
// other pages: the album grid uses the version too
await go("#/"); await sleep(900);
check("the album grid uses the new version", await until(() => imgs().some((i) => i.getAttribute("src").endsWith(`?v=${up.v}`))), imgs().map((i) => i.getAttribute("src")));

// restore
await go(`#/album/${album.id}`); await sleep(900);
w.confirm = () => true;
[...$$(".cover-note a")].find((a) => text(a) === "Restore original").click();
let restored = false;
for (let i = 0; i < 60 && !restored; i++) { restored = !(await info()).custom; if (!restored) await sleep(100); }
check("Restore original: back to the original cover", restored);
c = await info();
check("…the page follows (no own-cover note, a new version)", await until(() => !$(".cover-note") && imgs().every((i) => i.getAttribute("src").endsWith(`?v=${c.v}`))), imgs().map((i) => i.getAttribute("src")));

// Settings: the Discogs token
await go("#/settings/metadata"); await sleep(900);
const tok = $("#discogs input");
check("Settings → Metadata and recognition: a Discogs token field (a password field)", !!tok && tok.type === "password");
tok.value = "good-token";
[...$$("#discogs button")].find((b) => text(b) === "Save").click();
check("…saved: the field says a token is saved, never shows it", await until(() => $("#discogs input")?.placeholder === "A token is saved" && !$("#discogs").textContent.includes("good-token")));
check("…Discogs available for the search", (await call("GET", "/covers/sources")).find((s) => s.id === "discogs").available);
await go(`#/album/${album.id}`); await sleep(900);
$(".album-head .cover-change").click();
check("…its results appear in the search", await until(() => !!modal() && [...modal().querySelectorAll(".cv-tile")].some((t) => t.dataset.source === "discogs"), 8000));
w.document.querySelector(".modal .modal-x").click(); await sleep(200);

check("no JS errors", errors.length === 0, errors.join("\n"));
console.log(JSON.stringify({ failures }));
process.exit(0);
