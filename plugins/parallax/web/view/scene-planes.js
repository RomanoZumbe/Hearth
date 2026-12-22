// Scene 2, "Schwebende Ebenen" (plan P5): no room. A dark space tinted in the cover's colour,
// the blurred cover far back (about 2 m at laptop scale), faint frames and dust at many depths,
// the cover floating in the middle at about −20 cm, the waterfall wide behind it running deep,
// and the next items as cards floating at increasing depth (the next one nearest). Title,
// artist, album and the controls sit at the glass so they stay sharp.
import {
  clamp, damp, palette, createBin, decor, createFront, createSleeve, createUpNext, unitGeos,
  upNextLabel, blurredTexture, glowTexture,
} from "./ui3d.js";

export const name = "planes";
export const title = "Floating planes";

const REF_H = 17.4;
const DUST = 260;

/** The wave bar's size for this scene (createWave's widthCm, heightCm, depthCm). */
export function waveSize(screen) {
  const L = layoutPlanes(screen, 3).wave;
  return { widthCm: L.widthCm, heightCm: L.heightCm, depthCm: L.depthCm };
}

/** Where everything goes, in cm (pure). `n` = how many Up next cards (1–6). */
export function layoutPlanes(screen, n = 3) {
  const W = Math.max(5, screen.widthCm), H = Math.max(5, screen.heightCm);
  const hw = W / 2, hh = H / 2, k = H / REF_H;
  n = clamp(Math.round(n) || 0, 0, 6);
  const size = Math.min(0.66 * H, 0.46 * W);
  const cover = { x: -0.2 * W, y: 0.05 * H, z: -20 * k, size, rotY: 0.12 };
  // what the cover covers on the glass for an eye about 60k in front (for the text's place)
  const persp = 60 / (60 + 20);
  const coverRight = (cover.x + size / 2) * persp;
  const tx = Math.max(0.05 * W, coverRight + 0.04 * W);
  const text = {
    x: tx, yTop: 0.37 * H, z: -0.6, width: hw - 0.05 * W - tx,
    titleCm: 0.078 * H, artistCm: 0.048 * H, albumCm: 0.038 * H,
    controlsY: -0.03 * H, playCm: 0.115 * H, btnCm: 0.075 * H,
    small: { x: hw - 0.03 * W - 0.025 * H, y: hh - 0.065 * H, z: -0.5, sizeCm: 0.05 * H },
    label: { x: tx, y: -0.095 * H, z: -0.8 }, labelCm: 0.03 * H,
  };
  text.labelWidth = text.width;
  // cards: the next one nearest, each further one higher, more to the right and deeper
  // Cards are laid out as seen from the resting eye (about 60k in front): a row to the right
  // under the label; each one is then pushed back along the line of sight, so at rest they read
  // as one row and depth shows as soon as the head moves. Deeper cards shrink only a little.
  const cards = [];
  const s0 = 0.15 * H, eyeZ = 60 * k, z0 = -6 * k;
  const x0 = tx + s0 * 0.55;
  const step = n > 1 ? Math.min(0.075 * W, Math.max(0.3 * s0, (hw - 0.03 * W - s0 * 0.6 - x0) / (n - 1))) : 0;
  for (let i = 0; i < n; i++) {
    const z = z0 - i * 6 * k; // shallow steps: the deep ones stay clear of the waterfall
    const f = (eyeZ - z) / eyeZ; // how much bigger it must be to look the same from the eye
    const seen = (eyeZ - z0) / eyeZ;
    const grow = (f / seen) ** 0.8;
    cards.push({ x: (x0 + i * step) * f / seen, y: -0.205 * H * f / seen, z, size: s0 * grow, rotY: -0.22, thick: s0 * 0.012 });
  }
  // tilted up going back (rotX), so the waterfall shows as a field rising behind the cover
  const wave = { x: -0.8 * W, y: -0.5 * H, z: -24 * k, widthCm: 1.6 * W, heightCm: 0.26 * H, depthCm: 110 * k, rotX: 0.17 };
  const back = { z: -200 * k, w: 16 * W, h: 16 * H };
  const frames = [-45, -95, -150].map((z) => ({ z: z * k, w: W * (1 + (-z / 60) * 0.9), h: H * (1 + (-z / 60) * 0.9) }));
  return { W, H, hw, hh, k, cover, text, cards, wave, back, frames, lift: { z: -2 * k, y: 0.08 * H } };
}

export function createScene(THREE, { screen, wave = null, light = false } = {}) {
  const bin = createBin();
  const group = new THREE.Group();
  group.name = "parallax-planes";
  const geos = unitGeos(THREE, bin);
  let scr = { widthCm: screen?.widthCm || 30, heightCm: screen?.heightCm || 17 };
  let L = layoutPlanes(scr, 3);

  // ---- the far background: the blurred cover on a huge plane, a haze in front of it
  const backMat = bin.add(new THREE.MeshBasicMaterial({ color: 0x222222, toneMapped: false, depthWrite: false }));
  const back = decor(new THREE.Mesh(geos.plane, backMat));
  back.renderOrder = -2;
  const glowTex = bin.add(glowTexture(THREE));
  const hazeMat = bin.add(new THREE.MeshBasicMaterial({ map: glowTex, color: 0xffffff, transparent: true, opacity: 0.25, depthWrite: false, blending: THREE.AdditiveBlending, toneMapped: false }));
  const haze = decor(new THREE.Mesh(geos.plane, hazeMat));
  haze.renderOrder = -1;
  group.add(back, haze);

  // ---- floating frames ("Ebenen") and dust at many depths: they show the depth
  const frameGeo = bin.add(new THREE.BufferGeometry());
  const framePos = new Float32Array(3 * 8 * 3), frameCol = new Float32Array(3 * 8 * 3);
  frameGeo.setAttribute("position", new THREE.BufferAttribute(framePos, 3));
  frameGeo.setAttribute("color", new THREE.BufferAttribute(frameCol, 3));
  const frameMat = bin.add(new THREE.LineBasicMaterial({ vertexColors: true, transparent: true, opacity: 0.6, depthWrite: false, blending: THREE.AdditiveBlending, toneMapped: false }));
  const frames = decor(new THREE.LineSegments(frameGeo, frameMat));
  const dustGeo = bin.add(new THREE.BufferGeometry());
  const dustPos = new Float32Array(DUST * 3);
  dustGeo.setAttribute("position", new THREE.BufferAttribute(dustPos, 3));
  const dustMat = bin.add(new THREE.PointsMaterial({ map: glowTex, color: 0xffffff, size: 0.5, sizeAttenuation: true, transparent: true, opacity: 0.55, depthWrite: false, blending: THREE.AdditiveBlending, toneMapped: false }));
  const dust = decor(new THREE.Points(dustGeo, dustMat));
  const dustGroup = new THREE.Group();
  dustGroup.add(dust);
  group.add(frames, dustGroup);

  // ---- the cover: a floating sleeve with a glow behind
  const edgeMat = bin.add(new THREE.MeshBasicMaterial({ color: 0x1a1a1a, toneMapped: false }));
  const coverGroup = new THREE.Group();
  const sleeve = createSleeve(THREE, bin, geos, edgeMat);
  const glowMat = bin.add(new THREE.MeshBasicMaterial({ map: glowTex, color: 0xffffff, transparent: true, opacity: 0.35, depthWrite: false, blending: THREE.AdditiveBlending, toneMapped: false }));
  const glow = decor(new THREE.Mesh(geos.plane, glowMat));
  coverGroup.add(glow, sleeve.group);
  group.add(coverGroup);

  const upNext = createUpNext(THREE, bin, geos, edgeMat);
  group.add(upNext.group);
  const front = createFront(THREE, bin, { screen: scr, segments: light ? 28 : 40 });
  group.add(front.group);
  if (wave?.group) group.add(wave.group);

  let item = null, coverTex = null, bgSrc = null, bgTex = null, bgFor = null, bgLight = false;
  let targets = null; // cached: pick() asks every frame
  let playing = false, coverHover = false, ch = 0, pal = null, tt = 0;

  function seedDust() {
    // a fixed pseudo-random spread, in front of the far wall and behind the glass
    let s = 12345;
    const rnd = () => ((s = (s * 16807) % 2147483647) / 2147483647);
    const { W, H, k } = L;
    for (let i = 0; i < DUST; i++) {
      const z = -8 * k - rnd() ** 0.8 * 180 * k;
      const spread = 1 + (-z / (60 * k)) * 0.9;
      dustPos[i * 3] = (rnd() - 0.5) * W * spread * 1.2;
      dustPos[i * 3 + 1] = (rnd() - 0.5) * H * spread * 1.2;
      dustPos[i * 3 + 2] = z;
    }
    dustGeo.attributes.position.needsUpdate = true;
    dustGeo.computeBoundingSphere();
    dustMat.size = 0.5 * k;
  }

  function writeFrames() {
    let p = 0;
    L.frames.forEach((f) => {
      const x = f.w / 2, y = f.h / 2;
      const c = [[-x, -y], [x, -y], [x, y], [-x, y]];
      for (let i = 0; i < 4; i++) {
        const a = c[i], b = c[(i + 1) % 4];
        framePos.set([a[0], a[1], f.z, b[0], b[1], f.z], p);
        p += 6;
      }
    });
    frameGeo.attributes.position.needsUpdate = true;
    frameGeo.computeBoundingSphere();
  }
  function colorFrames() {
    if (!pal) return;
    L.frames.forEach((f, j) => {
      const fade = 0.55 / (1 + j * 0.8);
      for (let v = 0; v < 8; v++) {
        const o = (j * 8 + v) * 3;
        frameCol[o] = pal.accent.r * fade; frameCol[o + 1] = pal.accent.g * fade; frameCol[o + 2] = pal.accent.b * fade;
      }
    });
    frameGeo.attributes.color.needsUpdate = true;
  }

  function layout(s) {
    if (s) scr = { widthCm: s.widthCm, heightCm: s.heightCm };
    L = layoutPlanes(scr, upNext.count || 3);
    const { cover, text, back: bk, k } = L;
    back.scale.set(bk.w, bk.h, 1); back.position.set(0, 0, bk.z);
    haze.scale.set(bk.w * 0.35, bk.h * 0.35, 1); haze.position.set(cover.x * 3, cover.y * 3, bk.z * 0.8);
    coverGroup.position.set(cover.x, cover.y, cover.z);
    coverGroup.rotation.y = cover.rotY;
    sleeve.setSize(cover.size, cover.size * 0.03);
    glow.scale.set(cover.size * 2.3, cover.size * 2.3, 1);
    glow.position.set(0, 0, -2 * k);
    L.cards.forEach((p, i) => upNext.place(i, p));
    front.layout(text, scr);
    if (wave?.group) { wave.group.position.set(L.wave.x, L.wave.y, L.wave.z); wave.group.rotation.x = L.wave.rotX; }
    seedDust();
    writeFrames();
    colorFrames();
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
    if (bgTex) backMat.color.setScalar(lt ? 1 : 0.09);
    else backMat.color.setHSL(hsl.h, 0.4, lt ? 0.75 : 0.06);
    hazeMat.color.copy(pal.accent); hazeMat.opacity = lt ? 0.1 : 0.2;
    glowMat.color.copy(pal.accent);
    dustMat.color.copy(pal.accent).lerp(pal.text, 0.4);
    edgeMat.color.setHSL(hsl.h, 0.1, lt ? 0.85 : 0.1);
    colorFrames();
    front.setColors(pal);
  }

  function updateLabel() {
    const h = upNext.hovered();
    front.setLabel(h ? upNextLabel(h.item, true) : upNextLabel(upNext.slots[0]?.item, false));
  }

  // an Up next sleeve's transform from its hover (h) and lift (l), 0..1 each
  function pose(slot, h, l) {
    const lz = L.lift.z, ly = L.lift.y, k = L.k;
    const a = Math.max(0.25 * h, l);
    const b = slot.base, g = slot.sleeve.group;
    const bob = Math.sin(tt * 0.6 + slot.i * 1.3) * 0.2 * k * (1 - a);
    g.position.set(b.x, b.y + bob + ly * a, b.z + (lz - b.z) * a);
    g.rotation.y = b.rotY * (1 - a);
    // a deep card is drawn bigger; lifted to the front it shrinks to the nearest one's size
    const grow = b.size / (L.cards[0]?.size || b.size);
    const sc = (1 + 0.15 * a) * (1 + (1 / grow - 1) * a);
    g.scale.set(sc, sc, sc);
  }

  const self = {
    group, name,
    layout,
    setItem(it, tex) {
      item = it || null;
      coverTex = tex || null;
      sleeve.setTexture(coverTex, item?.title || "");
      sleeve.front.userData.action = item?.album_id ? "album" : null;
      coverGroup.visible = !!item;
      front.setItem(item);
      targets = null;
      refreshBackground();
    },
    setUpNext(items, textures = []) {
      const before = upNext.count;
      upNext.setItems(items || [], textures || []);
      targets = null;
      if (upNext.count !== before) layout();
      updateLabel();
    },
    setPlaying(p) { playing = !!p; front.setPlaying(playing); },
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
      tt = t ?? tt + dt;
      const { cover, k } = L;
      // the cover floats: a slow bob and sway, calmer on pause
      const amp = playing ? 1 : 0.4;
      coverGroup.position.y = cover.y + Math.sin(tt * 0.7) * 0.25 * k * amp;
      coverGroup.rotation.y = cover.rotY + Math.sin(tt * 0.45) * 0.035 * amp;
      coverGroup.rotation.x = Math.sin(tt * 0.55 + 1) * 0.02 * amp;
      ch = damp(ch, coverHover ? 1 : 0, 10, dt);
      const s = 1 + 0.03 * ch;
      sleeve.group.scale.set(s, s, s);
      glowMat.opacity = (playing ? 0.3 + 0.06 * Math.sin(tt * 1.7) : 0.2) + 0.15 * ch;
      // dust drifts slowly
      dustGroup.rotation.z = tt * 0.004;
      dustGroup.position.y = Math.sin(tt * 0.1) * 0.6 * k;
      front.update(dt);
      upNext.update(dt, pose);
    },
    dispose() {
      if (wave?.group && wave.group.parent === group) { group.remove(wave.group); wave.group.rotation.x = 0; }
      front.dispose();
      bin.dispose();
      group.clear();
    },
  };
  layout(scr);
  self.setColors({});
  self.setItem(null, null);
  return self;
}
