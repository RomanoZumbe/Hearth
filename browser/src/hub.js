// The connection to Hearth: a capture-only endpoint over `/api/endpoint`. It lives in the
// offscreen document on Chromium and in the background page on Firefox, and takes the audio
// either from a tab stream captured next to it or from a content script over a port
// ("hearth-frames", base64 s16 blocks).
(function (root) {
  "use strict";
  const Hep = root.HearthHep;
  const MAX_BUFFERED = 1 << 20; // drop blocks rather than build a delay when the network stalls

  function b64ToInt16(b64) {
    const bin = atob(b64);
    const out = new Int16Array(bin.length >> 1);
    for (let i = 0; i < out.length; i++) out[i] = (bin.charCodeAt(2 * i) | (bin.charCodeAt(2 * i + 1) << 8)) << 16 >> 16;
    return out;
  }

  class Hub {
    /** @param {(e: object) => void} emit  events for the background: capture-start, capture-stop, closed, level */
    constructor(emit) {
      this.emit = emit;
      this.ws = null;
      this.want = null; // {rate, channels} between CaptureStart and CaptureStop
      this.timer = null;
      this.dropped = 0;
      this.sent = 0;
      this.peak = 0;
    }

    /** Opens the connection; resolves with the server's name once it says Welcome. */
    connect({ server, token, id, name, version }) {
      this.close();
      const url = new URL("/api/endpoint", server);
      url.protocol = url.protocol === "https:" ? "wss:" : "ws:";
      if (token) url.searchParams.set("key", token);
      return new Promise((resolve, reject) => {
        const ws = new WebSocket(url);
        ws.binaryType = "arraybuffer";
        this.ws = ws;
        let welcomed = false;
        const fail = setTimeout(() => { if (!welcomed) { reject(new Error("Hearth didn't answer")); ws.close(); } }, 8000);
        ws.onopen = () => ws.send(Hep.hello({ id, name, version, key: token }));
        ws.onmessage = (ev) => {
          const m = Hep.decode(ev.data);
          if (m.type === "welcome") {
            welcomed = true;
            clearTimeout(fail);
            this.timer = setInterval(() => this.ping(), 5000);
            resolve(m.server);
          } else if (m.type === "capture-start") {
            this.want = { rate: m.rate, channels: m.channels };
            this.emit({ event: "capture-start", rate: m.rate, channels: m.channels });
          } else if (m.type === "capture-stop") {
            this.want = null;
            this.emit({ event: "capture-stop" });
          }
        };
        ws.onerror = () => { if (!welcomed) { clearTimeout(fail); reject(new Error(`can't reach Hearth at ${server}`)); } };
        ws.onclose = (ev) => {
          clearTimeout(fail);
          if (this.ws !== ws) return;
          this.stopTimer();
          this.ws = null;
          this.want = null;
          if (!welcomed) reject(new Error(ev.code === 1006 ? `can't reach Hearth at ${server} (or it refused the link)` : `Hearth closed the connection (${ev.code})`));
          else this.emit({ event: "closed" });
        };
      });
    }

    ping() {
      if (this.ws?.readyState === WebSocket.OPEN) this.ws.send(Hep.ping());
      this.emit({ event: "level", peak: this.peak, sent: this.sent, dropped: this.dropped });
      this.peak = 0;
    }

    stopTimer() {
      if (this.timer) clearInterval(this.timer);
      this.timer = null;
    }

    /** A 20 ms block of interleaved s16 (sent only while the server wants it). */
    frame(samples) {
      const ws = this.ws;
      if (!ws || !this.want || ws.readyState !== WebSocket.OPEN) return;
      if (ws.bufferedAmount > MAX_BUFFERED) {
        this.dropped++;
        return;
      }
      for (let i = 0; i < samples.length; i += 16) {
        const s = Math.abs(samples[i]) / 32768;
        if (s > this.peak) this.peak = s;
      }
      ws.send(Hep.captureData(samples));
      this.sent++;
    }

    frameB64(b64) {
      this.frame(b64ToInt16(b64));
    }

    meta(m) {
      if (this.ws?.readyState === WebSocket.OPEN) this.ws.send(Hep.inputMeta({ dev: "tab", source: "browser", ...m }));
    }

    close() {
      this.stopTimer();
      const ws = this.ws;
      this.ws = null;
      this.want = null;
      if (ws) ws.close();
    }

    /** Ports from content scripts that send a media element's sound. */
    acceptPort(port) {
      port.onMessage.addListener((m) => { if (m && m.f) this.frameB64(m.f); });
    }
  }

  root.HearthHub = Hub;
})(globalThis);
