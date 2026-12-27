// The slow part of taking in a mesh: pick tree, edge lines, and what changed since the last save.

import { build, near } from "./bvh.js";

const CREASE = Math.cos((28 * Math.PI) / 180);
const FLAT = Math.cos((0.6 * Math.PI) / 180);

onmessage = ({ data }) => {
  const { id, buf, keep, wantEdges, grown, old } = data;
  const mesh = view(buf);
  const tree = build(mesh.pos, mesh.idx);
  const lines = wantEdges ? edges(mesh.pos, mesh.idx, grown) : null;
  const give = [tree.tri.buffer, tree.box.buffer, tree.kid.buffer];
  if (lines) give.push(lines.data, lines.bits.buffer, lines.rims.buffer, lines.rimOf.buffer);
  if (keep) give.push(buf);
  const diffLater = old && !keep;
  postMessage({ id, tree, lines, buf: keep ? buf : null, last: !diffLater }, give);
  if (diffLater) {
    const was = view(old.buf);
    const changed = diff(mesh, was, old.tree);
    postMessage({ id, changed, last: true }, [changed.buffer]);
  }
};

function view(buf) {
  const h = new DataView(buf), V = h.getUint32(8, true), T = h.getUint32(12, true);
  return { pos: new Float32Array(buf, 44, 3 * V), idx: new Uint32Array(buf, 44 + 12 * V, 3 * T) };
}

/**
 * Lines worth drawing. Sharp edges come first; after them the gentle ones, which the
 * renderer shows only where they form the outline of a curved surface.
 * One record is 32 bytes: both ends, then the normals of both faces.
 */
function edges(pos, idx, grown) {
  const T = idx.length / 3, H = idx.length;
  const nor = new Float32Array(H);
  for (let t = 0; t < T; t++) {
    const a = idx[3 * t] * 3, b = idx[3 * t + 1] * 3, c = idx[3 * t + 2] * 3;
    const ux = pos[b] - pos[a], uy = pos[b + 1] - pos[a + 1], uz = pos[b + 2] - pos[a + 2];
    const vx = pos[c] - pos[a], vy = pos[c + 1] - pos[a + 1], vz = pos[c + 2] - pos[a + 2];
    const x = uy * vz - uz * vy, y = uz * vx - ux * vz, z = ux * vy - uy * vx, l = Math.hypot(x, y, z);
    const long = Math.max(Math.hypot(ux, uy, uz), Math.hypot(vx, vy, vz));
    if (l > long * 2e-4) { nor[3 * t] = x / l; nor[3 * t + 1] = y / l; nor[3 * t + 2] = z / l; } // else a sliver: no usable normal
  }
  let size = 16;
  while (size < H * 1.4) size *= 2;
  const table = new Int32Array(size).fill(-1), mask = size - 1;
  const twin = new Int32Array(H).fill(-1);
  for (let h = 0; h < H; h++) {
    const a = idx[h], b = idx[h % 3 === 2 ? h - 2 : h + 1];
    const lo = Math.min(a, b), hi = Math.max(a, b);
    let s = (Math.imul(lo, 0x9e3779b1) ^ Math.imul(hi, 0x85ebca6b)); s = (s ^ (s >>> 15)) & mask;
    for (;;) {
      const o = table[s];
      if (o === -1) { table[s] = h; break; }
      if (twin[o] === -1) {
        const p = idx[o], q = idx[o % 3 === 2 ? o - 2 : o + 1];
        if (Math.min(p, q) === lo && Math.max(p, q) === hi) { twin[o] = h; twin[h] = o; break; }
      }
      s = (s + 1) & mask;
    }
  }
  const sharp = [], soft = [], bits = new Uint8Array(T);
  let open = 0;
  for (let h = 0; h < H; h++) {
    const o = twin[h], t = (h / 3) | 0;
    if (o === -1) { open++; sharp.push(h); bits[t] |= 1 << (h % 3); continue; }
    const q = (o / 3) | 0;
    const c = nor[3 * t] * nor[3 * q] + nor[3 * t + 1] * nor[3 * q + 1] + nor[3 * t + 2] * nor[3 * q + 2];
    const known = (nor[3 * t] || nor[3 * t + 1] || nor[3 * t + 2]) && (nor[3 * q] || nor[3 * q + 1] || nor[3 * q + 2]);
    if (!known) continue;
    if (c < CREASE) { bits[t] |= 1 << (h % 3); if (o > h) sharp.push(h); } else if (c < FLAT && o > h) soft.push(h);
  }
  if (grown) loose(sharp, pos, idx, twin, bits, nor);
  const all = sharp.concat(soft), data = new ArrayBuffer(all.length * 32);
  const f = new Float32Array(data), u = new Uint32Array(data);
  const q10 = (x) => Math.round(x * 511) & 1023;
  const pack = (t) => q10(nor[3 * t]) | (q10(nor[3 * t + 1]) << 10) | (q10(nor[3 * t + 2]) << 20);
  for (let i = 0; i < all.length; i++) {
    const h = all[i], a = idx[h] * 3, b = idx[h % 3 === 2 ? h - 2 : h + 1] * 3, k = i * 8;
    f[k] = pos[a]; f[k + 1] = pos[a + 1]; f[k + 2] = pos[a + 2];
    f[k + 3] = pos[b]; f[k + 4] = pos[b + 1]; f[k + 5] = pos[b + 2];
    u[k + 6] = pack((h / 3) | 0);
    u[k + 7] = twin[h] === -1 ? u[k + 6] : pack((twin[h] / 3) | 0);
  }
  const { rims, rimOf } = circles(pos, idx, sharp, twin);
  return { data, bits, rims, rimOf, sharp: sharp.length, soft: soft.length, open };
}

/**
 * A lightened form has steps from its grid. A line stays where it bounds a flat face of some size,
 * as every outline of the drawn shape does, or where it is part of a crease that goes on for a while.
 */
function loose(sharp, pos, idx, twin, bits, nor) {
  const T = idx.length / 3, next = (h) => idx[h % 3 === 2 ? h - 2 : h + 1], face = (h) => (h / 3) | 0;
  const sets = (n) => { const up = new Int32Array(n).map((_, i) => i), root = (v) => { while (up[v] !== v) v = up[v] = up[up[v]]; return v; }; return { root, join: (a, b) => { up[root(a)] = root(b); } }; };
  const flat = sets(T), area = new Float64Array(T);
  let all = 0;
  for (let h = 0; h < idx.length; h++) if (twin[h] > h) {
    const a = 3 * face(h), b = 3 * face(twin[h]);
    if (nor[a] * nor[b] + nor[a + 1] * nor[b + 1] + nor[a + 2] * nor[b + 2] > FLAT) flat.join(face(h), face(twin[h]));
  }
  for (let t = 0; t < T; t++) {
    const [a, b, c] = [0, 1, 2].map((k) => 3 * idx[3 * t + k]), u = [0, 1, 2].map((k) => pos[b + k] - pos[a + k]), v = [0, 1, 2].map((k) => pos[c + k] - pos[a + k]);
    const s = Math.hypot(u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]);
    area[flat.root(t)] += s; all += s;
  }
  const wide = (h) => area[flat.root(face(h))] > 0.005 * all, firm = (h) => twin[h] === -1 || wide(h) || wide(twin[h]);
  const lines = sets(pos.length / 3), rest = sharp.filter((h) => !firm(h)), box = new Map();
  for (const h of rest) lines.join(idx[h], next(h));
  const grow = (b, i) => { for (let k = 0; k < 3; k++) { b[k] = Math.min(b[k], pos[i + k]); b[k + 3] = Math.max(b[k + 3], pos[i + k]); } return b; };
  const none = () => [Infinity, Infinity, Infinity, -Infinity, -Infinity, -Infinity], size = (b) => Math.hypot(b[3] - b[0], b[4] - b[1], b[5] - b[2]);
  const whole = none();
  for (let i = 0; i < pos.length; i += 3) grow(whole, i);
  for (const h of rest) { const r = lines.root(idx[h]); if (!box.has(r)) box.set(r, none()); grow(grow(box.get(r), 3 * idx[h]), 3 * next(h)); }
  let n = 0;
  for (const h of sharp) {
    if (firm(h) || size(box.get(lines.root(idx[h]))) > 0.1 * size(whole)) sharp[n++] = h;
    else for (const s of [h, twin[h]]) bits[face(s)] &= ~(1 << (s % 3));
  }
  sharp.length = n;
}

/**
 * Circles among the sharp edges: rims of holes and pegs, and rounded corners.
 * `rims` holds 8 floats each (centre, axis, radius, swept angle); `rimOf` gives the
 * circle of every triangle side, or -1.
 */
function circles(pos, idx, sharp, twin) {
  const H = idx.length, V = pos.length / 3, rimOf = new Int32Array(H).fill(-1), out = [];
  const head = (h) => idx[h], tail = (h) => idx[h % 3 === 2 ? h - 2 : h + 1];
  const deg = new Uint8Array(V), link = new Int32Array(V * 2).fill(-1); // up to two edges per vertex
  for (let e = 0; e < sharp.length; e++) for (const v of [head(sharp[e]), tail(sharp[e])]) {
    if (deg[v] < 2) link[2 * v + deg[v]] = e;
    if (deg[v] < 3) deg[v]++;
  }
  const P = (v) => [pos[3 * v], pos[3 * v + 1], pos[3 * v + 2]];
  const used = new Uint8Array(sharp.length);
  const walk = (e, v) => { // follows edge e away from vertex v while the line does not branch
    const verts = [v], edges = [];
    while (e >= 0 && !used[e]) {
      used[e] = 1; edges.push(e);
      const a = head(sharp[e]), b = tail(sharp[e]);
      v = v === a ? b : a; verts.push(v);
      if (deg[v] !== 2) break;
      e = link[2 * v] === e ? link[2 * v + 1] : link[2 * v];
    }
    return { verts, edges };
  };
  const chains = [];
  for (let e = 0; e < sharp.length; e++) for (const v of [head(sharp[e]), tail(sharp[e])]) if (!used[e] && deg[v] !== 2) chains.push(walk(e, v));
  for (let e = 0; e < sharp.length; e++) if (!used[e]) chains.push(walk(e, head(sharp[e])));
  for (const c of chains) {
    let { pts, edges } = corners(c, P); // edges: for every straight side, the mesh edges that make it up
    if (edges.length < 5) continue;
    if (c.verts[0] === c.verts[c.verts.length - 1]) { // a closed loop: start where an arc ends, if anywhere
      const first = arc(pts, 0);
      const start = first && first.end < edges.length ? first.end : 0;
      if (start) { pts = [...pts.slice(start, -1), ...pts.slice(0, start + 1)]; edges = [...edges.slice(start), ...edges.slice(0, start)]; }
    }
    for (let i = 0; i + 5 <= edges.length;) {
      const a = arc(pts, i);
      if (!a || a.sweep < 1) { i++; continue; }
      const id = out.length / 8;
      out.push(...a.c, ...a.n, a.r, a.sweep);
      for (let k = i; k < a.end; k++) for (const e of edges[k]) { const h = sharp[e]; rimOf[h] = id; if (twin[h] >= 0) rimOf[twin[h]] = id; }
      i = a.end;
    }
  }
  return { rims: new Float32Array(out), rimOf };
}

/** Joins mesh edges that continue in a straight line: a boolean may leave points in the middle of a side. */
function corners({ verts, edges }, P) {
  const all = verts.map(P), n = edges.length, dir = [];
  for (let i = 0; i < n; i++) { const a = all[i], b = all[i + 1], l = gap3(a, b) || 1; dir.push([(b[0] - a[0]) / l, (b[1] - a[1]) / l, (b[2] - a[2]) / l]); }
  const bends = (i, j) => dir[i][0] * dir[j][0] + dir[i][1] * dir[j][1] + dir[i][2] * dir[j][2] < 0.99997;
  let from = 0;
  if (verts[0] === verts[n]) while (from < n && !bends((from + n - 1) % n, from)) from++;
  if (from === n) return { pts: [], edges: [] };
  const pts = [all[from]], out = [[edges[from]]];
  for (let k = 1; k < n; k++) {
    const i = (from + k) % n;
    if (bends((i + n - 1) % n, i)) { pts.push(all[i]); out.push([edges[i]]); } else out[out.length - 1].push(edges[i]);
  }
  pts.push(all[verts[0] === verts[n] ? from : n]);
  return { pts, edges: out };
}

/** The longest arc that starts at point i: at least five sides on one circle. */
function arc(p, i) {
  if (i + 5 >= p.length) return null;
  let q = through(p[i], p[i + 2], p[i + 4]);
  if (!q) return null;
  const tol = 1.5e-3 + q.r * 3e-4;
  const on = (v) => Math.abs(gap3(v, q.c) - q.r) < tol && Math.abs((v[0] - q.c[0]) * q.n[0] + (v[1] - q.c[1]) * q.n[1] + (v[2] - q.c[2]) * q.n[2]) < tol;
  let j = i, sweep = 0;
  while (j + 1 < p.length) {
    const side = gap3(p[j], p[j + 1]);
    if (!on(p[j]) || !on(p[j + 1]) || side > q.r * 1.02 || side < 1e-6) break;
    sweep += 2 * Math.asin(Math.min(1, side / 2 / q.r)); j++;
    if (sweep > 6.3) break;
  }
  if (j - i < 5) return null;
  const third = (j - i) / 3; // three points far apart fix the centre best
  q = through(p[i], p[i + Math.round(third)], p[i + Math.round(2 * third)]) || q;
  return { ...q, end: j, sweep };
}
const gap3 = (a, b) => Math.hypot(a[0] - b[0], a[1] - b[1], a[2] - b[2]);
function through(a, b, c) {
  const u = [b[0] - a[0], b[1] - a[1], b[2] - a[2]], v = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
  const n = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
  const nn = n[0] * n[0] + n[1] * n[1] + n[2] * n[2], uu = u[0] * u[0] + u[1] * u[1] + u[2] * u[2], vv = v[0] * v[0] + v[1] * v[1] + v[2] * v[2];
  if (nn < 1e-6 * uu * vv || nn === 0) return null; // nearly straight
  const o = [0, 1, 2].map((k) => { const i = (k + 1) % 3, j = (k + 2) % 3; return ((vv * (n[j] * u[i] - n[i] * u[j])) + (uu * (v[j] * n[i] - v[i] * n[j]))) / (2 * nn); });
  const l = Math.sqrt(nn);
  return { c: [a[0] - o[0], a[1] - o[1], a[2] - o[2]], n: n.map((x) => x / l), r: Math.hypot(...o) };
}

/** Triangles of `now` that do not lie on the old surface, as an index list. */
function diff(now, was, tree) {
  const out = [], eps = 0.004, { pos, idx } = now;
  const on = (x, y, z) => near(was.pos, was.idx, tree, x, y, z, eps);
  for (let t = 0; t < idx.length; t += 3) {
    const a = idx[t] * 3, b = idx[t + 1] * 3, c = idx[t + 2] * 3;
    const at = (u, v, w) => on(pos[a] * u + pos[b] * v + pos[c] * w, pos[a + 1] * u + pos[b + 1] * v + pos[c + 1] * w, pos[a + 2] * u + pos[b + 2] * v + pos[c + 2] * w);
    if (at(1 / 3, 1 / 3, 1 / 3) && at(0.8, 0.1, 0.1) && at(0.1, 0.8, 0.1) && at(0.1, 0.1, 0.8)) continue;
    out.push(idx[t], idx[t + 1], idx[t + 2]);
  }
  return new Uint32Array(out);
}
