// Colouring the model by the scan. A modelled wall may be two triangles, far too coarse to
// carry colours at its corners, so the surface is cut finer and every point asks the scan.

import { valueAt } from "./refine.js";
import * as M from "./math.js";

let scan, values, reach;
onmessage = ({ data }) => {
  if (data.scan) return void ({ scan, values, reach } = data);
  const fine = colour(data.part);
  postMessage(fine, [fine.pos.buffer, fine.idx.buffer, fine.values.buffer]);
};

function height2(p, a, b, c, long) {
  const u = [0, 1, 2].map((k) => p[3 * b + k] - p[3 * a + k]), v = [0, 1, 2].map((k) => p[3 * c + k] - p[3 * a + k]), x = M.cross(u, v);
  return M.dot(x, x) / long;
}

/** Splits long triangles until every side is shorter than `size`. Keeps the points shared. */
function split(pos, idx, size) {
  const p = Array.from(pos), out = [], mids = new Map(), s2 = size * size;
  const d2 = (a, b) => (p[3 * a] - p[3 * b]) ** 2 + (p[3 * a + 1] - p[3 * b + 1]) ** 2 + (p[3 * a + 2] - p[3 * b + 2]) ** 2;
  const mid = (a, b) => {
    const k = a < b ? a * 67108864 + b : b * 67108864 + a;
    let m = mids.get(k);
    if (m === undefined) { m = p.length / 3; p.push((p[3 * a] + p[3 * b]) / 2, (p[3 * a + 1] + p[3 * b + 1]) / 2, (p[3 * a + 2] + p[3 * b + 2]) / 2); mids.set(k, m); }
    return m;
  };
  const todo = [];
  for (let t = 0; t < idx.length; t += 3) {
    todo.push(idx[t], idx[t + 1], idx[t + 2]);
    while (todo.length) {
      const c = todo.pop(), b = todo.pop(), a = todo.pop(), ab = d2(a, b), bc = d2(b, c), ca = d2(c, a);
      const long = Math.max(ab, bc, ca);
      if (long <= s2 || (long <= 25 * s2 && height2(p, a, b, c, long) < 0.04 * s2)) { out.push(a, b, c); continue; } // a sliver covers next to nothing: coarser along its length
      if (ab >= bc && ab >= ca) { const m = mid(a, b); todo.push(a, m, c, m, b, c); }
      else if (bc >= ca) { const m = mid(b, c); todo.push(a, b, m, a, m, c); }
      else { const m = mid(c, a); todo.push(a, b, m, m, b, c); }
    }
  }
  return { pos: new Float32Array(p), idx: new Uint32Array(out) };
}

/** The part's surface cut fine, with a value at every point. */
function colour(part) {
  const size = Math.max(0.25, Math.sqrt((Math.max(1, part.area) * 2.3) / 160000));
  const fine = split(part.pos, part.idx, size), n = fine.pos.length / 3, out = new Float32Array(n);
  const inv = M.mat(M.inverse(scan.goal), part.goal), nor = new Float32Array(3 * n);
  for (let t = 0; t < fine.idx.length; t += 3) {
    const v = [0, 1, 2].map((k) => fine.idx[t + k]), P = v.map((i) => [fine.pos[3 * i], fine.pos[3 * i + 1], fine.pos[3 * i + 2]]);
    const x = M.cross(M.sub(P[1], P[0]), M.sub(P[2], P[0]));
    for (const i of v) for (let k = 0; k < 3; k++) nor[3 * i + k] += x[k];
  }
  for (let i = 0; i < n; i++) out[i] = valueAt(scan, values, inv, [fine.pos[3 * i], fine.pos[3 * i + 1], fine.pos[3 * i + 2]], reach, [nor[3 * i], nor[3 * i + 1], nor[3 * i + 2]]);
  return { ...fine, values: out };
}
