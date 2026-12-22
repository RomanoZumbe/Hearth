// Parallax for Hearth (plugin API 1): Now Playing as a window into a 3D space behind the
// screen. The webcam follows the viewer's head in the browser (MediaPipe; no frame leaves the
// browser) and an off-axis projection (three.js) keeps the scene fixed in space. Without a
// camera or a face the view follows the mouse or drifts slowly. Plan: plan/parallax.md;
// the modules and their interfaces: CONTRACTS.md. The pure helpers are exported for tests.

const BASE = new URL("./", import.meta.url);
const url = (p) => new URL(p, BASE).href;
const THREE_URL = url("vendor/three-0.188.0/three.module.js");
import { loadCalib, saveCalib } from "./calib.js";

export const SCENES = [["shelf", "Record shelf"], ["planes", "Floating planes"]];
const LS = { scene: "parallax.scene", camera: "parallax.camera", device: "parallax.device" };

// ---------- pure helpers ----------

/** What plays after the current item: up to n queue entries with their queue index (with
 *  repeat "all" it goes on at the top of the queue). */
export function upNext(zone, n) {
  const q = zone?.queue || [];
  const i = Number.isInteger(zone?.index) ? zone.index : -1;
  const out = [];
  for (let k = i + 1; out.length < Math.max(0, n); k++) {
    if (k >= q.length) { if (zone?.repeat !== "all" || !q.length) break; k = 0; }
    if (k === i || out.some((x) => x.queueIndex === k)) break;
    out.push({ ...q[k], queueIndex: k });
  }
  return out;
}

/** The zone's volume as the app shows it: the mean of its outputs (0–100). */
export const zoneVolume = (z) => (z?.outputs?.length ? Math.round(z.outputs.reduce((a, o) => a + (o.volume || 0), 0) / z.outputs.length) : 0);

/** A position that moves on while playing: { ms, at } from the last zone update. */
export function livePosition(pos, playing, now) {
  if (!pos) return 0;
  return playing ? pos.ms + Math.max(0, now - pos.at) : pos.ms;
}

/** Light mode: on, off, or automatic on small devices. */
export function lightMode(v, nav = globalThis.navigator || {}) {
  if (v === "on") return true;
  if (v === "off") return false;
  return (nav.deviceMemory && nav.deviceMemory <= 2) || (nav.hardwareConcurrency && nav.hardwareConcurrency <= 2) || false;
}

/** The gestures in effect: the admin's switches (settings) and this device's own choices. */
export function gesturesEnabled(settings = {}, device = {}) {
  const g = (k) => settings[`gesture_${k}`] !== false && device.gestures?.[k] !== false;
  return { swipe: g("swipe"), palm: g("palm"), pinch: g("pinch"), volume: g("volume") };
}

/** A key press in the view → what the plugin does (null: not ours; Hearth's own keys stay
 *  with the app: Space, Shift+←/→, V, W, F, C). */
export function keyAction(e) {
  if (e.ctrlKey || e.metaKey || e.altKey) return null;
  if (e.target?.closest?.("input, select, textarea, [contenteditable]")) return null;
  switch (e.key) {
    case "ArrowLeft": return e.shiftKey ? null : { seek: -10000 };
    case "ArrowRight": return e.shiftKey ? null : { seek: 10000 };
    case "ArrowUp": return { volume: 5 };
    case "ArrowDown": return { volume: -5 };
    case "s": case "S": return e.shiftKey ? null : "scene";
    case "k": case "K": return "camera";
    case "C": return e.shiftKey ? "recenter" : null;
    case "Tab": return { focus: e.shiftKey ? -1 : 1 };
    case "Enter": return "enter";
    default: return null;
  }
}

/** Volume after a pinch moved dy cm up (+) or down (−) from where it started. */
export const pinchVolume = (start, dyCm, perCm = 2.5) => Math.max(0, Math.min(100, Math.round(start + dyCm * perCm)));

/** How far a grabbed Up next sleeve is pulled out (0–1) after the hand came dz cm towards the
 *  viewer; 1 (about 8 cm) plays it on release. */
export const sleeveLift = (dzCm, fullCm = 8) => Math.max(0, Math.min(1, dzCm / fullCm));

/** Cover URL of an item (local album art or the service's picture). */
export const coverUrl = (item) => (item ? item.art_url || (item.album_id ? `/api/albums/${item.album_id}/art` : null) : null);

/** Device-local values (calibration lives in calib.js under its own key). */
function readLocal(key, def) { try { const v = localStorage.getItem(key); return v == null ? def : JSON.parse(v); } catch { return def; } }
function writeLocal(key, v) { try { localStorage.setItem(key, JSON.stringify(v)); } catch { /* full or blocked */ } }

// ---------- the plugin ----------

let cleanup = null;

export function activate(hearth) {
  // P15: never on a bridge's kiosk screen (a Pi has neither the GPU nor a camera for it)
  if (hearth.kiosk) return;
  const { h, toast } = hearth.ui;
  const settings = () => hearth.settings.values();
  let active = null;

  hearth.visualizers.add({
    id: "parallax",
    name: "Parallax",
    waveform: true,
    create(canvas, feed) {
      const inst = { canvas, feed, dead: false };
      active = inst;
      const gl = canvas.getContext?.("webgl2", { antialias: true, alpha: false });
      if (!gl) {
        const note = h("p", { class: "plx-note", style: { position: "absolute", inset: "auto 0 45% 0", textAlign: "center", color: "#bbb", margin: 0, padding: "0 16px" } }, "Parallax needs WebGL 2, which this browser or device doesn't offer.");
        canvas.parentNode?.append(note);
        return { frame() {}, destroy() { note.remove(); if (active === inst) active = null; } };
      }
      const view = startView(hearth, inst, canvas, feed, settings);
      return {
        resize(w, hh) { view.resize(w, hh); },
        frame(dt, t) { view.frame(dt, t); },
        destroy() { inst.dead = true; view.destroy(); if (active === inst) active = null; },
      };
    },
  });

  // keys only while the view runs (Hearth's own keys stay with the app)
  const onKey = (e) => {
    if (!active?.keys) return;
    const a = keyAction(e);
    if (a == null) return;
    if (active.keys(a)) e.preventDefault();
  };
  document.addEventListener("keydown", onKey);

  // Settings → Parallax: this device's choices (calibration, gestures, drift)
  hearth.settings.tab({
    title: "Parallax",
    group: "you",
    render(box) {
      const dev = readLocal(LS.device, {});
      const admin = settings();
      const row = (label, el) => h("label", { style: { display: "flex", gap: "8px", alignItems: "center", margin: "6px 0" } }, el, h("span", {}, label));
      const check = (on, fn) => { const c = h("input", { type: "checkbox", checked: on }); c.addEventListener("change", () => fn(c.checked)); return c; };
      const save = () => writeLocal(LS.device, dev);
      dev.gestures = dev.gestures || {};
      const g = (k, label) => admin[`gesture_${k}`] === false
        ? row(`${label} (switched off for everyone)`, h("input", { type: "checkbox", disabled: true }))
        : row(label, check(dev.gestures[k] !== false, (v) => { dev.gestures[k] = v; save(); active?.refresh?.(); }));
      box.replaceChildren(
        h("p", { class: "muted small" }, "These choices are kept in this browser. The camera runs only while the Parallax view is shown and its camera switch is on; frames are analysed in the browser and never stored or sent."),
        h("div", { class: "section-title" }, "Gestures on this device"),
        g("swipe", "Swipe for next/previous"), g("palm", "Open hand for play/pause"), g("pinch", "Pinch to grab (Up next, seek)"), g("volume", "Pinch and move up/down for volume"),
        h("div", { class: "section-title" }, "Without a face"),
        row("Drift slowly when nothing is tracked", check(loadCalib().drift !== false, (v) => { const c = loadCalib(); c.drift = v; saveCalib(c); active?.refresh?.(); })),
        h("div", { class: "section-title" }, "Calibration"),
        h("p", { class: "muted small" }, "Open the Parallax view and use its calibrate button to set this screen's size and the camera's position."),
      );
    },
  });

  cleanup = () => { document.removeEventListener("keydown", onKey); active = null; };
}

export function deactivate() { cleanup?.(); cleanup = null; }

// ---------- the running view ----------

function startView(hearth, inst, canvas, feed, settings) {
  const { h, toast } = hearth.ui;
  // the app rebuilds Now Playing around the canvas on a new track: the overlays follow the
  // canvas into its current box (see follow() in frame)
  const hostEl = () => canvas.parentNode;
  const follow = () => {
    const box = hostEl();
    if (!box) return;
    if (getComputedStyle(box).position === "static") box.style.position = "relative";
    if (ring.parentNode !== box) box.append(ring, flash);
  };
  const light = lightMode(settings().light);
  const S = {
    THREE: null, renderer: null, scene: null, camera: null, wave: null, world: null, sceneName: readLocal(LS.scene, "shelf"),
    calib: null, cam: null, face: null, hands: null, win: null, w: 0, h: 0, ready: false,
    key: null, item: null, zone: null, pos: null, waveTrack: null, coverTex: null, nextTex: new Map(), accent: null,
    liveAcc: 0, frames: 0, hover: null, focus: -1, grab: null, ray: null, mods: null, overlay: null, winCheck: 0, colorsKey: "",
  };
  const unsub = [];

  // overlay: the arming ring over the hand and short confirmations (the buttons are in the scene)
  const ring = h("div", { class: "plx-ring", hidden: true, style: { position: "absolute", width: "56px", height: "56px", borderRadius: "50%", pointerEvents: "none", transform: "translate(-50%,-50%)", zIndex: 3, border: "3px solid var(--accent)", boxShadow: "0 0 12px var(--accent)" } });
  const flash = h("div", { class: "plx-flash", style: { position: "absolute", left: "50%", top: "18%", transform: "translateX(-50%)", padding: "6px 14px", borderRadius: "999px", background: "rgba(0,0,0,.55)", color: "#fff", fontSize: "14px", opacity: 0, transition: "opacity .25s", pointerEvents: "none", zIndex: 3 } }, "");
  follow();
  let flashT = 0;
  const say = (text) => { flash.textContent = text; flash.style.opacity = 1; clearTimeout(flashT); flashT = setTimeout(() => { flash.style.opacity = 0; }, 900); };

  const zoneId = () => hearth.zone()?.id;
  const control = (action, extra = {}) => {
    const id = zoneId();
    if (!id) return Promise.resolve();
    return hearth.api(`/zones/${encodeURIComponent(id)}/control`, { method: "POST", body: { action, ...extra } }).catch((e) => toast(e.message));
  };
  let volT = 0, volV = null;
  const setVolume = (v) => { volV = v; if (volT) return; volT = setTimeout(() => { volT = 0; control("volume", { volume: volV }); }, 120); };
  const seekTo = (ms) => { const d = S.item?.duration_ms; if (!d) return; control("seek", { position_ms: Math.max(0, Math.min(d - 500, Math.round(ms))) }); };

  // ---- loading (three.js and the modules; the camera's libraries only once it's switched on)
  (async () => {
    try {
      const [THREE, proj, colors, calibM, waveM, shelf, planes, faceM] = await Promise.all([
        import(THREE_URL), import("./view/projection.js"), import("./colors.js"), import("./calib.js"),
        import("./view/wave.js"), import("./view/scene-shelf.js"), import("./view/scene-planes.js"), import("./track/face.js"),
      ]);
      if (inst.dead) return;
      S.THREE = THREE;
      S.mods = { proj, colors, calibM, waveM, scenes: { shelf, planes }, faceM };
      S.calib = calibM.loadCalib();
      S.renderer = new THREE.WebGLRenderer({ canvas, antialias: !light, alpha: false, powerPreference: "high-performance" });
      S.renderer.setPixelRatio(1); // the app already sizes the canvas in device pixels
      S.renderer.outputColorSpace = THREE.SRGBColorSpace;
      S.world = new THREE.Scene();
      S.camera = new THREE.PerspectiveCamera();
      S.ray = new THREE.Raycaster();
      S.face = faceM.createFaceTracker({ camera: null, calib: S.calib });
      measureWindow();
      buildScene();
      S.ready = true;
      canvas.dataset.plxScene = S.sceneName;
      if (canvas.width && canvas.height) resize(canvas.width, canvas.height);
      unsub.push(hearth.onZone((z) => onZone(z)));
      if (readLocal(LS.camera, false)) startCamera();
      paintStatus();
    } catch (e) {
      console.error("parallax:", e);
      toast(`Parallax: ${e.message}`);
    }
  })();

  function buildScene() {
    const { THREE } = S;
    const sc = S.mods.scenes[S.sceneName] || S.mods.scenes.shelf;
    if (!S.mods.scenes[S.sceneName]) S.sceneName = "shelf";
    disposeScene();
    const win = S.win || { widthCm: 30, heightCm: 18 };
    const size = sc.waveSize ? sc.waveSize(win) : { widthCm: win.widthCm * 0.6, heightCm: win.heightCm * 0.12, depthCm: 40 };
    S.wave = S.mods.waveM.createWave(THREE, { ...size, lines: light ? 60 : 120, light });
    S.scene = sc.createScene(THREE, { screen: win, wave: S.wave, light });
    S.world.add(S.scene.group);
    S.colorsKey = "";
    applyColors();
    if (S.item) applyItem(true);
  }
  function disposeScene() {
    if (S.scene) { S.world.remove(S.scene.group); try { S.scene.dispose(); } catch (e) { console.error(e); } }
    if (S.wave) { try { S.wave.dispose(); } catch (e) { console.error(e); } }
    S.scene = null; S.wave = null; S.hover = null; S.focus = -1;
  }
  function nextScene() {
    if (!S.ready) return;
    const i = SCENES.findIndex(([k]) => k === S.sceneName);
    S.sceneName = SCENES[(i + 1) % SCENES.length][0];
    writeLocal(LS.scene, S.sceneName);
    buildScene();
    canvas.dataset.plxScene = S.sceneName;
    say(SCENES.find(([k]) => k === S.sceneName)[1]);
  }

  // ---- the window: the canvas's place on the physical screen, in cm
  function measureWindow() {
    if (!S.mods || !canvas.isConnected) return;
    const r = canvas.getBoundingClientRect();
    const win = S.mods.proj.windowRect(r, S.mods.proj.contentOnScreen(window), S.calib);
    const prev = S.win;
    const changed = !prev || Math.abs(win.widthCm - prev.widthCm) > 0.2 || Math.abs(win.heightCm - prev.heightCm) > 0.2;
    S.win = win;
    if (!changed || !S.scene) return;
    // a much bigger or smaller window (expanded, full screen) gets a scene made for its size
    const big = prev && (Math.abs(win.widthCm / prev.widthCm - 1) > 0.15 || Math.abs(win.heightCm / prev.heightCm - 1) > 0.15);
    if (big && S.ready) buildScene();
    else S.scene.layout(win);
  }
  function resize(w, hh) {
    S.w = w; S.h = hh;
    if (!S.renderer) return;
    S.renderer.setSize(w, hh, false);
    measureWindow();
  }

  // ---- what plays
  function onZone(z) {
    S.zone = z;
    const np = z?.now_playing || null;
    if (z) S.pos = { ms: z.position_ms || 0, at: performance.now() };
    const key = np ? `${z.id}|${z.index}|${np.title}|${np.art_url || ""}|${np.track_id || ""}` : `${z?.id}|none`;
    S.item = np;
    if (key !== S.key) { S.key = key; applyItem(false); }
    S.scene?.setPlaying(z?.state === "playing");
    applyUpNext();
  }
  function applyItem(rebuilt) {
    const np = S.item;
    if (!S.scene) return;
    const urlC = coverUrl(np);
    if (!rebuilt) {
      S.coverTex?.dispose?.();
      S.coverTex = null;
      S.accent = null;
    }
    S.scene.setItem(np, S.coverTex);
    S.scene.setBackground?.(S.coverTex);
    if (!rebuilt && urlC) loadTexture(urlC, (tex, img) => {
      if (coverUrl(S.item) !== urlC) { tex.dispose(); return; }
      S.coverTex = tex;
      S.accent = S.mods.colors.coverAccent(img);
      S.scene?.setItem(S.item, tex);
      S.scene?.setBackground?.(tex);
      applyColors();
    });
    // the whole track's waveform for the track bar
    const tid = np?.track_id > 0 ? np.track_id : null;
    if (!rebuilt) S.waveTrack = null;
    if (S.waveTrack) S.wave?.setTrack(S.waveTrack);
    else S.wave?.setTrack(null);
    if (!rebuilt && tid) fetch(`/api/tracks/${tid}/waveform`, { credentials: "same-origin" })
      .then((r) => (r.ok ? r.arrayBuffer() : null))
      .then((b) => {
        if (!b || S.item?.track_id !== tid) return;
        S.waveTrack = S.mods.waveM.parseWaveform(b);
        S.wave?.setTrack(S.waveTrack);
      }).catch(() => {});
  }
  function applyUpNext() {
    if (!S.scene) return;
    const n = Math.max(1, Math.min(6, parseInt(localStorage.getItem("hearth.npNext") || "3", 10) || 3));
    const items = upNext(S.zone, n);
    const texs = items.map((it) => {
      const u = coverUrl(it);
      if (!u) return null;
      if (S.nextTex.has(u)) return S.nextTex.get(u).tex;
      const entry = { tex: null };
      S.nextTex.set(u, entry);
      loadTexture(u, (tex) => { entry.tex = tex; applyUpNext(); });
      return null;
    });
    // forget covers that left the list
    const keep = new Set(items.map(coverUrl));
    for (const [u, e] of S.nextTex) if (!keep.has(u)) { e.tex?.dispose?.(); S.nextTex.delete(u); }
    S.scene.setUpNext(items, texs);
  }
  function loadTexture(u, done) {
    const img = new Image();
    img.decoding = "async";
    img.onload = () => {
      if (inst.dead || !S.THREE) return;
      const tex = new S.THREE.Texture(img);
      tex.colorSpace = S.THREE.SRGBColorSpace;
      tex.anisotropy = 4;
      tex.needsUpdate = true;
      done(tex, img);
    };
    img.src = u;
  }
  function applyColors() {
    if (!S.scene || !S.mods) return;
    const c = S.mods.colors.currentColors(hostEl() || canvas, S.accent);
    const key = JSON.stringify(c);
    if (key === S.colorsKey) return;
    S.colorsKey = key;
    S.lastColors = c;
    S.scene.setColors(c);
    S.wave?.setColors(c);
    paintStatus();
  }

  // ---- the camera (P12: only while shown, with a switch)
  async function startCamera() {
    const { cameraAvailable, createCamera } = await import("./track/camera.js");
    const ok = cameraAvailable();
    if (!ok.ok) {
      toast(ok.reason === "insecure" ? "Parallax: the camera needs Hearth's https address." : "Parallax: this browser offers no camera.");
      writeLocal(LS.camera, false);
      paintStatus();
      return;
    }
    if (inst.dead) return;
    try {
      S.cam = S.cam || createCamera();
      await S.cam.start();
      if (inst.dead) { S.cam.stop(); return; }
      S.face?.destroy?.();
      S.face = S.mods.faceM.createFaceTracker({ camera: S.cam, calib: S.calib });
      keepPointer();
      writeLocal(LS.camera, true);
      paintStatus();
      // the models load in the background; the calibration can start meanwhile
      const loading = S.face.start();
      if (!S.calib.done) calibrate();
      startHands();
      await loading;
    } catch (e) {
      toast(`Parallax: ${e.message || "the camera didn't start"}`);
      stopCamera();
    }
    paintStatus();
  }
  async function startHands() {
    const en = gesturesEnabled(settings(), readLocal(LS.device, {}));
    if (!Object.values(en).some(Boolean) || !S.cam?.running) return;
    try {
      const { createHandTracker } = await import("./track/hands.js");
      if (inst.dead || !S.cam?.running) return;
      S.hands = createHandTracker({ camera: S.cam, enabled: en, screen: S.calib, hfovDeg: S.calib.hfovDeg });
      S.hands.setScreen?.(S.calib);
      unsub.push(S.hands.onGesture(onGesture));
      await S.hands.start();
    } catch (e) { console.error("parallax hands:", e); }
  }
  function stopCamera() {
    S.hands?.destroy?.(); S.hands = null;
    S.face?.stop?.();
    S.cam?.stop?.();
    // back to the mouse/drift tracker
    if (S.mods) { S.face?.destroy?.(); S.face = S.mods.faceM.createFaceTracker({ camera: null, calib: S.calib }); keepPointer(); }
    ring.hidden = true;
    paintStatus();
  }
  function toggleCamera() {
    if (S.cam?.running) { writeLocal(LS.camera, false); stopCamera(); say("Camera off"); }
    else { startCamera(); }
  }
  /** The scene's camera button shows whether the camera runs (P12): in the accent colour. */
  function paintStatus() {
    if (!S.scene || !S.THREE) return;
    const on = !!S.cam?.running;
    for (const o of S.scene.targets()) {
      if (o.userData?.action !== "camera") continue;
      if (on) o.material.color.set(S.mods.colors.currentColors(hostEl() || canvas, S.accent).accent);
      else o.userData.button?.setColors?.(new S.THREE.Color(S.lastColors?.text || "#fff"), new S.THREE.Color(S.lastColors?.bg || "#000"));
    }
    canvas.title = on ? "Parallax: the camera follows your head (K switches it off)" : "Parallax: the mouse moves the view (K follows your head with the camera)";
  }
  async function calibrate() {
    if (!S.mods) return;
    const { openCalibration } = await import("./calibrate.js");
    // a dialog over the page: the view's box is replaced when the track changes
    openCalibration(document.body, {
      calib: S.calib, tracker: S.face,
      onDone: (c) => { S.calib = c; S.mods.calibM.saveCalib(c); S.face?.setCalib(c); S.hands?.setScreen?.(c); measureWindow(); S.scene?.layout(S.win); },
      onCancel: () => {},
    });
  }

  // ---- pointer: the mouse is the eye without a camera, and it clicks 3D objects
  const ndc = { x: 0, y: 0, in: false };
  const onMove = (e) => {
    const r = canvas.getBoundingClientRect();
    ndc.x = ((e.clientX - r.left) / r.width) * 2 - 1;
    ndc.y = -(((e.clientY - r.top) / r.height) * 2 - 1);
    ndc.in = true;
    S.face?.pointer?.(ndc.x, ndc.y);
    if (S.grab?.kind === "seek-mouse") { const f = hitWave(); if (f != null) S.wave?.setPreview(f); }
  };
  /** A new tracker starts with the mouse where it is. */
  function keepPointer() { if (ndc.in) S.face?.pointer?.(ndc.x, ndc.y); }
  const onLeave = () => { ndc.in = false; S.face?.pointer?.(null); setHover(null); };
  const onDown = (e) => {
    if (!S.ready) return;
    const hit = pick();
    if (hit?.action === "seek") { S.grab = { kind: "seek-mouse" }; canvas.setPointerCapture?.(e.pointerId); const f = hitWave(); if (f != null) S.wave?.setPreview(f); }
  };
  const onUp = () => {
    if (S.grab?.kind === "seek-mouse") {
      const f = hitWave();
      S.wave?.setPreview(null);
      S.grab = null;
      if (f != null && S.item?.duration_ms) seekTo(f * S.item.duration_ms);
      return;
    }
    const hit = pick();
    if (hit) act(hit.action);
  };
  canvas.addEventListener("pointermove", onMove);
  canvas.addEventListener("pointerleave", onLeave);
  canvas.addEventListener("pointerdown", onDown);
  canvas.addEventListener("pointerup", onUp);
  canvas.style.cursor = "default";

  function rayFromNdc(x, y) {
    S.ray.setFromCamera({ x, y }, S.camera);
    return S.ray;
  }
  /** The ray from the eye through a point on the glass (window cm). */
  function rayThrough(px, py) {
    const { THREE } = S;
    const o = S.camera.position.clone();
    const d = new THREE.Vector3(px, py, 0).sub(o).normalize();
    S.ray.set(o, d);
    return S.ray;
  }
  function actionOf(obj) {
    for (let o = obj; o; o = o.parent) if (o.userData?.action != null) return { obj: o, action: o.userData.action };
    return null;
  }
  function pick(ray = ndc.in ? rayFromNdc(ndc.x, ndc.y) : null) {
    if (!ray || !S.scene) return null;
    const hits = ray.intersectObjects(S.scene.targets(), true);
    for (const h0 of hits) { const a = actionOf(h0.object); if (a) return a; }
    return null;
  }
  function hitWave(ray = ndc.in ? rayFromNdc(ndc.x, ndc.y) : null) { return ray && S.wave ? S.wave.hit(ray) : null; }
  function setHover(obj) {
    if (S.hover === obj) return;
    S.hover = obj;
    S.scene?.hover(obj);
    canvas.style.cursor = obj ? "pointer" : "default";
  }

  function act(a) {
    if (a == null) return;
    if (a === "play_pause" || a === "next" || a === "previous") { control(a); say({ play_pause: S.zone?.state === "playing" ? "Pause" : "Play", next: "Next", previous: "Previous" }[a]); }
    else if (a === "album") { if (S.item?.album_id) location.hash = `#/album/${S.item.album_id}`; }
    else if (a === "camera") toggleCamera();
    else if (a === "scene") nextScene();
    else if (a === "calibrate") calibrate();
    else if (a === "seek") { const f = hitWave(); if (f != null && S.item?.duration_ms) seekTo(f * S.item.duration_ms); }
    else if (typeof a === "object" && Number.isInteger(a.jump)) { control("jump", { index: a.jump }); say("Playing"); }
  }

  // ---- gestures (P8, P9): what is under the hand decides
  function onGesture(ev) {
    if (!S.ready) return;
    switch (ev.type) {
      case "armed": say("Hand ready"); break;
      case "disarmed": ring.hidden = true; break;
      case "swipe": act(ev.dir > 0 ? "next" : "previous"); break;
      case "palm": act("play_pause"); break;
      case "pinch-start": {
        // purpose: "volume" = always volume, "grab" = never volume, "any" = what's under the hand
        const r = glassRay(ev.at);
        const hit = ev.purpose === "volume" ? null : pick(r);
        const f = ev.purpose === "volume" ? null : hitWave(r);
        if (hit && typeof hit.action === "object" && Number.isInteger(hit.action.jump)) S.grab = { kind: "sleeve", obj: hit.obj, action: hit.action, lift: 0 };
        else if (f != null) { S.grab = { kind: "seek", f }; S.wave?.setPreview(f); }
        else if (ev.purpose !== "grab") { S.grab = { kind: "volume", v0: zoneVolume(S.zone) }; say(`Volume ${S.grab.v0}`); }
        break;
      }
      case "pinch-move":
        if (S.grab?.kind === "seek") { const f = hitWave(glassRay(ev.at)); if (f != null) { S.grab.f = f; S.wave?.setPreview(f); } }
        else if (S.grab?.kind === "volume") { const v = pinchVolume(S.grab.v0, ev.dy || 0); if (v !== S.grab.v) { S.grab.v = v; setVolume(v); say(`Volume ${v}`); } }
        else if (S.grab?.kind === "sleeve") { S.grab.lift = sleeveLift(ev.dz || 0); S.scene?.lift(S.grab.obj, S.grab.lift); }
        break;
      case "pinch-end":
        if (S.grab?.kind === "sleeve") { if (S.grab.lift >= 1) act(S.grab.action); S.scene?.lift(S.grab.obj, 0); }
        else if (S.grab?.kind === "seek") { S.wave?.setPreview(null); if (S.item?.duration_ms) seekTo(S.grab.f * S.item.duration_ms); }
        S.grab = null;
        break;
      default: break;
    }
  }
  /** A hand point on the screen (cm from the screen's centre) → a ray from the eye in the window. */
  function glassRay(at) {
    const off = S.win?.offsetCm || { x: 0, y: 0 };
    return rayThrough(at.x - off.x, at.y - off.y);
  }

  // ---- keys (P7)
  inst.keys = (a) => {
    if (!S.ready || route() !== "now") return false;
    if (a === "scene") { nextScene(); return true; }
    if (a === "camera") { toggleCamera(); return true; }
    if (a === "recenter") {
      const c = S.face?.recenter?.();
      if (c) { S.calib = c; saveCalib(c); say("Centred"); } else say(S.cam?.running ? "No face to centre on" : "The camera is off");
      return true;
    }
    if (a.seek) { const p = livePosition(S.pos, S.zone?.state === "playing", performance.now()); seekTo(p + a.seek); return true; }
    if (a.volume) { const v = Math.max(0, Math.min(100, (volV ?? zoneVolume(S.zone)) + a.volume)); setVolume(v); say(`Volume ${v}`); return true; }
    if (a.focus) {
      const targets = S.scene.targets().map(actionOf).filter(Boolean);
      if (!targets.length) return false;
      S.focus = (S.focus + a.focus + targets.length) % targets.length;
      setHover(targets[S.focus].obj);
      return true;
    }
    if (a === "enter") { const t = S.hover && actionOf(S.hover); if (t) { act(t.action); return true; } return false; }
    return false;
  };
  inst.refresh = () => {
    if (S.calib) { S.calib = { ...S.calib, drift: loadCalib().drift }; S.face?.setCalib?.(S.calib); }
    const en = gesturesEnabled(settings(), readLocal(LS.device, {}));
    if (S.hands) S.hands.setEnabled(en);
    else if (S.cam?.running) startHands();
  };
  const route = () => (location.hash.replace(/^#\/?/, "").split("/")[0] || "now");

  // the colour setting (C) and the theme can change while the view runs
  const mo = new MutationObserver(() => applyColors());
  mo.observe(document.documentElement, { attributes: true, attributeFilter: ["data-np-colors", "data-theme", "style", "class"] });
  // (a hidden tab: camera.js lets the camera go and takes it again; the trackers follow it)

  // ---- every frame
  function frame(dt, t) {
    if (!S.ready || !S.scene || !S.w) return;
    follow();
    const now = performance.now();
    if (now - S.winCheck > 1000) { S.winCheck = now; measureWindow(); }
    // the eye
    const pose = S.face.pose(t);
    const eye = S.mods.proj.eyeInWindow(pose.eye, S.win);
    S.mods.proj.applyOffAxis(S.camera, eye, S.win, 1, 3000);
    // live audio, about 30 times a second
    S.liveAcc += dt;
    if (S.liveAcc >= 1 / 30) {
      S.liveAcc = 0;
      const mode = settings().waterfall === "scope" ? "scope" : "spectrum";
      const src = mode === "scope" ? feed.waveform?.() : feed.spectrum?.();
      const line = src && src.live !== false ? S.mods.waveM.liveLine(src, 128, mode) : null;
      if (line) S.wave.pushLive(line);
    }
    // progress
    const d = S.item?.duration_ms;
    const live = !d;
    const p = livePosition(S.pos, S.zone?.state === "playing", now);
    S.wave.setProgress(d ? Math.min(1, p / d) : 0, live);
    // hover under the mouse
    if (ndc.in && !S.grab) { const hit = pick(); setHover(hit?.obj || null); }
    // hands
    if (S.hands) {
      const hs = S.hands.update(t);
      if (hs?.hand && (hs.armed || hs.armProgress > 0)) {
        const tip = hs.hand[8] || hs.hand[0];
        const px = screenToPixel(tip);
        ring.hidden = false;
        ring.style.left = `${px.x}px`; ring.style.top = `${px.y}px`;
        ring.style.opacity = String(0.35 + 0.65 * (hs.armed ? 1 : hs.armProgress));
        ring.style.borderStyle = hs.armed ? "solid" : "dashed";
        ring.style.transform = `translate(-50%,-50%) scale(${hs.pinch ? 0.7 : 1})`;
      } else ring.hidden = true;
    }
    S.wave.update(dt, t);
    S.scene.update(dt, t);
    S.renderer.render(S.world, S.camera);
    // for tests and diagnosis: how far it got, where the eye comes from, whether the camera runs
    if (++S.frames % 15 === 1) {
      const ds = canvas.dataset;
      ds.plxFrames = String(S.frames); ds.plxSource = pose.source; ds.plxCamera = S.cam?.running ? "on" : "off";
      ds.plxFace = S.face?.error ? `error: ${S.face.error.message || S.face.error}` : (S.face?.delegate || "");
      ds.plxHands = S.hands ? (S.hands.delegate || "loading") : "";
    }
  }
  /** Where a scene object with this action is on the page (CSS px), for tests; null if none. */
  canvas.plxWhere = (action) => {
    if (!S.scene || !S.camera) return null;
    const o = S.scene.targets().find((t) => JSON.stringify(t.userData?.action) === JSON.stringify(action));
    if (!o) return null;
    const v = new S.THREE.Vector3();
    o.getWorldPosition(v);
    v.project(S.camera);
    const r = canvas.getBoundingClientRect();
    return { x: r.left + (v.x + 1) / 2 * r.width, y: r.top + (1 - v.y) / 2 * r.height };
  };
  /** A screen point (cm from the screen's centre) → CSS pixels in the view's host. */
  function screenToPixel(at) {
    const r = canvas.getBoundingClientRect();
    const off = S.win.offsetCm;
    const x = ((at.x - off.x) / S.win.widthCm + 0.5) * r.width;
    const y = (0.5 - (at.y - off.y) / S.win.heightCm) * r.height;
    return { x: x + canvas.offsetLeft, y: y + canvas.offsetTop };
  }

  function destroy() {
    for (const u of unsub.splice(0)) try { u(); } catch { /* gone */ }
    mo.disconnect();
    canvas.removeEventListener("pointermove", onMove);
    canvas.removeEventListener("pointerleave", onLeave);
    canvas.removeEventListener("pointerdown", onDown);
    canvas.removeEventListener("pointerup", onUp);
    clearTimeout(volT); clearTimeout(flashT);
    S.hands?.destroy?.();
    S.face?.destroy?.();
    if (S.cam?.destroy) S.cam.destroy(); else S.cam?.stop?.();
    disposeScene();
    S.coverTex?.dispose?.();
    for (const e of S.nextTex.values()) e.tex?.dispose?.();
    S.nextTex.clear();
    S.renderer?.dispose();
    try { S.renderer?.getContext()?.getExtension("WEBGL_lose_context")?.loseContext(); } catch { /* gone */ }
    ring.remove(); flash.remove();
    document.querySelector(".plx-cal")?.remove();
    S.ready = false;
  }

  return { resize, frame, destroy };
}
