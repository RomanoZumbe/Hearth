// Taps an audio node and hands 20 ms blocks of s16 to `onFrame`. The tap is connected to the
// speakers through a muted gain (it only runs while connected), so nothing is heard locally.
//
// An AudioWorklet (src/worklet.js) copies the sound on the audio thread. A ScriptProcessorNode
// is only the fallback (no worklets: a page that isn't https, or one whose rules refuse it): its
// events run on the page's main thread, and when that is busy (YouTube loading the next video,
// or just a heavy moment) Chromium fires them late, all at once, with blocks that are stale or
// torn between two buffers.
(function (root) {
  "use strict";
  const Framer = root.HearthFramer;

  /**
   * @param {AudioContext} ctx
   * @param {AudioNode} node  what to send (a media element or a tab stream)
   * @param {{rate:number, channels:number}} want  what the server asked for
   * @param {(frame: Int16Array) => void} onFrame
   * @param {string} [moduleUrl]  the worklet's address (src/worklet.js)
   * @returns {Promise<{kind: string, peak: () => number, stop: () => void}>}
   */
  async function tap(ctx, node, want, onFrame, moduleUrl) {
    const framer = new Framer(ctx.sampleRate, want.rate, want.channels, onFrame);
    const mute = ctx.createGain();
    mute.gain.value = 0;
    let proc = null;
    let kind = "worklet";
    try {
      if (!ctx.audioWorklet || !moduleUrl) throw new Error("no worklets here");
      if (!ctx.__hearthTap) ctx.__hearthTap = ctx.audioWorklet.addModule(moduleUrl);
      await ctx.__hearthTap;
      proc = new AudioWorkletNode(ctx, "hearth-tap", { numberOfInputs: 1, numberOfOutputs: 1, outputChannelCount: [1] });
      proc.port.onmessage = (e) => framer.push(e.data);
    } catch (e) {
      ctx.__hearthTap = null;
      kind = "script-processor";
      proc = ctx.createScriptProcessor(4096, 2, 2);
      proc.onaudioprocess = (ev) => {
        const ib = ev.inputBuffer;
        const chans = [];
        for (let c = 0; c < ib.numberOfChannels; c++) chans.push(ib.getChannelData(c));
        framer.push(chans);
      };
    }
    node.connect(proc);
    proc.connect(mute);
    mute.connect(ctx.destination);
    return {
      kind,
      peak: () => framer.takePeak(),
      stop() {
        if (proc.port) proc.port.onmessage = null;
        else proc.onaudioprocess = null;
        try { node.disconnect(proc); } catch (_) { /* already gone */ }
        try { proc.disconnect(); mute.disconnect(); } catch (_) { /* already gone */ }
      },
    };
  }

  root.HearthCapture = { tap };
})(globalThis);
