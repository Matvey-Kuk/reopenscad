//! `minkowski(a, b)`: every point of `a` plus every point of `b`.
//!
//! # 2D (exact arrangement)
//!
//! * convex + convex: the hull of all vertex sums.
//! * anything + convex: the shape itself (moved by one vertex of the convex
//!   one) united with the hull of every outline edge swept by the convex
//!   shape. Holes shrink and close as they should.
//! * anything + anything: the copies of each shape at every vertex of the
//!   other, united with one parallelogram per pair of edges. That is
//!   `edges(a) * edges(b)` pieces, so it is refused above
//!   [`MAX_PIECES_2D`] of them.
//!
//! # 3D
//!
//! * convex + convex: the hull of all vertex sums.
//! * anything + convex (rounding a part with a sphere, growing it by a
//!   cube): the solid itself (placed by the middle of the convex one) united with the hull of every triangle swept
//!   by the convex solid, through the exact mesh union. The cost is one
//!   hull per triangle of the non-convex solid and a union of that many
//!   pieces: fine for hundreds of triangles, slow for many thousands. It is
//!   refused above [`MAX_PIECES_3D`] triangles.
//! * Two non-convex solids are refused with an error that says so.

use crate::bool2d::{resolve, union, FillRule};
use crate::error::{Result, ShapeError};
use crate::hull::{hull3d_points, hull_points};
use crate::predicates::{orient2d, P2};
use crate::shape2d::Shape2D;
use crate::transform::V3;
use reopenscad_geom::mesh::SourceId;
use reopenscad_geom::predicates::orient3d;
use reopenscad_geom::Mesh;

/// Most pieces a 2D minkowski of two non-convex shapes may need.
pub const MAX_PIECES_2D: usize = 400_000;
/// Most triangles the non-convex operand of a 3D minkowski may have.
pub const MAX_PIECES_3D: usize = 20_000;

/// Is the shape one convex outline without holes?
pub fn is_convex_2d(s: &Shape2D) -> bool {
    let [c] = s.contours() else { return false };
    let n = c.len();
    (0..n).all(|i| orient2d(c[i], c[(i + 1) % n], c[(i + 2) % n]) >= 0.0)
}

/// Is the mesh one closed convex solid? No edge folds inward (by more than
/// a billionth of the solid's size, see inside).
pub fn is_convex_3d(m: &Mesh) -> bool {
    if m.tris.is_empty() {
        return false;
    }
    let mut twin: crate::bool2d::FxMap<(u32, u32), u32> = crate::bool2d::FxMap::default();
    for (ti, t) in m.tris.iter().enumerate() {
        for k in 0..3 {
            twin.insert((t[k], t[(k + 1) % 3]), ti as u32);
        }
    }
    let size = m.bounds().map_or(0.0, |(lo, hi)| (hi[0] - lo[0]).max(hi[1] - lo[1]).max(hi[2] - lo[2]));
    // one connected piece
    let mut seen = vec![false; m.tris.len()];
    let mut stack = vec![0u32];
    seen[0] = true;
    let mut count = 0;
    while let Some(ti) = stack.pop() {
        count += 1;
        let t = m.tris[ti as usize];
        let (a, b, c) = (m.verts[t[0] as usize], m.verts[t[1] as usize], m.verts[t[2] as usize]);
        for k in 0..3 {
            let Some(&o) = twin.get(&(t[(k + 1) % 3], t[k])) else { return false };
            let ot = m.tris[o as usize];
            let Some(&far) = ot.iter().find(|v| **v != t[k] && **v != t[(k + 1) % 3]) else { return false };
            let d = m.verts[far as usize];
            if orient3d(&a, &b, &c, &d) > 0 {
                // The flat four-sided facets of a tessellated sphere or
                // cylinder are split into two triangles that rounding
                // leaves a hair off one plane. A fold shallower than a
                // billionth of the solid's size does not count.
                let (u, v, w) = ([b[0] - a[0], b[1] - a[1], b[2] - a[2]], [c[0] - a[0], c[1] - a[1], c[2] - a[2]], [d[0] - a[0], d[1] - a[1], d[2] - a[2]]);
                let nrm = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
                let len = (nrm[0] * nrm[0] + nrm[1] * nrm[1] + nrm[2] * nrm[2]).sqrt();
                let height = (nrm[0] * w[0] + nrm[1] * w[1] + nrm[2] * w[2]) / len;
                if !(height <= size * 1e-9) {
                    return false;
                }
            }
            if !seen[o as usize] {
                seen[o as usize] = true;
                stack.push(o);
            }
        }
    }
    count == m.tris.len()
}

/// Exact union of many pieces (each a set of loops, counter-clockwise
/// around material): neighbours first, then pairwise, so that no step has
/// to arrange everything against everything.
pub(crate) fn union_pieces(mut pieces: Vec<Vec<Vec<P2>>>) -> Result<Shape2D> {
    if pieces.is_empty() {
        return Ok(Shape2D::default());
    }
    let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
    for p in pieces.iter().flatten().flatten() {
        for k in 0..2 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k]);
        }
    }
    let (w, h) = ((hi[0] - lo[0]).max(f64::MIN_POSITIVE), (hi[1] - lo[1]).max(f64::MIN_POSITIVE));
    let spread = |v: u32| {
        let mut v = v & 0xffff;
        v = (v | (v << 8)) & 0x00ff_00ff;
        v = (v | (v << 4)) & 0x0f0f_0f0f;
        v = (v | (v << 2)) & 0x3333_3333;
        (v | (v << 1)) & 0x5555_5555
    };
    let key = |piece: &Vec<Vec<P2>>| -> u32 {
        let (mut sx, mut sy, mut n) = (0.0, 0.0, 0.0);
        for p in piece.iter().flatten() {
            sx += p[0];
            sy += p[1];
            n += 1.0;
        }
        let cx = ((sx / n - lo[0]) / w * 65535.0) as u32;
        let cy = ((sy / n - lo[1]) / h * 65535.0) as u32;
        spread(cx) | (spread(cy) << 1)
    };
    let mut order: Vec<(u32, usize)> = pieces.iter().enumerate().map(|(i, p)| (key(p), i)).collect();
    order.sort_unstable();
    const LEAF: usize = 24;
    let mut level: Vec<Shape2D> = Vec::with_capacity(order.len() / LEAF + 1);
    for chunk in order.chunks(LEAF) {
        let mut loops: Vec<Vec<P2>> = Vec::new();
        for &(_, i) in chunk {
            loops.append(&mut pieces[i]);
        }
        level.push(resolve(&loops, FillRule::Positive)?);
    }
    while level.len() > 1 {
        let mut next = Vec::with_capacity(level.len() / 2 + 1);
        for pair in level.chunks(2) {
            next.push(if pair.len() == 2 { union(&pair[0], &pair[1])? } else { pair[0].clone() });
        }
        level = next;
    }
    Ok(level.pop().unwrap_or_default())
}

fn moved(s: &Shape2D, v: P2) -> Vec<Vec<P2>> {
    s.contours().iter().map(|c| c.iter().map(|p| [p[0] + v[0], p[1] + v[1]]).collect()).collect()
}

/// `minkowski()` of two 2D shapes.
pub fn minkowski2d(a: &Shape2D, b: &Shape2D) -> Result<Shape2D> {
    if a.is_empty() || b.is_empty() {
        return Ok(Shape2D::default());
    }
    let (ca, cb) = (is_convex_2d(a), is_convex_2d(b));
    if ca && cb {
        let (pa, pb) = (&a.contours()[0], &b.contours()[0]);
        let mut sums: Vec<P2> = Vec::with_capacity(pa.len() * pb.len());
        for p in pa {
            for q in pb {
                sums.push([p[0] + q[0], p[1] + q[1]]);
            }
        }
        return Ok(Shape2D::from_valid(vec![hull_points(&sums)]));
    }
    if ca || cb {
        // `s` is any shape, `k` the convex one
        let (s, k) = if cb { (a, &b.contours()[0]) } else { (b, &a.contours()[0]) };
        let mut pieces: Vec<Vec<Vec<P2>>> = vec![moved(s, k[0])];
        let mut pts: Vec<P2> = Vec::with_capacity(2 * k.len());
        for c in s.contours() {
            for i in 0..c.len() {
                let (p, q) = (c[i], c[(i + 1) % c.len()]);
                pts.clear();
                for v in k {
                    pts.push([p[0] + v[0], p[1] + v[1]]);
                    pts.push([q[0] + v[0], q[1] + v[1]]);
                }
                let h = hull_points(&pts);
                if !h.is_empty() {
                    pieces.push(vec![h]);
                }
            }
        }
        return union_pieces(pieces);
    }
    let (na, nb) = (a.point_count(), b.point_count());
    if na.saturating_mul(nb) > MAX_PIECES_2D {
        return Err(ShapeError::limit(format!(
            "minkowski of two shapes that are both not convex needs one piece per pair of edges: {na} x {nb} here, \
             more than {MAX_PIECES_2D}; make one of them convex (a circle, a square) or simplify them"
        )));
    }
    let mut pieces: Vec<Vec<Vec<P2>>> = Vec::with_capacity(na * nb + na + nb);
    for v in a.contours().iter().flatten() {
        pieces.push(moved(b, *v));
    }
    for v in b.contours().iter().flatten() {
        pieces.push(moved(a, *v));
    }
    for c in a.contours() {
        for i in 0..c.len() {
            let (p, q) = (c[i], c[(i + 1) % c.len()]);
            for d in b.contours() {
                for j in 0..d.len() {
                    let (r, s) = (d[j], d[(j + 1) % d.len()]);
                    let quad = [[p[0] + r[0], p[1] + r[1]], [q[0] + r[0], q[1] + r[1]], [q[0] + s[0], q[1] + s[1]], [p[0] + s[0], p[1] + s[1]]];
                    // which way round it runs is decided exactly
                    let o = orient2d(quad[0], quad[1], quad[2]);
                    if o > 0.0 {
                        pieces.push(vec![quad.to_vec()]);
                    } else if o < 0.0 {
                        pieces.push(vec![vec![quad[3], quad[2], quad[1], quad[0]]]);
                    }
                }
            }
        }
    }
    union_pieces(pieces)
}

/// `minkowski()` of two solids. Every triangle of the result carries `src`.
pub fn minkowski3d(a: &Mesh, b: &Mesh, src: SourceId) -> Result<Mesh> {
    if a.is_empty() || b.is_empty() {
        return Ok(Mesh::default());
    }
    // Put both solids on one grid of a power of two, fine enough to move
    // nothing by more than rounding does anyway (about 1e-16 of the size),
    // and coarse enough that every sum of two corners is exact. Then faces
    // that are parallel shifts of one face stay exactly in one plane, and
    // the pieces below meet without slivers.
    let (sa, sb);
    let (a, b) = match on_grid(a, b) {
        Some((x, y)) => {
            (sa, sb) = (x, y);
            (&sa, &sb)
        }
        None => (a, b),
    };
    let (ca, cb) = (is_convex_3d(a), is_convex_3d(b));
    if ca && cb {
        // only the corners of each matter
        let (pa, pb) = (used_points(a), used_points(b));
        if pa.len().saturating_mul(pb.len()) > 8_000_000 {
            return Err(ShapeError::limit(format!(
                "minkowski: {} x {} corner pairs are too many; use a coarser $fe on one of the two solids",
                pa.len(),
                pb.len()
            )));
        }
        let mut sums: Vec<V3> = Vec::with_capacity(pa.len() * pb.len());
        for p in &pa {
            for q in &pb {
                sums.push([p[0] + q[0], p[1] + q[1], p[2] + q[2]]);
            }
        }
        return hull3d_points(&sums, src);
    }
    if !ca && !cb {
        return Err(ShapeError::limit(
            "minkowski needs at least one convex solid (a sphere, a cube, a cylinder, a hull); \
             both of these have dents or holes. Tip: hull() one of them, or split it into convex parts and union the results",
        ));
    }
    let (s, k) = if cb { (a, b) } else { (b, a) };
    if s.tris.len() > MAX_PIECES_3D {
        return Err(ShapeError::limit(format!(
            "minkowski: the solid that is not convex has {} triangles; each needs its own piece and more than \
             {MAX_PIECES_3D} would take too long. Use a coarser $fe before the minkowski",
            s.tris.len()
        )));
    }
    let kp = used_points(k);
    // pieces in an order that keeps neighbours together for the pairwise union
    let Some((lo, hi)) = s.bounds() else { return Ok(Mesh::default()) };
    let size = [(hi[0] - lo[0]).max(f64::MIN_POSITIVE), (hi[1] - lo[1]).max(f64::MIN_POSITIVE), (hi[2] - lo[2]).max(f64::MIN_POSITIVE)];
    let spread3 = |v: u32| {
        let mut v = (v & 0x3ff) as u64;
        v = (v | (v << 16)) & 0x0300_00ff;
        v = (v | (v << 8)) & 0x0300_f00f;
        v = (v | (v << 4)) & 0x030c_30c3;
        (v | (v << 2)) & 0x0924_9249
    };
    let mut order: Vec<(u64, usize)> = s
        .tris
        .iter()
        .enumerate()
        .map(|(i, t)| {
            let mut key = 0u64;
            for ax in 0..3 {
                let c = (s.verts[t[0] as usize][ax] + s.verts[t[1] as usize][ax] + s.verts[t[2] as usize][ax]) / 3.0;
                key |= spread3(((c - lo[ax]) / size[ax] * 1023.0) as u32) << ax;
            }
            (key, i)
        })
        .collect();
    order.sort_unstable();
    let mut pieces: Vec<Mesh> = Vec::with_capacity(s.tris.len() + 1);
    // The solid itself, placed by a point well inside the convex one: its
    // surface then ends up strictly inside the swept pieces instead of
    // lying face to face with them.
    let n = kp.len() as f64;
    let k0 = kp.iter().fold([0.0; 3], |acc, q| [acc[0] + q[0] / n, acc[1] + q[1] / n, acc[2] + q[2] / n]);
    pieces.push(Mesh {
        verts: s.verts.iter().map(|p| [p[0] + k0[0], p[1] + k0[1], p[2] + k0[2]]).collect(),
        tris: s.tris.clone(),
        src: vec![src; s.tris.len()],
    });
    let mut pts: Vec<V3> = Vec::with_capacity(3 * kp.len());
    for (_, i) in order {
        let t = s.tris[i];
        pts.clear();
        for c in t {
            let p = s.verts[c as usize];
            for q in &kp {
                pts.push([p[0] + q[0], p[1] + q[1], p[2] + q[2]]);
            }
        }
        pieces.push(hull3d_points(&pts, src)?);
    }
    // Pairwise rounds; flat faces are put back together after each union,
    // or the slivers left by one round would multiply in the next.
    let mut level = pieces;
    while level.len() > 1 {
        let mut next = Vec::with_capacity(level.len() / 2 + 1);
        for pair in level.chunks(2) {
            if pair.len() == 2 {
                let u = reopenscad_geom::boolean(&pair[0], &pair[1], reopenscad_geom::Op::Union)
                    .map_err(|e| ShapeError::geometry(format!("minkowski: {e}")))?;
                next.push(crate::simplify::merge_coplanar(&u));
            } else {
                next.push(pair[0].clone());
            }
        }
        level = next;
    }
    Ok(level.pop().unwrap_or_default())
}

fn on_grid(a: &Mesh, b: &Mesh) -> Option<(Mesh, Mesh)> {
    let reach = |m: &Mesh| m.verts.iter().flatten().fold(0.0f64, |acc, v| acc.max(v.abs()));
    let most = reach(a) + reach(b);
    if !(most > 0.0 && most.is_finite()) {
        return None;
    }
    let step = 2f64.powi(most.log2().floor() as i32 + 1 - 52);
    if !(step > 0.0) {
        return None;
    }
    let snap = |m: &Mesh| -> Option<Mesh> {
        let s = Mesh {
            verts: m.verts.iter().map(|p| [(p[0] / step).round() * step, (p[1] / step).round() * step, (p[2] / step).round() * step]).collect(),
            tris: m.tris.clone(),
            src: m.src.clone(),
        };
        s.validate().ok()?;
        Some(s)
    };
    Some((snap(a)?, snap(b)?))
}

fn used_points(m: &Mesh) -> Vec<V3> {
    let mut used = vec![false; m.verts.len()];
    for t in &m.tris {
        for &v in t {
            used[v as usize] = true;
        }
    }
    m.verts.iter().zip(used).filter(|(_, u)| *u).map(|(p, _)| *p).collect()
}
