//! Nearest-surface queries on a triangle mesh: a BVH built from a Morton
//! order of triangle centroids. Works on open meshes and millions of
//! triangles; construction is deterministic.

type V3 = [f64; 3];

#[inline]
fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
#[inline]
fn dot(a: V3, b: V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
#[inline]
fn cross(a: V3, b: V3) -> V3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

#[derive(Clone, Copy)]
struct Node {
    lo: [f32; 3],
    hi: [f32; 3],
    /// Inner: left child. Leaf: first entry in `order`.
    a: u32,
    /// Inner: right child. Leaf: `LEAF | count`.
    b: u32,
}

const LEAF: u32 = 1 << 31;
const LEAF_SIZE: usize = 4;

/// Result of a nearest-surface query.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hit {
    /// Distance to the surface, mm (>= 0).
    pub dist: f64,
    /// The same distance, negative when the query point is behind the nearest
    /// triangle (inside a closed, outward-wound mesh).
    pub signed: f64,
    pub point: V3,
    pub tri: u32,
}

/// Search index over the triangles of one mesh.
pub struct SurfaceIndex<'a> {
    verts: &'a [V3],
    tris: &'a [[u32; 3]],
    nodes: Vec<Node>,
    order: Vec<u32>,
}

fn f32_down(v: f64) -> f32 {
    let f = v as f32;
    if (f as f64) > v {
        f32::from_bits(if f > 0.0 { f.to_bits() - 1 } else if f < 0.0 { f.to_bits() + 1 } else { 0x8000_0001 })
    } else {
        f
    }
}
fn f32_up(v: f64) -> f32 {
    -f32_down(-v)
}

#[inline]
fn spread(v: u64) -> u64 {
    let mut x = v & 0x1f_ffff;
    x = (x | x << 32) & 0x1f00000000ffff;
    x = (x | x << 16) & 0x1f0000ff0000ff;
    x = (x | x << 8) & 0x100f00f00f00f00f;
    x = (x | x << 4) & 0x10c30c30c30c30c3;
    x = (x | x << 2) & 0x1249249249249249;
    x
}

impl<'a> SurfaceIndex<'a> {
    /// Builds the index. Triangles with out-of-range indices or non-finite
    /// corners are ignored.
    pub fn build(verts: &'a [V3], tris: &'a [[u32; 3]]) -> SurfaceIndex<'a> {
        let ok = |t: &[u32; 3]| t.iter().all(|i| (*i as usize) < verts.len() && verts[*i as usize].iter().all(|c| c.is_finite()));
        let mut lo = [f64::INFINITY; 3];
        let mut hi = [f64::NEG_INFINITY; 3];
        for t in tris.iter().filter(|t| ok(t)) {
            for i in t {
                let p = verts[*i as usize];
                for k in 0..3 {
                    lo[k] = lo[k].min(p[k]);
                    hi[k] = hi[k].max(p[k]);
                }
            }
        }
        let inv: Vec<f64> = (0..3).map(|k| if hi[k] > lo[k] { 2097151.0 / (hi[k] - lo[k]) / 3.0 } else { 0.0 }).collect();
        // Parallel Morton codes, then one sort.
        let n = tris.len();
        const CH: usize = 1 << 16;
        let parts = crate::par::par_map(n.div_ceil(CH), |j| {
            let mut out = Vec::with_capacity(CH);
            for i in j * CH..((j + 1) * CH).min(n) {
                let t = &tris[i];
                if !ok(t) {
                    continue;
                }
                let (a, b, c) = (verts[t[0] as usize], verts[t[1] as usize], verts[t[2] as usize]);
                let mut code = 0u64;
                for k in 0..3 {
                    let q = ((a[k] + b[k] + c[k] - 3.0 * lo[k]) * inv[k]) as u64;
                    code |= spread(q.min(0x1f_ffff)) << (2 - k);
                }
                out.push((code, i as u32));
            }
            out
        });
        let mut keyed: Vec<(u64, u32)> = Vec::with_capacity(n);
        for p in parts {
            keyed.extend_from_slice(&p);
        }
        keyed.sort_unstable();
        let mut idx = SurfaceIndex { verts, tris, nodes: Vec::with_capacity(keyed.len() / 2 + 2), order: keyed.iter().map(|k| k.1).collect() };
        if !keyed.is_empty() {
            idx.build_node(&keyed, 0, keyed.len(), 62);
        }
        idx
    }

    fn build_node(&mut self, keyed: &[(u64, u32)], lo: usize, hi: usize, mut bit: i32) -> u32 {
        let me = self.nodes.len() as u32;
        self.nodes.push(Node { lo: [0.0; 3], hi: [0.0; 3], a: 0, b: 0 });
        if hi - lo <= LEAF_SIZE {
            let mut l = [f64::INFINITY; 3];
            let mut h = [f64::NEG_INFINITY; 3];
            for k in lo..hi {
                for i in self.tris[self.order[k] as usize] {
                    let p = self.verts[i as usize];
                    for c in 0..3 {
                        l[c] = l[c].min(p[c]);
                        h[c] = h[c].max(p[c]);
                    }
                }
            }
            self.nodes[me as usize] = Node { lo: l.map(f32_down), hi: h.map(f32_up), a: lo as u32, b: LEAF | (hi - lo) as u32 };
            return me;
        }
        let mut split = lo;
        while bit >= 0 {
            let mask = 1u64 << bit;
            split = lo + keyed[lo..hi].partition_point(|k| k.0 & mask == 0);
            bit -= 1;
            if split > lo && split < hi {
                break;
            }
        }
        if split == lo || split == hi {
            split = (lo + hi) / 2;
        }
        let a = self.build_node(keyed, lo, split, bit);
        let b = self.build_node(keyed, split, hi, bit);
        let (na, nb) = (self.nodes[a as usize], self.nodes[b as usize]);
        let mut l = na.lo;
        let mut h = na.hi;
        for c in 0..3 {
            l[c] = l[c].min(nb.lo[c]);
            h[c] = h[c].max(nb.hi[c]);
        }
        self.nodes[me as usize] = Node { lo: l, hi: h, a, b };
        me
    }

    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    #[inline]
    fn box_d2(n: &Node, p: V3) -> f64 {
        let mut d2 = 0.0;
        for k in 0..3 {
            let d = (n.lo[k] as f64 - p[k]).max(p[k] - n.hi[k] as f64).max(0.0);
            d2 += d * d;
        }
        d2
    }

    /// Nearest point on the surface to `p`. `None` for an empty index.
    pub fn nearest(&self, p: V3) -> Option<Hit> {
        if self.nodes.is_empty() || !p.iter().all(|c| c.is_finite()) {
            return None;
        }
        let mut best = f64::INFINITY;
        let mut best_q = [0.0; 3];
        let mut best_tri = 0u32;
        let mut best_side = 0.0f64;
        let mut stack = [(0u32, 0.0f64); 160];
        let mut sp = 1;
        stack[0] = (0, Self::box_d2(&self.nodes[0], p));
        while sp > 0 {
            sp -= 1;
            let (ni, d2) = stack[sp];
            // Slack keeps exact ties alive so the sign tie-break sees them.
            if d2 > best * (1.0 + 1e-11) + 1e-22 {
                continue;
            }
            let n = &self.nodes[ni as usize];
            if n.b & LEAF != 0 {
                for k in 0..(n.b & !LEAF) {
                    let ti = self.order[(n.a + k) as usize];
                    let t = self.tris[ti as usize];
                    let (a, b, c) = (self.verts[t[0] as usize], self.verts[t[1] as usize], self.verts[t[2] as usize]);
                    let q = closest_on_triangle(p, a, b, c);
                    let v = sub(p, q);
                    let d = dot(v, v);
                    let nrm = cross(sub(b, a), sub(c, a));
                    let nl = dot(nrm, nrm).sqrt();
                    let side = if nl > 0.0 { dot(v, nrm) / nl } else { 0.0 };
                    let tie = best.is_finite() && (d - best).abs() <= best * 1e-12 + 1e-24;
                    // On an edge or corner several triangles tie; the one the
                    // point is most squarely in front of (or behind) gives
                    // the right sign.
                    if tie {
                        if side.abs() > best_side.abs() {
                            best_q = q;
                            best_tri = ti;
                            best_side = side;
                        }
                        best = best.min(d);
                    } else if d < best {
                        best = d;
                        best_q = q;
                        best_tri = ti;
                        best_side = side;
                    }
                }
            } else {
                let (da, db) = (Self::box_d2(&self.nodes[n.a as usize], p), Self::box_d2(&self.nodes[n.b as usize], p));
                let (first, second) = if da <= db { ((n.a, da), (n.b, db)) } else { ((n.b, db), (n.a, da)) };
                if sp + 2 <= stack.len() {
                    stack[sp] = second;
                    stack[sp + 1] = first;
                    sp += 2;
                }
            }
        }
        if !best.is_finite() {
            return None;
        }
        let dist = best.sqrt();
        Some(Hit { dist, signed: if best_side < 0.0 { -dist } else { dist }, point: best_q, tri: best_tri })
    }
}

/// Closest point to `p` on triangle `abc` (Ericson, Real-Time Collision
/// Detection, 5.1.5).
pub fn closest_on_triangle(p: V3, a: V3, b: V3, c: V3) -> V3 {
    let ab = sub(b, a);
    let ac = sub(c, a);
    let ap = sub(p, a);
    let d1 = dot(ab, ap);
    let d2 = dot(ac, ap);
    if d1 <= 0.0 && d2 <= 0.0 {
        return a;
    }
    let bp = sub(p, b);
    let d3 = dot(ab, bp);
    let d4 = dot(ac, bp);
    if d3 >= 0.0 && d4 <= d3 {
        return b;
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        let v = d1 / (d1 - d3);
        return [a[0] + ab[0] * v, a[1] + ab[1] * v, a[2] + ab[2] * v];
    }
    let cp = sub(p, c);
    let d5 = dot(ab, cp);
    let d6 = dot(ac, cp);
    if d6 >= 0.0 && d5 <= d6 {
        return c;
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        let w = d2 / (d2 - d6);
        return [a[0] + ac[0] * w, a[1] + ac[1] * w, a[2] + ac[2] * w];
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && (d4 - d3) >= 0.0 && (d5 - d6) >= 0.0 {
        let w = (d4 - d3) / ((d4 - d3) + (d5 - d6));
        return [b[0] + (c[0] - b[0]) * w, b[1] + (c[1] - b[1]) * w, b[2] + (c[2] - b[2]) * w];
    }
    let denom = va + vb + vc;
    if denom == 0.0 {
        return a;
    }
    let v = vb / denom;
    let w = vc / denom;
    [a[0] + ab[0] * v + ac[0] * w, a[1] + ab[1] * v + ac[1] * w, a[2] + ab[2] * v + ac[2] * w]
}
