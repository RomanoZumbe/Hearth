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

