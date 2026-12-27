//! `offset` and `band`.
//!
//! Every outline is first turned into a *raw* offset loop: each edge moved
//! sideways by the distance, joined at corners that open towards the offset
//! side by an arc, a mitre or a chamfer, and at corners that close by going
//! back through the original vertex. The raw loops cross themselves wherever
//! a feature collapses or two features merge. The exact 2D arrangement then
//! keeps the area with positive winding, which is the true offset: islands
//! narrower than twice a negative offset vanish, holes smaller than twice a
//! positive one close, necks split an outline in two and neighbours merge.

use crate::bool2d::{difference, resolve, FillRule};
use crate::error::{finite, Result};
use crate::predicates::P2;
use crate::shape2d::Shape2D;
use crate::tess::Tess;

/// How the offset outline goes around a corner.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Join {
    /// `offset(r=)`: an arc of the offset radius, so the result is exactly
    /// the set of points within that distance.
    Round,
    /// `offset(delta=)`: edges are extended until they meet. Corners
    /// sharper than 60 degrees are cut straight across instead (a mitre
    /// limit of 2, as in OpenSCAD), so a needle corner cannot throw a spike
    /// far away.
    Miter,
    /// `offset(delta=, chamfer=true)`: the corner is cut straight across
    /// between the ends of the two moved edges.
    Chamfer,
}

fn raw_loop(c: &[P2], d: f64, join: Join, tess: &Tess, out: &mut Vec<P2>) {
    let n = c.len();
    let mut normals: Vec<P2> = Vec::with_capacity(n); // right of travel = away from the filled side
    for i in 0..n {
        let (a, b) = (c[i], c[(i + 1) % n]);
        let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
        let len = dx.hypot(dy);
        normals.push([dy / len, -dx / len]);
    }
    let push = |out: &mut Vec<P2>, p: P2| {
        if out.last() != Some(&p) {
            out.push(p);
        }
    };
    let start = out.len();
    for i in 0..n {
        let v = c[i];
        let n1 = normals[(i + n - 1) % n];
        let n2 = normals[i];
        let a = [v[0] + d * n1[0], v[1] + d * n1[1]];
        let b = [v[0] + d * n2[0], v[1] + d * n2[1]];
        let cross = n1[0] * n2[1] - n1[1] * n2[0];
        let dot = n1[0] * n2[0] + n1[1] * n2[1];
        if cross.abs() <= 1e-7 && dot > 0.0 {
            // Practically straight (a tangent joint of an arc, say): the
            // two moved edges meet in one point. Treating it as a corner
            // would put two points a hair apart into the result.
            let k = d / (1.0 + dot);
            push(out, [v[0] + k * (n1[0] + n2[0]), v[1] + k * (n1[1] + n2[1])]);
            continue;
        }
        if cross * d > 0.0 || (cross == 0.0 && dot < 0.0) {
            // The corner opens towards the offset side.
            match join {
                Join::Round => {
                    let theta = cross.atan2(dot);
                    let theta = if cross == 0.0 { std::f64::consts::PI * d.signum() } else { theta };
                    let segs = tess.arc_segments(d.abs(), theta.to_degrees());
                    push(out, a);
                    let s = [a[0] - v[0], a[1] - v[1]];
                    for k in 1..segs {
                        let (sn, cs) = (theta * k as f64 / segs as f64).sin_cos();
                        push(out, [v[0] + cs * s[0] - sn * s[1], v[1] + sn * s[0] + cs * s[1]]);
                    }
                    push(out, b);
                }
                // mitre limit 2, as in OpenSCAD: sharper than 60 degrees is cut off
                Join::Miter if 1.0 + dot >= 0.5 => {
                    let k = d / (1.0 + dot);
                    push(out, [v[0] + k * (n1[0] + n2[0]), v[1] + k * (n1[1] + n2[1])]);
                }
                _ => {
                    push(out, a);
                    push(out, b);
                }
            }
        } else {
            // The corner closes: go through the original vertex. The little
            // loop this makes has negative winding and is discarded.
            push(out, a);
            push(out, v);
            push(out, b);
        }
    }
    while out.len() > start + 1 && out[start] == out[out.len() - 1] {
        out.pop();
    }
}

/// Moves the outline of a shape by `d`: outward for positive values, inward
/// for negative ones. Works on any valid shape; the result may have fewer or
/// more outlines than the input, or be empty.
pub fn offset(shape: &Shape2D, d: f64, join: Join, tess: &Tess) -> Result<Shape2D> {
    finite("offset distance", d)?;
    if d == 0.0 || shape.is_empty() {
        return Ok(shape.clone());
    }
    let mut loops: Vec<Vec<P2>> = Vec::with_capacity(shape.contours().len());
    for c in shape.contours() {
        let mut raw = Vec::with_capacity(c.len() * 2);
        raw_loop(c, d, join, tess, &mut raw);
        if raw.len() >= 3 {
            loops.push(raw);
        }
    }
    let mut result = resolve(&loops, FillRule::Positive)?;
    // Where an arc shrinks to its centre, or several moved edges pass
    // through almost one point, the exact result has edges a few ulps long.
    // Drop those: points closer than a billionth of the shape's size are
    // one point. (Only ever removes points; the rest stay bit for bit.)
    let mut big: f64 = 0.0;
    for p in result.contours().iter().flatten() {
        big = big.max(p[0].abs()).max(p[1].abs());
    }
    let tol = big * 2f64.powi(-30);
    for _ in 0..4 {
        let mut changed = false;
        let mut cleaned: Vec<Vec<P2>> = Vec::with_capacity(result.contours().len());
        for c in result.contours() {
            let mut out: Vec<P2> = Vec::with_capacity(c.len());
            for &p in c {
                match out.last() {
                    Some(q) if (q[0] - p[0]).abs() <= tol && (q[1] - p[1]).abs() <= tol => changed = true,
                    _ => out.push(p),
                }
            }
            while out.len() > 1 {
                let (f, l) = (out[0], out[out.len() - 1]);
                if (f[0] - l[0]).abs() <= tol && (f[1] - l[1]).abs() <= tol {
                    out.pop();
                    changed = true;
                } else {
                    break;
                }
            }
            if out.len() >= 3 {
                cleaned.push(out);
            } else {
                changed = true;
            }
        }
        if !changed {
            break;
        }
        result = resolve(&cleaned, FillRule::Positive)?;
    }
    Ok(result)
}

/// `band(outline, a, b)`: the ring between two offsets of a shape, for
/// grooves, lips and gaskets. `a` and `b` are offset distances (negative is
/// inside the outline) in either order; corners are round.
pub fn band(shape: &Shape2D, a: f64, b: f64, tess: &Tess) -> Result<Shape2D> {
    finite("band offset", a)?;
    finite("band offset", b)?;
    if a == b {
        return Err(crate::error::ShapeError::param(format!(
            "band needs two different offsets, got {a} twice"
        )));
    }
    let outer = offset(shape, a.max(b), Join::Round, tess)?;
    let inner = offset(shape, a.min(b), Join::Round, tess)?;
    difference(&outer, &inner)
}
