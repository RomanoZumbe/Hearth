// A real headless Chromium for the end-to-end suites (finalization plan, phase 3): the
// `hearth-shot` image (tools/ui-shot) that `layoutshots` uses, started in Docker on the host
// network and driven over the DevTools protocol. No browser automation library: plain CDP.
//
//   const b = await Browser.start();
//   const p = await b.open(url, { cookie, width, height });
//   await p.click('[data-action="next"]'); await p.type("input[name=username]", "Ann");
//   p.problems  // JS exceptions, console errors, failed and refused requests seen on the page
//   await p.close(); b.stop();
import { execFileSync } from "node:child_process";
import { writeFileSync } from "node:fs";

export const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

export class Browser {
  /** opts.webgl: WebGL through SwiftShader (instead of no GPU at all); opts.fakeCamera: a
   *  fake camera (Chromium's test pattern) that pages may use without asking. */
  static async start(opts = {}) {
    const b = new Browser();
    b.port = 29900 + (process.pid % 90); // away from the test servers and layoutshots' range
    b.name = `hearth-e2e-${process.pid}`;
    const gpu = opts.webgl ? ["--use-angle=swiftshader", "--enable-unsafe-swiftshader"] : ["--disable-gpu"];
    const cam = opts.fakeCamera ? ["--use-fake-device-for-media-stream", "--use-fake-ui-for-media-stream"] : [];
    execFileSync("docker", ["run", "-d", "--rm", "--name", b.name, "--network", "host", "hearth-shot", "chromium", "--headless=new", "--no-sandbox",
      ...gpu, ...cam, "--hide-scrollbars", "--autoplay-policy=no-user-gesture-required", "--mute-audio",
      `--remote-debugging-port=${b.port}`, "--remote-debugging-address=127.0.0.1", "about:blank"], { stdio: "ignore" });
    process.on("exit", () => b.stop());
    for (let i = 0; i < 80; i++) {
      try { await (await fetch(`http://127.0.0.1:${b.port}/json/version`)).json(); return b; } catch { await sleep(250); }
    }
    throw new Error("the browser didn't start");
  }

  stop() { try { execFileSync("docker", ["rm", "-f", this.name], { stdio: "ignore" }); } catch { /* gone */ } }

  /** A new tab at `url`. opts: cookie ("name=value"), width, height, scheme, settle (ms). */
  async open(url, opts = {}) {
    const t = await (await fetch(`http://127.0.0.1:${this.port}/json/new?about:blank`, { method: "PUT" })).json();
    const p = new Page(this, t);
    await p.connect();
    const { width = 1280, height = 860 } = opts;
    await p.send("Emulation.setDeviceMetricsOverride", { width, height, deviceScaleFactor: 1, mobile: width <= 760 });
    await p.send("Emulation.setEmulatedMedia", { features: [{ name: "prefers-color-scheme", value: opts.scheme || "dark" }] });
    await p.send("Page.enable");
    await p.send("Runtime.enable");
    await p.send("Network.enable");
    await p.send("Log.enable");
    await p.send("Network.clearBrowserCookies");
    if (opts.cookie) {
      const [n, ...v] = opts.cookie.split("=");
      await p.send("Network.setCookie", { name: n, value: v.join("="), url });
    }
    await p.send("Page.addScriptToEvaluateOnNewDocument", { source: "try { localStorage.clear(); } catch {}" });
    await p.goto(url, opts.settle ?? 2500);
    return p;
  }
}

class Page {
  constructor(browser, target) {
    this.browser = browser;
    this.target = target;
    this.id = 0;
    this.pending = new Map();
    this.problems = [];
    this.requests = new Map();
    this.dialogs = []; // answers for prompt()/confirm() dialogs, in order (default: accept)
  }

  async connect() {
    this.ws = new WebSocket(this.target.webSocketDebuggerUrl);
    await new Promise((r) => this.ws.addEventListener("open", r, { once: true }));
    this.ws.addEventListener("message", (e) => {
      const m = JSON.parse(e.data);
      if (m.id && this.pending.has(m.id)) { this.pending.get(m.id)(m); this.pending.delete(m.id); return; }
      this.event(m.method, m.params || {});
    });
  }

  event(method, p) {
    const at = () => this.url || "";
    if (method === "Page.javascriptDialogOpening") {
      const a = this.dialogs.length ? this.dialogs.shift() : true;
      this.send("Page.handleJavaScriptDialog", typeof a === "string" ? { accept: true, promptText: a } : { accept: !!a });
      return;
    }
    if (method === "Runtime.exceptionThrown") {
      const d = p.exceptionDetails || {};
      this.problems.push({ kind: "exception", at: at(), text: `${d.exception?.description || d.text} (${d.url || ""}:${d.lineNumber})`.slice(0, 400) });
    } else if (method === "Runtime.consoleAPICalled" && p.type === "error") {
      this.problems.push({ kind: "console", at: at(), text: p.args.map((a) => a.value ?? a.description ?? "").join(" ").slice(0, 400) });
    } else if (method === "Log.entryAdded" && p.entry.level === "error" && p.entry.source !== "network") {
      this.problems.push({ kind: "log", at: at(), text: `${p.entry.text} ${p.entry.url || ""}`.slice(0, 400) });
    } else if (method === "Network.requestWillBeSent") {
      this.requests.set(p.requestId, { url: p.request.url, method: p.request.method });
    } else if (method === "Network.responseReceived") {
      const r = this.requests.get(p.requestId);
      if (r && p.response.status >= 400) this.problems.push({ kind: "http", at: at(), status: p.response.status, method: r.method, url: r.url });
    } else if (method === "Network.loadingFailed") {
      const r = this.requests.get(p.requestId);
      // a request the page itself gave up (a stream closed on navigation) isn't a fault
      if (r && !p.canceled && p.errorText !== "net::ERR_ABORTED") this.problems.push({ kind: "failed", at: at(), method: r.method, url: r.url, text: p.errorText });
    }
  }

  send(method, params = {}) {
    return new Promise((r) => { const i = ++this.id; this.pending.set(i, r); this.ws.send(JSON.stringify({ id: i, method, params })); });
  }

  /** Runs `expr` in the page (awaiting promises) and returns its value. */
  async eval(expr) {
    const r = await this.send("Runtime.evaluate", { expression: expr, returnByValue: true, awaitPromise: true });
    if (r.result?.exceptionDetails) throw new Error(`in the page: ${r.result.exceptionDetails.exception?.description || r.result.exceptionDetails.text}`);
    return r.result?.result?.value;
  }

  async goto(url, settle = 1500) {
    this.url = url;
    await this.send("Page.navigate", { url });
    await sleep(settle);
  }

  /** Changes the hash (the app's router) and waits. */
  async hash(h, settle = 1200) {
    this.url = this.url.replace(/#.*$/, "") + h;
    await this.eval(`location.hash = ${JSON.stringify(h)}`);
    await sleep(settle);
  }

  /** Waits until `expr` is truthy in the page (ms). */
  async until(expr, ms = 8000) {
    for (let t = 0; t < ms; t += 100) {
      try { if (await this.eval(expr)) return true; } catch { /* page navigating */ }
      await sleep(100);
    }
    try { return !!(await this.eval(expr)); } catch { return false; }
  }

  /** A real mouse click in the middle of the first element matching `sel` (scrolled into view). */
  async click(sel) {
    const box = await this.eval(`(() => { const el = document.querySelector(${JSON.stringify(sel)}); if (!el) return null;
      el.scrollIntoView({ block: "center", inline: "center" }); const r = el.getBoundingClientRect();
      return { x: r.left + r.width / 2, y: r.top + r.height / 2, w: r.width, h: r.height }; })()`);
    if (!box) throw new Error(`nothing to click: ${sel}`);
    if (!box.w || !box.h) throw new Error(`not visible: ${sel}`);
    // what is really under the mouse there (an overlay would swallow the click; a toast that
    // fades away is waited for, as a person would)
    const under = `(() => { const el = document.querySelector(${JSON.stringify(sel)}); const at = document.elementFromPoint(${box.x}, ${box.y});
      const name = (n) => n.tagName.toLowerCase() + (n.id ? "#" + n.id : "") + (typeof n.className === "string" && n.className.trim() ? "." + n.className.trim().split(/\\s+/).join(".") : "");
      if (!at) return "nothing";
      if (el === at || el.contains(at) || at.contains(el)) return "";
      const chain = []; for (let n = at; n && n !== document.body && chain.length < 4; n = n.parentElement) chain.push(name(n));
      return chain.join(" < "); })()`;
    let cover = await this.eval(under);
    for (let i = 0; cover && i < 40; i++) { await sleep(100); cover = await this.eval(under); }
    if (cover) throw new Error(`${cover} covers ${sel}`);
    for (const type of ["mouseMoved", "mousePressed", "mouseReleased"]) {
      await this.send("Input.dispatchMouseEvent", { type, x: box.x, y: box.y, button: "left", clickCount: 1 });
    }
    await sleep(300);
  }

  /** Clicks the first element matching `sel` whose text includes `text`. */
  async clickText(sel, text) {
    const n = await this.eval(`(() => { const all = [...document.querySelectorAll(${JSON.stringify(sel)})]; const i = all.findIndex((e) => e.textContent.includes(${JSON.stringify(text)})); if (i >= 0) all[i].setAttribute("data-e2e-target", "1"); return i; })()`);
    if (n < 0) throw new Error(`nothing to click: ${sel} with "${text}"`);
    try { await this.click('[data-e2e-target="1"]'); } finally { await this.eval(`document.querySelector('[data-e2e-target="1"]')?.removeAttribute("data-e2e-target")`).catch(() => {}); }
  }

  /** Focuses `sel`, selects what's in it, and types `text` as keyboard input. */
  async type(sel, text) {
    await this.eval(`(() => { const el = document.querySelector(${JSON.stringify(sel)}); el.focus(); el.select?.(); })()`);
    await this.send("Input.insertText", { text });
    await sleep(100);
  }

  async key(key, code = key) {
    await this.send("Input.dispatchKeyEvent", { type: "keyDown", key, code, windowsVirtualKeyCode: key === "Enter" ? 13 : 0 });
    await this.send("Input.dispatchKeyEvent", { type: "keyUp", key, code, windowsVirtualKeyCode: key === "Enter" ? 13 : 0 });
    await sleep(200);
  }

  async screenshot(file) {
    const shot = await this.send("Page.captureScreenshot", { format: "png" });
    if (shot.result?.data) writeFileSync(file, Buffer.from(shot.result.data, "base64"));
  }

  async close() {
    try { this.ws.close(); } catch { /* closed */ }
    await fetch(`http://127.0.0.1:${this.browser.port}/json/close/${this.target.id}`).catch(() => {});
  }
}

/** Test bookkeeping shared by the suites: PASS/FAIL lines and the final JSON line run.sh reads. */
export function reporter() {
  let failures = 0;
  const check = (name, cond, info = "") => {
    if (!cond) failures++;
    console.log(cond ? "PASS" : "FAIL", name, cond ? "" : (typeof info === "string" ? info : JSON.stringify(info)).slice(0, 900));
    return cond;
  };
  const done = () => { console.log(JSON.stringify({ failures })); process.exit(0); };
  return { check, done, get failures() { return failures; } };
}

/** Answers that are part of normal use, not faults: [status, method, url pattern, why]. */
export const EXPECTED = [
  // pictures that don't exist (yet): the app shows its placeholder (the test library has no covers)
  [404, "GET", /\/api\/(albums\/\d+\/art|artists\/\d+\/image|tags\/\d+\/image|inputs\/[^/]+\/art|users\/\d+\/avatar)$/, "no picture: the placeholder shows"],
  // no waveform before the track is analysed (audio analysis is off in the tests): a plain seek bar
  [404, "GET", /\/api\/tracks\/\d+\/waveform$/, "not analysed yet"],
];

/** The problems that count: JS errors always; requests only to the server under test (logos
 * from elsewhere depend on the network the test runs in), and not the EXPECTED answers. */
export function counted(problems, base) {
  return problems.filter((p) => !(p.url && !p.url.startsWith(base)) && !(p.kind === "http" && EXPECTED.some(([s, m, re]) => s === p.status && m === p.method && re.test(p.url))));
}

/** The Hearth API from the test (not the browser): JSON in, JSON out, with an optional cookie. */
export function apiClient(base) {
  return async (path, { method = "GET", body, cookie } = {}) => {
    const headers = { "content-type": "application/json" };
    if (cookie) headers.cookie = cookie;
    const r = await fetch(base + "/api" + path, { method, headers, body: body === undefined ? (method === "GET" ? undefined : "{}") : JSON.stringify(body) });
    const t = await r.text();
    let j = null;
    try { j = t ? JSON.parse(t) : null; } catch { j = t; }
    return { status: r.status, body: j, headers: r.headers };
  };
}

export async function login(base, name, password) {
  const r = await fetch(base + "/api/login", { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ name, password }) });
  return (r.headers.get("set-cookie") || "").split(";")[0];
}
