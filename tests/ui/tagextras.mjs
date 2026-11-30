// UI test "tagextrasgui" (UI plan phase 5): tags with an icon, a picture, a description and
// links. The tag page shows them; the description's formatting can't inject HTML; the Edit
// window sets them; chips show the icon; the overview shows tags with pictures as tiles.
import "./lib.mjs";

const call = (method, path, body) => nativeFetch(`${BASE}/api${path}`, { method, headers: { "content-type": "application/json", ...authHeaders }, body: body ? JSON.stringify(body) : undefined }).then(async (r) => { const t = await r.text(); return t ? JSON.parse(t) : null; });
await import(fileUrl(`${WEB}/app.js`));
await sleep(1200);
const until = async (cond, ms = 4000) => { for (let t = 0; t < ms && !cond(); t += 50) await sleep(50); return cond(); };
const untilAsync = async (cond, ms = 5000) => { for (let t = 0; t < ms; t += 100) { if (await cond()) return true; await sleep(100); } return false; };

const tag = await call("POST", "/tags", { name: "Shoegaze" });
await call("PATCH", `/tags/${tag.id}`, {
  icon: "z-music",
  description: "Dreamy **wall of sound** guitars, *1990s* Britain.\n\nRead [more](https://en.wikipedia.org/wiki/Shoegaze).",
  links: [{ name: "Wikipedia", url: "https://en.wikipedia.org/wiki/Shoegaze" }],
});
await go(`#/tag/${tag.id}`); await sleep(800);
check("tag page: the icon in its header", !!$(".tag-hero use[href='#z-music']"));
const desc = () => $(".tag-desc");
check("…the description, formatted", !!desc()?.querySelector("strong") && text(desc().querySelector("strong")) === "wall of sound" && !!desc().querySelector("em") && desc().querySelectorAll("p").length === 2);
check("…its link opens in a new tab", desc()?.querySelector("a")?.getAttribute("href") === "https://en.wikipedia.org/wiki/Shoegaze" && desc().querySelector("a").getAttribute("target") === "_blank" && desc().querySelector("a").getAttribute("rel").includes("noopener"));
check("…the links as chips", text($(".tag-links .tag-link")) === "Wikipedia" && $(".tag-links .tag-link").getAttribute("href") === "https://en.wikipedia.org/wiki/Shoegaze");

// nothing gets in through the formatting
await call("PATCH", `/tags/${tag.id}`, { description: '<img src=x onerror="window.pwned=1"> **ok** [bad](javascript:alert(1)) <script>window.pwned=2</script>' });
await go("#/tags"); await go(`#/tag/${tag.id}`); await sleep(800);
check("HTML in a description stays text", !desc().querySelector("img, script") && text(desc()).includes("<img src=x") && !w.pwned);
check("…a javascript: link isn't made a link", ![...desc().querySelectorAll("a")].some((a) => (a.getAttribute("href") || "").startsWith("javascript")) && !!desc().querySelector("strong"));

// the Edit window
[...$$(".actions .btn")].find((b) => text(b).includes("Edit")).click(); await sleep(600);
const modal = () => $(".modal.tag-edit");
check("Edit opens the tag window: icon, picture, description, links", !!modal() && !!modal().querySelector(".te-icons") && !!modal().querySelector(".te-picture") && !!modal().querySelector(".te-desc") && !!modal().querySelector(".te-links"));
modal().querySelector('.te-icon[data-icon="z-party"]').click();
check("…an icon chosen: saved", await untilAsync(async () => (await call("GET", "/tags")).find((x) => x.id === tag.id)?.icon === "z-party"));
const ta = modal().querySelector(".te-desc");
ta.value = "Now with **noise**."; ta.dispatchEvent(new w.Event("input"));
check("…a live preview of the description", text(modal().querySelector(".te-desc-preview strong")) === "noise");
const rows = () => [...modal().querySelectorAll(".te-link")];
const add = [...modal().querySelectorAll("button")].find((b) => text(b).includes("Add a link"));
add.click(); await sleep(100);
const [n, u] = rows().at(-1).querySelectorAll("input");
n.value = "Discogs"; u.value = "https://www.discogs.com/style/shoegaze";
rows()[0].querySelector("button").click(); // the old link goes
[...modal().querySelectorAll("button")].find((b) => text(b).includes("Save description and links")).click();
check("…description and links saved", await untilAsync(async () => {
  const t = (await call("GET", "/tags")).find((x) => x.id === tag.id);
  return t?.description === "Now with **noise**." && t.links.length === 1 && t.links[0].name === "Discogs";
}));
w.document.querySelector(".modal .modal-x").click(); await sleep(300);

// chips show the icon (an album tagged with it)
const album = (await call("GET", "/albums"))[0];
await call("POST", `/tags/of/album/${album.id}`, { id: tag.id });
await go(`#/album/${album.id}`); await sleep(900);
const chip = () => [...$$(".tag-line .tchip")].find((c) => text(c).includes("Shoegaze"));
check("tag chips show the tag's icon", await until(() => !!chip()?.querySelector(".tchip-icon use[href='#z-party']")), chip()?.outerHTML);

// a picture: the tag page and the overview show it
const png = Uint8Array.from(atob("iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAIAAAD91JpzAAAAFklEQVR4nGP4z8DwHwyBNIQBxlDmfwB/RQ/xp6YScQAAAABJRU5ErkJggg=="), (c) => c.charCodeAt(0));
const up = await nativeFetch(`${BASE}/api/tags/${tag.id}/image`, { method: "PUT", headers: { "content-type": "image/png", ...authHeaders }, body: png });
check("a picture uploaded (through the API)", up.ok, up.status);
await go("#/tags"); await sleep(800);
check("the overview shows it as a tile", await until(() => !!$(`.tag-tile[data-tag="${tag.id}"] img`)));
await go(`#/tag/${tag.id}`); await sleep(800);
check("the tag page shows the picture", !!$(".tag-hero.has-picture img") && $(".tag-hero img").getAttribute("src").startsWith(`/api/tags/${tag.id}/image?v=`));
[...$$(".actions .btn")].find((b) => text(b).includes("Edit")).click(); await sleep(600);
[...modal().querySelectorAll(".te-picture button")].find((b) => text(b).includes("Remove")).click();
check("…removed from the Edit window", await untilAsync(async () => (await call("GET", "/tags")).find((x) => x.id === tag.id)?.image_at == null));
w.document.querySelector(".modal .modal-x").click(); await sleep(300);

check("no JS errors", errors.length === 0, errors.join("\n"));
console.log(JSON.stringify({ failures }));
process.exit(0);
