//! A quick exact test that two triangles do not meet, used to keep triangles
//! that merely come close out of the expensive part of a boolean.
//!
//! It only ever answers "apart" when that is certain; every other pair goes
//! on to the full intersection.

use crate::predicates::{dominant_axis, drop_axis, orient2d, orient3d, orient3d_quick, P3};

/// Whether the two triangles are certainly disjoint.
///
/// - One lies strictly on one side of the other's plane.
/// - They share a plane and an edge of one has the other strictly on its
///   outer side.
/// - No corner of either lies in the other's plane, and the stretches of
///   the planes' common line that the two triangles cover do not overlap.
///   That is decided by two orientation tests (Guigue and Devillers, "Fast
///   and robust triangle-triangle overlap test using orientation
///   predicates", 2003).
#[cfg(test)]
pub(crate) fn apart(p: &[P3; 3], q: &[P3; 3]) -> bool {
    relation(p, q) == Relation::Apart
}

/// How two triangles lie to each other, as far as a quick look tells.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Relation {
    /// Certainly disjoint.
    Apart,
    /// Certainly meeting in one common corner and nowhere else: neither
    /// gets a new point from the other, but each lies on the other's
    /// surface there.
    Corner,
    /// Anything else: to be intersected in full.
    Meet,
}

pub(crate) fn relation(p: &[P3; 3], q: &[P3; 3]) -> Relation {
    let mut corner = false;
    if apart_or_not(p, q, &mut corner) {
        Relation::Apart
    } else if corner {
        Relation::Corner
    } else {
        Relation::Meet
    }
}

/// `relation`, with `Corner` reported through `corner` and `false`.
fn apart_or_not(p: &[P3; 3], q: &[P3; 3], corner: &mut bool) -> bool {
    // First with plain floating point, which is certain for all but nearly
    // coplanar pairs.
    let quick = |plane: &[P3; 3], t: &[P3; 3]| -> [Option<i32>; 3] {
        [0, 1, 2].map(|k| orient3d_quick(&plane[0], &plane[1], &plane[2], &t[k]))
    };
    let one_side_quick = |s: &[Option<i32>; 3]| s[0].is_some() && s[1] == s[0] && s[2] == s[0];
    let qq = quick(p, q);
    if one_side_quick(&qq) {
        return true;
    }
    let qp = quick(q, p);
    if one_side_quick(&qp) {
        return true;
    }
    // Nearly coplanar: the exact tests below are slow there, and most such
    // pairs lie side by side in their common plane.
    let unsure = |s: &[Option<i32>; 3]| s.iter().any(|x| x.is_none());
    if unsure(&qq) || unsure(&qp) {
        if let Some(common) = beside(p, q).or_else(|| beside(q, p)) {
            *corner = common;
            return !common;
        }
    }
    let exact = |plane: &[P3; 3], t: &[P3; 3], known: [Option<i32>; 3]| -> [i32; 3] {
        [0, 1, 2].map(|k| known[k].unwrap_or_else(|| orient3d(&plane[0], &plane[1], &plane[2], &t[k])))
    };
    let one_side = |s: &[i32; 3]| s[0] != 0 && s[1] == s[0] && s[2] == s[0];
    // Sides of `q`'s corners against `p`'s plane, and the reverse.
    let sq = exact(p, q, qq);
    if one_side(&sq) {
        return true;
    }
    let sp = exact(q, p, qp);
    if one_side(&sp) {
        return true;
    }
    if sq == [0, 0, 0] && sp == [0, 0, 0] {
        let (axis, _) = dominant_axis(&p[0], &p[1], &p[2]);
        let flat = |t: &[P3; 3]| t.map(|c| drop_axis(&c, axis));
        let (p2, q2) = (flat(p), flat(q));
        let outside = |t: &[[f64; 2]; 3], u: &[[f64; 2]; 3]| -> bool {
            (0..3).any(|k| {
                let (e0, e1, own) = (&t[k], &t[(k + 1) % 3], &t[(k + 2) % 3]);
                let inner = orient2d(e0, e1, own);
                inner != 0 && u.iter().all(|c| orient2d(e0, e1, c) == -inner)
            })
        };
        return outside(&p2, &q2) || outside(&q2, &p2);
    }
    if sq.contains(&0) || sp.contains(&0) {
        return false;
    }
    // Each triangle has one corner alone on its side of the other's plane.
    // Bring it first, keeping the order of the corners.
    let lone = |s: &[i32; 3]| -> usize {
        if s[1] == s[2] {
            0
        } else if s[0] == s[2] {
            1
        } else {
            2
        }
    };
    let (ip, iq) = (lone(&sp), lone(&sq));
    let [p1, mut pb, mut pc] = [p[ip], p[(ip + 1) % 3], p[(ip + 2) % 3]];
    let [q1, mut qb, mut qc] = [q[iq], q[(iq + 1) % 3], q[(iq + 2) % 3]];
    // Then orient each triangle so that the other's lone corner is on its
    // positive side.
    if sp[ip] < 0 {
        std::mem::swap(&mut qb, &mut qc);
    }
    if sq[iq] < 0 {
        std::mem::swap(&mut pb, &mut pc);
    }
    !(orient3d(&p1, &pb, &q1, &qb) <= 0 && orient3d(&p1, &pc, &qc, &q1) <= 0)
}

/// Whether an upright wall through an edge of `t` has `t` on one side and
/// `u` on the other, with at most one corner in common. Then the two meet
/// in nothing (`Some(false)`), or in that corner alone (`Some(true)`).
/// Decided in plain floating point; `None` when that is not certain.
///
/// The wall is the plane through the edge and a third point straight above
/// it (along the triangle's normal, roughly: any point makes a valid wall).
fn beside(t: &[P3; 3], u: &[P3; 3]) -> Option<bool> {
    let n = {
        let (a, b) = (sub(&t[1], &t[0]), sub(&t[2], &t[0]));
        [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
    };
    let nn = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
    if !(nn > 0.0) || !nn.is_finite() {
        return None;
    }
    'edge: for k in 0..3 {
        let (e0, e1, own) = (&t[k], &t[(k + 1) % 3], &t[(k + 2) % 3]);
        let e = sub(e1, e0);
        let len = (e[0] * e[0] + e[1] * e[1] + e[2] * e[2]).sqrt() / nn;
        let w = [e0[0] + n[0] * len, e0[1] + n[1] * len, e0[2] + n[2] * len];
        let Some(inner) = orient3d_quick(e0, e1, &w, own) else { continue };
        let mut common = 0;
        for c in u {
            if c == e0 || c == e1 {
                common += 1;
            } else if orient3d_quick(e0, e1, &w, c) != Some(-inner) {
                continue 'edge;
            }
        }
        if common <= 1 {
            return Some(common == 1);
        }
    }
    None
}

fn sub(a: &P3, b: &P3) -> P3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::Rng;

    fn cross(u: &P3, v: &P3) -> P3 {
        [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]]
    }
    fn dot(u: &P3, v: &P3) -> f64 {
        u[0] * v[0] + u[1] * v[1] + u[2] * v[2]
    }

    /// The stretch of the common line a triangle covers, in floating point:
    /// `None` if it stays on one side of the plane.
    fn stretch(t: &[P3; 3], n: &P3, d: f64, line: &P3) -> Option<(f64, f64)> {
        let h = t.map(|c| dot(n, &c) - d);
        let mut out: Vec<f64> = Vec::new();
        for k in 0..3 {
            let (a, b) = (k, (k + 1) % 3);
            if (h[a] > 0.0) != (h[b] > 0.0) {
                let s = h[a] / (h[a] - h[b]);
                let x = [0, 1, 2].map(|i| t[a][i] + s * (t[b][i] - t[a][i]));
                out.push(dot(line, &x));
            }
        }
        (out.len() == 2).then(|| (out[0].min(out[1]), out[0].max(out[1])))
    }

    #[test]
    fn agrees_with_floating_point_on_clear_cases() {
        let mut rng = Rng::new(7);
        let mut point = |scale: f64| -> P3 { [0, 1, 2].map(|_| rng.range(-1.0, 1.0) * scale) };
        let (mut met, mut missed) = (0, 0);
        for round in 0..200_000 {
            // Mix sizes so that many pairs have overlapping boxes.
            let scale = if round % 3 == 0 { 0.3 } else { 1.0 };
            let p = [point(1.0), point(1.0), point(1.0)];
            let q = [point(scale), point(scale), point(scale)];
            let np = cross(&sub(&p[1], &p[0]), &sub(&p[2], &p[0]));
            let nq = cross(&sub(&q[1], &q[0]), &sub(&q[2], &q[0]));
            let line = cross(&np, &nq);
            let sp = stretch(&p, &nq, dot(&nq, &q[0]), &line);
            let sq = stretch(&q, &np, dot(&np, &p[0]), &line);
            let expect = match (sp, sq) {
                (Some(a), Some(b)) => {
                    let gap = a.0.max(b.0) - a.1.min(b.1);
                    if gap.abs() < 1e-9 {
                        continue; // too close to call in floating point
                    }
                    gap > 0.0
                }
                _ => true,
            };
            assert_eq!(apart(&p, &q), expect, "p {p:?} q {q:?}");
            assert_eq!(apart(&q, &p), expect, "swapped: p {p:?} q {q:?}");
            if expect {
                missed += 1;
            } else {
                met += 1;
            }
        }
        assert!(met > 1000 && missed > 1000, "{met} {missed}");
    }

    #[test]
    fn touching_is_not_apart() {
        let p = [[0.0, 0.0, 0.0], [2.0, 0.0, 0.0], [0.0, 2.0, 0.0]];
        // Shares a corner, an edge, a plane.
        assert!(!apart(&p, &[[0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [-1.0, 0.0, 1.0]]));
        assert!(!apart(&p, &[[0.0, 0.0, 0.0], [2.0, 0.0, 0.0], [0.0, 0.0, 1.0]]));
        assert!(!apart(&p, &[[1.0, 1.0, 0.0], [3.0, 1.0, 0.0], [1.0, 3.0, 0.0]]));
        assert!(!apart(&p, &[[2.0, 0.0, 0.0], [3.0, 0.0, 0.0], [2.0, -1.0, 0.0]]));
        // In one plane, clear of each other.
        assert!(apart(&p, &[[2.5, 0.0, 0.0], [3.0, 0.0, 0.0], [2.5, 1.0, 0.0]]));
        // Nearly in one plane, side by side: clear, sharing a corner,
        // sharing an edge.
        let lift = 1e-17;
        assert_eq!(relation(&p, &[[2.5, 0.0, lift], [3.0, 0.0, 0.0], [2.5, 1.0, -lift]]), Relation::Apart);
        assert_eq!(relation(&p, &[[2.0, 0.0, 0.0], [3.0, 0.0, lift], [2.0, 2.0, -lift]]), Relation::Corner);
        assert_eq!(relation(&p, &[[2.0, 0.0, 0.0], [0.0, 2.0, 0.0], [2.0, 2.0, lift]]), Relation::Meet);
        // The same, overlapping.
        assert_eq!(relation(&p, &[[2.0, 0.0, 0.0], [0.5, 0.5, lift], [2.0, 2.0, -lift]]), Relation::Meet);
        // In different planes, each across the other's, clear of each other.
        assert!(apart(&p, &[[5.0, 5.0, -1.0], [5.0, 6.0, 1.0], [6.0, 5.0, 1.0]]));
    }
}
