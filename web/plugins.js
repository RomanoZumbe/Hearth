// Hearth's extension points for the web app (plugins plan, phase 1).
//
// The app keeps its own pages, nav links and buttons as before; what plugins (and built-in
// features that register like them) add lives in the registries here, and the app asks them
// at fixed places: new pages (`#/p/<owner>/<name>`) with optional nav links, content in named
// slots, Now Playing visualizers, Settings tabs and track menu items. Everything a plugin adds
// is tagged with its owner, so disabling it removes it all at once (`removeOwner`).
//
// Plugins never import app.js: they get the `hearth` object (`makeApi`), the stable, versioned
// API (API_VERSION). The app passes in what it shares (`setHost`).

export const API_VERSION = 1;

/** The fixed places a plugin can put content into (beyond routes, visualizers, tabs, menus). */
/// Settings' groups a plugin's settings can go in (`settings.tab({ group })`).
export const SETTINGS_GROUPS = ["you", "speakers", "listening", "library", "home", "household"];
export const SLOTS = ["player.buttons", "now.actions", "now.panel", "now.overlay", "album.actions", "artist.actions", "queue.actions", "zone.panel", "correction.actions", "sonos.pair.actions", "foryou.rows"];

const reg = {
  routes: new Map(), // "<owner>/<name>" → { owner, name, title, icon, nav, render }
  slots: new Map(), // slot → Map(key → { owner, render })
  visualizers: new Map(), // id → { owner, id, name, builtin, create }
  tabs: new Map(), // "<owner>/<id>" → { owner, id, title, render, need }
  menu: new Map(), // key → { owner, label, icon, run, when }
};
const events = new Map(); // key → { owner, type, fn }
const messages = new Map(); // key → { owner, fn }: the plugin backend's messages to its web part
const zoneFns = new Map(); // key → { owner, fn }
const errors = new Map(); // owner → last error message
const changeFns = new Set();
let seq = 0;
let host = null;

/** What the app shares with plugins: helpers and state accessors (set once at start). */
export function setHost(h) { host = h; }

/** The app redraws what depends on registrations (nav, the current page) when they change. */
export function onChange(fn) { changeFns.add(fn); return () => changeFns.delete(fn); }
let changeQueued = false;
function changed() {
  if (changeQueued) return;
  changeQueued = true;
  queueMicrotask(() => { changeQueued = false; for (const fn of changeFns) try { fn(); } catch (e) { console.error(e); } });
}

/** Remember a plugin's failure (shown in Settings → Plugins); the app goes on without it. */
export function reportError(owner, e) {
  const msg = e?.message || String(e);
  errors.set(owner, msg);
  console.error(`plugin ${owner}:`, e);
}
export const lastError = (owner) => errors.get(owner) || null;
export const clearError = (owner) => errors.delete(owner);

function guard(owner, fn, ...args) {
  try { return fn(...args); } catch (e) { reportError(owner, e); return null; }
}
const add = (map, key, entry) => { map.set(key, entry); changed(); return () => { if (map.get(key) === entry) { map.delete(key); changed(); } }; };
const nameOk = (s) => typeof s === "string" && /^[a-z0-9][a-z0-9-]{0,40}$/.test(s);

// ---------- what the app asks ----------

/** Routes with a nav link, in registration order. */
export const navRoutes = () => [...reg.routes.values()].filter((r) => r.nav);
export const routeFor = (owner, name) => reg.routes.get(`${owner}/${name}`) || null;
/** Render a plugin page into `view` (an element). Returns false when there is no such page. */
export async function renderRoute(owner, name, arg, view) {
  const r = routeFor(owner, name);
  if (!r) return false;
  try { await r.render(view, arg || ""); } catch (e) { reportError(owner, e); throw e; }
  return true;
}

/** The nodes plugins put into a slot, for this context. Never throws. */
export function slot(name, ctx = {}) {
  const items = reg.slots.get(name);
  if (!items) return [];
  const out = [];
  for (const it of items.values()) {
    const n = guard(it.owner, it.render, ctx);
    if (n == null || n === false) continue;
    out.push(...[n].flat(Infinity).filter((x) => x != null && x !== false));
  }
  return out;
}
export const hasSlot = (name) => !!reg.slots.get(name)?.size;

/** Now Playing views: [id, name] in registration order (the built-in ones first). */
export const visualizers = () => [...reg.visualizers.values()];
export const visualizer = (id) => reg.visualizers.get(id) || null;

/** Settings tabs plugins added: [{ key, title, render, need }]. */
export const settingsTabs = () => [...reg.tabs.entries()].map(([key, t]) => ({ key: `p-${key.replace("/", "-")}`, ...t }));

/** Track menu items for a track: those whose `when(track)` (if given) says yes. A `when` that
 *  throws hides its item (and the error is reported like any of the plugin's). */
export const trackMenu = (track) => [...reg.menu.values()].filter((it) => typeof it.when !== "function" || (track && !!guard(it.owner, it.when, track)));
export function runMenu(item, track) { guard(item.owner, item.run, track); }

/** Server events, after the app has handled them. A plugin's messages from its backend
 *  (`plugin_message`) go only to that plugin: to its `messages.on` handlers (with the data),
 *  and to its own `events.on` handlers. */
export function emitEvent(m) {
  const own = m?.type === "plugin_message" ? m.plugin : null;
  for (const e of events.values()) {
    if (own != null && e.owner !== own) continue;
    if (e.type === "*" || e.type === m?.type) guard(e.owner, e.fn, m);
  }
  if (own != null) for (const e of messages.values()) if (e.owner === own) guard(e.owner, e.fn, m.data);
}
/** The selected zone (or its state) changed. */
let lastZoneKey = "";
export function emitZone(z) {
  const key = z ? `${z.id}|${z.state}|${z.index}|${z.now_playing?.title || ""}` : "";
  if (key === lastZoneKey) return;
  lastZoneKey = key;
  for (const f of zoneFns.values()) guard(f.owner, f.fn, z || null);
}

/** Remove everything an owner registered (a plugin switched off). */
export function removeOwner(owner) {
  for (const map of [reg.routes, reg.visualizers, reg.tabs, reg.menu, events, messages, zoneFns]) {
    for (const [k, v] of map) if (v.owner === owner) map.delete(k);
  }
  for (const items of reg.slots.values()) for (const [k, v] of items) if (v.owner === owner) items.delete(k);
  if (focusState?.owner === owner) focusStop();
  changed();
}
/** Owners with anything registered (for tests and Settings). */
export function owners() {
  const s = new Set();
  for (const map of [reg.routes, reg.visualizers, reg.tabs, reg.menu, events, messages, zoneFns]) for (const v of map.values()) s.add(v.owner);
  for (const items of reg.slots.values()) for (const v of items.values()) s.add(v.owner);
  return s;
}

// ---------- focus navigation (hearth.ui.focus) ----------
//
// Moving a visible focus ring through what can be clicked on the page with a few inputs only
// (a knob: turn, press, long press; a remote's arrows): for screens without a pointer, such as
// a bridge's kiosk. Generic: it knows nothing about the device driving it. One at a time.

const FOCUSABLE = 'a[href], button:not([disabled]), input:not([disabled]):not([type="hidden"]), select:not([disabled]), textarea:not([disabled]), summary, [tabindex]:not([tabindex="-1"])';
export const FOCUS_CLASS = "hearth-focus";
let focusState = null; // { owner, root, el }

function shownEl(el) {
  if (el.closest("[hidden], [inert], [aria-hidden='true']")) return false;
  for (let n = el; n && n.nodeType === 1; n = n.parentElement) {
    const cs = n.ownerDocument.defaultView.getComputedStyle(n);
    if (cs.display === "none" || cs.visibility === "hidden") return false;
  }
  return true;
}
function focusRoot() {
  const r = focusState?.root;
  const el = typeof r === "function" ? r() : r;
  // an open dialog (modal, popover) takes the focus first
  return document.querySelector(".modal-back .modal, .popover") || el || document.querySelector("#view") || document.body;
}
/** What the focus can land on now, in page order. */
export function focusables() {
  return [...focusRoot().querySelectorAll(FOCUSABLE)].filter(shownEl);
}
function focusSet(el) {
  // counts as using the screen (a kiosk stays on the page instead of going back after idle)
  try { window.dispatchEvent(new Event("hearth:input")); } catch { /* no window */ }
  focusState.el?.classList.remove(FOCUS_CLASS);
  focusState.el = el || null;
  if (!el) return;
  el.classList.add(FOCUS_CLASS);
  try { el.focus({ preventScroll: true }); } catch { /* not focusable */ }
  el.scrollIntoView?.({ block: "nearest", inline: "nearest" });
}
function focusStop() {
  focusState?.el?.classList.remove(FOCUS_CLASS);
  focusState = null;
}
function focusMove(n) {
  const list = focusables();
  if (!list.length) return focusSet(null);
  let i = list.indexOf(focusState.el);
  // the page changed under it (a new view): start at the first item again
  i = i < 0 ? (n > 0 ? -1 : 0) : i;
  const next = Math.max(0, Math.min(list.length - 1, i + n));
  focusSet(list[next]);
}

// ---------- registering (also used by the app for its built-in parts) ----------

export function addVisualizer(owner, v) {
  if (!v || !nameOk(v.id) || (!v.builtin && typeof v.create !== "function")) throw new Error("visualizers.add: needs an id ([a-z0-9-]) and create(canvas, feed)");
  const id = v.builtin ? v.id : `${owner}:${v.id}`;
  // `waveform: true`: it reads feed.waveform() (the raw samples; only for plugins allowed
  // audio.waveform), so the app asks the server for them while it is shown
  return add(reg.visualizers, id, { owner, id, name: String(v.name || v.id), builtin: !!v.builtin, create: v.create, waveform: !!v.waveform, background: !!v.background });
}

// ---------- the `hearth` object a plugin gets ----------

/**
 * The API for one owner (a plugin id). Version 1:
 * routes.add, slots.add, visualizers.add, menus.track, settings.tab, events.on, zone, onZone,
 * api, backend, ui { h, icon, toast, modal, menu, focus }, messages.on (the backend's messages),
 * kiosk (on a bridge's screen), plus (phase 2) storage and settings values.
 */
export function makeApi(owner, extra = {}) {
  if (!host) throw new Error("plugins: the app hasn't started");
  const routes = {
    /** A page at #/p/<owner>/<name>; with `nav: true` also a link in the nav. */
    add(name, opts = {}) {
      if (!nameOk(name) || typeof opts.render !== "function") throw new Error("routes.add(name, { render }): name is [a-z0-9-]");
      return add(reg.routes, `${owner}/${name}`, { owner, name, title: String(opts.title || name), icon: opts.icon || "list", nav: !!opts.nav, render: opts.render, href: `#/p/${owner}/${name}` });
    },
  };
  const slots = {
    add(name, render) {
      if (!SLOTS.includes(name)) throw new Error(`slots.add: unknown slot "${name}" (${SLOTS.join(", ")})`);
      if (typeof render !== "function") throw new Error("slots.add(slot, render): render is a function");
      if (!reg.slots.has(name)) reg.slots.set(name, new Map());
      return add(reg.slots.get(name), `${owner}#${++seq}`, { owner, render });
    },
  };
  const visualizers = { add: (v) => addVisualizer(owner, { ...v, builtin: false }) };
  const menus = {
    /** An item in a track row's actions: run(track) with { id } (the track id). */
    track(item = {}) {
      if (typeof item.run !== "function" || !item.label) throw new Error("menus.track({ label, run }): both needed");
      return add(reg.menu, `${owner}#${++seq}`, { owner, label: String(item.label), icon: item.icon || "plus", run: item.run, when: typeof item.when === "function" ? item.when : null });
    },
  };
  const settings = {
    ...(extra.settings || {}),
    /** A tab in Settings (for the plugin's own settings page). */
    tab(opts = {}) {
      if (typeof opts.render !== "function" || !opts.title) throw new Error("settings.tab({ title, render }): both needed");
      const id = nameOk(opts.id) ? opts.id : "main";
      // where it goes (settings plan): one of Settings' groups, or a section of one of its pages
      const group = SETTINGS_GROUPS.includes(opts.group) ? opts.group : null;
      const page = nameOk(opts.page) ? opts.page : null;
      return add(reg.tabs, `${owner}/${id}`, { owner, id, title: String(opts.title), render: opts.render, need: opts.need || null, group, page });
    },
  };
  const on = (map, entry) => { const k = `${owner}#${++seq}`; map.set(k, entry); return () => map.delete(k); };
  return Object.freeze({
    version: API_VERSION,
    plugin: Object.freeze({ id: owner }),
    routes: Object.freeze(routes),
    slots: Object.freeze(slots),
    visualizers: Object.freeze(visualizers),
    menus: Object.freeze(menus),
    settings: Object.freeze(settings),
    events: Object.freeze({ on: (type, fn) => on(events, { owner, type: String(type || "*"), fn }) }),
    /** fn(data) for each message the plugin's backend sends with `hearth_message` (the SDK's
     *  `message`). Every browser running the plugin gets every message. */
    messages: Object.freeze({ on: (fn) => on(messages, { owner, fn }) }),
    /** On a bridge's screen (the Pi kiosk): { output, bridge } of that screen; else null. */
    kiosk: extra.kiosk ? Object.freeze({ ...extra.kiosk }) : null,
    zone: () => host.zone(),
    /** fn(zone) now and whenever the selected zone (or its state) changes. */
    onZone: (fn) => {
      const off = on(zoneFns, { owner, fn });
      queueMicrotask(() => guard(owner, fn, host.zone() || null));
      return off;
    },
    /** Live analysis of a zone, timed to what is heard (async iterators; `break` stops them):
     *  audio.spectrum(zoneId) with audio.spectrum, audio.waveform(zoneId) with audio.waveform. */
    audio: extra.audio || null,
    api: (path, opts) => host.api(path, opts),
    /** The plugin's own routes (its backend's `http` export): `/api/plugins/<id>/r/<path>`. */
    backend: (path = "", opts) => host.api(`/plugins/${owner}/r/${String(path).replace(/^\//, "")}`, opts),
    storage: extra.storage || null,
    ui: Object.freeze({
      h: host.h, icon: host.icon, toast: host.toast, modal: host.modal, menu: host.menu, render: host.render,
      /** A visible focus ring moved through what can be clicked on the page (screens without a
       *  pointer): start({ root? }), move(n) (±items), activate() (a click), back() (the
       *  previous page), stop(), active(), current(). One at a time; starting takes it over. */
      focus: Object.freeze({
        start(opts = {}) {
          focusStop();
          focusState = { owner, root: opts.root || null, el: null };
          focusMove(0);
          return focusState.el;
        },
        move(n = 1) { if (focusState) focusMove(Math.trunc(Number(n)) || 0); return focusState?.el || null; },
        activate() {
          const el = focusState?.el;
          if (!el || !el.isConnected) return false;
          el.click();
          return true;
        },
        back() { if (focusState) { focusSet(null); history.back(); } },
        stop() { if (focusState?.owner === owner) focusStop(); },
        active: () => focusState?.owner === owner,
        current: () => (focusState?.owner === owner ? focusState.el : null),
      }),
    }),
  });
}
