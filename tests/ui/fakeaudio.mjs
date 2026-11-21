// A fake Web Audio context for the browser-speaker tests: it records which buffers would start
// when, and never makes a sound.

/// A sound card that only records. `nowMs()` is the wall clock (performance.now() domain); the
/// card's own clock runs `drift` faster and is heard `latencyMs` after it reaches the context.
export class FakeAudioContext {
  constructor({ nowMs = () => performance.now(), drift = 0, latencyMs = 40, rate = 48000, state = "running" } = {}) {
    Object.assign(this, { nowMs, drift, latencyMs, sampleRate: rate, state });
    this.t0 = nowMs();
    this.sources = [];
    this.destination = {};
    this.baseLatency = 0.01;
    this.outputLatency = latencyMs / 1000 - 0.01;
    this.onstatechange = null;
  }
  get currentTime() { return ((this.nowMs() - this.t0) / 1000) * (1 + this.drift); }
  /// When a context time is really heard, in wall-clock ms (the truth the tests compare with).
  heardAt(c) { return this.t0 + (c * 1000) / (1 + this.drift) + this.latencyMs; }
  getOutputTimestamp() {
    const n = this.nowMs();
    return { contextTime: ((n - this.t0 - this.latencyMs) / 1000) * (1 + this.drift), performanceTime: n };
  }
  createGain() { return { gain: { value: 1 }, connect() {}, disconnect() {} }; }
  createBuffer(ch, length, sampleRate) {
    return { numberOfChannels: ch, length, sampleRate, data: [], copyToChannel(a, c) { this.data[c] = Float32Array.from(a); } };
  }
  createBufferSource() {
    const ctx = this;
    const n = { buffer: null, playbackRate: { value: 1 }, stopped: false, connect() {}, disconnect() {},
      start(when) { n.when = when; ctx.sources.push(n); }, stop() { n.stopped = true; } };
    return n;
  }
  setState(s) { this.state = s; this.onstatechange?.(); }
  resume() { this.setState("running"); return Promise.resolve(); }
  close() { this.state = "closed"; }
}


/// Block size from a FLAC frame header (the server's frames: variable block size).
export function flacBlockSize(b) {
  if (b[0] !== 0xff || (b[1] & 0xfe) !== 0xf8) throw new Error("no FLAC sync code");
  const code = b[2] >> 4;
  let at = 4;
  // UTF-8-style coded sample number: count its bytes
  const lead = b[at];
  at += lead < 0x80 ? 1 : lead < 0xe0 ? 2 : lead < 0xf0 ? 3 : lead < 0xf8 ? 4 : lead < 0xfc ? 5 : lead < 0xfe ? 6 : 7;
  if (code === 6) return b[at] + 1;
  if (code === 7) return ((b[at] << 8) | b[at + 1]) + 1;
  if (code === 1) return 192;
  if (code >= 2 && code <= 5) return 576 << (code - 2);
  if (code >= 8) return 256 << (code - 8);
  throw new Error("reserved block size code");
}

/// A WebCodecs AudioDecoder stand-in: checks the stream header and frames it gets and "decodes"
/// each frame to the right number of samples (a constant, so tests see non-silence).
export class FakeAudioDecoder {
  static configs = [];
  static async isConfigSupported(cfg) { return { supported: cfg.codec === "flac", config: cfg }; }
  constructor({ output, error }) { Object.assign(this, { output, error, state: "unconfigured", frames: 0 }); }
  configure(cfg) {
    const d = cfg.description;
    if (!(d && d[0] === 0x66 && d[1] === 0x4c && d[2] === 0x61 && d[3] === 0x43)) throw new Error("description must start with fLaC");
    FakeAudioDecoder.configs.push(cfg);
    this.cfg = cfg;
    this.state = "configured";
  }
  decode(chunk) {
    const n = flacBlockSize(chunk.data);
    this.frames++;
    const ch = this.cfg.numberOfChannels;
    // Like Chrome: output timestamps continue from the first input by duration, not per input.
    this.nextTs ??= chunk.timestamp;
    const ts = this.nextTs;
    this.nextTs += Math.round((n / this.cfg.sampleRate) * 1e6);
    queueMicrotask(() => this.output({ timestamp: ts, numberOfFrames: n, numberOfChannels: ch,
      copyTo(dst) { dst.fill(0.25); }, close() {} }));
  }
  reset() { this.state = "unconfigured"; this.nextTs = undefined; }
  close() { this.state = "closed"; }
}
export class FakeEncodedAudioChunk {
  constructor({ type, timestamp, data }) { Object.assign(this, { type, timestamp, data: new Uint8Array(data) }); }
}
