// Shared setup for the UI tests: the real web client (web/app.js) in jsdom, talking to a real
// Hearth server at $HEARTH_URL. Test files use the helpers below as globals.
//
//   HEARTH_URL=http://127.0.0.1:9350 node tests/ui/zones.mjs web/
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { fileURLToPath, pathToFileURL } from "node:url";
const require = createRequire(import.meta.url);
const { JSDOM } = require("jsdom");

const BASE = process.env.HEARTH_URL || "http://127.0.0.1:9350";
// a file path on every system (on Windows a URL's pathname would be /C:/…)
const WEB = fileURLToPath(new URL(process.argv[2] || "../../web", pathToFileURL(`${process.cwd()}/`))).replace(/[\\/]$/, "");
// the web app's modules as file URLs (Windows paths can't be imported as they are)
const fileUrl = (p) => pathToFileURL(p).href;
const html = readFileSync(`${WEB}/index.html`, "utf8").replace(/<script[^>]*><\/script>/, "");
const dom = new JSDOM(html, { url: `${BASE}/#/albums`, pretendToBeVisual: true });
const w = dom.window;

const errors = [];
w.addEventListener("error", (e) => errors.push(`error: ${e.message}`));
process.on("unhandledRejection", (e) => errors.push(`rejection: ${e?.stack || e}`));

const nativeFetch = globalThis.fetch;
for (const k of ["window", "document", "location", "history", "localStorage", "navigator", "HTMLElement", "Node",
  "requestAnimationFrame", "cancelAnimationFrame", "getComputedStyle", "DOMParser"]) {
  Object.defineProperty(globalThis, k, { value: k === "window" ? w : w[k], configurable: true, writable: true });
}
globalThis.addEventListener = w.addEventListener.bind(w);
globalThis.innerWidth = 1280;
globalThis.innerHeight = 800;
globalThis.fetch = (url, init) => nativeFetch(new URL(url, BASE), init);
const NativeWS = globalThis.WebSocket;
const wsBase = BASE.replace(/^http/, "ws");
globalThis.WebSocket = class extends NativeWS { constructor(u) { super(u.replace(/^wss?:\/\/[^/]+/, wsBase)); } };
// The access key (if the test server has one) travels as a header for direct API calls.
const authHeaders = process.env.HEARTH_KEY ? { authorization: `Bearer ${process.env.HEARTH_KEY}` } : {};

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const $ = (s) => w.document.querySelector(s);
const $$ = (s) => [...w.document.querySelectorAll(s)];
const text = (el) => (el?.textContent || "").replace(/\s+/g, " ").trim();
const go = async (hash) => { w.location.hash = hash; await sleep(350); };
const api = async (p) => (await nativeFetch(BASE + "/api" + p, { headers: authHeaders })).json();
async function control2(action) {
  const z = w.localStorage.getItem("hearth.zone");
  await nativeFetch(`${BASE}/api/zones/${z}/control`, { method: "POST", headers: { "content-type": "application/json", ...authHeaders }, body: JSON.stringify({ action }) });
}
const toastText = () => text(w.document.querySelector("#toast"));
/** Pick a zone in the player-bar zone panel. */
async function pickZone(name) {
  $(".zone-btn").click(); await sleep(150);
  const item = [...$$(".zone-panel .zp-main")].find((b) => text(b.querySelector(".zp-name")).startsWith(name));
  if (!item) { console.log("ABORT: zone not in panel: " + name); process.exit(2); }
  item.click(); await sleep(200);
  w.document.querySelector(".backdrop")?.click(); await sleep(50);
}
/** Pick a theme's look in Settings → Appearance ("Standard" = the theme itself) through the
 *  card's "N looks" button. The page must be open. */
async function pickLook(theme, look) {
  const item = [...$$(".theme-item")].find((i) => text(i.querySelector(".theme-card .meta span")).startsWith(theme));
  if (!item) { console.log("ABORT: no theme with looks: " + theme); process.exit(2); }
  item.querySelector(".theme-looks").click(); await sleep(150);
  const row = [...$$(".popover .theme-look")].find((b) => text(b.querySelector("b")) === look);
  if (!row) { console.log("ABORT: no look " + look + " in " + theme); process.exit(2); }
  row.click(); await sleep(150);
}
globalThis.failures = 0;
function check(name, ok, detail = "") {
  if (!ok) globalThis.failures++;
  console.log(`${ok ? "PASS" : "FAIL"}  ${name}${detail ? "  — " + detail : ""}`);
}

Object.assign(globalThis, { readFileSync, BASE, WEB, fileUrl, w, errors, nativeFetch, sleep, $, $$, text, go, api, control2, toastText, pickZone, pickLook, check, authHeaders });
