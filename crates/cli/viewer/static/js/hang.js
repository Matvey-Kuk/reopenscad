// What hangs in the air when a part is printed: the answer of a failed `overhang()` check, in words
// and on the model. The server gives the places (`hangs` of a check); the faces are found here by
// the same rule, so that exactly what was counted is coloured.

import * as M from "./math.js";

/** How many places get a number on the model and a line in the list. */
const MOST = 6;

// the names of the buttons "View from"
const SIDES = [["right", "left"], ["back", "front"], ["top", "bottom"]];
/** `lies on its front side`; `down` points to the bed, in the design. */
export function lies(down) {
  const k = down.findIndex((x) => Math.abs(x) > 0.9999);
  if (k < 0) return "lies tilted";
  const side = SIDES[k][down[k] > 0 ? 0 : 1];
  return side === "bottom" ? "stands upright" : side === "top" ? "lies upside down" : `lies on its ${side} side`;
}

export const area = (x) => (x < 0.1 ? "under 0.1 mm²" : `${x.toLocaleString("en", { maximumFractionDigits: x < 10 ? 1 : 0 })} mm²`);
const places = (n) => (n === 1 ? "in 1 place" : `in ${n.toLocaleString("en")} places`);

/** `Bracket lies on its front side on the bed. 1,826 mm² would hang in the air, in 8 places.` */
export const inWords = (h) => `${h.part} ${lies(h.down)} on the bed. ${area(h.area)} would hang in the air, ${places(h.count)}.`;
const some = (n, one, many = `${one}s`) => `${n.toLocaleString("en")} ${n === 1 ? one : many}`, upTo = (x) => `up to ${+(Math.ceil(10 * x - 1e-6) / 10).toFixed(1)} mm`;
/** What a printer manages by itself, over all parts of a check: `{ text, title }`, or `null` when nothing was left out. */
export function leftOut(all) {
  const l = all.filter((h) => h.excused), sum = (k) => l.reduce((s, h) => s + h.excused[k], 0), top = (k) => Math.max(...l.map((h) => h.excused[k]));
  const [bridges, holes, specks] = ["bridges", "holes", "specks"].map(sum);
  if (!(bridges + holes + specks)) return null;
  const { bridge, hole, line } = l[0].limits;
  const text = [bridges && `${some(bridges, "bridge")} ${upTo(top("longest_bridge"))}`, holes && `${some(holes, "small hole")} ${upTo(top("widest_hole"))}`, specks && some(specks, "speck")].filter(Boolean).join(", ");
  const title = ["These print without supports.", bridge > 0 ? `Bridges count from over ${bridge} mm` : "Every bridge counts", hole > 0 ? `Round holes count from over ${hole} mm across` : "Every hole counts", line > 0 && `A speck is no wider than one printed line, ${line} mm`].filter(Boolean).join("\n");
  return { text: `Not counted: ${text}`, title };
}
/** Where a place begins. */
export const above = (z) => (z < 0.05 ? "right above the bed" : `${+z.toFixed(1)} mm above the bed`);
export const rule = (h) => `Faces that lean more than ${+h.angle.toFixed(1)}° from vertical, with nothing under them`;

/** The places of all parts of a check, the largest first, and what the list leaves out. */
export function spots(hangs) {
  const all = hangs.flatMap((h) => h.regions.map((r) => ({ ...r, part: h.part }))).sort((a, b) => b.area - a.area);
  const list = all.slice(0, MOST).map((r, i) => ({ ...r, n: i + 1 }));
  const sum = (l) => l.reduce((s, r) => s + r.area, 0);
  return { list, more: sum(hangs.map((h) => ({ area: h.count }))) - list.length, rest: Math.max(0, sum(hangs) - sum(list)) };
}

/** The triangles of a part that were counted as hanging: `{index, faces: [{at, normal, area}]}`, in its own coordinates. */
export function faces(p, h) {
  const { angle } = h;
  const { pos, idx } = p, m = p.info.print_matrix, z = m.slice(8, 12), limit = Math.sin((angle * Math.PI) / 180) + 1e-4; // points come rounded: a face at the limit itself stays out
  let bed = Infinity;
  for (let i = 0; i < pos.length; i += 3) bed = Math.min(bed, z[0] * pos[i] + z[1] * pos[i + 1] + z[2] * pos[i + 2] + z[3]);
  const out = [], high = (q) => M.dot(z, q) + z[3] > bed + 1e-4;
  for (let i = 0; i < idx.length; i += 3) {
    const [a, b, c] = [0, 1, 2].map((k) => { const j = 3 * idx[i + k]; return [pos[j], pos[j + 1], pos[j + 2]]; });
    const n = M.cross(M.sub(b, a), M.sub(c, a)), l = M.len(n);
    if (!(l > 0) || -M.dot(z, n) / l <= limit || !(high(a) || high(b) || high(c))) continue;
    out.push({ at: M.mul(M.add(M.add(a, b), c), 1 / 3), normal: M.mul(n, 1 / l), area: l / 2, v: [idx[i], idx[i + 1], idx[i + 2]], src: p.src[i / 3] });
  }
  const kept = counted(out, h);
  return { index: new Uint32Array(kept.flatMap((f) => f.v)), faces: kept };
}

const is = (c, r) => Math.abs(c.area - r.area) <= 0.01 * r.area + 0.01 && M.len(M.sub(c.at, r.at)) <= 0.05 + 0.01 * Math.sqrt(r.area);
/** The pieces cut the way the server cut its places. */
function asCounted(list, regions) {
  const found = (l) => regions.filter((r) => l.some((c) => is(c, r))).length, [a, b] = [pieces(list, true), pieces(list, false)];
  return found(b) > found(a) ? b : a;
}

/** Without the bridges, holes and specks that were left out: a whole piece hangs or none of it, so one place in it tells. */
function counted(list, { regions, count, excused: x }) {
  if (!x || !(x.bridges + x.holes + x.specks)) return list;
  const least = count > regions.length ? regions.at(-1).area : 0; // smaller places are not listed one by one
  const known = new Set(asCounted(list, regions).filter((c) => c.area <= least || regions.some((r) => is(c, r))).flatMap((c) => c.faces));
  const kept = pieces(list, false).filter((c) => c.faces.some((f) => known.has(f))).flatMap((c) => c.faces);
  return kept.length ? kept : list;
}

/** The leaning faces in pieces that share an edge; with `one`, only faces of one statement of the design. */
function pieces(list, one) {
  const up = list.map((_, i) => i), root = (i) => { while (up[i] !== i) i = up[i] = up[up[i]]; return i; }, side = new Map();
  list.forEach((f, i) => {
    for (let k = 0; k < 3; k++) {
      const a = f.v[k], b = f.v[(k + 1) % 3], key = `${a < b ? `${a} ${b}` : `${b} ${a}`} ${one ? f.src : ""}`, o = side.get(key);
      if (o === undefined) side.set(key, i); else up[root(i)] = root(o);
    }
  });
  const by = new Map();
  list.forEach((f, i) => { const r = root(i); if (!by.has(r)) by.set(r, []); by.get(r).push(f); });
  return [...by.values()].map((faces) => {
    const area = faces.reduce((s, f) => s + f.area, 0), at = faces.reduce((s, f) => M.add(s, M.mul(f.at, f.area / area)), [0, 0, 0]);
    const box = faces.reduce((b, f) => M.grow(b, f.at), M.emptyBox()), long = M.len(M.sub(box[1], box[0]));
    return { faces, area, at, wide: area / Math.max(long, Math.sqrt(area)) };
  });
}

/** Puts the number of each place on a face of its own: where it is seen, near the middle. `wide` tells a narrow strip. */
export function anchor(list, places, seen) {
  const free = new Set(asCounted(list, places));
  return places.map((s) => {
    let own = null, best = Infinity;
    for (const c of free) { const d = M.len(M.sub(c.at, s.at)) + Math.abs(Math.sqrt(c.area) - Math.sqrt(s.area)); if (d < best) { best = d; own = c; } }
    if (!own) return { ...s, normal: null, wide: 0 };
    free.delete(own);
    const near = own.faces.map((f) => [M.len(M.sub(f.at, own.at)), f]).sort((a, b) => a[0] - b[0]).map((x) => x[1]), every = Math.ceil(near.length / 60);
    const f = near.find((q, i) => i % every === 0 && seen(q)) || near[0];
    return { ...s, at: f.at, normal: f.normal, wide: own.wide };
  });
}
