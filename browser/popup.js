// The toolbar popup: pick a zone and send this tab there; while it plays, its level, the zone's
// volume and Stop.
"use strict";

const ext = globalThis.browser ?? globalThis.chrome;
const main = document.getElementById("main");
let tab = null;
let picked = null;
let st = null;
let volumeBusy = false;

document.getElementById("settings").onclick = () => { ext.runtime.openOptionsPage(); window.close(); };

function h(tag, attrs = {}, ...kids) {
  const el = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) {
    if (v === null || v === undefined || v === false) continue;
    if (k.startsWith("on")) el.addEventListener(k.slice(2), v);
    else if (k === "class") el.className = v;
    else el.setAttribute(k, v === true ? "" : v);
  }
  for (const k of kids.flat()) if (k !== null && k !== undefined && k !== false) el.append(k);
  return el;
}

const delayText = (ms) => (ms >= 1500 ? `about ${Math.round(ms / 500) / 2} s` : ms >= 300 ? "about a second" : null);

function pageBox() {
  const m = st.media;
  const title = m?.title || tab?.title || "";
  let note = null;
  if (m?.refusal === "drm") note = h("p", { class: "small warn" }, "This video is copy-protected (DRM): browsers hand out only silence for it, so it can't play in Hearth.");
  else if (!m?.has && !st.chromium) note = h("p", { class: "small muted" }, "No video or audio found on this page yet. Start it playing first.");
  else if (m?.refusal === "cross-origin" && !st.chromium) note = h("p", { class: "small warn" }, "This page doesn't let its player be tapped, and Firefox can't send a whole tab.");
  return h("div", { class: "page" }, h("div", { class: "t", title }, title || "This tab"), note);
}

function render() {
  main.textContent = "";
  if (!st.linked) {
    main.append(
      h("p", {}, "Play this tab's sound in a Hearth zone."),
      h("p", { class: "muted small" }, "First link this browser with your Hearth server."),
      h("div", { class: "row" }, h("button", { class: "btn primary", onclick: () => { ext.runtime.openOptionsPage(); window.close(); } }, "Link with Hearth…")),
    );
    return;
  }
  const s = st.session;
  if (s) {
    const here = s.tabId === tab?.id;
    const z = st.zones.find((x) => x.id === s.zone);
    const state = s.state === "live" ? "Playing" : s.state === "paused" ? "Paused in Hearth" : "Starting…";
    const box = h("div", { class: "live" },
      h("div", {}, h("strong", {}, `${state} in ${s.zoneName}`)),
      !here ? h("p", { class: "small muted" }, "From another tab.") : null,
      h("div", { class: "meter", title: "Level sent" }, h("div", { id: "meter" })),
      z && z.volume !== null ? h("label", { class: "small muted" }, "Volume",
        h("input", { type: "range", min: 0, max: 100, value: z.volume, "aria-label": `Volume of ${z.name}`,
          oninput: (e) => sendVolume(z.id, +e.target.value) })) : null,
      z && delayText(z.latency_ms) ? h("p", { class: "small muted" }, `The sound arrives ${delayText(z.latency_ms)} after the picture.`) : null,
      h("div", { class: "row" },
        h("button", { class: "btn", onclick: () => ext.runtime.sendMessage({ type: "pause" }).then(refresh) }, s.pagePaused ? "Go on" : "Pause"),
        h("button", { class: "btn", onclick: stopIt }, "Stop")));
    main.append(box);
    if (here) {
      if (st.error) main.append(h("p", { class: "small warn err" }, st.error));
      return;
    }
  }
  main.append(pageBox());
  if (st.zonesError) {
    main.append(h("p", { class: "small warn" }, st.zonesError));
    return;
  }
  if (!st.zones.length) {
    main.append(h("p", { class: "muted" }, "Hearth has no zones with speakers."));
    return;
  }
  if (!picked || !st.zones.some((z) => z.id === picked)) picked = st.lastZone && st.zones.some((z) => z.id === st.lastZone) ? st.lastZone : st.zones[0].id;
  const list = h("div", { class: "zones", role: "radiogroup", "aria-label": "Zone" });
  for (const z of st.zones) {
    list.append(h("label", { class: "zone" },
      h("input", { type: "radio", name: "zone", value: z.id, checked: z.id === picked, onchange: () => { picked = z.id; renderButton(); } }),
      h("span", { class: "n" }, z.name),
      h("span", { class: "b" }, z.busy)));
  }
  main.append(h("h2", {}, "Play this tab in"), list, h("div", { class: "row", id: "go-row" }));
  renderButton();
  if (st.error) main.append(h("p", { class: "small warn err" }, st.error));
}

function renderButton() {
  const row = document.getElementById("go-row");
  if (!row) return;
  const z = st.zones.find((x) => x.id === picked);
  const blocked = st.media?.refusal === "drm" || (!st.chromium && (!st.media?.has || st.media?.refusal));
  row.textContent = "";
  row.append(h("button", { class: "btn primary", disabled: blocked || !z, onclick: go }, z ? `Play in ${z.name}` : "Play"));
  if (z && delayText(z.latency_ms)) row.after(h("p", { class: "small muted", id: "delay" }, `Sound arrives ${delayText(z.latency_ms)} after the picture: fine for music and talks, not for lip sync.`));
}

async function go(e) {
  e.target.disabled = true;
  e.target.textContent = "Starting…";
  // Chromium: the whole tab, needs this click (it unlocks tab capture for this tab)
  const r = await ext.runtime.sendMessage({ type: "start", zone: picked, tabId: tab.id });
  if (r?.error) st.error = r.error;
  await refresh();
}

async function stopIt() {
  await ext.runtime.sendMessage({ type: "stop" });
  await refresh();
}

let volTimer = 0;
function sendVolume(zone, volume) {
  volumeBusy = true;
  clearTimeout(volTimer);
  volTimer = setTimeout(async () => {
    await ext.runtime.sendMessage({ type: "volume", zone, volume });
    volumeBusy = false;
  }, 120);
}

async function refresh() {
  st = await ext.runtime.sendMessage({ type: "popup-state", tabId: tab?.id });
  if (!st) return;
  render();
}

async function tickMeter() {
  const s = await ext.runtime.sendMessage({ type: "popup-state", tabId: tab?.id, quiet: true }).catch(() => null);
  if (!s) return;
  const changed = JSON.stringify([s.session?.state, s.session?.zone, s.session?.pagePaused, s.error, s.linked]) !== JSON.stringify([st?.session?.state, st?.session?.zone, st?.session?.pagePaused, st?.error, st?.linked]);
  if (changed && !volumeBusy) {
    st = s;
    render();
  }
  const m = document.getElementById("meter");
  if (m) m.style.width = `${Math.min(100, Math.round(Math.sqrt(s.session?.level || 0) * 100))}%`;
}

(async () => {
  [tab] = await ext.tabs.query({ active: true, currentWindow: true });
  await refresh();
  setInterval(tickMeter, 1000);
})();
