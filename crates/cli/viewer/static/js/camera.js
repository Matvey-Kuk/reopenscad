import { add, sub, mul, dot, clamp, mix, mix3 } from "./math.js";

const FOV = (32 * Math.PI) / 180;
const RAD = Math.PI / 180;

export const VIEWS = {
  iso: [-45, 35.264], front: [-90, 0], right: [0, 0], top: [-90, 90],
  back: [90, 0], left: [180, 0], bottom: [-90, -90],
};

/** A turntable camera: Z stays up. `height` is how many mm fit in the view at the target. */
export class Camera {
  constructor() {
    this.target = [0, 0, 0];
    this.az = VIEWS.iso[0]; this.el = VIEWS.iso[1];
    this.height = 100;
    this.persp = true;
    this.w = 1; this.h = 1; // css pixels
    this.move = null;
  }

  get() { return { target: [...this.target], az: this.az, el: this.el, height: this.height, persp: this.persp }; }
  set(s) { this.move = null; Object.assign(this, { target: [...s.target], az: s.az, el: s.el, height: s.height, persp: !!s.persp }); }

  /** Unit vectors: right, up, and out of the screen towards the eye. */
  axes(az = this.az, el = this.el) {
    const ca = Math.cos(az * RAD), sa = Math.sin(az * RAD), ce = Math.cos(el * RAD), se = Math.sin(el * RAD);
    return { r: [-sa, ca, 0], u: [-se * ca, -se * sa, ce], d: [ce * ca, ce * sa, se] };
  }

  get mmpp() { return this.height / this.h; } // mm per css pixel at the target
  get dist() { return this.height / 2 / Math.tan(FOV / 2); }

  view() {
    const { r, u, d } = this.axes(), t = this.target;
    return [...r, -dot(r, t), ...u, -dot(u, t), ...d, -dot(d, t), 0, 0, 0, 1];
  }

  /** Projection for view coordinates with the target at 0, with z running from `lo` to `hi`. */
  projection(lo, hi) {
    const sy = 2 / this.height, sx = sy * (this.h / this.w);
    if (!this.persp) { const k = -2 / (hi - lo); return [sx, 0, 0, 0, 0, sy, 0, 0, 0, 0, k, (hi + lo) / (hi - lo), 0, 0, 0, 1]; }
    const D = this.dist, far = D - lo, near = Math.max(D - hi, far / 4000, D / 200);
    const f = 1 / Math.tan(FOV / 2), fx = f * (this.h / this.w);
    const A = -(far + near) / (far - near), B = (-2 * far * near) / (far - near);
    return [fx, 0, 0, 0, 0, f, 0, 0, 0, 0, A, B - A * D, 0, 0, -1, D];
  }

  /** Screen position in css pixels and depth towards the eye. */
  project(p) {
    const { r, u, d } = this.axes(), q = sub(p, this.target);
    let x = dot(q, r), y = dot(q, u);
    const z = dot(q, d);
    if (this.persp) { const k = this.dist / Math.max(1e-6, this.dist - z); x *= k; y *= k; if (z >= this.dist) return [NaN, NaN, z]; }
    return [this.w / 2 + x / this.mmpp, this.h / 2 - y / this.mmpp, z];
  }

  ray(px, py) {
    const { r, u, d } = this.axes();
    const on = add(this.target, add(mul(r, (px - this.w / 2) * this.mmpp), mul(u, (this.h / 2 - py) * this.mmpp)));
    if (!this.persp) return { o: add(on, mul(d, 1e4 + this.height)), d: mul(d, -1) };
    const eye = add(this.target, mul(d, this.dist)), v = sub(on, eye), l = Math.hypot(...v);
    return { o: eye, d: mul(v, 1 / l) };
  }

  toEye(p) {
    const { d } = this.axes();
    if (!this.persp) return d;
    const v = sub(add(this.target, mul(d, this.dist)), p);
    return mul(v, 1 / (Math.hypot(...v) || 1));
  }

  /** Turns about the target, in degrees: `turn` around Z, `tilt` towards the top. */
  orbit(turn, tilt) {
    this.move = null;
    this.az = ((this.az + turn + 540) % 360) - 180;
    this.el = clamp(this.el + tilt, -90, 90);
  }

  pan(dx, dy) {
    this.move = null;
    const { r, u } = this.axes();
    this.target = add(this.target, add(mul(r, -dx * this.mmpp), mul(u, dy * this.mmpp)));
  }

  /** Zoom by a factor, keeping what is under (px, py) in place; the middle of the view by default. */
  zoom(f, px = this.w / 2, py = this.h / 2) {
    this.move = null;
    const next = clamp(this.height * f, 0.02, 1e5), k = this.mmpp - next / this.h;
    const { r, u } = this.axes();
    this.target = add(this.target, add(mul(r, (px - this.w / 2) * k), mul(u, (this.h / 2 - py) * k)));
    this.height = next;
  }

  /** The camera that shows all points from a direction. */
  framing(points, az = this.az, el = this.el, margin = 1.22) {
    if (!points.length) return { ...this.get(), az, el };
    const { r, u, d } = this.axes(az, el), lo = [Infinity, Infinity, Infinity], hi = [-Infinity, -Infinity, -Infinity];
    for (const p of points) [r, u, d].forEach((a, k) => { const x = dot(p, a); lo[k] = Math.min(lo[k], x); hi[k] = Math.max(hi[k], x); });
    const c = [0, 1, 2].map((k) => (lo[k] + hi[k]) / 2);
    let height = Math.max(hi[1] - lo[1], ((hi[0] - lo[0]) * this.h) / this.w, 1e-3) * margin;
    if (this.persp) height += (hi[2] - lo[2]) * Math.tan(FOV / 2);
    return { target: add(add(mul(r, c[0]), mul(u, c[1])), mul(d, c[2])), az, el, height, persp: this.persp };
  }

  go(to, ms = 260) {
    if (matchMedia("(prefers-reduced-motion: reduce)").matches) ms = 0;
    if (!ms) return this.set({ ...this.get(), ...to });
    const from = this.get(), turn = ((to.az - from.az + 540) % 360) - 180;
    this.move = { from, to: { ...from, ...to }, turn, start: performance.now(), ms };
  }

  /** Moves a running flight on. True while it is under way. */
  step(now) {
    const m = this.move;
    if (!m) return false;
    const x = clamp((now - m.start) / m.ms, 0, 1), t = 1 - (1 - x) ** 3;
    this.target = mix3(m.from.target, m.to.target, t);
    this.az = m.from.az + m.turn * t;
    this.el = mix(m.from.el, m.to.el, t);
    this.height = Math.exp(mix(Math.log(m.from.height), Math.log(m.to.height), t));
    if (x === 1) { this.az = m.to.az; this.move = null; }
    return true;
  }
}
