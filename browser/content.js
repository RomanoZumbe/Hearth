// On every page: the "Play in Hearth" button (in YouTube's control bar, elsewhere a chip on the
// video while the pointer is over it), the capture of a media element (both browsers; Firefox
// has no whole-tab capture), and what plays (title, artist, picture) for Now Playing.
(() => {
  "use strict";
  if (window.__hearthContent) return;
  window.__hearthContent = true;
  const ext = globalThis.browser ?? globalThis.chrome;
  const onYouTube = /(^|\.)youtube\.com$/.test(location.hostname);

  // ---------- media elements ----------

  /** The media to send: a playing one first, then the largest that has something loaded. */
  function pickMedia() {
    const all = [...document.querySelectorAll("video, audio")].filter((m) => m.currentSrc || m.srcObject);
    const area = (m) => (m.tagName === "VIDEO" ? m.clientWidth * m.clientHeight : 1);
    all.sort((a, b) => (b.paused ? 0 : 1) - (a.paused ? 0 : 1) || area(b) - area(a));
    return all[0] || null;
  }

  /** Why this element's sound can't be taken, or null. */
  function refusal(m) {
    if (m.mediaKeys) return "drm";
    const src = m.currentSrc || "";
    if (/^https?:/.test(src) && new URL(src, location.href).origin !== location.origin && !m.crossOrigin) return "cross-origin";
    return null;
  }

  let lastReport = "";
  function report() {
    const m = pickMedia();
    const state = { type: "media", has: !!m, playing: !!m && !m.paused, refusal: m ? refusal(m) : null, title: title() };
    const key = JSON.stringify(state);
    if (key === lastReport) return;
    lastReport = key;
    ext.runtime.sendMessage(state).catch(() => {});
  }
  for (const ev of ["play", "pause", "ended", "emptied", "loadedmetadata"]) document.addEventListener(ev, () => setTimeout(report, 50), true);

  // ---------- capture ----------

  const routed = new WeakMap(); // element → {ctx, source}: Web Audio takes an element only once
  let live = null; // {media, tap, port, timer}
  let captures = 0; // counts starts and releases (a tap that got ready too late is dropped)

  function int16ToB64(a) {
    const b = new Uint8Array(a.buffer, a.byteOffset, a.byteLength);
    let s = "";
    for (let i = 0; i < b.length; i += 0x8000) s += String.fromCharCode.apply(null, b.subarray(i, i + 0x8000));
    return btoa(s);
  }

  async function captureElement(want) {
    release();
    const media = pickMedia();
    if (!media) return { error: "no-media" };
    const why = refusal(media);
    if (why) return { error: why };
    let r = routed.get(media);
    if (!r) {
      const ctx = new AudioContext();
      r = { ctx, source: ctx.createMediaElementSource(media) };
      routed.set(media, r);
    } else {
      r.source.disconnect(); // it played on the speakers since the last time
    }
    if (r.ctx.state !== "running") await r.ctx.resume().catch(() => {});
    const gen = ++captures;
    const port = ext.runtime.connect({ name: "hearth-frames" });
    const tap = await HearthCapture.tap(r.ctx, r.source, want, (f) => port.postMessage({ f: int16ToB64(f) }), ext.runtime.getURL("src/worklet.js"));
    if (gen !== captures) {
      // released (or started again) while the tap was getting ready
      tap.stop();
      try { port.disconnect(); } catch (_) { /* already closed */ }
      return { error: "stopped" };
    }
    live = { media, r, tap, port };
    port.onDisconnect.addListener(() => { if (live?.port === port) release(); });
    return { ok: true, playing: !media.paused, tap: tap.kind };
  }

  /** Gives the element back to the speakers. */
  function release() {
    captures++;
    if (!live) return;
    const { r, tap, port } = live;
    live = null;
    tap.stop();
    try { r.source.connect(r.ctx.destination); } catch (_) { /* the page is going away */ }
    try { port.disconnect(); } catch (_) { /* already closed */ }
  }

  /** Pauses what plays in Hearth, or lets it go on (the toolbar button, the right-click menu). */
  async function togglePause() {
    const media = live?.media || pickMedia();
    if (!media) return { error: "There's no video or audio on this page." };
    if (media.paused) await media.play();
    else media.pause();
    return { paused: media.paused };
  }

  // ---------- the tab's icon: a flame while it plays in Hearth ----------

  const flameIcon = (color) => "data:image/svg+xml," + encodeURIComponent(
    `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 32 32"><circle cx="16" cy="16" r="16" fill="#1c1816"/><path d="M16 5c2 5 8 8 8 15a8 8 0 0 1-16 0c0-4 2-6 4-8 0 3 1 4 3 5-1-5 1-8 1-12z" fill="${color}"/></svg>`);
  let iconOn = null; // the flame's address while shown
  let iconSaved = []; // [link, its own href] of the page's icons
  let iconWatch = null;

  function markIcon(on, paused) {
    if (window.top !== window) return; // the tab's icon belongs to the top page
    if (!on) {
      iconWatch?.disconnect();
      iconWatch = null;
      iconOn = null;
      document.querySelectorAll("link[data-hearth-icon]").forEach((l) => l.remove());
      for (const [l, href] of iconSaved) if (l.isConnected) l.setAttribute("href", href);
      iconSaved = [];
      return;
    }
    iconOn = flameIcon(paused ? "#8a7a6c" : "#e8743b");
    applyIcon();
    if (!iconWatch) {
      // pages change their icon now and then (YouTube does): the flame stays on top
      iconWatch = new MutationObserver(() => applyIcon());
      iconWatch.observe(document.head || document.documentElement, { childList: true, subtree: true, attributes: true, attributeFilter: ["href", "rel"] });
    }
  }

  function applyIcon() {
    if (!iconOn) return;
    iconWatch?.disconnect();
    for (const l of document.querySelectorAll('link[rel~="icon"]:not([data-hearth-icon])')) {
      if (l.getAttribute("href") === iconOn) continue;
      if (!iconSaved.some(([x]) => x === l)) iconSaved.push([l, l.getAttribute("href")]);
      l.setAttribute("href", iconOn);
    }
    let own = document.querySelector("link[data-hearth-icon]");
    if (!own) {
      own = document.createElement("link");
      own.rel = "icon";
      own.dataset.hearthIcon = "";
      (document.head || document.documentElement).appendChild(own);
    }
    if (own.getAttribute("href") !== iconOn) own.setAttribute("href", iconOn);
    iconWatch?.observe(document.head || document.documentElement, { childList: true, subtree: true, attributes: true, attributeFilter: ["href", "rel"] });
  }

  // ---------- what plays ----------

  function title() {
    const md = navigator.mediaSession?.metadata;
    if (md?.title) return md.title;
    if (onYouTube) return document.querySelector("h1.ytd-watch-metadata, #title h1")?.textContent?.trim() || document.title.replace(/ - YouTube$/, "");
    return document.title;
  }

  function meta() {
    const md = navigator.mediaSession?.metadata;
    const m = pickMedia();
    const out = { title: title() || "", artist: md?.artist || "", album: md?.album || "", playing: !!m && !m.paused, player: location.hostname.replace(/^www\./, "") };
    if (onYouTube && !out.artist) out.artist = document.querySelector("ytd-channel-name a, #owner #channel-name a")?.textContent?.trim() || "";
    const art = md?.artwork?.length ? [...md.artwork].sort((a, b) => (parseInt(b.sizes) || 0) - (parseInt(a.sizes) || 0))[0].src : null;
    const yt = onYouTube && new URLSearchParams(location.search).get("v");
    const og = document.querySelector('meta[property="og:image"]')?.content;
    const pic = art || (yt ? `https://i.ytimg.com/vi/${yt}/hqdefault.jpg` : og);
    if (pic && /^https?:/.test(pic)) out.art_url = new URL(pic, location.href).href;
    if (m && isFinite(m.duration) && m.duration > 0) {
      out.duration_ms = Math.round(m.duration * 1000);
      out.position_ms = Math.round(m.currentTime * 1000);
    }
    return out;
  }

  // ---------- messages from the background ----------

  ext.runtime.onMessage.addListener((m, _s, reply) => {
    if (!m || typeof m.type !== "string") return false;
    if (m.type === "capture-element") {
      captureElement(m.want).then(reply, (e) => reply({ error: String(e.message || e) }));
      return true;
    }
    if (m.type === "release") release();
    if (m.type === "get-meta") reply(meta());
    if (m.type === "live") setLiveMark(m.zone, m.paused);
    if (m.type === "toggle-pause") {
      togglePause().then(reply, (e) => reply({ error: String(e.message || e) }));
      return true;
    }
    return false;
  });

  // ---------- the button ----------

  let settings = { pageButton: true, blockedSites: [] };
  ext.storage.local.get(["pageButton", "blockedSites"]).then((s) => {
    settings = { pageButton: s.pageButton !== false, blockedSites: s.blockedSites || [] };
    if (buttonsOn()) startButtons();
  });
  ext.storage.onChanged.addListener((c) => {
    if (c.pageButton) settings.pageButton = c.pageButton.newValue !== false;
    if (c.blockedSites) settings.blockedSites = c.blockedSites.newValue || [];
    if (buttonsOn()) startButtons();
    else hideChip();
  });
  const buttonsOn = () => settings.pageButton && !settings.blockedSites.includes(location.hostname);

  const FLAME = '<svg viewBox="0 0 32 32" width="18" height="18" aria-hidden="true"><path d="M16 3c2 6 9 9 9 17a9 9 0 0 1-18 0c0-4 2-7 4-9 0 3 1 5 3 6-1-6 2-10 2-14z" fill="#e8743b"/></svg>';
  let host = null; // shadow host for the chip and the menu
  let shadow = null;
  let liveZone = null;

  function ensureHost() {
    if (host?.isConnected) return;
    host = document.createElement("hearth-button");
    host.style.cssText = "all: initial; position: fixed; z-index: 2147483647; left: 0; top: 0; width: 0; height: 0;";
    shadow = host.attachShadow({ mode: "open" });
    shadow.innerHTML = `<style>
      :host { all: initial; }
      .chip, .menu { font: 13px/1.3 system-ui, sans-serif; color: #f3ede6; background: rgba(28, 24, 22, .92);
        border: 1px solid rgba(255,255,255,.14); border-radius: 999px; box-shadow: 0 4px 18px rgba(0,0,0,.35); }
      .chip { position: fixed; display: none; align-items: center; gap: 6px; padding: 5px 11px 5px 8px; cursor: pointer; }
      .chip:hover { background: rgba(48, 40, 36, .96); }
      .chip.live { border-color: #e8743b; }
      .menu { position: fixed; display: none; border-radius: 12px; padding: 6px; min-width: 220px; max-width: 320px; }
      .menu h4 { margin: 4px 8px 6px; font-size: 12px; font-weight: 600; color: #c9bfb5; }
      .menu button { all: unset; box-sizing: border-box; display: flex; justify-content: space-between; gap: 10px; width: 100%;
        padding: 7px 10px; border-radius: 8px; cursor: pointer; }
      .menu button:hover, .menu button:focus-visible { background: rgba(255,255,255,.09); }
      .menu .muted { color: #a3978c; font-size: 12px; }
      .menu .note { padding: 6px 10px; color: #d9a27f; font-size: 12px; }
      .menu .stop { color: #f0a080; }
    </style>
    <div class="chip" role="button" tabindex="0">${FLAME}<span>Play in Hearth</span></div>
    <div class="menu" role="menu"></div>`;
    document.documentElement.appendChild(host);
    const chip = shadow.querySelector(".chip");
    chip.addEventListener("click", (e) => { e.stopPropagation(); if (e.isTrusted) openMenu(chip.getBoundingClientRect()); });
    chip.addEventListener("pointerenter", () => clearTimeout(hideTimer));
    document.addEventListener("click", (e) => { if (!e.composedPath().includes(host)) closeMenu(); }, true);
    document.addEventListener("keydown", (e) => { if (e.key === "Escape") closeMenu(); }, true);
  }

  let hideTimer = 0;
  function hideChip() {
    if (shadow) shadow.querySelector(".chip").style.display = "none";
  }

  function showChipAt(rect) {
    ensureHost();
    const chip = shadow.querySelector(".chip");
    chip.classList.toggle("live", !!liveZone);
    chip.querySelector("span").textContent = liveZone ? `In Hearth: ${liveZone}` : "Play in Hearth";
    chip.style.left = `${Math.max(4, rect.left + 10)}px`;
    chip.style.top = `${Math.max(4, rect.top + 10)}px`;
    chip.style.display = "flex";
    clearTimeout(hideTimer);
    hideTimer = setTimeout(hideChip, 2500);
  }

  function closeMenu() {
    if (shadow) shadow.querySelector(".menu").style.display = "none";
  }

  async function openMenu(anchor) {
    ensureHost();
    const menu = shadow.querySelector(".menu");
    menu.textContent = "";
    const add = (tag, cls, text) => {
      const el = document.createElement(tag);
      if (cls) el.className = cls;
      if (text) el.textContent = text;
      menu.appendChild(el);
      return el;
    };
    add("h4", "", "Play this page in Hearth");
    menu.style.display = "block";
    const left = Math.min(anchor.left, window.innerWidth - 240);
    const below = anchor.bottom + 6;
    menu.style.left = `${Math.max(4, left)}px`;
    if (below + 200 > window.innerHeight) {
      menu.style.top = "";
      menu.style.bottom = `${window.innerHeight - anchor.top + 6}px`;
    } else {
      menu.style.bottom = "";
      menu.style.top = `${below}px`;
    }
    let st;
    try {
      st = await ext.runtime.sendMessage({ type: "zones" });
    } catch (e) {
      add("div", "note", "Hearth extension isn't ready; reload the page.");
      return;
    }
    if (!st?.linked) {
      add("div", "note", "Not connected to Hearth yet.");
      const b = add("button", "", "Open the extension's settings");
      b.onclick = () => { ext.runtime.sendMessage({ type: "options" }); closeMenu(); };
      return;
    }
    if (st.error) add("div", "note", st.error);
    if (st.liveHere) {
      const b = add("button", "stop", `Stop playing in ${st.liveHere}`);
      b.onclick = (e) => { if (!e.isTrusted) return; ext.runtime.sendMessage({ type: "stop" }); closeMenu(); };
    }
    for (const z of st.zones || []) {
      const b = add("button", "");
      b.setAttribute("role", "menuitem");
      const name = document.createElement("span");
      name.textContent = z.name;
      const what = document.createElement("span");
      what.className = "muted";
      what.textContent = z.busy || "";
      b.append(name, what);
      b.onclick = async (e) => {
        if (!e.isTrusted) return; // only a person starts sending (not the page's own scripts)
        closeMenu();
        // this tab plays already: it moves there (without starting over)
        const r = await ext.runtime.sendMessage(st.liveHere ? { type: "move", zone: z.id } : { type: "page-start", zone: z.id }).catch((e) => ({ error: String(e) }));
        if (r?.error) openNote(r.error, anchor);
      };
    }
  }

  function openNote(text, anchor) {
    ensureHost();
    const menu = shadow.querySelector(".menu");
    menu.textContent = "";
    const d = document.createElement("div");
    d.className = "note";
    d.textContent = text;
    menu.appendChild(d);
    menu.style.left = `${Math.max(4, Math.min(anchor.left, window.innerWidth - 240))}px`;
    menu.style.top = `${anchor.bottom + 6}px`;
    menu.style.bottom = "";
    menu.style.display = "block";
    setTimeout(closeMenu, 6000);
  }

  let livePaused = false;
  function setLiveMark(zone, paused = livePaused) {
    liveZone = zone || null;
    livePaused = !!paused;
    markIcon(!!liveZone, livePaused);
    const b = document.querySelector(".hearth-yt-button");
    if (b) {
      b.title = liveZone ? `Playing in Hearth: ${liveZone}` : "Play in Hearth";
      b.style.opacity = liveZone ? "1" : "";
      b.style.filter = liveZone ? "drop-shadow(0 0 4px #e8743b)" : "";
    }
  }

  let started = false;
  function startButtons() {
    if (started) return;
    started = true;
    if (onYouTube) {
      // In YouTube's own control bar; the player is rebuilt as you browse, so look again now and then.
      const place = () => {
        if (!buttonsOn()) return;
        const bar = document.querySelector(".html5-video-player .ytp-right-controls");
        if (!bar || bar.querySelector(".hearth-yt-button")) return;
        const b = document.createElement("button");
        b.className = "ytp-button hearth-yt-button";
        b.title = "Play in Hearth";
        b.setAttribute("aria-label", "Play in Hearth");
        b.style.cssText = "display:inline-flex;align-items:center;justify-content:center;vertical-align:top;";
        b.innerHTML = FLAME.replace('width="18" height="18"', 'width="22" height="22"');
        b.addEventListener("click", (e) => { e.stopPropagation(); if (e.isTrusted) openMenu(b.getBoundingClientRect()); });
        bar.prepend(b);
        setLiveMark(liveZone);
      };
      place();
      setInterval(place, 1500);
      return;
    }
    // Elsewhere: a chip on the video under the pointer (players put their own layers on top, so
    // look at where the pointer is rather than at what it's over).
    let last = 0;
    document.addEventListener("pointermove", (e) => {
      if (!buttonsOn() || e.timeStamp - last < 150) return;
      last = e.timeStamp;
      for (const v of document.querySelectorAll("video")) {
        if (!(v.currentSrc || v.srcObject)) continue;
        const r = v.getBoundingClientRect();
        if (r.width < 240 || r.height < 135) continue;
        if (e.clientX >= r.left && e.clientX <= r.right && e.clientY >= r.top && e.clientY <= r.bottom) {
          showChipAt(r);
          return;
        }
      }
    }, { passive: true, capture: true });
  }

  setTimeout(report, 500);
})();
