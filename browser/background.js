// The extension's background: linking with Hearth, the zone list, the right-click menu, and one
// session at a time ("this tab plays in that zone"). The connection itself lives in the hub:
// the offscreen document on Chromium (a service worker can't hold the tab's stream), this page
// on Firefox.
"use strict";

const ext = globalThis.browser ?? globalThis.chrome;
const action = ext.action ?? ext.browserAction;
const CHROMIUM = !!globalThis.chrome?.offscreen;
const BROWSER = CHROMIUM ? chromiumName() : "Firefox";
const GRACE_MS = 15000; // after Hearth stops taking the sound: how long the tab stays muted
const session_store = ext.storage.session ?? null;

function chromiumName() {
  const brands = (navigator.userAgentData?.brands || []).map((b) => b.brand);
  return ["Microsoft Edge", "Brave", "Opera", "Vivaldi", "Google Chrome"].find((b) => brands.includes(b))?.replace(/^(Microsoft|Google) /, "") || "Chromium";
}

function osName() {
  const p = (navigator.userAgentData?.platform || navigator.platform || "").toLowerCase();
  return p.includes("win") ? "Windows" : p.includes("mac") ? "macOS" : p.includes("cros") ? "ChromeOS" : p.includes("linux") ? "Linux" : "";
}

// ---------- settings ----------

async function settings() {
  const s = await ext.storage.local.get(["server", "token", "user", "name", "id", "lastZone", "open"]);
  if (!s.id) {
    s.id = `browser-${[...crypto.getRandomValues(new Uint8Array(6))].map((b) => b.toString(16).padStart(2, "0")).join("")}`;
    await ext.storage.local.set({ id: s.id });
  }
  if (!s.name) s.name = osName() ? `${BROWSER} on ${osName()}` : BROWSER;
  return s;
}

const linked = (s) => !!s.server && (!!s.token || !!s.open);
const inputId = (s) => `ep:${s.id}`;
const version = () => ext.runtime.getManifest().version_name || ext.runtime.getManifest().version;

class HearthError extends Error {}

async function api(path, opts = {}) {
  const s = await settings();
  if (!s.server) throw new HearthError("Set Hearth's address in the extension's settings first.");
  const headers = { "Content-Type": "application/json" };
  if (s.token) headers.Authorization = `Bearer ${s.token}`;
  let res;
  try {
    res = await fetch(new URL(path, s.server), { ...opts, headers: { ...headers, ...(opts.headers || {}) } });
  } catch (e) {
    throw new HearthError(`Can't reach Hearth at ${s.server}.`);
  }
  if (res.status === 401) throw new HearthError("Hearth doesn't know this browser (any more): link it again in the extension's settings.");
  const text = await res.text();
  let body = null;
  try { body = text ? JSON.parse(text) : null; } catch (_) { body = null; }
  if (!res.ok) {
    const err = new HearthError(body?.error || `Hearth answered ${res.status}`);
    err.status = res.status;
    throw err;
  }
  return body;
}

// ---------- session ----------

let session = null; // {zone, zoneName, tabId, frameId, method, state, capturing, pagePaused}
let lastError = null;
let graceTimer = 0;
let metaTimer = 0;
let lastMeta = "";

async function loadSession() {
  if (session || !session_store) return session;
  session = (await session_store.get("session")).session || null;
  return session;
}

async function saveSession() {
  if (session_store) await session_store.set({ session });
  await updateBadge();
  refreshMenus();
}

// The tab that plays in Hearth: its toolbar button pauses and goes on (a click on the tab's own
// icon can't be seen by an extension) instead of opening the popup, which the right-click menu
// still opens ("Hearth controls…"); the page shows a flame for its icon.
async function updateBadge() {
  try {
    await action.setBadgeText({ text: "" });
    if (session) {
      const live = session.state === "live" && !session.pagePaused;
      await action.setBadgeBackgroundColor({ color: live ? "#e8743b" : "#8a7a6c" });
      await action.setBadgeText({ text: session.pagePaused ? "II" : session.state === "live" ? "▶" : "…", tabId: session.tabId });
      await action.setPopup({ tabId: session.tabId, popup: "" });
      await action.setTitle({ tabId: session.tabId, title: session.pagePaused ? `Paused — plays in Hearth: ${session.zoneName}. Click to go on.` : `Plays in Hearth: ${session.zoneName}. Click to pause.` });
    }
  } catch (_) { /* the tab is gone */ }
}

async function resetTabUi(tabId) {
  try {
    await action.setPopup({ tabId, popup: "popup.html" });
    await action.setTitle({ tabId, title: "Play in Hearth" });
  } catch (_) { /* the tab is gone */ }
}

/** The frame whose media plays in Hearth. */
const mediaFrame = () => (session.method === "element" ? session.frameId : bestFrame(session.tabId));

/** Pauses the tab's video, or lets it go on. */
async function togglePause() {
  await loadSession();
  if (!session) return { error: "Nothing plays in Hearth." };
  const r = await ext.tabs.sendMessage(session.tabId, { type: "toggle-pause" }, { frameId: mediaFrame() }).catch(() => null);
  if (!r || r.error) return { error: r?.error || "The page didn't answer." };
  await setPagePaused(r.paused);
  return r;
}

async function setPagePaused(paused) {
  if (!session || !!session.pagePaused === !!paused) return;
  session.pagePaused = !!paused;
  await saveSession();
  tellTab({ type: "live", zone: session.zoneName, paused: session.pagePaused });
}

action.onClicked.addListener(async (tab) => {
  await loadSession();
  if (session?.tabId === tab.id) await togglePause();
  else await resetTabUi(tab.id); // left over from an earlier session: the popup again
});

// The hub: offscreen document (Chromium) or right here (Firefox).
let localHub = null;

async function ensureOffscreen() {
  const has = chrome.offscreen.hasDocument ? await chrome.offscreen.hasDocument() : (await chrome.runtime.getContexts({ contextTypes: ["OFFSCREEN_DOCUMENT"] })).length > 0;
  if (!has) {
    await chrome.offscreen.createDocument({ url: "offscreen.html", reasons: ["USER_MEDIA"], justification: "Sends the tab's sound to a Hearth zone." });
  }
}

async function hub(type, payload = {}) {
  if (CHROMIUM) {
    await ensureOffscreen();
    const r = await chrome.runtime.sendMessage({ target: "offscreen", type, ...payload });
    if (r?.error) throw new HearthError(r.error);
    return r;
  }
  if (!localHub) {
    localHub = new HearthHub((e) => onHubEvent(e));
    ext.runtime.onConnect.addListener((port) => {
      if (port.name !== "hearth-frames") return;
      localHub.acceptPort(port);
      port.onDisconnect.addListener(() => onHubEvent({ event: "source-ended", port: true }));
    });
  }
  switch (type) {
    case "connect": return { server: await localHub.connect(payload.conn) };
    case "meta": localHub.meta(payload.meta); return { ok: true };
    case "close": localHub.close(); return { ok: true };
    default: throw new HearthError(`${type} isn't available in this browser`);
  }
}

async function closeHub() {
  if (CHROMIUM) {
    try { await chrome.runtime.sendMessage({ target: "offscreen", type: "close" }); } catch (_) { /* not open */ }
    try { await chrome.offscreen.closeDocument(); } catch (_) { /* not open */ }
  } else if (localHub) {
    localHub.close();
  }
}

const REFUSALS = {
  "no-media": "There's no video or audio on this page to send. Start it playing first.",
  drm: "This video is protected (DRM): the browser hands out only silence, so it can't play in Hearth.",
  "cross-origin": CHROMIUM
    ? "This page doesn't let its player be tapped. Use the Hearth button in the toolbar instead (it sends the whole tab)."
    : "This page doesn't let its player be tapped, and Firefox can't send a whole tab.",
};

async function start(zone, tabId, method, frameId = 0) {
  await stop({ stopZone: false, quiet: true });
  lastError = null;
  const s = await settings();
  if (!linked(s)) throw new HearthError("Link this browser with Hearth first (the extension's settings).");
  let streamId = null;
  if (method === "tab") streamId = await chrome.tabCapture.getMediaStreamId({ targetTabId: tabId }); // first: it needs the click
  const zones = await api("/api/zones");
  const z = zones.find((x) => x.id === zone);
  if (!z) throw new HearthError("That zone is gone.");
  session = { zone, zoneName: z.name, tabId, frameId, method, state: "connecting", capturing: false };
  await ext.storage.local.set({ lastZone: zone });
  await saveSession();
  try {
    await hub("connect", { conn: { server: s.server, token: s.token || null, id: s.id, name: s.name, version: version() } });
    if (streamId) await hub("tab", { streamId });
    // The input appears a moment after the connection says hello.
    for (let i = 0; ; i++) {
      try {
        await api(`/api/zones/${encodeURIComponent(zone)}/input`, { method: "POST", body: JSON.stringify({ id: inputId(s) }) });
        break;
      } catch (e) {
        if (e.status !== 404 || i >= 10) throw e;
        await new Promise((r) => setTimeout(r, 200));
      }
    }
    if (session && session.state === "connecting") session.state = "waiting";
    await saveSession();
    tellTab({ type: "live", zone: z.name });
    startMeta();
  } catch (e) {
    await fail(e);
    throw e;
  }
  return { ok: true };
}

async function fail(e) {
  lastError = String(e.message || e);
  await stop({ stopZone: true, quiet: true });
}

function tellTab(msg, frameId) {
  if (!session) return;
  const opts = frameId === undefined ? undefined : { frameId };
  ext.tabs.sendMessage(session.tabId, msg, opts).catch(() => {});
}

async function stop({ stopZone = true, quiet = false } = {}) {
  await loadSession();
  clearTimeout(graceTimer);
  clearInterval(metaTimer);
  lastMeta = "";
  const was = session;
  if (!was) {
    if (!quiet) await closeHub();
    return;
  }
  if (stopZone) await leaveZone(was.zone);
  tellTab({ type: "release" });
  tellTab({ type: "live", zone: null });
  session = null;
  await saveSession();
  await resetTabUi(was.tabId);
  await closeHub();
}

/** Takes the tab out of a zone's queue and stops the zone: nothing else starts by itself. The
 * queue stays, at what the tab interrupted, for Play. */
async function leaveZone(zone) {
  try {
    const s = await settings();
    const path = `/api/zones/${encodeURIComponent(zone)}`;
    const z = await api(path);
    const item = z?.index != null ? z.queue?.[z.index] : null;
    if (z?.input === inputId(s) && item?.uid) {
      // stopped first: taking out the entry that plays would start the next one
      await api(`${path}/control`, { method: "POST", body: JSON.stringify({ action: "stop" }) });
      await api(`${path}/queue/item/${item.uid}`, { method: "DELETE" });
    }
  } catch (_) { /* Hearth unreachable: closing the connection ends it too */ }
}

/** The playing tab goes to another zone, without starting over: the old one stops. */
async function moveTo(zone) {
  await loadSession();
  if (!session || session.zone === zone) return;
  const s = await settings();
  const z = (await api("/api/zones")).find((x) => x.id === zone);
  if (!z) throw new HearthError("That zone is gone.");
  await api(`/api/zones/${encodeURIComponent(zone)}/input`, { method: "POST", body: JSON.stringify({ id: inputId(s) }) });
  const old = session.zone;
  session.zone = zone;
  session.zoneName = z.name;
  await ext.storage.local.set({ lastZone: zone });
  await saveSession();
  await leaveZone(old);
  tellTab({ type: "live", zone: z.name, paused: !!session.pagePaused });
}

async function onHubEvent(e) {
  await loadSession();
  if (!session) return;
  switch (e.event) {
    case "capture-start":
      clearTimeout(graceTimer);
      session.state = "live";
      if (session.method === "element" && !session.capturing) {
        session.capturing = true;
        const r = await ext.tabs.sendMessage(session.tabId, { type: "capture-element", want: { rate: e.rate, channels: e.channels } }, { frameId: session.frameId }).catch((err) => ({ error: String(err.message || err) }));
        if (!r?.ok) {
          await fail(new HearthError(REFUSALS[r?.error] || r?.error || "The page didn't answer; reload it and try again."));
          return;
        }
        session.tap = r.tap || null; // "worklet", or "script-processor" where a page refuses worklets
      }
      await saveSession();
      break;
    case "capture-stop":
      // Hearth paused or played something else: give the tab its sound back unless it comes back.
      session.state = "paused";
      await saveSession();
      clearTimeout(graceTimer);
      graceTimer = setTimeout(() => stop({ stopZone: false }), GRACE_MS);
      break;
    case "closed":
      lastError = "Hearth closed the connection.";
      await stop({ stopZone: false });
      break;
    case "source-ended":
      await stop({ stopZone: true });
      break;
    case "level":
      session.level = e.peak;
      session.dropped = e.dropped;
      if (session_store) await session_store.set({ session });
      break;
  }
}

// What plays in the tab, for Now Playing in Hearth (sent when it changes).
function startMeta() {
  clearInterval(metaTimer);
  const tick = async () => {
    if (!session) return clearInterval(metaTimer);
    const frameId = session.method === "element" ? session.frameId : bestFrame(session.tabId);
    const m = await ext.tabs.sendMessage(session.tabId, { type: "get-meta" }, { frameId }).catch(() => null);
    if (!m) return;
    if (!m.title) {
      const t = await ext.tabs.get(session.tabId).catch(() => null);
      m.title = t?.title || "";
    }
    // positions move all the time: compare without them
    const key = JSON.stringify({ ...m, position_ms: 0 });
    if (key === lastMeta) return;
    lastMeta = key;
    await hub("meta", { meta: m }).catch(() => {});
  };
  tick();
  metaTimer = setInterval(tick, 3000);
}

// ---------- media seen in tabs (for the popup) ----------

const tabMedia = new Map(); // tabId → Map(frameId → {has, playing, refusal, title})

function bestFrame(tabId) {
  const frames = tabMedia.get(tabId);
  if (!frames) return 0;
  let best = null;
  for (const [f, m] of frames) {
    if (!m.has) continue;
    if (!best || (m.playing && !best[1].playing)) best = [f, m];
  }
  return best ? best[0] : 0;
}

function mediaOf(tabId) {
  const frames = tabMedia.get(tabId);
  return frames?.get(bestFrame(tabId)) || null;
}

// a new page in the tab: what the old one reported is gone
ext.tabs.onUpdated.addListener(async (tabId, change) => {
  if (change.status === "loading" && change.url) tabMedia.delete(tabId);
  if (change.status === "complete") {
    await loadSession();
    if (session?.tabId === tabId) {
      await updateBadge();
      tellTab({ type: "live", zone: session.zoneName, paused: !!session.pagePaused });
    }
  }
});

ext.tabs.onRemoved.addListener(async (tabId) => {
  tabMedia.delete(tabId);
  await loadSession();
  if (session?.tabId === tabId) await stop({ stopZone: true });
});

// ---------- zones ----------

async function zoneList() {
  const s = await settings();
  const zones = await api("/api/zones");
  return zones.map((z) => {
    const np = z.now_playing;
    const mine = z.input === inputId(s);
    const busy = mine ? "this browser" : z.state === "playing" ? (np?.title || "playing") : "";
    const latency = Math.max(0, ...z.outputs.map((o) => o.latency_ms || 0));
    const volume = z.outputs.length ? Math.round(z.outputs.reduce((a, o) => a + o.volume, 0) / z.outputs.length) : null;
    return { id: z.id, name: z.name, busy, latency_ms: latency, volume, outputs: z.outputs.length };
  }).filter((z) => z.outputs > 0);
}

// ---------- right-click menu ----------

let menuBusy = Promise.resolve();
let menuError = null; // why the right-click menu couldn't be built (shown in popup-state)
function refreshMenus() {
  menuBusy = menuBusy.then(buildMenus).then(() => { menuError = null; }, (e) => { menuError = String(e?.message || e); });
  return menuBusy;
}

async function buildMenus() {
  const menus = ext.contextMenus ?? ext.menus;
  if (!menus) return;
  await menus.removeAll();
  // the tab's own menu exists on Firefox only; Chromium gets the toolbar button's menu instead
  const contexts = ["page", "video", "audio", "frame", ...(CHROMIUM ? ["action"] : ["tab", "browser_action"])];
  await loadSession();
  menus.create({ id: "hearth", title: session ? `Hearth: ${session.zoneName}` : "Play in Hearth", contexts });
  const s = await settings();
  if (!linked(s)) {
    menus.create({ id: "options", parentId: "hearth", title: "Link with Hearth…", contexts });
    return;
  }
  if (session) {
    menus.create({ id: "pause", parentId: "hearth", title: session.pagePaused ? "Go on" : "Pause", contexts });
    menus.create({ id: "stop", parentId: "hearth", title: `Stop playing in ${session.zoneName}`, contexts });
    if (action.openPopup) menus.create({ id: "controls", parentId: "hearth", title: "Hearth controls…", contexts });
    menus.create({ id: "sep", parentId: "hearth", type: "separator", contexts });
  }
  let zones = [];
  try { zones = await zoneList(); } catch (_) { /* offline: just the settings */ }
  // the zone the tab plays in is ticked; another one moves it there
  for (const z of zones) menus.create({ id: `zone:${z.id}`, parentId: "hearth", title: z.name, type: "checkbox", checked: session?.zone === z.id, contexts });
  if (!zones.length) menus.create({ id: "options", parentId: "hearth", title: "Hearth isn't reachable — settings…", contexts });
}

(ext.contextMenus ?? ext.menus)?.onClicked.addListener(async (info, tab) => {
  if (info.menuItemId === "options") return ext.runtime.openOptionsPage();
  if (info.menuItemId === "stop") return stop({ stopZone: true });
  if (info.menuItemId === "pause") return togglePause();
  if (info.menuItemId === "controls") return openControls(tab);
  const id = String(info.menuItemId);
  if (!id.startsWith("zone:") || !tab) return;
  const zone = id.slice(5);
  try {
    await loadSession();
    if (session?.tabId === tab.id) await moveTo(zone);
    else if (CHROMIUM) await start(zone, tab.id, "tab");
    else await start(zone, tab.id, "element", info.frameId ?? bestFrame(tab.id));
  } catch (e) {
    lastError = String(e.message || e);
  }
  refreshMenus(); // a ticked or unticked zone shows what's true again
});

/** The popup, from the menu (the playing tab's toolbar button pauses instead). Called right
 * from the click: Firefox opens popups only then. */
function openControls(tab) {
  const tabId = tab?.id;
  if (tabId === undefined) return;
  const p = action.setPopup({ tabId, popup: "popup.html" });
  const open = action.openPopup().catch(() => {});
  Promise.all([p, open]).finally(() => setTimeout(() => updateBadge(), 500));
}

ext.runtime.onInstalled?.addListener(() => refreshMenus());
ext.runtime.onStartup?.addListener(() => refreshMenus());
if (ext.menus?.onShown) ext.menus.onShown.addListener(() => refreshMenus().then(() => ext.menus.refresh()));

// ---------- linking ----------

async function linkStart(server, name) {
  server = normalizeServer(server);
  await ext.storage.local.set({ server, name: name || undefined });
  await ext.storage.local.remove(["token", "user", "open"]);
  const s = await settings();
  let res;
  try {
    res = await fetch(new URL("/api/links", server), { method: "POST", headers: { "Content-Type": "application/json" }, body: JSON.stringify({ app: `Hearth for ${BROWSER}`, name: s.name }) });
  } catch (_) {
    throw new HearthError(`Can't reach Hearth at ${server}.`);
  }
  const body = await res.json().catch(() => ({}));
  if (res.status === 409) {
    // no users on that server: nothing to link
    await ext.storage.local.set({ open: true });
    refreshMenus();
    return { state: "open" };
  }
  if (!res.ok) throw new HearthError(body.error || `Hearth answered ${res.status}`);
  const pending = { id: body.id, poll: body.poll, code: body.code, server };
  await ext.storage.local.set({ pending });
  return { state: "pending", code: body.code };
}

async function linkPoll() {
  const { pending } = await ext.storage.local.get("pending");
  if (!pending) return { state: "none" };
  const url = new URL(`/api/links/${encodeURIComponent(pending.id)}`, pending.server);
  url.searchParams.set("poll", pending.poll);
  const r = await fetch(url).then((x) => x.json()).catch(() => ({ state: "pending" }));
  if (r.state === "approved") {
    await ext.storage.local.set({ token: r.token, user: r.user });
    await ext.storage.local.remove("pending");
    refreshMenus();
  } else if (r.state !== "pending") {
    await ext.storage.local.remove("pending");
  }
  return { state: r.state, code: pending.code, user: r.user };
}

function normalizeServer(v) {
  v = String(v || "").trim();
  if (!v) throw new HearthError("Enter Hearth's address.");
  if (!/^https?:\/\//i.test(v)) v = `http://${v}`;
  const u = new URL(v);
  return `${u.protocol}//${u.host}/`;
}

// ---------- messages ----------

async function handle(m, sender) {
  const tabId = sender.tab?.id;
  switch (m.type) {
    case "media": {
      if (tabId === undefined) return null;
      if (!tabMedia.has(tabId)) tabMedia.set(tabId, new Map());
      tabMedia.get(tabId).set(sender.frameId ?? 0, { has: m.has, playing: m.playing, refusal: m.refusal, title: m.title });
      await loadSession();
      if (session?.tabId === tabId && (sender.frameId ?? 0) === mediaFrame() && m.has) await setPagePaused(!m.playing);
      return null;
    }
    case "zones": {
      const s = await settings();
      if (!linked(s)) return { linked: false };
      await loadSession();
      try {
        return { linked: true, zones: await zoneList(), liveHere: session?.tabId === tabId ? session.zoneName : null };
      } catch (e) {
        return { linked: true, zones: [], error: String(e.message || e) };
      }
    }
    case "page-start":
      try {
        await start(m.zone, tabId, "element", sender.frameId ?? 0);
        return { ok: true };
      } catch (e) {
        return { error: String(e.message || e) };
      }
    case "popup-state": {
      const s = await settings();
      await loadSession();
      const out = { chromium: CHROMIUM, server: s.server || "", name: s.name, user: s.user || null, linked: linked(s), session, error: lastError, media: mediaOf(m.tabId), lastZone: s.lastZone || null, zones: [], menuError };
      if (out.linked) {
        try { out.zones = await zoneList(); } catch (e) { out.zonesError = String(e.message || e); }
        if (!m.quiet) refreshMenus(); // zones may have changed since: the right-click menu follows
      }
      return out;
    }
    case "start":
      try {
        if (CHROMIUM) await start(m.zone, m.tabId, "tab");
        else await start(m.zone, m.tabId, "element", bestFrame(m.tabId));
        return { ok: true };
      } catch (e) {
        lastError = String(e.message || e);
        return { error: lastError };
      }
    case "stop":
      await stop({ stopZone: true });
      return { ok: true };
    case "pause":
      return togglePause();
    case "move":
      try {
        await moveTo(m.zone);
        return { ok: true };
      } catch (e) {
        return { error: String(e.message || e) };
      }
    case "volume":
      try {
        await api(`/api/zones/${encodeURIComponent(m.zone)}/control`, { method: "POST", body: JSON.stringify({ action: "volume", volume: m.volume }) });
        return { ok: true };
      } catch (e) {
        return { error: String(e.message || e) };
      }
    case "options":
      ext.runtime.openOptionsPage();
      return null;
    case "options-state": {
      const s = await settings();
      const { pending } = await ext.storage.local.get("pending");
      return { server: s.server || "", name: s.name, user: s.user || null, linked: linked(s), open: !!s.open, pending: pending ? { code: pending.code } : null, browser: BROWSER };
    }
    case "link":
      try { return await linkStart(m.server, m.name); } catch (e) { return { error: String(e.message || e) }; }
    case "link-poll":
      return linkPoll();
    case "rename":
      await ext.storage.local.set({ name: String(m.name || "").trim().slice(0, 60) || undefined });
      return { ok: true };
    case "unlink":
      await stop({ stopZone: true });
      await ext.storage.local.remove(["token", "user", "open", "pending"]);
      refreshMenus();
      return { ok: true };
    case "hub-event":
      await onHubEvent(m);
      return null;
  }
  return null;
}

ext.runtime.onMessage.addListener((m, sender, reply) => {
  if (!m || typeof m.type !== "string" || m.target === "offscreen") return false;
  handle(m, sender).then(reply, (e) => reply({ error: String(e.message || e) }));
  return true;
});

refreshMenus();
