// Milkdrop for Hearth (plugin API 1): Winamp's Milkdrop presets in Now Playing, drawn by
// butterchurn (WebGL 2, MIT) and fed with the zone's live waveform from the server, timed to
// what the speakers play. Presets: three of Hearth's own come with it; more are uploaded as
// .milk or butterchurn .json files on its Settings tab (kept in the plugin's shared storage).
//
// Everything goes through the `hearth` object. The pure helpers below are exported for tests.

const BASE = new URL("./", import.meta.url);
const BUTTERCHURN = new URL("vendor/butterchurn-2.6.7.min.js", BASE).href;
const CONVERTER = new URL("vendor/milkdrop-preset-converter-0.1.2.min.js", BASE).href;
/** The presets that come with the plugin (Hearth's own, MIT like Hearth). */
export const BUNDLED = [
  ["Hearth - Ember Tunnel", "presets/ember-tunnel.json"],
  ["Hearth - Northern Lights", "presets/northern-lights.json"],
  ["Hearth - Turntable", "presets/turntable.json"],
];
/** The Milkdrop community packs (butterchurn-presets 2.4.7, MIT for the collection), loaded
 *  on demand when "community presets" is on: [global the UMD bundle sets, file]. */
export const PACKS = [
  ["butterchurnPresets", "vendor/presets/butterchurnPresets-2.4.7.min.js"],
  ["butterchurnPresetsExtra", "vendor/presets/butterchurnPresetsExtra-2.4.7.min.js"],
  ["butterchurnPresetsExtra2", "vendor/presets/butterchurnPresetsExtra2-2.4.7.min.js"],
  ["butterchurnPresetsMD1", "vendor/presets/butterchurnPresetsMD1-2.4.7.min.js"],
];
// Shared storage: "presets" is the index of uploaded presets ([[name, key], …]); each preset is
// kept under its own key ("p.<slug>-<hash>"); "zone.<hash>" is a zone's pinned preset.
const INDEX = "presets";

// ---------- pure helpers ----------

/** A storage key for any text (keys may only hold letters, digits and . - _). */
export function storageKey(prefix, text) {
  let h = 0x811c9dc5;
  for (const ch of String(text)) { h ^= ch.codePointAt(0); h = Math.imul(h, 0x01000193) >>> 0; }
  const slug = String(text).normalize("NFKD").replace(/[^A-Za-z0-9]+/g, "-").replace(/^-|-$/g, "").slice(0, 60);
  return `${prefix}.${slug ? `${slug}-` : ""}${h.toString(16).padStart(8, "0")}`;
}

/** A preset's display name from its file name ("Geiss - Reaction Diffusion 2.milk"). */
export function presetName(file) {
  return String(file || "").replace(/^.*[\\/]/, "").replace(/\.(milk|json)$/i, "").replace(/\s+/g, " ").trim().slice(0, 120) || "Untitled";
}

/** Whether a parsed object looks like a butterchurn preset (what loadPreset needs). */
export function isPreset(p) {
  return !!p && typeof p === "object" && p.baseVals && typeof p.baseVals === "object"
    && ["init_eqs_str", "frame_eqs_str", "pixel_eqs_str"].every((k) => p[k] === undefined || typeof p[k] === "string")
    && (p.shapes === undefined || Array.isArray(p.shapes)) && (p.waves === undefined || Array.isArray(p.waves));
}

/** The next preset to show: in order, or at random (never the same one twice in a row). */
export function pickNext(names, current, { step = 1, random = false, rand = Math.random } = {}) {
  if (!names.length) return null;
  if (names.length === 1) return names[0];
  const i = names.indexOf(current);
  if (random) {
    let j = Math.floor(rand() * (names.length - 1));
    if (i >= 0 && j >= i) j += 1;
    return names[j];
  }
  return names[((i < 0 ? (step > 0 ? -1 : 0) : i) + step + names.length) % names.length];
}

/** butterchurn's audioLevels from Hearth's waveform (bytes, 128 = silence): mono, left, right
 *  at butterchurn's length (1024); silence without a waveform. */
export function audioLevels(wave, n = 1024) {
  const l = new Uint8Array(n).fill(128), r = new Uint8Array(n).fill(128), m = new Uint8Array(n).fill(128);
  if (wave && wave.left?.length && wave.right?.length) {
    const take = (src, dst) => { const k = Math.min(n, src.length), off = src.length - k; for (let i = 0; i < k; i++) dst[n - k + i] = src[off + i]; };
    take(wave.left, l);
    take(wave.right, r);
    for (let i = 0; i < n; i++) m[i] = (l[i] + r[i]) >> 1;
  }
  return { timeByteArray: m, timeByteArrayL: l, timeByteArrayR: r };
}

/** Light mode: smaller drawing buffer and half the frame rate, for a Pi 3 and similar. */
export function lightMode(setting, nav = globalThis.navigator) {
  if (setting === "on") return true;
  if (setting === "off") return false;
  return typeof nav?.deviceMemory === "number" && nav.deviceMemory <= 1;
}

// ---------- loading the libraries (classic scripts: they're UMD bundles) ----------

const scripts = new Map();
function loadScript(url, global) {
  if (globalThis[global]) return Promise.resolve(globalThis[global]);
  if (!scripts.has(url)) {
    scripts.set(url, new Promise((ok, bad) => {
      const s = document.createElement("script");
      s.src = url;
      s.async = true;
      s.onload = () => (globalThis[global] ? ok(globalThis[global]) : bad(new Error(`${global} didn't load`)));
      s.onerror = () => { scripts.delete(url); bad(new Error(`couldn't load ${url}`)); };
      document.head.append(s);
    }));
  }
  return scripts.get(url);
}
const butterchurnLib = async () => { const b = await loadScript(BUTTERCHURN, "butterchurn"); return b?.createVisualizer ? b : b?.default; };
const converterLib = () => loadScript(CONVERTER, "milkdropPresetConverter");

/** butterchurn wants an AudioContext; Hearth feeds it the audio itself, so a stand-in that only
 *  knows the sample rate (nothing is ever played or recorded in the browser). */
function standInContext(rate) {
  const node = () => ({ connect() {}, disconnect() {}, fftSize: 0, smoothingTimeConstant: 0, getByteTimeDomainData() {}, getByteFrequencyData() {} });
  return { sampleRate: rate, createDelay: node, createAnalyser: node, createChannelSplitter: node };
}

// ---------- the plugin ----------

let cleanup = null;

export function activate(hearth) {
  const { h, icon, toast } = hearth.ui;
  const settings = () => hearth.settings.values();
  const store = hearth.storage;
  const cache = new Map(); // name → preset object
  let names = BUNDLED.map(([n]) => n); // every preset name, bundled first
  const community = new Map(); // name → preset object, from the community packs
  let packsLoaded = null;
  const loadPacks = () => {
    if (settings().community === false) return Promise.resolve(community);
    if (!packsLoaded) {
      packsLoaded = Promise.all(PACKS.map(([global, file]) => loadScript(new URL(file, BASE).href, global).then((lib) => {
        const all = (lib?.getPresets ? lib.getPresets() : lib?.default?.getPresets?.()) || {};
        for (const [n, p] of Object.entries(all)) if (!community.has(n) && isPreset(p)) community.set(n, p);
      }).catch((e) => console.warn("Milkdrop: a community pack didn't load", e)))).then(() => community);
    }
    return packsLoaded;
  };
  let favorites = [];
  let active = null; // the running visualizer instance
  const controls = { el: null, label: null, star: null };

  let index = []; // [[name, key]] of uploaded presets
  const loadIndex = async () => {
    const v = store ? await store.shared.get(INDEX).catch(() => null) : null;
    index = Array.isArray(v) ? v.filter((e) => Array.isArray(e) && typeof e[0] === "string" && typeof e[1] === "string") : [];
    return index;
  };
  const loadUploaded = async () => (await loadIndex()).map(([n]) => n);
  const zoneKey = (z) => storageKey("zone", z.id);
  const refreshNames = async () => {
    const up = await loadUploaded();
    const packs = community;
    // the packs load in the background (a few MB); the list grows once they're in
    if (!packsLoaded && settings().community !== false) loadPacks().then(() => community.size && refreshNames());
    const own = BUNDLED.map(([n]) => n);
    const uploaded = up.filter((n) => !own.includes(n)).sort((a, b) => a.localeCompare(b));
    const fromPacks = settings().community === false ? [] : [...packs.keys()].filter((n) => !own.includes(n) && !uploaded.includes(n)).sort((a, b) => a.localeCompare(b));
    names = [...own, ...uploaded, ...fromPacks];
    favorites = store ? ((await store.user.get("favorites").catch(() => null)) || []).filter((n) => names.includes(n)) : [];
    return names;
  };
  const preset = async (name) => {
    if (cache.has(name)) return cache.get(name);
    const bundled = BUNDLED.find(([n]) => n === name);
    let p = null;
    if (bundled) p = await (await fetch(new URL(bundled[1], BASE))).json();
    else if (community.has(name)) p = community.get(name);
    else if (store) {
      const key = (index.find(([n]) => n === name) || (await loadIndex()).find(([n]) => n === name))?.[1];
      p = key ? await store.shared.get(key).catch(() => null) : null;
    }
    if (!isPreset(p)) throw new Error(`preset “${name}” can't be read`);
    cache.set(name, p);
    return p;
  };
  const pool = () => (store && active?.favOnly && favorites.length ? favorites : names);

  const paintControls = () => {
    if (!controls.el) return;
    // behind the usual Now Playing (background mode) the bar stays hidden; the keys still work
    const on = !!active && !active.failed && !active.background && active.canvas.isConnected;
    controls.el.hidden = !on;
    if (!on) return;
    controls.label.textContent = active.current || (active.error ? active.error : "Loading…");
    const fav = favorites.includes(active.current);
    controls.star.classList.toggle("on", fav);
    controls.star.title = fav ? "Remove from favourites" : "Add to favourites";
    controls.auto.classList.toggle("on", active.auto);
    controls.fav.classList.toggle("on", active.favOnly);
    controls.pin.classList.toggle("on", !!active.pinned && active.pinned === active.current);
  };

  const show = async (name, blend) => {
    if (!active || !name) return;
    const inst = active;
    try {
      const p = await preset(name);
      if (inst !== active) return;
      inst.current = name;
      inst.since = 0;
      if (inst.viz) inst.viz.loadPreset(p, blend ?? Number(settings().blend_seconds ?? 2.7));
      else inst.pending = p;
    } catch (e) {
      inst.error = e.message;
      toast(e.message);
    }
    paintControls();
  };
  const step = (dir) => active && show(pickNext(pool(), active.current, { step: dir, random: false }));
  const random = () => active && show(pickNext(pool(), active.current, { random: true }));
  const toggleFav = async () => {
    if (!active?.current || !store) return;
    favorites = favorites.includes(active.current) ? favorites.filter((n) => n !== active.current) : [...favorites, active.current];
    await store.user.set("favorites", favorites).catch((e) => toast(e.message));
    paintControls();
  };
  const toggleAuto = () => { if (active) { active.auto = !active.auto; active.since = 0; paintControls(); } };
  const toggleFavOnly = async () => {
    if (!active || !store) return;
    active.favOnly = !active.favOnly;
    await store.user.set("favorites_only", active.favOnly).catch(() => {});
    if (active.favOnly && !favorites.length) toast("No favourites yet: star the presets you like.");
    paintControls();
  };
  /** The preset shown on this zone whenever Milkdrop opens there (shared; again to unpin).
   *  Pinning is for everyone, so only admins may (the plugin's shared values are admin-only). */
  const togglePin = async () => {
    const z = hearth.zone();
    if (!active?.current || !z || !store) return;
    const key = zoneKey(z);
    try {
      if (active.pinned === active.current) { await store.shared.delete(key); active.pinned = null; toast("No preset pinned to this zone."); }
      else { await store.shared.set(key, active.current); active.pinned = active.current; toast(`“${active.current}” is pinned to ${z.name || "this zone"}.`); }
    } catch (e) {
      toast(/admin/i.test(e.message) ? "Only admins pin a preset to a zone." : e.message);
    }
    paintControls();
  };

  hearth.visualizers.add({
    id: "milkdrop",
    name: "Milkdrop",
    waveform: true,
    // can also run behind the usual Now Playing view (its own controls hidden there)
    background: true,
    create(canvas, feed, opts = {}) {
      const light = lightMode(settings().light);
      const background = opts?.mode === "background";
      const inst = { canvas, feed, viz: null, failed: false, current: null, since: 0, auto: settings().auto !== false, favOnly: false, pinned: null, light, skip: false, w: 0, h: 0, pending: null, error: null, background };
      active = inst;
      // WebGL 2 is required (butterchurn); without it, say so on the canvas instead
      const gl = canvas.getContext?.("webgl2", { alpha: false, antialias: false, depth: false, stencil: false, premultipliedAlpha: false });
      if (!gl) {
        inst.error = "Milkdrop needs WebGL 2, which this browser or device doesn't offer.";
        inst.failed = true; // no controls: nothing to control
        if (background) { paintControls(); return { frame() {}, destroy() { if (active === inst) active = null; } }; }
        const note = h("p", { class: "md-nogl", style: { position: "absolute", inset: "auto 0 45% 0", textAlign: "center", color: "#bbb", margin: 0, padding: "0 16px" } }, inst.error);
        canvas.parentNode?.append(note);
        paintControls();
        return { frame() {}, destroy() { note.remove(); if (active === inst) active = null; paintControls(); } };
      }
      (async () => {
        try {
          const [lib] = await Promise.all([butterchurnLib(), refreshNames()]);
          if (active !== inst) return;
          const w = canvas.width || 640, hh = canvas.height || 360;
          inst.viz = lib.createVisualizer(standInContext(feed?.waveform?.()?.rate || 48000), canvas, { width: w, height: hh, pixelRatio: light ? 0.5 : 1, textureRatio: light ? 0.5 : 1 });
          inst.w = w; inst.h = hh;
          inst.favOnly = store ? !!(await store.user.get("favorites_only").catch(() => false)) : false;
          const z = hearth.zone();
          inst.pinned = z && store ? await store.shared.get(zoneKey(z)).catch(() => null) : null;
          const first = inst.pinned && names.includes(inst.pinned) ? inst.pinned : pickNext(pool(), null, { random: settings().shuffle !== false });
          if (inst.pending) inst.viz.loadPreset(inst.pending, 0);
          else await show(first, 0);
        } catch (e) {
          inst.error = e.message;
          hearth.ui.toast(`Milkdrop: ${e.message}`);
        }
        paintControls();
      })();
      return {
        resize(w, hh) {
          inst.w = w; inst.h = hh;
          try { inst.viz?.setRendererSize(w, hh); } catch { /* not ready */ }
        },
        frame(dt) {
          if (!inst.viz) return;
          inst.skip = inst.light ? !inst.skip : false;
          if (inst.skip) return;
          inst.viz.render({ audioLevels: audioLevels(feed?.waveform?.()), elapsedTime: inst.light ? dt * 2 : dt });
          if (inst.auto) {
            inst.since += inst.light ? dt * 2 : dt;
            if (inst.since >= Number(settings().preset_seconds || 30)) {
              inst.since = 0;
              show(pickNext(pool(), inst.current, { random: settings().shuffle !== false }));
            }
          }
        },
        destroy() {
          if (active === inst) active = null;
          try { gl.getExtension("WEBGL_lose_context")?.loseContext(); } catch { /* gone */ }
          inst.viz = null;
          paintControls();
        },
      };
    },
  });

  // the controls, over Now Playing while Milkdrop is the view
  hearth.slots.add("now.overlay", () => {
    const btn = (cls, title, ic, fn) => h("button", { type: "button", class: `icon-btn sm md-${cls}`, title, "aria-label": title, onclick: (e) => { e.stopPropagation(); fn(); } }, icon(ic));
    controls.label = h("span", { class: "md-name", style: { maxWidth: "40vw", overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" } }, "");
    controls.star = btn("star", "Add to favourites", "heart", toggleFav);
    controls.auto = btn("auto", "Change presets by themselves", "shuffle", toggleAuto);
    controls.fav = btn("favonly", "Only favourites", "list", toggleFavOnly);
    controls.pin = btn("pin", "Always start this zone with this preset", "speaker", togglePin);
    controls.el = h("div", { class: "md-controls", hidden: true, style: { position: "absolute", left: "16px", bottom: "16px", display: "flex", gap: "6px", alignItems: "center", background: "rgba(0,0,0,.45)", color: "#fff", padding: "4px 10px", borderRadius: "999px", zIndex: 3 } },
      btn("prev", "Previous preset ([)", "prev", () => step(-1)),
      btn("random", "Random preset (\\)", "shuffle", random),
      btn("next", "Next preset (])", "next", () => step(1)),
      controls.label, controls.star, controls.auto, store ? controls.fav : null, store ? controls.pin : null);
    queueMicrotask(paintControls);
    return controls.el;
  });

  const onKey = (e) => {
    if (!active || e.ctrlKey || e.metaKey || e.altKey || e.target?.closest?.("input, select, textarea")) return;
    if (e.key === "]") step(1);
    else if (e.key === "[") step(-1);
    else if (e.key === "\\") random();
  };
  document.addEventListener("keydown", onKey);
  cleanup = () => { document.removeEventListener("keydown", onKey); active = null; };

  // Settings → Milkdrop: the presets, uploading .milk / .json files
  hearth.settings.tab({
    title: "Milkdrop",
    need: "settings",
    // its presets are part of how Hearth looks (Settings → Appearance)
    group: "you",
    page: "appearance",
    async render(box) {
      const list = h("div", { class: "md-presets" });
      const status = h("div", { class: "md-upload-status muted small", role: "status" });
      const file = h("input", { type: "file", accept: ".milk,.json", multiple: true, hidden: true, "aria-label": "Preset files" });
      const draw = async () => {
        await refreshNames();
        const up = new Set(await loadUploaded());
        list.replaceChildren(h("div", { class: "section-title" }, `Presets (${names.length})`),
          ...names.map((n) => h("div", { class: "md-preset-row", "data-preset": n, style: { display: "flex", gap: "8px", alignItems: "center", padding: "3px 0" } },
            h("span", { class: "grow" }, n),
            up.has(n) && store ? h("button", { class: "btn ghost small md-remove", onclick: async () => { await removePreset(n).catch((e) => toast(e.message)); draw(); } }, "Remove") : h("span", { class: "muted small" }, "comes with the plugin"))));
      };
      file.addEventListener("change", async () => {
        const files = [...(file.files || [])];
        file.value = "";
        const r = await uploadPresets(files);
        status.replaceChildren(...[
          h("div", { class: "md-added" }, `Added ${r.added.length} preset${r.added.length === 1 ? "" : "s"}.`),
          r.failed.length ? h("div", { class: "md-failed" }, h("div", {}, `${r.failed.length} couldn't be used:`), h("ul", {}, r.failed.map(([n, why]) => h("li", {}, `${n}: ${why}`)))) : null,
        ].filter(Boolean)); // (replaceChildren would print a null as the text "null")
        draw();
      });
      box.append(
        h("div", { class: "section-title" }, "Milkdrop"),
        h("p", { class: "muted small", style: { maxWidth: "680px" } },
          "Milkdrop draws Winamp's Milkdrop presets in Now Playing (pick “Milkdrop” as the view, or as the background). It needs WebGL 2. Three presets of Hearth's own and the Milkdrop community packs (butterchurn-presets; a setting switches them off) come with it; add more as .milk files (Milkdrop 1 and 2) or butterchurn .json files."),
        store ? h("div", { class: "actions" }, h("button", { class: "btn small", "data-action": "md-upload", onclick: () => file.click() }, icon("plus"), "Add presets…"), file) : h("p", { class: "muted small" }, "Uploading needs the “storage” permission."),
        status, list);
      await draw();
    },
  });

  async function removePreset(name) {
    await loadIndex();
    const key = index.find(([n]) => n === name)?.[1];
    if (key) await store.shared.delete(key);
    await store.shared.set(INDEX, index.filter(([n]) => n !== name));
    cache.delete(name);
  }

  /** Convert and keep uploaded files; files that fail are listed, never fatal. */
  async function uploadPresets(files) {
    const added = [], failed = [];
    let conv = null;
    await loadIndex();
    for (const f of files) {
      const name = presetName(f.name);
      try {
        const text = await f.text();
        let p;
        if (/\.json$/i.test(f.name)) p = JSON.parse(text);
        else {
          conv = conv || await converterLib();
          p = await conv.convertPreset(text);
        }
        if (!isPreset(p)) throw new Error("not a Milkdrop preset");
        if (BUNDLED.some(([b]) => b === name)) throw new Error("a preset that comes with the plugin has this name");
        const key = storageKey("p", name);
        await store.shared.set(key, p);
        index = [...index.filter(([n]) => n !== name), [name, key]];
        await store.shared.set(INDEX, index);
        cache.delete(name);
        added.push(name);
      } catch (e) {
        failed.push([name, String(e?.message || e).slice(0, 200)]);
      }
    }
    return { added, failed };
  }

}

/** The web app calls this when the plugin is switched off (its registrations go by themselves). */
export function deactivate() {
  cleanup?.();
  cleanup = null;
}
