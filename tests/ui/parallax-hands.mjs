// Parallax plugin, hand gestures (plan/parallax.md P8, P9): the pure helpers and the gesture
// state machine of plugins/parallax/web/track/hands.js, fed with synthetic hands (a simple
// 21-joint hand model, projected through a pinhole camera like MediaPipe's image landmarks,
// plus its metric world landmarks). No server, no camera, no model:
//   node tests/ui/parallax-hands.mjs        (exit 1 on a failure)
import { fileURLToPath } from "node:url";

const HANDS = fileURLToPath(new URL("../../plugins/parallax/web/track/hands.js", import.meta.url));
const H = await import(HANDS);

let failed = 0, passed = 0;
const check = (name, ok, extra = "") => {
  if (ok) { passed++; console.log(`  ok  ${name}`); } else { failed++; console.log(`  FAIL ${name} ${extra}`); }
};

// ---------------------------------------------------------------- synthetic hands
const ASPECT = 16 / 9, HFOV = 60, TAN = Math.tan(HFOV * Math.PI / 360);
const SCREEN = { widthCm: 31, heightCm: 17.4 };
const deg = (d) => d * Math.PI / 180;
// local hand in cm: wrist at the origin, fingers up (+y), palm towards the camera (curling
// bends the fingers towards it, -z)
const THUMB = [[1.8, 1.5], [3.4, 3.5], [4.6, 5.3], [5.6, 6.8]];
const MCP = [[2.3, 8.6], [0.5, 9.2], [-1.3, 8.8], [-2.9, 7.9]];
const LEN = [[3.9, 2.3, 1.9], [4.4, 2.8, 2.0], [4.0, 2.6, 1.9], [3.1, 1.8, 1.7]];
const SPREAD = [0.08, 0, -0.08, -0.18];
const BEND = [deg(80), deg(100), deg(70)];

/** p: { cx, cy (cm, camera image space: +x image right, +y image down), D (cm to the camera),
 *  curl (0..1 or [4]), roll, yaw (rad), gap (cm: thumb tip next to the index tip = pinch) } */
function hand(p = {}) {
  const { cx = 0, cy = 0, D = 60, roll = 0, yaw = 0, gap = null } = p;
  const curl = Array.isArray(p.curl) ? p.curl : [0, 1, 2, 3].map(() => p.curl ?? 0);
  if (gap != null) curl[0] = Math.max(curl[0], 0.35);
  const pts = [[0, 0, 0], ...THUMB.map(([x, y]) => [x, y, -1])];
  for (let f = 0; f < 4; f++) {
    let [x, y] = MCP[f], z = 0, phi = 0;
    pts.push([x, y, z]);
    for (let j = 0; j < 3; j++) {
      phi += curl[f] * BEND[j];
      const a = SPREAD[f], l = LEN[f][j];
      x += l * Math.sin(a) * Math.cos(phi); y += l * Math.cos(a) * Math.cos(phi); z -= l * Math.sin(phi);
      pts.push([x, y, z]);
    }
  }
  if (gap != null) {
    const tip = pts[8];
    pts[4] = [tip[0] + gap, tip[1] - 0.3, tip[2]];
    pts[3] = pts[2].map((v, i) => v + 0.55 * (pts[4][i] - v));
  }
  const rot = pts.map(([x, y, z]) => {
    let x1 = x * Math.cos(yaw) - z * Math.sin(yaw), z1 = x * Math.sin(yaw) + z * Math.cos(yaw);
    return [x1 * Math.cos(roll) - y * Math.sin(roll), x1 * Math.sin(roll) + y * Math.cos(roll), z1];
  });
  const c = [0, 5, 9, 13, 17].reduce((s, i) => s.map((v, k) => v + rot[i][k] / 5), [0, 0, 0]);
  const loc = rot.map((q) => q.map((v, k) => v - c[k]));
  const world = loc.map(([x, y, z]) => ({ x: x / 100, y: -y / 100, z: z / 100 }));
  const lm = loc.map(([x, y, z]) => {
    const X = cx + x, Y = cy - y, Z = D + z;
    return { x: 0.5 + X / (Z * 2 * TAN), y: 0.5 + Y * ASPECT / (Z * 2 * TAN), z: z / (D * 2 * TAN) };
  });
  return { lm, world };
}

let seed = 7;
const rand = () => { seed = (seed * 1664525 + 1013904223) >>> 0; return seed / 2 ** 32; };
const gauss = () => Math.sqrt(-2 * Math.log(rand() + 1e-12)) * Math.cos(2 * Math.PI * rand());

/** A frame as the live tracker builds it, with a little landmark jitter. */
function frame(p, jitter = 0.0015) {
  const h = hand(p);
  h.lm = h.lm.map((q) => ({ x: q.x + jitter * gauss(), y: q.y + jitter * gauss(), z: q.z }));
  return { ...h, at: H.imageToScreen(H.pinchPoint(h.lm), SCREEN), aspect: ASPECT };
}

/** Runs a script: segments { dur, p: (u 0..1, t) → params | null }, at `fps`. → events with t. */
function play(machine, segments, { fps = 30, t0 = 0 } = {}) {
  const out = [];
  let t = t0;
  for (const seg of segments) {
    const n = Math.max(1, Math.round(seg.dur * fps));
    for (let i = 0; i < n; i++) {
      t += 1 / fps;
      const p = typeof seg.p === "function" ? seg.p(i / n, t) : seg.p;
      for (const ev of machine.step(p ? frame(p) : null, t)) out.push({ ...ev, t });
    }
  }
  out.end = t;
  return out;
}
const types = (evs) => evs.map((e) => e.type).join(",");
const mk = (enabled) => H.createGestureMachine(enabled, { aspect: ASPECT, hfovDeg: HFOV });
const OPEN = { cx: 5, cy: 5, D: 55 };
const ARM = { dur: 0.75, p: OPEN };   // open palm, still: arms after ~0.5 s (+ debounce)

// ---------------------------------------------------------------- pure helpers
console.log("helpers");
check("isOpenPalm: open frontal hand", H.isOpenPalm(hand(OPEN).lm, ASPECT));
check("isOpenPalm: a little turned and tilted still counts", H.isOpenPalm(hand({ ...OPEN, yaw: deg(30), roll: deg(25) }).lm, ASPECT));
check("isOpenPalm: half closed (cup) is not open", !H.isOpenPalm(hand({ ...OPEN, curl: 0.5 }).lm, ASPECT));
check("isOpenPalm: fist is not open", !H.isOpenPalm(hand({ ...OPEN, curl: 1 }).lm, ASPECT));
check("isOpenPalm: one finger bent is not open", !H.isOpenPalm(hand({ ...OPEN, curl: [0, 0, 0.8, 0.8] }).lm, ASPECT));
check("isOpenPalm: side view (70°) is not open", !H.isOpenPalm(hand({ ...OPEN, yaw: deg(70) }).lm, ASPECT));
check("isOpenPalm: fingers sideways (hand at the head) is not open", !H.isOpenPalm(hand({ ...OPEN, roll: deg(90) }).lm, ASPECT));
check("isOpenPalm: fingers down is not open", !H.isOpenPalm(hand({ ...OPEN, roll: deg(180) }).lm, ASPECT));
check("isOpenPalm: pinching is not open", !H.isOpenPalm(hand({ ...OPEN, gap: 1 }).lm, ASPECT));
check("isOpenPalm: junk", !H.isOpenPalm(null) && !H.isOpenPalm([]));
const pa = H.pinchAmount(hand({ ...OPEN, gap: 1.5 }).world);
check("pinchAmount: thumb ↔ index in cm", Math.abs(pa - Math.hypot(1.5, 0.3)) < 0.05, pa);
check("pinchAmount: open hand is far apart", H.pinchAmount(hand(OPEN).world) > 6);
check("pinchAmount: no world landmarks → Infinity", H.pinchAmount(null) === Infinity);
check("detectSwipe: right and left", H.detectSwipe([{ x: 0, y: 0, t: 0 }, { x: 8, y: 1, t: 0.15 }, { x: 16, y: 1, t: 0.3 }]) === 1 && H.detectSwipe([{ x: 0, t: 0 }, { x: -16, t: 0.3 }]) === -1);
check("detectSwipe: too slow, too short, too diagonal → 0", H.detectSwipe([{ x: 0, t: 0 }, { x: 16, t: 0.6 }]) === 0 && H.detectSwipe([{ x: 0, t: 0 }, { x: 10, t: 0.2 }]) === 0 && H.detectSwipe([{ x: 0, y: 0, t: 0 }, { x: 16, y: 12, t: 0.3 }]) === 0 && H.detectSwipe([]) === 0);
for (const [D, yaw] of [[55, 0], [200, 0], [60, deg(40)]]) {
  const m = H.handMetrics(hand({ cx: 10, cy: -4, D, yaw }).lm, hand({ D, yaw }).world, ASPECT, HFOV);
  check(`handMetrics: depth from the hand's real size (D ${D}, yaw ${Math.round(yaw * 57.3)}°)`, Math.abs(m.depth - D) / D < 0.12, m.depth.toFixed(1));
  check(`handMetrics: position in real cm, mirrored (D ${D})`, Math.abs(m.pos.x + 10) < 2 && Math.abs(m.pos.y - 4) < 2, JSON.stringify(m.pos));
}
const s = H.imageToScreen({ x: 0.1, y: 0.5 }, SCREEN), s2 = H.imageToScreen({ x: 0.5, y: 0 }, SCREEN);
check("imageToScreen: mirrored, the inner 80% span the screen, clamped", Math.abs(s.x - SCREEN.widthCm / 2) < 1e-9 && s.y === 0 && s2.y === SCREEN.heightCm / 2);
check("pickHand: the biggest hand", H.pickHand([hand({ D: 120 }).lm, hand({ D: 50 }).lm], ASPECT) === 1 && H.pickHand([], ASPECT) === -1);

// ---------------------------------------------------------------- arming
console.log("arming");
{
  const m = mk();
  const ev = play(m, [{ dur: 0.35, p: OPEN }]);
  check("open still hand for 0.35 s does not arm yet", ev.length === 0 && !m.state().armed && m.state().armProgress > 0.3 && m.state().armProgress < 1, m.state().armProgress);
  const ev2 = play(m, [{ dur: 0.4, p: OPEN }], { t0: ev.end });
  check("…after ~0.5 s it arms, once", types(ev2) === "armed" && m.state().armed && m.state().armProgress === 1, types(ev2));
  check("…at about 0.5 s", ev2[0] && ev2[0].t > 0.5 && ev2[0].t < 0.7, ev2[0]?.t);
}
{
  const m = mk();
  const ev = play(m, [{ dur: 3, p: (u) => ({ ...OPEN, cx: 5 + 25 * Math.sin(u * 12) }) }]);
  check("an open hand that keeps moving never arms", ev.length === 0);
  const ev2 = play(m, [{ dur: 0.3, p: OPEN }, { dur: 0.15, p: { ...OPEN, curl: 0.8 } }, { dur: 0.3, p: OPEN }]);
  check("interrupted holds (closed in between) do not add up", ev2.length === 0, types(ev2));
}
{
  const m = mk();
  const ev = play(m, [{ dur: 0.2, p: OPEN }, { dur: 1 / 30, p: { ...OPEN, curl: 0.9 } }, { dur: 0.45, p: OPEN }]);
  check("a single closed glitch frame does not break the hold", types(ev) === "armed", types(ev));
}
{
  const m = mk();
  const ev = play(m, [
    { dur: 0.3, p: (u) => ({ ...OPEN, cx: 5 - 25 * u }) },              // swipe, unarmed
    { dur: 0.4, p: { ...OPEN, gap: 1 } },                               // pinch, unarmed
    { dur: 0.4, p: (u) => ({ ...OPEN, gap: 1, cy: 5 - 12 * u }) },
    { dur: 0.3, p: { ...OPEN, curl: 1 } },
  ]);
  check("no events before arming (swipe, pinch, fist)", ev.length === 0, types(ev));
}

// ---------------------------------------------------------------- swipe
console.log("swipe");
{
  const m = mk();
  const a = play(m, [ARM]);
  // the viewer moves the hand to their right = to the left in the (unmirrored) camera image
  const r = play(m, [{ dur: 0.25, p: (u) => ({ ...OPEN, cx: 5 - 22 * u }) }, { dur: 0.3, p: { ...OPEN, cx: -17 } }], { t0: a.end });
  check("swipe to the right → dir +1, once", types(r) === "swipe" && r[0].dir === 1, JSON.stringify(r));
  const back = play(m, [{ dur: 0.25, p: (u) => ({ ...OPEN, cx: -17 + 22 * u }) }], { t0: r.end });
  check("swiping straight back inside the cooldown does nothing", back.length === 0, types(back));
  const l = play(m, [{ dur: 0.6, p: { ...OPEN, cx: 5 } }, { dur: 0.25, p: (u) => ({ ...OPEN, cx: 5 + 22 * u }) }, { dur: 0.2, p: { ...OPEN, cx: 27 } }], { t0: back.end });
  check("swipe to the left → dir -1", types(l) === "swipe" && l[0].dir === -1, JSON.stringify(l));
  const fist = play(m, [{ dur: 0.6, p: { ...OPEN, cx: 27, curl: 1 } }, { dur: 0.25, p: (u) => ({ ...OPEN, curl: 1, cx: 27 - 22 * u }) }], { t0: l.end });
  check("a swipe needs no open hand (fist works too)", types(fist) === "swipe" && fist[0].dir === 1, types(fist));
  const slow = play(m, [{ dur: 1.5, p: (u) => ({ ...OPEN, curl: 1, cx: 5 - 25 * u }) }], { t0: fist.end + 0.0 });
  check("slow sideways movement is no swipe", !slow.some((e) => e.type === "swipe"), types(slow));
  const vert = play(mk(), [ARM, { dur: 0.25, p: (u) => ({ ...OPEN, cy: 5 + 22 * u, cx: 5 - 8 * u }) }]);
  check("mostly vertical movement is no swipe", types(vert) === "armed", types(vert));
}
{
  const m = mk();
  const a = play(m, [ARM]);
  const g = play(m, [{ dur: 1 / 30, p: { ...OPEN, cx: -40 } }, { dur: 0.3, p: OPEN }], { t0: a.end });
  check("a one-frame jump (glitch) is no swipe", g.length === 0, types(g));
}

// ---------------------------------------------------------------- palm
console.log("palm");
{
  const m = mk();
  const ev = play(m, [ARM, { dur: 1.5, p: OPEN }]);
  check("keeping the arming hold does not fire palm", types(ev) === "armed", types(ev));
  const p = play(m, [{ dur: 0.3, p: { ...OPEN, curl: 0.8 } }, { dur: 1.0, p: OPEN }], { t0: ev.end });
  check("close, open again and hold ~0.8 s → palm, once", types(p) === "palm", types(p));
  const at = p.find((e) => e.type === "palm");
  check("…about 0.8 s after reopening", at && at.t - ev.end > 0.3 + 0.8 && at.t - ev.end < 0.3 + 1.0, at && (at.t - ev.end).toFixed(2));
  const again = play(m, [{ dur: 1.5, p: OPEN }], { t0: p.end });
  check("holding on does not repeat it", again.length === 0, types(again));
  const moved = play(m, [{ dur: 0.4, p: (u) => ({ ...OPEN, cy: 5 - 10 * u }) }, { dur: 1.3, p: { ...OPEN, cy: -5 } }], { t0: again.end });
  check("moving the open hand away and holding again → palm", types(moved) === "palm", types(moved));
}
{
  const m = mk();
  const ev = play(m, [ARM, { dur: 0.25, p: (u) => ({ ...OPEN, cx: 5 - 22 * u }) }, { dur: 1.5, p: { ...OPEN, cx: -17 } }]);
  check("holding still after a swipe does not fire palm", types(ev) === "armed,swipe", types(ev));
}

// ---------------------------------------------------------------- pinch
console.log("pinch");
{
  const m = mk();
  const a = play(m, [ARM, { dur: 0.2, p: { ...OPEN, curl: 0.6 } }]);
  const one = play(m, [{ dur: 1 / 30, p: { ...OPEN, gap: 1 } }, { dur: 0.1, p: { ...OPEN, curl: 0.6 } }], { t0: a.end });
  check("a single pinched frame does not start a pinch", one.length === 0, types(one));
  const ev = play(m, [
    { dur: 0.2, p: { ...OPEN, gap: 1.5 } },
    { dur: 0.5, p: (u) => ({ ...OPEN, gap: 1.5, cy: 5 - 10 * u }) },   // 10 cm up
    { dur: 0.3, p: { ...OPEN, gap: 3.8, cy: -5 } },                    // between the thresholds: still pinching
  ], { t0: one.end });
  const start = ev.filter((e) => e.type === "pinch-start"), moves = ev.filter((e) => e.type === "pinch-move");
  check("pinch-start once, then pinch-move", start.length === 1 && moves.length > 10 && ev[0].type === "pinch-start", types(ev).slice(0, 60));
  check("pinch events carry at (screen cm) and purpose any", ev.every((e) => Number.isFinite(e.at?.x) && Number.isFinite(e.at?.y) && e.purpose === "any"));
  const lastDy = moves[moves.length - 1].dy;
  check("pinch-move dy ≈ 10 cm up", Math.abs(lastDy - 10) < 2, lastDy.toFixed(2));
  check("pinch-move dz ≈ 0 when not pulled", Math.abs(moves[moves.length - 1].dz) < 3, moves[moves.length - 1].dz.toFixed(2));
  check("hysteresis: 3.8 cm keeps the pinch", !ev.some((e) => e.type === "pinch-end") && m.state().pinch);
  const end = play(m, [{ dur: 0.2, p: { ...OPEN, gap: 6, cy: -5 } }], { t0: ev.end });
  check("opening wide ends it: pinch-end", end.filter((e) => e.type === "pinch-end").length === 1 && !m.state().pinch, types(end));
  const pull = play(m, [{ dur: 0.3, p: { ...OPEN, curl: 0.6 } }, { dur: 0.2, p: { ...OPEN, gap: 1 } }, { dur: 0.5, p: (u) => ({ ...OPEN, gap: 1, D: 55 + 12 * u }) }], { t0: end.end });
  const pm = pull.filter((e) => e.type === "pinch-move").pop();
  check("pulling towards the viewer: dz clearly > 0 (pulled 12 cm; dz is rough)", pm && pm.dz > 6 && pm.dz < 18, pm?.dz?.toFixed(2));
  const gone = play(m, [{ dur: 0.5, p: null }], { t0: pull.end });
  check("hand gone while pinching → pinch-end", types(gone).startsWith("pinch-end"), types(gone));
}
{
  const m = mk();
  const ev = play(m, [ARM, { dur: 0.3, p: { ...OPEN, gap: 1 } }, { dur: 4.5, p: { ...OPEN, gap: 1 } }]);
  check("holding a pinch keeps it armed past the disarm time", m.state().armed && !ev.some((e) => e.type === "disarmed"));
}

// ---------------------------------------------------------------- switches
console.log("switches");
const SWIPE = [ARM, { dur: 0.25, p: (u) => ({ ...OPEN, cx: 5 - 22 * u }) }, { dur: 0.2, p: { ...OPEN, cx: -17 } }];
const PALM = [ARM, { dur: 0.3, p: { ...OPEN, curl: 0.8 } }, { dur: 1.0, p: OPEN }];
const PINCH = [ARM, { dur: 0.3, p: { ...OPEN, gap: 1 } }, { dur: 0.3, p: { ...OPEN, gap: 6 } }];
check("swipe off: no swipe", types(play(mk({ swipe: false }), SWIPE)) === "armed");
check("palm off: no palm", types(play(mk({ palm: false }), PALM)) === "armed");
check("pinch and volume off: no pinch events", types(play(mk({ pinch: false, volume: false }), PINCH)) === "armed");
const vol = play(mk({ pinch: false }), PINCH).filter((e) => e.type.startsWith("pinch"));
check("pinch off, volume on: pinch events with purpose volume", vol.length > 2 && vol.every((e) => e.purpose === "volume"));
const grab = play(mk({ volume: false }), PINCH).filter((e) => e.type.startsWith("pinch"));
check("volume off: purpose grab", grab.length > 2 && grab.every((e) => e.purpose === "grab"));
check("all off: never arms", play(mk({ swipe: false, palm: false, pinch: false, volume: false }), [...PALM, ...SWIPE]).length === 0);
{
  const m = mk({ swipe: false });
  const a = play(m, [ARM]);
  m.setEnabled({ swipe: true });
  const r = play(m, [{ dur: 0.25, p: (u) => ({ ...OPEN, cx: 5 - 22 * u }) }], { t0: a.end });
  check("setEnabled switches a gesture on at runtime", types(r) === "swipe", types(r));
  m.setEnabled({ swipe: false, palm: false, pinch: false, volume: false });
  check("…and switching all off disarms", types(m.step(frame(OPEN), r.end + 0.03)) === "disarmed");
}

// ---------------------------------------------------------------- disarm
console.log("disarm");
{
  const m = mk();
  const ev = play(m, [ARM, { dur: 5, p: { ...OPEN, curl: 0.7 } }]);
  const d = ev.find((e) => e.type === "disarmed");
  check("disarms ~4 s after the last gesture", types(ev) === "armed,disarmed" && d.t - ev[0].t > 3.9 && d.t - ev[0].t < 4.2, d && (d.t - ev[0].t).toFixed(2));
  const after = play(m, [{ dur: 0.25, p: (u) => ({ ...OPEN, curl: 0.7, cx: 5 - 22 * u }) }], { t0: ev.end });
  check("…and then nothing fires", after.length === 0, types(after));
}
{
  const m = mk();
  const ev = play(m, [ARM, { dur: 3, p: { ...OPEN, curl: 0.7 } }, { dur: 0.25, p: (u) => ({ ...OPEN, curl: 0.7, cx: 5 - 22 * u }) }, { dur: 3, p: { ...OPEN, curl: 0.7, cx: -17 } }]);
  check("a gesture resets the disarm timer", types(ev) === "armed,swipe" && m.state().armed, types(ev));
}
{
  const m = mk();
  const ev = play(m, [ARM, { dur: 0.2, p: null }, { dur: 0.3, p: { ...OPEN, curl: 0.7 } }]);
  check("hand gone for 0.2 s: still armed", types(ev) === "armed" && m.state().armed);
  const g = play(m, [{ dur: 1.2, p: null }], { t0: ev.end });
  check("hand gone for > 1 s: disarmed", types(g) === "disarmed", types(g));
}
{
  const m = mk();
  play(m, [ARM, { dur: 0.2, p: { ...OPEN, gap: 1 } }]);
  check("reset(): pinch-end and disarmed", types(m.reset()) === "pinch-end,disarmed" && !m.state().armed);
}

// ---------------------------------------------------------------- 10 minutes of sitting
console.log("noise");
{
  // the hand wanders around the face, holding a cup, resting at the chin or the temple,
  // scratching, sometimes thumb and index together; slow (≤ ~10 cm/s), sometimes lost.
  // Unarmed the tracker runs every 2nd frame (15 fps).
  const m = mk();
  const events = [];
  let t = 0, cx = 0, cy = -15, D = 50, vx = 0, vy = 0;
  let pose = null, until = 0;
  const newPose = () => {
    const kind = rand();
    if (kind < 0.35) return { curl: 0.55 + 0.4 * rand(), yaw: deg(-40 + 80 * rand()), roll: deg(-30 + 60 * rand()) };  // cup
    if (kind < 0.55) return { curl: 0.3 + 0.5 * rand(), yaw: deg(50 + 40 * rand()), roll: deg(60 + 60 * rand()) };     // at the chin/temple
    if (kind < 0.7) return { curl: [0.1 * rand(), 0.6 + 0.3 * rand(), 0.8, 0.9], yaw: deg(20 * rand()), roll: deg(-20 + 40 * rand()) }; // pointing/scratching
    if (kind < 0.8) return { curl: 0.5, gap: 0.5 + 2 * rand(), yaw: deg(-30 + 60 * rand()), roll: deg(-20 + 40 * rand()) };              // fingers together
    if (kind < 0.9) return { curl: 0.4 + 0.2 * rand(), yaw: deg(-20 + 40 * rand()), roll: deg(150 + 60 * rand()) };    // hanging down
    return null;                                                                                                        // out of view
  };
  for (let i = 0; i < 600 * 15; i++) {
    t += 1 / 15;
    if (t >= until) { pose = newPose(); until = t + 1 + 8 * rand(); }
    vx += (gauss() * 4 - vx * 0.5) / 15; vy += (gauss() * 4 - vy * 0.5) / 15;
    const sp = Math.hypot(vx, vy); if (sp > 10) { vx *= 10 / sp; vy *= 10 / sp; }
    cx = Math.max(-25, Math.min(25, cx + vx / 15)); cy = Math.max(-25, Math.min(10, cy + vy / 15));
    D = Math.max(35, Math.min(70, D + gauss() * 0.2));
    const f = pose && rand() > 0.03 ? frame({ ...pose, cx, cy, D }, 0.003) : null;
    for (const ev of m.step(f, t)) events.push({ ...ev, t });
  }
  check("10 minutes of coffee cup and hand at the head: nothing fires", events.length === 0, JSON.stringify(events.slice(0, 5)));
}

console.log(`\n${passed} passed, ${failed} failed`);
console.log(JSON.stringify({ failures: failed }));
process.exit(failed ? 1 : 0);
