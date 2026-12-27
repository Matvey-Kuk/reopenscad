// Vectors are [x, y, z]. Matrices are 16 numbers, row by row, like the server's.

export const IDENTITY = [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1];

export const add = (a, b) => [a[0] + b[0], a[1] + b[1], a[2] + b[2]];
export const sub = (a, b) => [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
export const mul = (a, s) => [a[0] * s, a[1] * s, a[2] * s];
export const dot = (a, b) => a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
export const cross = (a, b) => [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
export const len = (a) => Math.hypot(a[0], a[1], a[2]);
export const unit = (a) => { const l = len(a) || 1; return [a[0] / l, a[1] / l, a[2] / l]; };
export const mix = (a, b, t) => a + (b - a) * t;
export const mix3 = (a, b, t) => [mix(a[0], b[0], t), mix(a[1], b[1], t), mix(a[2], b[2], t)];
export const clamp = (x, lo, hi) => Math.min(hi, Math.max(lo, x));

export function mat(a, b) {
  const o = new Array(16);
  for (let r = 0; r < 4; r++) for (let c = 0; c < 4; c++) {
    o[r * 4 + c] = a[r * 4] * b[c] + a[r * 4 + 1] * b[4 + c] + a[r * 4 + 2] * b[8 + c] + a[r * 4 + 3] * b[12 + c];
  }
  return o;
}

export const point = (m, p) => [
  m[0] * p[0] + m[1] * p[1] + m[2] * p[2] + m[3],
  m[4] * p[0] + m[5] * p[1] + m[6] * p[2] + m[7],
  m[8] * p[0] + m[9] * p[1] + m[10] * p[2] + m[11],
];

export const turn = (m, v) => [
  m[0] * v[0] + m[1] * v[1] + m[2] * v[2],
  m[4] * v[0] + m[5] * v[1] + m[6] * v[2],
  m[8] * v[0] + m[9] * v[1] + m[10] * v[2],
];

/** Inverse of an affine matrix. */
export function inverse(m) {
  const [a, b, c, , d, e, f, , g, h, i] = m;
  const A = e * i - f * h, B = f * g - d * i, C = d * h - e * g;
  const det = a * A + b * B + c * C || 1e-30;
  const o = [
    A / det, (c * h - b * i) / det, (b * f - c * e) / det, 0,
    B / det, (a * i - c * g) / det, (c * d - a * f) / det, 0,
    C / det, (b * g - a * h) / det, (a * e - b * d) / det, 0,
    0, 0, 0, 1,
  ];
  const t = turn(o, [m[3], m[7], m[11]]);
  o[3] = -t[0]; o[7] = -t[1]; o[11] = -t[2];
  return o;
}

function rotation(u, angle) {
  const [x, y, z] = u, c = Math.cos(angle), s = Math.sin(angle), k = 1 - c;
  return [
    c + x * x * k, x * y * k - z * s, x * z * k + y * s, 0,
    y * x * k + z * s, c + y * y * k, y * z * k - x * s, 0,
    z * x * k - y * s, z * y * k + x * s, c + z * z * k, 0,
    0, 0, 0, 1,
  ];
}

/**
 * The rigid motion from `a` to `b` as a function of t in 0..1. It turns about the
 * motion's own axis, so a lid swings on its hinge instead of cutting the corner.
 */
export function motion(a, b) {
  const m = mat(b, inverse(a));
  const t = [m[3], m[7], m[11]];
  const w = [m[9] - m[6], m[2] - m[8], m[4] - m[1]];
  const cos = clamp((m[0] + m[5] + m[10] - 1) / 2, -1, 1);
  const angle = Math.atan2(len(w) / 2, cos);
  if (angle < 1e-6) {
    return (s) => mat([1, 0, 0, t[0] * s, 0, 1, 0, t[1] * s, 0, 0, 1, t[2] * s, 0, 0, 0, 1], a);
  }
  let u;
  if (len(w) > 1e-6) u = unit(w);
  else { // half a turn: the axis is the largest column of R + I
    const cols = [[m[0] + 1, m[4], m[8]], [m[1], m[5] + 1, m[9]], [m[2], m[6], m[10] + 1]];
    u = unit(cols.sort((p, q) => len(q) - len(p))[0]);
  }
  const along = dot(t, u);
  const flat = sub(t, mul(u, along));
  const centre = mul(add(flat, mul(cross(u, flat), 1 / Math.tan(angle / 2))), 0.5);
  return (s) => {
    const r = rotation(u, angle * s);
    const o = add(sub(centre, turn(r, centre)), mul(u, along * s));
    r[3] = o[0]; r[7] = o[1]; r[11] = o[2];
    return mat(r, a);
  };
}

/** A part's pose after a fraction t (0..1) of a state's moves, one move after the other. */
export function played(moves, t) {
  let m = IDENTITY;
  moves.forEach((v, i) => {
    const s = clamp(t * moves.length - i, 0, 1);
    if (v.axis && v.angle) m = mat(about(v.axis, v.angle * s), m);
    m = mat([1, 0, 0, v.translate[0] * s, 0, 1, 0, v.translate[1] * s, 0, 0, 1, v.translate[2] * s, 0, 0, 0, 1], m);
  });
  return m;
}
function about({ origin, direction }, degrees) {
  const r = rotation(unit(direction), (degrees * Math.PI) / 180), o = sub(origin, turn(r, origin));
  r[3] = o[0]; r[7] = o[1]; r[11] = o[2];
  return r;
}
const same = (a, b, eps = 1e-6) => a.every((x, i) => Math.abs(x - b[i]) <= eps);
export const close = (a, b) => same(a, b, 1e-4 * (1 + Math.max(...a.map(Math.abs))));

const sameHinges = (from, to) => from.length === to.length && from.every((a, i) => {
  const b = to[i];
  return !a.axis === !b.axis && (!a.axis || (same(a.axis.origin, b.axis.origin) && same(a.axis.direction, b.axis.direction)));
});
/** Whole turns lie between two states: the part ends where it began, and has turned all the same. */
export function turnsRound(from, to) {
  if (from.length && to.length && !sameHinges(from, to)) return false;
  return (from.length ? from : to).some((v, i) => Math.abs((from[i]?.angle || 0) - (to[i]?.angle || 0)) > 359.99);
}

/** The path from one state's moves to another's, along the real hinges and slides. */
export function playPath(from, to) {
  const alike = sameHinges(from, to);
  if (alike) {
    return (s) => played(from.map((a, i) => ({ axis: a.axis, angle: mix(a.angle, to[i].angle, s), translate: mix3(a.translate, to[i].translate, s) })), 1);
  }
  if (!from.length) return (s) => played(to, s);
  if (!to.length) return (s) => played(from, 1 - s);
  return (s) => (s < 0.5 ? played(from, 1 - 2 * s) : played(to, 2 * s - 1)); // back home, then out again
}

export const emptyBox = () => [[Infinity, Infinity, Infinity], [-Infinity, -Infinity, -Infinity]];
export const corners = ([a, b]) => [0, 1, 2, 3, 4, 5, 6, 7].map((i) => [i & 1 ? b[0] : a[0], i & 2 ? b[1] : a[1], i & 4 ? b[2] : a[2]]);
export function grow(box, p) {
  for (let k = 0; k < 3; k++) { box[0][k] = Math.min(box[0][k], p[k]); box[1][k] = Math.max(box[1][k], p[k]); }
  return box;
}
