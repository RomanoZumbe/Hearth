// Unit test "wavejs": web/wave.js on its own (no browser, no server). Colour parsing and
// resolution (tokens, Now Playing's cover colour, plain colours win), geometry of every
// renderer for both sources, and painting into a recording 2D context (centre line, glow,
// playhead, played/rest split). Run via tests/run.sh.
const W = await import(new URL("../../web/wave.js", import.meta.url));
let failures = 0;
const check = (name, ok, info = "") => { console.log(`${ok ? "PASS" : "FAIL"}  ${name}${ok ? "" : `  — ${info}`}`); if (!ok) failures++; };

// ---- colours
check("hex colours", JSON.stringify(W.parseColor("#f0a")) === "[255,0,170,1]" && W.parseColor("#ff3cac80")[3] > 0.49 && W.parseColor("#ff3cac80")[3] < 0.51);
check("rgb/rgba", JSON.stringify(W.parseColor("rgba(10, 20, 30, 0.5)")) === "[10,20,30,0.5]" && JSON.stringify(W.parseColor("rgb(100% 0% 0%)")) === "[255,0,0,1]");
check("hsl", JSON.stringify(W.parseColor("hsl(120, 100%, 50%)")) === "[0,255,0,1]");
check("tokens and junk aren't colours", W.parseColor("accent") === null && W.parseColor("url(x)") === null && W.parseColor("#12") === null);
const tokens = { accent: [200, 50, 50, 1], "accent-2": [250, 150, 50, 1], text: [230, 230, 230, 1], "text-2": [180, 180, 180, 1], "text-3": [120, 120, 120, 1], line: [60, 60, 60, 1], bg: [10, 10, 10, 1], cover: [40, 90, 200, 1] };
const hearth = W.fullLook({});
let col = W.resolveColors(hearth, tokens);
check("defaults follow the UI theme", col.played.join() === "200,50,50,1" && col.played2.join() === "250,150,50,1" && col.rest.join() === "120,120,120,1" && col.restA === 0.55);
col = W.resolveColors(hearth, tokens, { nowPlaying: true });
check("Now Playing: accent is the cover colour", col.played.join() === "40,90,200,1" && col.glow.join() === "40,90,200,1");
col = W.resolveColors(W.fullLook({ colors: { cover: false } }), tokens, { nowPlaying: true });
check("…unless the wave theme keeps the accent", col.played.join() === "200,50,50,1");
col = W.resolveColors(W.fullLook({ colors: { played: "#00ff00", rest: "text", "rest-opacity": 0.3 } }), tokens, { nowPlaying: true });
check("a plain colour in the theme wins; tokens still resolve", col.played.join() === "0,255,0,1" && col.rest.join() === "230,230,230,1" && col.restA === 0.3);
col = W.resolveColors(hearth, tokens, { override: { played: "#123456" } });
check("an override comes first", col.played.join() === "18,52,86,1");
const ui = { played: "#ffb000", glow: "accent-2", "rest-opacity": 0.2 };
col = W.resolveColors(W.fullLook({ colors: { played: "accent", "played-2": "#00ff00" } }), tokens, { uiWave: ui });
check("UI theme's [wave] colour where the wave theme names a token", col.played.join() === "255,176,0,1" && col.glow.join() === "250,150,50,1");
check("…but a plain colour in the wave theme wins", col.played2.join() === "0,255,0,1");
check("…rest opacity from the UI theme when the wave theme leaves it", col.restA === 0.2);
col = W.resolveColors(W.fullLook({ colors: { "rest-opacity": 0.7 } }), tokens, { uiWave: ui });
check("…the wave theme's own opacity wins", col.restA === 0.7);
col = W.resolveColors(W.fullLook({}), tokens, { uiWave: ui, override: { played: "#123456", "rest-opacity": 0.9 } });
check("profile override beats the UI theme", col.played.join() === "18,52,86,1" && col.restA === 0.9);

// ---- data
const wf = new Uint8Array(2001); wf[0] = 2;
for (let i = 0; i < 1000; i++) { wf[1 + i] = 120 + Math.round(120 * Math.abs(Math.sin(i / 60))); wf[1001 + i] = (i * 7) % 255; }
const bars = W.waveformBars(wf, 100);
check("waveform bars: spread 0..1", bars.heights.length === 100 && Math.max(...bars.heights) === 1 && Math.min(...bars.heights) < 0.2);
check("…cached per width", W.waveformBars(wf, 100) === bars && W.waveformBars(wf, 50) !== bars);
const trace = Float32Array.from({ length: 64 }, (_, i) => Math.sin(i / 3) * 0.5);
const env = W.traceEnvelope(trace, 16, 2);
check("live envelope (with gain, capped at 1)", env.length === 16 && env.every((v) => v >= 0 && v <= 1) && Math.max(...env) > 0.9);

// ---- geometry
const shape = W.fullLook({}).shape;
const vals = Float32Array.from({ length: 10 }, (_, i) => i / 9);
let g = W.magnitudeGeometry("mirror-bars", vals, { w: 30, h: 40, dpr: 1, shape });
check("mirror bars: one per slot, centred, 3 px apart", g.items.length === 10 && g.items[1].x === 3 && g.items.every((it) => Math.abs(it.y + it.h / 2 - 20) < 0.01));
g = W.magnitudeGeometry("bars", vals, { w: 30, h: 40, dpr: 1, shape: { ...shape, baseline: "bottom" } });
const bottom = 40 - (40 - 40 * shape.height) / 2;
check("bars on the bottom baseline", g.items.every((it) => Math.abs(it.y + it.h - bottom) < 0.01));
g = W.magnitudeGeometry("blocks", vals, { w: 40, h: 40, dpr: 1, shape: { ...shape, "bar-width": 3, gap: 1 } });
check("blocks: lit cells grow with the value, mirrored", g.items.filter((it) => it.i === 9).length > g.items.filter((it) => it.i === 3).length && g.items.filter((it) => it.i === 0).length === 0 && g.items.filter((it) => it.i === 9).length % 2 === 0);
g = W.magnitudeGeometry("dots", vals, { w: 30, h: 40, dpr: 1, shape });
check("dots: two per slot around the centre", g.items.length === 20 && g.items.every((it) => it.w === it.h));
check("slots fit the width", W.slotCount(300, 2, shape) === 50);
let p = W.pathGeometry("live", [0, 1, -1], { w: 100, h: 40, shape });
check("live path: the trace itself", p.upper.length === 3 && p.upper[1][1] < 20 && p.upper[2][1] > 20 && !p.lower);
p = W.pathGeometry("waveform", [0.5, 1], { w: 100, h: 40, shape });
check("waveform path: an envelope and its mirror", p.upper.length === 2 && p.lower && p.upper[1][1] < 20 && p.lower[1][1] > 20);

// ---- painting into a recording context
const recorder = () => {
  const log = [];
  const ctx = new Proxy({}, {
    get(_, k) {
      if (k === "log") return log;
      if (k === "createLinearGradient") return (...a) => ({ grad: a, addColorStop() {} });
      return (...a) => log.push([k, ...a]);
    },
    set(_, k, v) { log.push(["set", k, v]); return true; },
  });
  return ctx;
};
const size = { w: 300, h: 40, dpr: 1 };
const sources = { waveform: { source: "waveform", bars: (n) => W.waveformBars(wf, n) }, live: { source: "live", trace, gain: 1 } };
let allOk = true;
for (const r of W.RENDERERS) {
  for (const [name, data] of Object.entries(sources)) {
    const ctx = recorder();
    const look = W.fullLook({ shape: { renderer: r, "live-renderer": r } });
    try {
      const d = W.paintWave(ctx, size, data, 0.4, look, W.resolveColors(look, tokens));
      if (d.renderer !== r || !(d.items > 0 || d.points > 1) || ctx.log.length < 3) { allOk = false; console.log("  ", r, name, JSON.stringify(d), ctx.log.length); }
    } catch (e) { allOk = false; console.log("  ", r, name, e.message); }
  }
}
check("every renderer paints with both sources", allOk);
const fullLine = (log) => log.filter((c) => c[0] === "fillRect" && c[3] >= 300 && c[4] <= 2);
let ctx = recorder();
W.paintWave(ctx, size, sources.live, 0.4, hearth, W.resolveColors(hearth, tokens));
check("Hearth: no line behind the wave", fullLine(ctx.log).length === 0);
check("…live line with glow", ctx.log.some((c) => c[0] === "set" && c[1] === "shadowBlur" && c[2] === 6) && ctx.log.some((c) => c[0] === "stroke"));
check("…played side clipped at the play position", ctx.log.some((c) => c[0] === "rect" && c[3] === 120));
ctx = recorder();
const lined = W.fullLook({ shape: { "center-line": "full" }, effects: { playhead: "line" } });
W.paintWave(ctx, size, sources.waveform, 0.4, lined, W.resolveColors(lined, tokens));
check("center-line = full draws one", fullLine(ctx.log).length === 1);
check("playhead line at the play position", ctx.log.some((c) => c[0] === "fillRect" && c[1] === 119 && c[3] === 2));
ctx = recorder();
W.paintWave(ctx, size, sources.waveform, 0.5, hearth, W.resolveColors(hearth, tokens));
const fills = ctx.log.filter((c) => c[0] === "set" && c[1] === "fillStyle").map((c) => c[2]);
check("played part in the accent, the rest muted", fills.some((f) => /^rgba\(2\d\d,\d+,\d+,1\)$/.test(f)) && fills.some((f) => f.startsWith("rgba(120,120,120,0.")));

// ---- music effects
let m = W.musicLevels(Array(40).fill(-80).map((v, i) => (i < 4 ? -12 : v)), -10);
check("music levels: loud bass, loud overall", m.bass > 0.9 && m.level > 0.9, JSON.stringify(m));
m = W.musicLevels(Array(40).fill(-90), -80);
check("…silence is 0", m.bass === 0 && m.level === 0);
check("which looks need the stream / animate", W.needsMusic(W.fullLook({ effects: { sparks: 0.3 } })) && !W.needsMusic(hearth) && W.animates(W.fullLook({ effects: { shimmer: 0.2 } })) && !W.animates(hearth));
const neon = W.fullLook({ effects: { sparks: 0.5, "bass-pulse": 0.5, shimmer: 0.3, trail: 0.5 } });
const sizeIn = { w: 300, h: 40, dpr: 1, frac: 0.5 };
let st = W.createFx();
for (let i = 0; i < 20; i++) W.stepFx(st, neon, { ...sizeIn, dt: 0.016, bass: 0.9, level: 0.2, fresh: true });
check("bass follows the music", st.bass > 0.8, st.bass);
W.stepFx(st, neon, { ...sizeIn, dt: 0.016, bass: 0.9, level: 0.9, fresh: true });
check("a jump in level throws sparks at the playhead", st.sparks.filter((p) => Math.abs(p.x - 150) < 3 && p.life > 0.55).length > 0, st.sparks.length);
const n0 = st.sparks.length;
for (let i = 0; i < 150; i++) W.stepFx(st, neon, { ...sizeIn, dt: 0.016, bass: 0, level: 0, fresh: false });
check("…they fall and die out", n0 > 0 && st.sparks.length === 0 && st.bass < 0.05 && st.activity < 0.1);
let light = W.createFx(), full = W.createFx();
W.stepFx(light, neon, { ...sizeIn, dt: 0.016, level: 0, fresh: true }, { light: true });
W.stepFx(light, neon, { ...sizeIn, dt: 0.016, level: 1, fresh: true }, { light: true });
W.stepFx(full, neon, { ...sizeIn, dt: 0.016, level: 0, fresh: true });
W.stepFx(full, neon, { ...sizeIn, dt: 0.016, level: 1, fresh: true });
check("touch devices: fewer sparks", light.sparks.length > 0 && light.sparks.length < full.sparks.length, `${light.sparks.length} vs ${full.sparks.length}`);
const red = W.createFx();
W.stepFx(red, neon, { ...sizeIn, dt: 0.016, level: 0, fresh: true }, { reduced: true });
W.stepFx(red, neon, { ...sizeIn, dt: 0.016, bass: 1, level: 1, fresh: true }, { reduced: true });
check("reduce motion: no sparks, no swell", red.sparks.length === 0 && red.bass === 0 && red.reduced);
st = W.createFx();
for (let i = 0; i < 10; i++) W.stepFx(st, neon, { ...sizeIn, dt: 0.016, fresh: true, trace });
check("trails keep a few earlier traces", st.trails.length === 4, st.trails.length);
// painting with effects
const heightSum = (log) => log.filter((c) => c[0] === "roundRect").reduce((a, c) => a + c[4], 0);
const pulsed = W.createFx(); pulsed.bass = 1;
const bassy = W.fullLook({ effects: { "bass-pulse": 1 } });
let c1 = recorder(), c2 = recorder();
W.paintWave(c1, size, sources.waveform, 0.5, bassy, W.resolveColors(bassy, tokens), W.createFx());
W.paintWave(c2, size, sources.waveform, 0.5, bassy, W.resolveColors(bassy, tokens), pulsed);
check("bass pulse: the bars swell", heightSum(c2.log) > heightSum(c1.log) * 1.2, `${heightSum(c1.log)} → ${heightSum(c2.log)}`);
const shimmer = W.fullLook({ effects: { shimmer: 0.5 } });
c1 = recorder();
const running = W.createFx(); running.t = 1;
W.paintWave(c1, size, sources.waveform, 0.5, shimmer, W.resolveColors(shimmer, tokens), running);
check("shimmer lights only what's drawn (source-atop)", c1.log.some((c) => c[0] === "set" && c[1] === "globalCompositeOperation" && c[2] === "source-atop"));
c2 = recorder();
W.paintWave(c2, size, sources.waveform, 0.5, shimmer, W.resolveColors(shimmer, tokens), red);
check("…not with reduce motion", !c2.log.some((c) => c[0] === "set" && c[2] === "source-atop"));
const sparky = W.createFx(); sparky.sparks = [{ x: 10, y: 10, vx: 0, vy: 0, life: 0.5, size: 2 }, { x: 20, y: 5, vx: 0, vy: 0, life: 0.3, size: 2 }];
c1 = recorder();
let drawn = W.paintWave(c1, size, sources.waveform, 0.5, neon, W.resolveColors(neon, tokens), sparky);
check("sparks drawn", drawn.sparks === 2 && c1.log.filter((c) => c[0] === "arc").length >= 2);
const groove = W.fullLook({ shape: { renderer: "ribbon", baseline: "bottom" }, effects: { reflection: 0.4 } });
c1 = recorder(); c1.canvas = {};
const withCanvas = new Proxy(c1, { get: (t, k) => (k === "canvas" ? {} : t[k]) });
W.paintWave(withCanvas, size, sources.waveform, 0.5, groove, W.resolveColors(groove, tokens), W.createFx());
check("reflection: the wave mirrored below (drawImage), faded out", c1.log.some((c) => c[0] === "drawImage") && c1.log.some((c) => c[0] === "set" && c[2] === "destination-out"));
const quiet = W.createFx(); quiet.activity = 0;
c1 = recorder();
W.paintWave(c1, size, sources.live, 0.5, hearth, W.resolveColors(hearth, tokens), quiet);
check("a paused live wave fades out (no stray line)", c1.log.some((c) => c[0] === "set" && c[1] === "globalAlpha" && c[2] === 0.25));

const touch = W.createFx(); touch.light = true;
c1 = recorder();
W.paintWave(c1, size, sources.live, 0.5, W.fullLook({ effects: { glow: 12 } }), W.resolveColors(hearth, tokens), touch);
check("touch devices: glow capped", c1.log.some((c) => c[0] === "set" && c[1] === "shadowBlur" && c[2] === 3) && !c1.log.some((c) => c[0] === "set" && c[1] === "shadowBlur" && c[2] === 12));

console.log(JSON.stringify({ failures }));
process.exit(0);
