// Room correction (plugin API 1): the web part. A tab in Settings to measure a speaker with a
// microphone, look at the result, fit parametric EQ towards a target curve and apply it to the
// speaker's correction, or import filters made with other tools. The backend does the signal
// processing; Hearth's core plays the sweep under its own limits.
//
// The microphone is this browser's (getUserMedia with every processing switched off) or a live
// input of Hearth (a USB measurement mic on a bridge or the server), recorded by the core.

const PART = 192_000; // samples per uploaded piece (4 s)
let pendingOutput = null; // set by the "Measure" button on the core Correction page
let pendingMatch = false; // opened from Settings → Sonos: show the pair's level match first

/** Mono samples at 48 kHz as base64 16-bit little-endian. */
export function pcm16(samples) {
  const bytes = new Uint8Array(samples.length * 2);
  const view = new DataView(bytes.buffer);
  for (let i = 0; i < samples.length; i++) view.setInt16(i * 2, Math.max(-1, Math.min(1, samples[i])) * 32767, true);
  return toBase64(bytes);
}
export function toBase64(bytes) {
  let s = "";
  for (let i = 0; i < bytes.length; i += 0x8000) s += String.fromCharCode.apply(null, bytes.subarray(i, i + 0x8000));
  return btoa(s);
}
export function fromPcm16(b64) {
  const bin = atob(b64);
  const out = new Float32Array(bin.length >> 1);
  for (let i = 0; i < out.length; i++) {
    let v = bin.charCodeAt(2 * i) | (bin.charCodeAt(2 * i + 1) << 8);
    if (v >= 0x8000) v -= 0x10000;
    out[i] = v / 32768;
  }
  return out;
}

/** Inside the Hearth Android app: the app records (its page is plain HTTP, where a WebView has
 * no getUserMedia), unprocessed, 48 kHz mono. */
const inApp = () => typeof window.HearthApp?.canRecord === "function" && (() => { try { return window.HearthApp.canRecord(); } catch { return false; } })();
const appRecordings = new Map(); // id → resolve / reject
let appRecordingId = 0;
function recordInApp(seconds) {
  if (!window.hearthRecording) {
    window.hearthRecording = (id, json) => {
      const p = appRecordings.get(id);
      if (!p) return;
      appRecordings.delete(id);
      let r;
      try { r = JSON.parse(json); } catch { return p.reject(new Error("the app sent no recording")); }
      if (r.error) return p.reject(new Error(`the app's microphone: ${r.error}`));
      if (r.rate !== 48000) return p.reject(new Error(`the app recorded at ${r.rate} Hz; measuring needs 48 kHz`));
      p.resolve(fromPcm16(r.samples));
    };
  }
  const id = `rec-${++appRecordingId}-${Date.now()}`;
  return new Promise((resolve, reject) => {
    appRecordings.set(id, { resolve, reject });
    try { window.HearthApp.record(seconds, id); } catch (e) { appRecordings.delete(id); reject(e); }
  });
}

/** Record `seconds` from this browser's microphone (or the app's), mono 48 kHz, no processing. */
async function recordBrowser(seconds) {
  // tests (and a simulated room) put their own microphone here
  if (typeof globalThis.__hearthRoomMic === "function") return globalThis.__hearthRoomMic(seconds);
  if (inApp()) return recordInApp(seconds);
  if (!navigator.mediaDevices?.getUserMedia) throw new Error("this browser can't record (it needs HTTPS, or localhost)");
  const stream = await navigator.mediaDevices.getUserMedia({ audio: { echoCancellation: false, noiseSuppression: false, autoGainControl: false, channelCount: 1 } });
  const ctx = new AudioContext({ sampleRate: 48000 });
  if (ctx.sampleRate !== 48000) { stream.getTracks().forEach((t) => t.stop()); ctx.close(); throw new Error("this browser records only at " + ctx.sampleRate + " Hz; measuring needs 48 kHz"); }
  const src = ctx.createMediaStreamSource(stream);
  const proc = ctx.createScriptProcessor(4096, 1, 1);
  const want = Math.round(seconds * 48000);
  const chunks = [];
  let n = 0;
  return new Promise((resolve) => {
    proc.onaudioprocess = (e) => {
      const d = e.inputBuffer.getChannelData(0);
      chunks.push(new Float32Array(d));
      n += d.length;
      if (n >= want) {
        proc.disconnect(); src.disconnect();
        stream.getTracks().forEach((t) => t.stop());
        ctx.close();
        const out = new Float32Array(want);
        let o = 0;
        for (const c of chunks) { out.set(c.subarray(0, Math.min(c.length, want - o)), o); o += c.length; if (o >= want) break; }
        resolve(out);
      }
    };
    src.connect(proc);
    proc.connect(ctx.destination);
  });
}

/** A small response chart: log frequency, dB; curves [{values, cls, label}]. */
function chart(h, freqs, curves, opts = {}) {
  const W = 640, H = 240, L = 36, B = 22;
  const lo = opts.lo || 20, hi = opts.hi || 20000;
  const all = curves.flatMap((c) => c.values.filter((v, i) => v != null && Number.isFinite(v) && freqs[i] >= lo && freqs[i] <= hi));
  let ymin = Math.min(-6, ...all), ymax = Math.max(6, ...all);
  ymin = Math.floor(ymin / 6) * 6; ymax = Math.ceil(ymax / 6) * 6;
  const x = (f) => L + (Math.log10(f / lo) / Math.log10(hi / lo)) * (W - L - 6);
  const y = (d) => 6 + (1 - (d - ymin) / (ymax - ymin)) * (H - B - 6);
  const ns = "http://www.w3.org/2000/svg";
  const svg = document.createElementNS(ns, "svg");
  svg.setAttribute("viewBox", `0 0 ${W} ${H}`);
  svg.setAttribute("class", "rc-chart");
  svg.setAttribute("style", "width: 100%; max-width: 640px; height: auto; display: block; background: var(--bg-raised); border-radius: var(--radius-sm)");
  svg.setAttribute("role", "img");
  svg.setAttribute("aria-label", opts.title || "Frequency response");
  const el = (tag, attrs, text) => { const e = document.createElementNS(ns, tag); for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v); if (text != null) e.textContent = text; svg.append(e); return e; };
  for (const f of [20, 50, 100, 200, 500, 1000, 2000, 5000, 10000, 20000]) {
    if (f < lo || f > hi) continue;
    el("line", { x1: x(f), x2: x(f), y1: 6, y2: H - B, style: "stroke: var(--line); stroke-width: 1" });
    el("text", { x: x(f), y: H - 6, "text-anchor": "middle", style: "fill: var(--text-3); font-size: 10px" }, f >= 1000 ? `${f / 1000}k` : String(f));
  }
  for (let d = ymin; d <= ymax; d += 6) {
    el("line", { x1: L, x2: W - 6, y1: y(d), y2: y(d), style: `stroke: var(--line); stroke-width: ${d === 0 ? 1.5 : 1}` });
    el("text", { x: L - 4, y: y(d) + 3, "text-anchor": "end", style: "fill: var(--text-3); font-size: 10px" }, String(d));
  }
  const colours = { measured: "var(--text-2)", target: "var(--text-3)", predicted: "var(--accent)", spread: "var(--line)", other: "var(--accent)" };
  for (const c of curves) {
    let d = "";
    c.values.forEach((v, i) => {
      if (v == null || !Number.isFinite(v) || freqs[i] < lo || freqs[i] > hi) return;
      d += `${d ? "L" : "M"}${x(freqs[i]).toFixed(1)},${y(Math.max(ymin, Math.min(ymax, v))).toFixed(1)}`;
    });
    el("path", { d, class: `rc-line rc-${c.cls}`, "data-curve": c.cls, style: `fill: none; stroke: ${colours[c.cls] || colours.other}; stroke-width: ${c.cls === "predicted" ? 2.5 : 1.5}${c.cls === "target" ? "; stroke-dasharray: 6 4" : ""}` });
  }
  const legend = h("div", { class: "small muted rc-legend" }, curves.map((c) => h("span", { style: { marginRight: "14px", color: colours[c.cls] || colours.other } }, `— ${c.label}`)));
  return h("div", { class: "rc-chart-box" }, svg, legend);
}

export function activate(hearth) {
  const { h, toast } = hearth.ui;
  const be = (path, opts) => hearth.backend(path, opts);

  // the core Correction page: "Measure" opens this tab on that speaker
  hearth.slots.add("correction.actions", ({ output }) =>
    h("button", { class: "btn small", "data-action": "rc-measure", onclick: () => { pendingOutput = output; location.hash = "#/settings/p-roomcorrection-main"; } }, "Measure…"));

  // Settings → Sonos, a stereo pair's speaker levels: "Match by measuring" opens this tab there
  // (a Hearth from before this slot doesn't know it: the rest of the plugin works anyway)
  try {
    hearth.slots.add("sonos.pair.actions", ({ output }) =>
      h("button", { class: "btn ghost small", "data-action": "rc-match-open", onclick: () => { pendingOutput = output; pendingMatch = true; location.hash = "#/settings/p-roomcorrection-main"; } }, "Match by measuring…"));
  } catch { /* older Hearth */ }

  hearth.settings.tab({
    title: "Room correction",
    group: "speakers",
    async render(view) {
      const [info, outputs, inputs] = await Promise.all([be("info"), hearth.api("/outputs").catch(() => []), hearth.api("/inputs").catch(() => [])]);
      const outs = (Array.isArray(outputs) ? outputs : outputs.outputs || []).filter((o) => o.enabled !== false);
      const ins = (Array.isArray(inputs) ? inputs : inputs.inputs || []).filter((i) => !i.protected);
      const st = { output: pendingOutput && outs.some((o) => o.id === pendingOutput) ? pendingOutput : outs[0]?.id, fit: null, imported: null };
      pendingOutput = null;
      if (!st.output) { view.replaceChildren(h("p", { class: "muted" }, "No speakers.")); return; }
      const name = () => outs.find((o) => o.id === st.output)?.name || st.output;
      // network speakers (Sonos, UPnP, Cast, Home Assistant…) start seconds after they're told to
      // play: record longer, so the end of the sweep isn't cut off
      const extraSeconds = (id) => (["local", "endpoint", "browser", "null"].includes(outs.find((o) => o.id === id)?.kind) ? 0 : 5);

      // ---- 1. measuring
      const outSel = h("select", { class: "rc-output", "aria-label": "Speaker" }, outs.map((o) => h("option", { value: o.id, selected: o.id === st.output }, o.name)));
      const chanSel = h("select", { class: "rc-channel", "aria-label": "Channel" }, [["left", "Left"], ["right", "Right"], ["both", "Both"]].map(([v, l]) => h("option", { value: v }, l)));
      const micSel = h("select", { class: "rc-mic", "aria-label": "Microphone" },
        h("option", { value: "browser" }, inApp() ? "This phone's microphone (the Hearth app)" : "This browser's microphone"),
        ins.map((i) => h("option", { value: `input:${i.id}` }, `${i.name}${i.device ? ` (${i.device})` : ""}`)));
      const level = h("input", { type: "number", class: "rc-level", min: -60, max: info.max_level_db, step: 1, value: info.level_db, style: { width: "5em" } });
      const pos = h("input", { type: "number", class: "rc-position", min: 1, max: 99, value: 1, style: { width: "4em" } });
      const confirmBox = h("input", { type: "checkbox", class: "rc-confirm" });
      const status = h("div", { class: "small rc-status", role: "status" });
      const measureBtn = h("button", { class: "btn", "data-action": "rc-start" }, "Measure");
      const listBox = h("div", { class: "rc-list" });
      const curveBox = h("div", { class: "rc-curves" });

      const say = (t, warn) => { status.textContent = t; status.classList.toggle("error-text", !!warn); };

      /** One measurement of `channel` on the picked speaker, with the picked mic; the result. */
      async function measureOnce(channel, sayer, label = "") {
        const lvl = Math.min(Number(level.value), info.max_level_db);
        const mic = micSel.value;
        const side = channel === "both" ? "" : `the ${channel} side `;
        let rec = null;
        if (mic === "browser") {
          sayer(`Recording ${side}… the sweep plays in a moment.`);
          rec = recordBrowser(info.record_seconds + extraSeconds(st.output) + 2);
          rec.catch(() => {}); // a refusal is reported where it's awaited, below
          await new Promise((r) => setTimeout(r, 300));
        }
        const m = await be("measure", { method: "POST", body: { output: st.output, channel, level_db: lvl, confirm: true, mic, position: Number(pos.value) || 1, extra_seconds: extraSeconds(st.output), label } });
        sayer(`Sweep playing on ${name()}${channel === "both" ? "" : `, ${channel} side`} (${m.sweep_seconds.toFixed(0)} s)…`);
        let result;
        if (rec) {
          const samples = await rec;
          sayer("Analysing…");
          for (let i = 0, part = 0; i < samples.length; i += PART, part++) {
            await be(`measure/${m.id}/part`, { method: "POST", body: { part, samples: pcm16(samples.subarray(i, i + PART)) } });
          }
          result = await be(`measure/${m.id}/analyse`, { method: "POST", body: {} });
        } else {
          const until = Date.now() + (m.record_seconds + 20) * 1000;
          do {
            await new Promise((r) => setTimeout(r, 1000));
            result = await be(`measure/${m.id}/analyse`, { method: "POST", body: {} });
          } while (result.state === "recording" && Date.now() < until);
        }
        if (result.state !== "done") throw new Error(result.error || "the measurement didn't finish");
        return result;
      }

      async function runMeasure() {
        if (!confirmBox.checked) { say("Confirm the level first: the speaker plays a sweep.", true); return; }
        measureBtn.disabled = true;
        try {
          const result = await measureOnce(chanSel.value, say);
          confirmBox.checked = false; // the next sweep is confirmed again
          pos.value = String((Number(pos.value) || 1) + 1);
          say(`Measured position ${result.position}: direct sound after ${result.delay_ms.toFixed(1)} ms, ${result.snr_db.toFixed(0)} dB above the noise.${(result.warnings || []).length ? " " + result.warnings.join("; ") : ""}`, (result.warnings || []).length > 0);
          await loadList();
        } catch (e) {
          say(e.message, true);
        } finally {
          measureBtn.disabled = false;
          confirmBox.checked = false;
        }
      }
      measureBtn.addEventListener("click", runMeasure);

      // ---- 1b. a Sonos stereo pair: match its sides (level match plan)
      const matchBox = h("div", { class: "rc-match" });
      const matchStatus = h("div", { class: "small rc-match-status", role: "status" });
      const matchLog = h("ol", { class: "small rc-match-log" });
      const sayM = (t, warn) => { matchStatus.textContent = t; matchStatus.classList.toggle("error-text", !!warn); };
      const fmtDb = (d) => `${Math.abs(d).toFixed(1)} dB`;
      const louder = (d) => (Math.abs(d) <= 0.5 ? "both sides equally loud" : `the ${d > 0 ? "left" : "right"} side ${fmtDb(d)} louder`);
      const undoBtn = h("button", { class: "btn ghost small", "data-action": "rc-match-undo", hidden: true, onclick: async () => {
        const b = st.matchBefore;
        if (!b) return;
        try { await be("pair/levels", { method: "PUT", body: { output: b.output, left: b.left, right: b.right } }); sayM(`Back to before: left ${b.left}, right ${b.right}.`); undoBtn.hidden = true; } catch (e) { sayM(e.message, true); }
      } }, "Back to before");
      async function runMatch(btn) {
        if (!confirmBox.checked) { sayM("Confirm the level first (above): both speakers play sweeps.", true); return; }
        btn.disabled = true;
        undoBtn.hidden = true;
        matchLog.replaceChildren();
        const out = st.output;
        const note = (t) => matchLog.append(h("li", {}, t));
        try {
          const p = await be(`pair?output=${encodeURIComponent(out)}`);
          if (!p.pair || !p.levels) throw new Error("this speaker isn't a Sonos stereo pair any more");
          st.matchBefore = { output: out, ...p.levels };
          let lv = { ...p.levels };
          const sides = { left: await measureOnce("left", sayM, "level match"), right: null };
          sides.right = await measureOnce("right", sayM, "level match");
          let c = await be("levels/compare", { method: "POST", body: { left: sides.left.id, right: sides.right.id } });
          const history = [{ left: lv.left, right: lv.right, diff_db: c.diff_db }];
          note(`Left ${lv.left}, right ${lv.right}: ${louder(c.diff_db)}.`);
          for (;;) {
            const n = await be("levels/next", { method: "POST", body: { history } });
            if (n.action !== "try") {
              if (n.left !== lv.left || n.right !== lv.right) await be("pair/levels", { method: "PUT", body: { output: out, left: n.left, right: n.right } });
              const msg = `Left ${n.left}, right ${n.right}: ${louder(n.diff_db)}.`;
              sayM(n.action === "done" ? `Done. ${msg}` : `Stopped: ${n.why}. Kept the closest: ${msg}`, n.action !== "done");
              break;
            }
            const side = n.left !== lv.left ? "left" : "right";
            await be("pair/levels", { method: "PUT", body: { output: out, left: n.left, right: n.right } });
            lv = { left: n.left, right: n.right };
            sides[side] = await measureOnce(side, sayM, "level match");
            c = await be("levels/compare", { method: "POST", body: { left: sides.left.id, right: sides.right.id } });
            history.push({ left: lv.left, right: lv.right, diff_db: c.diff_db });
            note(`${side === "left" ? "Left" : "Right"} turned to ${lv[side]}: ${louder(c.diff_db)}.`);
          }
          undoBtn.hidden = false;
          await loadList();
        } catch (e) {
          sayM(e.message, true);
        } finally {
          btn.disabled = false;
          confirmBox.checked = false;
        }
      }
      async function paintMatch() {
        const out = st.output;
        const p = await be(`pair?output=${encodeURIComponent(out)}`).catch(() => ({}));
        if (out !== st.output) return;
        if (!p.pair || !p.levels) { matchBox.replaceChildren(); return; }
        const btn = h("button", { class: "btn", "data-action": "rc-match" }, "Match left and right");
        btn.addEventListener("click", () => runMatch(btn));
        matchBox.replaceChildren(
          h("h3", {}, "Match left and right"),
          h("p", { class: "small muted", style: { maxWidth: "680px" } },
            `${p.pair.name} is a Sonos stereo pair (now left ${p.levels.left}, right ${p.levels.right}). Hearth measures each side from your seat and turns the louder one down until both sound equally loud, measuring again to check. Hold the phone still at your seat the whole time (about a minute), keep the room quiet, and make sure nothing else plays on the pair. Confirm the level above first.`),
          h("div", { class: "corr-row" }, btn, undoBtn), matchStatus, matchLog);
      }

      // ---- 2. calibration of the measurement mic
      const calStatus = h("span", { class: "small muted rc-cal-status" });
      const calFile = h("input", { type: "file", accept: ".txt,.cal,.frd,text/plain", class: "rc-cal-file" });
      const paintCal = async () => {
        const c = await be("calibration").catch(() => ({}));
        calStatus.textContent = c.points ? `${c.name || "Calibration"}: ${c.points} points` : "No calibration file: the mic is taken as flat.";
      };
      calFile.addEventListener("change", async () => {
        const f = calFile.files[0];
        if (!f) return;
        try { await be("calibration", { method: "PUT", body: { text: await f.text(), name: f.name } }); toast("Calibration saved"); } catch (e) { toast(e.message); }
        paintCal();
      });

      // ---- 3. the measurements of this speaker
      async function loadList() {
        const rows = await be(`measurements?output=${encodeURIComponent(st.output)}`);
        const done = rows.filter((r) => r.state === "done");
        listBox.replaceChildren(done.length
          ? h("div", { class: "rc-rows" }, done.map((r) => h("label", { class: "device-row rc-row", "data-id": r.id },
            h("input", { type: "checkbox", class: "rc-pick", value: r.id, checked: true, "data-channel": r.channel }),
            h("div", { class: "grow" }, h("b", {}, `Position ${r.position} · ${r.channel}`), h("div", { class: "small muted" }, `${new Date(r.created * 1000).toLocaleString()} · ${r.mic === "browser" ? "browser mic" : r.mic.slice(6)}${r.calibrated ? " · calibrated" : ""} · ${Math.round(r.snr_db)} dB S/N`)),
            h("button", { class: "btn ghost small", "data-action": "rc-delete", onclick: async (e) => { e.preventDefault(); await be(`measurements/${r.id}`, { method: "DELETE" }); loadList(); } }, "Delete"))))
          : h("p", { class: "muted rc-none" }, "No measurements of this speaker yet."));
        await paintCurves();
      }
      const picked = () => [...listBox.querySelectorAll(".rc-pick")].filter((c) => c.checked).map((c) => ({ id: Number(c.value), channel: c.dataset.channel }));
      async function paintCurves() {
        const ids = picked();
        if (!ids.length) { curveBox.replaceChildren(); return; }
        const ms = await Promise.all(ids.map((x) => be(`measurements/${x.id}`)));
        curveBox.replaceChildren(chart(h, ms[0].freqs, ms.map((m) => ({ values: m.db, cls: "other", label: `Position ${m.position} (${m.channel})` })), { title: "Measurements" }));
      }
      listBox.addEventListener("change", paintCurves);

      // ---- 4. target and fitting
      const tSel = h("select", { class: "rc-target", "aria-label": "Target" }, info.targets.map((t, i) => h("option", { value: String(i) }, t.name)));
      const tilt = h("input", { type: "number", class: "rc-tilt", step: 0.1, value: -1, style: { width: "5em" } });
      const bass = h("input", { type: "number", class: "rc-bass", step: 0.5, value: 0, style: { width: "5em" } });
      const treble = h("input", { type: "number", class: "rc-treble", step: 0.5, value: 0, style: { width: "5em" } });
      const custom = h("textarea", { class: "rc-custom", rows: 3, placeholder: "20 3\n200 0\n20000 -3", style: { width: "14em" } });
      const fLo = h("input", { type: "number", class: "rc-flo", value: info.fit.f_lo, min: 20, max: 20000, style: { width: "6em" } });
      const fHi = h("input", { type: "number", class: "rc-fhi", value: info.fit.f_hi, min: 20, max: 20000, style: { width: "6em" } });
      const nBands = h("input", { type: "number", class: "rc-nbands", value: info.fit.max_bands, min: 1, max: 20, style: { width: "4em" } });
      const boost = h("input", { type: "number", class: "rc-boost", value: info.fit.max_boost_db, min: 0, max: 6, step: 0.5, style: { width: "4em" } });
      const fitBox = h("div", { class: "rc-fit" });
      const targetOf = () => {
        const t = { ...info.targets[Number(tSel.value)] };
        delete t.name;
        if (t.kind === "tilt") t.db_per_decade = Number(tilt.value);
        if (t.kind === "custom") t.points = custom.value.split(/\n/).map((l) => l.trim().split(/[\s,;]+/).map(Number)).filter((p) => p.length >= 2 && p.every(Number.isFinite)).map((p) => [p[0], p[1]]);
        return t;
      };
      async function runFit() {
        const ids = picked();
        if (!ids.length) { toast("Choose measurements first"); return; }
        const channels = [...new Set(ids.map((x) => x.channel))];
        if (channels.length > 1) { toast("Fit one channel at a time: choose measurements of the same channel"); return; }
        try {
          st.fit = await be("fit", { method: "POST", body: { ids: ids.map((x) => x.id), target: targetOf(), extras: { bass_db: Number(bass.value) || 0, treble_cut_db: Number(treble.value) || 0 }, options: { f_lo: Number(fLo.value), f_hi: Number(fHi.value), max_bands: Number(nBands.value), max_boost_db: Number(boost.value) } } });
          st.fit.channel = channels[0];
          st.fit.ids = ids.map((x) => x.id);
          paintFit();
        } catch (e) { toast(e.message); }
      }
      function paintFit() {
        const f = st.fit;
        fitBox.replaceChildren(
          chart(h, f.freqs, [{ values: f.measured, cls: "measured", label: "Measured" }, { values: f.target, cls: "target", label: "Target" }, { values: f.predicted, cls: "predicted", label: "With correction" }], { title: "Correction preview" }),
          h("p", { class: "small muted rc-error" }, `Off the target by ${f.error_before_db.toFixed(1)} dB (RMS, ${f.options.f_lo}–${f.options.f_hi} Hz) before, ${f.error_after_db.toFixed(1)} dB with these ${f.bands.length} bands.`),
          h("table", { class: "rc-bands small" }, h("tr", {}, h("th", {}, "Frequency"), h("th", {}, "Gain"), h("th", {}, "Q"), h("th", {})),
            f.bands.map((b, i) => h("tr", { "data-band": i }, h("td", {}, `${b.freq.toFixed(1)} Hz`), h("td", {}, `${b.gain_db.toFixed(1)} dB`), h("td", {}, b.q.toFixed(2)),
              h("td", {}, h("button", { class: "btn ghost small", onclick: () => { f.bands.splice(i, 1); paintFit(); } }, "Remove"))))),
          h("button", { class: "btn", "data-action": "rc-apply", onclick: applyFit }, `Apply to ${name()} (${f.channel})`));
      }
      async function applyFit() {
        const f = st.fit;
        try {
          await be("apply", { method: "POST", body: { output: st.output, bands: f.bands.map((b) => ({ ...b, channel: f.channel })), target: info.targets[Number(tSel.value)].name, measurement_id: f.ids[0], replace: true } });
          toast(`Correction applied to ${name()}: measure again to check it`);
        } catch (e) { toast(e.message); }
      }

      // ---- 5. importing
      const impText = h("textarea", { class: "rc-import-text", rows: 4, placeholder: "Preamp: -6 dB\nFilter 1: ON PK Fc 63 Hz Gain -5 dB Q 4", style: { width: "100%", maxWidth: "560px" } });
      const impFile = h("input", { type: "file", class: "rc-import-file", accept: ".txt,.wav,.zip" });
      const impBox = h("div", { class: "rc-import" });
      async function importText(text) {
        try {
          st.imported = await be("import/text", { method: "POST", body: { text } });
          const p = st.imported;
          impBox.replaceChildren(
            chart(h, p.freqs, Object.entries(p.response).map(([ch, v]) => ({ values: v, cls: "other", label: ch === "both" ? "Filters" : `Filters (${ch})` })), { title: "Imported filters" }),
            h("p", { class: "small muted rc-import-summary" }, `${p.bands.length} filters${p.preamp_db ? `, preamp ${p.preamp_db} dB (Hearth sets its own headroom)` : ""}${p.skipped.length ? `; ${p.skipped.length} lines not understood` : ""}.`),
            h("button", { class: "btn", "data-action": "rc-import-apply", onclick: async () => {
              try { await be("apply", { method: "POST", body: { output: st.output, bands: p.bands, imported: true, replace: true } }); toast(`Filters applied to ${name()}`); } catch (e) { toast(e.message); }
            } }, `Apply to ${name()}`));
        } catch (e) { impBox.replaceChildren(h("p", { class: "error-text rc-import-error" }, e.message)); }
      }
      impText.addEventListener("change", () => impText.value.trim() && importText(impText.value));
      impFile.addEventListener("change", async () => {
        const f = impFile.files[0];
        if (!f) return;
        if (/\.txt$/i.test(f.name)) { importText(await f.text()); return; }
        try {
          const bytes = new Uint8Array(await f.arrayBuffer());
          if (bytes.length > 24 << 20) throw new Error("the file is bigger than 24 MB");
          const token = Math.random().toString(36).slice(2, 12);
          for (let i = 0, part = 0; i < bytes.length; i += 600_000, part++) {
            await be(`upload/${token}/part`, { method: "POST", body: { part, data: toBase64(bytes.subarray(i, i + 600_000)) } });
          }
          const r = await be("import/fir", { method: "POST", body: { token, name: f.name, output: st.output } });
          impBox.replaceChildren(h("p", { class: "small rc-fir-done" }, `Filter ${r.name} (${r.rate} Hz, ${r.channels === 1 ? "mono" : "stereo"}) installed on ${name()}${r.note ? ` — ${r.note}` : ""}.`));
        } catch (e) { impBox.replaceChildren(h("p", { class: "error-text rc-import-error" }, e.message)); }
      });

      outSel.addEventListener("change", () => { st.output = outSel.value; st.fit = null; fitBox.replaceChildren(); loadList(); paintMatch(); });

      const row = (...kids) => h("div", { class: "corr-row" }, ...kids);
      view.replaceChildren(
        h("p", { class: "muted", style: { marginTop: 0, maxWidth: "680px" } }, "Measure a speaker where you listen, then let Hearth correct it towards a target. Measure several positions around your seat; they're averaged. The result goes into the speaker's correction (its page in Settings → Speakers), where you can switch it off to compare."),
        h("h3", {}, "Measure"),
        row(h("span", {}, "Speaker"), outSel, h("span", {}, "Channel"), chanSel),
        row(h("span", {}, "Microphone"), micSel, h("span", {}, "Position"), pos),
        row(h("span", {}, "Level (dBFS)"), level, h("label", { class: "small" }, confirmBox, ` I turned the amplifier down; play the sweep at this level (Hearth never goes above ${info.max_level_db} dBFS).`)),
        row(measureBtn), status,
        matchBox,
        row(h("span", {}, "Calibration"), calFile, calStatus),
        h("h3", {}, "Measurements"), listBox, curveBox,
        h("h3", {}, "Target and correction"),
        row(h("span", {}, "Target"), tSel, h("span", { class: "small" }, "tilt dB/decade"), tilt, h("span", { class: "small" }, "own points"), custom),
        row(h("span", { class: "small" }, "Bass lift dB"), bass, h("span", { class: "small" }, "Treble cut dB"), treble),
        row(h("span", { class: "small" }, "Correct from"), fLo, h("span", { class: "small" }, "to (Hz)"), fHi, h("span", { class: "small" }, "bands"), nBands, h("span", { class: "small" }, "largest boost dB"), boost),
        row(h("button", { class: "btn", "data-action": "rc-fit", onclick: runFit }, "Calculate correction")), fitBox,
        h("h3", {}, "Import filters"),
        h("p", { class: "small muted" }, "Parametric EQ from REW, Equalizer APO or AutoEQ (paste it, or a .txt), or an impulse response for convolution: a WAV, a zip with one per sample rate, or a zip with a convolver .cfg."),
        impText, row(impFile), impBox);
      paintCal();
      loadList();
      paintMatch().then(() => { if (pendingMatch && matchBox.firstChild) matchBox.scrollIntoView?.({ block: "start" }); pendingMatch = false; });
    },
  });
}
