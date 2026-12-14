// Turns blocks of float audio at the browser's rate into the 20 ms blocks of interleaved s16 the
// server asks for (rate and channels from CaptureStart). Linear interpolation keeps state across
// blocks, so there are no clicks at block edges; mono input is spread to every channel and extra
// input channels are dropped.
(function (root) {
  "use strict";

  class Framer {
    constructor(inRate, outRate, channels, onFrame) {
      this.step = inRate / outRate; // input samples per output sample
      this.channels = channels;
      this.onFrame = onFrame;
      this.frameLen = Math.round(outRate / 50) * channels; // 20 ms
      this.frame = new Int16Array(this.frameLen);
      this.fill = 0;
      this.pos = 0; // position of the next output sample, in input samples from `prev`
      this.prev = null; // the last input sample of each channel (for interpolation across blocks)
      this.peak = 0; // loudest sample since the last `takePeak`
    }

    /** `chans`: one Float32Array per input channel, all the same length. */
    push(chans) {
      const n = chans[0].length;
      if (!n) return;
      const ch = this.channels;
      const src = (c) => chans[Math.min(c, chans.length - 1)];
      if (!this.prev) this.prev = Array.from({ length: ch }, (_, c) => src(c)[0]);
      // sample i of channel c where index -1 is `prev`
      const at = (c, i) => (i < 0 ? this.prev[c] : src(c)[i]);
      let pos = this.pos;
      // output samples whose right neighbour lies in this block: pos - 1 < n - 1
      while (pos < n) {
        const i = Math.floor(pos) - 1;
        const f = pos - Math.floor(pos);
        for (let c = 0; c < ch; c++) {
          const a = at(c, i);
          const b = at(c, i + 1);
          let s = a + (b - a) * f;
          const m = s < 0 ? -s : s;
          if (m > this.peak) this.peak = m;
          s = s > 1 ? 1 : s < -1 ? -1 : s;
          this.frame[this.fill++] = s < 0 ? Math.round(s * 32768) : Math.round(s * 32767);
        }
        if (this.fill === this.frameLen) {
          this.onFrame(this.frame);
          this.frame = new Int16Array(this.frameLen);
          this.fill = 0;
        }
        pos += this.step;
      }
      this.pos = pos - n;
      for (let c = 0; c < ch; c++) this.prev[c] = src(c)[n - 1];
    }

    takePeak() {
      const p = this.peak;
      this.peak = 0;
      return p;
    }
  }

  if (typeof module !== "undefined" && module.exports) module.exports = { Framer };
  else root.HearthFramer = Framer;
})(globalThis);
