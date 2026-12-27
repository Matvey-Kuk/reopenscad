//! Outline values: `outline([...])` with `corner`, `arc` and `spline`
//! items, plus the helpers `tangent(circle, circle)` and
//! `intersect(line, line)`.
//!
//! An [`Outline`] is a description; [`Outline::resolve`] turns it into
//! points at a given tessellation and remembers which points came from
//! which item ([`Anchor`]), so that `loft` can match two outlines corner to
//! corner even when their rounded corners have different numbers of facets.

use crate::error::{finite, Result, ShapeError};
use crate::predicates::P2;
use crate::shape2d::{fmt_num, polygon, Corner, Shape2D};
use crate::tess::Tess;

/// One entry of `outline([...])`.
#[derive(Clone, Debug, PartialEq)]
pub enum OutlineItem {
    /// A plain point `[x, y]`: a sharp corner.
    Point(P2),
    /// `corner(p, r=)` or `corner(p, chamfer=)`.
    Corner { p: P2, treat: Corner },
    /// `arc(through=, to=)`: a circular arc from the previous point through
    /// `through` to `to`.
    Arc { through: P2, to: P2 },
    /// `spline(points)`: a smooth curve from the previous point through
    /// every given point, ending at the last.
    Spline(Vec<P2>),
}

/// `outline([...], closed=)`.
#[derive(Clone, Debug, PartialEq)]
pub struct Outline {
    pub items: Vec<OutlineItem>,
    /// `false` makes an open path (for `sweep`).
    pub closed: bool,
}

/// The points one item of an outline turned into.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Anchor {
    /// Index of the item in [`Outline::items`].
    pub item: usize,
    /// `points[start..end]` came from this item. A point is one point, a
    /// treated corner is its arc or chamfer, an arc or spline is its inner
    /// points followed by its end point.
    pub start: usize,
    pub end: usize,
    /// The corner as written: the point of a point or corner item, the end
    /// point of an arc or spline.
    pub at: P2,
}

/// An outline turned into points.
#[derive(Clone, Debug, PartialEq)]
pub struct ResolvedOutline {
    pub points: Vec<P2>,
    pub closed: bool,
    /// One per item, in order. The ranges are consecutive and cover all
    /// points.
    pub anchors: Vec<Anchor>,
}

impl ResolvedOutline {
    /// The closed outline as a shape (for `polygon(outline)`); either
    /// winding is accepted.
    pub fn to_shape(&self) -> Result<Shape2D> {
        if !self.closed {
            return Err(ShapeError::param(
                "this outline is an open path (closed=false); a polygon needs a closed outline",
            ));
        }
        polygon(&self.points, None)
    }
}

fn fmt_p(p: P2) -> String {
    format!("[{}, {}]", fmt_num(p[0]), fmt_num(p[1]))
}

fn check_point(p: P2, what: &str) -> Result<()> {
    finite(what, p[0])?;
    finite(what, p[1])
}

/// Points of the circular arc from `from` through `through` to `to`,
/// without `from` and with `to`.
pub fn arc_through(from: P2, through: P2, to: P2, tess: &Tess) -> Result<Vec<P2>> {
    check_point(from, "arc start")?;
    check_point(through, "arc through")?;
    check_point(to, "arc to")?;
    let (ax, ay) = (through[0] - from[0], through[1] - from[1]);
    let (bx, by) = (to[0] - from[0], to[1] - from[1]);
    let det = 2.0 * (ax * by - ay * bx);
    let scale = (ax * ax + ay * ay).max(bx * bx + by * by);
    if !(det.abs() > scale * 1e-12) {
        return Err(ShapeError::geometry(format!(
            "arc from {} through {} to {} is not an arc: the three points lie on one line",
            fmt_p(from),
            fmt_p(through),
            fmt_p(to)
        )));
    }
    let (a2, b2) = (ax * ax + ay * ay, bx * bx + by * by);
    let c = [from[0] + (by * a2 - ay * b2) / det, from[1] + (ax * b2 - bx * a2) / det];
    let r = (from[0] - c[0]).hypot(from[1] - c[1]);
    let ang = |p: P2| (p[1] - c[1]).atan2(p[0] - c[0]);
    let (a0, a1) = (ang(from), ang(to));
    let tau = std::f64::consts::TAU;
    // counter-clockwise when `through` is left of from -> to ... det > 0
    // means from, through, to turn left
    let mut sweep = a1 - a0;
    if det > 0.0 {
        while sweep <= 0.0 {
            sweep += tau;
        }
    } else {
        while sweep >= 0.0 {
            sweep -= tau;
        }
    }
    let segs = tess.arc_segments(r, sweep.to_degrees());
    let s = [from[0] - c[0], from[1] - c[1]];
    let mut out = Vec::with_capacity(segs as usize);
    for k in 1..segs {
        let (sn, cs) = (sweep * k as f64 / segs as f64).sin_cos();
        out.push([c[0] + cs * s[0] - sn * s[1], c[1] + sn * s[0] + cs * s[1]]);
    }
    out.push(to);
    Ok(out)
}

/// `spline(points)`: a smooth curve through every point (a centripetal
/// Catmull-Rom spline, which never loops or overshoots between points),
/// flattened so that it stays within `$fe` of the true curve. Returns all
/// points including the first; a closed spline does not repeat the first
/// point at the end.
pub fn spline_points(points: &[P2], closed: bool, tess: &Tess) -> Result<Vec<P2>> {
    let n = points.len();
    if n < 2 || (closed && n < 3) {
        return Err(ShapeError::param(format!(
            "spline needs at least {} points, got {n}",
            if closed { 3 } else { 2 }
        )));
    }
    for p in points {
        check_point(*p, "spline point")?;
    }
    let get = |i: isize| -> P2 {
        if closed {
            points[i.rem_euclid(n as isize) as usize]
        } else if i < 0 {
            // mirror the neighbour through the end point
            [2.0 * points[0][0] - points[1][0], 2.0 * points[0][1] - points[1][1]]
        } else if i as usize >= n {
            [2.0 * points[n - 1][0] - points[n - 2][0], 2.0 * points[n - 1][1] - points[n - 2][1]]
        } else {
            points[i as usize]
        }
    };
    let spans = if closed { n } else { n - 1 };
    let mut out: Vec<P2> = vec![points[0]];
    for sidx in 0..spans as isize {
        let (p0, p1, p2, p3) = (get(sidx - 1), get(sidx), get(sidx + 1), get(sidx + 2));
        let knot = |a: P2, b: P2| ((a[0] - b[0]).hypot(a[1] - b[1])).sqrt();
        let (d1, d2, d3) = (knot(p0, p1), knot(p1, p2), knot(p2, p3));
        if !(d2 > 0.0) {
            return Err(ShapeError::geometry(format!("spline repeats the point {}", fmt_p(p1))));
        }
        // a doubled neighbour only affects the end tangent
        let (d1, d3) = (if d1 > 0.0 { d1 } else { d2 }, if d3 > 0.0 { d3 } else { d2 });
        let mut b1 = [0.0; 2];
        let mut b2 = [0.0; 2];
        for k in 0..2 {
            let m1 = (p1[k] - p0[k]) / d1 - (p2[k] - p0[k]) / (d1 + d2) + (p2[k] - p1[k]) / d2;
            let m2 = (p2[k] - p1[k]) / d2 - (p3[k] - p1[k]) / (d2 + d3) + (p3[k] - p2[k]) / d3;
            b1[k] = p1[k] + m1 * d2 / 3.0;
            b2[k] = p2[k] - m2 * d2 / 3.0;
        }
        // a cubic Bezier bulges at most 3/4 of its control points' distance
        // from the chord, and n chords divide that by n^2
        let (cx, cy) = (p2[0] - p1[0], p2[1] - p1[1]);
        let cl = cx.hypot(cy);
        let off = |b: P2| ((b[0] - p1[0]) * cy - (b[1] - p1[1]) * cx).abs() / cl;
        let m = off(b1).max(off(b2));
        let segs = match tess.fn_ {
            Some(f) => (f / 4).max(2) as usize,
            None => ((0.75 * m / tess.fe).sqrt().ceil() as usize).clamp(1, 1 << 16),
        };
        for k in 1..=segs {
            if k == segs {
                if !(closed && sidx as usize == spans - 1) {
                    out.push(p2);
                }
                break;
            }
            let t = k as f64 / segs as f64;
            let u = 1.0 - t;
            let (w0, w1, w2, w3) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
            out.push([
                w0 * p1[0] + w1 * b1[0] + w2 * b2[0] + w3 * p2[0],
                w0 * p1[1] + w1 * b1[1] + w2 * b2[1] + w3 * p2[1],
            ]);
        }
    }
    Ok(out)
}

struct Node {
    p: P2,
    treat: Corner,
    item: usize,
    /// last node of its item
    last: bool,
}

impl Outline {
    pub fn new(items: Vec<OutlineItem>, closed: bool) -> Outline {
        Outline { items, closed }
    }

    /// A plain closed point list as an outline.
    pub fn from_points(points: &[P2]) -> Outline {
        Outline { items: points.iter().map(|p| OutlineItem::Point(*p)).collect(), closed: true }
    }

    /// Turns the outline into points.
    ///
    /// A corner's `chamfer=` cuts both sides at that straight distance from
    /// the corner; `r=` fits a circle touching both sides. Next to an arc or
    /// spline the treatment works on the curve's facets and may use up as
    /// much of the curve as it needs, up to the next corner.
    pub fn resolve(&self, tess: &Tess) -> Result<ResolvedOutline> {
        if self.items.is_empty() {
            return Err(ShapeError::param("outline needs at least one item"));
        }
        // the point the first item starts from
        let end_of = |it: &OutlineItem| -> Result<P2> {
            match it {
                OutlineItem::Point(p) | OutlineItem::Corner { p, .. } => Ok(*p),
                OutlineItem::Arc { to, .. } => Ok(*to),
                OutlineItem::Spline(pts) => pts
                    .last()
                    .copied()
                    .ok_or_else(|| ShapeError::param("spline in an outline needs at least one point")),
            }
        };
        let mut nodes: Vec<Node> = Vec::new();
        let mut prev: Option<P2> = if self.closed { Some(end_of(&self.items[self.items.len() - 1])?) } else { None };
        for (i, it) in self.items.iter().enumerate() {
            match it {
                OutlineItem::Point(p) => {
                    check_point(*p, "outline point")?;
                    nodes.push(Node { p: *p, treat: Corner::Sharp, item: i, last: true });
                }
                OutlineItem::Corner { p, treat } => {
                    check_point(*p, "outline corner")?;
                    nodes.push(Node { p: *p, treat: *treat, item: i, last: true });
                }
                OutlineItem::Arc { through, to } => {
                    let from = prev.ok_or_else(|| {
                        ShapeError::param("an open outline cannot start with an arc: put its start point first")
                    })?;
                    let pts = arc_through(from, *through, *to, tess)?;
                    let m = pts.len();
                    for (k, p) in pts.into_iter().enumerate() {
                        nodes.push(Node { p, treat: Corner::Sharp, item: i, last: k + 1 == m });
                    }
                }
                OutlineItem::Spline(pts) => {
                    let from = prev.ok_or_else(|| {
                        ShapeError::param("an open outline cannot start with a spline: put its start point first")
                    })?;
                    let mut all = Vec::with_capacity(pts.len() + 1);
                    all.push(from);
                    all.extend_from_slice(pts);
                    let flat = spline_points(&all, false, tess)?;
                    let m = flat.len() - 1;
                    for (k, p) in flat.into_iter().skip(1).enumerate() {
                        nodes.push(Node { p, treat: Corner::Sharp, item: i, last: k + 1 == m });
                    }
                }
            }
            prev = Some(end_of(it)?);
        }
        let n = nodes.len();
        let min = if self.closed { 3 } else { 2 };
        if n < min {
            return Err(ShapeError::param(format!(
                "{} needs at least {min} points, got {n}",
                if self.closed { "a closed outline" } else { "an open path" }
            )));
        }
        // ---- corner treatments ----
        // A treatment may eat into the curve next to it, facet by facet,
        // but never past the next corner.
        let edges = if self.closed { n } else { n - 1 };
        let mut scale: f64 = 0.0;
        for i in 0..edges {
            let (a, b) = (nodes[i].p, nodes[(i + 1) % n].p);
            let len = (b[0] - a[0]).hypot(b[1] - a[1]);
            if !(len > 0.0) {
                return Err(ShapeError::geometry(format!("outline repeats the point {}", fmt_p(a))));
            }
            scale = scale.max(a[0].abs()).max(a[1].abs()).max(len);
        }
        struct Cut {
            /// the cut lies on the edge from node `seg` to the next node
            seg: usize,
            /// 0 at node `seg`, 1 at the next node
            t: f64,
            p: P2,
        }
        struct Treated {
            cin: Cut,
            cout: Cut,
            /// centre and signed sweep in radians, for a rounded corner
            arc: Option<(P2, f64, f64)>,
        }
        let does_not_fit = |v: P2, what: &str| {
            ShapeError::param(format!(
                "corner treatment does not fit: {what} at {} needs more room than there is up to the next corner",
                fmt_p(v)
            ))
        };
        let mut treated: Vec<Option<Treated>> = (0..n).map(|_| None).collect();
        let mut dead = vec![false; n];
        for i in 0..n {
            if nodes[i].treat == Corner::Sharp {
                continue;
            }
            let v = nodes[i].p;
            if !self.closed && (i == 0 || i == n - 1) {
                return Err(ShapeError::param(format!(
                    "the corner at {} is an end of an open path, so it has nothing to round or chamfer",
                    fmt_p(v)
                )));
            }
            // edges walking away from the corner on both sides
            let mut e_in: Vec<usize> = Vec::new();
            let mut e = (i + n - 1) % n;
            loop {
                e_in.push(e);
                if nodes[e].last || e_in.len() >= n - 1 || (!self.closed && e == 0) {
                    break;
                }
                e = (e + n - 1) % n;
            }
            let mut e_out: Vec<usize> = Vec::new();
            let mut e = i;
            loop {
                e_out.push(e);
                let far = (e + 1) % n;
                if nodes[far].last || e_out.len() >= n - 1 || (!self.closed && far == n - 1) {
                    break;
                }
                e = far;
            }
            let seg = |e: usize| (nodes[e].p, nodes[(e + 1) % n].p);
            let unit = |a: P2, b: P2| {
                let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
                let l = dx.hypot(dy);
                ([dx / l, dy / l], l)
            };
            let (din, _) = unit(seg(e_in[0]).0, v);
            let (dout, _) = unit(v, seg(e_out[0]).1);
            let cross = din[0] * dout[1] - din[1] * dout[0];
            let dot = din[0] * dout[0] + din[1] * dout[1];
            let turn = cross.atan2(dot);
            if turn.abs() <= 1e-12 {
                continue; // straight through: nothing to treat
            }
            match nodes[i].treat {
                Corner::Sharp => {}
                Corner::Chamfer(c) => {
                    crate::error::positive("corner chamfer", c)?;
                    // the point at straight distance c from the corner
                    let cut = |list: &[usize], incoming: bool| -> Option<Cut> {
                        for &e in list {
                            let (a, b) = seg(e);
                            let (near, far) = if incoming { (b, a) } else { (a, b) };
                            let df = (far[0] - v[0]).hypot(far[1] - v[1]);
                            if df < c * (1.0 - 1e-9) {
                                continue;
                            }
                            let w = [near[0] - v[0], near[1] - v[1]];
                            let u = [far[0] - near[0], far[1] - near[1]];
                            let (uu, wu, ww) = (u[0] * u[0] + u[1] * u[1], w[0] * u[0] + w[1] * u[1], w[0] * w[0] + w[1] * w[1]);
                            let disc = (wu * wu - uu * (ww - c * c)).max(0.0);
                            let sp = ((-wu + disc.sqrt()) / uu).clamp(0.0, 1.0);
                            let p = if sp >= 1.0 { far } else { [near[0] + sp * u[0], near[1] + sp * u[1]] };
                            return Some(Cut { seg: e, t: if incoming { 1.0 - sp } else { sp }, p });
                        }
                        None
                    };
                    let cin = cut(&e_in, true).ok_or_else(|| does_not_fit(v, &format!("chamfer={}", fmt_num(c))))?;
                    let cout = cut(&e_out, false).ok_or_else(|| does_not_fit(v, &format!("chamfer={}", fmt_num(c))))?;
                    treated[i] = Some(Treated { cin, cout, arc: None });
                }
                Corner::Round(r) => {
                    crate::error::positive("corner r", r)?;
                    if std::f64::consts::PI - turn.abs() < 1e-9 {
                        return Err(ShapeError::geometry(format!(
                            "cannot round the corner at {}: the outline turns straight back",
                            fmt_p(v)
                        )));
                    }
                    // The centre is r away from both sides: where the two
                    // sides, moved inward by r, cross. Nearest facets first.
                    let sgn = if turn > 0.0 { 1.0 } else { -1.0 };
                    let mut found: Option<Treated> = None;
                    'search: for sum in 0..e_in.len() + e_out.len() - 1 {
                        for ia in 0..=sum.min(e_in.len() - 1) {
                            let ib = sum - ia;
                            if ib >= e_out.len() {
                                continue;
                            }
                            let (a0, a1) = seg(e_in[ia]);
                            let (b0, b1) = seg(e_out[ib]);
                            let (da, la) = unit(a0, a1);
                            let (db, lb) = unit(b0, b1);
                            let na = [-sgn * da[1], sgn * da[0]];
                            let nb = [-sgn * db[1], sgn * db[0]];
                            let den = da[0] * db[1] - da[1] * db[0];
                            if den.abs() < 1e-12 {
                                continue;
                            }
                            let qa = [a0[0] + r * na[0], a0[1] + r * na[1]];
                            let qb = [b0[0] + r * nb[0], b0[1] + r * nb[1]];
                            let ta = ((qb[0] - qa[0]) * db[1] - (qb[1] - qa[1]) * db[0]) / den;
                            let c = [qa[0] + ta * da[0], qa[1] + ta * da[1]];
                            let tb = (c[0] - qb[0]) * db[0] + (c[1] - qb[1]) * db[1];
                            let slack = 1e-9 * (la + lb + r);
                            if ta < -slack || ta > la + slack || tb < -slack || tb > lb + slack {
                                continue;
                            }
                            let (ta, tb) = (ta.clamp(0.0, la), tb.clamp(0.0, lb));
                            let t1 = if ta >= la { a1 } else { [a0[0] + ta * da[0], a0[1] + ta * da[1]] };
                            let t2 = if tb <= 0.0 { b0 } else { [b0[0] + tb * db[0], b0[1] + tb * db[1]] };
                            let (r1, r2) = ([t1[0] - c[0], t1[1] - c[1]], [t2[0] - c[0], t2[1] - c[1]]);
                            let mut sweep = (r1[0] * r2[1] - r1[1] * r2[0]).atan2(r1[0] * r2[0] + r1[1] * r2[1]);
                            if sweep * sgn < 0.0 {
                                sweep += sgn * std::f64::consts::TAU;
                            }
                            found = Some(Treated {
                                cin: Cut { seg: e_in[ia], t: ta / la, p: t1 },
                                cout: Cut { seg: e_out[ib], t: tb / lb, p: t2 },
                                arc: Some((c, sweep, r)),
                            });
                            break 'search;
                        }
                    }
                    treated[i] = Some(found.ok_or_else(|| does_not_fit(v, &format!("r={}", fmt_num(r))))?);
                }
            }
            if let Some(t) = &treated[i] {
                // curve points between the corner and its cuts are gone
                let mut k = (t.cin.seg + 1) % n;
                if t.cin.t <= 1e-12 && !nodes[t.cin.seg].last {
                    dead[t.cin.seg] = true;
                }
                while k != i {
                    dead[k] = true;
                    k = (k + 1) % n;
                }
                let mut k = (i + 1) % n;
                let stop = (t.cout.seg + 1) % n;
                while k != stop {
                    dead[k] = true;
                    k = (k + 1) % n;
                }
                if t.cout.t >= 1.0 - 1e-12 && !nodes[stop].last {
                    dead[stop] = true;
                }
            }
        }
        // two neighbouring treatments must not overlap
        let ids: Vec<usize> = (0..n).filter(|&i| treated[i].is_some()).collect();
        for (k, &a) in ids.iter().enumerate() {
            if !self.closed && k + 1 == ids.len() {
                break;
            }
            let b = ids[(k + 1) % ids.len()];
            let (ta, tb) = (treated[a].as_ref().unwrap(), treated[b].as_ref().unwrap());
            let pos_a = ((ta.cout.seg + n - a) % n) as f64 + ta.cout.t;
            let mut pos_b = ((tb.cin.seg + n - a) % n) as f64 + tb.cin.t;
            if a == b {
                pos_b = ((tb.cin.seg + n - a) % n) as f64 + tb.cin.t;
            }
            if pos_a > pos_b + 1e-9 {
                return Err(ShapeError::param(format!(
                    "corner treatment does not fit: the corners at {} and {} need more than the length between them",
                    fmt_p(nodes[a].p),
                    fmt_p(nodes[b].p)
                )));
            }
        }
        // ---- points ----
        let tol = scale * 1e-11;
        let mut points: Vec<P2> = Vec::with_capacity(n * 2);
        let mut anchors: Vec<Anchor> = Vec::with_capacity(self.items.len());
        let mut item_start = 0usize;
        let push = |points: &mut Vec<P2>, p: P2, floor: usize| {
            let p = [p[0] + 0.0, p[1] + 0.0];
            // never merge into the previous item's points
            if points.len() > floor {
                let l = points[points.len() - 1];
                if (l[0] - p[0]).abs() <= tol && (l[1] - p[1]).abs() <= tol {
                    return;
                }
            }
            points.push(p);
        };
        for (i, nd) in nodes.iter().enumerate() {
            let v = nd.p;
            if let Some(t) = &treated[i] {
                push(&mut points, t.cin.p, item_start);
                if let Some((c, sweep, r)) = t.arc {
                    let segs = tess.arc_segments(r, sweep.to_degrees());
                    let s = [t.cin.p[0] - c[0], t.cin.p[1] - c[1]];
                    for k in 1..segs {
                        let (sa, ca) = (sweep * k as f64 / segs as f64).sin_cos();
                        push(&mut points, [c[0] + ca * s[0] - sa * s[1], c[1] + sa * s[0] + ca * s[1]], item_start);
                    }
                }
                push(&mut points, t.cout.p, item_start);
            } else if !dead[i] {
                push(&mut points, v, item_start);
            }
            if nd.last {
                anchors.push(Anchor { item: nd.item, start: item_start, end: points.len(), at: v });
                item_start = points.len();
            }
        }
        // Where a treatment uses up everything to the next item, the two
        // share a point: keep one copy.
        let same = |a: P2, b: P2| (a[0] - b[0]).abs() <= tol && (a[1] - b[1]).abs() <= tol;
        let mut k = 1;
        while k < anchors.len() {
            let s = anchors[k].start;
            if s > 0 && s < anchors[k].end && same(points[s - 1], points[s]) {
                // drop it from whichever item has points to spare
                let from_next = anchors[k].end - s > 1;
                if from_next || anchors[k - 1].end - anchors[k - 1].start > 1 {
                    points.remove(if from_next { s } else { s - 1 });
                    if from_next {
                        anchors[k].end -= 1;
                    } else {
                        anchors[k - 1].end -= 1;
                        anchors[k].start -= 1;
                        anchors[k].end -= 1;
                    }
                    for a in anchors.iter_mut().skip(k + 1) {
                        a.start -= 1;
                        a.end -= 1;
                    }
                }
            }
            k += 1;
        }
        if self.closed && points.len() > 1 && same(points[0], points[points.len() - 1]) {
            let last = anchors.len() - 1;
            if anchors[last].end - anchors[last].start > 1 {
                points.pop();
                anchors[last].end -= 1;
            } else if anchors[0].end - anchors[0].start > 1 {
                points.remove(0);
                anchors[0].end -= 1;
                for a in anchors.iter_mut().skip(1) {
                    a.start -= 1;
                    a.end -= 1;
                }
            }
        }
        if points.len() < min {
            return Err(ShapeError::geometry("the outline's corner treatments leave nothing of it"));
        }
        Ok(ResolvedOutline { points, closed: self.closed, anchors })
    }
}

/// A circle for [`tangents`]: centre and radius. Radius 0 is a point.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Circle {
    pub c: P2,
    pub r: f64,
}

/// The straight lines touching two circles. Each line is given by its two
/// touch points `[on a, on b]`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tangents {
    /// The two lines that keep both circles on the same side (a belt around
    /// two pulleys). `outer[0]` is the one on the left when looking from
    /// `a` to `b`, `outer[1]` the one on the right.
    pub outer: [[P2; 2]; 2],
    /// The two lines that cross between the circles (a crossed belt), when
    /// the circles do not overlap. `inner[0]` leaves `a` on the left and
    /// reaches `b` on the right.
    pub inner: Option<[[P2; 2]; 2]>,
}

/// `tangent(circle, circle)`.
pub fn tangents(a: Circle, b: Circle) -> Result<Tangents> {
    check_point(a.c, "tangent circle centre")?;
    check_point(b.c, "tangent circle centre")?;
    crate::error::non_negative("tangent circle radius", a.r)?;
    crate::error::non_negative("tangent circle radius", b.r)?;
    let (dx, dy) = (b.c[0] - a.c[0], b.c[1] - a.c[1]);
    let d = dx.hypot(dy);
    if !(d > 0.0) || (a.r - b.r).abs() > d {
        return Err(ShapeError::geometry(format!(
            "tangent: one circle (centre {}, r {}) lies inside the other (centre {}, r {}), so no line touches both",
            fmt_p(a.c),
            fmt_num(a.r),
            fmt_p(b.c),
            fmt_num(b.r)
        )));
    }
    let u = [dx / d, dy / d];
    let left = [-u[1], u[0]];
    let line = |cosv: f64, side: f64, rb: f64| -> [P2; 2] {
        let s = (1.0 - cosv * cosv).max(0.0).sqrt() * side;
        let n = [cosv * u[0] + s * left[0], cosv * u[1] + s * left[1]];
        [[a.c[0] + a.r * n[0], a.c[1] + a.r * n[1]], [b.c[0] + rb * n[0], b.c[1] + rb * n[1]]]
    };
    let co = (a.r - b.r) / d;
    let outer = [line(co, 1.0, b.r), line(co, -1.0, b.r)];
    let inner = if a.r + b.r <= d {
        let ci = (a.r + b.r) / d;
        Some([line(ci, 1.0, -b.r), line(ci, -1.0, -b.r)])
    } else {
        None
    };
    Ok(Tangents { outer, inner })
}

/// `intersect(line, line)`: the point where two straight lines meet. Each
/// line is given by two points on it and runs on beyond them.
pub fn intersect_lines(a: [P2; 2], b: [P2; 2]) -> Result<P2> {
    for p in a.iter().chain(b.iter()) {
        check_point(*p, "intersect line point")?;
    }
    let r = [a[1][0] - a[0][0], a[1][1] - a[0][1]];
    let s = [b[1][0] - b[0][0], b[1][1] - b[0][1]];
    let (lr, ls) = (r[0].hypot(r[1]), s[0].hypot(s[1]));
    if !(lr > 0.0 && ls > 0.0) {
        return Err(ShapeError::param("intersect: a line needs two different points"));
    }
    let den = r[0] * s[1] - r[1] * s[0];
    if !(den.abs() > lr * ls * 1e-12) {
        return Err(ShapeError::geometry(format!(
            "intersect: the lines through {} {} and through {} {} are parallel",
            fmt_p(a[0]),
            fmt_p(a[1]),
            fmt_p(b[0]),
            fmt_p(b[1])
        )));
    }
    let t = ((b[0][0] - a[0][0]) * s[1] - (b[0][1] - a[0][1]) * s[0]) / den;
    Ok([a[0][0] + t * r[0] + 0.0, a[0][1] + t * r[1] + 0.0])
}
