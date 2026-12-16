// The tap's audio-thread half (an AudioWorklet): copies what comes in and posts it to the page
// in blocks of 1024 frames. It runs on the audio thread, so a busy page (YouTube loading the next
// video) only delays the messages; it never loses or mixes up blocks the way a
// ScriptProcessorNode does. No input (a paused element) counts as silence, so the stream keeps
// time.
class HearthTap extends AudioWorkletProcessor {
  constructor() {
    super();
    this.parts = [];
    this.frames = 0;
  }

  process(inputs) {
    const input = inputs[0];
    const chans = input && input.length ? input.map((c) => c.slice()) : [new Float32Array(128)];
    this.parts.push(chans);
    this.frames += chans[0].length;
    if (this.frames >= 1024) {
      const n = Math.max(...this.parts.map((p) => p.length));
      const out = Array.from({ length: n }, () => new Float32Array(this.frames));
      let at = 0;
      for (const p of this.parts) {
        for (let c = 0; c < n; c++) out[c].set(p[Math.min(c, p.length - 1)], at);
        at += p[0].length;
      }
      this.port.postMessage(out, out.map((a) => a.buffer));
      this.parts = [];
      this.frames = 0;
    }
    return true;
  }
}

registerProcessor("hearth-tap", HearthTap);
