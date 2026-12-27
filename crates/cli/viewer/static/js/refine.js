// The distance between scan and model at any point, and the worker that colours whole parts with it.

import { nearest } from "./bvh.js";
import * as M from "./math.js";

/** The scan's signed distance at the scan point nearest to a world point; NaN beyond `reach`.
 *  `normal` keeps the two faces of a thin wall apart: scan that faces the same way comes first. */
export function valueAt(scan, values, inverse, point, reach, normal = null) {
  const q = M.point(inverse, point), look = (side) => nearest(scan.pos, scan.idx, scan.tree, q[0], q[1], q[2], reach, side);
  const n = (normal && look(M.sub(M.point(inverse, M.add(point, normal)), q))) || look(null);
  if (!n) return NaN;
  const [a, b, c] = [0, 1, 2].map((k) => scan.idx[3 * n.tri + k]), P = (v) => [scan.pos[3 * v], scan.pos[3 * v + 1], scan.pos[3 * v + 2]];
  const o = P(a), u = M.sub(P(b), o), v = M.sub(P(c), o), w = M.sub(q, o), x = M.cross(u, v), xx = M.dot(x, x) || 1;
  const g = M.clamp(M.dot(M.cross(w, v), x) / xx, 0, 1), k = M.clamp(M.dot(M.cross(u, w), x) / xx, 0, 1 - g);
  return values[a] * (1 - g - k) + values[b] * g + values[c] * k;
}

/** Colours parts one after another; `stop` drops the work and its copy of the scan. */
export class Painter {
  constructor(scan, values, reach) {
    this.w = new Worker(new URL("./refine-worker.js", import.meta.url), { type: "module" });
    this.w.postMessage({ scan: { pos: scan.pos, idx: scan.idx, tree: scan.tree, goal: scan.goal }, values, reach });
  }
  /** The part cut fine, with a value at every point; null once stopped. */
  paint(p) {
    return new Promise((done, fail) => {
      this.end = () => done(null);
      this.w.onmessage = ({ data }) => done(data);
      this.w.onerror = (e) => fail(new Error(`The model could not be coloured: ${e.message || "out of memory"}`));
      this.w.postMessage({ part: { pos: p.pos, idx: p.idx, area: p.info.area || 1, goal: p.goal } });
    });
  }
  stop() { this.w.terminate(); this.end?.(); }
}
