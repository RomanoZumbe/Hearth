// Unit tests for the parts that don't need a browser: node --test browser/test/
"use strict";
const test = require("node:test");
const assert = require("node:assert");
const { Framer } = require("../src/framer.js");
const Hep = require("../src/hep.js");

const sine = (n, rate, f, start = 0) => Float32Array.from({ length: n }, (_, i) => 0.5 * Math.sin((2 * Math.PI * f * (start + i)) / rate));

test("same rate: blocks of 20 ms, samples pass through", () => {
  const frames = [];
  const fr = new Framer(48000, 48000, 2, (f) => frames.push(f));
  const l = sine(4096, 48000, 1000);
  const r = l.map((x) => -x);
  fr.push([l, r]);
  assert.strictEqual(frames.length, Math.floor(4096 / 960));
  assert.strictEqual(frames[0].length, 1920);
  // frame index k of the output is input k-1 (the first sample is repeated once)
  assert.strictEqual(frames[0][2 * 10], Math.round(l[9] * 32767));
  assert.strictEqual(frames[0][2 * 10 + 1], Math.round(r[9] * 32768));
});

test("44.1 → 48 kHz: the right number of samples, and no jumps at block edges", () => {
  const out = [];
  const fr = new Framer(44100, 48000, 2, (f) => out.push(...f));
  let t = 0;
  for (let b = 0; b < 50; b++) {
    const n = 4096;
    const x = sine(n, 44100, 440, t);
    t += n;
    fr.push([x, x]);
  }
  const frames = out.length / 2;
  const expected = (t * 48000) / 44100;
  assert.ok(Math.abs(frames - expected) < 960 + 2, `${frames} vs ${expected}`);
  // a 440 Hz sine at 0.5 changes by at most 2π·440/48000·0.5 per sample ≈ 0.029 (≈ 944 in s16)
  let worst = 0;
  for (let i = 2; i < out.length; i += 2) worst = Math.max(worst, Math.abs(out[i] - out[i - 2]));
  assert.ok(worst < 1000, `jump of ${worst}`);
});

test("mono input goes to both channels, loud input is clipped", () => {
  const frames = [];
  const fr = new Framer(48000, 48000, 2, (f) => frames.push(f));
  fr.push([new Float32Array(960 * 2).fill(1.5)]);
  assert.strictEqual(frames[0][0], 32767);
  assert.strictEqual(frames[0][1], 32767);
  assert.ok(fr.takePeak() >= 1.5);
  assert.strictEqual(fr.takePeak(), 0);
});

test("hello and capture data encode as the server expects", () => {
  const h = new Uint8Array(Hep.hello({ id: "browser-ab", name: "Firefox on Linux", version: "0.9.0", key: "tok" }));
  assert.strictEqual(h[0], 1);
  const j = JSON.parse(new TextDecoder().decode(h.subarray(1)));
  assert.deepStrictEqual(j, { protocol: 1, id: "browser-ab", name: "Firefox on Linux", version: "0.9.0", capture: true, playback: false, kind: "browser-tab", key: "tok" });
  const d = new Uint8Array(Hep.captureData(Int16Array.from([1, -2, 32767, -32768])));
  assert.deepStrictEqual([...d], [11, 1, 0, 0xfe, 0xff, 0xff, 0x7f, 0x00, 0x80]);
});

test("capture start and welcome decode", () => {
  const b = new Uint8Array(7);
  b[0] = 9;
  new DataView(b.buffer).setUint32(1, 48000, true);
  new DataView(b.buffer).setUint16(5, 2, true);
  assert.deepStrictEqual(Hep.decode(b.buffer), { type: "capture-start", rate: 48000, channels: 2 });
  const w = new Uint8Array([2, ...new TextEncoder().encode('{"server":"Hearth"}')]);
  assert.deepStrictEqual(Hep.decode(w.buffer), { type: "welcome", server: "Hearth" });
  assert.deepStrictEqual(Hep.decode(new Uint8Array([10]).buffer), { type: "capture-stop" });
});

test("stale blocks after a busy spell are recognised by their playback times", () => {
  const { stale } = require("../src/capture.js");
  const blk = 4096 / 44100;
  // what Chromium fired around a 1.5 s stall of the page (measured)
  const times = [1.4135, 1.5151, 1.6051, 3.1144, 3.1144, 3.1144, 3.1144, 3.184, 3.274, 3.364];
  const out = [];
  let last = null;
  for (const t of times) { out.push(stale(last, t, blk)); last = t; }
  assert.deepStrictEqual(out, [false, false, false, true, true, true, true, false, false, false]);
  assert.strictEqual(stale(null, 1, blk), false, "the first block");
  assert.strictEqual(stale(1, 0, blk), false, "no playback time");
  // Firefox: queued blocks keep their own, consecutive times
  assert.strictEqual(stale(1, 1 + blk, blk), false);
});
