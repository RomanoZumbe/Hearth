// One-Euro filter (Casiez et al. 2012), a port of parallax-cam's src/filter.rs: heavy
// smoothing while the head is still, little lag while it moves fast. Two knobs: `minCutoff`
// (jitter at rest, lower = smoother) and `beta` (speed response, higher = less lag).
// `filter(x, t)` takes the sample's time in seconds; the first sample passes through.

const TAU = Math.PI * 2;

/** The smoothing factor for a cutoff frequency (Hz) and a time step (s). */
export function alpha(cutoff, dt) {
  const tau = 1 / (TAU * cutoff);
  return 1 / (1 + tau / dt);
}

/** dt from the previous sample's time: never zero or negative (a repeated time stamp). */
function step(prevT, t) {
  return Math.max(1e-4, prevT == null || !Number.isFinite(t) ? 1 / 30 : t - prevT);
}

export class OneEuro {
  constructor({ minCutoff = 1.0, beta = 4.0, dCutoff = 1.0 } = {}) {
    this.minCutoff = minCutoff; this.beta = beta; this.dCutoff = dCutoff;
    this.reset();
  }
  reset() { this.x = null; this.dx = 0; this.t = null; }
  filter(x, t) {
    if (this.x == null) { this.x = x; this.dx = 0; this.t = t; return x; }
    const dt = step(this.t, t);
    const dx = (x - this.x) / dt;
    const dxHat = this.dx + (dx - this.dx) * alpha(this.dCutoff, dt);
    const cutoff = this.minCutoff + this.beta * Math.abs(dxHat);
    const xHat = this.x + (x - this.x) * alpha(cutoff, dt);
    this.x = xHat; this.dx = dxHat; this.t = t;
    return xHat;
  }
}

/** The same on {x, y, z}: one cutoff from the speed of the whole vector, as in filter.rs. */
export class OneEuro3 {
  constructor({ minCutoff = 1.0, beta = 4.0, dCutoff = 1.0 } = {}) {
    this.minCutoff = minCutoff; this.beta = beta; this.dCutoff = dCutoff;
    this.reset();
  }
  reset() { this.v = null; this.dv = { x: 0, y: 0, z: 0 }; this.t = null; }
  filter(v, t) {
    if (this.v == null) { this.v = { x: v.x, y: v.y, z: v.z }; this.dv = { x: 0, y: 0, z: 0 }; this.t = t; return { ...this.v }; }
    const dt = step(this.t, t);
    const ad = alpha(this.dCutoff, dt);
    const dv = {};
    for (const k of ["x", "y", "z"]) dv[k] = this.dv[k] + ((v[k] - this.v[k]) / dt - this.dv[k]) * ad;
    const cutoff = this.minCutoff + this.beta * Math.hypot(dv.x, dv.y, dv.z);
    const a = alpha(cutoff, dt);
    const out = {};
    for (const k of ["x", "y", "z"]) out[k] = this.v[k] + (v[k] - this.v[k]) * a;
    this.v = out; this.dv = dv; this.t = t;
    return { ...out };
  }
}
