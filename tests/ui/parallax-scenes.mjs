// Parallax plugin: the scenes and the 3D UI (plugins/parallax/web/view/ui3d.js,
// scene-shelf.js, scene-planes.js). Runs on its own, no server: `node tests/ui/parallax-scenes.mjs`.
// First the pure helpers (text wrapping, layouts at laptop and TV scale), then a smoke test that
// builds both scenes with the real three.js (no rendering: canvases are stand-ins) and drives
// setItem / setUpNext / setColors / hover / lift / update / layout / dispose.
import { fileURLToPath } from "node:url";
import { dirname, resolve } from "node:path";

const HERE = dirname(fileURLToPath(import.meta.url));
const WEB = resolve(HERE, "../../plugins/parallax/web");
let failed = 0, passed = 0;
const check = (name, ok, extra = "") => {
  if (ok) passed++; else { failed++; console.error(`FAIL ${name}${extra ? `: ${extra}` : ""}`); }
};

// ---- a stand-in 2D canvas (Node has none): every call works, text is 0.55 em per character
function fakeCtx() {
  const state = { font: "10px sans-serif" };
  const fn = () => gradient;
  const gradient = { addColorStop() {} };
  return new Proxy(state, {
    get(t, k) {
      if (k === "measureText") return (s) => ({ width: s.length * 0.55 * (parseFloat(/(\d+(?:\.\d+)?)px/.exec(t.font)?.[1]) || 10) });
      if (k === "getImageData") return () => ({ data: [12, 34, 56, 255] });
      if (k in t) return t[k];
      return fn;
    },
    set(t, k, v) { t[k] = v; return true; },
    has(t, k) { return k in t; },
  });
}
let canvases = 0;
globalThis.document = {
  createElement(tag) {
    if (tag !== "canvas") throw new Error(tag);
    canvases++;
    const ctx = fakeCtx();
    return { width: 0, height: 0, getContext: () => ctx, style: {} };
  },
  documentElement: {},
};

const U = await import(`${WEB}/view/ui3d.js`);
const Shelf = await import(`${WEB}/view/scene-shelf.js`);
const Planes = await import(`${WEB}/view/scene-planes.js`);

// ---- text wrapping
const m = (s) => s.length; // one unit per character
check("wrapText: fits on one line", JSON.stringify(U.wrapText(m, "Hello world", 20, 2)) === '["Hello world"]');
check("wrapText: wraps at words", JSON.stringify(U.wrapText(m, "aaa bbb ccc", 7, 2)) === '["aaa bbb","ccc"]');
{
  const r = U.wrapText(m, "one two three four five six", 9, 2);
  check("wrapText: ellipsis on the last line", r.length === 2 && r[1].endsWith("…") && r.every((l) => l.length <= 9), JSON.stringify(r));
}
{
  const r = U.wrapText(m, "Supercalifragilisticexpialidocious", 10, 1);
  check("wrapText: a long word is cut with an ellipsis", r.length === 1 && r[0].length <= 10 && r[0].endsWith("…"), JSON.stringify(r));
  const r2 = U.wrapText(m, "Supercalifragilisticexpialidocious", 10, 4);
  check("wrapText: a long word breaks over lines", r2.length === 4 && r2.slice(0, 3).every((l) => l.length === 10), JSON.stringify(r2));
}
check("wrapText: empty", U.wrapText(m, "  ", 10, 2).length === 0 && U.wrapText(m, null, 10).length === 0);
check("wrapText: whitespace collapses", JSON.stringify(U.wrapText(m, " a \n  b ", 10)) === '["a b"]');
check("hueOf: stable and in range", U.hueOf("Abbey Road") === U.hueOf("Abbey Road") && U.hueOf("x") >= 0 && U.hueOf("x") < 360);
check("initialOf: first letter/digit", U.initialOf("  (the) beatles") === "T" && U.initialOf("¡Ñu!") === "Ñ" && U.initialOf("") === "♪" && U.initialOf("1999") === "1");
check("damp: converges, frame-rate independent", Math.abs(U.damp(0, 1, 5, 10) - 1) < 1e-6 && Math.abs(U.damp(U.damp(0, 1, 5, 0.05), 1, 5, 0.05) - U.damp(0, 1, 5, 0.1)) < 1e-9);
check("ICON_ACTIONS: the contract's actions", U.ICON_ACTIONS.play === "play_pause" && U.ICON_ACTIONS.prev === "previous" && U.ICON_ACTIONS.next === "next" && U.ICON_ACTIONS.calibrate === "calibrate");
check("pxPerCm: capped by the widest canvas", U.pxPerCm({ heightCm: 17 }, 20, { devicePixelRatio: 2, innerHeight: 1000 }) * 20 <= 2048);
check("upNextLabel", U.upNextLabel({ title: "A", artist: "B" }, false) === "UP NEXT  ·  A — B" && U.upNextLabel({ title: "A" }, true) === "A" && U.upNextLabel(null) === "");

// ---- layouts at laptop, 4:3 and TV scale
const SCREENS = { laptop: { widthCm: 31, heightCm: 17.4 }, square: { widthCm: 24, heightCm: 18 }, tv: { widthCm: 121.8, heightCm: 68.5 } };
for (const [nm, scr] of Object.entries(SCREENS)) {
  const hw = scr.widthCm / 2, hh = scr.heightCm / 2;
  for (const n of [1, 3, 6]) {
    const L = Shelf.layoutShelf(scr, n);
    const tag = `shelf ${nm} n=${n}`;
    check(`${tag}: n sleeves`, L.upNext.length === n);
    check(`${tag}: sleeves inside the room`, L.upNext.every((p) => p.x - p.size / 2 >= -hw && p.x + p.size / 2 <= hw && p.y - p.size / 2 >= -hh && p.z < 0 && p.z > -L.room.d), JSON.stringify(L.upNext));
    check(`${tag}: sleeves staggered backwards`, L.upNext.every((p, i) => i === 0 || (p.z < L.upNext[i - 1].z && p.x > L.upNext[i - 1].x)));
    check(`${tag}: sleeves on the board`, L.upNext.every((p) => Math.abs(p.y - p.size / 2 - L.shelf.y) < 0.05) && L.shelf.z1 < Math.min(...L.upNext.map((p) => p.z)));
    check(`${tag}: sleeves under the label`, L.upNext.every((p) => p.y + p.size / 2 < L.text.label.y));
    check(`${tag}: cover inside, left of the text`, L.cover.x - L.cover.size / 2 >= -hw && L.cover.y + L.cover.size / 2 <= hh && L.cover.x < L.text.x && L.cover.z < -1);
    check(`${tag}: text and controls at the glass, inside`, L.text.z <= 0 && L.text.z >= -3 && L.text.x + L.text.width <= hw && L.text.width > 0.2 * scr.widthCm && L.text.yTop <= hh);
    check(`${tag}: wave on the floor, inside, deep`, L.wave.x >= -hw && L.wave.x + L.wave.widthCm <= hw && L.wave.y >= -hh && L.wave.z > -3 && L.wave.depthCm > 0 && L.wave.depthCm <= L.room.d);
    check(`${tag}: the live lines stay under the board`, L.wave.y + L.wave.heightCm <= L.shelf.y + 0.02 * scr.heightCm, `${L.wave.y + L.wave.heightCm} vs ${L.shelf.y}`);
    check(`${tag}: sleeves don't stack on one spot`, n < 2 || L.upNext[1].x - L.upNext[0].x >= 0.5 * L.upNext[0].size);
    check(`${tag}: the board is below the controls`, L.shelf.y + L.upNext[0].size < L.text.controlsY - L.text.playCm / 2);
  }
  const P = Planes.layoutPlanes(scr, 6);
  const tag = `planes ${nm}`;
  check(`${tag}: cards deeper and deeper, the next one nearest`, P.cards.every((c, i) => i === 0 || c.z < P.cards[i - 1].z) && P.cards[0].z > -15 * (scr.heightCm / 17.4));
  check(`${tag}: cover in the middle distance`, P.cover.z < -10 && P.cover.z > -40 * (scr.heightCm / 17.4));
  check(`${tag}: background far back and big`, P.back.z <= -150 && P.back.w > scr.widthCm * 8);
  check(`${tag}: wave behind the cover, wide, deep`, P.wave.z < P.cover.z && P.wave.widthCm > scr.widthCm && P.wave.depthCm > 60);
  check(`${tag}: text at the glass`, P.text.z <= 0 && P.text.z >= -3 && P.text.width > 0.2 * scr.widthCm);
  for (const S of [Shelf, Planes]) {
    const w = S.waveSize(scr);
    check(`${S.name} ${nm}: waveSize`, w.widthCm > 0 && w.heightCm > 0 && w.depthCm > 0);
  }
}

// ---- the scenes with real three.js
const THREE = await import(`${WEB}/vendor/three-0.188.0/three.module.js`);
check("textTexture: size info", (() => {
  const t = U.textTexture(THREE, "Hello there general", { size: 40, maxWidthPx: 300, lines: 2 });
  return t.userData.lines === 2 && t.userData.widthPx <= 300 && t.isCanvasTexture;
})());
{
  const b = U.createButton(THREE, { icon: "play", sizeCm: 2, primary: true });
  check("createButton: action and icon swap", b.userData.action === "play_pause" && (b.userData.button.setIcon("pause"), b.userData.action === "play_pause") && b.children[0].raycast.length === 0);
  const c = U.createButton(THREE, { icon: "camera" });
  check("createButton: camera", c.userData.action === "camera");
  b.userData.button.dispose(); c.userData.button.dispose();
}
check("cssToColor: hex and fallback", U.cssToColor(THREE, "#ff0000").getHexString() === "ff0000" && U.cssToColor(THREE, "", "#00ff00").getHexString() === "00ff00");

const fakeWave = () => {
  const group = new THREE.Group();
  group.add(new THREE.Mesh(new THREE.BoxGeometry(1, 1, 1), new THREE.MeshBasicMaterial()));
  return { group, disposed: false, dispose() { this.disposed = true; } };
};
const fakeImgTex = () => { const t = new THREE.Texture(); t.image = { width: 64, height: 64 }; return t; };
const COLORS = { accent: "#e0703a", accent2: "#3ae070", text: "#ffffff", text2: "#cccccc", bg: "#121212", fromCover: true };

function actionsOf(sc) { return sc.targets().map((o) => o.userData.action); }
function countDraws(root) { let n = 0; root.traverse((o) => { if (o.isMesh || o.isLine || o.isPoints) n++; }); return n; }

for (const S of [Shelf, Planes]) {
  const tag = S.name;
  const wave = fakeWave();
  const sc = S.createScene(THREE, { screen: SCREENS.laptop, wave, light: false });
  check(`${tag}: shape`, ["group", "layout", "setItem", "setUpNext", "setPlaying", "setColors", "setBackground", "targets", "hover", "lift", "update", "dispose"].every((k) => k in sc) && sc.group.isGroup && sc.name === tag);
  check(`${tag}: holds the wave`, wave.group.parent === sc.group);
  sc.setColors(COLORS);
  // nothing playing: only the buttons
  check(`${tag}: empty → buttons only`, actionsOf(sc).every((a) => typeof a === "string" && a !== "album"));
  const cover = fakeImgTex();
  sc.setItem({ title: "A rather long title that will not fit on two lines of the text column at all, really", artist: "Artist", album: "Album", album_id: 7 }, cover);
  sc.setBackground(cover);
  const items = Array.from({ length: 5 }, (_, i) => ({ title: `Next ${i}`, artist: "X", queueIndex: 10 + i }));
  sc.setUpNext(items, [fakeImgTex(), null, fakeImgTex(), null, null]);
  const acts = actionsOf(sc);
  const jumps = acts.filter((a) => a && typeof a === "object").map((a) => a.jump);
  check(`${tag}: actions`, ["play_pause", "next", "previous", "camera", "scene", "calibrate", "album"].every((a) => acts.includes(a)), JSON.stringify(acts));
  check(`${tag}: jumps use queueIndex`, JSON.stringify(jumps) === "[10,11,12,13,14]", JSON.stringify(jumps));
  check(`${tag}: no item without album_id → no album action`, (() => { sc.setItem({ title: "Radio", artist: "" }, null); const ok = !actionsOf(sc).includes("album"); sc.setItem({ title: "T", album_id: 1 }, cover); return ok; })());
  sc.setPlaying(true);
  const play = sc.targets().find((o) => o.userData.action === "play_pause");
  check(`${tag}: play button shows pause while playing`, play.userData.button.icon === "pause");
  // hover and lift a sleeve, run some frames
  const sl = sc.targets().find((o) => o.userData.action?.jump === 11);
  const z0 = (() => { sc.update(1 / 60, 0); return sl.parent.position.z; })();
  sc.hover(sl);
  sc.lift(sl, 1);
  for (let i = 0; i < 120; i++) sc.update(1 / 60, i / 60);
  check(`${tag}: lift brings the sleeve towards the viewer`, sl.parent.position.z > z0 + 1, `${z0} → ${sl.parent.position.z}`);
  sc.lift(sl, 0); sc.hover(null);
  for (let i = 0; i < 240; i++) sc.update(1 / 60, 2 + i / 60);
  check(`${tag}: and back`, Math.abs(sl.parent.position.z - z0) < 0.2, `${z0} vs ${sl.parent.position.z}`);
  sc.hover(play);
  for (let i = 0; i < 30; i++) sc.update(1 / 60, i / 60);
  check(`${tag}: hover grows a button`, play.scale.x > play.userData.button.base * 1.05);
  // fewer sleeves, a new screen, colours from a light theme
  sc.setUpNext(items.slice(0, 2), []);
  check(`${tag}: fewer up next`, actionsOf(sc).filter((a) => typeof a === "object").length === 2);
  sc.layout(SCREENS.tv);
  sc.setColors({ accent: "rgb(20, 120, 220)", text: "#111", text2: "#444", bg: "#f5f5f5", fromCover: false });
  for (let i = 0; i < 10; i++) sc.update(1 / 60, i / 60);
  check(`${tag}: draw calls stay modest`, countDraws(sc.group) < 70, String(countDraws(sc.group)));
  // nothing allocated per frame: update() leaves the object count alone
  const before = countDraws(sc.group);
  for (let i = 0; i < 10; i++) sc.update(1 / 60, i / 60);
  check(`${tag}: update adds nothing`, countDraws(sc.group) === before);
  sc.dispose();
  check(`${tag}: dispose leaves the wave to its owner`, !wave.disposed && wave.group.parent !== sc.group);
  check(`${tag}: dispose empties the group`, sc.group.children.length === 0);
}

// a scene with no wave and a null screen part
{
  const sc = Shelf.createScene(THREE, { screen: { widthCm: 20, heightCm: 12 } });
  sc.setItem(null, null); sc.setUpNext([], []); sc.update(0.016, 0); sc.dispose();
  check("shelf: works without a wave", true);
}

console.log(`parallax-scenes: ${passed} passed, ${failed} failed (${canvases} stand-in canvases)`);
console.log(JSON.stringify({ failures: failed }));
process.exit(failed ? 1 : 0);
