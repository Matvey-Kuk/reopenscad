//! Does a mesh cross or touch itself? An exact test.
//!
//! Two triangles are a hit when they have a point in common beyond what
//! they share by construction:
//!
//! - no common corner (compared by position): any common point, touching
//!   included;
//! - one common corner: any common point besides it;
//! - a common edge: only when they lie in one plane on the same side of
//!   the edge (folded flat onto each other);
//! - all three corners in common: always.
//!
//! Every decision is an exact orientation test on the coordinates as they
//! are.

use crate::bvh::{boxes_overlap, tri_box, Aabb, Bvh};
use crate::mesh::Mesh;
use crate::predicates::{dominant_axis, drop_axis, orient2d, orient3d};

/// A triangle's plane in plain floating point, for telling quickly that
/// another triangle is clearly to one side of it: the normal, bounds on
/// its components that allow for their rounding, and a corner.
struct Plane {
    n: [f64; 3],
    bound: [f64; 3],
    at: [f64; 3],
}

impl Plane {
    fn of(t: &[[f64; 3]; 3]) -> Plane {
        let u = [t[1][0] - t[0][0], t[1][1] - t[0][1], t[1][2] - t[0][2]];
        let v = [t[2][0] - t[0][0], t[2][1] - t[0][1], t[2][2] - t[0][2]];
        let n = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
        let perm = [
            (u[1] * v[2]).abs() + (u[2] * v[1]).abs(),
            (u[2] * v[0]).abs() + (u[0] * v[2]).abs(),
            (u[0] * v[1]).abs() + (u[1] * v[0]).abs(),
        ];
        // Per unit of distance along each axis, how far off a height
        // above the plane can be: each component of the normal is off by
        // a few rounding errors of its two products, and the product with
        // the distance by a few more; and (the absolute term) by what
        // underflow may lose.
        let bound = [0, 1, 2].map(|k| 16.0 * f64::EPSILON * n[k].abs() + 8.0 * f64::EPSILON * perm[k] + 1e-280);
        Plane { n, bound, at: t[0] }
    }

    /// Whether all of `q` is certainly on one side, off the plane: the
    /// heights of its corners have one sign and are larger than their
    /// rounding errors can be. (A sufficient test only.)
    #[inline]
    fn clear_of(&self, q: &[[f64; 3]; 3]) -> bool {
        let mut sign = 0.0f64;
        for c in q {
            let d = [c[0] - self.at[0], c[1] - self.at[1], c[2] - self.at[2]];
            let h = self.n[0] * d[0] + self.n[1] * d[1] + self.n[2] * d[2];
            let err = self.bound[0] * d[0].abs() + self.bound[1] * d[1].abs() + self.bound[2] * d[2].abs() + 1e-280;
            if !(h.abs() > err) || h * sign < 0.0 {
                return false;
            }
            sign = h;
        }
        true
    }
}

/// Every pair of triangles `(i, j)`, `i < j`, of a mesh that are a hit;
/// empty for a mesh that does not cross or touch itself. Sorted.
pub fn self_intersections(mesh: &Mesh) -> Vec<(u32, u32)> {
    let tris: Vec<[[f64; 3]; 3]> = (0..mesh.tris.len()).map(|t| mesh.tri(t)).collect();
    let boxes: Vec<_> = tris.iter().map(tri_box).collect();
    let planes: Vec<Plane> = tris.iter().map(Plane::of).collect();
    let bvh = Bvh::build(&boxes);
    let mut out = Vec::new();
    for i in 0..tris.len() {
        bvh.query(&boxes[i], |j| {
            if (j as usize) > i
                && boxes_overlap(&boxes[i], &boxes[j as usize])
                && !planes[i].clear_of(&tris[j as usize])
                && !planes[j as usize].clear_of(&tris[i])
                && improper(&tris[i], &tris[j as usize])
            {
                out.push((i as u32, j));
            }
        });
    }
    out.sort_unstable();
    out
}

/// The hits in which at least one triangle is marked in `touched`, at most
/// `limit` of them. The work is that of the marked triangles and what is
/// near them, plus one plain pass over the others.
pub fn hits_among(mesh: &Mesh, touched: &[bool], limit: usize) -> Vec<(u32, u32)> {
    scan(mesh, touched, limit, 0.0, true)
}

/// The skins alone (see [`hits_or_skins`]).
pub fn skins_among(mesh: &Mesh, touched: &[bool], limit: usize, thin: f64) -> Vec<(u32, u32)> {
    scan(mesh, touched, limit, thin, false)
}

/// Like [`hits_among`], and with `thin > 0` a pair of triangles also
/// counts if the two form a skin: they lie in one plane to within `thin`
/// and overlap there (see [`skin`]).
pub fn hits_or_skins(mesh: &Mesh, touched: &[bool], limit: usize, thin: f64) -> Vec<(u32, u32)> {
    scan(mesh, touched, limit, thin, true)
}

fn scan(mesh: &Mesh, touched: &[bool], limit: usize, thin: f64, exact: bool) -> Vec<(u32, u32)> {
    let mut out = Vec::new();
    let marked: Vec<u32> = (0..mesh.tris.len() as u32).filter(|&t| touched[t as usize]).collect();
    if marked.is_empty() || limit == 0 {
        return out;
    }
    let tris: Vec<[[f64; 3]; 3]> = marked.iter().map(|&t| mesh.tri(t as usize)).collect();
    // (Boxes wider by `thin`, so that what is that near is looked at.)
    let boxes: Vec<Aabb> = tris
        .iter()
        .map(|t| {
            let (lo, hi) = tri_box(t);
            (lo.map(|x| x - thin), hi.map(|x| x + thin))
        })
        .collect();
    let planes: Vec<Plane> = tris.iter().map(Plane::of).collect();
    let bad = |p: &[[f64; 3]; 3], plane_p: &Plane, q: &[[f64; 3]; 3], plane_q: &Plane| -> bool {
        (exact && !plane_p.clear_of(q) && !plane_q.clear_of(p) && improper(p, q)) || (thin > 0.0 && skin(p, q, thin))
    };
    let bvh = Bvh::build(&boxes);
    let Some((lo, hi)) = bvh.root_box() else { return out };
    // The marked triangles against each other: the hits of the triangles
    // `from..to` with later ones, in order, at most `limit`.
    let among = |from: usize, to: usize| -> Vec<(u32, u32)> {
        let mut out = Vec::new();
        for i in from..to {
            let t = &tris[i];
            bvh.query(&boxes[i], |j| {
                if (j as usize) > i
                    && out.len() < limit
                    && boxes_overlap(&boxes[i], &boxes[j as usize])
                    && bad(t, &planes[i], &tris[j as usize], &planes[j as usize])
                {
                    out.push((marked[i], marked[j as usize]));
                }
            });
            if out.len() >= limit {
                break;
            }
        }
        out
    };
    // Many triangles: on several threads, a stretch of the triangles
    // each, the hits put together in the order of the stretches, so the
    // answer is the same as on one thread.
    let threads = if tris.len() < 8192 { 1 } else { std::thread::available_parallelism().map_or(1, |n| n.get()).min(8) };
    if threads < 2 {
        out = among(0, tris.len());
    } else {
        let step = tris.len().div_ceil(4 * threads);
        let next = std::sync::atomic::AtomicUsize::new(0);
        let parts = std::sync::Mutex::new(Vec::new());
        std::thread::scope(|s| {
            for _ in 0..threads {
                s.spawn(|| loop {
                    let k = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    if k * step >= tris.len() {
                        break;
                    }
                    let hits = among(k * step, ((k + 1) * step).min(tris.len()));
                    parts.lock().unwrap().push((k, hits));
                });
            }
        });
        let mut parts = parts.into_inner().unwrap();
        parts.sort_unstable_by_key(|p| p.0);
        for (_, hits) in parts {
            out.extend(hits);
        }
        out.truncate(limit);
    }
    if out.len() >= limit {
        return out;
    }
    // A coarse grid over the marked triangles, to pass over the others
    // that are nowhere near any of them.
    const G: usize = 32;
    let cell = |x: f64, k: usize| -> usize {
        let w = hi[k] - lo[k];
        if !(w > 0.0) {
            return 0;
        }
        (((x - lo[k]) / w * G as f64) as isize).clamp(0, G as isize - 1) as usize
    };
    let mut grid = vec![false; G * G * G];
    // What a coordinate worked out below can be off by, and more.
    let slop = thin + 64.0 * f64::EPSILON * (0..3).fold(0.0f64, |m, k| m.max(lo[k].abs()).max(hi[k].abs()));
    for (b, t) in boxes.iter().zip(&tris) {
        let (c0, c1) = ([0, 1, 2].map(|k| cell(b.0[k], k)), [0, 1, 2].map(|k| cell(b.1[k], k)));
        // A long triangle is marked slab by slab along the axis it
        // spans the most cells of, each slab with the box of the part of
        // the triangle in it: far fewer cells than those of its box.
        let axis = (0..3).fold(0, |m, k| if c1[k] - c0[k] > c1[m] - c0[m] { k } else { m });
        if c1[axis] - c0[axis] < 2 {
            for x in c0[0]..=c1[0] {
                for y in c0[1]..=c1[1] {
                    for z in c0[2]..=c1[2] {
                        grid[(x * G + y) * G + z] = true;
                    }
                }
            }
            continue;
        }
        let w = (hi[axis] - lo[axis]) / G as f64;
        for c in c0[axis]..=c1[axis] {
            // The slab, wider than the cell by more than the rounding of
            // its own bounds (a part put in a neighbouring slab too does
            // no harm).
            let (s0, s1) = (lo[axis] + (c as f64 - 0.01) * w - slop, lo[axis] + (c as f64 + 1.01) * w + slop);
            let mut part: Aabb = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
            let mut add = |p: [f64; 3]| {
                for k in 0..3 {
                    part.0[k] = part.0[k].min(p[k]);
                    part.1[k] = part.1[k].max(p[k]);
                }
            };
            for k in 0..3 {
                let (p, q) = (t[k], t[(k + 1) % 3]);
                if p[axis] >= s0 && p[axis] <= s1 {
                    add(p);
                }
                // Where the side crosses the two ends of the slab.
                for s in [s0, s1] {
                    if (p[axis] < s) != (q[axis] < s) {
                        let u = (s - p[axis]) / (q[axis] - p[axis]);
                        add([0, 1, 2].map(|k| p[k] + u * (q[k] - p[k])));
                    }
                }
            }
            if part.0[0] > part.1[0] {
                continue;
            }
            let (mut d0, mut d1) = ([0, 1, 2].map(|k| cell(part.0[k] - slop, k)), [0, 1, 2].map(|k| cell(part.1[k] + slop, k)));
            d0[axis] = c;
            d1[axis] = c;
            for x in d0[0]..=d1[0] {
                for y in d0[1]..=d1[1] {
                    for z in d0[2]..=d1[2] {
                        grid[(x * G + y) * G + z] = true;
                    }
                }
            }
        }
    }
    let code = crate::bvh::beyond(&mesh.verts, &lo, &hi, thin);
    for t in 0..mesh.tris.len() {
        if touched[t] {
            continue;
        }
        let v = &mesh.tris[t];
        if code[v[0] as usize] & code[v[1] as usize] & code[v[2] as usize] != 0 {
            continue;
        }
        let c = mesh.tris[t].map(|v| mesh.verts[v as usize]);
        let b = tri_box(&c);
        let b = (b.0.map(|x| x - thin), b.1.map(|x| x + thin));
        let (c0, c1) = ([0, 1, 2].map(|k| cell(b.0[k], k)), [0, 1, 2].map(|k| cell(b.1[k], k)));
        let mut near = false;
        'cells: for x in c0[0]..=c1[0] {
            for y in c0[1]..=c1[1] {
                for z in c0[2]..=c1[2] {
                    if grid[(x * G + y) * G + z] {
                        near = true;
                        break 'cells;
                    }
                }
            }
        }
        if !near {
            continue;
        }
        let plane = Plane::of(&c);
        bvh.query(&b, |j| {
            if out.len() < limit && boxes_overlap(&b, &boxes[j as usize]) && bad(&c, &plane, &tris[j as usize], &planes[j as usize]) {
                out.push((t as u32, marked[j as usize]));
            }
        });
        if out.len() >= limit {
            return out;
        }
    }
    out
}

/// Whether two triangles form a skin: every corner of each lies within
/// `thin` of the other's plane, and seen along that plane they overlap in
/// more than a strip `thin` wide. Two such triangles facing opposite ways
/// are a wall or a gap of no thickness (a membrane); facing the same way,
/// a face that is there twice. Triangles side by side in one flat face
/// do not overlap, and are none. Plain floating point: this is a matter
/// of the tolerance, not of topology.
pub fn skin(p: &[[f64; 3]; 3], q: &[[f64; 3]; 3], thin: f64) -> bool {
    let sub = |a: &[f64; 3], b: &[f64; 3]| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    let dot = |a: &[f64; 3], b: &[f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let normal = |t: &[[f64; 3]; 3]| -> Option<[f64; 3]> {
        let (u, v) = (sub(&t[1], &t[0]), sub(&t[2], &t[0]));
        let n = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
        let l = dot(&n, &n).sqrt();
        (l > 0.0 && l.is_finite()).then(|| [n[0] / l, n[1] / l, n[2] / l])
    };
    let (Some(np), Some(nq)) = (normal(p), normal(q)) else { return false };
    if !q.iter().all(|c| dot(&np, &sub(c, &p[0])).abs() <= thin) || !p.iter().all(|c| dot(&nq, &sub(c, &q[0])).abs() <= thin) {
        return false;
    }
    // Seen along the first triangle's plane: what of `q` lies inside `p`.
    let axis = (0..3).fold(0, |m, k| if np[k].abs() > np[m].abs() { k } else { m });
    let flat = |c: &[f64; 3]| [c[(axis + 1) % 3], c[(axis + 2) % 3]];
    let mut a = p.map(|c| flat(&c));
    if (a[1][0] - a[0][0]) * (a[2][1] - a[0][1]) - (a[1][1] - a[0][1]) * (a[2][0] - a[0][0]) < 0.0 {
        a.swap(1, 2);
    }
    // (At most three corners more than the triangle has: no heap.)
    let mut poly = [[0.0f64; 2]; 8];
    let mut len = 3;
    for k in 0..3 {
        poly[k] = flat(&q[k]);
    }
    let mut longest = 0.0f64;
    for k in 0..3 {
        let (e0, e1) = (a[k], a[(k + 1) % 3]);
        longest = longest.max((e1[0] - e0[0]).hypot(e1[1] - e0[1]));
        let side = |c: &[f64; 2]| (e1[0] - e0[0]) * (c[1] - e0[1]) - (e1[1] - e0[1]) * (c[0] - e0[0]);
        let mut next = [[0.0f64; 2]; 8];
        let mut n = 0;
        for i in 0..len {
            let (c, d) = (poly[i], poly[(i + 1) % len]);
            let (sc, sd) = (side(&c), side(&d));
            if sc >= 0.0 && n < 8 {
                next[n] = c;
                n += 1;
            }
            if ((sc > 0.0 && sd < 0.0) || (sc < 0.0 && sd > 0.0)) && n < 8 {
                let t = sc / (sc - sd);
                next[n] = [c[0] + t * (d[0] - c[0]), c[1] + t * (d[1] - c[1])];
                n += 1;
            }
        }
        poly = next;
        len = n;
        if len < 3 {
            return false;
        }
    }
    let mut twice = 0.0;
    for i in 1..len - 1 {
        twice += (poly[i][0] - poly[0][0]) * (poly[i + 1][1] - poly[0][1]) - (poly[i][1] - poly[0][1]) * (poly[i + 1][0] - poly[0][0]);
    }
    0.5 * twice.abs() > thin * longest
}

/// Whether triangles `a b z` and `a b w` lie in one plane with `z` and `w`
/// on the same side of `a b`.
pub(crate) fn folded(a: &[f64; 3], b: &[f64; 3], z: &[f64; 3], w: &[f64; 3]) -> bool {
    // The cheap half first: seen along the first triangle's plane, on
    // one side of the edge.
    let (axis, _) = dominant_axis(a, b, z);
    let f = |p: &[f64; 3]| drop_axis(p, axis);
    let (sz, sw) = (orient2d(&f(a), &f(b), &f(z)), orient2d(&f(a), &f(b), &f(w)));
    sz != 0 && sz == sw && orient3d(a, b, z, w) == 0
}

/// Whether, seen along `axis`, a side of triangle `t` has all of `o`
/// strictly beyond it. Triangles apart in any view are apart.
fn apart_in_view(t: &[[f64; 2]; 3], o: &[[f64; 2]]) -> bool {
    let turn = orient2d(&t[0], &t[1], &t[2]);
    turn != 0 && (0..3).any(|k| o.iter().all(|x| orient2d(&t[k], &t[(k + 1) % 3], x) == -turn))
}

/// Whether, seen along an axis, the segment `a b` has a point in common
/// with triangle `t` (or `t` is seen edge on, and nothing can be said).
fn seg_tri_in_view(a: &[f64; 2], b: &[f64; 2], t: &[[f64; 2]; 3]) -> bool {
    let turn = orient2d(&t[0], &t[1], &t[2]);
    if turn == 0 {
        return true;
    }
    // Apart exactly when a side of the triangle has both ends strictly
    // beyond it, or the triangle is strictly on one side of the segment.
    if (0..3).any(|k| orient2d(&t[k], &t[(k + 1) % 3], a) == -turn && orient2d(&t[k], &t[(k + 1) % 3], b) == -turn) {
        return false;
    }
    let s = [orient2d(a, b, &t[0]), orient2d(a, b, &t[1]), orient2d(a, b, &t[2])];
    !(s.iter().all(|&x| x > 0) || s.iter().all(|&x| x < 0))
}

/// For a triangle `t` whose corners are on the sides `s` of the plane of
/// triangle `o`, none of them across from another and not all three in
/// it: whether the corner or edge it has in that plane meets `o`. `None`
/// when the corners are on both sides (or `o` is too thin to look at).
fn touching(s: &[i32; 3], t: &[[f64; 3]; 3], o: &[[f64; 3]; 3]) -> Option<bool> {
    if s.iter().any(|&x| x > 0) && s.iter().any(|&x| x < 0) {
        return None;
    }
    let (axis, sign) = dominant_axis(&o[0], &o[1], &o[2]);
    if sign == 0 {
        return None;
    }
    let f = |x: &[f64; 3]| drop_axis(x, axis);
    let o2 = [f(&o[0]), f(&o[1]), f(&o[2])];
    let turn = orient2d(&o2[0], &o2[1], &o2[2]);
    if turn == 0 {
        return None;
    }
    let mut zero = [0usize; 3];
    let mut n = 0;
    for k in 0..3 {
        if s[k] == 0 {
            zero[n] = k;
            n += 1;
        }
    }
    match n {
        1 => {
            let x = f(&t[zero[0]]);
            Some((0..3).all(|k| orient2d(&o2[k], &o2[(k + 1) % 3], &x) != -turn))
        }
        2 => Some(seg_tri_in_view(&f(&t[zero[0]]), &f(&t[zero[1]]), &o2)),
        _ => None,
    }
}

fn improper(p: &[[f64; 3]; 3], q: &[[f64; 3]; 3]) -> bool {
    // The corners in common, by place.
    let mut common = [(0usize, 0usize); 3];
    let mut n = 0;
    for i in 0..3 {
        for j in 0..3 {
            if p[i] == q[j] {
                if n == 3 {
                    return true;
                }
                common[n] = (i, j);
                n += 1;
            }
        }
    }
    // Seen along the first triangle's plane: what is apart there is apart,
    // and that takes no arithmetic beyond the plain kind. (Neighbours on
    // one flat face, the bulk of all pairs, are settled here.)
    let (axis, _) = dominant_axis(&p[0], &p[1], &p[2]);
    let f = |x: &[f64; 3]| drop_axis(x, axis);
    let (p2, q2) = ([f(&p[0]), f(&p[1]), f(&p[2])], [f(&q[0]), f(&q[1]), f(&q[2])]);
    match n {
        0 if apart_in_view(&p2, &q2) || apart_in_view(&q2, &p2) => false,
        1 if {
            let (i, j) = common[0];
            !seg_tri_in_view(&p2[(i + 1) % 3], &p2[(i + 2) % 3], &q2) && !seg_tri_in_view(&q2[(j + 1) % 3], &q2[(j + 2) % 3], &p2)
        } =>
        {
            false
        }
        0 => {
            // Most pairs are nowhere near each other: all of one on one
            // side of the other's plane.
            // A triangle across an axis (a face of an upright box): the
            // sides are read off one coordinate.
            let level = (0..3).find(|&k| p[0][k] == p[1][k] && p[0][k] == p[2][k]);
            let sq = match level {
                Some(k) => {
                    let side = |x: f64| if x > p[0][k] { 1 } else if x < p[0][k] { -1 } else { 0 };
                    let s = [side(q[0][k]), side(q[1][k]), side(q[2][k])];
                    if s == [0, 0, 0] {
                        s
                    } else if s.iter().all(|&x| x > 0) || s.iter().all(|&x| x < 0) {
                        return false;
                    } else {
                        [0, 1, 2].map(|k| orient3d(&p[0], &p[1], &p[2], &q[k]))
                    }
                }
                None => [0, 1, 2].map(|k| orient3d(&p[0], &p[1], &p[2], &q[k])),
            };
            if sq.iter().all(|&s| s > 0) || sq.iter().all(|&s| s < 0) {
                return false;
            }
            if sq != [0, 0, 0] {
                // One that only touches the other's plane, with a corner
                // or an edge, meets the other only there.
                if let Some(hit) = touching(&sq, q, p) {
                    return hit;
                }
                let sp = [0, 1, 2].map(|k| orient3d(&q[0], &q[1], &q[2], &p[k]));
                if sp.iter().all(|&s| s > 0) || sp.iter().all(|&s| s < 0) {
                    return false;
                }
                if let Some(hit) = touching(&sp, p, q) {
                    return hit;
                }
            }
            if sq == [0, 0, 0] {
                // In one plane: apart exactly when a side of one has all
                // of the other strictly beyond it.
                let (axis, sign) = dominant_axis(&p[0], &p[1], &p[2]);
                if sign != 0 {
                    let f = |x: &[f64; 3]| drop_axis(x, axis);
                    let (p2, q2) = ([f(&p[0]), f(&p[1]), f(&p[2])], [f(&q[0]), f(&q[1]), f(&q[2])]);
                    for (t, o) in [(&p2, &q2), (&q2, &p2)] {
                        let turn = orient2d(&t[0], &t[1], &t[2]);
                        if turn == 0 {
                            return tri_tri(p, q);
                        }
                        for k in 0..3 {
                            if o.iter().all(|x| orient2d(&t[k], &t[(k + 1) % 3], x) == -turn) {
                                return false;
                            }
                        }
                    }
                    return true;
                }
            }
            tri_tri(p, q)
        }
        1 => {
            let (i, j) = common[0];
            // Beyond the common corner they can only meet through the edge
            // of one that is opposite to it.
            seg_tri(&p[(i + 1) % 3], &p[(i + 2) % 3], q) || seg_tri(&q[(j + 1) % 3], &q[(j + 2) % 3], p)
        }
        2 => {
            let (z, w) = ((0..3).find(|i| common[..2].iter().all(|c| c.0 != *i)), (0..3).find(|j| common[..2].iter().all(|c| c.1 != *j)));
            match (z, w) {
                (Some(z), Some(w)) => folded(&p[common[0].0], &p[common[1].0], &p[z], &q[w]),
                _ => true,
            }
        }
        _ => true,
    }
}

/// Whether two triangles have a point in common: some edge of one meets
/// the other.
fn tri_tri(p: &[[f64; 3]; 3], q: &[[f64; 3]; 3]) -> bool {
    (0..3).any(|k| seg_tri(&p[k], &p[(k + 1) % 3], q) || seg_tri(&q[k], &q[(k + 1) % 3], p))
}

/// Whether the segment `a b` has a point in common with triangle `t`.
fn seg_tri(a: &[f64; 3], b: &[f64; 3], t: &[[f64; 3]; 3]) -> bool {
    let (sa, sb) = (orient3d(&t[0], &t[1], &t[2], a), orient3d(&t[0], &t[1], &t[2], b));
    if sa * sb > 0 {
        return false;
    }
    let (axis, _) = dominant_axis(&t[0], &t[1], &t[2]);
    let f = |p: &[f64; 3]| drop_axis(p, axis);
    let t2 = [f(&t[0]), f(&t[1]), f(&t[2])];
    let inside = |x: &[f64; 2]| {
        let s = [orient2d(&t2[0], &t2[1], x), orient2d(&t2[1], &t2[2], x), orient2d(&t2[2], &t2[0], x)];
        s.iter().all(|&v| v >= 0) || s.iter().all(|&v| v <= 0)
    };
    match (sa, sb) {
        (0, 0) => {
            // In the triangle's plane.
            let (a2, b2) = (f(a), f(b));
            inside(&a2) || inside(&b2) || (0..3).any(|k| segs_meet(&a2, &b2, &t2[k], &t2[(k + 1) % 3]))
        }
        (0, _) => inside(&f(a)),
        (_, 0) => inside(&f(b)),
        _ => {
            let e = [orient3d(a, b, &t[0], &t[1]), orient3d(a, b, &t[1], &t[2]), orient3d(a, b, &t[2], &t[0])];
            e.iter().all(|&v| v >= 0) || e.iter().all(|&v| v <= 0)
        }
    }
}

fn segs_meet(p0: &[f64; 2], p1: &[f64; 2], q0: &[f64; 2], q1: &[f64; 2]) -> bool {
    let (o1, o2, o3, o4) = (orient2d(q0, q1, p0), orient2d(q0, q1, p1), orient2d(p0, p1, q0), orient2d(p0, p1, q1));
    if o1 == 0 && o2 == 0 && o3 == 0 && o4 == 0 {
        let c = if (p0[0] - p1[0]).abs() >= (p0[1] - p1[1]).abs() { 0 } else { 1 };
        return p0[c].min(p1[c]) <= q0[c].max(q1[c]) && q0[c].min(q1[c]) <= p0[c].max(p1[c]);
    }
    o1 * o2 <= 0 && o3 * o4 <= 0
}

