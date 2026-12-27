// A check of a distance between two places, as a stick between them: which two, how to look at it, and
// where to cut so that the wall or the gap is seen from its side.
import * as M from "./math.js";

/** The two ends of what a check measured: the last two marks, when one of the marks says that it reaches somewhere. */
function ends(marks) {
  const [a, b] = marks.slice(-2);
  return b && marks.some((m) => m.to) && M.len(M.sub(a.at, b.at)) > 1e-6 ? [a, b] : null;
}

/** `{ a, b, free }` of a gap, a wall or a way travelled; null where the two places are not known. `box` is that of the part that travels. */
export function stickOf(item, box) {
  const l = ends(item.marks || []);
  if (l) return { a: l[0].at, b: l[1].at, ends: l, free: false };
  // a way that nothing blocks has no marks
  const m = /^travel (-?[\d.e-]+)/.exec(item.raw || "");
  if (!m || item.marks?.length) return null;
  const v = +m[1];
  // the way is written in the check; one from a variable of the design, or a turn, is not known here
  const way = /^travel\(\s*[^[\]]*,\s*\[([^\]]*)\]/.exec(item.condition || ""), to = way?.[1].split(",").map(Number);
  if (!(v > 0) || to?.length !== 3 || to.some((x) => !Number.isFinite(x)) || /\b(turn|around|angle)\s*=/.test(item.condition) || !(M.len(to) > 0)) return null;
  const go = M.mul(M.unit(to), v);
  if (!box) return null;
  const a = M.mul(M.add(box[0], box[1]), 0.5);
  return { a, b: M.add(a, go), ends: [{ label: "starts here" }, { label: "still free here" }], free: true };
}

/** The side to look from: across the stick, as near as possible to where the camera is. */
export function across(s, camera) {
  const u = M.unit(M.sub(s.b, s.a)), now = camera.axes().d;
  const p = M.unit(M.cross(u, Math.abs(u[2]) < 0.9 ? [0, 0, 1] : [1, 0, 0])), q = M.cross(u, p);
  let best = null;
  for (let i = 0; i < 72; i++) {
    const t = (i / 72) * 2 * Math.PI, d = M.add(M.mul(p, Math.cos(t)), M.mul(q, Math.sin(t))), k = M.dot(d, now) - (Math.abs(d[2]) > 0.94 ? 0.5 : 0);
    if (!best || k > best.k) best = { k, d };
  }
  const { d } = best, el = Math.asin(M.clamp(d[2], -1, 1));
  return { d, az: (Math.atan2(d[1], d[0]) * 180) / Math.PI, el: (el * 180) / Math.PI };
}

/** The plane through the stick that faces the viewer: what lies before it is taken away. */
export function cutAlong(s, d) {
  const o = M.mul(M.add(s.a, s.b), 0.5), u = M.unit(M.sub(s.b, s.a));
  return { plane: [...d, -M.dot(d, o)], o, u, v: M.cross(d, u) };
}
