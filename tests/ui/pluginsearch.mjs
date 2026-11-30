// UI test "pluginsearchgui": results plugins add to a search (their `search` hook) show on the
// search page, one section per plugin under its name: a web link opens in a new tab, an app link
// stays in the app, a result without a link is plain text. The plugins' answer is stubbed (the
// hook itself is tested in the wasmhooks suite).
import "./lib.mjs";

const fetch0 = globalThis.fetch;
let asked = null;
globalThis.fetch = (url, init) => {
  const u = String(url);
  if (u.includes("/api/search?") && u.includes("plugins_only=true")) {
    asked = u;
    const body = { artists: [], albums: [], tracks: [], plugins: [
      { plugin: "lyrics", name: "Lyrics finder", results: [
        { title: "Tone 1 lyrics", subtitle: "from the web", url: "https://lyrics.example/tone-1" },
        { title: "In the app", subtitle: "", url: "#/albums" },
        { title: "Just text", subtitle: "no link", url: "" },
      ] },
    ] };
    return Promise.resolve(new w.Response(JSON.stringify(body), { status: 200, headers: { "content-type": "application/json" } }));
  }
  return fetch0(url, init);
};
if (!w.Response) w.Response = globalThis.Response;

await import(fileUrl(`${WEB}/app.js`));
await sleep(1000);
await go("#/search/Tone"); await sleep(1200);

const sec = $('.plugin-search .section-title[data-plugin="lyrics"]');
check("the search asks the plugins with the words", asked && /q=Tone/.test(asked), asked);
check("a section under the plugin's name", text(sec) === "Lyrics finder", text(sec));
const rows = $$(".plugin-search .plugin-result");
check("its three results", rows.length === 3, rows.length);
check("a web result links out in a new tab", rows[0]?.tagName === "A" && rows[0].getAttribute("href") === "https://lyrics.example/tone-1" && rows[0].target === "_blank" && /noopener/.test(rows[0].rel) && /from the web/.test(text(rows[0])));
check("an app result stays in the app", rows[1]?.tagName === "A" && rows[1].getAttribute("href") === "#/albums" && !rows[1].target);
check("a result without a link is plain text", rows[2]?.tagName === "DIV" && /Just text/.test(text(rows[2])));
check("the library's own results are still there", $$(".tracks tbody tr").length > 0, $$(".tracks tbody tr").length);

check("no JS errors", errors.length === 0, errors.join(" | "));
console.log(JSON.stringify({ failures }));
process.exit(0);
