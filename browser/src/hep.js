// Hearth endpoint protocol (HEP) over a WebSocket: one binary message per frame, `u8 type |
// payload`, little-endian (see crates/hearth-core/src/proto.rs). The extension is a
// capture-only endpoint: it says Hello, keeps the connection alive with Ping, and sends a tab's
// sound as CaptureData while the server wants it (CaptureStart … CaptureStop).
(function (root) {
  "use strict";
  const T = { HELLO: 1, WELCOME: 2, PING: 8, CAPTURE_START: 9, CAPTURE_STOP: 10, CAPTURE_DATA: 11, INPUT_META: 28 };
  const enc = new TextEncoder();
  const dec = new TextDecoder();

  function json(type, value) {
    const body = enc.encode(JSON.stringify(value));
    const out = new Uint8Array(body.length + 1);
    out[0] = type;
    out.set(body, 1);
    return out.buffer;
  }

  /** Hello of a capture-only endpoint of kind "browser-tab". */
  function hello({ id, name, version, key }) {
    const h = { protocol: 1, id, name, version, capture: true, playback: false, kind: "browser-tab" };
    if (key) h.key = key;
    return json(T.HELLO, h);
  }

  const ping = () => new Uint8Array([T.PING]).buffer;

  /** CaptureData: interleaved s16 samples. */
  function captureData(samples) {
    const out = new Uint8Array(1 + samples.length * 2);
    out[0] = T.CAPTURE_DATA;
    const v = new DataView(out.buffer);
    for (let i = 0; i < samples.length; i++) v.setInt16(1 + i * 2, samples[i], true);
    return out.buffer;
  }

  /** InputMeta (HEP 28): what plays in the tab. */
  const inputMeta = (meta) => json(T.INPUT_META, meta);

  /** Decodes what the server sends; unknown types come back as `{type}`. */
  function decode(buf) {
    const b = new Uint8Array(buf);
    const v = new DataView(b.buffer, b.byteOffset, b.byteLength);
    const type = b[0];
    switch (type) {
      case T.WELCOME:
        return { type: "welcome", server: JSON.parse(dec.decode(b.subarray(1))).server };
      case T.CAPTURE_START:
        return { type: "capture-start", rate: v.getUint32(1, true), channels: v.getUint16(5, true) };
      case T.CAPTURE_STOP:
        return { type: "capture-stop" };
      case T.PING:
        return { type: "ping" };
      default:
        return { type: "other", code: type };
    }
  }

  const api = { T, hello, ping, captureData, inputMeta, decode };
  if (typeof module !== "undefined" && module.exports) module.exports = api;
  else root.HearthHep = api;
})(globalThis);
