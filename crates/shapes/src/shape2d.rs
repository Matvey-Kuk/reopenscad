//! The 2D kernel: `Shape2D` and its generators.
//!
//! A `Shape2D` is a set of closed contours. Outer boundaries run
//! counter-clockwise, holes clockwise, so the filled side is always on the
//! left of an edge. Contours never cross or overlap along an edge. Shapes
//! made by [`polygon`] and the generators do not touch themselves at all;
//! results of booleans and offsets may touch at single vertices (two parts
//! meeting at a point, a hole reaching the rim). Such a vertex is then
//! visited once per filled corner, and a hole that touches the outer
//! boundary is part of the outer loop.

use crate::error::{finite, non_negative, positive, Result, ShapeError};
use crate::predicates::{orient2d, segments_intersect, P2};
use crate::tess::{sincos_deg, sincos_frac, Tess};

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Shape2D {
    contours: Vec<Vec<P2>>,
}

/// Twice the signed area of a closed contour (positive when CCW).
pub fn signed_area2(c: &[P2]) -> f64 {
    let n = c.len();
    if n < 3 {
        return 0.0;
    }
    // Shift to the first point to keep precision for far-away contours.
    let o = c[0];
    let mut s = 0.0;
    for i in 1..n - 1 {
        let a = [c[i][0] - o[0], c[i][1] - o[1]];
        let b = [c[i + 1][0] - o[0], c[i + 1][1] - o[1]];
        s += a[0] * b[1] - a[1] * b[0];
    }
    s
}

/// Where a point lies relative to a closed contour.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Inside,
    Outside,
    Boundary,
}

/// Exact point-in-contour test (even-odd crossing count).
pub fn point_in_contour(p: P2, c: &[P2]) -> Side {
    let n = c.len();
    let mut inside = false;
    let mut a = c[n - 1];
    for &b in c {
        if a[1] == p[1] && b[1] == p[1] {
            if p[0] >= a[0].min(b[0]) && p[0] <= a[0].max(b[0]) {
                return Side::Boundary;
            }
        } else if (a[1] > p[1]) != (b[1] > p[1]) {
            let o = orient2d(a, b, p);
            if o == 0.0 {
                return Side::Boundary;
            }
            // Upward edge: p is left of it when the crossing is to the right.
            if (b[1] > a[1]) == (o > 0.0) {
                inside = !inside;
            }
        } else if (a[0] == p[0] && a[1] == p[1]) || (b[0] == p[0] && b[1] == p[1]) {
            return Side::Boundary;
        }
        a = b;
    }
    if inside {
        Side::Inside
    } else {
        Side::Outside
    }
}

fn bbox(c: &[P2]) -> [f64; 4] {
    let mut b = [f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY];
    for p in c {
        b[0] = b[0].min(p[0]);
        b[1] = b[1].min(p[1]);
        b[2] = b[2].max(p[0]);
        b[3] = b[3].max(p[1]);
    }
    b
}

/// Nesting of non-intersecting contours: for each contour its depth (0 for
/// an outermost boundary) and the index of the contour directly around it.
pub(crate) fn nesting(contours: &[Vec<P2>]) -> (Vec<u32>, Vec<Option<usize>>) {
    let n = contours.len();
    let boxes: Vec<[f64; 4]> = contours.iter().map(|c| bbox(c)).collect();
    let mut containers: Vec<Vec<usize>> = vec![Vec::new(); n];
    for i in 0..n {
        let bi = boxes[i];
        for j in 0..n {
            if i == j {
                continue;
            }
            let bj = boxes[j];
            if bi[0] < bj[0] || bi[1] < bj[1] || bi[2] > bj[2] || bi[3] > bj[3] {
                continue;
            }
            // Contours do not touch, so any vertex decides; skip boundary
            // answers defensively.
            let mut side = Side::Boundary;
            for &p in &contours[i] {
                side = point_in_contour(p, &contours[j]);
                if side != Side::Boundary {
                    break;
                }
            }
            if side == Side::Boundary {
                // Every vertex touches the other outline: decide by the
                // middle of an edge instead.
                let c = &contours[i];
                for k in 0..c.len() {
                    let (p, q) = (c[k], c[(k + 1) % c.len()]);
                    side = point_in_contour([(p[0] + q[0]) * 0.5, (p[1] + q[1]) * 0.5], &contours[j]);
                    if side != Side::Boundary {
                        break;
                    }
                }
            }
            if side == Side::Inside {
                containers[i].push(j);
            }
        }
    }
    let depth: Vec<u32> = containers.iter().map(|c| c.len() as u32).collect();
    let parent = (0..n)
        .map(|i| containers[i].iter().copied().find(|&j| depth[j] + 1 == depth[i]))
        .collect();
    (depth, parent)
}

fn fmt_p(p: P2) -> String {
    format!("[{}, {}]", fmt_num(p[0]), fmt_num(p[1]))
}

pub(crate) fn fmt_num(v: f64) -> String {
    let s = format!("{:.4}", v);
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" || s.is_empty() {
        "0".to_string()
    } else {
        s.to_string()
    }
}

/// Fails when any two edges of the contours touch, cross or overlap
/// (neighbouring edges may share their common vertex only).
fn check_no_intersections(contours: &[Vec<P2>]) -> Result<()> {
    check_edges(contours, false)
}

/// With `allow_touch`, two edges may share an end point position (outlines
/// touching at a vertex) as long as they do not overlap along a line.
fn check_edges(contours: &[Vec<P2>], allow_touch: bool) -> Result<()> {
    struct E {
        a: P2,
        b: P2,
        minx: f64,
        maxx: f64,
        miny: f64,
        maxy: f64,
        contour: u32,
        idx: u32,
        len: u32,
    }
    let mut edges: Vec<E> = Vec::new();
    for (ci, c) in contours.iter().enumerate() {
        let n = c.len();
        for i in 0..n {
            let a = c[i];
            let b = c[(i + 1) % n];
            edges.push(E {
                a,
                b,
                minx: a[0].min(b[0]),
                maxx: a[0].max(b[0]),
                miny: a[1].min(b[1]),
                maxy: a[1].max(b[1]),
                contour: ci as u32,
                idx: i as u32,
                len: n as u32,
            });
        }
    }
    edges.sort_by(|p, q| {
        p.minx
            .total_cmp(&q.minx)
            .then(p.contour.cmp(&q.contour))
            .then(p.idx.cmp(&q.idx))
    });
    for i in 0..edges.len() {
        let e = &edges[i];
        for f in edges[i + 1..].iter() {
            if f.minx > e.maxx {
                break;
            }
            if f.miny > e.maxy || f.maxy < e.miny {
                continue;
            }
            if e.contour == f.contour {
                let (i0, i1, n) = (e.idx, f.idx, e.len);
                let adjacent_ef = (i0 + 1) % n == i1; // e then f
                let adjacent_fe = (i1 + 1) % n == i0; // f then e
                if adjacent_ef || adjacent_fe {
                    let (p, q, r) = if adjacent_ef { (e.a, e.b, f.b) } else { (f.a, f.b, e.b) };
                    // Sharing the vertex q is fine; folding back onto the
                    // previous edge is not.
                    if orient2d(p, q, r) == 0.0 {
                        let dot = (q[0] - p[0]) * (r[0] - q[0]) + (q[1] - p[1]) * (r[1] - q[1]);
                        if dot < 0.0 {
                            return Err(ShapeError::geometry(format!(
                                "outline folds back on itself at {}",
                                fmt_p(q)
                            )));
                        }
                    }
                    continue;
                }
            }
            if allow_touch {
                let same = |p: P2, q: P2| p[0] == q[0] && p[1] == q[1];
                let shared = [(e.a, e.b, f.a, f.b), (e.a, e.b, f.b, f.a), (e.b, e.a, f.a, f.b), (e.b, e.a, f.b, f.a)]
                    .into_iter()
                    .find(|(s1, _, s2, _)| same(*s1, *s2));
                if let Some((s, p, _, q)) = shared {
                    let overlap = same(p, q)
                        || (orient2d(s, p, q) == 0.0
                            && (p[0] - s[0]) * (q[0] - s[0]) + (p[1] - s[1]) * (q[1] - s[1]) > 0.0);
                    if !overlap {
                        continue;
                    }
                }
            }
            if segments_intersect(e.a, e.b, f.a, f.b) {
                let what = if e.contour == f.contour {
                    "outline crosses or touches itself"
                } else {
                    "two outlines cross or touch each other"
                };
                return Err(ShapeError::geometry(format!(
                    "{what}: edge {} to {} meets edge {} to {}",
                    fmt_p(e.a),
                    fmt_p(e.b),
                    fmt_p(f.a),
                    fmt_p(f.b)
                )));
            }
        }
    }
    Ok(())
}

impl Shape2D {
    /// Builds a shape from closed contours in any orientation.
    ///
    /// Repeated consecutive points (including a repeated closing point) are
    /// dropped. Contours are then checked: at least three points, non-zero
    /// area, finite coordinates, no touching or crossing. Orientation is
    /// normalised from nesting depth (even depth: outer, CCW; odd: hole, CW).
    pub fn new(contours: Vec<Vec<P2>>) -> Result<Shape2D> {
        let mut cleaned: Vec<Vec<P2>> = Vec::with_capacity(contours.len());
        for (ci, c) in contours.into_iter().enumerate() {
            let mut out: Vec<P2> = Vec::with_capacity(c.len());
            for p in c {
                if !(p[0].is_finite() && p[1].is_finite()) {
                    return Err(ShapeError::geometry(format!(
                        "outline {ci} has a point that is not a finite number"
                    )));
                }
                let p = [p[0] + 0.0, p[1] + 0.0]; // -0.0 becomes 0.0
                if out.last() != Some(&p) {
                    out.push(p);
                }
            }
            while out.len() > 1 && out.first() == out.last() {
                out.pop();
            }
            if out.len() < 3 {
                return Err(ShapeError::geometry(format!(
                    "outline {ci} needs at least 3 distinct points, got {}",
                    out.len()
                )));
            }
            cleaned.push(out);
        }
        check_no_intersections(&cleaned)?;
        for (ci, c) in cleaned.iter().enumerate() {
            if signed_area2(c) == 0.0 {
                return Err(ShapeError::geometry(format!("outline {ci} has zero area")));
            }
        }
        let (depth, _) = nesting(&cleaned);
        for (c, d) in cleaned.iter_mut().zip(depth) {
            let ccw = contour_is_ccw(c);
            if ccw != (d % 2 == 0) {
                c.reverse();
            }
        }
        Ok(Shape2D { contours: cleaned })
    }

    /// For generators whose output is valid by construction.
    pub(crate) fn from_valid(contours: Vec<Vec<P2>>) -> Shape2D {
        Shape2D { contours }
    }

    pub fn contours(&self) -> &[Vec<P2>] {
        &self.contours
    }

    pub fn into_contours(self) -> Vec<Vec<P2>> {
        self.contours
    }

    pub fn is_empty(&self) -> bool {
        self.contours.is_empty()
    }

    pub fn point_count(&self) -> usize {
        self.contours.iter().map(|c| c.len()).sum()
    }

    /// Filled area: outer contours minus holes.
    pub fn area(&self) -> f64 {
        self.contours.iter().map(|c| signed_area2(c)).sum::<f64>() * 0.5
    }

    /// `[min, max]`, or `None` for an empty shape.
    pub fn bounds(&self) -> Option<[P2; 2]> {
        if self.contours.is_empty() {
            return None;
        }
        let mut b = [f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY];
        for c in &self.contours {
            let cb = bbox(c);
            b[0] = b[0].min(cb[0]);
            b[1] = b[1].min(cb[1]);
            b[2] = b[2].max(cb[2]);
            b[3] = b[3].max(cb[3]);
        }
        Some([[b[0], b[1]], [b[2], b[3]]])
    }

    /// Re-checks the invariants (useful after external edits or in tests).
    pub fn validate(&self) -> Result<()> {
        for (ci, c) in self.contours.iter().enumerate() {
            if c.len() < 3 {
                return Err(ShapeError::geometry(format!("outline {ci} has fewer than 3 points")));
            }
            for (i, p) in c.iter().enumerate() {
                if !(p[0].is_finite() && p[1].is_finite()) {
                    return Err(ShapeError::geometry(format!("outline {ci} has a non-finite point")));
                }
                if *p == c[(i + 1) % c.len()] {
                    return Err(ShapeError::geometry(format!(
                        "outline {ci} repeats the point {}",
                        fmt_p(*p)
                    )));
                }
            }
        }
        check_edges(&self.contours, true)?;
        let (depth, _) = nesting(&self.contours);
        for (ci, (c, d)) in self.contours.iter().zip(depth).enumerate() {
            if contour_is_ccw(c) != (d % 2 == 0) {
                return Err(ShapeError::geometry(format!(
                    "outline {ci} has the wrong orientation for its nesting depth {d}"
                )));
            }
        }
        Ok(())
    }

    /// Applies the 2D affine map `[[a, b, tx], [c, d, ty]]`.
    pub fn transformed(&self, m: &[[f64; 3]; 2]) -> Result<Shape2D> {
        for row in m {
            for v in row {
                finite("2D transform entry", *v)?;
            }
        }
        let det = m[0][0] * m[1][1] - m[0][1] * m[1][0];
        if det == 0.0 {
            return Err(ShapeError::param(
                "2D transform flattens the shape to a line (determinant is 0)",
            ));
        }
        let mut contours: Vec<Vec<P2>> = self
            .contours
            .iter()
            .map(|c| {
                c.iter()
                    .map(|p| {
                        [
                            m[0][0] * p[0] + m[0][1] * p[1] + m[0][2] + 0.0,
                            m[1][0] * p[0] + m[1][1] * p[1] + m[1][2] + 0.0,
                        ]
                    })
                    .collect()
            })
            .collect();
        if det < 0.0 {
            for c in &mut contours {
                c.reverse();
            }
        }
        Ok(Shape2D { contours })
    }

    pub fn translated(&self, v: P2) -> Result<Shape2D> {
        self.transformed(&[[1.0, 0.0, v[0]], [0.0, 1.0, v[1]]])
    }

    pub fn rotated(&self, deg: f64) -> Result<Shape2D> {
        finite("rotation angle", deg)?;
        let (c, s) = sincos_deg(deg);
        self.transformed(&[[c, -s, 0.0], [s, c, 0.0]])
    }

    pub fn scaled(&self, v: P2) -> Result<Shape2D> {
        self.transformed(&[[v[0], 0.0, 0.0], [0.0, v[1], 0.0]])
    }

    /// Straight (mitred) inset: every edge moves by `d` towards the filled
    /// side, neighbouring edges are re-joined at their intersection. The
    /// result has the same contours with the same number of points in the
    /// same order, so walls between an outline and its inset are plain
    /// quads. A negative `d` grows the shape.
    ///
    /// # Limits
    ///
    /// The inset must not change the topology of the outline. It fails with
    /// [`ErrorKind::Limit`](crate::ErrorKind::Limit) when an edge would
    /// shrink to nothing (the inset exceeds the radius of a rounded outer
    /// corner, or an edge between two corners is too short),
    /// or when two parts of the outline would meet (the inset reaches half
    /// the width of a wall, a neck or the gap between two holes).
    pub fn inset(&self, d: f64) -> Result<Shape2D> {
        finite("inset distance", d)?;
        if d == 0.0 {
            return Ok(self.clone());
        }
        let mut out: Vec<Vec<P2>> = Vec::with_capacity(self.contours.len());
        for c in &self.contours {
            let n = c.len();
            let mut normals: Vec<P2> = Vec::with_capacity(n);
            for i in 0..n {
                let a = c[i];
                let b = c[(i + 1) % n];
                let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
                let len = dx.hypot(dy);
                normals.push([-dy / len, dx / len]); // left of the edge = filled side
            }
            let mut pts: Vec<P2> = Vec::with_capacity(n);
            for i in 0..n {
                let n1 = normals[(i + n - 1) % n];
                let n2 = normals[i];
                let k = 1.0 + n1[0] * n2[0] + n1[1] * n2[1];
                if k < 1e-9 {
                    return Err(ShapeError::limit(format!(
                        "cannot inset the outline at {}: it turns back on itself there",
                        fmt_p(c[i])
                    )));
                }
                pts.push([
                    c[i][0] + d * (n1[0] + n2[0]) / k + 0.0,
                    c[i][1] + d * (n1[1] + n2[1]) / k + 0.0,
                ]);
            }
            for i in 0..n {
                let a = c[i];
                let b = c[(i + 1) % n];
                let p = pts[i];
                let q = pts[(i + 1) % n];
                let dot = (b[0] - a[0]) * (q[0] - p[0]) + (b[1] - a[1]) * (q[1] - p[1]);
                if !(dot > 0.0) {
                    return Err(ShapeError::limit(format!(
                        "an inset of {} mm shrinks the outline edge from {} to {} to nothing; \
                         it must stay below the radius of every rounded outer corner \
                         and below half the narrowest width",
                        fmt_num(d.abs()),
                        fmt_p(a),
                        fmt_p(b)
                    )));
                }
            }
            out.push(pts);
        }
        if let Err(e) = check_no_intersections(&out) {
            return Err(ShapeError::limit(format!(
                "an inset of {} mm makes parts of the outline meet ({}); \
                 it must stay below half the narrowest width",
                fmt_num(d.abs()),
                e.message
            )));
        }
        let (depth, _) = nesting(&out);
        for (c, dep) in out.iter().zip(depth) {
            if contour_is_ccw(c) != (dep % 2 == 0) {
                return Err(ShapeError::limit(format!(
                    "an inset of {} mm turns the outline inside out; \
                     it must stay below half the narrowest width",
                    fmt_num(d.abs())
                )));
            }
        }
        Ok(Shape2D { contours: out })
    }
}

/// Exact orientation of a simple contour, from the turn at its lowest
/// leftmost vertex.
pub fn contour_is_ccw(c: &[P2]) -> bool {
    let n = c.len();
    let mut k = 0;
    for i in 1..n {
        if c[i][0] < c[k][0] || (c[i][0] == c[k][0] && c[i][1] < c[k][1]) {
            k = i;
        }
    }
    // An outline that touches itself at its extreme vertex passes through
    // it more than once; the turn of one pass says nothing then.
    if c.iter().filter(|q| q[0] == c[k][0] && q[1] == c[k][1]).count() > 1 {
        return signed_area2(c) > 0.0;
    }
    // Walk to the nearest non-collinear neighbours.
    let mut p = (k + n - 1) % n;
    let mut q = (k + 1) % n;
    for _ in 0..n {
        let o = orient2d(c[p], c[k], c[q]);
        if o != 0.0 {
            return o > 0.0;
        }
        // Collinear at an extreme vertex: both neighbours lie on one ray.
        // Advance the nearer one.
        let dp = (c[p][0] - c[k][0]).abs() + (c[p][1] - c[k][1]).abs();
        let dq = (c[q][0] - c[k][0]).abs() + (c[q][1] - c[k][1]).abs();
        if dp <= dq {
            p = (p + n - 1) % n;
        } else {
            q = (q + 1) % n;
        }
    }
    signed_area2(c) > 0.0
}

// ---------------------------------------------------------------------------
// Corner treatment
// ---------------------------------------------------------------------------

/// What to do with one corner of a closed polygon.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Corner {
    Sharp,
    /// Tangent arc of this radius.
    Round(f64),
    /// Straight cut that removes this length from both edges at the corner.
    Chamfer(f64),
}

impl Corner {
    /// Combines the `r=` and `chamfer=` values given for one corner.
    pub fn from_values(r: f64, chamfer: f64, what: &str) -> Result<Corner> {
        non_negative(&format!("{what} r"), r)?;
        non_negative(&format!("{what} chamfer"), chamfer)?;
        match (r > 0.0, chamfer > 0.0) {
            (true, true) => Err(ShapeError::param(format!(
                "{what} has both r={} and chamfer={}; give only one",
                fmt_num(r),
                fmt_num(chamfer)
            ))),
            (true, false) => Ok(Corner::Round(r)),
            (false, true) => Ok(Corner::Chamfer(chamfer)),
            (false, false) => Ok(Corner::Sharp),
        }
    }
}

struct Polyline {
    pts: Vec<P2>,
    tol: f64,
}

impl Polyline {
    fn push(&mut self, p: P2) {
        let p = [p[0] + 0.0, p[1] + 0.0];
        if let Some(l) = self.pts.last() {
            if (l[0] - p[0]).abs() <= self.tol && (l[1] - p[1]).abs() <= self.tol {
                return;
            }
        }
        self.pts.push(p);
    }
    fn close(mut self) -> Vec<P2> {
        while self.pts.len() > 1 {
            let f = self.pts[0];
            let l = self.pts[self.pts.len() - 1];
            if (l[0] - f[0]).abs() <= self.tol && (l[1] - f[1]).abs() <= self.tol {
                self.pts.pop();
            } else {
                break;
            }
        }
        self.pts
    }
}

/// Rounds or chamfers the corners of a closed polygon. `corners[i]` applies
/// to `pts[i]`. Works for convex and concave corners. Fails when the
/// treatments of the two ends of an edge need more than its length.
pub fn treat_corners(pts: &[P2], corners: &[Corner], tess: &Tess) -> Result<Vec<P2>> {
    let n = pts.len();
    if corners.len() != n {
        return Err(ShapeError::param(format!(
            "{} corner treatments given for {} points",
            corners.len(),
            n
        )));
    }
    if n < 3 {
        return Err(ShapeError::geometry("a polygon needs at least 3 points"));
    }
    let mut scale: f64 = 0.0;
    let mut dirs: Vec<P2> = Vec::with_capacity(n);
    let mut lens: Vec<f64> = Vec::with_capacity(n);
    for i in 0..n {
        let a = pts[i];
        let b = pts[(i + 1) % n];
        finite("polygon coordinate", a[0])?;
        finite("polygon coordinate", a[1])?;
        let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
        let len = dx.hypot(dy);
        if !(len > 0.0) {
            return Err(ShapeError::geometry(format!("polygon repeats the point {}", fmt_p(a))));
        }
        dirs.push([dx / len, dy / len]);
        lens.push(len);
        scale = scale.max(a[0].abs()).max(a[1].abs()).max(len);
    }
    // Length taken from the incoming and outgoing edge at each vertex.
    let mut take = vec![0.0f64; n];
    let mut turn = vec![0.0f64; n];
    for i in 0..n {
        let din = dirs[(i + n - 1) % n];
        let dout = dirs[i];
        let cross = din[0] * dout[1] - din[1] * dout[0];
        let dot = din[0] * dout[0] + din[1] * dout[1];
        turn[i] = cross.atan2(dot);
        match corners[i] {
            Corner::Sharp => {}
            Corner::Round(r) => {
                positive("corner radius", r)?;
                if turn[i].abs() > 1e-12 {
                    if std::f64::consts::PI - turn[i].abs() < 1e-9 {
                        return Err(ShapeError::geometry(format!(
                            "cannot round the corner at {}: the outline turns straight back",
                            fmt_p(pts[i])
                        )));
                    }
                    take[i] = r * (turn[i].abs() * 0.5).tan();
                }
            }
            Corner::Chamfer(c) => {
                positive("corner chamfer", c)?;
                if turn[i].abs() > 1e-12 {
                    take[i] = c;
                }
            }
        }
    }
    for i in 0..n {
        let j = (i + 1) % n;
        let need = take[i] + take[j];
        if need > lens[i] * (1.0 + 1e-9) {
            return Err(ShapeError::param(format!(
                "corner treatment does not fit: the edge from {} to {} is {} mm long \
                 but its corners need {} mm",
                fmt_p(pts[i]),
                fmt_p(pts[j]),
                fmt_num(lens[i]),
                fmt_num(need)
            )));
        }
    }
    let mut out = Polyline { pts: Vec::with_capacity(n * 4), tol: scale * 1e-11 };
    for i in 0..n {
        let v = pts[i];
        let din = dirs[(i + n - 1) % n];
        let dout = dirs[i];
        let t = take[i];
        if t == 0.0 {
            out.push(v);
            continue;
        }
        let t1 = [v[0] - t * din[0], v[1] - t * din[1]];
        let t2 = [v[0] + t * dout[0], v[1] + t * dout[1]];
        out.push(t1);
        if let Corner::Round(r) = corners[i] {
            let sgn = if turn[i] > 0.0 { 1.0 } else { -1.0 };
            // Centre lies on the inner side of the turn.
            let c = [t1[0] - sgn * r * din[1], t1[1] + sgn * r * din[0]];
            let segs = tess.arc_segments(r, turn[i].to_degrees());
            let s = [t1[0] - c[0], t1[1] - c[1]];
            for k in 1..segs {
                let a = turn[i] * k as f64 / segs as f64;
                let (sa, ca) = a.sin_cos();
                out.push([c[0] + ca * s[0] - sa * s[1], c[1] + sa * s[0] + ca * s[1]]);
            }
        }
        out.push(t2);
    }
    let pts = out.close();
    if pts.len() < 3 {
        return Err(ShapeError::geometry("corner treatment leaves no area"));
    }
    Ok(pts)
}

// ---------------------------------------------------------------------------
// Generators
// ---------------------------------------------------------------------------

/// `square(size, r=, chamfer=)`.
///
/// Corner order for `r` and `chamfer`: `[x- y-, x+ y-, x+ y+, x- y+]`, that
/// is counter-clockwise starting at the corner nearest the origin.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SquareParams {
    pub size: [f64; 2],
    pub r: [f64; 4],
    pub chamfer: [f64; 4],
    pub center: bool,
}

impl SquareParams {
    pub fn new(size: [f64; 2]) -> Self {
        SquareParams { size, r: [0.0; 4], chamfer: [0.0; 4], center: false }
    }
    pub fn r(mut self, r: f64) -> Self {
        self.r = [r; 4];
        self
    }
    pub fn chamfer(mut self, c: f64) -> Self {
        self.chamfer = [c; 4];
        self
    }
    pub fn center(mut self, center: bool) -> Self {
        self.center = center;
        self
    }
}

pub fn square(p: &SquareParams, tess: &Tess) -> Result<Shape2D> {
    positive("square size x", p.size[0])?;
    positive("square size y", p.size[1])?;
    let (x0, y0) = if p.center { (-p.size[0] / 2.0, -p.size[1] / 2.0) } else { (0.0, 0.0) };
    let (x1, y1) = if p.center { (p.size[0] / 2.0, p.size[1] / 2.0) } else { (p.size[0], p.size[1]) };
    let pts = [[x0, y0], [x1, y0], [x1, y1], [x0, y1]];
    let mut corners = [Corner::Sharp; 4];
    let mut any = false;
    for i in 0..4 {
        corners[i] = Corner::from_values(p.r[i], p.chamfer[i], "square corner")?;
        any |= corners[i] != Corner::Sharp;
    }
    if !any {
        return Ok(Shape2D::from_valid(vec![pts.to_vec()]));
    }
    let out = treat_corners(&pts, &corners, tess).map_err(|e| {
        if e.message.starts_with("corner treatment does not fit") {
            ShapeError::param(format!(
                "square of {} x {} is too small for its corner r/chamfer: \
                 two corners on one side may use at most the side length together",
                fmt_num(p.size[0]),
                fmt_num(p.size[1])
            ))
        } else {
            e
        }
    })?;
    Ok(Shape2D::from_valid(vec![out]))
}

fn circle_points(rx: f64, ry: f64, n: u32) -> Vec<P2> {
    (0..n as u64)
        .map(|k| {
            let (c, s) = sincos_frac(k, n as u64);
            [rx * c + 0.0, ry * s + 0.0]
        })
        .collect()
}

/// Circle of radius `r` centred on the origin, first vertex on +X.
pub fn circle(r: f64, tess: &Tess) -> Result<Shape2D> {
    positive("circle radius", r)?;
    Ok(Shape2D::from_valid(vec![circle_points(r, r, tess.segments(r))]))
}

/// Ellipse with semi-axes `r[0]` along X and `r[1]` along Y.
pub fn ellipse(r: [f64; 2], tess: &Tess) -> Result<Shape2D> {
    positive("ellipse radius x", r[0])?;
    positive("ellipse radius y", r[1])?;
    Ok(Shape2D::from_valid(vec![circle_points(r[0], r[1], tess.segments(r[0].max(r[1])))]))
}

/// `sector(d, angle)`: a pie slice of radius `r` from `start` degrees,
/// sweeping `angle` degrees counter-clockwise (clockwise when negative).
/// A sweep of 360 or more is a full circle.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SectorParams {
    pub r: f64,
    pub start: f64,
    pub angle: f64,
}

pub fn sector(p: &SectorParams, tess: &Tess) -> Result<Shape2D> {
    positive("sector radius", p.r)?;
    finite("sector start angle", p.start)?;
    finite("sector angle", p.angle)?;
    if p.angle == 0.0 {
        return Err(ShapeError::param("sector angle must not be 0"));
    }
    if p.angle.abs() >= 360.0 {
        return circle(p.r, tess);
    }
    let (start, sweep) = if p.angle < 0.0 { (p.start + p.angle, -p.angle) } else { (p.start, p.angle) };
    let segs = tess.arc_segments(p.r, sweep);
    let mut out = Polyline { pts: Vec::with_capacity(segs as usize + 2), tol: p.r * 1e-11 };
    out.push([0.0, 0.0]);
    for k in 0..=segs {
        let (c, s) = sincos_deg(start + sweep * k as f64 / segs as f64);
        out.push([p.r * c, p.r * s]);
    }
    let pts = out.close();
    if pts.len() < 3 || signed_area2(&pts) <= 0.0 {
        return Err(ShapeError::param(format!(
            "sector angle {} is too small to make a shape",
            fmt_num(p.angle)
        )));
    }
    Ok(Shape2D::from_valid(vec![pts]))
}

/// How the size of a regular polygon is given.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum NgonSize {
    /// Diameter of the circle through the corners (`d=`).
    Diameter(f64),
    /// Distance between opposite flats (`flats=`), the wrench size of a nut.
    /// For odd `n` this is twice the inradius.
    Flats(f64),
}

/// Regular polygon with `n` corners, first corner on +X.
pub fn ngon(n: u32, size: NgonSize) -> Result<Shape2D> {
    if n < 3 {
        return Err(ShapeError::param(format!("ngon needs at least 3 corners, got {n}")));
    }
    if n > crate::tess::MAX_SEGMENTS {
        return Err(ShapeError::param(format!("ngon with {n} corners is too many")));
    }
    let r = match size {
        NgonSize::Diameter(d) => {
            positive("ngon d", d)?;
            d / 2.0
        }
        NgonSize::Flats(f) => {
            positive("ngon flats", f)?;
            f / 2.0 / (std::f64::consts::PI / n as f64).cos()
        }
    };
    Ok(Shape2D::from_valid(vec![circle_points(r, r, n)]))
}

/// Rounded slot (stadium) of width `d` between two centre points.
pub fn slot(from: P2, to: P2, d: f64, tess: &Tess) -> Result<Shape2D> {
    positive("slot d", d)?;
    for v in [from[0], from[1], to[0], to[1]] {
        finite("slot end point", v)?;
    }
    let r = d / 2.0;
    let (dx, dy) = (to[0] - from[0], to[1] - from[1]);
    let len = dx.hypot(dy);
    let n = tess.segments(r);
    if len == 0.0 {
        let pts = circle_points(r, r, n).into_iter().map(|p| [p[0] + from[0], p[1] + from[1]]).collect();
        return Ok(Shape2D::from_valid(vec![pts]));
    }
    let u = [dx / len, dy / len];
    let v = [-u[1], u[0]];
    let half = n.div_ceil(2) as u64;
    let mut out = Polyline { pts: Vec::with_capacity(2 * half as usize + 2), tol: (r + len) * 1e-11 };
    for k in 0..=half {
        let (c, s) = sincos_frac(k, 2 * half); // 0..180 degrees
        out.push([to[0] + r * (u[0] * s - v[0] * c), to[1] + r * (u[1] * s - v[1] * c)]);
    }
    for k in 0..=half {
        let (c, s) = sincos_frac(k, 2 * half);
        out.push([from[0] + r * (-u[0] * s + v[0] * c), from[1] + r * (-u[1] * s + v[1] * c)]);
    }
    let pts = out.close();
    if pts.len() < 3 {
        return Err(ShapeError::param("slot is too small to make a shape"));
    }
    Ok(Shape2D::from_valid(vec![pts]))
}

/// `polygon(points, paths)`. Without `paths` all points form one outline.
/// Paths may run in either direction; nesting decides what is a hole.
pub fn polygon(points: &[P2], paths: Option<&[Vec<usize>]>) -> Result<Shape2D> {
    let contours: Vec<Vec<P2>> = match paths {
        None => vec![points.to_vec()],
        Some(paths) => {
            let mut out = Vec::with_capacity(paths.len());
            for (pi, path) in paths.iter().enumerate() {
                let mut c = Vec::with_capacity(path.len());
                for &i in path {
                    let p = points.get(i).ok_or_else(|| {
                        ShapeError::param(format!(
                            "polygon path {pi} uses point {i}, but there are only {} points",
                            points.len()
                        ))
                    })?;
                    c.push(*p);
                }
                out.push(c);
            }
            out
        }
    };
    if contours.is_empty() {
        return Err(ShapeError::param("polygon has no paths"));
    }
    Shape2D::new(contours).map_err(|e| ShapeError { kind: e.kind, message: format!("polygon: {}", e.message) })
}
