// Scene 1, "Plattenregal/Bühne" (plan P5): a shallow room behind the glass. The back wall
// shows the blurred cover (or the artist), the walls carry a faint grid lit in the cover's
// colour, the cover stands as a sleeve with its record half out and turning, the next sleeves
// stand on a shelf staggered backwards, and the wave bar lies on the floor at the front with
// its waterfall running back into the room. Title, artist, album and the controls sit at the
// glass (z ≈ 0 … −1 cm) so they stay sharp.
import {
  clamp, damp, palette, createBin, decor, createFront, createSleeve, createRecord, createUpNext,
  unitGeos, upNextLabel, blurredTexture, gridTexture, glowTexture,
} from "./ui3d.js";

export const name = "shelf";
export const title = "Record shelf";

/** The laptop-scale reference: a 14" 16:9 screen is about 31 × 17.4 cm. */
const REF_H = 17.4;

/** The wave bar's size for this scene (createWave's widthCm, heightCm, depthCm). */
export function waveSize(screen) {
  const L = layoutShelf(screen, 3).wave;
  return { widthCm: L.widthCm, heightCm: L.heightCm, depthCm: L.depthCm };
}

/**
 * Where everything goes, in cm (pure). `n` = how many Up next sleeves (1–6).
 * Fractions of the screen keep the picture the same on a laptop and a TV; depths scale with
 * the screen height (`k`), so a big screen seen from further away keeps its depth.
 */
export function layoutShelf(screen, n = 3) {
  const W = Math.max(5, screen.widthCm), H = Math.max(5, screen.heightCm);
  const hw = W / 2, hh = H / 2, k = H / REF_H;
  n = clamp(Math.round(n) || 0, 0, 6);
  const room = { w: W, h: H, d: 40 * k };
  const size = Math.min(0.56 * H, 0.4 * W);
  const cover = { x: -hw + 0.07 * W + size / 2, y: 0.05 * H, z: -12 * k, size, rotY: 0.2 };
  const coverRight = cover.x + size / 2;
  const tx = Math.max(0.03 * W, coverRight * 0.7 + 0.03 * W);
  const text = {
    x: tx, yTop: 0.37 * H, z: -0.6, width: hw - 0.05 * W - tx,
    titleCm: 0.078 * H, artistCm: 0.048 * H, albumCm: 0.038 * H,
    controlsY: -0.03 * H, playCm: 0.115 * H, btnCm: 0.075 * H,
    small: { x: hw - 0.03 * W - 0.025 * H, y: hh - 0.065 * H, z: -0.5, sizeCm: 0.05 * H },
    label: { x: tx, y: -0.1 * H, z: -0.8 }, labelCm: 0.03 * H,
  };
  text.labelWidth = text.width;
  // the shelf: under the label, to the right edge, a few cm deep
  const x0 = tx - 0.01 * W, x1 = hw - 0.02 * W;
  const avail = Math.max(1, x1 - x0 - 0.02 * W);
  const s = n ? Math.min(0.17 * H, avail / (1 + (n - 1) * 0.62)) : 0.17 * H;
  const top = -0.165 * H - s;
  const dx = n > 1 ? Math.min(1.15 * s, (avail - s) / (n - 1)) : 0;
  const dz = 2.6 * k;
  const shelf = { x0, x1, y: top, z0: -1.5 * k, z1: -(4 * k + Math.max(1, n) * dz + 2 * k), thick: 0.014 * H };
  const upNext = [];
  for (let i = 0; i < n; i++) upNext.push({ x: x0 + 0.01 * W + s / 2 + i * dx, y: top + s / 2 + 0.01, z: -4 * k - i * dz, size: s, rotY: -0.28, thick: s * 0.03 });
  // heightCm is the whole piece: the track bar takes the lower 30 %, the live lines the rest
  const wave = { x: -hw + 0.04 * W, y: -hh + 0.012 * H, z: -1.2, widthCm: 0.92 * W, heightCm: 0.15 * H, depthCm: room.d - 4 * k };
  return { W, H, hw, hh, k, room, cover, text, shelf, upNext, wave, lift: { z: -1.5 * k, y: 0.1 * H } };
}

export function createScene(THREE, { screen, wave = null, light = false } = {}) {
  const bin = createBin();
  const group = new THREE.Group();
  group.name = "parallax-shelf";
  const seg = light ? 32 : 64;
  const geos = unitGeos(THREE, bin);
  let scr = { widthCm: screen?.widthCm || 30, heightCm: screen?.heightCm || 17 };
  let L = layoutShelf(scr, 3);

  // ---- the room: back wall (picture), floor, ceiling, sides (grid), a thin frame at the glass
  const grid = bin.add(gridTexture(THREE));
  const wallMat = bin.add(new THREE.MeshLambertMaterial({ color: 0x333333, map: grid }));
  const floorTex = bin.add(grid.clone()); floorTex.needsUpdate = true;
  const floorMat = bin.add(new THREE.MeshLambertMaterial({ color: 0x3a3a3a, map: floorTex }));
  const sideTex = bin.add(grid.clone()); sideTex.needsUpdate = true;
  const sideMat = bin.add(new THREE.MeshLambertMaterial({ color: 0x333333, map: sideTex }));
  const floor = decor(new THREE.Mesh(geos.plane, floorMat));
  const ceil = decor(new THREE.Mesh(geos.plane, wallMat));
  const left = decor(new THREE.Mesh(geos.plane, sideMat));
  const right = decor(new THREE.Mesh(geos.plane, sideMat));
  floor.rotation.x = -Math.PI / 2; ceil.rotation.x = Math.PI / 2;
  left.rotation.y = Math.PI / 2; right.rotation.y = -Math.PI / 2;
  const backMat = bin.add(new THREE.MeshBasicMaterial({ color: 0x444444, toneMapped: false }));
  const back = decor(new THREE.Mesh(geos.plane, backMat));
  const frameMat = bin.add(new THREE.MeshBasicMaterial({ color: 0x000000, toneMapped: false }));
  let frameGeo = null;
  const frame = decor(new THREE.Mesh(geos.plane, frameMat));
  group.add(floor, ceil, left, right, back, frame);

  // soft light in the cover's colour from above the front, plus a little ambient
  const ambient = new THREE.AmbientLight(0xffffff, Math.PI * 0.3);
  const lamp = new THREE.PointLight(0xffffff, 1, 0, 2);
  group.add(ambient, lamp);

  // ---- the cover: sleeve, record half out, a glow behind, a soft shadow on the floor
  const edgeMat = bin.add(new THREE.MeshLambertMaterial({ color: 0x2a2a2a }));
  const coverGroup = new THREE.Group();
  const sleeve = createSleeve(THREE, bin, geos, edgeMat);
  const record = createRecord(THREE, bin, { segments: seg });
  const glowTex = bin.add(glowTexture(THREE));
  const glowMat = bin.add(new THREE.MeshBasicMaterial({ map: glowTex, color: 0xffffff, transparent: true, opacity: 0.35, depthWrite: false, blending: THREE.AdditiveBlending, toneMapped: false }));
  const glow = decor(new THREE.Mesh(geos.plane, glowMat));
  coverGroup.add(glow, record.group, sleeve.group);
  const shadowMat = bin.add(new THREE.MeshBasicMaterial({ map: glowTex, color: 0x000000, transparent: true, opacity: 0.5, depthWrite: false }));
  const shadow = decor(new THREE.Mesh(geos.plane, shadowMat));
  shadow.rotation.x = -Math.PI / 2;
  group.add(coverGroup, shadow);

  // ---- Up next on a shelf board
  const boardMat = bin.add(new THREE.MeshLambertMaterial({ color: 0x555555 }));
  const board = decor(new THREE.Mesh(geos.box, boardMat));
  const upNext = createUpNext(THREE, bin, geos, edgeMat);
  group.add(board, upNext.group);

  // ---- text and controls at the glass
  const front = createFront(THREE, bin, { screen: scr, segments: light ? 28 : 40 });
  group.add(front.group);

  if (wave?.group) group.add(wave.group);

  let item = null, coverTex = null, bgSrc = null, bgTex = null, bgFor = null, bgLight = false;
  let lampBase = 1;
  let targets = null; // cached: pick() asks every frame
  let playing = false, slide = 0.35, coverHover = false, ch = 0, pal = null, t0 = 0;

  function layout(s) {
    if (s) scr = { widthCm: s.widthCm, heightCm: s.heightCm };
    L = layoutShelf(scr, upNext.count || 3);
    const { W, H, hw, hh, room, cover, text, shelf, k } = L;
    const d = room.d;
    const cell = 2.5 * k;
    floor.scale.set(W, d, 1); floor.position.set(0, -hh, -d / 2);
    ceil.scale.set(W, d, 1); ceil.position.set(0, hh, -d / 2);
    left.scale.set(d, H, 1); left.position.set(-hw, 0, -d / 2);
    right.scale.set(d, H, 1); right.position.set(hw, 0, -d / 2);
    back.scale.set(W, H, 1); back.position.set(0, 0, -d);
    grid.repeat.set(W / cell, d / cell);
    floorTex.repeat.set(W / cell, d / cell);
    sideTex.repeat.set(d / cell, H / cell);
    // the frame: a thin dark rim just behind the glass
    if (frameGeo) bin.drop(frameGeo);
    const b = 0.012 * H;
    const shape = new THREE.Shape([new THREE.Vector2(-hw, -hh), new THREE.Vector2(hw, -hh), new THREE.Vector2(hw, hh), new THREE.Vector2(-hw, hh)]);
    shape.holes.push(new THREE.Path([new THREE.Vector2(-hw + b, -hh + b), new THREE.Vector2(-hw + b, hh - b), new THREE.Vector2(hw - b, hh - b), new THREE.Vector2(hw - b, -hh + b)]));
    frameGeo = bin.add(new THREE.ShapeGeometry(shape));
    frame.geometry = frameGeo;
    frame.position.z = -0.3;
    lamp.position.set(-0.1 * W, hh * 0.35, -14 * k);
    lampBase = Math.PI * (25 * k) ** 2 * 0.5;
    lamp.intensity = lampBase * (pal?.light ? 0.6 : 1);
    // the cover
    coverGroup.position.set(cover.x, cover.y, cover.z);
    coverGroup.rotation.y = cover.rotY;
    sleeve.setSize(cover.size, cover.size * 0.035);
    record.group.scale.set(cover.size * 0.94, cover.size * 0.94, 1);
    glow.scale.set(cover.size * 2.1, cover.size * 2.1, 1);
    glow.position.set(cover.size * 0.15, 0, -1.2 * k);
    shadow.scale.set(cover.size * 1.5, cover.size * 0.7, 1);
    shadow.position.set(cover.x, -hh + 0.02, cover.z);
    // the shelf board and the sleeves on it
    board.scale.set(shelf.x1 - shelf.x0, shelf.thick, shelf.z0 - shelf.z1);
    board.position.set((shelf.x0 + shelf.x1) / 2, shelf.y - shelf.thick / 2, (shelf.z0 + shelf.z1) / 2);
    L.upNext.forEach((p, i) => upNext.place(i, p));
    front.layout(text, scr);
    if (wave?.group) wave.group.position.set(L.wave.x, L.wave.y, L.wave.z);
  }

  function refreshBackground() {
    const src = bgSrc || coverTex;
    const lt = !!pal?.light;
    if (src === bgFor && lt === bgLight && (bgTex || !src)) return;
    if (bgTex) { bin.drop(bgTex); bgTex = null; }
    bgFor = src; bgLight = lt;
    bgTex = src ? blurredTexture(THREE, src, 128, lt ? "rgba(255,255,255,.6)" : null) : null;
    if (bgTex) bin.add(bgTex);
    backMat.map = bgTex; backMat.needsUpdate = true;
    applyColors();
  }

  function applyColors() {
    if (!pal) return;
    const hsl = { h: 0, s: 0, l: 0 };
    pal.accent.getHSL(hsl);
    const lt = pal.light;
    // walls: a muted tone on the accent's hue, dark for a dark theme, light for a light one
    wallMat.color.setHSL(hsl.h, 0.2, lt ? 0.78 : 0.17);
    sideMat.color.setHSL(hsl.h, 0.2, lt ? 0.74 : 0.15);
    floorMat.color.setHSL(hsl.h, 0.22, lt ? 0.7 : 0.2);
    boardMat.color.setHSL(hsl.h, 0.15, lt ? 0.85 : 0.2);
    edgeMat.color.setHSL(hsl.h, 0.1, lt ? 0.85 : 0.12);
    frameMat.color.copy(pal.bg).multiplyScalar(lt ? 0.9 : 0.5);
    lamp.color.copy(pal.accent).lerp(new THREE.Color(1, 1, 1), 0.35);
    lamp.intensity = lampBase * (lt ? 0.6 : 1);
    ambient.intensity = Math.PI * (lt ? 0.75 : 0.3);
    glowMat.color.copy(pal.accent);
    if (bgTex) backMat.color.setScalar(lt ? 1 : 0.2);
    else backMat.color.setHSL(hsl.h, 0.35, lt ? 0.7 : 0.1);
    shadowMat.opacity = lt ? 0.25 : 0.55;
    front.setColors(pal);
  }

  function updateLabel() {
    const h = upNext.hovered();
    const first = upNext.slots[0]?.item;
    front.setLabel(h ? upNextLabel(h.item, true) : upNextLabel(first, false));
  }

  // an Up next sleeve's transform from its hover (h) and lift (l), 0..1 each
  function pose(slot, h, l) {
    const lz = L.lift.z, ly = L.lift.y;
    const a = Math.max(0.25 * h, l);
    const b = slot.base, g = slot.sleeve.group;
    g.position.set(b.x, b.y + ly * a, b.z + (lz - b.z) * a);
    g.rotation.y = b.rotY * (1 - a);
    const sc = 1 + 0.2 * a;
    g.scale.set(sc, sc, sc);
  }

  const self = {
    group, name,
    layout,
    setItem(it, tex) {
      item = it || null;
      coverTex = tex || null;
      sleeve.setTexture(coverTex, item?.title || "");
      record.setLabel(sleeve.mat.map);
      sleeve.front.userData.action = item?.album_id ? "album" : null;
      coverGroup.visible = !!item;
      shadow.visible = !!item;
      front.setItem(item);
      targets = null;
      refreshBackground();
    },
    setUpNext(items, textures = []) {
      const before = upNext.count;
      upNext.setItems(items || [], textures || []);
      targets = null;
      if (upNext.count !== before) layout();
      board.visible = upNext.count > 0;
      updateLabel();
    },
    setPlaying(p) { playing = !!p; record.setPlaying(playing); front.setPlaying(playing); },
    setColors(c) { pal = palette(THREE, c); applyColors(); refreshBackground(); },
    setBackground(tex) { bgSrc = tex || null; refreshBackground(); },
    targets() {
      if (!targets) {
        targets = [...front.targets(), ...upNext.targets()];
        if (coverGroup.visible && sleeve.front.userData.action) targets.push(sleeve.front);
      }
      return targets;
    },
    hover(obj) {
      front.hover(obj);
      upNext.hover(obj);
      coverHover = !!obj && obj === sleeve.front;
      updateLabel();
    },
    lift(obj, amount) { upNext.lift(obj, amount); },
    update(dt, t) {
      dt = Math.min(0.1, Math.max(0, dt || 0));
      t0 = t ?? t0 + dt;
      record.update(dt);
      // the record slides out while playing and halfway back on pause
      slide = damp(slide, playing ? 1 : 0.4, 1.6, dt);
      record.group.position.set(slide * 0.47 * sleeve.size, 0, 0);
      ch = damp(ch, coverHover ? 1 : 0, 10, dt);
      const s = 1 + 0.03 * ch;
      sleeve.group.scale.set(s, s, s);
      glowMat.opacity = (playing ? 0.32 + 0.05 * Math.sin(t0 * 1.7) : 0.22) + 0.15 * ch;
      front.update(dt);
      upNext.update(dt, pose);
    },
    dispose() {
      if (wave?.group && wave.group.parent === group) group.remove(wave.group);
      front.dispose();
      lamp.dispose?.(); ambient.dispose?.();
      bin.dispose();
      group.clear();
    },
  };
  layout(scr);
  self.setColors({});
  self.setItem(null, null);
  return self;
}
