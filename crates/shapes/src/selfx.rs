//! Does a mesh cross itself? An exact test.
//!
//! [`self_intersections`] finds every pair of triangles that meet where
//! they should not. All decisions are exact orientation tests on the `f64`
//! coordinates as given, so there is no tolerance: a twisted extrusion or a
//! sweep either crosses itself or it does not.
//!
//! Two triangles are a hit when they have a point in common beyond what
//! they share by construction:
//!
//! * no common corner: any common point, touching included;
//! * one common corner (compared by position): any common point other
//!   than that corner;
//! * a common edge: only when they lie in one plane on the same side of
//!   the edge (folded flat onto each other);
//! * all three corners in common: always.

use crate::predicates::{orient2d, P2};
use crate::transform::V3;
use reopenscad_geom::bvh::{tri_box, Aabb, Bvh};
use reopenscad_geom::predicates::orient3d as orient3d_exact;
use reopenscad_geom::Mesh;

/// Every pair of triangles `(i, j)`, `i < j`, that cross or touch beyond
/// their shared corners or edge. Empty for a mesh that does not cross
/// itself. Sorted.
pub fn self_intersections(mesh: &Mesh) -> Vec<(u32, u32)> {
    find(mesh, usize::MAX)
}

/// The first few crossing pairs (at most `limit`); cheaper when a mesh is
/// badly tangled and only a yes or no is needed.
pub fn self_intersections_up_to(mesh: &Mesh, limit: usize) -> Vec<(u32, u32)> {
    find(mesh, limit)
}

fn find(mesh: &Mesh, limit: usize) -> Vec<(u32, u32)> {
    let n = mesh.tris.len();
    let tris: Vec<[V3; 3]> = (0..n).map(|t| mesh.tri(t)).collect();
    let boxes: Vec<Aabb> = tris.iter().map(tri_box).collect();
    let bvh = Bvh::build(&boxes);
    let mut out: Vec<(u32, u32)> = Vec::new();
    for i in 0..n {
        if out.len() >= limit {
            break;
        }
        let a = &tris[i];
        bvh.query(&boxes[i], |j| {
            if (j as usize) > i && out.len() < limit && triangles_meet(a, &tris[j as usize]) {
                out.push((i as u32, j));
            }
        });
    }
    out.sort_unstable();
    out
}

/// Exact orientation with a quick answer when the plain determinant is
/// clearly away from zero (Shewchuk's static bound).
#[inline]
fn orient3d(a: &V3, b: &V3, c: &V3, d: &V3) -> i32 {
    let (adx, ady, adz) = (a[0] - d[0], a[1] - d[1], a[2] - d[2]);
    let (bdx, bdy, bdz) = (b[0] - d[0], b[1] - d[1], b[2] - d[2]);
    let (cdx, cdy, cdz) = (c[0] - d[0], c[1] - d[1], c[2] - d[2]);
    let (bc1, bc2) = (bdx * cdy, cdx * bdy);
    let (ca1, ca2) = (cdx * ady, adx * cdy);
    let (ab1, ab2) = (adx * bdy, bdx * ady);
    let det = adz * (bc1 - bc2) + bdz * (ca1 - ca2) + cdz * (ab1 - ab2);
    let permanent = (bc1.abs() + bc2.abs()) * adz.abs() + (ca1.abs() + ca2.abs()) * bdz.abs() + (ab1.abs() + ab2.abs()) * cdz.abs();
    let bound = 7.771_561_172_376_103e-16 * permanent;
    if permanent > 1e-250 && (det > bound || -det > bound) {
        // same sign convention as the exact predicate: checked in the tests
        let s = if det > 0.0 { 1 } else { -1 };
        return s * SIGN;
    }
    orient3d_exact(a, b, c, d)
}

/// The exact predicate's sign relative to the determinant above.
const SIGN: i32 = -1;

fn boxes_meet(a: &[V3], b: &[V3]) -> bool {
    (0..3).all(|k| {
        let (alo, ahi) = a.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |m, p| (m.0.min(p[k]), m.1.max(p[k])));
        let (blo, bhi) = b.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |m, p| (m.0.min(p[k]), m.1.max(p[k])));
        alo <= bhi && blo <= ahi
    })
}

/// The exact test described in the module documentation.
pub fn triangles_meet(a: &[V3; 3], b: &[V3; 3]) -> bool {
    // corners in common, by position
    let mut pair: [(usize, usize); 3] = [(9, 9); 3];
    let mut shared = 0;
    for (i, p) in a.iter().enumerate() {
        if let Some(j) = b.iter().position(|q| q == p) {
            if shared < 3 {
                pair[shared] = (i, j);
            }
            shared += 1;
        }
    }
    match shared {
        0 => {
            (0..3).any(|k| segment_triangle(&a[k], &a[(k + 1) % 3], b))
                || (0..3).any(|k| segment_triangle(&b[k], &b[(k + 1) % 3], a))
        }
        1 => {
            let (i, j) = pair[0];
            let (ea, eb) = ([a[(i + 1) % 3], a[(i + 2) % 3]], [b[(j + 1) % 3], b[(j + 2) % 3]]);
            (boxes_meet(&ea, b) && segment_triangle(&ea[0], &ea[1], b)) || (boxes_meet(&eb, a) && segment_triangle(&eb[0], &eb[1], a))
        }
        2 => {
            let ia = 3 - pair[0].0 - pair[1].0;
            let ib = 3 - pair[0].1 - pair[1].1;
            let (p, q) = (a[pair[0].0], a[pair[1].0]);
            let (c, d) = (a[ia], b[ib]);
            if orient3d(&p, &q, &c, &d) != 0 {
                return false;
            }
            // one plane: same side of the shared edge means overlap
            let ax = drop_axis(a);
            let s1 = orient2d(flat(&p, ax), flat(&q, ax), flat(&c, ax));
            let s2 = orient2d(flat(&p, ax), flat(&q, ax), flat(&d, ax));
            (s1 > 0.0 && s2 > 0.0) || (s1 < 0.0 && s2 < 0.0)
        }
        _ => true,
    }
}

/// Axis to drop so that the triangle keeps its area in 2D.
fn drop_axis(t: &[V3; 3]) -> usize {
    let (u, v) = (sub(t[1], t[0]), sub(t[2], t[0]));
    let n = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
    // The largest component of the rounded normal first; but for a sliver
    // the rounded normal can be all wrong (even zero), so the choice is
    // confirmed exactly: the projection must keep an area.
    let mut order = [0usize, 1, 2];
    order.sort_by(|a, b| n[*b].abs().partial_cmp(&n[*a].abs()).unwrap_or(std::cmp::Ordering::Equal));
    for k in order {
        if orient2d(flat(&t[0], k), flat(&t[1], k), flat(&t[2], k)) != 0.0 {
            return k;
        }
    }
    order[0]
}

fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn flat(p: &V3, ax: usize) -> P2 {
    [p[(ax + 1) % 3], p[(ax + 2) % 3]]
}

/// Does the closed segment `pq` have a point in common with the closed
/// triangle `t`?
fn segment_triangle(p: &V3, q: &V3, t: &[V3; 3]) -> bool {
    let sp = orient3d(&t[0], &t[1], &t[2], p);
    let sq = orient3d(&t[0], &t[1], &t[2], q);
    if sp * sq > 0 {
        return false;
    }
    if sp == 0 && sq == 0 {
        // in the triangle's plane
        let ax = drop_axis(t);
        let (p2, q2) = (flat(p, ax), flat(q, ax));
        let t2 = [flat(&t[0], ax), flat(&t[1], ax), flat(&t[2], ax)];
        return point_in_tri(p2, &t2) || point_in_tri(q2, &t2) || (0..3).any(|k| segments_meet(p2, q2, t2[k], t2[(k + 1) % 3]));
    }
    // The line crosses the plane in one point, on the segment. It is inside
    // the triangle when it passes all three edges on the same side.
    let s = [orient3d(p, q, &t[0], &t[1]), orient3d(p, q, &t[1], &t[2]), orient3d(p, q, &t[2], &t[0])];
    !(s.iter().any(|x| *x > 0) && s.iter().any(|x| *x < 0))
}

fn point_in_tri(p: P2, t: &[P2; 3]) -> bool {
    let s = [orient2d(t[0], t[1], p), orient2d(t[1], t[2], p), orient2d(t[2], t[0], p)];
    !(s.iter().any(|x| *x > 0.0) && s.iter().any(|x| *x < 0.0))
}

fn segments_meet(a: P2, b: P2, c: P2, d: P2) -> bool {
    let (o1, o2) = (orient2d(a, b, c), orient2d(a, b, d));
    let (o3, o4) = (orient2d(c, d, a), orient2d(c, d, b));
    if o1 == 0.0 && o2 == 0.0 && o3 == 0.0 && o4 == 0.0 {
        // on one line: compare along the longer axis
        let k = if (a[0] - b[0]).abs() >= (a[1] - b[1]).abs() { 0 } else { 1 };
        let (lo1, hi1) = (a[k].min(b[k]), a[k].max(b[k]));
        let (lo2, hi2) = (c[k].min(d[k]), c[k].max(d[k]));
        return lo1 <= hi2 && lo2 <= hi1;
    }
    let apart = |x: f64, y: f64| (x > 0.0 && y > 0.0) || (x < 0.0 && y < 0.0);
    !apart(o1, o2) && !apart(o3, o4)
}

/// Shared by the shape builders: an error naming where the mesh crosses
/// itself, or the mesh.
pub(crate) fn refuse_crossing(mesh: Mesh, what: &str, hint: &str) -> crate::error::Result<Mesh> {
    let hits = find(&mesh, 1);
    let Some(&(i, j)) = hits.first() else { return Ok(mesh) };
    let t = mesh.tri(i as usize);
    let u = mesh.tri(j as usize);
    let c = |t: &[V3; 3]| [(t[0][0] + t[1][0] + t[2][0]) / 3.0, (t[0][1] + t[1][1] + t[2][1]) / 3.0, (t[0][2] + t[1][2] + t[2][2]) / 3.0];
    let (p, q) = (c(&t), c(&u));
    let f = crate::shape2d::fmt_num;
    let r = |v: f64| f((v * 1000.0).round() / 1000.0);
    Err(crate::error::ShapeError::geometry(format!(
        "{what} crosses itself near [{}, {}, {}] (meeting the surface near [{}, {}, {}]); {hint}",
        r(p[0]),
        r(p[1]),
        r(p[2]),
        r(q[0]),
        r(q[1]),
        r(q[2])
    )))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sliver_in_a_shared_plane_is_not_a_hit() {
        // the rounded normal of the sliver is exactly zero; it once sent the 2D test down the wrong axis
        let a = [[16.99873156603058, 0.02905191424921939, 5.0], [20.0, 0.0, 0.0], [16.935309867559674, 1.4816476267101888, 5.0]];
        let b = [[9.750799417967784, -13.92558475291286, 5.0], [8.499999999999998, -14.722431864335459, 5.0], [8.52452547878368, -14.70680741117031, 5.0]];
        assert!(!triangles_meet(&a, &b) && !triangles_meet(&b, &a));
        assert_eq!(drop_axis(&b), 2);
    }

    #[test]
    fn quick_orientation_agrees() {
        let (a, b, c) = ([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        for d in [[0.2, 0.2, 1.0], [0.2, 0.2, -1.0], [0.3, 0.1, 1e-30], [0.3, 0.1, 0.0]] {
            assert_eq!(orient3d(&a, &b, &c, &d), orient3d_exact(&a, &b, &c, &d));
        }
    }
}
