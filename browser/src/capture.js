// Taps an audio node and hands 20 ms blocks of s16 to `onFrame`. A ScriptProcessorNode is used
// instead of an AudioWorklet on purpose: worklet modules load under the page's
// Content-Security-Policy in content scripts, which many streaming sites would refuse. The tap
// is connected to the speakers through a muted gain (it only runs while connected), so nothing
// is heard locally.
(function (root) {
  "use strict";
  const Framer = root.HearthFramer;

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
    proc.onaudioprocess = (e) => {
      const ib = e.inputBuffer;
      const chans = [];
      for (let c = 0; c < ib.numberOfChannels; c++) chans.push(ib.getChannelData(c));
      framer.push(chans);
    };
    node.connect(proc);
    proc.connect(mute);
    mute.connect(ctx.destination);
    return {
      peak: () => framer.takePeak(),
      stop() {
        proc.onaudioprocess = null;
        try { node.disconnect(proc); } catch (_) { /* already gone */ }
        try { proc.disconnect(); mute.disconnect(); } catch (_) { /* already gone */ }
      },
    };
  }

  root.HearthCapture = { tap };
})(globalThis);
