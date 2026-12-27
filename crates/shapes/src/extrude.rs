//! `linear_extrude`: a 2D shape pulled along Z, with optional rim chamfers
//! or fillets, twist and taper.
//!
//! # Rim treatment
//!
//! `chamfer=` and `fillet=` are built from insets of the outline, one per
//! level: a chamfer is a straight slope, a fillet a stack of insets
//! following a quarter circle. Where the outline has a sharp corner the
//! surfaces of the two walls meet in a mitre; holes get a countersink.
//!
//! Two ways of building them:
//!
//! * When every inset keeps the outline's vertices ([`Shape2D::inset`]:
//!   edges move inward and neighbours are re-joined), the walls are plain
//!   quad strips. This is the common case.
//! * Otherwise (the chamfer reaches the radius of a rounded outer corner,
//!   half the width of a thin wall or neck, small lettering, ...) each level
//!   is a true [`offset`](crate::offset::offset) of the outline, which may
//!   lose corners, split or lose whole islands, and the surface between two
//!   levels is the triangulated ring between their outlines. A chamfer is
//!   then cut in 4 steps of height. Where a feature is narrower than twice
//!   the inset it does not rise to a ridge: it ends in a small flat at the
//!   last level where it still existed (so at most a quarter of the chamfer
//!   below the true ridge, or one fillet step).
//!
//! Still refused: bottom and top treatment together taller than `h`, and a
//! rim treatment that does not fit together with `scale = 0`.
//!
//! A negative chamfer flares the rim outward instead (for example a foot).

use crate::error::{finite, non_negative, Result, ShapeError};
use crate::offset::{offset, Join};
use crate::shape2d::{fmt_num, Shape2D};
use crate::tess::{sincos_deg, sincos_frac, Tess};
use crate::transform::V3;
use crate::triangulate::triangulate;
use reopenscad_geom::mesh::SourceId;
use reopenscad_geom::Mesh;

/// `linear_extrude(h, chamfer=[bottom, top], fillet=, twist=, scale=)`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LinearExtrudeParams {
    pub h: f64,
    /// 45-degree rim chamfer `[bottom, top]` in mm. Negative flares outward.
    pub chamfer: [f64; 2],
    /// Rim rounding radius `[bottom, top]` in mm.
    pub fillet: [f64; 2],
    /// Degrees the top is turned relative to the bottom. As in OpenSCAD a
    /// positive twist turns clockwise seen from above.
    pub twist: f64,
    /// Scale of the top relative to the bottom, `[x, y]`. `[0, 0]` tapers a
    /// single outline without holes to a point.
    pub scale: [f64; 2],
    /// Number of layers for a twisted extrusion. Default: from `$fe`/`$fn`.
    pub slices: Option<u32>,
    /// Centre on Z instead of standing on the XY plane.
    pub center: bool,
}

impl LinearExtrudeParams {
    pub fn new(h: f64) -> Self {
        LinearExtrudeParams {
            h,
            chamfer: [0.0; 2],
            fillet: [0.0; 2],
            twist: 0.0,
            scale: [1.0; 2],
            slices: None,
            center: false,
        }
    }
    pub fn chamfer(mut self, bottom: f64, top: f64) -> Self {
        self.chamfer = [bottom, top];
        self
    }
    pub fn fillet(mut self, bottom: f64, top: f64) -> Self {
        self.fillet = [bottom, top];
        self
    }
    pub fn twist(mut self, deg: f64) -> Self {
        self.twist = deg;
        self
    }
    pub fn scale(mut self, s: [f64; 2]) -> Self {
        self.scale = s;
        self
    }
    pub fn center(mut self, center: bool) -> Self {
        self.center = center;
        self
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Rim {
    None,
    Chamfer(f64),
    Fillet(f64),
}

impl Rim {
    fn height(&self) -> f64 {
        match *self {
            Rim::None => 0.0,
            Rim::Chamfer(c) => c.abs(),
            Rim::Fillet(r) => r,
        }
    }
}

struct Level {
    z: f64,
    inset: f64,
}

pub fn linear_extrude(shape: &Shape2D, p: &LinearExtrudeParams, tess: &Tess, src: SourceId) -> Result<Mesh> {
    finite("linear_extrude h", p.h)?;
    if p.h <= 0.0 {
        return Err(ShapeError::param(format!(
            "linear_extrude h must be greater than 0, got {}",
            fmt_num(p.h)
        )));
    }
    if shape.is_empty() {
        return Err(ShapeError::geometry("linear_extrude needs a 2D shape, got an empty one"));
    }
    finite("linear_extrude twist", p.twist)?;
    non_negative("linear_extrude scale x", p.scale[0])?;
    non_negative("linear_extrude scale y", p.scale[1])?;
    let apex = p.scale[0] == 0.0 && p.scale[1] == 0.0;
    if !apex && (p.scale[0] == 0.0 || p.scale[1] == 0.0) {
        return Err(ShapeError::param(
            "linear_extrude scale of 0 on one axis only would flatten the top to a line; \
             use 0 on both axes for a point",
        ));
    }
    let mut rims = [Rim::None; 2];
    for (i, end) in ["bottom", "top"].iter().enumerate() {
        finite("linear_extrude chamfer", p.chamfer[i])?;
        non_negative("linear_extrude fillet", p.fillet[i])?;
        rims[i] = match (p.chamfer[i] != 0.0, p.fillet[i] != 0.0) {
            (true, true) => {
                return Err(ShapeError::param(format!(
                    "linear_extrude has both a chamfer and a fillet at the {end}; give only one"
                )))
            }
            (true, false) => Rim::Chamfer(p.chamfer[i]),
            (false, true) => Rim::Fillet(p.fillet[i]),
            _ => Rim::None,
        };
    }
    if apex {
        if rims[1] != Rim::None {
            return Err(ShapeError::param(
                "linear_extrude with scale=0 ends in a point, so it cannot have a top chamfer or fillet",
            ));
        }
        if shape.contours().len() != 1 {
            return Err(ShapeError::param(
                "linear_extrude with scale=0 needs a single outline without holes",
            ));
        }
    }
    let used = rims[0].height() + rims[1].height();
    if used > p.h * (1.0 + 1e-9) {
        return Err(ShapeError::param(format!(
            "linear_extrude chamfer/fillet does not fit: bottom and top need {} mm together but h is {}",
            fmt_num(used),
            fmt_num(p.h)
        )));
    }
    let z_b = rims[0].height().min(p.h);
    let z_t = (p.h - rims[1].height()).max(z_b);
    let rim_tess = tess.halved();

    // ---- levels, bottom to top ----
    let eps = p.h * 1e-12;
    let build_levels = |steps: u32| -> Result<Vec<Level>> {
    let mut levels: Vec<Level> = Vec::new();
    let push = |levels: &mut Vec<Level>, z: f64, inset: f64| {
        if let Some(l) = levels.last() {
            if (l.z - z).abs() <= eps {
                return;
            }
        }
        levels.push(Level { z, inset });
    };
    match rims[0] {
        Rim::None => push(&mut levels, 0.0, 0.0),
        Rim::Chamfer(c) => {
            for k in 0..=steps {
                let f = k as f64 / steps as f64;
                let z = if k == steps { z_b } else { z_b * f };
                push(&mut levels, z, if k == steps { 0.0 } else { c * (1.0 - f) });
            }
        }
        Rim::Fillet(r) => {
            let segs = rim_tess.arc_segments(r, 90.0) as u64;
            for k in 0..=segs {
                let (c, s) = sincos_frac(k, 4 * segs);
                let z = if k == segs { z_b } else { r * (1.0 - c) };
                push(&mut levels, z, r * (1.0 - s));
            }
        }
    }
    let mut max_r: f64 = 0.0;
    let mut max_edge: f64 = 0.0;
    for c in shape.contours() {
        for (i, q) in c.iter().enumerate() {
            max_r = max_r.max(q[0].hypot(q[1]));
            let b = c[(i + 1) % c.len()];
            max_edge = max_edge.max((b[0] - q[0]).hypot(b[1] - q[1]));
        }
    }
    let grow = p.scale[0].max(p.scale[1]).max(1.0);
    max_r *= grow;
    let body = z_t - z_b;
    if body > eps {
        let part = body / p.h;
        let slices = match p.slices {
            Some(s) => s.max(1),
            None => {
                // Two things bend a wall facet. The corners travel on arcs
                // (sagitta rule on the largest radius), and an outline edge
                // of length L that turns by an angle a between two layers
                // becomes a warped quad whose diagonal is L a / 4 away from
                // the true surface. A different scale in X and Y warps the
                // quad the same way.
                let arcs = if p.twist != 0.0 { tess.arc_segments(max_r, p.twist.abs() * part) } else { 1 };
                let warp = if tess.fn_.is_none() {
                    let turn = max_edge * grow * p.twist.abs().to_radians() + max_edge * (p.scale[0] - p.scale[1]).abs();
                    let k = (turn * part / (4.0 * tess.fe)).ceil();
                    if k > 1e7 {
                        return Err(ShapeError::limit(
                            "linear_extrude twist needs more than 10 million layers at this $fe; \
                             set slices= or use a larger $fe",
                        ));
                    }
                    (k as u32).max(1)
                } else {
                    1
                };
                arcs.max(warp)
            }
        };
        for k in 1..=slices {
            let z = if k == slices { z_t } else { z_b + body * k as f64 / slices as f64 };
            push(&mut levels, z, 0.0);
        }
    }
    match rims[1] {
        Rim::None => {}
        Rim::Chamfer(c) => {
            for k in 1..=steps {
                let f = k as f64 / steps as f64;
                let z = if k == steps { p.h } else { z_t + (p.h - z_t) * f };
                push(&mut levels, z, if k == steps { c } else { c * f });
            }
        }
        Rim::Fillet(r) => {
            let segs = rim_tess.arc_segments(r, 90.0) as u64;
            for k in 1..=segs {
                let (c, s) = sincos_frac(k, 4 * segs);
                let z = if k == segs { p.h } else { z_t + r * s };
                push(&mut levels, z, r * (1.0 - c));
            }
        }
    }
    if levels.len() < 2 {
        return Err(ShapeError::param("linear_extrude: nothing left between the rim treatments"));
    }
    Ok(levels)
    };
    let levels = build_levels(1)?;
    let z0 = if p.center { -p.h / 2.0 } else { 0.0 };

    // ---- inset outlines, one per distinct inset ----
    let mut inset_vals: Vec<f64> = Vec::new();
    let mut inset_shapes: Vec<Shape2D> = Vec::new();
    let mut level_shape: Vec<usize> = Vec::with_capacity(levels.len());
    for l in &levels {
        let idx = match inset_vals.iter().position(|v| *v == l.inset) {
            Some(i) => i,
            None => {
                let s = match shape.inset(l.inset) {
                    Ok(s) => s,
                    Err(e) if apex => {
                        return Err(ShapeError {
                            kind: e.kind,
                            message: format!("linear_extrude rim chamfer/fillet: {}", e.message),
                        })
                    }
                    Err(_) => {
                        // edges that shrink to nothing on the way are followed; only an outline
                        // that meets itself needs true offsets, which come out in steps
                        if let Some(mesh) = extrude_through_events(shape, p, &levels, &rims, z_b, z_t, src, z0) {
                            return Ok(mesh);
                        }
                        return extrude_general(shape, p, &build_levels(4)?, tess, src, z0);
                    }
                };
                inset_vals.push(l.inset);
                inset_shapes.push(s);
                inset_vals.len() - 1
            }
        };
        level_shape.push(idx);
    }

    // ---- vertices ----
    let n = shape.point_count();
    let n_levels = levels.len();
    let ring_levels = if apex { n_levels - 1 } else { n_levels };
    if (n as u64) * (n_levels as u64) > (u32::MAX / 4) as u64 {
        return Err(crate::revolve::too_many());
    }
    let mut verts: Vec<V3> = Vec::with_capacity(n * ring_levels + 1);
    for (li, l) in levels.iter().enumerate().take(ring_levels) {
        push_ring(&mut verts, &inset_shapes[level_shape[li]], l.z, p, z0);
    }
    let apex_id = verts.len() as u32;
    if apex {
        verts.push([0.0, 0.0, p.h + z0]);
    }

    // ---- faces ----
    let bottom_cap = triangulate(&inset_shapes[level_shape[0]])?;
    let mut tris: Vec<[u32; 3]> = Vec::with_capacity(2 * n * n_levels + 2 * bottom_cap.len());
    for t in &bottom_cap {
        tris.push([t[0], t[2], t[1]]);
    }
    let n32 = n as u32;
    for li in 0..n_levels - 1 {
        let lo = li as u32 * n32;
        let to_apex = apex && li + 1 == n_levels - 1;
        let hi = lo + n32;
        let mut offset = 0u32;
        for c in shape.contours() {
            let m = c.len() as u32;
            for i in 0..m {
                let a = offset + i;
                let b = offset + (i + 1) % m;
                if to_apex {
                    tris.push([lo + a, lo + b, apex_id]);
                } else {
                    tris.push([lo + a, lo + b, hi + b]);
                    tris.push([lo + a, hi + b, hi + a]);
                }
            }
            offset += m;
        }
    }
    if !apex {
        let top_idx = level_shape[n_levels - 1];
        let base = (n_levels as u32 - 1) * n32;
        let owned;
        let top_cap: &[[u32; 3]] = if top_idx == level_shape[0] {
            &bottom_cap
        } else {
            owned = triangulate(&inset_shapes[top_idx])?;
            &owned
        };
        for t in top_cap {
            tris.push([base + t[0], base + t[1], base + t[2]]);
        }
    }
    Ok(Mesh { verts, src: vec![src; tris.len()], tris })
}

fn push_ring(verts: &mut Vec<V3>, shape: &Shape2D, lz: f64, p: &LinearExtrudeParams, z0: f64) {
    let t = lz / p.h;
    let sx = 1.0 + (p.scale[0] - 1.0) * t;
    let sy = 1.0 + (p.scale[1] - 1.0) * t;
    let (c, s) = if p.twist != 0.0 { sincos_deg(-p.twist * t) } else { (1.0, 0.0) };
    let z = lz + z0;
    let plain = sx == 1.0 && sy == 1.0 && p.twist == 0.0;
    for q in shape.contours().iter().flatten() {
        if plain {
            verts.push([q[0], q[1], z]);
        } else {
            let (x, y) = (q[0] * sx, q[1] * sy);
            verts.push([x * c - y * s + 0.0, x * s + y * c + 0.0, z]);
        }
    }
}

/// A mitred inset that goes on when an edge has shrunk to nothing: its two ends are then one
/// point, and the neighbouring edges meet there. Every outline keeps its number of points (the
/// ends of a vanished edge are equal), so the walls between two insets are still strips.
struct Wave {
    /// The outlines as they are now, point for point.
    full: Vec<Vec<[f64; 2]>>,
    /// Shorter than this an edge counts as gone.
    gone: f64,
}

impl Wave {
    /// The distinct points of an outline, each with the first of the points it stands for.
    fn distinct(c: &[[f64; 2]]) -> Vec<usize> {
        let n = c.len();
        let mut out: Vec<usize> = (0..n).filter(|i| c[*i] != c[(i + n - 1) % n]).collect();
        if out.is_empty() {
            out.push(0);
        }
        out
    }

    /// How fast each distinct point moves for an inset of 1, and how soon the first edge is gone.
    fn speeds(&self, sign: f64) -> Option<(Vec<Vec<[f64; 2]>>, f64)> {
        let mut soon = f64::INFINITY;
        let mut all = Vec::with_capacity(self.full.len());
        for c in &self.full {
            let d = Self::distinct(c);
            let m = d.len();
            if m < 3 {
                return None;
            }
            let dir: Vec<[f64; 2]> = (0..m)
                .map(|i| {
                    let (a, b) = (c[d[i]], c[d[(i + 1) % m]]);
                    let l = (b[0] - a[0]).hypot(b[1] - a[1]);
                    [(b[0] - a[0]) / l, (b[1] - a[1]) / l]
                })
                .collect();
            let mut v = Vec::with_capacity(m);
            for i in 0..m {
                // left of an edge is the filled side
                let (n1, n2) = ([-dir[(i + m - 1) % m][1], dir[(i + m - 1) % m][0]], [-dir[i][1], dir[i][0]]);
                let k = 1.0 + n1[0] * n2[0] + n1[1] * n2[1];
                if k < 1e-9 {
                    return None;
                }
                v.push([sign * (n1[0] + n2[0]) / k, sign * (n1[1] + n2[1]) / k]);
            }
            for i in 0..m {
                let (a, b) = (c[d[i]], c[d[(i + 1) % m]]);
                let l = (b[0] - a[0]).hypot(b[1] - a[1]);
                let j = (i + 1) % m;
                let shrink = (v[i][0] - v[j][0]) * dir[i][0] + (v[i][1] - v[j][1]) * dir[i][1];
                if shrink > 1e-12 {
                    soon = soon.min(l / shrink);
                }
            }
            all.push(v);
        }
        Some((all, soon))
    }

    fn step(&mut self, v: &[Vec<[f64; 2]>], by: f64) {
        for (c, v) in self.full.iter_mut().zip(v) {
            let d = Self::distinct(c);
            let n = c.len();
            let moved: Vec<[f64; 2]> = d.iter().zip(v).map(|(i, v)| [c[*i][0] + by * v[0] + 0.0, c[*i][1] + by * v[1] + 0.0]).collect();
            for (k, to) in moved.iter().enumerate() {
                let end = d[(k + 1) % d.len()];
                let mut i = d[k];
                loop {
                    c[i] = *to;
                    i = (i + 1) % n;
                    if i == end || d.len() == 1 {
                        break;
                    }
                }
            }
        }
    }

    /// Makes the two ends of every edge that is gone one point. `false` when an outline is gone whole.
    fn join(&mut self) -> bool {
        for c in &mut self.full {
            let n = c.len();
            loop {
                let d = Self::distinct(c);
                let m = d.len();
                if m < 3 {
                    return false;
                }
                let Some(k) = (0..m).find(|k| {
                    let (a, b) = (c[d[*k]], c[d[(*k + 1) % m]]);
                    (b[0] - a[0]).hypot(b[1] - a[1]) < self.gone
                }) else {
                    break;
                };
                let (a, b) = (c[d[k]], c[d[(k + 1) % m]]);
                let to = [(a[0] + b[0]) / 2.0 + 0.0, (a[1] + b[1]) / 2.0 + 0.0];
                let end = d[(k + 2) % m];
                let mut i = d[k];
                loop {
                    c[i] = to;
                    i = (i + 1) % n;
                    if i == end {
                        break;
                    }
                }
            }
        }
        true
    }

    /// The outlines without their repeated points, when they are still a shape that turns the
    /// same way round as `like`.
    fn shape(&self, like: &Shape2D) -> Option<Shape2D> {
        let mut out = Vec::with_capacity(self.full.len());
        for (c, was) in self.full.iter().zip(like.contours()) {
            let r: Vec<[f64; 2]> = Self::distinct(c).iter().map(|i| c[*i]).collect();
            if r.len() < 3 || (crate::shape2d::signed_area2(&r) > 0.0) != (crate::shape2d::signed_area2(was) > 0.0) {
                return None;
            }
            out.push(r);
        }
        let s = Shape2D::new(out.clone()).ok()?;
        // nothing was turned round or put in another order
        (s.contours() == out.as_slice()).then_some(s)
    }
}

/// The rim treatment makes edges of the outline shrink to nothing (a chamfer larger than a
/// short edge, or than the radius of a rounded outer corner) but the outline never meets
/// itself: the insets follow that, with a level wherever an edge goes, and the rim is as clean
/// as on any other outline. `None` when the outline does meet itself, or loses an island.
#[allow(clippy::too_many_arguments)]
fn extrude_through_events(shape: &Shape2D, p: &LinearExtrudeParams, levels: &[Level], rims: &[Rim; 2], z_b: f64, z_t: f64, src: SourceId, z0: f64) -> Option<Mesh> {
    // the height at which a rim has a given inset
    let height = |rim: usize, inset: f64| -> f64 {
        match (rim, rims[rim]) {
            (0, Rim::Chamfer(c)) => z_b * (1.0 - inset / c),
            (0, Rim::Fillet(r)) => {
                let s = (1.0 - inset / r).clamp(0.0, 1.0);
                r * (1.0 - (1.0 - s * s).sqrt())
            }
            (_, Rim::Chamfer(c)) => z_t + (p.h - z_t) * inset / c,
            (_, Rim::Fillet(r)) => {
                let c = (1.0 - inset / r).clamp(0.0, 1.0);
                z_t + r * (1.0 - c * c).sqrt()
            }
            _ => 0.0,
        }
    };
    let deepest = |rim: usize| match rims[rim] {
        Rim::None => 0.0,
        Rim::Chamfer(c) => c,
        Rim::Fillet(r) => r,
    };
    // every inset that is wanted, inward and outward apart, each with its outlines
    let mut known: Vec<(f64, Vec<Vec<[f64; 2]>>, Shape2D)> = vec![(0.0, shape.contours().to_vec(), shape.clone())];
    let mut events: Vec<f64> = Vec::new();
    for sign in [1.0, -1.0] {
        let mut want: Vec<f64> = levels.iter().map(|l| l.inset * sign).filter(|d| *d > 0.0).collect();
        want.sort_by(|a, b| a.total_cmp(b));
        want.dedup();
        let Some(&most) = want.last() else { continue };
        let mut wave = Wave { full: shape.contours().to_vec(), gone: 1e-5 * most + 1e-9 };
        let mut at = 0.0;
        let mut count = 0;
        for d in want {
            loop {
                let (v, soon) = wave.speeds(sign)?;
                if at + soon >= d - wave.gone {
                    wave.step(&v, d - at);
                    at = d;
                    if !wave.join() {
                        return None;
                    }
                    known.push((sign * d, wave.full.clone(), wave.shape(shape)?));
                    break;
                }
                wave.step(&v, soon);
                at += soon;
                if !wave.join() {
                    return None;
                }
                count += 1;
                if count > 400 {
                    return None;
                }
                if events.last().is_none_or(|e| (sign * at - e).abs() > wave.gone) {
                    known.push((sign * at, wave.full.clone(), wave.shape(shape)?));
                    events.push(sign * at);
                }
            }
        }
    }
    // the levels, with one more wherever an edge goes
    let mut all: Vec<(f64, f64)> = levels.iter().map(|l| (l.z, l.inset)).collect();
    for rim in 0..2 {
        let deep = deepest(rim);
        for e in &events {
            if deep != 0.0 && e / deep > 0.0 && e.abs() < deep.abs() && !all.iter().any(|l| l.1 == *e && (if rim == 0 { l.0 <= z_b } else { l.0 >= z_t })) {
                all.push((height(rim, *e), *e));
            }
        }
    }
    all.sort_by(|a, b| a.0.total_cmp(&b.0));
    all.dedup_by(|b, a| (b.0 - a.0).abs() <= p.h * 1e-12);
    let of = |inset: f64| known.iter().position(|k| k.0 == inset);
    let which: Option<Vec<usize>> = all.iter().map(|l| of(l.1)).collect();
    let which = which?;

    let n = shape.point_count();
    if (n as u64) * (all.len() as u64) > (u32::MAX / 4) as u64 {
        return None;
    }
    let mut verts: Vec<V3> = Vec::with_capacity(n * all.len());
    // points of a level that are one point have one number
    let mut id: Vec<u32> = Vec::with_capacity(n * all.len());
    for (li, l) in all.iter().enumerate() {
        let base = verts.len() as u32;
        let full = &known[which[li]].1;
        push_ring(&mut verts, &Shape2D::from_valid(full.clone()), l.0, p, z0);
        let mut o = 0u32;
        for c in full {
            let m = c.len();
            let d = Wave::distinct(c);
            let mut own = vec![0u32; m];
            for (k, first) in d.iter().enumerate() {
                let end = d[(k + 1) % d.len()];
                let mut i = *first;
                loop {
                    own[i] = base + o + *first as u32;
                    i = (i + 1) % m;
                    if i == end {
                        break;
                    }
                }
            }
            id.extend(own);
            o += m as u32;
        }
    }
    let mut tris: Vec<[u32; 3]> = Vec::with_capacity(2 * n * all.len());
    // an end face: the triangles of the outline without its repeated points
    let cap = |li: usize, up: bool, tris: &mut Vec<[u32; 3]>| -> Option<()> {
        let (_, full, reduced) = &known[which[li]];
        let mut ids: Vec<u32> = Vec::with_capacity(reduced.point_count());
        let mut o = 0usize;
        for c in full {
            ids.extend(Wave::distinct(c).iter().map(|i| id[li * n + o + *i]));
            o += c.len();
        }
        for t in triangulate(reduced).ok()? {
            let t = t.map(|i| ids[i as usize]);
            tris.push(if up { t } else { [t[0], t[2], t[1]] });
        }
        Some(())
    };
    cap(0, false, &mut tris)?;
    for li in 0..all.len() - 1 {
        let (lo, hi) = (li * n, (li + 1) * n);
        let mut o = 0usize;
        for c in shape.contours() {
            let m = c.len();
            for i in 0..m {
                let (a, b) = (o + i, o + (i + 1) % m);
                for t in [[id[lo + a], id[lo + b], id[hi + b]], [id[lo + a], id[hi + b], id[hi + a]]] {
                    if t[0] != t[1] && t[1] != t[2] && t[0] != t[2] {
                        tris.push(t);
                    }
                }
            }
            o += m;
        }
    }
    cap(all.len() - 1, true, &mut tris)?;
    // only the points that are used
    let mut new = vec![u32::MAX; verts.len()];
    let mut kept: Vec<V3> = Vec::new();
    for t in &mut tris {
        for i in t.iter_mut() {
            if new[*i as usize] == u32::MAX {
                new[*i as usize] = kept.len() as u32;
                kept.push(verts[*i as usize]);
            }
            *i = new[*i as usize];
        }
    }
    let mesh = Mesh { verts: kept, src: vec![src; tris.len()], tris };
    mesh.validate().ok()?;
    Some(mesh)
}

/// The rim treatment changes the outline's topology: every level is a true
/// offset, and the surface between two different levels is the triangulated
/// ring between their outlines.
fn extrude_general(
    shape: &Shape2D,
    p: &LinearExtrudeParams,
    levels: &[Level],
    tess: &Tess,
    src: SourceId,
    z0: f64,
) -> Result<Mesh> {
    let mut inset_vals: Vec<f64> = Vec::new();
    let mut shapes: Vec<Shape2D> = Vec::new();
    let mut level_shape: Vec<usize> = Vec::with_capacity(levels.len());
    for l in levels {
        let idx = match inset_vals.iter().position(|v| *v == l.inset) {
            Some(i) => i,
            None => {
                let s = if l.inset == 0.0 { shape.clone() } else { offset(shape, -l.inset, Join::Miter, tess)? };
                inset_vals.push(l.inset);
                shapes.push(s);
                shapes.len() - 1
            }
        };
        level_shape.push(idx);
    }
    let total: u64 = level_shape.iter().map(|&i| shapes[i].point_count() as u64).sum();
    if total > (u32::MAX / 4) as u64 {
        return Err(crate::revolve::too_many());
    }
    let mut verts: Vec<V3> = Vec::with_capacity(total as usize);
    let mut base: Vec<u32> = Vec::with_capacity(levels.len());
    for (li, l) in levels.iter().enumerate() {
        base.push(verts.len() as u32);
        push_ring(&mut verts, &shapes[level_shape[li]], l.z, p, z0);
    }
    let mut tris: Vec<[u32; 3]> = Vec::with_capacity(2 * total as usize);
    let first = &shapes[level_shape[0]];
    if !first.is_empty() {
        for t in triangulate(first)? {
            tris.push([base[0] + t[0], base[0] + t[2], base[0] + t[1]]);
        }
    }
    let mut ids: Vec<u32> = Vec::new();
    let mut flats = vec![0u8; levels.len()];
    for li in 0..levels.len() - 1 {
        let (ia, ib) = (level_shape[li], level_shape[li + 1]);
        if ia == ib {
            let (lo, hi) = (base[li], base[li + 1]);
            let mut o = 0u32;
            for c in shapes[ia].contours() {
                let m = c.len() as u32;
                for i in 0..m {
                    let (a, b) = (o + i, o + (i + 1) % m);
                    tris.push([lo + a, lo + b, hi + b]);
                    tris.push([lo + a, hi + b, hi + a]);
                }
                o += m;
            }
            continue;
        }
        // the level with the smaller inset holds the larger outline
        let lower_is_big = levels[li].inset < levels[li + 1].inset;
        let (big, small, base_big, base_small) = if lower_is_big {
            (&shapes[ia], &shapes[ib], base[li], base[li + 1])
        } else {
            (&shapes[ib], &shapes[ia], base[li + 1], base[li])
        };
        let mut contours: Vec<Vec<[f64; 2]>> = Vec::with_capacity(big.contours().len() + small.contours().len());
        ids.clear();
        let mut o = 0u32;
        for c in big.contours() {
            contours.push(c.clone());
            ids.extend((0..c.len() as u32).map(|i| base_big + o + i));
            o += c.len() as u32;
        }
        o = 0;
        for c in small.contours() {
            let m = c.len() as u32;
            contours.push(c.iter().rev().copied().collect());
            ids.extend((0..m).map(|i| base_small + o + (m - 1 - i)));
            o += m;
        }
        let ring = Shape2D::from_valid(contours);
        let mut t = triangulate(&ring).map_err(|e| ShapeError {
            kind: e.kind,
            message: format!("linear_extrude rim chamfer/fillet: {}", e.message),
        })?;
        let (flat_big, flat_small) = slope_ring(&ring, &mut t, big.point_count() as u32);
        let (l_big, l_small) = if lower_is_big { (li, li + 1) } else { (li + 1, li) };
        // bit 0/1: a flat of this level seen from the ring below/above, on
        // the larger outline; bit 2/3: the same on the smaller outline
        if flat_big {
            flats[l_big] |= if lower_is_big { 2 } else { 1 };
        }
        if flat_small {
            flats[l_small] |= if lower_is_big { 4 } else { 8 };
        }
        for t in t {
            let (a, b, c) = (ids[t[0] as usize], ids[t[1] as usize], ids[t[2] as usize]);
            // seen from above the ring is counter-clockwise; it faces up
            // when the larger outline is the lower one
            tris.push(if lower_is_big { [a, b, c] } else { [a, c, b] });
        }
    }
    let last = levels.len() - 1;
    // A flat step is fine when there is material behind it. It is not when
    // it would lie on an end face, or back to back with the flat of the
    // neighbouring ring: that part of the solid would have no thickness.
    for (li, f) in flats.iter().enumerate() {
        let on_cap = (li == 0 && f & 2 != 0) || (li == last && f & 1 != 0);
        if on_cap || f & 3 == 3 || f & 12 == 12 {
            return Err(ShapeError::limit(
                "linear_extrude rim chamfer/fillet: part of the outline is too thin to keep any height \
                 under this chamfer or fillet; make it smaller or leave some height between bottom and top treatment",
            ));
        }
    }
    let top = &shapes[level_shape[last]];
    if !top.is_empty() {
        for t in triangulate(top)? {
            tris.push([base[last] + t[0], base[last] + t[1], base[last] + t[2]]);
        }
    }
    if tris.is_empty() {
        return Err(ShapeError::geometry("linear_extrude: the rim chamfer/fillet leaves nothing of the shape"));
    }
    Ok(Mesh { verts, src: vec![src; tris.len()], tris })
}

/// Re-triangulates a ring between two outlines so that, wherever possible,
/// every triangle has corners on both outlines and so becomes a sloped
/// facet. A triangle with all corners on one outline is a flat step; those
/// are flipped away against a neighbour that reaches the other outline.
/// Returns whether flats remain on the larger (indices below `nb`) and on
/// the smaller outline; they remain where a feature of one outline has no
/// counterpart on the other.
fn slope_ring(ring: &Shape2D, tris: &mut [[u32; 3]], nb: u32) -> (bool, bool) {
    use crate::bool2d::FxMap;
    use crate::predicates::orient2d;
    let same = |t: &[u32; 3]| (t[0] < nb) == (t[1] < nb) && (t[1] < nb) == (t[2] < nb);
    if !tris.iter().any(same) {
        return (false, false);
    }
    let pts: Vec<[f64; 2]> = ring.contours().iter().flatten().copied().collect();
    let mut edge: FxMap<(u32, u32), u32> = FxMap::with_capacity_and_hasher(tris.len() * 3, Default::default());
    for (ti, t) in tris.iter().enumerate() {
        for k in 0..3 {
            edge.insert((t[k], t[(k + 1) % 3]), ti as u32);
        }
    }
    loop {
        let mut changed = false;
        for ti in 0..tris.len() {
            let t = tris[ti];
            if !same(&t) {
                continue;
            }
            let side = t[0] < nb;
            for k in 0..3 {
                let (u, v, c) = (t[k], t[(k + 1) % 3], t[(k + 2) % 3]);
                let Some(&tj) = edge.get(&(v, u)) else { continue };
                let o = tris[tj as usize];
                let Some(&x) = o.iter().find(|q| **q != u && **q != v) else { continue };
                if (x < nb) == side {
                    continue;
                }
                let (pu, pv, pc, px) = (pts[u as usize], pts[v as usize], pts[c as usize], pts[x as usize]);
                if orient2d(pu, px, pc) > 0.0 && orient2d(px, pv, pc) > 0.0 {
                    edge.remove(&(u, v));
                    edge.remove(&(v, u));
                    tris[ti] = [u, x, c];
                    tris[tj as usize] = [x, v, c];
                    edge.insert((u, x), ti as u32);
                    edge.insert((x, c), ti as u32);
                    edge.insert((c, u), ti as u32);
                    edge.insert((x, v), tj);
                    edge.insert((v, c), tj);
                    edge.insert((c, x), tj);
                    changed = true;
                    break;
                }
            }
        }
        if !changed {
            break;
        }
    }
    let (mut fb, mut fs) = (false, false);
    for t in tris.iter() {
        if same(t) {
            if t[0] < nb {
                fb = true;
            } else {
                fs = true;
            }
        }
    }
    (fb, fs)
}
