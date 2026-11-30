// UI test "albumheadgui" (UI plan phase 0): the header of album, playlist and tag pages. On
// phones it is one column (cover, information, tracks) with the details collapsible; larger
// screens keep the old layout. jsdom has no layout, so this checks the structure, the toggle
// and the phone stylesheet's rules; the screenshots of UI plan phase 0b check the layout.
import "./lib.mjs";
import { readFileSync } from "node:fs";

const post = async (p, body) => (await fetch(`/api${p}`, { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify(body) })).json();
await import(fileUrl(`${WEB}/app.js`));
await sleep(1200);
const until = async (cond, ms = 5000) => { for (let t = 0; t < ms && !cond(); t += 50) await sleep(50); return cond(); };
const head = () => $(".album-head");
const meta = () => head()?.querySelector(".album-meta");
const btn = () => head()?.querySelector(".head-more-btn");

const albums = await api("/albums");
const album = albums[0];
await go(`#/album/${album.id}`);
check("album page: a Details toggle", await until(() => !!btn()), head()?.outerHTML.slice(0, 300));
const names = () => [...meta().children].map((el) => el.tagName === "H1" ? "h1" : el.className.split(" ")[0]);
check("…title, artist and actions stay; facts and tags go under it", JSON.stringify(names().filter((n) => n !== "album-more")) === JSON.stringify(["kicker", "h1", "by", "head-more-btn", "actions"]), names());
const more = () => [...head().querySelectorAll(".album-more")];
check("…the facts and the tags are in the collapsible part", more().some((m) => m.querySelector(".facts")) && more().some((m) => m.querySelector(".tag-line")));
check("…closed by default", !head().classList.contains("info-open") && btn().getAttribute("aria-expanded") === "false");
check("…the toggle names what it opens", more().every((m) => btn().getAttribute("aria-controls").split(" ").includes(m.id)));
const actionBtns = () => [...meta().querySelectorAll(".actions .btn")];
check("buttons' labels in a span (icons only on phones), with the label as title",
  actionBtns().every((b) => !b.textContent.trim() || (b.querySelector(".btn-label") && b.title)), actionBtns().map((b) => b.outerHTML.slice(0, 80)));
check("…Play stays labelled", text(meta().querySelector(".btn.primary")) === "Play");

btn().click();
check("toggle: open", head().classList.contains("info-open") && btn().getAttribute("aria-expanded") === "true");
check("…remembered on this device", w.localStorage.getItem("hearth.headDetails") === "open");
await go("#/albums");
await go(`#/album/${album.id}`);
check("…still open on the next album page", await until(() => head()?.classList.contains("info-open")));
btn().click();
check("…and closed again", !head().classList.contains("info-open") && w.localStorage.getItem("hearth.headDetails") === "closed");

// playlists and tags use the same header
const pl = await post("/playlists", { name: "Head test playlist", track_ids: [] });
await go(`#/playlist/${pl.id}`);
check("playlist page: the same header", await until(() => !!btn() && more().some((m) => m.querySelector(".facts"))));
const tag = await post("/tags", { name: "Head test tag" });
await go(`#/tag/${tag.id}`);
check("tag page: the same header", await until(() => !!btn() && text(head().querySelector("h1")) === "Head test tag"));

// the phone stylesheet stacks the header and hides the closed details
const css = readFileSync(`${WEB}/app.css`, "utf8");
const at = css.indexOf(".album-head { flex-direction: column;");
const start = css.lastIndexOf("@media", at);
const phone = css.slice(start, css.indexOf("\n}\n", at));
const rule = (sel) => phone.includes(sel);
check("phone stylesheet: one column", at > 0 && phone.startsWith("@media (max-width: 760px)") && rule(".album-head > .art { width: min(100%, 320px); align-self: center; }"), phone.slice(0, 80));
check("…closed details hidden, toggle shown, secondary labels hidden",
  rule(".album-head:not(.info-open) .album-more { display: none; }") && rule(".album-meta .head-more-btn { order: 2; display: inline-flex; }") && rule(".btn:not(.primary) .btn-label { display: none; }"));
check("larger screens: the toggle is hidden", /\n\.head-more-btn \{ display: none;/.test(css));

check("no JS errors", errors.length === 0, errors.join("\n"));
console.log(JSON.stringify({ failures }));
process.exit(0);
