// A box tree over the triangles of one mesh: picking and nearest-surface queries.

const LEAF = 6;

/** Builds the tree. `tri` is the triangle order, `box` 6 floats and `kid` 2 ints per node. */
export function build(pos, idx) {
  const n = idx.length / 3;
  const tri = new Uint32Array(n);
  const mid = new Float32Array(n * 3);
  for (let t = 0; t < n; t++) {
    tri[t] = t;
    const a = idx[3 * t] * 3, b = idx[3 * t + 1] * 3, c = idx[3 * t + 2] * 3;
    for (let k = 0; k < 3; k++) mid[3 * t + k] = (pos[a + k] + pos[b + k] + pos[c + k]) / 3;
  }
  const most = Math.max(1, 2 * n);
  const box = new Float32Array(most * 6);
  const kid = new Uint32Array(most * 2); // inner: left child, 0; leaf: first, count
  let nodes = 1;
  const stack = [0, 0, n];
  while (stack.length) {
    const end = stack.pop(), start = stack.pop(), node = stack.pop();
    let x0 = Infinity, y0 = Infinity, z0 = Infinity, x1 = -Infinity, y1 = -Infinity, z1 = -Infinity;
    let p0 = Infinity, q0 = Infinity, r0 = Infinity, p1 = -Infinity, q1 = -Infinity, r1 = -Infinity;
    for (let i = start; i < end; i++) {
      const t = tri[i];
      for (let c = 0; c < 3; c++) {
        const v = idx[3 * t + c] * 3, x = pos[v], y = pos[v + 1], z = pos[v + 2];
        if (x < x0) x0 = x; if (x > x1) x1 = x;
        if (y < y0) y0 = y; if (y > y1) y1 = y;
        if (z < z0) z0 = z; if (z > z1) z1 = z;
      }
      const x = mid[3 * t], y = mid[3 * t + 1], z = mid[3 * t + 2];
      if (x < p0) p0 = x; if (x > p1) p1 = x;
      if (y < q0) q0 = y; if (y > q1) q1 = y;
      if (z < r0) r0 = z; if (z > r1) r1 = z;
    }
    const b = node * 6;
    box[b] = x0; box[b + 1] = y0; box[b + 2] = z0; box[b + 3] = x1; box[b + 4] = y1; box[b + 5] = z1;
    const dx = p1 - p0, dy = q1 - q0, dz = r1 - r0;
    const axis = dx >= dy && dx >= dz ? 0 : dy >= dz ? 1 : 2;
    const span = Math.max(dx, dy, dz);
    if (end - start <= LEAF || !(span > 0)) { kid[2 * node] = start; kid[2 * node + 1] = end - start; continue; }
    const cut = (axis === 0 ? p0 + p1 : axis === 1 ? q0 + q1 : r0 + r1) / 2;
    let i = start, j = end - 1;
    while (i <= j) {
      if (mid[3 * tri[i] + axis] < cut) i++;
      else { const s = tri[i]; tri[i] = tri[j]; tri[j] = s; j--; }
    }
    if (i === start || i === end) i = (start + end) >> 1;
    const left = nodes; nodes += 2;
    kid[2 * node] = left; kid[2 * node + 1] = 0;
    stack.push(left, start, i, left + 1, i, end);
  }
  return { tri, box: box.slice(0, nodes * 6), kid: kid.slice(0, nodes * 2) };
}

const todo = new Uint32Array(256);

/** Nearest hit of a ray with t in (t0, t1), or null: `{t, tri, back}`. */
export function raycast(pos, idx, tree, o, d, t0, t1) {
  const { tri, box, kid } = tree;
  if (!tri.length) return null;
  const ix = 1 / d[0], iy = 1 / d[1], iz = 1 / d[2];
  let best = t1, hit = -1, back = false, n = 0;
  todo[n++] = 0;
  while (n) {
    const node = todo[--n], b = node * 6;
    let a0 = (box[b] - o[0]) * ix, a1 = (box[b + 3] - o[0]) * ix;
    let lo = Math.min(a0, a1), hi = Math.max(a0, a1);
    a0 = (box[b + 1] - o[1]) * iy; a1 = (box[b + 4] - o[1]) * iy;
    lo = Math.max(lo, Math.min(a0, a1)); hi = Math.min(hi, Math.max(a0, a1));
    a0 = (box[b + 2] - o[2]) * iz; a1 = (box[b + 5] - o[2]) * iz;
    lo = Math.max(lo, Math.min(a0, a1)); hi = Math.min(hi, Math.max(a0, a1));
    if (lo > hi + 1e-4 || hi < t0 || lo > best) continue;
    const first = kid[2 * node], count = kid[2 * node + 1];
    if (!count) { if (n < 254) { todo[n++] = first; todo[n++] = first + 1; } continue; }
    for (let i = first; i < first + count; i++) {
      const t = tri[i], a = idx[3 * t] * 3, p = idx[3 * t + 1] * 3, q = idx[3 * t + 2] * 3;
      const ax = pos[a], ay = pos[a + 1], az = pos[a + 2];
      const ex = pos[p] - ax, ey = pos[p + 1] - ay, ez = pos[p + 2] - az;
      const fx = pos[q] - ax, fy = pos[q + 1] - ay, fz = pos[q + 2] - az;
      const hx = d[1] * fz - d[2] * fy, hy = d[2] * fx - d[0] * fz, hz = d[0] * fy - d[1] * fx;
      const det = ex * hx + ey * hy + ez * hz;
      if (det === 0) continue;
      const f = 1 / det, sx = o[0] - ax, sy = o[1] - ay, sz = o[2] - az;
      const u = f * (sx * hx + sy * hy + sz * hz);
      if (u < -1e-7 || u > 1 + 1e-7) continue;
      const qx = sy * ez - sz * ey, qy = sz * ex - sx * ez, qz = sx * ey - sy * ex;
      const v = f * (d[0] * qx + d[1] * qy + d[2] * qz);
      if (v < -1e-7 || u + v > 1 + 1e-7) continue;
      const s = f * (fx * qx + fy * qy + fz * qz);
      if (s > t0 && s < best) { best = s; hit = t; back = det < 0; }
    }
  }
  return hit < 0 ? null : { t: best, tri: hit, back };
}

/** True if some triangle lies within `r` of the point. */
export function near(pos, idx, tree, x, y, z, r) {
  const { tri, box, kid } = tree;
  if (!tri.length) return false;
  const r2 = r * r;
  let n = 0;
  todo[n++] = 0;
  while (n) {
    const node = todo[--n], b = node * 6;
    const dx = Math.max(box[b] - x, 0, x - box[b + 3]), dy = Math.max(box[b + 1] - y, 0, y - box[b + 4]), dz = Math.max(box[b + 2] - z, 0, z - box[b + 5]);
    if (dx * dx + dy * dy + dz * dz > r2) continue;
    const first = kid[2 * node], count = kid[2 * node + 1];
    if (!count) { if (n < 254) { todo[n++] = first; todo[n++] = first + 1; } continue; }
    for (let i = first; i < first + count; i++) if (dist2(pos, idx, tri[i], x, y, z) <= r2) return true;
  }
  return false;
}

function faces(pos, idx, t, n) {
  const a = 3 * idx[3 * t], b = 3 * idx[3 * t + 1], c = 3 * idx[3 * t + 2];
  const ux = pos[b] - pos[a], uy = pos[b + 1] - pos[a + 1], uz = pos[b + 2] - pos[a + 2], vx = pos[c] - pos[a], vy = pos[c + 1] - pos[a + 1], vz = pos[c + 2] - pos[a + 2];
  return (uy * vz - uz * vy) * n[0] + (uz * vx - ux * vz) * n[1] + (ux * vy - uy * vx) * n[2] > 0;
}

/** The triangle nearest to a point, or null beyond `r`. With `side`, only triangles that face that way. */
export function nearest(pos, idx, tree, x, y, z, r, side = null) {
  const { tri, box, kid } = tree;
  if (!tri.length) return null;
  const to = (node) => { const b = node * 6, dx = Math.max(box[b] - x, 0, x - box[b + 3]), dy = Math.max(box[b + 1] - y, 0, y - box[b + 4]), dz = Math.max(box[b + 2] - z, 0, z - box[b + 5]); return dx * dx + dy * dy + dz * dz; };
  let best = r * r, hit = -1, n = 0;
  todo[n++] = 0;
  while (n) {
    const node = todo[--n];
    if (to(node) > best) continue;
    const first = kid[2 * node], count = kid[2 * node + 1];
    if (!count) {
      if (n >= 254) continue;
      const flip = to(first) < to(first + 1) ? 1 : 0; // the closer child is looked at first
      todo[n++] = first + flip; todo[n++] = first + 1 - flip;
      continue;
    }
    for (let i = first; i < first + count; i++) { const d = dist2(pos, idx, tri[i], x, y, z); if (d < best && (!side || faces(pos, idx, tri[i], side))) { best = d; hit = tri[i]; } }
  }
  return hit < 0 ? null : { tri: hit, d: Math.sqrt(best) };
}

function dist2(pos, idx, t, x, y, z) {
  const a = idx[3 * t] * 3, b = idx[3 * t + 1] * 3, c = idx[3 * t + 2] * 3;
  const ax = pos[a], ay = pos[a + 1], az = pos[a + 2];
  const ux = pos[b] - ax, uy = pos[b + 1] - ay, uz = pos[b + 2] - az;
  const vx = pos[c] - ax, vy = pos[c + 1] - ay, vz = pos[c + 2] - az;
  const wx = x - ax, wy = y - ay, wz = z - az;
  const nx = uy * vz - uz * vy, ny = uz * vx - ux * vz, nz = ux * vy - uy * vx;
  const nn = nx * nx + ny * ny + nz * nz;
  if (nn > 0) {
    const g = ((uy * wz - uz * wy) * nx + (uz * wx - ux * wz) * ny + (ux * wy - uy * wx) * nz) / nn;
    const h = ((wy * vz - wz * vy) * nx + (wz * vx - wx * vz) * ny + (wx * vy - wy * vx) * nz) / nn;
    if (g >= 0 && h >= 0 && g + h <= 1) { const k = wx * nx + wy * ny + wz * nz; return k * k / nn; }
  }
  return Math.min(seg2(pos, a, b, x, y, z), seg2(pos, b, c, x, y, z), seg2(pos, c, a, x, y, z));
}

function seg2(pos, a, b, x, y, z) {
  const ux = pos[b] - pos[a], uy = pos[b + 1] - pos[a + 1], uz = pos[b + 2] - pos[a + 2];
  const wx = x - pos[a], wy = y - pos[a + 1], wz = z - pos[a + 2];
  const l = ux * ux + uy * uy + uz * uz;
  const t = l > 0 ? Math.min(1, Math.max(0, (ux * wx + uy * wy + uz * wz) / l)) : 0;
  const p = wx - t * ux, q = wy - t * uy, r = wz - t * uz;
  return p * p + q * q + r * r;
}
