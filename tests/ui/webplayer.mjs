// Suite "webplayer": the browser speaker (web/endpoint.js) with a fake AudioContext. Nothing
// is audible: the fake only records which buffers would start when.
//
// Part 1 drives the scheduler with a hand-controlled clock (drift, jumps, late audio).
// Part 2 runs the real module against a test server in real time and checks that every chunk
// would be heard within a couple of milliseconds of its play time.
import { ClockSync, Scheduler, WebEndpoint, decodeAudio, defaultName, flacDescription, flacSupported, newId, parse } from "../../web/endpoint.js";
import { FakeAudioContext, FakeAudioDecoder, FakeEncodedAudioChunk } from "./fakeaudio.mjs";
globalThis.EncodedAudioChunk = FakeEncodedAudioChunk;

const B = process.env.HEARTH_URL || "http://127.0.0.1:9350";
let failures = 0;
const check = (name, cond, info = "") => { if (!cond) failures++; console.log(cond ? "PASS" : "FAIL", name, cond ? "" : info); };
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const api = async (path, opts = {}) => {
  const r = await fetch(B + "/api" + path, { ...opts, headers: { "content-type": "application/json", ...(opts.headers || {}) } });
  const t = await r.text();
  return t ? JSON.parse(t) : null;
};

/// A clock sync that knows the true offset (server = local + offset).
const exactClock = (offset) => ({ ready: true, toLocal: (s) => s - offset, toServer: (l) => l + offset });

// ======================================================================= part 1: unit
// --- formats
{
  const vals = [0.5, -0.5, 8388607 / 8388608, -1, 0, 1 / 8388608];
  const b = new Uint8Array(vals.length * 3);
  vals.forEach((v, i) => { const x = Math.round(v * 8388608) & 0xffffff; b[3 * i] = x & 255; b[3 * i + 1] = (x >> 8) & 255; b[3 * i + 2] = x >> 16; });
  const [l, r] = decodeAudio(13, b, 2);
  check("s24 decodes exactly (stereo, sign)", l.length === 3 && l[0] === 0.5 && r[0] === -0.5 && l[1] === 8388607 / 8388608 && r[1] === -1 && r[2] === 1 / 8388608, [...l, ...r].join(","));
  const s16 = new Uint8Array(4); new DataView(s16.buffer).setInt16(0, -16384, true); new DataView(s16.buffer).setInt16(2, 32767, true);
  const [m] = decodeAudio(12, s16, 1);
  check("s16 decodes", m[0] === -0.5 && Math.abs(m[1] - 1) < 1e-4);
  const msg = new Uint8Array(1 + 8 + 6); msg[0] = 13; new DataView(msg.buffer).setBigInt64(1, 123456789012n, true);
  const p = parse(msg.buffer);
  check("parse audio frame", p.type === "audio" && p.playAt === 123456789012 && p.data.length === 6);
  check("default name from the user agent", defaultName({ userAgent: "Mozilla/5.0 (X11; Linux x86_64; rv:140.0) Gecko/20100101 Firefox/140.0" }) === "Firefox on Linux"
    && defaultName({ userAgent: "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/141.0 Safari/537.36" }) === "Chrome on Mac"
    && defaultName({ userAgent: "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/141.0 Safari/537.36 Edg/141.0" }) === "Edge on Windows");
  check("ids are random and readable", /^web-[0-9a-f]{16}$/.test(newId()) && newId() !== newId());
}

// --- FLAC stream header for WebCodecs
{
  const d = flacDescription(44100, 2);
  const bits = (byteFrom, bitOff, n) => { let v = 0; for (let i = 0; i < n; i++) { const k = bitOff + i; v = (v << 1) | ((d[byteFrom + (k >> 3)] >> (7 - (k & 7))) & 1); } return v; };
  check("FLAC header: fLaC + last STREAMINFO block of 34 bytes", String.fromCharCode(...d.slice(0, 4)) === "fLaC" && d[4] === 0x80 && d[7] === 34 && d.length === 42);
  check("…block sizes 16..65535", bits(8, 0, 16) === 16 && bits(8, 16, 16) === 65535);
  check("…rate, channels and 24 bits", bits(8, 80, 20) === 44100 && bits(8, 100, 3) + 1 === 2 && bits(8, 103, 5) + 1 === 24, [bits(8, 80, 20), bits(8, 100, 3), bits(8, 103, 5)]);
  check("FLAC support detection", (await flacSupported(FakeAudioDecoder)) === true && (await flacSupported(undefined)) === false);
}

// --- clock sync: noisy, asymmetric round trips, 50 ppm drift
{
  let seed = 7; const rnd = () => ((seed = (seed * 16807) % 2147483647) / 2147483647);
  const server = (local) => local + 5e9 + 50e-6 * local;
  const cs = new ClockSync();
  let worst = 0;
  for (let t = 1e9; t < 240e9; t += 2e9) {
    const up = 1e5 + rnd() * (rnd() < 0.2 ? 20e6 : 2e6), down = 1e5 + rnd() * (rnd() < 0.2 ? 20e6 : 2e6);
    const t2 = server(t + up), t3 = t2 + 5e4;
    cs.add(t, t2, t3, t + up + 5e4 + down);
    if (t > 60e9) worst = Math.max(worst, Math.abs(cs.toServer(t + 1e9) - server(t + 1e9)));
  }
  check("clock sync within 1 ms despite noisy round trips and drift", worst < 1e6, (worst / 1e6).toFixed(3) + " ms");
  check("drift estimated", Math.abs(cs.drift - 50e-6) < 15e-6, cs.drift);
  check("toLocal inverts toServer", Math.abs(cs.toLocal(cs.toServer(123e9)) - 123e9) < 1000);
}

/// Feed `seconds` of contiguous chunks through a scheduler on a manual clock, keeping ~1 s
/// scheduled ahead like a real stream; returns per-chunk errors (heard − play time, ms).
function run({ drift = 0, seconds = 20, chunk = 4800, offset = 3e9, onChunk } = {}) {
  let now = 1000; // wall clock, ms
  const ctx = new FakeAudioContext({ nowMs: () => now, drift });
  const clock = exactClock(offset);
  const s = new Scheduler(ctx, clock, () => now * 1e6);
  s.configure(48000, 2);
  let playAt = (now + 500) * 1e6 + offset; // first chunk heard 0.5 s from now
  const errs = [];
  const total = Math.round((seconds * 48000) / chunk);
  for (let i = 0; i < total; i++) {
    while ((playAt - offset) / 1e6 - now > 1000) now += 10; // don't run more than 1 s ahead
    onChunk?.(i, { ctx, clock, s, setOffset: (o) => { clock.toLocal = (x) => x - o; } });
    const before = ctx.sources.length;
    s.push(playAt, [new Float32Array(chunk), new Float32Array(chunk)]);
    const src = ctx.sources[before];
    if (src) errs.push({ i, ms: ctx.heardAt(src.when) - (playAt - offset) / 1e6, rate: src.playbackRate.value, frames: src.buffer.length, when: src.when });
    playAt += (chunk / 48000) * 1e9;
  }
  return { errs, s, ctx };
}

// --- back to back, no drift: exact
{
  const { errs, s } = run({ seconds: 5 });
  const gaps = errs.slice(1).map((e, k) => e.when - (errs[k].when + errs[k].frames / 48000 / errs[k].rate));
  check("chunks play back to back (no gaps)", gaps.every((g) => Math.abs(g) < 1e-9), Math.max(...gaps.map(Math.abs)));
  check("first chunk heard at its play time", Math.abs(errs[0].ms) < 0.01, errs[0].ms);
  check("no drift → no corrections", errs.every((e) => e.rate === 1) && s.stats.hard === 0 && s.stats.dropouts === 0);
}

// --- 80 ppm drift over 2 minutes: glides, stays within a millisecond
{
  const { errs, s } = run({ drift: 80e-6, seconds: 120 });
  const late = errs.filter((e) => e.i > 50);
  const worst = Math.max(...late.map((e) => Math.abs(e.ms)));
  check("80 ppm drift: stays within 1.5 ms for 2 minutes", worst < 1.5, worst.toFixed(3) + " ms");
  check("…by gliding (rate within ±0.05 %), never a hard correction", s.stats.hard === 0 && errs.some((e) => e.rate !== 1) && errs.every((e) => Math.abs(e.rate - 1) <= 0.0005 + 1e-12));
  const { errs: uncorrected } = run({ drift: 80e-6, seconds: 120, onChunk: (i, x) => { x.s.gliding = false; x.s.smooth = 0; } });
  check("(without gliding it would drift ~9 ms)", Math.abs(uncorrected[uncorrected.length - 1].ms) > 5, uncorrected[uncorrected.length - 1].ms);
}

// --- a 30 ms jump in the clock: one hard correction, back in sync at once
{
  const { errs, s } = run({ seconds: 8, onChunk: (i, x) => { if (i === 40) x.setOffset(3e9 + 30e6); } });
  check("30 ms clock jump → one hard correction, counted as a dropout", s.stats.hard === 1 && s.stats.dropouts === 1, JSON.stringify(s.stats));
  const after = errs.filter((e) => e.i >= 40);
  // the scheduler now believes the new clock: heard 30 ms before the old timeline, on the new one
  check("…and the next chunks are on time", after.every((e) => Math.abs(e.ms + 30) < 0.05), after.slice(0, 3).map((e) => e.ms.toFixed(2)).join(","));
}

// --- the same jump right after the start counts as settling, not as a dropout
{
  const { s } = run({ seconds: 4, onChunk: (i, x) => { if (i === 3) x.setOffset(3e9 + 30e6); } });
  check("jump right after starting: settling, not a dropout", s.stats.hard === 1 && s.stats.settled === 1 && s.stats.dropouts === 0, JSON.stringify(s.stats));
}
// --- the output timestamp jumping (browser revises its latency) also opens a settling window
{
  let now = 1000, off = 0;
  const ctx = new FakeAudioContext({ nowMs: () => now });
  const real = ctx.getOutputTimestamp.bind(ctx);
  ctx.getOutputTimestamp = () => { const t = real(); return { ...t, contextTime: t.contextTime - off }; };
  const s = new Scheduler(ctx, exactClock(0), () => now * 1e6);
  s.configure(48000, 1);
  let at = (now + 300) * 1e6;
  for (let k = 0; k < 80; k++) { // 8 s of 100 ms chunks
    while (at / 1e6 - now > 1000) now += 10;
    if (k === 50) off = 0.048; // the browser now says the output is 48 ms later
    s.push(at, [new Float32Array(4800)]);
    at += 100e6;
  }
  check("output timestamp jump: corrected as settling", s.stats.hard === 1 && s.stats.settled === 1 && s.stats.dropouts === 0, JSON.stringify(s.stats));
}

// --- flush, late audio, suspended context
{
  let now = 1000;
  const ctx = new FakeAudioContext({ nowMs: () => now });
  const s = new Scheduler(ctx, exactClock(0), () => now * 1e6);
  s.configure(48000, 1);
  for (let k = 0; k < 10; k++) s.push((now + 200 + k * 100) * 1e6, [new Float32Array(4800)]);
  check("audio buffered ahead", s.bufferedMs() > 1000, s.bufferedMs());
  now += 300;
  s.flush();
  check("flush stops what hasn't played", ctx.sources.filter((n) => n.stopped).length >= 8 && s.bufferedMs() === 0);
  const before = ctx.sources.length;
  s.push((now - 50) * 1e6, [new Float32Array(9600)]); // 200 ms chunk that should have started 50 ms ago
  const late = ctx.sources[before];
  // 50 ms past + 40 ms output latency + 30 ms start margin = 120 ms skipped; the rest is on time
  check("late chunk: the past part is skipped, the rest on time", late && Math.abs(late.buffer.length - (9600 - 48 * 120)) <= 1
    && Math.abs(ctx.heardAt(late.when) - (late.playAt / 1e6)) < 0.05, late?.buffer.length);
  check("…not counted as a dropout (nothing was playing)", s.stats.dropouts === 0);
  ctx.state = "suspended";
  const n = ctx.sources.length;
  s.push((now + 500) * 1e6, [new Float32Array(4800)]);
  check("suspended context: nothing scheduled", ctx.sources.length === n);
}

// ======================================================================= part 2: live server
{
  const outs0 = await api("/outputs");
  let ctx = null;
  const ep = new WebEndpoint({
    url: B.replace(/^http/, "ws") + "/api/endpoint",
    id: "web-test0000000001",
    name: defaultName({ userAgent: "Firefox/140.0 Linux" }),
    WebSocket,
    AudioContext: class extends FakeAudioContext { constructor() { super({ drift: 60e-6, latencyMs: 45, state: "suspended" }); ctx = this; } },
  });
  const states = [];
  ep.o.onChange = (s) => states.push(s);
  ep.start();
  let out = null;
  for (let i = 0; i < 40 && !out; i++) { await sleep(100); out = (await api("/outputs")).find((o) => o.id === "ep:web-test0000000001"); }
  check("the browser shows up as an output with its zone", out?.kind === "browser" && !!out.zone_id && out.name === "Firefox on Linux", JSON.stringify(out));
  check("not yet allowed to play: blocked", ep.state === "blocked" && ep.status().needs_gesture === true, ep.state);
  await ep.unlock();
  check("after the gesture: connected", ep.state === "connected", ep.state);
  await sleep(1500);
  check("clock synced over the WebSocket", ep.clock.ready && ep.clock.uncertaintyMs < 5, ep.clock.uncertaintyMs);

  const album = (await api("/albums")).find((a) => a.title === "Sync"); // 40 s stereo, 48 kHz
  await api(`/zones/${out.zone_id}/queue`, { method: "POST", body: JSON.stringify({ album_id: album.id, mode: "replace" }) });
  await sleep(9000);
  check("playing", ep.state === "playing", states.join(">"));
  const errs = ctx.sources.filter((n) => !n.stopped).map((n) => {
    const heardServer = ep.clock.toServer(ctx.heardAt(n.when) * 1e6);
    return { when: n.when, ms: (heardServer - n.playAt) / 1e6 };
  });
  check("audio scheduled", ctx.sources.length > 20, ctx.sources.length);
  // The test tone is a 440 Hz sine; the buffers must hold it, not silence.
  const rms = (a) => Math.sqrt(a.reduce((x, v) => x + v * v, 0) / a.length);
  const levels = ctx.sources.slice(5, 15).map((n) => rms(n.buffer.data[0]));
  check("the buffers contain the music (not silence)", levels.every((l) => l > 0.05), levels.map((l) => l.toFixed(3)).join(","));
  check("every chunk set to be heard within 2 ms of its play time", errs.length > 0 && errs.every((e) => Math.abs(e.ms) < 2), errs.map((e) => e.ms.toFixed(2)).slice(-5).join(","));
  check("no dropouts", ep.sched.stats.dropouts === 0, JSON.stringify(ep.sched.stats));
  check("scheduled ahead (browser buffer)", ep.sched.bufferedMs() > 1500, ep.sched.bufferedMs());
  await sleep(2500);
  const zone = (await api("/zones")).find((z) => z.id === out.zone_id);
  const h = zone?.signal_path?.outputs?.find((o) => o.output_id === out.id)?.health;
  check("health reported to the server (latency, buffer, sync)", h && Math.abs(h.latency_ms - 45) < 2 && h.buffered_ms > 1000 && h.sync_error_ms != null, JSON.stringify(h));

  // seek: the server flushes, the browser drops what it scheduled and lines up again
  const stoppedBefore = ctx.sources.filter((n) => n.stopped).length;
  await api(`/zones/${out.zone_id}/control`, { method: "POST", body: JSON.stringify({ action: "seek", position_ms: 1000 }) });
  await sleep(2500);
  check("seek: scheduled audio stopped", ctx.sources.filter((n) => n.stopped).length > stoppedBefore);
  const after = ctx.sources.filter((n) => !n.stopped && n.when > ctx.currentTime - 1);
  check("…and the new audio is on time", after.length > 3 && after.every((n) => Math.abs((ep.clock.toServer(ctx.heardAt(n.when) * 1e6) - n.playAt) / 1e6) < 2));

  // the tab loses audio (e.g. the OS took the device): blocked, reported
  ctx.setState("suspended");
  check("suspended context: blocked and needs a gesture", ep.state === "blocked" && ep.status().needs_gesture);
  await sleep(2600);
  const hz = (await api("/zones")).find((z) => z.id === out.zone_id);
  const hh = hz?.signal_path?.outputs?.find((o) => o.output_id === out.id)?.health;
  check("…shown on every controller: needs a click", hh?.needs_gesture === true && /click anywhere/.test(hh?.warning || ""), JSON.stringify(hh));
  await ep.unlock();
  await api(`/zones/${out.zone_id}/control`, { method: "POST", body: JSON.stringify({ action: "stop" }) });

  ep.stop();
  let gone = false;
  for (let i = 0; i < 30 && !gone; i++) { await sleep(100); gone = !(await api("/outputs")).some((o) => o.id === "ep:web-test0000000001"); }
  check("stop: the output disappears", gone);
  check("other outputs untouched", (await api("/outputs")).length === outs0.length);
}

// ======================================================================= part 3: FLAC
{
  let ctx = null;
  const ep = new WebEndpoint({
    url: B.replace(/^http/, "ws") + "/api/endpoint", id: "web-test0000000002", name: "Flac Browser", WebSocket,
    AudioDecoder: FakeAudioDecoder,
    AudioContext: class extends FakeAudioContext { constructor() { super({ latencyMs: 30 }); ctx = this; } },
  });
  ep.start();
  let out = null;
  for (let i = 0; i < 40 && !out; i++) { await sleep(100); out = (await api("/outputs")).find((o) => o.id === "ep:web-test0000000002"); }
  check("FLAC: asks for FLAC when the browser can decode it", ep.format === "flac" && !!out, ep.format);
  await sleep(1200);
  const album = (await api("/albums")).find((a) => a.title === "Sync");
  await api(`/zones/${out.zone_id}/queue`, { method: "POST", body: JSON.stringify({ album_id: album.id, mode: "replace" }) });
  await sleep(5000);
  const cfg = FakeAudioDecoder.configs.at(-1);
  check("FLAC: decoder set up for the stream (48 kHz stereo)", cfg?.sampleRate === 48000 && cfg?.numberOfChannels === 2, JSON.stringify(cfg && { r: cfg.sampleRate, c: cfg.numberOfChannels }));
  const live = ctx.sources.filter((n) => !n.stopped);
  check("FLAC: decoded audio scheduled", live.length > 10 && live.every((n) => n.buffer.data[0][0] === 0.25), live.length);
  const errs = live.map((n) => (ep.clock.toServer(ctx.heardAt(n.when) * 1e6) - n.playAt) / 1e6);
  check("FLAC: on time like PCM (within 2 ms)", errs.every((e) => Math.abs(e) < 2), errs.slice(-3).map((e) => e.toFixed(2)).join(","));
  const gaps = live.slice(1).map((n, k) => n.when - (live[k].when + live[k].buffer.length / 48000 / live[k].playbackRate.value));
  check("FLAC: back to back", gaps.every((g) => Math.abs(g) < 1e-6), Math.max(...gaps.map(Math.abs)));
  await sleep(2200);
  const zone = (await api("/zones")).find((z) => z.id === out.zone_id);
  const steps = zone?.signal_path?.outputs?.find((o) => o.output_id === out.id)?.steps.map((x) => x.label).join(" | ") || "";
  check("FLAC: signal path says so", steps.includes("Hearth web stream · FLAC"), steps);
  // a decoder failure falls back to PCM
  ep.flacError(new Error("test"));
  await sleep(2500);
  check("FLAC failure → reconnects with 24-bit PCM", ep.format === "s24" && ep.state !== "off", ep.format);
  await api(`/zones/${(await api("/outputs")).find((o) => o.id === "ep:web-test0000000002")?.zone_id}/control`, { method: "POST", body: JSON.stringify({ action: "stop" }) }).catch(() => {});
  ep.stop();
}

console.log(JSON.stringify({ failures }));
process.exit(0);
