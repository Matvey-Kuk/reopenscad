//! Bounding-volume hierarchy over triangles: the broad phase.
//!
//! Boxes are exact `f64` bounds of explicit input triangles, so a box test
//! never misses a true intersection. Ray traversal pads its arithmetic so it
//! is conservative too. Construction is deterministic.

use crate::iv::Iv;

pub type Aabb = ([f64; 3], [f64; 3]);

#[derive(Clone, Debug)]
struct Node {
    lo: [f64; 3],
    hi: [f64; 3],
    /// Leaf: first item in `order`. Inner: index of the left child (the right
    /// child follows the left subtree and is stored in `right`).
    start: u32,
    /// Leaf: item count (> 0). Inner: 0.
    count: u32,
    right: u32,
}

/// The plane of a triangle, with a distance: for passing over what is
/// certainly farther than that from the plane, all on one side. Plain
/// floating point with its errors bounded, so "certainly" holds for the
/// plane as exact arithmetic has it: a large flat triangle's box takes in
/// much that is nowhere near its plane.
pub struct Slab {
    at: [f64; 3],
    n: [f64; 3],
    bound: [f64; 3],
    far: f64,
    unit: f64,
}

impl Slab {
    /// The plane of `t`. Heights above it are those of the normal
    /// `(t1 - t0) x (t2 - t0)`, not of unit length, with every difference
    /// of coordinates multiplied by `unit` first; `far` is in those
    /// terms, per unit length of that normal. `None` for a triangle
    /// without a plane.
    pub fn of(t: &[[f64; 3]; 3], unit: f64, far: f64) -> Option<Slab> {
        let d = |a: &[f64; 3], b: &[f64; 3]| [(a[0] - b[0]) * unit, (a[1] - b[1]) * unit, (a[2] - b[2]) * unit];
        let (u, v) = (d(&t[1], &t[0]), d(&t[2], &t[0]));
        let n = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
        let len = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
        if !(len > 0.0) || !len.is_finite() {
            return None;
        }
        let perm = [
            (u[1] * v[2]).abs() + (u[2] * v[1]).abs(),
            (u[2] * v[0]).abs() + (u[0] * v[2]).abs(),
            (u[0] * v[1]).abs() + (u[1] * v[0]).abs(),
        ];
        // Per unit of distance along each axis, how far off a height can
        // be, and several times that: the normal's components are off by
        // a few rounding errors of their two products, the differences
        // and products that make a height by a few more.
        let bound = [0, 1, 2].map(|k| 64.0 * f64::EPSILON * n[k].abs() + 32.0 * f64::EPSILON * perm[k]);
        // (And the distance a little larger than given, for the rounding
        // of whoever compares heights with it.)
        Some(Slab { at: t[0], n, bound, far: far * len * (1.0 + 1e-6), unit })
    }

    /// Whether every point of the box `lo..hi` is certainly more than the
    /// distance above the plane, or every point more than it below.
    #[inline]
    pub fn beyond(&self, lo: &[f64; 3], hi: &[f64; 3]) -> bool {
        let (mut hmin, mut hmax, mut err) = (0.0f64, 0.0f64, 1e-250f64);
        for k in 0..3 {
            let (d0, d1) = ((lo[k] - self.at[k]) * self.unit, (hi[k] - self.at[k]) * self.unit);
            let (a, b) = (self.n[k] * d0, self.n[k] * d1);
            hmin += a.min(b);
            hmax += a.max(b);
            err += self.bound[k] * d0.abs().max(d1.abs());
        }
        hmin - err > self.far || hmax + err < -self.far
    }
}

pub struct Bvh {
    nodes: Vec<Node>,
    order: Vec<u32>,
}

const LEAF: usize = 4;

#[inline]
pub fn boxes_overlap(a: &Aabb, b: &Aabb) -> bool {
    a.0[0] <= b.1[0]
        && b.0[0] <= a.1[0]
        && a.0[1] <= b.1[1]
        && b.0[1] <= a.1[1]
        && a.0[2] <= b.1[2]
        && b.0[2] <= a.1[2]
}

/// For every vertex, the sides of the box `lo..hi` it is beyond, the box
/// taken wider by `pad`: bit `k` for above along axis `k`, bit `3 + k`
/// for below. A triangle whose three corners have a bit in common has its
/// own box (wider by `pad`) clear of the box, and no other has: the test
/// `min - pad > hi || max + pad < lo` on the triangle's box, exactly,
/// read off three bytes. (One pass over the vertices in order instead of
/// three vertices fetched per triangle.)
pub fn beyond(verts: &[[f64; 3]], lo: &[f64; 3], hi: &[f64; 3], pad: f64) -> Vec<u8> {
    verts
        .iter()
        .map(|v| {
            let mut c = 0u8;
            for k in 0..3 {
                c |= ((v[k] - pad > hi[k]) as u8) << k;
                c |= ((v[k] + pad < lo[k]) as u8) << (3 + k);
            }
            c
        })
        .collect()
}

pub fn tri_box(t: &[[f64; 3]; 3]) -> Aabb {
    let mut lo = t[0];
    let mut hi = t[0];
    for p in &t[1..] {
        for k in 0..3 {
            if p[k] < lo[k] {
                lo[k] = p[k];
            }
            if p[k] > hi[k] {
                hi[k] = p[k];
            }
        }
    }
    (lo, hi)
}

impl Bvh {
    /// Builds a tree over `boxes`; item `i` is `boxes[i]`.
    pub fn build(boxes: &[Aabb]) -> Bvh {
        let mut order: Vec<u32> = (0..boxes.len() as u32).collect();
        let cent: Vec<[f64; 3]> = boxes
            .iter()
            .map(|b| [0.5 * (b.0[0] + b.1[0]), 0.5 * (b.0[1] + b.1[1]), 0.5 * (b.0[2] + b.1[2])])
            .collect();
        let mut nodes = Vec::with_capacity(boxes.len() / 2 + 1);
        if !boxes.is_empty() {
            build_rec(boxes, &cent, &mut order, 0, boxes.len(), &mut nodes);
        }
        Bvh { nodes, order }
    }

    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    pub fn root_box(&self) -> Option<Aabb> {
        self.nodes.first().map(|n| (n.lo, n.hi))
    }

    /// Calls `f` for every item whose box overlaps `q` (touching counts).
    pub fn query(&self, q: &Aabb, f: impl FnMut(u32)) {
        self.query_near(q, None, f)
    }

    /// [`Bvh::query`], passing over the parts of the tree whose boxes are
    /// certainly beyond the plane `slab` on one side (see [`Slab`]): the
    /// items there need not be reported. The others come in the same
    /// order as from `query`.
    pub fn query_near(&self, q: &Aabb, slab: Option<&Slab>, mut f: impl FnMut(u32)) {
        if self.nodes.is_empty() {
            return;
        }
        let mut stack = [0u32; 64];
        let mut sp = 1;
        stack[0] = 0;
        while sp > 0 {
            sp -= 1;
            let n = &self.nodes[stack[sp] as usize];
            if !boxes_overlap(&(n.lo, n.hi), q) {
                continue;
            }
            if slab.is_some_and(|s| s.beyond(&n.lo, &n.hi)) {
                continue;
            }
            if n.count > 0 {
                for &i in &self.order[n.start as usize..(n.start + n.count) as usize] {
                    f(i);
                }
            } else {
                stack[sp] = n.start;
                stack[sp + 1] = n.right;
                sp += 2;
            }
        }
    }

    /// Calls `f` for every item whose box the ray from `o` (an enclosure of
    /// the origin) along `dir` may touch.
    pub fn ray(&self, o: &[Iv; 3], dir: &[f64; 3], mut f: impl FnMut(u32)) {
        if self.nodes.is_empty() {
            return;
        }
        let inv = [1.0 / dir[0], 1.0 / dir[1], 1.0 / dir[2]];
        let mut stack = [0u32; 64];
        let mut sp = 1;
        stack[0] = 0;
        while sp > 0 {
            sp -= 1;
            let n = &self.nodes[stack[sp] as usize];
            if !ray_box(o, dir, &inv, &n.lo, &n.hi) {
                continue;
            }
            if n.count > 0 {
                for &i in &self.order[n.start as usize..(n.start + n.count) as usize] {
                    f(i);
                }
            } else {
                stack[sp] = n.start;
                stack[sp + 1] = n.right;
                sp += 2;
            }
        }
    }
}

/// Conservative ray/box test: never false when the true ray touches the box.
///
/// Why the padding is enough. The origin is an interval that contains the
/// true origin, and the nearest and farthest ends are taken from it, so
/// the only errors are those of the three floating-point steps: the
/// difference, the reciprocal of the direction and their product, each
/// correct to half a unit in the last place of its own result (a relative
/// error of 2^-53, cancellation included). Together that is under
/// 3.1 * 2^-53 of the product; `PAD` allows 16 * 2^-53. A product too
/// small to be a normal number is off by at most the smallest subnormal,
/// which `MIN_POSITIVE` covers. This needs the direction's components to
/// be zero or to have normal reciprocals: the callers pass axis directions
/// and the fixed directions of `classify` (components of ordinary size), and
/// coordinates are within `mesh::MAX_COORD`, so nothing overflows. (A
/// product that did overflow would give a NaN bound, which no comparison
/// below acts on: the box would be kept.)
#[inline]
fn ray_box(o: &[Iv; 3], dir: &[f64; 3], inv: &[f64; 3], lo: &[f64; 3], hi: &[f64; 3]) -> bool {
    const PAD: f64 = 8.0 * f64::EPSILON;
    let mut tn = 0.0f64;
    let mut tf = f64::INFINITY;
    for k in 0..3 {
        if dir[k] == 0.0 {
            if o[k].hi < lo[k] || o[k].lo > hi[k] {
                return false;
            }
            continue;
        }
        let (near, far) = if dir[k] > 0.0 {
            ((lo[k] - o[k].hi) * inv[k], (hi[k] - o[k].lo) * inv[k])
        } else {
            ((hi[k] - o[k].lo) * inv[k], (lo[k] - o[k].hi) * inv[k])
        };
        let near = near - near.abs() * PAD - f64::MIN_POSITIVE;
        let far = far + far.abs() * PAD + f64::MIN_POSITIVE;
        if near > tn {
            tn = near;
        }
        if far < tf {
            tf = far;
        }
        if tn > tf {
            return false;
        }
    }
    true
}

fn build_rec(
    boxes: &[Aabb],
    cent: &[[f64; 3]],
    order: &mut [u32],
    start: usize,
    end: usize,
    nodes: &mut Vec<Node>,
) -> u32 {
    let mut lo = [f64::INFINITY; 3];
    let mut hi = [f64::NEG_INFINITY; 3];
    let mut clo = [f64::INFINITY; 3];
    let mut chi = [f64::NEG_INFINITY; 3];
    for &i in &order[start..end] {
        let b = &boxes[i as usize];
        let c = &cent[i as usize];
        for k in 0..3 {
            lo[k] = lo[k].min(b.0[k]);
            hi[k] = hi[k].max(b.1[k]);
            clo[k] = clo[k].min(c[k]);
            chi[k] = chi[k].max(c[k]);
        }
    }
    let me = nodes.len() as u32;
    nodes.push(Node { lo, hi, start: start as u32, count: (end - start) as u32, right: 0 });
    if end - start <= LEAF {
        return me;
    }
    let ext = [chi[0] - clo[0], chi[1] - clo[1], chi[2] - clo[2]];
    let axis = if ext[0] >= ext[1] && ext[0] >= ext[2] {
        0
    } else if ext[1] >= ext[2] {
        1
    } else {
        2
    };
    let mid = (start + end) / 2;
    order[start..end].select_nth_unstable_by(mid - start, |&a, &b| {
        cent[a as usize][axis]
            .partial_cmp(&cent[b as usize][axis])
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(a.cmp(&b))
    });
    let left = build_rec(boxes, cent, order, start, mid, nodes);
    let right = build_rec(boxes, cent, order, mid, end, nodes);
    let n = &mut nodes[me as usize];
    n.start = left;
    n.count = 0;
    n.right = right;
    me
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::predicates::orient3d;
    use crate::testkit::Rng;

    /// A box that a slab says is beyond its plane has all eight corners
    /// strictly on one side of it, by exact arithmetic; and boxes clear of
    /// the plane by a good margin are found to be.
    #[test]
    fn slab_passes_over_only_what_is_beyond() {
        let mut rng = Rng::new(7);
        let (mut said, mut clear) = (0, 0);
        for round in 0..200_000 {
            // Triangles and boxes of all sizes, many of them nearly
            // touching the plane, some far from the origin.
            let shift = if round % 3 == 0 { 1e6 } else { 0.0 };
            let size = [1e-3, 1.0, 1e3][round % 3];
            let point = |rng: &mut Rng| [0, 1, 2].map(|_| shift + rng.range(-size, size));
            let t = [point(&mut rng), point(&mut rng), point(&mut rng)];
            let c = if round % 2 == 0 {
                // On the plane, but for rounding, then moved off it a little.
                let (u, v) = (rng.range(0.0, 1.0), rng.range(0.0, 1.0));
                let off = [0.0, 1e-12, 1e-6, 1e-2][round % 4] * size;
                [0, 1, 2].map(|k| t[0][k] + u * (t[1][k] - t[0][k]) + v * (t[2][k] - t[0][k]) + rng.range(-off, off))
            } else {
                point(&mut rng)
            };
            let half = [0, 1, 2].map(|_| rng.range(0.0, 1e-3 * size));
            let (lo, hi) = ([0, 1, 2].map(|k| c[k] - half[k]), [0, 1, 2].map(|k| c[k] + half[k]));
            let Some(slab) = Slab::of(&t, 1.0, 0.0) else { continue };
            let sides: Vec<i32> = (0..8)
                .map(|i| {
                    let p = [0, 1, 2].map(|k| if i >> k & 1 == 0 { lo[k] } else { hi[k] });
                    orient3d(&t[0], &t[1], &t[2], &p)
                })
                .collect();
            let one_side = sides[0] != 0 && sides.iter().all(|&s| s == sides[0]);
            if slab.beyond(&lo, &hi) {
                said += 1;
                assert!(one_side, "triangle {t:?}, box {lo:?} {hi:?}: sides {sides:?}");
            }
            clear += one_side as usize;
        }
        // (Not so careful as to be of no use.)
        assert!(said > 50_000 && said * 10 > clear * 9, "{said} of {clear}");
    }
}
