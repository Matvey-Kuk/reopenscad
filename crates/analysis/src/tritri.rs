//! Triangle-pair kernels: closest points, exact intersection, separating axes, and the
//! continuous test for a translating triangle.

use crate::v::*;
use reopenscad_geom::predicates::{dominant_axis, drop_axis, orient2d, orient3d};

/// Closest point of triangle `t` to `p`.
pub fn closest_on_tri(p: &V3, t: &[V3; 3]) -> V3 {
    let (a, b, c) = (t[0], t[1], t[2]);
    let ab = sub(b, a);
    let ac = sub(c, a);
    let ap = sub(*p, a);
    let d1 = dot(ab, ap);
    let d2 = dot(ac, ap);
    if d1 <= 0.0 && d2 <= 0.0 {
        return a;
    }
    let bp = sub(*p, b);
    let d3 = dot(ab, bp);
    let d4 = dot(ac, bp);
    if d3 >= 0.0 && d4 <= d3 {
        return b;
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        let v = d1 / (d1 - d3);
        return add(a, scale(ab, v));
    }
    let cp = sub(*p, c);
    let d5 = dot(ab, cp);
    let d6 = dot(ac, cp);
    if d6 >= 0.0 && d5 <= d6 {
        return c;
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        let w = d2 / (d2 - d6);
        return add(a, scale(ac, w));
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && (d4 - d3) >= 0.0 && (d5 - d6) >= 0.0 {
        let w = (d4 - d3) / ((d4 - d3) + (d5 - d6));
        return add(b, scale(sub(c, b), w));
    }
    let denom = 1.0 / (va + vb + vc);
    let v = vb * denom;
    let w = vc * denom;
    add(a, add(scale(ab, v), scale(ac, w)))
}

/// Closest points of segments `p1 q1` and `p2 q2`.
pub fn closest_seg_seg(p1: &V3, q1: &V3, p2: &V3, q2: &V3) -> (V3, V3) {
    let d1 = sub(*q1, *p1);
    let d2 = sub(*q2, *p2);
    let r = sub(*p1, *p2);
    let a = dot(d1, d1);
    let e = dot(d2, d2);
    let f = dot(d2, r);
    let (s, t);
    if a <= 0.0 && e <= 0.0 {
        return (*p1, *p2);
    }
    if a <= 0.0 {
        s = 0.0;
        t = (f / e).clamp(0.0, 1.0);
    } else {
        let c = dot(d1, r);
        if e <= 0.0 {
            t = 0.0;
            s = (-c / a).clamp(0.0, 1.0);
        } else {
            let b = dot(d1, d2);
            let denom = a * e - b * b;
            let mut ss = if denom > 0.0 { ((b * f - c * e) / denom).clamp(0.0, 1.0) } else { 0.0 };
            let mut tt = (b * ss + f) / e;
            if tt < 0.0 {
                tt = 0.0;
                ss = (-c / a).clamp(0.0, 1.0);
            } else if tt > 1.0 {
                tt = 1.0;
                ss = ((b - c) / a).clamp(0.0, 1.0);
            }
            s = ss;
            t = tt;
        }
    }
    (add(*p1, scale(d1, s)), add(*p2, scale(d2, t)))
}

/// Squared distance and closest points of two triangles that do not intersect: the minimum over
/// the six vertex-face and nine edge-edge pairs.
pub fn tri_tri_closest(a: &[V3; 3], b: &[V3; 3]) -> (f64, V3, V3) {
    let mut best = (f64::INFINITY, a[0], b[0]);
    let mut take = |p: V3, q: V3| {
        let d = sub(q, p);
        let d2 = dot(d, d);
        if d2 < best.0 {
            best = (d2, p, q);
        }
    };
    for p in a {
        take(*p, closest_on_tri(p, b));
    }
    for q in b {
        take(closest_on_tri(q, a), *q);
    }
    for i in 0..3 {
        for j in 0..3 {
            let (p, q) = closest_seg_seg(&a[i], &a[(i + 1) % 3], &b[j], &b[(j + 1) % 3]);
            take(p, q);
        }
    }
    best
}

// ---- exact intersection ----

#[inline]
fn in_tri_2d(p: &[f64; 2], t: &[[f64; 2]; 3]) -> bool {
    let s = [orient2d(&t[0], &t[1], p), orient2d(&t[1], &t[2], p), orient2d(&t[2], &t[0], p)];
    s.iter().all(|&x| x >= 0) || s.iter().all(|&x| x <= 0)
}

#[inline]
fn on_seg_2d(a: &[f64; 2], b: &[f64; 2], p: &[f64; 2]) -> bool {
    // `p` is known to be collinear with `ab`.
    p[0] >= a[0].min(b[0]) && p[0] <= a[0].max(b[0]) && p[1] >= a[1].min(b[1]) && p[1] <= a[1].max(b[1])
}

fn seg_seg_2d(p: &[f64; 2], q: &[f64; 2], a: &[f64; 2], b: &[f64; 2]) -> bool {
    let d1 = orient2d(p, q, a);
    let d2 = orient2d(p, q, b);
    let d3 = orient2d(a, b, p);
    let d4 = orient2d(a, b, q);
    if d1 * d2 < 0 && d3 * d4 < 0 {
        return true;
    }
    (d1 == 0 && on_seg_2d(p, q, a)) || (d2 == 0 && on_seg_2d(p, q, b)) || (d3 == 0 && on_seg_2d(a, b, p)) || (d4 == 0 && on_seg_2d(a, b, q))
}

fn seg_tri_2d(p: &[f64; 2], q: &[f64; 2], t: &[[f64; 2]; 3]) -> bool {
    in_tri_2d(p, t) || in_tri_2d(q, t) || (0..3).any(|i| seg_seg_2d(p, q, &t[i], &t[(i + 1) % 3]))
}

/// Closed segment `pq` against closed triangle `t`; `sp`, `sq` are the sides of `p` and `q`
/// relative to the triangle's plane.
fn seg_tri(p: &V3, q: &V3, sp: i32, sq: i32, t: &[V3; 3]) -> bool {
    if sp * sq > 0 {
        return false;
    }
    if sp == 0 || sq == 0 {
        let (axis, _) = dominant_axis(&t[0], &t[1], &t[2]);
        let t2 = [drop_axis(&t[0], axis), drop_axis(&t[1], axis), drop_axis(&t[2], axis)];
        return match (sp == 0, sq == 0) {
            (true, true) => seg_tri_2d(&drop_axis(p, axis), &drop_axis(q, axis), &t2),
            (true, false) => in_tri_2d(&drop_axis(p, axis), &t2),
            _ => in_tri_2d(&drop_axis(q, axis), &t2),
        };
    }
    let e = [orient3d(p, q, &t[0], &t[1]), orient3d(p, q, &t[1], &t[2]), orient3d(p, q, &t[2], &t[0])];
    !(e.iter().any(|&x| x > 0) && e.iter().any(|&x| x < 0))
}

/// True when the two closed triangles share at least one point. Exact: decided only by
/// orientation predicates on the given coordinates.
pub fn tri_tri_intersect(a: &[V3; 3], b: &[V3; 3]) -> bool {
    let sa = [orient3d(&b[0], &b[1], &b[2], &a[0]), orient3d(&b[0], &b[1], &b[2], &a[1]), orient3d(&b[0], &b[1], &b[2], &a[2])];
    if (sa[0] > 0 && sa[1] > 0 && sa[2] > 0) || (sa[0] < 0 && sa[1] < 0 && sa[2] < 0) {
        return false;
    }
    let sb = [orient3d(&a[0], &a[1], &a[2], &b[0]), orient3d(&a[0], &a[1], &a[2], &b[1]), orient3d(&a[0], &a[1], &a[2], &b[2])];
    if (sb[0] > 0 && sb[1] > 0 && sb[2] > 0) || (sb[0] < 0 && sb[1] < 0 && sb[2] < 0) {
        return false;
    }
    if sa == [0, 0, 0] {
        // Coplanar: overlap of two triangles in their common plane.
        let (axis, _) = dominant_axis(&b[0], &b[1], &b[2]);
        let a2 = [drop_axis(&a[0], axis), drop_axis(&a[1], axis), drop_axis(&a[2], axis)];
        let b2 = [drop_axis(&b[0], axis), drop_axis(&b[1], axis), drop_axis(&b[2], axis)];
        return (0..3).any(|i| seg_tri_2d(&a2[i], &a2[(i + 1) % 3], &b2)) || in_tri_2d(&b2[0], &a2);
    }
    // Different planes: the shared set is a segment whose ends lie on an edge of one triangle.
    for i in 0..3 {
        let j = (i + 1) % 3;
        if seg_tri(&a[i], &a[j], sa[i], sa[j], b) || seg_tri(&b[i], &b[j], sb[i], sb[j], a) {
            return true;
        }
    }
    false
}

/// An approximate point shared by two triangles that are known to intersect.
pub fn touch_point(a: &[V3; 3], b: &[V3; 3]) -> V3 {
    let pierce = |p: V3, q: V3, t: &[V3; 3]| -> Option<V3> {
        let n = tri_normal(t);
        let (hp, hq) = (dot(sub(p, t[0]), n), dot(sub(q, t[0]), n));
        if hp * hq > 0.0 || hp == hq {
            return None;
        }
        let x = add(p, scale(sub(q, p), hp / (hp - hq)));
        let c = closest_on_tri(&x, t);
        if dist(c, x) <= 1e-9 * (1.0 + norm(x)) {
            Some(x)
        } else {
            None
        }
    };
    for i in 0..3 {
        if let Some(x) = pierce(a[i], a[(i + 1) % 3], b) {
            return x;
        }
        if let Some(x) = pierce(b[i], b[(i + 1) % 3], a) {
            return x;
        }
    }
    let (_, p, q) = tri_tri_closest(a, b);
    mid(p, q)
}

// ---- separating axes ----

/// The candidate separating axes of two triangles: both normals, the nine edge cross products
/// and the six in-plane edge normals. Entries 0 and 1 are the unit normals of `a` and `b`.
/// Axes without a usable direction are left out.
#[inline]
fn axes(a: &[V3; 3], b: &[V3; 3], out: &mut [V3; 17]) -> usize {
    let ea = [sub(a[1], a[0]), sub(a[2], a[1]), sub(a[0], a[2])];
    let eb = [sub(b[1], b[0]), sub(b[2], b[1]), sub(b[0], b[2])];
    let na = unit(cross(ea[0], ea[1]));
    let nb = unit(cross(eb[0], eb[1]));
    out[0] = na;
    out[1] = nb;
    let mut n = 2;
    let mut push = |c: V3, scale2: f64, n: &mut usize| {
        let l2 = dot(c, c);
        if l2 > 1e-20 * scale2 && l2 > 0.0 {
            out[*n] = scale(c, 1.0 / l2.sqrt());
            *n += 1;
        }
    };
    for x in &ea {
        for y in &eb {
            push(cross(*x, *y), dot(*x, *x) * dot(*y, *y), &mut n);
        }
    }
    for x in &ea {
        push(cross(na, *x), dot(*x, *x), &mut n);
    }
    for y in &eb {
        push(cross(nb, *y), dot(*y, *y), &mut n);
    }
    n
}

#[inline]
fn span(t: &[V3; 3], n: V3) -> (f64, f64) {
    let (x, y, z) = (dot(t[0], n), dot(t[1], n), dot(t[2], n));
    (x.min(y).min(z), x.max(y).max(z))
}

/// The best separating direction of two triangles.
///
/// Returns a unit direction `n` pointing from `a` towards `b`, and for each vertex of `a` how far
/// it may still move along `n` before it reaches `b`'s extent (`slack`; the smallest is the gap,
/// negative when the triangles overlap by that depth along every axis). `None` for a pair that
/// can be ignored: coplanar within `tol` and facing the same way.
///
/// Two faces that are parallel within `tol` and face each other are oriented by their normals,
/// not by which side happens to be nearer, so that a face passing straight through an opposed
/// face registers as a growing overlap instead of a growing gap.
pub fn separation(a: &[V3; 3], b: &[V3; 3], tol: f64) -> Option<(V3, [f64; 3], f64)> {
    let mut ax = [[0.0; 3]; 17];
    let n = axes(a, b, &mut ax);
    let (flat0, flat1) = flat_axes(a, b, &ax, tol);
    let flat = flat0 || flat1;
    if flat && dot(ax[0], ax[1]) >= 0.0 {
        return None;
    }
    let mut best = (f64::NEG_INFINITY, [0.0; 3]);
    for (k, &d) in ax[..n].iter().enumerate() {
        if d == [0.0; 3] {
            continue;
        }
        let (la, ha) = span(a, d);
        let (lb, hb) = span(b, d);
        let g1 = lb - ha; // b ahead of a along +d
        let g2 = la - hb; // b ahead of a along -d
        let (gap, dir) = if flat && (k < 2 || dot(d, ax[0]).abs() > 0.7) {
            // a's outward normal is the direction a must travel to pass through b. Faces that
            // are already well past each other are back to back and separate the ordinary way.
            if k == 0 && flat0 && g1 >= -2.0 * tol {
                (g1, d)
            } else if k == 1 && flat1 && g2 >= -2.0 * tol {
                (g2, scale(d, -1.0))
            } else if k < 2 && g1.max(g2) > 2.0 * tol {
                if g1 >= g2 {
                    (g1, d)
                } else {
                    (g2, scale(d, -1.0))
                }
            } else {
                continue;
            }
        } else if g1 >= g2 {
            (g1, d)
        } else {
            (g2, scale(d, -1.0))
        };
        if gap > best.0 {
            best = (gap, dir);
        }
    }
    let d = best.1;
    let (lb, _) = span(b, d);
    let slack = [lb - dot(a[0], d), lb - dot(a[1], d), lb - dot(a[2], d)];
    Some((d, slack, best.0))
}

/// Whether `b` lies within `2 tol` of a plane parallel to `a` (first), and `a` of one parallel
/// to `b` (second).
#[inline]
fn flat_axes(a: &[V3; 3], b: &[V3; 3], ax: &[V3; 17], tol: f64) -> (bool, bool) {
    let (lb, hb) = span(b, ax[0]);
    let (la, ha) = span(a, ax[1]);
    (ax[0] != [0.0; 3] && hb - lb <= 2.0 * tol, ax[1] != [0.0; 3] && ha - la <= 2.0 * tol)
}

/// Continuous test for triangle `a` translating along unit `u` against fixed triangle `b`.
///
/// The translations that make the two triangles intersect form the convex polytope `b - a`,
/// which is the intersection of one slab per separating axis. The pair is a hit when the path
/// `u t`, `0 <= t <= tmax`, reaches a point deeper than `tol` inside that polytope: the
/// triangles then cross by more than `tol`, which grazing and sliding contact never do. For two
/// faces parallel within `tol` the polytope is flat; it is a hit when the faces are opposed and
/// `a` passes through `b` by more than `tol` while they overlap in projection.
///
/// Returns the distance at which the pair first touches (not the slightly later point where
/// the overlap reaches `tol`), and whether the pair already overlaps deeper than `tol` at the
/// start.
pub fn sweep_pair(a: &[V3; 3], b: &[V3; 3], u: &V3, tmax: f64, tol: f64) -> Option<(f64, bool)> {
    let mut ax = [[0.0; 3]; 17];
    let n = axes(a, b, &mut ax);
    // Whole polytope, polytope shrunk by tol, and the shrunk polytope without the flat axes.
    let (mut w0, mut w1) = (f64::NEG_INFINITY, f64::INFINITY);
    let (mut s0, mut s1) = (f64::NEG_INFINITY, f64::INFINITY);
    let (mut p0, mut p1) = (f64::NEG_INFINITY, f64::INFINITY);
    // For a flat pair: the offset interval of b relative to a along a's outward direction, and
    // the speed of a along it.
    let mut flat: Option<(f64, f64)> = None;
    #[inline]
    fn clip(t0: &mut f64, t1: &mut f64, lo: f64, hi: f64, v: f64) {
        if v.abs() < 1e-14 {
            if lo > 0.0 || hi < 0.0 {
                *t0 = f64::INFINITY;
            }
        } else {
            let (x, y) = (lo / v, hi / v);
            let (x, y) = if x <= y { (x, y) } else { (y, x) };
            *t0 = t0.max(x);
            *t1 = t1.min(y);
        }
    }
    let (flat0, flat1) = flat_axes(a, b, &ax, tol);
    for (k, &d) in ax[..n].iter().enumerate() {
        if d == [0.0; 3] {
            continue;
        }
        let (la, ha) = span(a, d);
        let (lb, hb) = span(b, d);
        let (lo, hi) = (lb - ha, hb - la);
        let v = dot(d, *u);
        clip(&mut w0, &mut w1, lo, hi, v);
        if w0 > w1 || w0 > tmax || w1 < 0.0 {
            return None;
        }
        if (flat0 || flat1) && (k < 2 || dot(d, ax[0]).abs() > 0.7) {
            if (k == 0 && flat0) || (k == 1 && flat1) {
                clip(&mut s0, &mut s1, lo, hi, v);
                if flat.is_none() {
                    // Along a's outward normal (axis 0) or against b's (axis 1).
                    flat = Some(if k == 0 { (hi, v) } else { (-lo, -v) });
                }
            }
        } else if hi - lo > 2.0 * tol {
            clip(&mut s0, &mut s1, lo + tol, hi - tol, v);
            clip(&mut p0, &mut p1, lo + tol, hi - tol, v);
        } else {
            clip(&mut s0, &mut s1, lo, hi, v);
            clip(&mut p0, &mut p1, lo, hi, v);
        }
        if s0 > s1 {
            return None;
        }
    }
    if s0.max(0.0) > s1.min(tmax) {
        return None;
    }
    if let Some((hi, v)) = flat {
        // Opposed faces, a moving outwards, not already through at the start, and through by
        // more than tol before the path ends or the faces stop overlapping.
        if dot(ax[0], ax[1]) >= 0.0 || v <= 0.0 || hi < -tol {
            return None;
        }
        let through = (hi + tol) / v;
        if through > p1.min(tmax) || through < p0 {
            return None;
        }
        return Some((w0.max(0.0), false));
    }
    Some((w0.max(0.0), s0 <= 0.0))
}
