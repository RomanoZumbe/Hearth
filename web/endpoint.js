// "This Browser": the web app as a Hearth speaker.
//
// Speaks the Hearth endpoint protocol (HEP, see src/proto.rs) over a WebSocket to
// /api/endpoint: one binary message per frame, `u8 type | payload`, little-endian. The server
// sends 24-bit audio stamped with the server-clock time at which it must be *heard*; this
// module syncs to the server clock and schedules the audio with Web Audio so it is.
//
// Engine: scheduled AudioBufferSourceNodes (works over plain http, no AudioWorklet needed).
// Consecutive chunks are placed back to back in frame units, so there are no gaps; only the
// first chunk after a start, flush or hard correction is placed by the clock. Drift between
// the sound card and the server clock is corrected with tiny playbackRate changes (±0.05 %,
// inaudible); errors above 20 ms are fixed at once (skip or wait).
//
// Everything that touches the browser (AudioContext, WebSocket, clocks) is passed in, so the
// tests can drive it with fakes (tests/ui/webplayer.mjs).

const T = { HELLO: 1, WELCOME: 2, TIMEREQ: 3, TIMERESP: 4, CONFIGURE: 5, AUDIO_F32: 6, FLUSH: 7, PING: 8, AUDIO_S16: 12, AUDIO_S24: 13, AUDIO_FLAC: 14, STATUS: 15 };
export const PROTOCOL = 1;
const HARD_S = 0.020; // errors above this are fixed at once
const SOFT_ON_S = 0.001; // start gliding above this
const SOFT_OFF_S = 0.00025; // stop gliding below this
const MAX_RATE_DEV = 0.0005; // ±0.05 % playback rate
const START_MARGIN_S = 0.03; // never schedule closer to "now" than this

// ---------------------------------------------------------------- frames

const enc = new TextEncoder();
const dec = new TextDecoder();

export function frame(type, payload) {
  const p = payload || new Uint8Array(0);
  const b = new Uint8Array(1 + p.length);
  b[0] = type;
  b.set(p, 1);
  return b;
}
export const jsonFrame = (type, obj) => frame(type, enc.encode(JSON.stringify(obj)));
function i64Frame(type, ...vals) {
  const b = new Uint8Array(8 * vals.length);
  const v = new DataView(b.buffer);
  vals.forEach((x, i) => v.setBigInt64(8 * i, BigInt(Math.round(x)), true));
  return frame(type, b);
}

/// Parse a server message. Audio is returned as raw bytes; `decodeAudio` turns it into samples.
export function parse(buf) {
  const b = buf instanceof Uint8Array ? buf : new Uint8Array(buf);
  if (!b.length) return null;
  const v = new DataView(b.buffer, b.byteOffset, b.byteLength);
  const num = (at) => Number(v.getBigInt64(at, true));
  switch (b[0]) {
    case T.WELCOME: return { type: "welcome", ...JSON.parse(dec.decode(b.subarray(1))) };
    case T.TIMERESP: return { type: "timeresp", t1: num(1), t2: num(9), t3: num(17) };
    case T.CONFIGURE: return { type: "configure", rate: v.getUint32(1, true), channels: v.getUint16(5, true) };
    case T.FLUSH: return { type: "flush" };
    case T.PING: return { type: "ping" };
    case T.AUDIO_F32: case T.AUDIO_S16: case T.AUDIO_S24: case T.AUDIO_FLAC:
      return { type: "audio", format: b[0], playAt: num(1), data: b.subarray(9) };
    default: return { type: "other", code: b[0] };
  }
}

/// Interleaved audio bytes → one Float32Array per channel.
export function decodeAudio(format, data, channels) {
  const bytes = format === T.AUDIO_S24 ? 3 : format === T.AUDIO_S16 ? 2 : 4;
  const frames = Math.floor(data.length / (bytes * channels));
  const out = Array.from({ length: channels }, () => new Float32Array(frames));
  const v = new DataView(data.buffer, data.byteOffset, data.byteLength);
  let at = 0;
  for (let f = 0; f < frames; f++) {
    for (let c = 0; c < channels; c++) {
      let s;
      if (bytes === 3) {
        const x = data[at] | (data[at + 1] << 8) | (data[at + 2] << 16);
        s = (x << 8 >> 8) / 8388608; // sign-extend 24 → 32 bit
      } else if (bytes === 2) s = v.getInt16(at, true) / 32768;
      else s = v.getFloat32(at, true);
      out[c][f] = s;
      at += bytes;
    }
  }
  return out;
}

// ---------------------------------------------------------------- FLAC (WebCodecs)

/// FLAC stream header for WebCodecs: "fLaC" + a STREAMINFO block. The server sends bare
/// frames (24-bit, variable block size, see src/flac.rs), so the header is made up from
/// Configure: block sizes 16..65535, unknown frame sizes, length and MD5.
export function flacDescription(rate, channels) {
  const b = new Uint8Array(4 + 4 + 34);
  b.set([0x66, 0x4c, 0x61, 0x43], 0); // fLaC
  b.set([0x80, 0, 0, 34], 4); // last metadata block, type 0 (STREAMINFO), 34 bytes
  const si = b.subarray(8);
  si[0] = 0; si[1] = 16; // min block size
  si[2] = 0xff; si[3] = 0xff; // max block size
  // min/max frame size: 0 (unknown), 6 bytes
  // 20 bits rate | 3 bits channels-1 | 5 bits bits-1 | 36 bits total samples (0)
  si[10] = (rate >> 12) & 0xff;
  si[11] = (rate >> 4) & 0xff;
  si[12] = ((rate & 0x0f) << 4) | (((channels - 1) & 7) << 1) | ((23 >> 4) & 1);
  si[13] = (23 & 0x0f) << 4;
  return b;
}

/// Whether this browser decodes FLAC with WebCodecs.
export async function flacSupported(AD = globalThis.AudioDecoder) {
  if (typeof AD !== "function" || typeof AD.isConfigSupported !== "function") return false;
  try {
    const r = await AD.isConfigSupported({ codec: "flac", sampleRate: 48000, numberOfChannels: 2, description: flacDescription(48000, 2) });
    return !!r?.supported;
  } catch { return false; }
}

/// Decodes FLAC frames off the main path; `onAudio(playAt, planar)` gets them in order.
export class FlacStream {
  constructor(AD, onAudio, onError) {
    this.AD = AD;
    this.onAudio = onAudio;
    this.onError = onError;
    this.dec = null;
    // Play times of frames being decoded, in order. Outputs come back one per frame and in
    // order; their timestamps can't be used, since decoders recompute them from durations.
    this.playAts = [];
    this.rate = 0;
    this.channels = 0;
  }
  configure(rate, channels) {
    if (this.dec && rate === this.rate && channels === this.channels) return;
    this.close();
    this.rate = rate;
    this.channels = channels;
    this.dec = new this.AD({
      output: (d) => this.output(d),
      error: (e) => { this.dec = null; this.onError?.(e); },
    });
    this.dec.configure({ codec: "flac", sampleRate: rate, numberOfChannels: channels, description: flacDescription(rate, channels) });
  }
  decode(playAt, data) {
    if (!this.dec || this.dec.state !== "configured") return;
    this.playAts.push(playAt);
    try { this.dec.decode(new EncodedAudioChunk({ type: "key", timestamp: Math.round(playAt / 1000), data })); } catch (e) { this.onError?.(e); }
  }
  output(d) {
    const playAt = this.playAts.shift();
    try {
      if (playAt === undefined) return; // flushed meanwhile
      const planar = [];
      for (let c = 0; c < d.numberOfChannels; c++) {
        const a = new Float32Array(d.numberOfFrames);
        d.copyTo(a, { planeIndex: c, format: "f32-planar" });
        planar.push(a);
      }
      this.onAudio(playAt, planar);
    } finally { d.close?.(); }
  }
  /// Drop what's still being decoded (seek, stop).
  flush() {
    this.playAts = [];
    if (this.dec && this.dec.state === "configured") {
      try { this.dec.reset(); } catch { /* closed */ }
      const { rate, channels } = this;
      this.dec = null;
      if (rate) this.configure(rate, channels);
    }
  }
  close() {
    this.playAts = [];
    if (this.dec) try { this.dec.close(); } catch { /* closed */ }
    this.dec = null;
  }
}

// ---------------------------------------------------------------- clock sync

/// Server clock from local clock (both in ns). Each exchange gives an offset estimate whose
/// error is at most half its round trip; the one with the smallest round trip among recent
/// exchanges wins. A slow linear fit over good exchanges tracks the drift between the two
/// clocks, so the chosen exchange can be a few seconds old without going stale.
export class ClockSync {
  constructor() {
    this.samples = []; // recent {t, offset, rtt}
    this.good = []; // best of each window, for the drift fit
    this.best = null;
    this.drift = 0; // ns per ns
    this.count = 0;
  }
  get ready() { return !!this.best; }
  add(t1, t2, t3, t4) {
    // Browsers coarsen performance.now() (100 µs in Chrome, 1 ms in Firefox), so a fast round
    // trip can come out slightly negative; that's still a good sample.
    let rtt = t4 - t1 - (t3 - t2);
    if (!(rtt >= -2e6)) return;
    rtt = Math.max(0, rtt);
    const s = { t: (t1 + t4) / 2, offset: (t2 - t1 + (t3 - t4)) / 2, rtt };
    this.count++;
    this.samples.push(s);
    if (this.samples.length > 8) this.samples.shift();
    this.best = this.samples.reduce((a, b) => (b.rtt < a.rtt + 1e5 * ((b.t - a.t) / 1e9) ? b : a)); // newer wins near-ties
    if (this.count % 4 === 0) {
      this.good.push(this.best);
      while (this.good.length && s.t - this.good[0].t > 300e9) this.good.shift();
      this.fitDrift();
    }
  }
  fitDrift() {
    const g = [...new Map(this.good.map((x) => [x.t, x])).values()];
    if (g.length < 4 || g[g.length - 1].t - g[0].t < 20e9) return;
    const mt = g.reduce((a, x) => a + x.t, 0) / g.length, mo = g.reduce((a, x) => a + x.offset, 0) / g.length;
    let num = 0, den = 0;
    for (const x of g) { num += (x.t - mt) * (x.offset - mo); den += (x.t - mt) ** 2; }
    if (den > 0) this.drift = Math.max(-300e-6, Math.min(300e-6, num / den));
  }
  /// Server time (ns) for a local time (ns).
  toServer(local) { return local + this.best.offset + this.drift * (local - this.best.t); }
  toLocal(server) { return server - this.best.offset - this.drift * (server - this.best.offset - this.best.t); }
  get uncertaintyMs() { return this.best ? this.best.rtt / 2e6 : null; }
}

// ---------------------------------------------------------------- scheduler

/// Plays chunks so their first frame is heard at their server play time.
export class Scheduler {
  /// `ctx`: an AudioContext (or fake); `clock`: ClockSync; `nowNs()`: local clock in ns, the
  /// same one `ctx.getOutputTimestamp().performanceTime` (ms) uses.
  constructor(ctx, clock, nowNs) {
    this.ctx = ctx;
    this.clock = clock;
    this.nowNs = nowNs;
    this.out = ctx.createGain();
    this.out.connect(ctx.destination);
    this.rate = 0;
    this.channels = 0;
    this.nodes = []; // {src, end}
    this.next = null; // {ctx: context time, server: play time (ns)} where the next chunk continues
    this.smooth = 0;
    this.gliding = false;
    this.stats = { dropouts: 0, dropout_ms: 0, hard: 0, settled: 0, chunks: 0 };
    this.settleUntil = 0; // context time: hard corrections before this are settling, not dropouts
    this.lastMap = null;
    this.lastErr = null;
  }

  configure(rate, channels) {
    if (rate !== this.rate || channels !== this.channels) this.flush();
    this.rate = rate;
    this.channels = channels;
  }

  /// Context time (s) at which a server time (ns) is heard. Uses the output timestamp: when a
  /// context time reaches the speaker, in performance.now() milliseconds.
  ctxTimeFor(serverNs) {
    const localMs = this.clock.toLocal(serverNs) / 1e6;
    const ts = this.outputTimestamp();
    return ts.contextTime + (localMs - ts.performanceTime) / 1000;
  }
  outputTimestamp() {
    const ts = this.ctx.getOutputTimestamp?.();
    if (ts && ts.performanceTime > 0) {
      // When the output starts, browsers revise its latency: the mapping jumps once. Audio
      // already placed by the old one is then off; fixing that is settling, not a dropout.
      const map = ts.contextTime - ts.performanceTime / 1000;
      if (this.lastMap !== null && Math.abs(map - this.lastMap) > 0.005) this.settleUntil = this.ctx.currentTime + 3;
      this.lastMap = map;
      return ts;
    }
    // No output timestamps (older Safari): assume "now" plus the reported output latency.
    return { contextTime: this.ctx.currentTime - (this.ctx.outputLatency || this.ctx.baseLatency || 0), performanceTime: this.nowNs() / 1e6 };
  }

  /// Audio for `playAt` (server ns); `planar`: Float32Array per channel.
  push(playAt, planar) {
    if (!this.rate || !this.clock.ready || !planar.length) return;
    const frames = planar[0].length;
    if (!frames) return;
    const chunkS = frames / this.rate;
    const ctx = this.ctx;
    this.prune();
    if (ctx.state !== "running") { this.next = null; return; } // blocked or suspended: can't play
    const target = this.ctxTimeFor(playAt);
    const continuous = this.next && Math.abs(playAt - this.next.server) < 2e6; // ≤ 2 ms gap in the stream
    let when, skip = 0, aligned = continuous;
    if (continuous) {
      when = this.next.ctx;
      const err = when - target; // > 0: we'd be late
      this.lastErr = err;
      if (Math.abs(err) > HARD_S) {
        // Late: skip ahead; early: wait (a gap). Both are heard, so both count, except while the
        // output is still settling right after it started.
        this.stats.hard++;
        if (ctx.currentTime < this.settleUntil) this.stats.settled++;
        else this.drop(Math.abs(err));
        aligned = false;
        when = target;
        this.smooth = 0;
        this.gliding = false;
      } else {
        this.smooth = this.smooth * 0.95 + err * 0.05;
        if (Math.abs(this.smooth) > SOFT_ON_S) this.gliding = true;
        else if (Math.abs(this.smooth) < SOFT_OFF_S) this.gliding = false;
      }
    } else {
      when = target;
      this.smooth = 0;
      this.gliding = false;
      this.settleUntil = Math.max(this.settleUntil, ctx.currentTime + 2); // a fresh start settles
    }
    const earliest = ctx.currentTime + START_MARGIN_S;
    if (when < earliest) {
      // Too late for (part of) this chunk: skip the frames whose time has passed.
      const lateS = earliest - when;
      skip = Math.min(frames, Math.ceil(lateS * this.rate));
      if (aligned) this.drop(skip / this.rate);
      when = earliest;
      if (skip >= frames) { this.next = null; return; } // the next chunk starts afresh
    }
    // Late → play a touch faster, early → slower, until the error is gone.
    const rate = this.gliding ? 1 + Math.max(-MAX_RATE_DEV, Math.min(MAX_RATE_DEV, this.smooth * 0.5)) : 1;
    const n = frames - skip;
    const buf = ctx.createBuffer(this.channels, n, this.rate);
    for (let c = 0; c < this.channels; c++) {
      const src = planar[Math.min(c, planar.length - 1)];
      buf.copyToChannel(skip ? src.subarray(skip) : src, c);
    }
    const node = ctx.createBufferSource();
    node.buffer = buf;
    node.playbackRate.value = rate;
    node.connect(this.out);
    node.playAt = playAt + (skip / this.rate) * 1e9; // server time of its first frame (for tests and status)
    node.start(when);
    const dur = n / this.rate / rate;
    this.nodes.push({ node, start: when, end: when + dur });
    this.next = { ctx: when + dur, server: playAt + chunkS * 1e9 };
    this.stats.chunks++;
  }

  drop(seconds) {
    this.stats.dropouts++;
    this.stats.dropout_ms += seconds * 1000;
  }

  prune() {
    const t = this.ctx.currentTime;
    while (this.nodes.length && this.nodes[0].end < t - 0.5) this.nodes.shift();
  }

  /// Drop everything scheduled (seek, stop, track change).
  flush() {
    const t = this.ctx.currentTime;
    for (const { node, end } of this.nodes) {
      if (end > t) try { node.stop(); } catch { /* not started yet in some engines */ }
      try { node.disconnect(); } catch { /* already */ }
    }
    this.nodes = [];
    this.next = null;
    this.smooth = 0;
    this.gliding = false;
  }

  /// Audio scheduled ahead of what's playing now (ms).
  bufferedMs() {
    if (!this.next) return 0;
    return Math.max(0, (this.next.ctx - this.ctx.currentTime) * 1000);
  }
}

// ---------------------------------------------------------------- endpoint

/// A short, readable name for this browser: "Firefox on Linux".
export function defaultName(nav = globalThis.navigator) {
  const ua = nav?.userAgent || "";
  const browser = /Edg\//.test(ua) ? "Edge" : /OPR\//.test(ua) ? "Opera" : /Firefox\//.test(ua) ? "Firefox" : /Chrome\//.test(ua) ? "Chrome" : /Safari\//.test(ua) ? "Safari" : "Browser";
  const os = /Android/.test(ua) ? "Android" : /iPhone|iPad|iPod/.test(ua) ? "iOS" : /CrOS/.test(ua) ? "ChromeOS" : /Mac OS X|Macintosh/.test(ua) ? "Mac" : /Windows/.test(ua) ? "Windows" : /Linux/.test(ua) ? "Linux" : "";
  return os ? `${browser} on ${os}` : browser;
}

/// A random id for this browser (crypto.randomUUID needs a secure context; this doesn't).
export function newId(cryptoObj = globalThis.crypto) {
  const b = new Uint8Array(8);
  cryptoObj.getRandomValues(b);
  return "web-" + [...b].map((x) => x.toString(16).padStart(2, "0")).join("");
}

/// The connection: Hello, clock sync, audio into the scheduler, status, reconnects.
///
/// Options: `url` (ws://…/api/endpoint), `id`, `name`, `AudioContext`, `WebSocket`,
/// `nowNs()` (default performance.now()), `setTimer`/`clearTimer`, `onChange(state)`.
export class WebEndpoint {
  constructor(o) {
    this.o = { nowNs: () => performance.now() * 1e6, setTimer: setInterval, clearTimer: clearInterval, version: "web", ...o };
    this.state = "off"; // off | connecting | connected | playing | blocked
    this.clock = new ClockSync();
    this.ctx = null;
    this.sched = null;
    this.ws = null;
    this.retry = 0;
    this.timers = [];
    this.pending = new Map(); // t1 → true, for time requests in flight
    this.lastReq = 0;
    this.lastStatus = 0;
    this.lastAudio = 0;
    this.interruptions = 0;
    this.wasRunning = false;
    this.server = null;
    this.format = "s24";
    this.flac = null;
    this.flacFailed = false;
  }

  start() {
    if (this.state !== "off") return;
    const AC = this.o.AudioContext;
    this.ctx = new AC({ latencyHint: "playback" });
    this.ctx.onstatechange = () => this.onCtxState();
    this.sched = new Scheduler(this.ctx, this.clock, this.o.nowNs);
    this.set("connecting");
    // FLAC halves the traffic where the browser can decode it (WebCodecs); else 24-bit PCM.
    const AD = this.o.AudioDecoder === undefined ? globalThis.AudioDecoder : this.o.AudioDecoder;
    (this.o.preferFlac === false ? Promise.resolve(false) : flacSupported(AD)).then((ok) => {
      if (this.stopped) return;
      if (ok) this.flac = new FlacStream(AD, (at, planar) => this.sched?.push(at, planar), (e) => this.flacError(e));
      this.connect();
    });
    // Fallback timers: clock sync and status also ride on incoming messages, which keep
    // flowing in background tabs where timers are throttled.
    this.timers.push(this.o.setTimer(() => this.housekeeping(), 250));
  }

  stop() {
    this.stopped = true;
    this.timers.forEach((t) => this.o.clearTimer(t));
    this.timers = [];
    clearTimeout(this.reconnectTimer);
    try { this.ws?.close(); } catch { /* closed */ }
    this.ws = null;
    this.sched?.flush();
    this.flac?.close();
    try { this.ctx?.close(); } catch { /* closed */ }
    this.ctx = null;
    this.set("off");
  }

  /// Call from a click or key handler: browsers only start audio after a user gesture.
  unlock() {
    if (this.ctx && this.ctx.state !== "running") return this.ctx.resume?.().catch(() => {});
  }

  get needsGesture() { return !!this.ctx && this.ctx.state === "suspended"; }

  set(state) {
    if (this.state === state) return;
    this.state = state;
    this.o.onChange?.(state, this);
  }

  connect() {
    const WS = this.o.WebSocket;
    const ws = new WS(this.o.url);
    ws.binaryType = "arraybuffer";
    this.ws = ws;
    ws.onopen = () => {
      this.retry = 0;
      this.clock = new ClockSync(); // the server may have restarted: fresh clock
      this.sched.clock = this.clock;
      this.flac?.flush();
      this.sched.flush();
      this.send(jsonFrame(T.HELLO, {
        protocol: PROTOCOL, id: this.o.id, name: this.o.name, version: this.o.version,
        max_rate: this.ctx.sampleRate, capture: false, playback: true, format: this.format = this.flac && !this.flacFailed ? "flac" : "s24", kind: "browser",
      }));
      this.timeReq();
    };
    ws.onmessage = (e) => this.onMessage(e.data);
    ws.onclose = () => {
      if (this.ws !== ws) return;
      this.ws = null;
      this.flac?.flush();
      this.sched.flush();
      if (this.stopped) return;
      this.set("connecting");
      const delay = Math.min(10000, 1000 * 2 ** this.retry++);
      this.reconnectTimer = setTimeout(() => this.connect(), delay);
    };
    ws.onerror = () => {};
  }

  /// The browser can't decode our FLAC after all: reconnect asking for 24-bit PCM.
  flacError(e) {
    if (this.flacFailed) return;
    this.flacFailed = true;
    console.warn("Hearth: FLAC decoding failed, switching to PCM", e);
    try { this.ws?.close(); } catch { /* closed */ }
  }

  send(bytes) {
    if (this.ws && this.ws.readyState === 1) try { this.ws.send(bytes); } catch { /* closing */ }
  }

  timeReq() {
    const t1 = Math.round(this.o.nowNs());
    this.lastReq = t1;
    this.pending.set(t1, true);
    if (this.pending.size > 16) this.pending.delete(this.pending.keys().next().value);
    this.send(i64Frame(T.TIMEREQ, t1));
  }

  onMessage(data) {
    const m = parse(data);
    if (!m) return;
    const now = this.o.nowNs();
    switch (m.type) {
      case "welcome":
        this.server = m.server;
        this.set(this.needsGesture ? "blocked" : "connected");
        break;
      case "timeresp":
        if (this.pending.delete(m.t1)) this.clock.add(m.t1, m.t2, m.t3, now);
        break;
      case "configure":
        this.sched.configure(m.rate, m.channels);
        if (this.format === "flac") this.flac?.configure(m.rate, m.channels);
        break;
      case "audio": {
        this.lastAudio = now;
        if (m.format === T.AUDIO_FLAC) this.flac?.decode(m.playAt, m.data);
        else this.sched.push(m.playAt, decodeAudio(m.format, m.data, this.sched.channels || 2));
        if (this.state === "connected" && this.ctx.state === "running") this.set("playing");
        if (this.needsGesture) this.set("blocked");
        break;
      }
      case "flush":
        this.flac?.flush();
        this.sched.flush();
        break;
      case "ping":
        this.send(frame(T.PING));
        break;
    }
    this.housekeeping(now);
  }

  /// Clock sync (fast at first, then every 2 s), status every 2 s, idle → "connected".
  housekeeping(now = this.o.nowNs()) {
    if (!this.ws || this.ws.readyState !== 1) return;
    const interval = this.clock.count < 8 ? 250e6 : 2e9;
    if (now - this.lastReq > interval) this.timeReq();
    if (now - this.lastStatus > 2e9 && this.clock.ready) {
      this.lastStatus = now;
      this.send(jsonFrame(T.STATUS, this.status()));
    }
    if (this.state === "playing" && now - this.lastAudio > 1.5e9 + this.sched.bufferedMs() * 1e6) this.set("connected");
  }

  onCtxState() {
    const st = this.ctx?.state;
    if (st === "running") {
      this.wasRunning = true;
      if (this.state === "blocked") this.set("connected");
    } else if (st === "suspended" || st === "interrupted") {
      if (this.wasRunning && this.state === "playing") this.interruptions++;
      this.sched?.flush();
      if (this.ws) this.set("blocked");
    }
    if (this.ws && this.clock.ready) this.send(jsonFrame(T.STATUS, this.status()));
  }

  /// HEP Status (same fields as the server's SinkStats).
  status() {
    const s = this.sched?.stats || {};
    const lat = ((this.ctx?.baseLatency || 0) + (this.ctx?.outputLatency || 0)) * 1000;
    return {
      dropouts: s.dropouts || 0,
      dropout_ms: s.dropout_ms || 0,
      interruptions: this.interruptions,
      latency_ms: lat > 0 ? lat : null,
      sync_error_ms: this.sched?.next ? this.sched.smooth * 1000 : null,
      buffered_ms: this.sched ? this.sched.bufferedMs() : null,
      needs_gesture: this.needsGesture,
    };
  }
}
