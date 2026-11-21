// Suite "webendpoint": the endpoint protocol over a WebSocket (/api/endpoint), as the web app's
// "This Browser" speaker uses it. A scripted client plays the browser; nothing is audible.
const B = process.env.HEARTH_URL || "http://127.0.0.1:9350";
const KEY = process.env.HEARTH_TEST_KEY;
const WS = B.replace(/^http/, "ws") + "/api/endpoint";
let failures = 0;
const check = (name, cond, info = "") => { if (!cond) failures++; console.log(cond ? "PASS" : "FAIL", name, cond ? "" : info); };
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const api = async (path, opts = {}) => {
  const r = await fetch(B + "/api" + path, { ...opts, headers: { "content-type": "application/json", authorization: `Bearer ${KEY}`, ...(opts.headers || {}) } });
  const t = await r.text();
  return t ? JSON.parse(t) : null;
};

// ---- HEP frames (u8 type | payload), little-endian ----
const enc = new TextEncoder(), dec = new TextDecoder();
const frame = (type, payload = new Uint8Array()) => { const b = new Uint8Array(1 + payload.length); b[0] = type; b.set(payload, 1); return b; };
const json = (type, obj) => frame(type, enc.encode(JSON.stringify(obj)));
const i64 = (...vals) => { const b = new Uint8Array(8 * vals.length), v = new DataView(b.buffer); vals.forEach((x, i) => v.setBigInt64(8 * i, BigInt(x), true)); return b; };
function parse(buf) {
  const b = new Uint8Array(buf), v = new DataView(b.buffer, b.byteOffset, b.byteLength), p = b.subarray(1);
  switch (b[0]) {
    case 2: return { type: "welcome", ...JSON.parse(dec.decode(p)) };
    case 4: return { type: "timeresp", t1: v.getBigInt64(1, true), t2: v.getBigInt64(9, true), t3: v.getBigInt64(17, true) };
    case 5: return { type: "configure", rate: v.getUint32(1, true), channels: v.getUint16(5, true) };
    case 7: return { type: "flush" };
    case 8: return { type: "ping" };
    case 13: return { type: "s24", playAt: v.getBigInt64(1, true), bytes: b.length - 9 };
    default: return { type: `t${b[0]}` };
  }
}

/// A scripted browser endpoint: collects every message, answers nothing on its own.
function client(hello, { key = KEY } = {}) {
  const ws = new WebSocket(WS + (key ? `?key=${encodeURIComponent(key)}` : ""));
  ws.binaryType = "arraybuffer";
  const c = { ws, msgs: [], closed: false, error: false };
  c.open = new Promise((res) => {
    ws.onopen = () => { if (hello) ws.send(json(1, hello)); res(true); };
    ws.onerror = () => { c.error = true; res(false); };
  });
  ws.onmessage = (e) => c.msgs.push(parse(e.data));
  ws.onclose = () => { c.closed = true; };
  c.wait = async (pred, ms = 5000) => {
    for (let t = 0; t < ms; t += 50) { const m = c.msgs.find(pred); if (m) return m; await sleep(50); }
    return null;
  };
  c.send = (b) => ws.send(b);
  return c;
}
const hello = (over = {}) => ({ protocol: 1, id: "test-browser", name: "Test Browser", version: "test", max_rate: 48000, playback: true, format: "s24", kind: "browser", ...over });
const outputs = () => api("/outputs");
const mine = async () => (await outputs()).find((o) => o.id === "ep:test-browser");

// 1. Authorisation rides on the web session: no key, no endpoint.
const anon = client(hello(), { key: null });
await anon.open; await sleep(500);
check("without a session the WebSocket is refused", anon.error || anon.closed);
check("…and no output appears", !(await mine()));

// 2. Hello → Welcome, output of kind "browser" with its own zone.
const a = client(hello());
check("connects with a session", await a.open);
const welcome = await a.wait((m) => m.type === "welcome");
check("Welcome with the server name", !!welcome?.server, JSON.stringify(a.msgs));
await sleep(300);
const out = await mine();
check("output ep:test-browser of kind browser", out?.kind === "browser" && out?.name === "Test Browser", JSON.stringify(out));
check("it has a zone", !!out?.zone_id, JSON.stringify(out));

// 3. Clock sync.
a.send(frame(3, i64(123456789)));
const tr = await a.wait((m) => m.type === "timeresp");
check("TimeResp echoes t1, t2 ≤ t3", tr && tr.t1 === 123456789n && tr.t2 <= tr.t3, JSON.stringify(tr, (_, v) => (typeof v === "bigint" ? String(v) : v)));

// 4. Playback: Configure, then 24-bit audio stamped with increasing play times, ahead of the
// server clock by up to the browser buffer (3 s by default).
const album = (await api("/albums")).find((x) => x.title === "First Light");
await api(`/zones/${out.zone_id}/queue`, { method: "POST", body: JSON.stringify({ album_id: album.id, mode: "replace" }) });
const conf = await a.wait((m) => m.type === "configure");
check("Configure with rate and channels", conf && conf.rate > 0 && conf.channels > 0, JSON.stringify(conf));
await a.wait((m) => m.type === "s24");
await sleep(2500);
const audio = a.msgs.filter((m) => m.type === "s24");
check("24-bit audio arrives", audio.length > 5, audio.length);
check("frames are whole samples", audio.every((m) => m.bytes % (3 * conf.channels) === 0));
check("play times increase", audio.every((m, i) => i === 0 || m.playAt > audio[i - 1].playAt));
a.msgs.length = 0;
a.send(frame(3, i64(1)));
const now = (await a.wait((m) => m.type === "timeresp"))?.t2 ?? 0n;
const last = audio[audio.length - 1].playAt;
const ahead = Number(last - now) / 1e9;
check("audio is sent ahead of its play time, more than for a sound card", ahead > 1.5 && ahead < 5, ahead.toFixed(2) + " s");

// 5. Status shows up in the zone's signal path.
a.send(json(15, { dropouts: 2, dropout_ms: 40, buffered_ms: 2600, latency_ms: 31.5, sync_error_ms: 0.4 }));
await sleep(2600);
const zone = (await api("/zones")).find((z) => z.id === out.zone_id);
const op = zone?.signal_path?.outputs?.find((o) => o.output_id === out.id);
const labels = (op?.steps || []).map((s) => s.label).join(" | ");
check("signal path: web stream transport", labels.includes("Hearth web stream · 24-bit PCM"), labels);
check("signal path: browser buffer step", /Sent up to 3 s ahead/.test(labels), labels);
check("health from the browser's status", op?.health?.latency_ms > 30 && op?.health?.buffered_ms >= 2500, JSON.stringify(op?.health));

// 6. A second connection with the same id replaces the first.
const b = client(hello({ name: "Test Browser (new tab)" }));
await b.open;
await b.wait((m) => m.type === "welcome");
await sleep(800);
check("the old connection is closed", a.closed);
const outs = (await outputs()).filter((o) => o.id === "ep:test-browser");
check("still exactly one output, with the new name", outs.length === 1 && outs[0].name === "Test Browser (new tab)", JSON.stringify(outs));
await sleep(1500);
check("the old connection's cleanup left the new output alone", !!(await mine()));

// 6b. Another browser with the same default name gets a number.
const other = client(hello({ id: "test-browser-2", name: "Test Browser (new tab)" }));
await other.open; await other.wait((m) => m.type === "welcome"); await sleep(300);
const o2 = (await outputs()).find((o) => o.id === "ep:test-browser-2");
check("same name from another browser → numbered", o2?.name === "Test Browser (new tab) 2", JSON.stringify(o2));
other.ws.close();
await sleep(500);

// 7. Closing the tab removes the output and its zone.
await api(`/zones/${out.zone_id}/control`, { method: "POST", body: JSON.stringify({ action: "stop" }) }).catch(() => {});
b.ws.close();
let gone = false;
for (let i = 0; i < 40 && !gone; i++) { await sleep(100); gone = !(await mine()); }
check("closing the WebSocket removes the output", gone);

// 8. Wrong protocol version: closed, nothing registered.
const bad = client(hello({ protocol: 99, id: "bad-version" }));
await bad.open; await sleep(800);
check("unsupported protocol version is closed", bad.closed);
check("…without an output", !(await outputs()).some((o) => o.id === "ep:bad-version"));

console.log(JSON.stringify({ failures }));
process.exit(0);
