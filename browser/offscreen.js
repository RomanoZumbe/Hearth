// Chromium: the offscreen document holds the connection to Hearth and, for whole-tab capture,
// the tab's stream (a service worker can do neither). The background drives it with messages
// `{target: "offscreen", …}`; it answers with `{type: "hub-event", …}`.
"use strict";

const hub = new HearthHub((e) => chrome.runtime.sendMessage({ type: "hub-event", ...e }).catch(() => {}));
let tab = null; // {stream, ctx, source, tap}

function stopTab() {
  taps++;
  if (!tab) return;
  tab.tap?.stop();
  tab.stream.getTracks().forEach((t) => t.stop()); // the tab plays on its own again
  tab.ctx.close();
  tab = null;
}

let taps = 0; // a tap that got ready after a newer start or a stop is dropped
async function startTap() {
  if (!tab || !hub.want) return;
  tab.tap?.stop();
  tab.tap = null;
  const gen = ++taps;
  const t = tab;
  const tp = await HearthCapture.tap(t.ctx, t.source, hub.want, (f) => hub.frame(f), chrome.runtime.getURL("src/worklet.js"));
  if (gen !== taps || tab !== t || !hub.want) return tp.stop();
  t.tap = tp;
}

const prevEmit = hub.emit;
hub.emit = (e) => {
  if (e.event === "capture-start") startTap();
  if (e.event === "capture-stop") { taps++; tab?.tap?.stop(); if (tab) tab.tap = null; }
  if (e.event === "closed") stopTab();
  prevEmit(e);
};

async function handle(m) {
  switch (m.type) {
    case "connect":
      return { server: await hub.connect(m.conn) };
    case "tab": {
      stopTab();
      const stream = await navigator.mediaDevices.getUserMedia({
        audio: { mandatory: { chromeMediaSource: "tab", chromeMediaSourceId: m.streamId } },
        video: false,
      });
      const ctx = new AudioContext();
      tab = { stream, ctx, source: ctx.createMediaStreamSource(stream), tap: null };
      stream.getAudioTracks()[0]?.addEventListener("ended", () => {
        stopTab();
        chrome.runtime.sendMessage({ type: "hub-event", event: "source-ended" }).catch(() => {});
      });
      startTap();
      return { ok: true };
    }
    case "meta":
      hub.meta(m.meta);
      return { ok: true };
    case "close":
      stopTab();
      hub.close();
      return { ok: true };
    case "ping":
      return { ok: true, connected: !!hub.ws, want: hub.want };
  }
  return { error: `unknown ${m.type}` };
}

chrome.runtime.onMessage.addListener((m, _sender, reply) => {
  if (m?.target !== "offscreen") return false;
  handle(m).then(reply, (e) => reply({ error: String(e.message || e) }));
  return true;
});

chrome.runtime.onConnect.addListener((port) => {
  if (port.name !== "hearth-frames") return;
  hub.acceptPort(port);
  // the page went away (or gave the element back)
  port.onDisconnect.addListener(() => chrome.runtime.sendMessage({ type: "hub-event", event: "source-ended" }).catch(() => {}));
});
