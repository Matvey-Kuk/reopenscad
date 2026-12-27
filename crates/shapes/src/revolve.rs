//! Solids of revolution: `rotate_extrude` and everything built on it
//! (sphere, torus, cylinder, cone, tube, capsule).
//!
//! A profile in the (radius, z) half-plane is swept about the Z axis.
//! Profile points exactly on the axis become a single vertex, and the faces
//! next to them are triangle fans, so poles and cone tips never produce
//! collapsed quads.

use crate::error::{finite, positive, Result, ShapeError};
use crate::predicates::P2;
use crate::shape2d::{fmt_num, treat_corners, Corner, Shape2D};
use crate::tess::{sincos_deg, sincos_frac, Tess};
use crate::transform::{norm, sub, transform_in_place, Frame, V3};
use crate::triangulate::triangulate;
use reopenscad_geom::mesh::SourceId;
use reopenscad_geom::Mesh;

pub(crate) enum Sweep {
    Full,
    Partial { start_deg: f64, sweep_deg: f64 },
}

pub(crate) fn too_many() -> ShapeError {
    ShapeError::limit("shape needs more than 2 billion triangles; use a larger $fe or a smaller $fn")
}

/// Sweeps closed profile contours (x = radius >= 0, y = z) about the Z axis
/// in `steps` segments. For a partial sweep, `cap` is the triangulation of
/// the profile (indices into the flattened points).
pub(crate) fn revolve(
    contours: &[Vec<P2>],
    steps: u32,
    sweep: Sweep,
    cap: Option<&[[u32; 3]]>,
    src: SourceId,
) -> Result<Mesh> {
    let full = matches!(sweep, Sweep::Full);
    let cols = if full { steps } else { steps + 1 } as usize;
    let trig: Vec<(f64, f64)> = match sweep {
        Sweep::Full => (0..steps as u64).map(|k| sincos_frac(k, steps as u64)).collect(),
        Sweep::Partial { start_deg, sweep_deg } => (0..=steps)
            .map(|k| sincos_deg(start_deg + sweep_deg * k as f64 / steps as f64))
            .collect(),
    };
    let total: usize = contours.iter().map(|c| c.len()).sum();
    let on_axis_count = contours.iter().flatten().filter(|p| p[0] == 0.0).count();
    let n_verts = on_axis_count + (total - on_axis_count) * cols;
    let n_tris = 2 * total * steps as usize + cap.map_or(0, |c| 2 * c.len());
    if n_verts > (u32::MAX / 2) as usize || n_tris > (u32::MAX / 2) as usize {
        return Err(too_many());
    }
    let mut verts: Vec<V3> = Vec::with_capacity(n_verts);
    let mut base: Vec<u32> = Vec::with_capacity(total);
    let mut on_axis: Vec<bool> = Vec::with_capacity(total);
    for c in contours {
        let m = c.len();
        for (i, p) in c.iter().enumerate() {
            base.push(verts.len() as u32);
            if p[0] == 0.0 {
                on_axis.push(true);
                // In a closed sweep a point on the axis between two other
                // axis points touches no face: leave it out.
                let buried = full && c[(i + m - 1) % m][0] == 0.0 && c[(i + 1) % m][0] == 0.0;
                if !buried {
                    verts.push([0.0, 0.0, p[1]]);
                }
            } else {
                on_axis.push(false);
                for &(cs, sn) in &trig {
                    verts.push([p[0] * cs + 0.0, p[0] * sn + 0.0, p[1]]);
                }
            }
        }
    }
    let mut tris: Vec<[u32; 3]> = Vec::with_capacity(n_tris);
    let mut offset = 0usize;
    for c in contours {
        let n = c.len();
        for i in 0..n {
            let ia = offset + i;
            let ib = offset + (i + 1) % n;
            let (a, b) = (base[ia], base[ib]);
            match (on_axis[ia], on_axis[ib]) {
                (true, true) => {}
                (true, false) => {
                    for k in 0..steps {
                        let k1 = if full { (k + 1) % steps } else { k + 1 };
                        tris.push([a, b + k1, b + k]);
                    }
                }
                (false, true) => {
                    for k in 0..steps {
                        let k1 = if full { (k + 1) % steps } else { k + 1 };
                        tris.push([a + k, a + k1, b]);
                    }
                }
                (false, false) => {
                    for k in 0..steps {
                        let k1 = if full { (k + 1) % steps } else { k + 1 };
                        tris.push([a + k, a + k1, b + k1]);
                        tris.push([a + k, b + k1, b + k]);
                    }
                }
            }
        }
        offset += n;
    }
    if !full {
        let cap = cap.expect("partial sweep needs a cap triangulation");
        let at = |i: u32, col: u32| -> u32 {
            if on_axis[i as usize] {
                base[i as usize]
            } else {
                base[i as usize] + col
            }
        };
        for t in cap {
            tris.push([at(t[0], 0), at(t[1], 0), at(t[2], 0)]);
        }
        for t in cap {
            tris.push([at(t[0], steps), at(t[2], steps), at(t[1], steps)]);
        }
    }
    let src = vec![src; tris.len()];
    Ok(Mesh { verts, tris, src })
}

/// `rotate_extrude(angle)`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RotateExtrudeParams {
    /// Sweep in degrees. 360 (or more) closes the ring. Negative sweeps
    /// clockwise seen from +Z.
    pub angle: f64,
    /// Angle in degrees where the sweep starts, measured from +X.
    pub start: f64,
}

impl Default for RotateExtrudeParams {
    fn default() -> Self {
        RotateExtrudeParams { angle: 360.0, start: 0.0 }
    }
}

/// Sweeps a 2D shape about the Z axis. The shape's X becomes the radius and
/// its Y becomes Z. The shape must lie in X >= 0; points within a billionth
/// of the largest radius of the axis count as on it.
///
/// The number of segments around follows the tessellation rule for the
/// largest radius of the shape. The shape's own curves are used as given.
pub fn rotate_extrude(shape: &Shape2D, p: &RotateExtrudeParams, tess: &Tess, src: SourceId) -> Result<Mesh> {
    finite("rotate_extrude angle", p.angle)?;
    finite("rotate_extrude start", p.start)?;
    if p.angle == 0.0 {
        return Err(ShapeError::param("rotate_extrude angle must not be 0"));
    }
    if shape.is_empty() {
        return Err(ShapeError::geometry("rotate_extrude needs a 2D shape, got an empty one"));
    }
    let mut max_r: f64 = 0.0;
    let mut min_x: f64 = f64::INFINITY;
    for q in shape.contours().iter().flatten() {
        max_r = max_r.max(q[0].abs());
        min_x = min_x.min(q[0]);
    }
    let snap = max_r * 1e-9;
    if min_x < -snap {
        return Err(ShapeError::geometry(format!(
            "rotate_extrude needs the shape on the X >= 0 side of the axis, \
             but it reaches x = {}",
            fmt_num(min_x)
        )));
    }
    if !(max_r > 0.0) {
        return Err(ShapeError::geometry("rotate_extrude: the shape has no width"));
    }
    // Snap near-axis points onto the axis.
    let mut snapped = false;
    let mut contours: Vec<Vec<P2>> = shape.contours().to_vec();
    for q in contours.iter_mut().flatten() {
        if q[0] != 0.0 && q[0].abs() <= snap {
            q[0] = 0.0;
            snapped = true;
        }
    }
    let owned;
    let shape = if snapped {
        owned = Shape2D::new(contours).map_err(|e| {
            ShapeError::geometry(format!("rotate_extrude: the shape degenerates at the axis ({})", e.message))
        })?;
        &owned
    } else {
        shape
    };
    if p.angle.abs() >= 360.0 {
        let steps = tess.segments(max_r);
        return revolve(shape.contours(), steps, Sweep::Full, None, src);
    }
    let (start, sweep) = if p.angle < 0.0 { (p.start + p.angle, -p.angle) } else { (p.start, p.angle) };
    let steps = tess.arc_segments(max_r, sweep);
    let cap = triangulate(shape)?;
    revolve(shape.contours(), steps, Sweep::Partial { start_deg: start, sweep_deg: sweep }, Some(&cap), src)
}

/// Sphere of radius `r` centred on the origin, with true pole vertices.
pub fn sphere(r: f64, tess: &Tess, src: SourceId) -> Result<Mesh> {
    positive("sphere radius", r)?;
    let t = tess.halved();
    let n = t.segments(r);
    let m = (n.div_ceil(2)).max(2) as u64; // segments pole to pole
    let mut profile: Vec<P2> = Vec::with_capacity(m as usize + 1);
    profile.push([0.0, -r]);
    for k in 1..m {
        // angle from -90 to +90 degrees
        let (c, s) = sincos_frac(k, 2 * m); // 0..180
        profile.push([r * s, -r * c + 0.0]);
    }
    profile.push([0.0, r]);
    revolve(&[profile], n, Sweep::Full, None, src)
}

/// `torus`: a ring whose centre line has radius `major_r` and whose tube has
/// radius `minor_r`. Lies flat on the XY plane, centred on the origin.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TorusParams {
    pub major_r: f64,
    pub minor_r: f64,
}

pub fn torus(p: &TorusParams, tess: &Tess, src: SourceId) -> Result<Mesh> {
    positive("torus ring radius", p.major_r)?;
    positive("torus tube radius", p.minor_r)?;
    if p.minor_r > p.major_r {
        return Err(ShapeError::param(format!(
            "torus tube radius {} is larger than its ring radius {}; the tube would cross itself",
            fmt_num(p.minor_r),
            fmt_num(p.major_r)
        )));
    }
    let t = tess.halved();
    let n = t.segments(p.major_r + p.minor_r);
    let m = t.segments(p.minor_r) as u64;
    let profile: Vec<P2> = (0..m)
        .map(|k| {
            let (c, s) = sincos_frac(k, m);
            [p.major_r + p.minor_r * c + 0.0, p.minor_r * s + 0.0]
        })
        .collect();
    revolve(&[profile], n, Sweep::Full, None, src)
}

/// Where a cylinder-like solid sits.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Span {
    /// Along +Z from the origin, or centred on it.
    Z { h: f64, center: bool },
    /// From one point to another.
    Between { from: V3, to: V3 },
}

impl Span {
    fn length(&self, what: &str) -> Result<f64> {
        match *self {
            Span::Z { h, .. } => {
                finite(&format!("{what} h"), h)?;
                if h <= 0.0 {
                    return Err(ShapeError::param(format!(
                        "{what} h must be greater than 0, got {}",
                        fmt_num(h)
                    )));
                }
                Ok(h)
            }
            Span::Between { from, to } => {
                for v in from.iter().chain(to.iter()) {
                    finite(&format!("{what} end point"), *v)?;
                }
                let len = norm(sub(to, from));
                if !(len > 0.0) {
                    return Err(ShapeError::param(format!(
                        "{what} from= and to= are the same point, so it has no length"
                    )));
                }
                Ok(len)
            }
        }
    }

    /// Moves a mesh built along +Z from z = 0 to its place.
    fn place(&self, mesh: &mut Mesh, len: f64) -> Result<()> {
        match *self {
            Span::Z { center, .. } => {
                if center {
                    for v in &mut mesh.verts {
                        v[2] -= len / 2.0;
                    }
                }
                Ok(())
            }
            Span::Between { from, to } => {
                let f = Frame::looking(from, sub(to, from))?;
                transform_in_place(mesh, &f.to_affine())
            }
        }
    }
}

/// `cylinder(h, d, r=, chamfer=)`, cones (`d1`, `d2`) and
/// `cylinder(from=, to=, d=)`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CylinderParams {
    /// Radius at the start (bottom).
    pub r1: f64,
    /// Radius at the end (top). 0 makes a cone tip.
    pub r2: f64,
    /// Rim rounding radius `[bottom, top]`.
    pub round: [f64; 2],
    /// Rim chamfer `[bottom, top]`: the length cut from both the cap and the
    /// side at the rim.
    pub chamfer: [f64; 2],
    pub span: Span,
}

impl CylinderParams {
    pub fn new(h: f64, r: f64) -> Self {
        CylinderParams { r1: r, r2: r, round: [0.0; 2], chamfer: [0.0; 2], span: Span::Z { h, center: false } }
    }
    pub fn cone(h: f64, r1: f64, r2: f64) -> Self {
        CylinderParams { r1, r2, ..CylinderParams::new(h, r1) }
    }
    pub fn between(from: V3, to: V3, r: f64) -> Self {
        CylinderParams { span: Span::Between { from, to }, ..CylinderParams::new(1.0, r) }
    }
    pub fn round(mut self, r: f64) -> Self {
        self.round = [r; 2];
        self
    }
    pub fn chamfer(mut self, c: f64) -> Self {
        self.chamfer = [c; 2];
        self
    }
    pub fn center(mut self, center: bool) -> Self {
        if let Span::Z { h, .. } = self.span {
            self.span = Span::Z { h, center };
        }
        self
    }
}

/// Cylinder or cone. A rim treatment on an end with radius 0 (a cone tip)
/// is ignored, because there is no rim.
pub fn cylinder(p: &CylinderParams, tess: &Tess, src: SourceId) -> Result<Mesh> {
    let h = p.span.length("cylinder")?;
    finite("cylinder radius", p.r1)?;
    finite("cylinder radius", p.r2)?;
    if p.r1 < 0.0 || p.r2 < 0.0 {
        return Err(ShapeError::param(format!(
            "cylinder diameters must not be negative, got {} and {}",
            fmt_num(2.0 * p.r1),
            fmt_num(2.0 * p.r2)
        )));
    }
    if p.r1 == 0.0 && p.r2 == 0.0 {
        return Err(ShapeError::param("cylinder needs a diameter greater than 0 on at least one end"));
    }
    let mut pts: Vec<P2> = vec![[0.0, 0.0]];
    let mut corners = vec![Corner::Sharp];
    let mut rounded = false;
    let ends = [(p.r1, 0.0, 0usize, "cylinder bottom rim"), (p.r2, h, 1usize, "cylinder top rim")];
    for (r, z, i, what) in ends {
        let c = Corner::from_values(p.round[i], p.chamfer[i], what)?;
        if r > 0.0 {
            pts.push([r, z]);
            rounded |= matches!(c, Corner::Round(_));
            corners.push(c);
        }
    }
    pts.push([0.0, h]);
    corners.push(Corner::Sharp);
    let max_r = p.r1.max(p.r2);
    let t = if rounded { tess.halved() } else { *tess };
    let profile = if corners.iter().any(|c| *c != Corner::Sharp) {
        let raw = treat_corners(&pts, &corners, &t).map_err(|e| {
            if e.message.starts_with("corner treatment does not fit") {
                ShapeError::param(format!(
                    "cylinder rim r/chamfer does not fit: each must be at most the cap radius, \
                     and bottom plus top must fit along the side ({})",
                    e.message
                ))
            } else {
                e
            }
        })?;
        snap_to_axis(raw, max_r)
    } else {
        pts
    };
    if profile.len() < 3 {
        return Err(ShapeError::param("cylinder rim treatment leaves no solid"));
    }
    let mut mesh = revolve(&[profile], t.segments(max_r), Sweep::Full, None, src)?;
    p.span.place(&mut mesh, h)?;
    Ok(mesh)
}

/// Moves points within rounding noise of the axis onto it and drops the
/// duplicates that creates.
fn snap_to_axis(pts: Vec<P2>, max_r: f64) -> Vec<P2> {
    let eps = max_r * 1e-9;
    let mut out: Vec<P2> = Vec::with_capacity(pts.len());
    for mut q in pts {
        if q[0].abs() <= eps {
            q[0] = 0.0;
        }
        if let Some(l) = out.last() {
            if l[0] == 0.0 && q[0] == 0.0 && (l[1] - q[1]).abs() <= eps {
                continue;
            }
        }
        out.push(q);
    }
    while out.len() > 1 {
        let (f, l) = (out[0], out[out.len() - 1]);
        if f[0] == 0.0 && l[0] == 0.0 && (l[1] - f[1]).abs() <= eps {
            out.pop();
        } else {
            break;
        }
    }
    out
}

/// `tube(h, d, wall)`: a hollow cylinder with outer radius `r`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TubeParams {
    pub r: f64,
    pub wall: f64,
    pub span: Span,
}

pub fn tube(p: &TubeParams, tess: &Tess, src: SourceId) -> Result<Mesh> {
    let h = p.span.length("tube")?;
    positive("tube d", p.r)?;
    positive("tube wall", p.wall)?;
    if p.wall >= p.r {
        return Err(ShapeError::param(format!(
            "tube wall {} must be less than its radius {} (d/2); use cylinder for a solid bar",
            fmt_num(p.wall),
            fmt_num(p.r)
        )));
    }
    let ri = p.r - p.wall;
    let profile = vec![[ri, 0.0], [p.r, 0.0], [p.r, h], [ri, h]];
    let mut mesh = revolve(&[profile], tess.segments(p.r), Sweep::Full, None, src)?;
    p.span.place(&mut mesh, h)?;
    Ok(mesh)
}

/// `capsule(from, to, d)`: a cylinder of radius `r` with hemispherical ends
/// centred on `from` and `to`. Equal points give a sphere.
pub fn capsule(from: V3, to: V3, r: f64, tess: &Tess, src: SourceId) -> Result<Mesh> {
    positive("capsule d", r)?;
    for v in from.iter().chain(to.iter()) {
        finite("capsule end point", *v)?;
    }
    let len = norm(sub(to, from));
    if !len.is_finite() {
        return Err(ShapeError::param("capsule end points are too far apart"));
    }
    let t = tess.halved();
    let n = t.segments(r);
    let q = n.div_ceil(4).max(1) as u64; // segments per quarter circle
    let mut profile: Vec<P2> = Vec::with_capacity(2 * q as usize + 2);
    profile.push([0.0, -r]);
    for k in 1..=q {
        let (c, s) = sincos_frac(k, 4 * q); // 0..90 degrees
        profile.push([r * s, -r * c + 0.0]);
    }
    let first_top = if len > 0.0 { 0 } else { 1 };
    for k in first_top..q {
        let (c, s) = sincos_frac(k, 4 * q);
        profile.push([r * c, len + r * s]);
    }
    profile.push([0.0, len + r]);
    let mut mesh = revolve(&[profile], n, Sweep::Full, None, src)?;
    if len > 0.0 {
        Span::Between { from, to }.place(&mut mesh, len)?;
    } else {
        for v in &mut mesh.verts {
            *v = [v[0] + from[0], v[1] + from[1], v[2] + from[2]];
        }
    }
    Ok(mesh)
}
