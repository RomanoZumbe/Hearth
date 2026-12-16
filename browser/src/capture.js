// Taps an audio node and hands 20 ms blocks of s16 to `onFrame`. A ScriptProcessorNode is used
// instead of an AudioWorklet on purpose: worklet modules load under the page's
// Content-Security-Policy in content scripts, which many streaming sites would refuse. The tap
// is connected to the speakers through a muted gain (it only runs while connected), so nothing
// is heard locally.
//
// The processor's events run on the page's main thread. When that thread is busy (YouTube
// loading the next video), Chromium queues the events and fires them all at once afterwards,
// each with the same `playbackTime` and stale data (its two buffers, over and over: a buzz).
// Those blocks are sent as silence of the same length, so the stream keeps its length and the
// server stays in step. Firefox hands over every block as it was, with its own time.
(function (root) {
  "use strict";
  const Framer = root.HearthFramer;
  /**
   * Whether a block that starts at `t` holds stale data: `last` is the previous block's
   * `playbackTime`, `blockS` a block's length (seconds). Chromium's queued events after a busy
   * spell share one time (the first of them jumps ahead to it).
   */
  function stale(last, t, blockS) {
    if (last === null || !(t > 0)) return false;
    return t === last || t - last > 2.5 * blockS;
  }

  /**
   * @param {AudioContext} ctx
   * @param {AudioNode} node  what to send (a media element or a tab stream)
   * @param {{rate:number, channels:number}} want  what the server asked for
   * @param {(frame: Int16Array) => void} onFrame
   */
  function tap(ctx, node, want, onFrame) {
    const proc = ctx.createScriptProcessor(4096, 2, 2);
    const mute = ctx.createGain();
    mute.gain.value = 0;
    const framer = new Framer(ctx.sampleRate, want.rate, want.channels, onFrame);
    let last = null; // the previous block's playbackTime
    let blanked = 0; // stale blocks sent as silence
    proc.onaudioprocess = (e) => {
      const ib = e.inputBuffer;
      const t = e.playbackTime;
      const old = stale(last, t, ib.length / ctx.sampleRate);
      if (t > 0) last = t;
      if (old) {
        framer.push([new Float32Array(ib.length)]);
        blanked++;
        return;
      }
      const chans = [];
      for (let c = 0; c < ib.numberOfChannels; c++) chans.push(ib.getChannelData(c));
      framer.push(chans);
    };
    node.connect(proc);
    proc.connect(mute);
    mute.connect(ctx.destination);
    return {
      peak: () => framer.takePeak(),
      blanked: () => blanked,
      stop() {
        proc.onaudioprocess = null;
        try { node.disconnect(proc); } catch (_) { /* already gone */ }
        try { proc.disconnect(); mute.disconnect(); } catch (_) { /* already gone */ }
      },
    };
  }

  if (typeof module !== "undefined" && module.exports) module.exports = { stale };
  else root.HearthCapture = { tap, stale };
})(globalThis);
