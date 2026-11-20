// Hearth web client. No build step: plain ES module, talks to /api and /api/ws.

// ---------- helpers ----------
const $ = (sel, root = document) => root.querySelector(sel);

/** Create an element. Children may be nodes, strings, arrays, or null. Text is never parsed as HTML. */
function h(tag, attrs = {}, ...children) {
  const el = document.createElementNS(
    tag === "svg" || tag === "use" ? "http://www.w3.org/2000/svg" : "http://www.w3.org/1999/xhtml",
    tag,
  );
  for (const [k, v] of Object.entries(attrs || {})) {
    if (v == null || v === false) continue;
    if (k.startsWith("on") && typeof v === "function") el.addEventListener(k.slice(2), v);
    else if (k === "class") el.setAttribute("class", v);
    else if (k === "style" && typeof v === "object") Object.assign(el.style, v);
    else if (k in el && typeof v !== "string" && tag !== "svg" && tag !== "use") el[k] = v;
    else el.setAttribute(k, v === true ? "" : v);
  }
  for (const c of children.flat(Infinity)) {
    if (c == null || c === false) continue;
    el.append(c instanceof Node ? c : String(c));
  }
  return el;
}
const icon = (name) => h("svg", {}, h("use", { href: `#i-${name}` }));

const fmtTime = (ms) => {
  if (ms == null || !isFinite(ms)) return "–:––";
  const s = Math.max(0, Math.floor(ms / 1000));
  const hh = Math.floor(s / 3600), mm = Math.floor((s % 3600) / 60), ss = String(s % 60).padStart(2, "0");
  return hh ? `${hh}:${String(mm).padStart(2, "0")}:${ss}` : `${mm}:${ss}`;
};
const fmtLong = (ms) => {
  if (ms > 0 && ms < 60000) return "<1 min";
  const m = Math.round(ms / 60000);
  return m >= 60 ? `${Math.floor(m / 60)} h ${m % 60} min` : `${m} min`;
};
const fmtRate = (r) => (r % 1000 === 0 ? `${r / 1000}` : (r / 1000).toFixed(1)) + " kHz";

function hashHue(str) {
  let x = 0;
  for (const ch of str) x = (x * 31 + ch.codePointAt(0)) >>> 0;
  return x % 360;
}
function initials(str) {
  const words = (str || "?").replace(/^(the|a|an)\s+/i, "").split(/\s+/).filter(Boolean);
  return (words.slice(0, 2).map((w) => [...w][0]).join("") || "?").toUpperCase();
}

/** Artwork with a generated fallback (gradient + initials) until/unless an image exists. */
function artBox(kind, id, title, extraClass = "") {
  const hue = hashHue(title || String(id));
  const box = h("div", {
    class: `art ${extraClass}`,
    "data-art": id != null ? `${kind}:${id}` : null,
    style: { background: `linear-gradient(135deg, hsl(${hue} 45% 38%), hsl(${(hue + 40) % 360} 50% 22%))` },
  }, h("span", { class: "initials" }, initials(title)));
  if (id != null && !artMissing.has(`${kind}:${id}`)) attachImage(box, kind, id);
  return box;
}
function attachImage(box, kind, id, bust = "") {
  const src = kind === "album" ? `/api/albums/${id}/art` : `/api/artists/${id}/image`;
  const img = h("img", { alt: "", loading: "lazy", decoding: "async", src: src + bust });
  img.addEventListener("error", () => { artMissing.add(`${kind}:${id}`); img.remove(); });
  img.addEventListener("load", () => box.querySelector(".initials")?.remove());
  box.append(img);
}
const art = (albumId, title, extraClass = "") => artBox("album", albumId, title, extraClass);
const artistArt = (artistId, name, extraClass = "") => artBox("artist", artistId, name, `round ${extraClass}`);
const artMissing = new Set();

/** New artwork arrived from the server: fill in matching placeholders already on screen. */
function onArtUpdated(kind, id) {
  const key = `${kind}:${id}`;
  artMissing.delete(key);
  for (const box of document.querySelectorAll(`.art[data-art="${key}"]`)) {
    if (!box.querySelector("img")) attachImage(box, kind, id, `?t=${Date.now()}`);
  }
}

function toast(msg, isErr = false) {
  const t = $("#toast");
  t.textContent = msg;
  t.className = `toast show${isErr ? " err" : ""}`;
  clearTimeout(toast.timer);
  toast.timer = setTimeout(() => (t.className = "toast"), 2600);
}

async function api(path, opts = {}) {
  const init = { ...opts, headers: { ...(opts.headers || {}) } };
  if (opts.body !== undefined && typeof opts.body !== "string") {
    init.body = JSON.stringify(opts.body);
    init.headers["content-type"] = "application/json";
  }
  const res = await fetch(`/api${path}`, init);
  if (!res.ok) {
    let msg = `${res.status} ${res.statusText}`;
    try { msg = (await res.json()).error || msg; } catch { /* not JSON */ }
    throw new Error(msg);
  }
  if (res.status === 204 || res.status === 202) return null;
  return res.json();
}
const post = (path, body = {}) => api(path, { method: "POST", body });
async function attempt(fn, okMsg) {
  try {
    const r = await fn();
    if (okMsg) toast(okMsg);
    return r;
  } catch (e) {
    toast(e.message, true);
  }
}

function setRangeFill(input) {
  const min = +input.min || 0, max = +input.max || 100;
  input.style.setProperty("--fill", `${((+input.value - min) / (max - min || 1)) * 100}%`);
}

const store = {
  get(k, d) { try { return localStorage.getItem(k) ?? d; } catch { return d; } },
  set(k, v) { try { localStorage.setItem(k, v); } catch { /* private mode */ } },
};

// ---------- state ----------
const S = {
  zones: new Map(), // id -> snapshot
  pos: new Map(),   // id -> { ms, at } position anchor for interpolation
  zoneId: store.get("hearth.zone", null),
  stats: null,
  scanning: false,
  outputs: [],      // all devices incl. hidden ones (settings)
};

async function loadOutputs() {
  try { S.outputs = await api("/outputs"); } catch { /* offline */ }
  const r = route().name;
  if (r === "settings") renderSettings();
  else if (r === "zones") renderZones();
}

function currentZone() {
  if (S.zoneId && S.zones.has(S.zoneId)) return S.zones.get(S.zoneId);
  // Fall back to a playing zone, then the first one.
  const zones = sortedZones();
  const z = zones.find((z) => z.state === "playing") || zones[0] || null;
  if (z) S.zoneId = z.id;
  return z;
}
function selectZone(id) {
  S.zoneId = id;
  store.set("hearth.zone", id);
  renderPlayer();
  rerenderIfZoneDependent();
}
function sortedZones() {
  return [...S.zones.values()].sort((a, b) =>
    (b.state === "playing") - (a.state === "playing") || a.name.localeCompare(b.name));
}
function livePosition(z) {
  const p = S.pos.get(z.id);
  if (!p) return z.position_ms;
  return z.state === "playing" ? p.ms + (performance.now() - p.at) : p.ms;
}
function zoneVolume(z) {
  if (!z || !z.outputs.length) return 0;
  return Math.round(z.outputs.reduce((a, o) => a + o.volume, 0) / z.outputs.length);
}

// ---------- websocket ----------
let ws, wsRetry = 500;
function connect() {
  const conn = $("#conn");
  ws = new WebSocket(`${location.protocol === "https:" ? "wss" : "ws"}://${location.host}/api/ws`);
  ws.onopen = () => {
    wsRetry = 500;
    conn.dataset.state = "open";
    conn.textContent = "connected";
    S.zones.clear();
    loadStats();
    loadOutputs();
  };
  ws.onmessage = (ev) => {
    let m;
    try { m = JSON.parse(ev.data); } catch { return; }
    onEvent(m);
  };
  ws.onclose = () => {
    conn.dataset.state = "closed";
    conn.textContent = "reconnecting…";
    setTimeout(connect, wsRetry);
    wsRetry = Math.min(wsRetry * 2, 8000);
  };
}

let zoneRenderQueued = false;
function onEvent(m) {
  switch (m.type) {
    case "zone_changed":
      S.zones.set(m.zone.id, m.zone);
      S.pos.set(m.zone.id, { ms: m.zone.position_ms, at: performance.now() });
      scheduleZoneRender();
      break;
    case "zone_removed":
      S.zones.delete(m.zone_id);
      S.pos.delete(m.zone_id);
      scheduleZoneRender();
      break;
    case "position": {
      const z = S.zones.get(m.zone_id);
      if (z) z.position_ms = m.position_ms;
      S.pos.set(m.zone_id, { ms: m.position_ms, at: performance.now() });
      break;
    }
    case "outputs_changed":
      clearTimeout(onEvent.outTimer);
      onEvent.outTimer = setTimeout(loadOutputs, 150);
      break;
    case "art_updated":
      onArtUpdated(m.kind, m.id);
      break;
    case "scan_started":
      S.scanning = true;
      renderStats();
      break;
    case "scan_progress":
      S.scanning = true;
      renderStats(m.scanned);
      break;
    case "scan_finished":
      S.scanning = false;
      loadStats();
      if (m.added || m.removed || m.updated) {
        toast(`Library updated: +${m.added} / ${m.updated} changed / −${m.removed}`);
        if (["albums", "artists", "artist", "album", "search"].includes(route().name)) render();
      }
      break;
  }
}
function scheduleZoneRender() {
  if (zoneRenderQueued) return;
  zoneRenderQueued = true;
  requestAnimationFrame(() => {
    zoneRenderQueued = false;
    renderPlayer();
    rerenderIfZoneDependent();
  });
}
function rerenderIfZoneDependent() {
  const r = route().name;
  if (r === "zones") renderZones();
  else if (r === "queue") renderQueue();
  else if (r === "album") markPlayingTracks();
}

async function loadStats() {
  try {
    const st = await api("/status");
    S.stats = st.library;
    S.scanning = st.scanning;
  } catch { /* offline */ }
  renderStats();
}
function renderStats(scanned) {
  const el = $("#lib-stats");
  el.replaceChildren();
  if (S.stats) {
    el.append(`${S.stats.albums} albums · ${S.stats.tracks} tracks`, h("br"), fmtLong(S.stats.duration_ms));
  }
  if (S.scanning) el.append(h("div", { class: "scan-bar", style: { marginTop: "6px" } }), scanned ? `Scanning… ${scanned} files` : "Scanning…");
  $("#rescan").disabled = S.scanning;
}

// ---------- playback actions ----------
function needZone() {
  const z = currentZone();
  if (!z) toast("No zones available. Connect an output first.", true);
  return z;
}
const control = (action, extra = {}) => {
  const z = needZone();
  if (z) attempt(() => post(`/zones/${z.id}/control`, { action, ...extra }));
};
function queue(body, msg) {
  const z = needZone();
  if (z) attempt(() => post(`/zones/${z.id}/queue`, body), msg?.replace("%z", z.name));
}
const playAlbum = (albumId, start = 0) => queue({ album_id: albumId, mode: "replace", start });
const playNext = (body) => queue({ ...body, mode: "next" }, "Playing next in %z");
const addToQueue = (body) => queue({ ...body, mode: "append" }, "Added to queue in %z");

// Throttled volume: send at most every 120 ms while dragging, always send the final value.
function throttle(fn, ms) {
  let last = 0, timer = null, pending = null;
  return (...args) => {
    pending = args;
    const now = Date.now();
    const run = () => { last = Date.now(); timer = null; fn(...pending); };
    if (now - last >= ms) run();
    else if (!timer) timer = setTimeout(run, ms - (now - last));
  };
}
const setOutputVolume = throttle((id, volume) => attempt(() => post(`/outputs/${encodeURIComponent(id)}/volume`, { volume })), 120);
const setZoneVolume = throttle((zid, volume) => attempt(() => post(`/zones/${zid}/control`, { action: "volume", volume })), 120);

// ---------- popovers ----------
function popover(anchor, build) {
  closePopover();
  const root = $("#popover-root");
  const backdrop = h("div", { class: "backdrop", onclick: closePopover });
  const pop = h("div", { class: "popover", role: "dialog" });
  build(pop);
  root.append(backdrop, pop);
  const r = anchor.getBoundingClientRect();
  const pw = pop.offsetWidth, ph = pop.offsetHeight;
  let left = Math.min(Math.max(12, r.right - pw), innerWidth - pw - 12);
  let top = r.top - ph - 8;
  if (top < 12) top = Math.min(r.bottom + 8, innerHeight - ph - 12);
  pop.style.left = `${left}px`;
  pop.style.top = `${top}px`;
  pop.querySelector("button, input")?.focus();
}
function closePopover() { $("#popover-root").replaceChildren(); }
document.addEventListener("keydown", (e) => { if (e.key === "Escape") closePopover(); });

function zonePicker(anchor) {
  popover(anchor, (pop) => {
    pop.append(h("div", { class: "ph" }, "Play to"));
    for (const z of sortedZones()) {
      pop.append(h("button", {
        class: `pi${z.id === S.zoneId ? " sel" : ""}`,
        onclick: () => { selectZone(z.id); closePopover(); },
      },
      icon("speaker"),
      h("div", { class: "grow" },
        h("div", { class: "ellipsis" }, z.name),
        h("div", { class: "small muted ellipsis" }, z.now_playing ? `${z.state === "playing" ? "▶ " : ""}${z.now_playing.title}` : "Idle"))));
    }
    pop.append(h("div", { class: "pfoot" }, h("a", { class: "btn ghost small", href: "#/zones", onclick: closePopover }, "Manage zones")));
  });
}

function groupPicker(anchor, zone) {
  const others = sortedZones().filter((z) => z.id !== zone.id);
  popover(anchor, (pop) => {
    pop.append(h("div", { class: "ph" }, `Group with ${zone.name}`));
    if (!others.length) pop.append(h("div", { class: "pi muted" }, "No other zones"));
    const boxes = others.map((z) => {
      const cb = h("input", { type: "checkbox", value: z.id });
      pop.append(h("label", { class: "pi" }, cb, h("span", { class: "grow ellipsis" }, z.name),
        z.state === "playing" ? h("span", { class: "badge" }, "will stop") : null));
      return cb;
    });
    pop.append(h("div", { class: "pfoot" },
      h("button", { class: "btn ghost small", onclick: closePopover }, "Cancel"),
      h("button", {
        class: "btn primary small",
        onclick: async () => {
          const zones = boxes.filter((b) => b.checked).map((b) => b.value);
          closePopover();
          if (zones.length) await attempt(() => post(`/zones/${zone.id}/group`, { zones }), "Grouped");
        },
      }, "Group")));
  });
}

function renamePicker(anchor, zone) {
  popover(anchor, (pop) => {
    const input = h("input", { class: "rename-input", value: zone.custom_name ? zone.name : "", placeholder: zone.default_name, maxlength: 80, "aria-label": "Zone name" });
    const save = async (name) => {
      closePopover();
      await attempt(() => post(`/zones/${zone.id}/name`, { name }), name ? `Renamed to ${name}` : "Name reset");
    };
    input.addEventListener("keydown", (e) => { if (e.key === "Enter") save(input.value.trim()); });
    pop.append(
      h("div", { class: "ph" }, "Zone name"),
      h("div", { style: { padding: "4px 10px 2px" } }, input),
      h("div", { class: "small muted", style: { padding: "6px 10px 0" } },
        zone.outputs.length > 1 ? "Saved for this exact group of speakers." : "Also used when this speaker is part of an unnamed group."),
      h("div", { class: "pfoot" },
        zone.custom_name ? h("button", { class: "btn ghost small", onclick: () => save("") }, "Reset") : null,
        h("button", { class: "btn ghost small", onclick: closePopover }, "Cancel"),
        h("button", { class: "btn primary small", onclick: () => save(input.value.trim()) }, "Save")));
    setTimeout(() => input.select(), 0);
  });
}

function transferPicker(anchor, zone) {
  popover(anchor, (pop) => {
    pop.append(h("div", { class: "ph" }, "Move queue to"));
    for (const z of sortedZones().filter((z) => z.id !== zone.id)) {
      pop.append(h("button", {
        class: "pi",
        onclick: async () => {
          closePopover();
          await attempt(() => post(`/zones/${zone.id}/transfer`, { to: z.id }), `Moved to ${z.name}`);
          selectZone(z.id);
        },
      }, icon("move"), h("span", { class: "grow ellipsis" }, z.name)));
    }
  });
}

function volumePopover(anchor, zone) {
  popover(anchor, (pop) => {
    pop.append(h("div", { class: "ph" }, zone.name));
    for (const o of zone.outputs) pop.append(outputRow(o));
  });
}

const KIND_LABEL = { local: "Sound card", endpoint: "Hearth endpoint", upnp: "UPnP / DLNA", null: "Virtual" };
function kindLabel(o) {
  const k = KIND_LABEL[o.kind] || o.kind;
  return o.model ? `${o.model} · ${k}` : k;
}

function outputRow(o, zone) {
  const slider = h("input", { type: "range", min: 0, max: 100, value: o.volume, "aria-label": `${o.name} volume` });
  setRangeFill(slider);
  slider.addEventListener("input", () => { setRangeFill(slider); setOutputVolume(o.id, +slider.value); });
  return h("div", { class: "out-row" },
    h("div", { class: "ellipsis" }, h("div", { class: "ellipsis" }, o.name),
      h("div", { class: "kind ellipsis", title: o.model || "" }, kindLabel(o))),
    slider,
    zone && zone.outputs.length > 1
      ? h("button", {
        class: "icon-btn sm", title: "Remove from group",
        onclick: () => attempt(() => post(`/zones/${zone.id}/split`, { output: o.id }), `${o.name} split off`),
      }, icon("unlink"))
      : h("span"));
}

// ---------- player bar ----------
const P = {}; // persistent player elements
function buildPlayer() {
  const root = $("#player");
  P.art = h("div", { class: "art" });
  P.title = h("div", { class: "np-t ellipsis" });
  P.sub = h("div", { class: "np-s ellipsis" });
  P.play = h("button", { class: "play", title: "Play/Pause (space)", onclick: () => control("play_pause") }, icon("play"));
  P.prev = h("button", { class: "icon-btn", title: "Previous", onclick: () => control("previous") }, icon("prev"));
  P.next = h("button", { class: "icon-btn", title: "Next", onclick: () => control("next") }, icon("next"));
  P.shuffle = h("button", { class: "icon-btn sm", title: "Shuffle", onclick: () => {
    const z = currentZone(); if (z) control("shuffle", { enabled: !z.shuffle });
  } }, icon("shuffle"));
  P.repeat = h("button", { class: "icon-btn sm", title: "Repeat", onclick: () => {
    const z = currentZone(); if (!z) return;
    control("repeat", { mode: { off: "all", all: "one", one: "off" }[z.repeat] });
  } }, icon("repeat"));
  P.repeatOne = h("span", { class: "small", style: { marginLeft: "-8px", fontWeight: 700, color: "var(--accent)" } });
  P.cur = h("span", {}, "0:00");
  P.dur = h("span", {}, "0:00");
  P.seek = h("input", { type: "range", min: 0, max: 1000, value: 0, "aria-label": "Seek" });
  P.seeking = false;
  P.seek.addEventListener("input", () => {
    P.seeking = true;
    setRangeFill(P.seek);
    const z = currentZone();
    if (z?.now_playing) P.cur.textContent = fmtTime((+P.seek.value / 1000) * z.now_playing.duration_ms);
  });
  P.seek.addEventListener("change", () => {
    const z = currentZone();
    P.seeking = false;
    if (z?.now_playing) control("seek", { position_ms: Math.round((+P.seek.value / 1000) * z.now_playing.duration_ms) });
  });
  P.fmt = h("span", { class: "fmt" });
  P.zoneBtn = h("button", { class: "zone-btn", onclick: (e) => zonePicker(e.currentTarget) },
    icon("speaker"), h("span", { class: "zn" }), icon("chevron"));
  P.volIcon = h("button", { class: "icon-btn sm", title: "Volume per output" }, icon("volume"));
  P.volIcon.addEventListener("click", (e) => { const z = currentZone(); if (z) volumePopover(e.currentTarget, z); });
  P.vol = h("input", { type: "range", min: 0, max: 100, value: 0, "aria-label": "Zone volume" });
  P.vol.addEventListener("input", () => {
    setRangeFill(P.vol);
    const z = currentZone();
    if (z) { P.volDragging = Date.now(); setZoneVolume(z.id, +P.vol.value); }
  });

  root.append(
    h("div", { class: "np" }, P.art, h("div", { style: { minWidth: 0 } }, P.title, P.sub)),
    h("div", { class: "transport" },
      h("div", { class: "buttons" }, P.shuffle, P.prev, P.play, P.next, P.repeat, P.repeatOne),
      h("div", { class: "seek" }, P.cur, P.seek, P.dur)),
    h("div", { class: "right" }, P.fmt, P.zoneBtn, h("div", { class: "vol" }, P.volIcon, P.vol)),
  );
}

function renderPlayer() {
  const z = currentZone();
  const np = z?.now_playing;
  P.zoneBtn.querySelector(".zn").textContent = z ? z.name : "No zones";
  P.art.replaceWith((P.art = np ? art(np.album_id, np.album) : h("div", { class: "art" })));
  if (np) P.art.addEventListener("click", () => (location.hash = `#/album/${np.album_id}`));
  P.title.textContent = np ? np.title : z ? "Nothing playing" : "";
  P.sub.replaceChildren();
  if (np) P.sub.append(np.artist, " · ", h("a", { href: `#/album/${np.album_id}` }, np.album));
  const playing = z?.state === "playing";
  P.play.replaceChildren(icon(playing ? "pause" : "play"));
  P.play.disabled = !z || !z.queue.length;
  P.prev.disabled = P.next.disabled = !np;
  P.shuffle.classList.toggle("on", !!z?.shuffle);
  P.repeat.classList.toggle("on", z?.repeat && z.repeat !== "off");
  P.repeatOne.textContent = z?.repeat === "one" ? "1" : "";
  P.seek.disabled = !np;
  P.dur.textContent = np ? fmtTime(np.duration_ms) : "0:00";
  if (z?.stream) {
    const s = z.stream;
    P.fmt.textContent = `${fmtRate(s.sample_rate)}${s.bit_perfect ? " · bit-perfect" : ""}`;
    P.fmt.className = `fmt${s.bit_perfect ? " bp" : ""}`;
    P.fmt.title = s.bit_perfect ? "Every output receives the source rate unmodified" : "Resampled for at least one output";
  } else P.fmt.textContent = "";
  // Don't fight the user's drag with server echoes.
  if (!P.volDragging || Date.now() - P.volDragging > 800) {
    P.vol.value = zoneVolume(z);
    setRangeFill(P.vol);
  }
  P.vol.disabled = !z;
  P.volIcon.replaceChildren(icon(zoneVolume(z) === 0 ? "mute" : "volume"));
  document.title = np && playing ? `${np.title} · ${np.artist}` : "Hearth";
  tick();
}

function tick() {
  const z = currentZone();
  const np = z?.now_playing;
  if (!np || P.seeking) {
    if (!np) { P.cur.textContent = "0:00"; P.seek.value = 0; setRangeFill(P.seek); }
    return;
  }
  const pos = Math.min(livePosition(z), np.duration_ms);
  P.cur.textContent = fmtTime(pos);
  P.seek.value = np.duration_ms ? Math.round((pos / np.duration_ms) * 1000) : 0;
  setRangeFill(P.seek);
}
setInterval(tick, 250);

// ---------- routing ----------
function route() {
  const parts = location.hash.replace(/^#\/?/, "").split("/");
  const name = parts[0] || "albums";
  return { name, arg: parts.slice(1).map(decodeURIComponent).join("/") };
}

const view = () => $("#view");
let renderToken = 0;

async function render() {
  const r = route();
  const token = ++renderToken;
  for (const a of document.querySelectorAll("#nav a")) {
    const active = a.dataset.route === r.name || (r.name === "album" && a.dataset.route === "albums") || (r.name === "artist" && a.dataset.route === "artists");
    a.classList.toggle("active", active);
  }
  const views = { albums: renderAlbums, album: renderAlbum, artists: renderArtists, artist: renderArtist, search: renderSearch, queue: renderQueue, zones: renderZones, settings: renderSettings };
  const fn = views[r.name] || renderAlbums;
  try {
    await fn(r.arg, token);
  } catch (e) {
    if (token === renderToken) view().replaceChildren(h("div", { class: "empty" }, h("h2", {}, "Something went wrong"), e.message));
  }
}
const stale = (token) => token !== renderToken;
function show(...nodes) {
  view().replaceChildren(...nodes.flat(Infinity).filter((n) => n != null && n !== false));
}

// ---------- albums ----------
let albumsCache = null;
async function getAlbums(force) {
  if (!albumsCache || force) albumsCache = await api("/albums");
  return albumsCache;
}

function albumCard(a) {
  const card = h("div", { class: "card", tabindex: 0, role: "link", onclick: () => (location.hash = `#/album/${a.id}`),
    onkeydown: (e) => { if (e.key === "Enter") location.hash = `#/album/${a.id}`; } });
  const cover = art(a.id, a.title);
  cover.append(h("button", { class: "play-fab", title: `Play ${a.title}`, onclick: (e) => { e.stopPropagation(); playAlbum(a.id); } }, icon("play")));
  card.append(cover, h("div", { class: "t ellipsis", title: a.title }, a.title), h("div", { class: "s ellipsis" }, a.artist, a.year ? ` · ${a.year}` : ""));
  return card;
}

async function renderAlbums(_arg, token) {
  const albums = await getAlbums(true);
  if (stale(token)) return;
  if (!albums.length) {
    return show(h("div", { class: "empty" }, h("h2", {}, "Your library is empty"),
      "Add folders to music_dirs in hearth.toml, then rescan.",
      h("div", { style: { marginTop: "14px" } }, h("button", { class: "btn primary", onclick: rescan }, "Rescan now"))));
  }
  const sort = store.get("hearth.albumSort", "artist");
  const sel = h("select", { class: "select", "aria-label": "Sort albums" },
    ...[["artist", "Artist"], ["title", "Title"], ["year", "Year"], ["recent", "Recently added"]].map(([v, l]) => h("option", { value: v, selected: v === sort }, l)));
  const grid = h("div", { class: "grid" });
  const draw = () => {
    const by = sel.value;
    store.set("hearth.albumSort", by);
    const list = [...albums];
    const cmp = (a, b) => a.localeCompare(b, undefined, { sensitivity: "base" });
    if (by === "title") list.sort((a, b) => cmp(a.title, b.title));
    else if (by === "year") list.sort((a, b) => (b.year || 0) - (a.year || 0) || cmp(a.artist, b.artist));
    else if (by === "recent") list.sort((a, b) => b.id - a.id);
    else list.sort((a, b) => cmp(a.artist, b.artist) || (a.year || 0) - (b.year || 0) || cmp(a.title, b.title));
    grid.replaceChildren(...list.map(albumCard));
  };
  sel.addEventListener("change", draw);
  draw();
  show(h("div", { class: "view-head" }, h("h1", {}, "Albums"), h("span", { class: "muted" }, `${albums.length}`), h("span", { class: "spacer" }), sel), grid);
}

// ---------- album ----------
async function renderAlbum(id, token) {
  const { album, tracks, online_art } = await api(`/albums/${encodeURIComponent(id)}`);
  if (stale(token)) return;
  const totalMs = tracks.reduce((a, t) => a + t.duration_ms, 0);
  const rates = [...new Set(tracks.map((t) => t.sample_rate && `${t.bit_depth ? t.bit_depth + "-bit / " : ""}${fmtRate(t.sample_rate)}`).filter(Boolean))];
  const codecName = (c) => ({ Flac: "FLAC", Mpeg: "MP3", Mp4: "AAC/ALAC", Aac: "AAC", Vorbis: "Vorbis", Opus: "Opus", Wav: "WAV", Aiff: "AIFF", WavPack: "WavPack", Ape: "APE" })[c] || c;
  const codecs = [...new Set(tracks.map((t) => t.codec && codecName(t.codec)).filter(Boolean))];
  const multiDisc = new Set(tracks.map((t) => t.disc_no || 1)).size > 1;
  const variousArtists = tracks.some((t) => t.artist !== album.artist);

  const tbody = h("tbody");
  let lastDisc = null;
  tracks.forEach((t, i) => {
    if (multiDisc && (t.disc_no || 1) !== lastDisc) {
      lastDisc = t.disc_no || 1;
      tbody.append(h("tr", { class: "disc-row" }, h("td", { colspan: 4 }, `Disc ${lastDisc}`)));
    }
    tbody.append(h("tr", { "data-track": t.id, tabindex: 0, onclick: () => playAlbum(album.id, i),
      onkeydown: (e) => { if (e.key === "Enter") playAlbum(album.id, i); } },
    h("td", { class: "num" }, t.track_no ?? i + 1),
    h("td", {}, h("div", { class: "title" }, t.title), variousArtists ? h("div", { class: "sub" }, t.artist) : null),
    h("td", { class: "row-actions" },
      h("button", { class: "icon-btn sm", title: "Play next", onclick: (e) => { e.stopPropagation(); playNext({ track_ids: [t.id] }); } }, icon("next-up")),
      h("button", { class: "icon-btn sm", title: "Add to queue", onclick: (e) => { e.stopPropagation(); addToQueue({ track_ids: [t.id] }); } }, icon("plus"))),
    h("td", { class: "dur" }, fmtTime(t.duration_ms))));
  });

  show(
    h("div", { class: "album-head" },
      art(album.id, album.title),
      h("div", { class: "album-meta" },
        h("div", { class: "kicker" }, "Album"),
        h("h1", {}, album.title),
        h("div", { class: "by" }, h("a", { href: `#/artist/${album.artist_id}` }, album.artist)),
        h("div", { class: "facts" }, [album.year, `${tracks.length} tracks`, fmtLong(totalMs), ...codecs, ...rates].filter(Boolean).join(" · ")),
        h("div", { class: "actions" },
          h("button", { class: "btn primary", onclick: () => playAlbum(album.id) }, icon("play"), "Play"),
          h("button", { class: "btn", onclick: () => playNext({ album_id: album.id }) }, icon("next-up"), "Play next"),
          h("button", { class: "btn", onclick: () => addToQueue({ album_id: album.id }) }, icon("plus"), "Add to queue")),
        online_art
          ? h("div", { class: "small muted", style: { marginTop: "10px" } }, "Cover from the Cover Art Archive. ",
            h("a", { href: "#", style: { color: "var(--accent)" }, onclick: (e) => {
              e.preventDefault();
              if (!window.confirm("Remove this cover? Hearth won't download one for this album again.")) return;
              attempt(() => api(`/albums/${album.id}/art`, { method: "DELETE" }), "Cover removed").then(() => {
                artMissing.add(`album:${album.id}`);
                for (const img of document.querySelectorAll(`.art[data-art="album:${album.id}"] img`)) img.remove();
                render();
              });
            } }, "Wrong cover? Remove"))
          : null)),
    h("table", { class: "tracks" }, tbody),
  );
  markPlayingTracks();
}
function markPlayingTracks() {
  const z = currentZone();
  const playingId = z?.now_playing?.track_id;
  for (const tr of view().querySelectorAll("tr[data-track]")) tr.classList.toggle("playing", +tr.dataset.track === playingId);
}

// ---------- artists ----------
async function renderArtists(_arg, token) {
  const artists = await api("/artists");
  if (stale(token)) return;
  const list = h("div", { class: "artist-list" });
  let letter = null;
  for (const a of artists) {
    const first = [...a.name.replace(/^the\s+/i, "")][0]?.toUpperCase() || "#";
    const l = /\p{L}/u.test(first) ? first : "#";
    if (l !== letter) { letter = l; list.append(h("div", { class: "letter" }, l)); }
    list.append(h("a", { class: "artist-item", href: `#/artist/${a.id}` },
      artistArt(a.id, a.name),
      h("div", { style: { minWidth: 0 } }, h("div", { class: "ellipsis", style: { fontWeight: 600 } }, a.name),
        h("div", { class: "small muted" }, `${a.album_count} album${a.album_count === 1 ? "" : "s"}`))));
  }
  show(h("div", { class: "view-head" }, h("h1", {}, "Artists"), h("span", { class: "muted" }, `${artists.length}`)),
    artists.length ? list : h("div", { class: "empty" }, "No artists yet."));
}

async function renderArtist(id, token) {
  const albums = await api(`/albums?artist_id=${encodeURIComponent(id)}`);
  if (stale(token)) return;
  if (!albums.length) return show(h("div", { class: "empty" }, h("h2", {}, "Artist not found")));
  const name = albums[0].artist;
  const total = albums.reduce((a, x) => a + x.track_count, 0);
  show(
    h("div", { class: "artist-hero" },
      artistArt(albums[0].artist_id, name),
      h("div", { style: { minWidth: 0 } },
        h("div", { class: "kicker muted small", style: { textTransform: "uppercase", letterSpacing: "1px", fontWeight: 700 } }, "Artist"),
        h("h1", {}, name),
        h("div", { class: "muted" }, `${albums.length} album${albums.length === 1 ? "" : "s"} · ${total} tracks`),
        h("a", { href: "#", class: "small", style: { color: "var(--text-3)" }, onclick: (e) => {
          e.preventDefault();
          if (!window.confirm("Remove this artist picture? Hearth won't download one for this artist again.")) return;
          const aid = albums[0].artist_id;
          attempt(() => api(`/artists/${aid}/image`, { method: "DELETE" }), "Picture removed").then(() => {
            artMissing.add(`artist:${aid}`);
            for (const img of document.querySelectorAll(`.art[data-art="artist:${aid}"] img`)) img.remove();
          });
        } }, "Wrong picture? Remove"),
        h("div", { class: "actions", style: { marginTop: "14px" } },
          h("button", { class: "btn primary", onclick: () => {
            const latest = albums.reduce((best, a) => ((a.year || 0) >= (best.year || 0) ? a : best), albums[0]);
            queue({ album_id: latest.id, mode: "replace" });
          } }, icon("play"), "Play latest album"),
        ))),
    h("div", { class: "section-title" }, "Albums"),
    h("div", { class: "grid" }, albums.map(albumCard)),
  );
}

// ---------- search ----------
async function renderSearch(q, token) {
  const input = $("#search");
  if (q && input.value !== q) input.value = q;
  if (!q) {
    input.focus();
    return show(h("div", { class: "empty" }, h("h2", {}, "Search your library"), "Type to find artists, albums and tracks."));
  }
  const res = await api(`/search?q=${encodeURIComponent(q)}&limit=50`);
  if (stale(token)) return;
  const nodes = [h("div", { class: "view-head" }, h("h1", {}, `“${q}”`))];
  if (!res.artists.length && !res.albums.length && !res.tracks.length) {
    nodes.push(h("div", { class: "empty" }, "No matches."));
  }
  if (res.artists.length) {
    nodes.push(h("div", { class: "section-title" }, "Artists"),
      h("div", { class: "artist-list" }, res.artists.map((a) => h("a", { class: "artist-item", href: `#/artist/${a.id}` }, artistArt(a.id, a.name),
        h("div", { style: { minWidth: 0 } }, h("div", { class: "ellipsis", style: { fontWeight: 600 } }, a.name), h("div", { class: "small muted" }, `${a.album_count} albums`))))));
  }
  if (res.albums.length) nodes.push(h("div", { class: "section-title" }, "Albums"), h("div", { class: "grid" }, res.albums.map(albumCard)));
  if (res.tracks.length) {
    const ids = res.tracks.map((t) => t.id);
    nodes.push(h("div", { class: "section-title" }, "Tracks"), h("table", { class: "tracks" }, h("tbody", {}, res.tracks.map((t, i) =>
      h("tr", { "data-track": t.id, onclick: () => queue({ track_ids: ids, mode: "replace", start: i }) },
        h("td", { class: "num" }, art(t.album_id, t.album)),
        h("td", {}, h("div", { class: "title" }, t.title), h("div", { class: "sub" }, `${t.artist} · ${t.album}`)),
        h("td", { class: "row-actions" },
          h("button", { class: "icon-btn sm", title: "Play next", onclick: (e) => { e.stopPropagation(); playNext({ track_ids: [t.id] }); } }, icon("next-up")),
          h("button", { class: "icon-btn sm", title: "Add to queue", onclick: (e) => { e.stopPropagation(); addToQueue({ track_ids: [t.id] }); } }, icon("plus"))),
        h("td", { class: "dur" }, fmtTime(t.duration_ms)))))));
  }
  show(...nodes);
  for (const a of view().querySelectorAll(".tracks .num .art")) Object.assign(a.style, { width: "36px" });
}

// ---------- queue ----------
function renderQueue() {
  const z = currentZone();
  if (!z) return show(h("div", { class: "empty" }, h("h2", {}, "No zones"), "Start an endpoint or check your outputs."));
  const head = h("div", { class: "view-head" },
    h("h1", {}, "Queue"), h("span", { class: "muted" }, z.name), h("span", { class: "spacer" }),
    z.queue.length ? h("button", { class: "btn ghost small", onclick: () => attempt(() => api(`/zones/${z.id}/queue`, { method: "DELETE" })) }, "Clear") : null);
  if (!z.queue.length) return show(head, h("div", { class: "empty" }, h("h2", {}, "The queue is empty"), "Pick an album to start playing."));
  const remaining = z.queue.slice((z.index ?? 0) + 1).reduce((a, q) => a + q.duration_ms, 0);
  const list = h("ol", { class: "queue-list" });
  z.queue.forEach((q, i) => {
    const cls = i === z.index ? "current" : z.index != null && i < z.index ? "played" : "";
    list.append(h("li", { class: cls, tabindex: 0, onclick: () => control("jump", { index: i }),
      onkeydown: (e) => { if (e.key === "Enter") control("jump", { index: i }); } },
    art(q.album_id, q.album),
    h("div", { class: "qbody" }, h("div", { class: "qt ellipsis" }, q.title), h("div", { class: "qs ellipsis" }, `${q.artist} · ${q.album}`)),
    h("span", { class: "qd" }, fmtTime(q.duration_ms)),
    h("button", { class: "icon-btn sm", title: "Remove", onclick: (e) => { e.stopPropagation(); attempt(() => api(`/zones/${z.id}/queue/${i}`, { method: "DELETE" })); } }, icon("x"))));
  });
  const scrollTop = view().scrollTop;
  show(head, h("div", { class: "muted small", style: { margin: "-10px 0 14px" } }, `${z.queue.length} tracks · ${fmtLong(remaining)} remaining`), list);
  view().scrollTop = scrollTop;
}

// ---------- zones ----------
function renderZones() {
  const zones = sortedZones();
  if (!zones.length) return show(h("div", { class: "empty" }, h("h2", {}, "No zones"), "No outputs were found. Check your sound cards or start a hearth-endpoint."));
  const cards = zones.map((z) => {
    const np = z.now_playing;
    return h("div", { class: `zone-card${z.id === S.zoneId ? " selected" : ""}` },
      h("header", {},
        h("h3", { title: z.custom_name ? `Custom name (default: ${z.default_name})` : "" }, z.name),
        h("span", { class: `badge${z.state === "playing" ? " playing" : ""}` }, z.state),
        h("button", { class: "icon-btn sm", title: "Rename zone", onclick: (e) => renamePicker(e.currentTarget, z) }, icon("pencil"))),
      h("div", { class: "zone-np" },
        np ? art(np.album_id, np.album) : h("div", { class: "art" }),
        h("div", { style: { minWidth: 0 } },
          h("div", { class: "ellipsis", style: { fontWeight: 500 } }, np ? np.title : "Nothing queued"),
          h("div", { class: "small muted ellipsis" }, np ? `${np.artist} · ${np.album}` : `${z.queue.length} in queue`))),
      h("div", { class: "zone-outputs" }, z.outputs.map((o) => outputRow(o, z))),
      z.in_sync === false
        ? h("div", { class: "small", style: { color: "var(--accent-2)" } },
          "Not in sync: this group mixes devices that keep time separately (for example Sonos and a sound card), so they can drift by a second or more.")
        : null,
      h("div", { class: "zone-actions" },
        z.id === S.zoneId
          ? h("span", { class: "btn small", style: { background: "var(--accent-soft)", color: "var(--accent)", cursor: "default" } }, "Selected")
          : h("button", { class: "btn small", onclick: () => selectZone(z.id) }, "Select"),
        h("button", { class: "btn ghost small", disabled: zones.length < 2, onclick: (e) => groupPicker(e.currentTarget, z) }, icon("link"), "Group"),
        z.outputs.length > 1 ? h("button", { class: "btn ghost small", onclick: () => attempt(() => post(`/zones/${z.id}/ungroup`), "Ungrouped") }, icon("unlink"), "Ungroup") : null,
        z.queue.length && zones.length > 1 ? h("button", { class: "btn ghost small", onclick: (e) => transferPicker(e.currentTarget, z) }, icon("move"), "Transfer") : null));
  });
  // Re-rendering while a slider is being dragged would drop the drag; skip until released.
  if (view().querySelector('input[type="range"]:active')) return;
  show(h("div", { class: "view-head" }, h("h1", {}, "Zones"), h("span", { class: "muted" }, `${zones.length}`)), h("div", { class: "zones" }, cards), hiddenNote());
}

function hiddenNote() {
  const n = S.outputs.filter((o) => !o.enabled).length;
  if (!n) return null;
  return h("div", { class: "hidden-note" }, `${n} hidden device${n === 1 ? "" : "s"} · `, h("a", { href: "#/settings" }, "Manage"));
}

// ---------- settings ----------
const DEVICE_GROUPS = [
  ["upnp", "Network players", "UPnP / DLNA renderers and Sonos speakers found on your network."],
  ["endpoint", "Hearth endpoints", "Machines running hearth-endpoint. These stay sample-synced with each other."],
  ["local", "Sound cards", "Outputs of this server. hw: devices bypass the system mixer for bit-perfect playback."],
  ["null", "Virtual outputs", "Silent test outputs."],
];

function renderSettings() {
  if (route().name !== "settings") return;
  const outs = S.outputs;
  const groups = DEVICE_GROUPS.map(([kind, title, help]) => {
    const list = outs.filter((o) => o.kind === kind).sort((a, b) => a.name.localeCompare(b.name));
    if (!list.length) return null;
    return h("div", { class: "settings-group" },
      h("div", { class: "section-title", style: { marginTop: 0 } }, title),
      h("p", { class: "muted small", style: { margin: "-6px 0 10px" } }, help),
      h("div", { class: "device-list" }, list.map(deviceRow)));
  });
  const shown = outs.filter((o) => o.enabled).length;
  const themesBox = h("div", { class: "settings-group", id: "themes" });
  loadThemes(themesBox);
  const pairsBox = outs.some((o) => o.kind === "upnp") ? h("div", { class: "settings-group", id: "sonos-pairs" }) : null;
  if (pairsBox) loadHousehold(pairsBox);
  show(
    h("div", { class: "view-head" }, h("h1", {}, "Settings")),
    themesBox,
    h("div", { class: "view-head", style: { marginTop: "8px" } }, h("h2", { style: { margin: 0, fontSize: "20px" } }, "Audio devices"),
      h("span", { class: "muted" }, `${shown} shown · ${outs.length - shown} hidden`)),
    h("p", { class: "muted", style: { marginTop: "-8px", maxWidth: "640px" } },
      "Hidden devices don't appear as zones anywhere and Hearth leaves them alone: sound cards aren't opened and network speakers get no commands. The choice is saved on the server, so it applies to every client."),
    outs.length ? groups : h("div", { class: "empty" }, "No devices found yet."),
    pairsBox,
  );
}

// ---------- themes ----------
const THEME_KEY = "hearth.theme";
const DERIVED = {
  "bg-sunk": (c) => c.bg,
  "bg-hover": (c) => `color-mix(in srgb, ${c.text} 9%, ${c.bg})`,
  line: (c) => `color-mix(in srgb, ${c.text} 16%, ${c.bg})`,
  "text-2": (c) => `color-mix(in srgb, ${c.text} 72%, ${c.bg})`,
  "text-3": (c) => `color-mix(in srgb, ${c.text} 50%, ${c.bg})`,
  "accent-2": (c) => c.accent,
  "accent-ink": (c) => c.bg,
  "accent-soft": (c) => `color-mix(in srgb, ${c.accent} 15%, transparent)`,
};
const ALL_TOKENS = ["bg", "bg-raised", "bg-sunk", "bg-hover", "line", "text", "text-2", "text-3", "accent", "accent-2", "accent-ink", "accent-soft", "danger", "ok", "shadow"];

function themeVars(theme) {
  const c = { ...theme.colors };
  for (const [k, f] of Object.entries(DERIVED)) if (!c[k]) c[k] = f(c);
  if (!c.shadow) c.shadow = theme.variant === "light" ? "0 10px 30px rgba(60,40,20,.15)" : "0 10px 30px rgba(0,0,0,.45)";
  return c;
}

function applyTheme(theme) {
  const r = document.documentElement;
  for (const k of ALL_TOKENS) r.style.removeProperty(`--${k}`);
  if (!theme) {
    delete r.dataset.theme;
    r.style.colorScheme = "";
    try { localStorage.removeItem(THEME_KEY); } catch { /* ignore */ }
  } else {
    const vars = themeVars(theme);
    for (const [k, v] of Object.entries(vars)) r.style.setProperty(`--${k}`, v);
    r.dataset.theme = theme.variant;
    r.style.colorScheme = theme.variant;
    store.set(THEME_KEY, JSON.stringify({ id: theme.id, variant: theme.variant, vars }));
  }
  const meta = document.querySelector('meta[name="theme-color"]');
  if (meta) meta.content = getComputedStyle(r).getPropertyValue("--bg-raised").trim() || "#16130f";
}

function currentThemeId() {
  try { return JSON.parse(localStorage.getItem(THEME_KEY) || "null")?.id || null; } catch { return null; }
}

function themeCard(theme, active, onPick) {
  const c = theme ? themeVars(theme) : null;
  const col = (k, fallback) => (c ? c[k] : fallback);
  const preview = h("div", { class: "preview", style: { background: col("bg", "linear-gradient(90deg,#16130f 50%,#faf6f0 50%)") } },
    h("div", { class: "side", style: { background: col("bg-sunk", "transparent") } },
      h("i", { style: { background: col("accent", "#e8743b"), width: "70%" } }),
      h("i", { style: { background: col("text-3", "#85796b"), width: "85%" } }),
      h("i", { style: { background: col("text-3", "#998a79"), width: "60%" } })),
    h("div", { class: "main" },
      h("b", { style: { background: col("text", "#f1e9de"), width: "70%" } }),
      h("b", { style: { background: col("text-2", "#b6a999"), width: "45%" } }),
      h("span", { class: "pill", style: { background: col("accent", "#e8743b") } })));
  return h("button", { class: `theme-card${active ? " active" : ""}`, title: theme?.author ? `by ${theme.author}` : "", onclick: onPick },
    preview,
    h("div", { class: "meta" }, h("span", {}, theme ? theme.name : "System (Hearth)"), active ? icon("check") : null));
}

async function loadThemes(box) {
  let themes = [];
  try { themes = await api("/themes"); } catch { /* offline: only system theme */ }
  const active = currentThemeId();
  // Keep the stored copy in sync if the theme file was edited on the server.
  const live = themes.find((t) => t.id === active);
  if (live) applyTheme(live);
  const pick = (t) => { applyTheme(t); loadThemes(box); toast(t ? `Theme: ${t.name}` : "Theme: System (Hearth)"); };
  box.replaceChildren(
    h("div", { class: "section-title", style: { marginTop: 0 } }, "Appearance"),
    h("p", { class: "muted small", style: { margin: "-6px 0 12px" } },
      "Themes are files in the server's themes folder. Add your own .toml file there and it appears here (format in themes/README.md). The choice is remembered per browser."),
    h("div", { class: "theme-grid" },
      themeCard(null, !active || !live, () => pick(null)),
      themes.map((t) => themeCard(t, t.id === active, () => pick(t)))));
}

// ---------- Sonos stereo pairs ----------
async function loadHousehold(box) {
  let hh;
  try {
    hh = await api("/sonos/household");
  } catch {
    box.remove(); // no Sonos (or discovery disabled)
    return;
  }
  const byUuid = new Map(hh.players.map((p) => [p.uuid, p]));
  const pairedUuids = new Set(hh.pairs.flatMap((p) => [p.left, p.right]));
  const eligible = hh.players.filter((p) => p.visible && p.output_id && !pairedUuids.has(p.uuid));
  const models = new Map();
  for (const p of eligible) models.set(p.model, (models.get(p.model) || 0) + 1);
  const canPair = [...models.values()].some((n) => n >= 2);

  const rows = hh.pairs.map((pr) => {
    const l = byUuid.get(pr.left), r = byUuid.get(pr.right);
    return h("div", { class: "device-row" },
      icon("speaker"),
      h("div", { class: "dbody" },
        h("div", { class: "dname ellipsis" }, pr.name),
        h("div", { class: "dmeta ellipsis" }, `Left: ${l?.name || pr.left} · Right: ${r ? (r.visible ? r.name : "paired speaker") : pr.right}${l?.model ? " · " + l.model : ""}`)),
      pr.output_id
        ? h("button", { class: "btn ghost small", onclick: () => {
          if (!window.confirm(`Separate the stereo pair “${pr.name}” into two speakers?`)) return;
          attempt(() => post("/sonos/separate", { output: pr.output_id }), "Separating… the second speaker reappears in a few seconds")
            .then(() => setTimeout(() => loadHousehold(box), 2500));
        } }, icon("unlink"), "Separate")
        : null);
  });

  box.replaceChildren(
    h("div", { class: "section-title", style: { marginTop: 0 } }, "Sonos stereo pairs"),
    h("p", { class: "muted small", style: { margin: "-6px 0 10px" } },
      "Two identical Sonos speakers can be bonded into one stereo room: one plays the left channel, the other the right. Sonos does the channel split and keeps both in sync."),
    rows.length ? h("div", { class: "device-list", style: { marginBottom: "10px" } }, rows) : null,
    h("button", {
      class: "btn small", disabled: !canPair,
      title: canPair ? "" : "Needs two unpaired speakers of the same model",
      onclick: (e) => pairPicker(e.currentTarget, eligible, () => setTimeout(() => loadHousehold(box), 2500)),
    }, icon("link"), "Create stereo pair"),
    !canPair ? h("span", { class: "muted small", style: { marginLeft: "10px" } }, "Needs two unpaired speakers of the same model.") : null,
  );
}

function pairPicker(anchor, eligible, done) {
  popover(anchor, (pop) => {
    const opts = (sel) => eligible.map((p) => h("option", { value: p.output_id, selected: sel === p.output_id }, `${p.name}${p.model ? " (" + p.model + ")" : ""}`));
    const left = h("select", { class: "select", "aria-label": "Left speaker", style: { width: "100%" } }, opts(eligible[0]?.output_id));
    const right = h("select", { class: "select", "aria-label": "Right speaker", style: { width: "100%" } }, opts(eligible[1]?.output_id));
    const err = h("div", { class: "small", style: { color: "var(--danger)", minHeight: "16px", padding: "0 10px" } });
    const check = () => {
      const l = eligible.find((p) => p.output_id === left.value), r = eligible.find((p) => p.output_id === right.value);
      err.textContent = left.value === right.value ? "Pick two different speakers." : l?.model !== r?.model ? "Sonos only pairs identical models." : "";
      go.disabled = !!err.textContent;
    };
    const go = h("button", {
      class: "btn primary small",
      onclick: async () => {
        closePopover();
        await attempt(() => post("/sonos/pair", { left: left.value, right: right.value }), "Pairing… the right speaker's zone disappears in a few seconds");
        done();
      },
    }, "Create pair");
    left.addEventListener("change", check);
    right.addEventListener("change", check);
    pop.append(
      h("div", { class: "ph" }, "Create stereo pair"),
      h("label", { class: "pi", style: { flexDirection: "column", alignItems: "stretch", cursor: "default" } }, h("span", { class: "small muted" }, "Left channel"), left),
      h("label", { class: "pi", style: { flexDirection: "column", alignItems: "stretch", cursor: "default" } }, h("span", { class: "small muted" }, "Right channel"), right),
      err,
      h("div", { class: "pfoot" }, h("button", { class: "btn ghost small", onclick: closePopover }, "Cancel"), go));
    check();
  });
}

function deviceRow(o) {
  const input = h("input", { type: "checkbox", checked: o.enabled, "aria-label": `Show ${o.name}` });
  input.addEventListener("change", async () => {
    input.disabled = true;
    const enabled = input.checked;
    const res = await attempt(() => post(`/outputs/${encodeURIComponent(o.id)}/enabled`, { enabled }), `${o.name} ${enabled ? "shown" : "hidden"}`);
    if (!res) input.checked = !enabled; // failed: revert
    input.disabled = false;
    await loadOutputs();
  });
  const zone = o.zone_id && S.zones.get(o.zone_id);
  const meta = [o.model, zone && zone.outputs.length > 1 ? `grouped in ${zone.name}` : null, !o.enabled ? "hidden" : null].filter(Boolean).join(" · ");
  return h("div", { class: `device-row${o.enabled ? "" : " off"}` },
    icon("speaker"),
    h("div", { class: "dbody" }, h("div", { class: "dname ellipsis" }, o.name), h("div", { class: "dmeta ellipsis", title: o.id }, meta || o.id)),
    h("label", { class: "switch" }, input, h("span", { class: "track" })));
}

// ---------- global wiring ----------
async function rescan() {
  await attempt(() => post("/library/scan"), "Scanning library…");
  S.scanning = true;
  renderStats();
}

function wire() {
  $("#rescan").addEventListener("click", rescan);
  const search = $("#search");
  let t;
  search.addEventListener("input", () => {
    clearTimeout(t);
    t = setTimeout(() => {
      const q = search.value.trim();
      const target = q ? `#/search/${encodeURIComponent(q)}` : "#/search";
      if (location.hash !== target) history.replaceState(null, "", target), render();
    }, 220);
  });
  search.addEventListener("focus", () => { if (route().name !== "search" && search.value.trim()) location.hash = `#/search/${encodeURIComponent(search.value.trim())}`; });
  addEventListener("hashchange", () => { closePopover(); render(); view().scrollTop = 0; });
  document.addEventListener("keydown", (e) => {
    const typing = e.target.closest?.("input, select, textarea");
    if (typing || e.ctrlKey || e.metaKey || e.altKey) return;
    if (e.key === " ") { e.preventDefault(); control("play_pause"); }
    else if (e.key === "ArrowRight" && e.shiftKey) control("next");
    else if (e.key === "ArrowLeft" && e.shiftKey) control("previous");
    else if (e.key === "/") { e.preventDefault(); search.focus(); }
  });
  // Media keys / lock-screen controls where supported.
  if ("mediaSession" in navigator) {
    const ms = navigator.mediaSession;
    try {
      ms.setActionHandler("play", () => control("play"));
      ms.setActionHandler("pause", () => control("pause"));
      ms.setActionHandler("nexttrack", () => control("next"));
      ms.setActionHandler("previoustrack", () => control("previous"));
    } catch { /* unsupported action */ }
  }
}

buildPlayer();
wire();
renderPlayer();
render();
connect();
