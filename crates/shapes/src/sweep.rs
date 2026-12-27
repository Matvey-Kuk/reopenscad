//! `sweep(path) profile` and `pipe(points, d, wall=, bend=)`.
//!
//! # How the profile travels
//!
//! The profile's X and Y lie across the path, the path's direction is its
//! Z. At the start the profile is placed by the smallest rotation that
//! takes world Z to the path's first direction (a path that starts straight
//! up keeps the profile as drawn). From there it is carried without twist:
//! along a straight leg it does not turn at all, at a corner it turns by
//! the smallest rotation from one leg to the next (the rotation-minimising
//! frame of a polyline).
//!
//! A closed path generally comes back turned by some angle; that angle is
//! spread evenly over the length of the path so that the ends meet.
//!
//! A path with `normals` (as [`helix`] makes) is guided instead: profile X
//! follows the given direction at every point. For a helix that is "away
//! from the axis", so a rectangular wire stays square to the axis for any
//! number of turns.
//!
//! # Corners
//!
//! Corners are mitred: the section at a path point lies in the plane that
//! halves the angle between the two legs, so every leg is a true prism of
//! the profile. To round a corner, round the path (`pipe` does that with
//! `bend`, an outline with `corner(r=)`).
//!
//! # Crossing itself
//!
//! Two tests, both errors:
//!
//! * per leg: every point of the profile must move forward along the leg
//!   from one section to the next. It fails where the profile reaches
//!   further from the path than the bend is tight (the inside of the bend
//!   would fold over). The message names the path point.
//! * the finished mesh goes through the exact
//!   [`self_intersections`](crate::selfx::self_intersections) test, which
//!   finds every other way a sweep can run into itself (a spring with a
//!   pitch smaller than its wire, a knot).

use crate::error::{finite, positive, Result, ShapeError};
use crate::outline::ResolvedOutline;
use crate::predicates::P2;
use crate::selfx::refuse_crossing;
use crate::shape2d::{fmt_num, Shape2D};
use crate::skin::Skin;
use crate::tess::{sincos_deg, sincos_frac, Tess};
use crate::transform::{Frame, V3};
use crate::v3::*;
use reopenscad_geom::mesh::SourceId;
use reopenscad_geom::Mesh;

/// A path in space for [`sweep`].
#[derive(Clone, Debug, PartialEq)]
pub struct Path3 {
    pub points: Vec<V3>,
    /// The last point joins back to the first.
    pub closed: bool,
    /// Optional, one per point: where profile X points there (only the
    /// part across the path counts).
    pub normals: Option<Vec<V3>>,
}

impl Path3 {
    pub fn new(points: Vec<V3>, closed: bool) -> Path3 {
        Path3 { points, closed, normals: None }
    }
    /// A flat path in the XY plane.
    pub fn from_points2(points: &[P2], closed: bool) -> Path3 {
        Path3 { points: points.iter().map(|p| [p[0], p[1], 0.0]).collect(), closed, normals: None }
    }
    /// An outline (open with `closed=false`, or closed) as a path in the XY
    /// plane.
    pub fn from_outline(o: &ResolvedOutline) -> Path3 {
        Path3::from_points2(&o.points, o.closed)
    }
    /// Length of the path.
    pub fn length(&self) -> f64 {
        let n = self.points.len();
        let legs = if self.closed { n } else { n.saturating_sub(1) };
        (0..legs).map(|i| len(sub(self.points[(i + 1) % n], self.points[i]))).sum()
    }
}

/// A smooth open or closed path through the given points in space, for
/// [`sweep`]: a cubic through every point with a continuous direction
/// (each point's direction comes from its two neighbours, weighted by
/// distance; an open path ends without curvature change, like a parabola).
///
/// Every span between two points is cut into as many legs as it needs to
/// stay within `$fe` of the curve; with `$fn` every span gets a quarter of
/// `$fn` legs (at least one).
pub fn spline_path(points: &[V3], closed: bool, tess: &Tess) -> Result<Path3> {
    let n = points.len();
    if n < 2 || (closed && n < 3) {
        return Err(ShapeError::param(format!(
            "a spline path needs at least {} points, got {n}",
            if closed { "3 (it is closed)" } else { "2" }
        )));
    }
    for (i, p) in points.iter().enumerate() {
        for v in p {
            finite(&format!("spline path point {}", i + 1), *v)?;
        }
    }
    let spans = if closed { n } else { n - 1 };
    let chord: Vec<f64> = (0..spans).map(|i| len(sub(points[(i + 1) % n], points[i]))).collect();
    if let Some(i) = chord.iter().position(|h| !(*h > 0.0)) {
        return Err(ShapeError::geometry(format!("spline path points {} and {} are the same point", i + 1, (i + 1) % n + 1)));
    }
    let secant = |i: usize| mul(sub(points[(i + 1) % n], points[i]), 1.0 / chord[i]);
    // direction (per unit of chord length) at every point
    let slope = |i: usize| -> V3 {
        let inner = |before: usize, after: usize| {
            let (hb, ha) = (chord[before], chord[after]);
            add(mul(secant(before), ha / (hb + ha)), mul(secant(after), hb / (hb + ha)))
        };
        if closed {
            inner((i + n - 1) % n, i)
        } else if n == 2 {
            secant(0)
        } else if i == 0 {
            sub(mul(secant(0), 2.0), inner(0, 1))
        } else if i == n - 1 {
            sub(mul(secant(n - 2), 2.0), inner(n - 3, n - 2))
        } else {
            inner(i - 1, i)
        }
    };
    let mut out: Vec<V3> = Vec::new();
    for i in 0..spans {
        let (p0, p1, h) = (points[i], points[(i + 1) % n], chord[i]);
        let (m0, m1) = (mul(slope(i), h), mul(slope((i + 1) % n), h));
        let at = |t: f64| -> V3 {
            let (t2, t3) = (t * t, t * t * t);
            let (a, b, c, d) = (2.0 * t3 - 3.0 * t2 + 1.0, t3 - 2.0 * t2 + t, -2.0 * t3 + 3.0 * t2, t3 - t2);
            add(add(mul(p0, a), mul(m0, b)), add(mul(p1, c), mul(m1, d)))
        };
        let legs = match tess.fn_ {
            Some(f) => f.div_ceil(4).max(1),
            None => {
                // more legs until no leg is further than $fe from the curve it replaces
                let mut legs = 1u32;
                loop {
                    let mut off = 0.0f64;
                    for k in 0..legs {
                        let (t0, t1) = (k as f64 / legs as f64, (k + 1) as f64 / legs as f64);
                        let (a, b) = (at(t0), at(t1));
                        let Some(dir) = unit(sub(b, a)) else { continue };
                        for j in 1..4 {
                            let q = sub(at(t0 + (t1 - t0) * j as f64 / 4.0), a);
                            off = off.max(len(sub(q, mul(dir, dot(q, dir)))));
                        }
                    }
                    if off <= tess.fe || legs >= 100_000 {
                        break;
                    }
                    // the error falls with the square of the number of legs
                    legs = ((legs as f64 * (off / tess.fe).sqrt()).ceil() as u32).max(legs + 1).min(100_000);
                }
                legs
            }
        };
        out.push(p0);
        for k in 1..legs {
            out.push(at(k as f64 / legs as f64));
        }
    }
    if !closed {
        out.push(points[n - 1]);
    }
    if out.len() > 2_000_000 {
        return Err(ShapeError::limit("spline path: more than 2 million points at this $fe; use a larger $fe"));
    }
    Ok(Path3::new(out, closed))
}

/// `helix(d, pitch, turns)`: a path winding around the Z axis from
/// `[d/2, 0, 0]`, counter-clockwise seen from above, climbing `pitch` per
/// turn. Negative `turns` wind clockwise (a left-hand helix when it
/// climbs), negative `pitch` descends. Profile X points away from the axis.
pub fn helix(d: f64, pitch: f64, turns: f64, tess: &Tess) -> Result<Path3> {
    positive("helix d", d)?;
    finite("helix pitch", pitch)?;
    finite("helix turns", turns)?;
    if turns == 0.0 {
        return Err(ShapeError::param("helix turns must not be 0"));
    }
    let r = d / 2.0;
    let per_turn = tess.segments(r) as f64;
    let steps = (per_turn * turns.abs()).ceil().max(2.0);
    if steps > 4_000_000.0 {
        return Err(ShapeError::limit(format!("helix needs {steps} steps at this $fe; use fewer turns or a coarser $fe")));
    }
    let steps = steps as u64;
    let mut points = Vec::with_capacity(steps as usize + 1);
    let mut normals = Vec::with_capacity(steps as usize + 1);
    for k in 0..=steps {
        let f = k as f64 / steps as f64;
        let (c, s) = sincos_deg(360.0 * turns * f);
        points.push([r * c, r * s, pitch * turns.abs() * f]);
        normals.push([c, s, 0.0]);
    }
    Ok(Path3 { points, closed: false, normals: Some(normals) })
}

/// Where a section sits: its origin and the images of profile X and Y.
struct Station {
    at: V3,
    x: V3,
    y: V3,
}

/// `sweep(path) profile`. See the module documentation for the rules.
///
/// `tess` is not used here: the path and the profile are already points.
/// Curved paths take their points from the tessellation where they are
/// made: [`helix`], [`spline_path`], an outline with arcs or splines
/// ([`Path3::from_outline`]) and the bends of [`pipe_path`].
pub fn sweep(path: &Path3, profile: &Shape2D, tess: &Tess, src: SourceId) -> Result<Mesh> {
    let _ = tess;
    sweep_named(path, profile, src, "sweep", "path point")
}

fn sweep_named(path: &Path3, profile: &Shape2D, src: SourceId, what: &str, point_name: &str) -> Result<Mesh> {
    if profile.is_empty() {
        return Err(ShapeError::geometry(format!("{what} needs a 2D profile, got an empty one")));
    }
    if let Some(nm) = &path.normals {
        if nm.len() != path.points.len() {
            return Err(ShapeError::param(format!(
                "{what} path has {} points but {} normals",
                path.points.len(),
                nm.len()
            )));
        }
    }
    // distinct points, remembering where each came from
    let mut pts: Vec<V3> = Vec::with_capacity(path.points.len());
    let mut from: Vec<usize> = Vec::with_capacity(path.points.len());
    for (i, p) in path.points.iter().enumerate() {
        for v in p {
            finite(&format!("{what} path coordinate"), *v)?;
        }
        if pts.last() != Some(p) {
            pts.push(*p);
            from.push(i);
        }
    }
    if path.closed && pts.len() > 1 && pts[0] == pts[pts.len() - 1] {
        pts.pop();
        from.pop();
    }
    let n = pts.len();
    if n < 2 || (path.closed && n < 3) {
        return Err(ShapeError::param(format!(
            "{what} path needs at least {} different points, got {n}",
            if path.closed { 3 } else { 2 }
        )));
    }
    let legs = if path.closed { n } else { n - 1 };
    let mut dir: Vec<V3> = Vec::with_capacity(legs);
    let mut leg_len: Vec<f64> = Vec::with_capacity(legs);
    for k in 0..legs {
        let v = sub(pts[(k + 1) % n], pts[k]);
        leg_len.push(len(v));
        dir.push(unit(v).ok_or_else(|| ShapeError::param(format!("{what} path has a leg of no length")))?);
    }
    let total: f64 = leg_len.iter().sum();
    // the leg into and out of each point
    let leg_in = |i: usize| -> Option<usize> {
        if i > 0 {
            Some(i - 1)
        } else if path.closed {
            Some(legs - 1)
        } else {
            None
        }
    };
    let leg_out = |i: usize| -> Option<usize> { (i < legs).then_some(i) };
    for i in 0..n {
        if let (Some(a), Some(b)) = (leg_in(i), leg_out(i)) {
            if dot(dir[a], dir[b]) < -0.999_999 {
                return Err(ShapeError::geometry(format!(
                    "{what} path turns straight back at {point_name} {}; a profile cannot follow that",
                    from[i] + 1
                )));
            }
        }
    }

    let mut stations: Vec<Station> = Vec::with_capacity(n);
    if let Some(normals) = &path.normals {
        // guided: the section lies in the plane halving the corner, unstretched
        for i in 0..n {
            let t = match (leg_in(i), leg_out(i)) {
                (Some(a), Some(b)) => unit(add(dir[a], dir[b])),
                (Some(a), None) => Some(dir[a]),
                (None, Some(b)) => Some(dir[b]),
                _ => None,
            }
            .ok_or_else(|| ShapeError::geometry(format!("{what} path has no direction at {point_name} {}", from[i] + 1)))?;
            let g = normals[from[i]];
            let x = unit(axpy(g, t, -dot(g, t))).ok_or_else(|| {
                ShapeError::param(format!(
                    "{what} path normal at {point_name} {} is zero or points along the path",
                    from[i] + 1
                ))
            })?;
            stations.push(Station { at: pts[i], x, y: cross(t, x) });
        }
    } else {
        // frame of every leg, carried without twist
        let f0 = Frame::looking([0.0; 3], dir[0])?;
        let mut fx: Vec<V3> = Vec::with_capacity(legs);
        fx.push(f0.axes[0]);
        for k in 1..legs {
            let x = carry(fx[k - 1], dir[k - 1], dir[k]);
            // keep it square to the leg against drift
            let x = unit(axpy(x, dir[k], -dot(x, dir[k]))).unwrap_or(x);
            fx.push(x);
        }
        if path.closed {
            // how far the frame has turned when it is back at the first leg
            let back = carry(fx[legs - 1], dir[legs - 1], dir[0]);
            let y0 = cross(dir[0], fx[0]);
            let alpha = dot(back, y0).atan2(dot(back, fx[0]));
            let mut s = 0.0;
            for k in 0..legs {
                // undo it gradually, by the length covered at the middle of the leg
                let a = -alpha * (s + 0.5 * leg_len[k]) / total;
                s += leg_len[k];
                fx[k] = turn(fx[k], dir[k], a.cos(), a.sin());
            }
            // the first leg keeps the frame it started with only when the
            // whole correction is counted from there
            let a0 = alpha * (0.5 * leg_len[0]) / total;
            for (k, x) in fx.iter_mut().enumerate() {
                *x = turn(*x, dir[k], a0.cos(), a0.sin());
            }
        }
        for i in 0..n {
            let (a, b) = (leg_in(i), leg_out(i));
            let k = a.or(b).unwrap_or(0);
            let (d, x) = (dir[k], fx[k]);
            let y = cross(d, x);
            // the mitre plane
            let nrm = match (a, b) {
                (Some(a), Some(b)) => unit(add(dir[a], dir[b])).unwrap_or(d),
                _ => d,
            };
            let dn = dot(d, nrm);
            stations.push(Station { at: pts[i], x: axpy(x, d, -dot(x, nrm) / dn), y: axpy(y, d, -dot(y, nrm) / dn) });
        }
    }

    // every profile point must advance along every leg
    let place = |s: &Station, p: P2| -> V3 { axpy(axpy(s.at, s.x, p[0]), s.y, p[1]) };
    for k in 0..legs {
        let (i, j) = (k, (k + 1) % n);
        for p in profile.contours().iter().flatten() {
            let step = dot(sub(place(&stations[j], *p), place(&stations[i], *p)), dir[k]);
            if !(step > 1e-9 * leg_len[k]) {
                // which end is the tight one
                let back_i = -dot(axpy(mul(stations[i].x, p[0]), stations[i].y, p[1]), dir[k]);
                let back_j = dot(axpy(mul(stations[j].x, p[0]), stations[j].y, p[1]), dir[k]);
                let at = if back_i < back_j { j } else { i };
                return Err(ShapeError::geometry(format!(
                    "{what} folds over itself at {point_name} {}: the profile reaches {} from the path there, \
                     further than the inside of the bend allows (the leg is {} long); \
                     use a gentler bend, a longer leg or a smaller profile",
                    from[at] + 1,
                    fmt_num(round3(p[0].hypot(p[1]))),
                    fmt_num(round3(leg_len[k]))
                )));
            }
        }
    }

    let mut skin = Skin::default();
    let ring = |s: &Station, c: &Vec<P2>| -> Vec<V3> { c.iter().map(|p| place(s, *p)).collect() };
    for c in profile.contours() {
        let mut prev = ring(&stations[0], c);
        let first = prev.clone();
        for k in 0..legs {
            let j = (k + 1) % n;
            let next = if j == 0 { first.clone() } else { ring(&stations[j], c) };
            skin.strip(&prev, &next, false);
            prev = next;
        }
    }
    if !path.closed {
        for (i, flip) in [(0, true), (n - 1, false)] {
            let rings: Vec<Vec<V3>> = profile.contours().iter().map(|c| ring(&stations[i], c)).collect();
            skin.cap(profile.contours(), &rings, flip, &format!("{what} profile"))?;
        }
    }
    let mesh = skin.finish(src, what)?;
    refuse_crossing(mesh, what, "a sweep must not run into itself")
}

fn round3(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}

/// `pipe(points, d, wall=, bend=)`.
#[derive(Clone, Debug, PartialEq)]
pub struct PipeParams {
    pub points: Vec<V3>,
    /// Outer diameter.
    pub d: f64,
    /// Wall thickness of a tube; `None` for a solid bar.
    pub wall: Option<f64>,
    /// Radius of the centre line in the corners. `None`: equal to `d`.
    /// `0`: sharp mitred corners.
    pub bend: Option<f64>,
}

impl PipeParams {
    pub fn new(points: Vec<V3>, d: f64) -> PipeParams {
        PipeParams { points, d, wall: None, bend: None }
    }
    pub fn wall(mut self, wall: f64) -> Self {
        self.wall = Some(wall);
        self
    }
    pub fn bend(mut self, bend: f64) -> Self {
        self.bend = Some(bend);
        self
    }
}

/// The centre line of a pipe: the points with every corner replaced by an
/// arc of radius `bend` that is tangent to both legs.
pub fn pipe_path(points: &[V3], bend: f64, d: f64, tess: &Tess) -> Result<Vec<V3>> {
    let mut pts: Vec<V3> = Vec::with_capacity(points.len());
    let mut from: Vec<usize> = Vec::new();
    for (i, p) in points.iter().enumerate() {
        for v in p {
            finite("pipe point coordinate", *v)?;
        }
        if pts.last() != Some(p) {
            pts.push(*p);
            from.push(i);
        }
    }
    let n = pts.len();
    if n < 2 {
        return Err(ShapeError::param(format!("pipe needs at least 2 different points, got {n}")));
    }
    if bend == 0.0 || n == 2 {
        return Ok(pts);
    }
    // how much of each leg the corners take
    let mut cut = vec![0.0f64; n];
    let mut theta = vec![0.0f64; n];
    for i in 1..n - 1 {
        let (a, b) = (unit(sub(pts[i], pts[i - 1])), unit(sub(pts[i + 1], pts[i])));
        let (Some(a), Some(b)) = (a, b) else { continue };
        let c = dot(a, b).clamp(-1.0, 1.0);
        let s = len(cross(a, b));
        let t = s.atan2(c);
        if c < -0.999_999 {
            return Err(ShapeError::geometry(format!("pipe turns straight back at point {}", from[i] + 1)));
        }
        theta[i] = t;
        cut[i] = bend * (t / 2.0).tan();
    }
    for i in 0..n - 1 {
        let l = len(sub(pts[i + 1], pts[i]));
        if cut[i] + cut[i + 1] > l * (1.0 + 1e-12) {
            // name the corner that takes more
            let k = if cut[i] >= cut[i + 1] { i } else { i + 1 };
            let room = if cut[i] + cut[i + 1] > 0.0 { l * cut[k] / (cut[i] + cut[i + 1]) } else { l };
            let fits = room / (theta[k] / 2.0).tan();
            return Err(ShapeError::param(format!(
                "pipe bend {} does not fit at point {}: the bend there needs {} of the leg between points {} and {}, \
                 which is only {} long{}; the largest bend that fits is about {}",
                fmt_num(bend),
                from[k] + 1,
                fmt_num(round3(cut[k])),
                from[i] + 1,
                from[i + 1] + 1,
                fmt_num(round3(l)),
                if cut[i] > 0.0 && cut[i + 1] > 0.0 { " and shared with the next bend" } else { "" },
                fmt_num((fits * 1000.0).floor() / 1000.0)
            )));
        }
    }
    let mut out: Vec<V3> = Vec::with_capacity(n * 8);
    out.push(pts[0]);
    for i in 1..n - 1 {
        if !(theta[i] > 1e-9) {
            // straight through
            out.push(pts[i]);
            continue;
        }
        let a = unit(sub(pts[i], pts[i - 1])).unwrap_or([0.0, 0.0, 1.0]);
        let b = unit(sub(pts[i + 1], pts[i])).unwrap_or(a);
        let axis = unit(cross(a, b)).unwrap_or([0.0, 0.0, 1.0]);
        let start = axpy(pts[i], a, -cut[i]);
        let end = axpy(pts[i], b, cut[i]);
        // towards the centre of the bend
        let inward = cross(axis, a);
        let centre = axpy(start, inward, bend);
        let segs = tess.arc_segments(bend + d / 2.0, theta[i].to_degrees()).max(1);
        // the inside of the bend must not fold between two sections
        let half = theta[i] / segs as f64 / 2.0;
        if !(bend * half.cos() > d / 2.0 * (1.0 + 1e-9)) {
            return Err(ShapeError::param(format!(
                "pipe bend {} is too tight for d = {}: the inside of the bend would fold; \
                 use a bend larger than d/2 = {} (at this $fe at least {}), or bend = 0 for a sharp mitred corner",
                fmt_num(bend),
                fmt_num(d),
                fmt_num(d / 2.0),
                fmt_num(((d / 2.0 / half.cos()) * 1000.0).ceil() / 1000.0)
            )));
        }
        let spoke = sub(start, centre);
        // a bend that uses up a whole leg starts where the last one ended
        let near = |a: V3, b: V3| len(sub(a, b)) <= 1e-9 * bend;
        let end = if near(end, pts[i + 1]) { pts[i + 1] } else { end };
        if !out.last().is_some_and(|l| near(*l, start)) {
            out.push(start);
        }
        for k in 1..segs {
            let ang = theta[i] * k as f64 / segs as f64;
            out.push(add(centre, turn(spoke, axis, ang.cos(), ang.sin())));
        }
        out.push(end);
    }
    if out.last() != Some(&pts[n - 1]) {
        out.push(pts[n - 1]);
    }
    Ok(out)
}

/// `pipe(points, d, wall=, bend=)`: a round bar, or a tube with its bore
/// open at both ends, as one closed mesh.
pub fn pipe(p: &PipeParams, tess: &Tess, src: SourceId) -> Result<Mesh> {
    positive("pipe d", p.d)?;
    let r = p.d / 2.0;
    let bend = p.bend.unwrap_or(p.d);
    finite("pipe bend", bend)?;
    if bend < 0.0 {
        return Err(ShapeError::param(format!("pipe bend must not be negative, got {}", fmt_num(bend))));
    }
    let n = tess.segments(r) as u64;
    let ring = |radius: f64, ccw: bool| -> Vec<P2> {
        (0..n)
            .map(|k| {
                let (c, s) = sincos_frac(if ccw { k } else { (n - k) % n }, n);
                [radius * c, radius * s]
            })
            .collect()
    };
    let mut contours = vec![ring(r, true)];
    if let Some(w) = p.wall {
        positive("pipe wall", w)?;
        if w >= r {
            return Err(ShapeError::param(format!(
                "pipe wall {} must be less than d/2 = {}; leave wall out for a solid bar",
                fmt_num(w),
                fmt_num(r)
            )));
        }
        contours.push(ring(r - w, false));
    }
    let profile = Shape2D::from_valid(contours);
    let path = Path3::new(pipe_path(&p.points, bend, p.d, tess)?, false);
    // corners of the path are not corners of what the user wrote: speak of the pipe
    sweep_named(&path, &profile, src, "pipe", "centre-line point").map_err(|mut e| {
        if e.message.contains("folds over itself") {
            e.message = format!(
                "pipe folds over itself: a leg is too short for its diameter at a sharp corner, or the bend {} is too tight for d = {}",
                fmt_num(bend),
                fmt_num(p.d)
            );
        }
        e
    })
}
