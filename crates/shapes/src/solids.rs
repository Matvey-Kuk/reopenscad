//! Solids that are not revolutions: cube, wedge, polyhedron and the
//! half-space used for cutting.

use crate::error::{finite, non_negative, positive, Result, ShapeError};
use crate::predicates::P2;
use crate::shape2d::{fmt_num, Shape2D};
use crate::tess::{sincos_frac, Tess};
use crate::transform::{cross, dot, norm, sub, transform_in_place, Frame, V3};
use crate::triangulate::triangulate;
use reopenscad_geom::mesh::SourceId;
use reopenscad_geom::Mesh;
use std::collections::HashMap;

/// Collects vertices by exact position, so coincident points share an index,
/// and drops triangles that collapse.
struct Welder {
    verts: Vec<V3>,
    tris: Vec<[u32; 3]>,
    map: HashMap<[u64; 3], u32>,
}

impl Welder {
    fn with_capacity(n: usize) -> Welder {
        Welder { verts: Vec::with_capacity(n), tris: Vec::with_capacity(2 * n), map: HashMap::with_capacity(n) }
    }
    fn vert(&mut self, p: V3) -> u32 {
        let p = [p[0] + 0.0, p[1] + 0.0, p[2] + 0.0];
        let key = [p[0].to_bits(), p[1].to_bits(), p[2].to_bits()];
        let next = self.verts.len() as u32;
        let id = *self.map.entry(key).or_insert(next);
        if id == next {
            self.verts.push(p);
        }
        id
    }
    fn tri(&mut self, a: u32, b: u32, c: u32) {
        if a != b && b != c && a != c {
            self.tris.push([a, b, c]);
        }
    }
    fn quad(&mut self, a: u32, b: u32, c: u32, d: u32) {
        self.tri(a, b, c);
        self.tri(a, c, d);
    }
    fn finish(self, src: SourceId) -> Mesh {
        let src = vec![src; self.tris.len()];
        Mesh { verts: self.verts, tris: self.tris, src }
    }
}

/// `cube(size, r=, chamfer=)`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CubeParams {
    pub size: V3,
    /// Radius that rounds all twelve edges (and so the eight corners).
    pub round: f64,
    /// Chamfer of all twelve edges: the length cut from each face.
    pub chamfer: f64,
    pub center: bool,
}

impl CubeParams {
    pub fn new(size: V3) -> Self {
        CubeParams { size, round: 0.0, chamfer: 0.0, center: false }
    }
    pub fn round(mut self, r: f64) -> Self {
        self.round = r;
        self
    }
    pub fn chamfer(mut self, c: f64) -> Self {
        self.chamfer = c;
        self
    }
    pub fn center(mut self, center: bool) -> Self {
        self.center = center;
        self
    }
}

pub fn cube(p: &CubeParams, tess: &Tess, src: SourceId) -> Result<Mesh> {
    for (v, axis) in p.size.iter().zip(["x", "y", "z"]) {
        positive(&format!("cube size {axis}"), *v)?;
    }
    non_negative("cube r", p.round)?;
    non_negative("cube chamfer", p.chamfer)?;
    if p.round > 0.0 && p.chamfer > 0.0 {
        return Err(ShapeError::param(format!(
            "cube has both r={} and chamfer={}; give only one",
            fmt_num(p.round),
            fmt_num(p.chamfer)
        )));
    }
    let h = [p.size[0] / 2.0, p.size[1] / 2.0, p.size[2] / 2.0];
    let shift = if p.center { [0.0; 3] } else { h };
    let e = p.round.max(p.chamfer);
    if e == 0.0 {
        let mut verts = Vec::with_capacity(8);
        for i in 0..8u32 {
            let s = |bit: u32, a: usize| if i >> bit & 1 == 1 { h[a] + shift[a] } else { -h[a] + shift[a] };
            verts.push([s(0, 0), s(1, 1), s(2, 2)]);
        }
        // bit 0 = +x, bit 1 = +y, bit 2 = +z
        let tris = vec![
            [0, 2, 3], [0, 3, 1], // z-
            [4, 5, 7], [4, 7, 6], // z+
            [0, 1, 5], [0, 5, 4], // y-
            [2, 6, 7], [2, 7, 3], // y+
            [0, 4, 6], [0, 6, 2], // x-
            [1, 3, 7], [1, 7, 5], // x+
        ];
        return Ok(Mesh { verts, src: vec![src; tris.len()], tris });
    }
    let min_h = h[0].min(h[1]).min(h[2]);
    if e > min_h * (1.0 + 1e-9) {
        let what = if p.round > 0.0 { "r" } else { "chamfer" };
        return Err(ShapeError::param(format!(
            "cube {what}={} is more than half its smallest side ({}); the largest that fits is {}",
            fmt_num(e),
            fmt_num(2.0 * min_h),
            fmt_num(min_h)
        )));
    }
    let e = e.min(min_h);
    let mut inner = [h[0] - e, h[1] - e, h[2] - e];
    for a in 0..3 {
        if inner[a] <= h[a] * 1e-12 {
            inner[a] = 0.0;
        }
    }
    // Segments per quarter turn. A chamfer is the same construction with a
    // single segment.
    let q = if p.round > 0.0 { tess.halved().arc_segments(e, 90.0).max(1) as usize } else { 1 };
    let quarter: Vec<(f64, f64)> = (0..=q as u64).map(|m| sincos_frac(m, 4 * q as u64)).collect();
    let rows = 2 * q + 2;
    let cols = 4 * (q + 1);
    if rows.saturating_mul(cols) > (u32::MAX / 4) as usize {
        return Err(crate::revolve::too_many());
    }
    let mut w = Welder::with_capacity(rows * cols);
    let coord = |u: f64, sign: f64, a: usize| -> f64 {
        if u == 1.0 {
            h[a] + shift[a]
        } else if u == -1.0 {
            -h[a] + shift[a]
        } else {
            sign * inner[a] + e * u + shift[a]
        }
    };
    let mut ids: Vec<u32> = Vec::with_capacity(rows * cols);
    for i in 0..rows {
        // polar angle index 0..=2q, with the equator (q) appearing twice
        let (pi, sz) = if i <= q { (i, 1.0) } else { (i - 1, -1.0) };
        let (cphi, sphi) = if pi <= q {
            quarter[pi]
        } else {
            let (c, s) = quarter[2 * q - pi];
            (-c, s)
        };
        for j in 0..cols {
            let (k, m) = (j / (q + 1), j % (q + 1));
            let (c, s) = quarter[m];
            let ((ct, st), sx, sy) = match k {
                0 => ((c, s), 1.0, 1.0),
                1 => ((-s, c), -1.0, 1.0),
                2 => ((-c, -s), -1.0, -1.0),
                _ => ((s, -c), 1.0, -1.0),
            };
            let v = [coord(sphi * ct, sx, 0), coord(sphi * st, sy, 1), coord(cphi, sz, 2)];
            ids.push(w.vert(v));
        }
    }
    let at = |i: usize, j: usize| ids[i * cols + j % cols];
    // top and bottom faces
    w.quad(at(0, 0), at(0, q + 1), at(0, 2 * (q + 1)), at(0, 3 * (q + 1)));
    let b = rows - 1;
    w.quad(at(b, 0), at(b, 3 * (q + 1)), at(b, 2 * (q + 1)), at(b, q + 1));
    for i in 0..rows - 1 {
        for j in 0..cols {
            w.quad(at(i, j), at(i + 1, j), at(i + 1, j + 1), at(i, j + 1));
        }
    }
    Ok(w.finish(src))
}

/// `wedge(size)`: a ramp. The right-angled triangle `[0,0]`, `[size.x, 0]`,
/// `[0, size.z]` in the XZ plane, extruded along Y by `size.y`. It is full
/// height at x = 0 and falls to nothing at x = size.x.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WedgeParams {
    pub size: V3,
    pub center: bool,
}

pub fn wedge(p: &WedgeParams, src: SourceId) -> Result<Mesh> {
    for (v, axis) in p.size.iter().zip(["x", "y", "z"]) {
        positive(&format!("wedge size {axis}"), *v)?;
    }
    let [x, y, z] = p.size;
    let o = if p.center { [-x / 2.0, -y / 2.0, -z / 2.0] } else { [0.0; 3] };
    let raw = [[0.0, 0.0, 0.0], [x, 0.0, 0.0], [0.0, 0.0, z], [0.0, y, 0.0], [x, y, 0.0], [0.0, y, z]];
    let verts = raw.iter().map(|v| [v[0] + o[0], v[1] + o[1], v[2] + o[2]]).collect();
    let tris = vec![
        [0, 1, 2],
        [3, 5, 4],
        [0, 3, 4],
        [0, 4, 1],
        [0, 2, 5],
        [0, 5, 3],
        [1, 4, 5],
        [1, 5, 2],
    ];
    Ok(Mesh { verts, src: vec![src; tris.len()], tris })
}

fn fmt_v(p: V3) -> String {
    format!("[{}, {}, {}]", fmt_num(p[0]), fmt_num(p[1]), fmt_num(p[2]))
}

/// `polyhedron(points, faces)`.
///
/// Faces may have any number of corners and may be listed clockwise or
/// counter-clockwise, as long as all agree; the solid is turned outward by
/// its volume. Points at identical positions are merged and unused points
/// dropped. The result must be closed: every edge must be used by exactly
/// two faces, once in each direction. Otherwise this fails and names the
/// open edges.
pub fn polyhedron(points: &[V3], faces: &[Vec<u32>], src: SourceId) -> Result<Mesh> {
    if faces.is_empty() {
        return Err(ShapeError::param("polyhedron has no faces"));
    }
    for (i, p) in points.iter().enumerate() {
        if !(p[0].is_finite() && p[1].is_finite() && p[2].is_finite()) {
            return Err(ShapeError::param(format!("polyhedron point {i} is not a finite number")));
        }
    }
    // Merge identical positions.
    let mut canon: Vec<u32> = Vec::with_capacity(points.len());
    {
        let mut map: HashMap<[u64; 3], u32> = HashMap::with_capacity(points.len());
        for (i, p) in points.iter().enumerate() {
            let key = [(p[0] + 0.0).to_bits(), (p[1] + 0.0).to_bits(), (p[2] + 0.0).to_bits()];
            canon.push(*map.entry(key).or_insert(i as u32));
        }
    }
    let mut tris: Vec<[u32; 3]> = Vec::with_capacity(faces.len() * 2);
    let mut ring: Vec<u32> = Vec::new();
    for (fi, face) in faces.iter().enumerate() {
        ring.clear();
        for &i in face {
            let c = *canon.get(i as usize).ok_or_else(|| {
                ShapeError::param(format!(
                    "polyhedron face {fi} uses point {i}, but there are only {} points",
                    points.len()
                ))
            })?;
            if ring.last() != Some(&c) {
                ring.push(c);
            }
        }
        while ring.len() > 1 && ring.first() == ring.last() {
            ring.pop();
        }
        if ring.len() < 3 {
            return Err(ShapeError::geometry(format!(
                "polyhedron face {fi} has fewer than 3 distinct points"
            )));
        }
        let pos = |i: u32| points[i as usize];
        if ring.len() == 3 {
            let n = cross(sub(pos(ring[1]), pos(ring[0])), sub(pos(ring[2]), pos(ring[0])));
            if n == [0.0; 3] {
                return Err(ShapeError::geometry(format!(
                    "polyhedron face {fi} has no area: its points lie on one line"
                )));
            }
            tris.push([ring[0], ring[1], ring[2]]);
            continue;
        }
        // Newell normal, then project on the best axis plane.
        let mut nrm = [0.0f64; 3];
        let o = pos(ring[0]);
        for k in 0..ring.len() {
            let a = sub(pos(ring[k]), o);
            let b = sub(pos(ring[(k + 1) % ring.len()]), o);
            let c = cross(a, b);
            nrm = [nrm[0] + c[0], nrm[1] + c[1], nrm[2] + c[2]];
        }
        let ax = if nrm[0].abs() >= nrm[1].abs() && nrm[0].abs() >= nrm[2].abs() {
            0
        } else if nrm[1].abs() >= nrm[2].abs() {
            1
        } else {
            2
        };
        if nrm[ax] == 0.0 {
            return Err(ShapeError::geometry(format!("polyhedron face {fi} has no area")));
        }
        let (mut u, mut v) = ((ax + 1) % 3, (ax + 2) % 3);
        if nrm[ax] < 0.0 {
            std::mem::swap(&mut u, &mut v);
        }
        let flat: Vec<P2> = ring.iter().map(|&i| [pos(i)[u], pos(i)[v]]).collect();
        let bad = |why: &str| {
            ShapeError::geometry(format!(
                "polyhedron face {fi} cannot be triangulated ({why}); \
                 split it into flat faces that do not cross themselves"
            ))
        };
        let shape = Shape2D::new(vec![flat.clone()]).map_err(|e| bad(&e.message))?;
        if shape.contours()[0] != flat {
            return Err(bad("it is not flat enough or it is folded"));
        }
        for t in triangulate(&shape).map_err(|e| bad(&e.message))? {
            let tri = [ring[t[0] as usize], ring[t[1] as usize], ring[t[2] as usize]];
            let n = cross(sub(pos(tri[1]), pos(tri[0])), sub(pos(tri[2]), pos(tri[0])));
            if n == [0.0; 3] {
                return Err(bad("it has points on one line that leave a triangle without area"));
            }
            tris.push(tri);
        }
    }
    // Closedness: every directed edge once, with its opposite once.
    let mut edges: HashMap<(u32, u32), u32> = HashMap::with_capacity(tris.len() * 3);
    for t in &tris {
        for k in 0..3 {
            *edges.entry((t[k], t[(k + 1) % 3])).or_insert(0) += 1;
        }
    }
    let mut open: Vec<(u32, u32)> = Vec::new();
    let mut doubled: Vec<(u32, u32)> = Vec::new();
    for (&(a, b), &count) in &edges {
        if count > 1 {
            doubled.push((a, b));
        } else if !edges.contains_key(&(b, a)) {
            open.push((a, b));
        }
    }
    if !open.is_empty() || !doubled.is_empty() {
        open.sort_unstable();
        doubled.sort_unstable();
        let list = |v: &[(u32, u32)]| -> String {
            let mut s = v
                .iter()
                .take(6)
                .map(|&(a, b)| {
                    format!("{a}-{b} ({} to {})", fmt_v(points[a as usize]), fmt_v(points[b as usize]))
                })
                .collect::<Vec<_>>()
                .join(", ");
            if v.len() > 6 {
                s.push_str(&format!(", and {} more", v.len() - 6));
            }
            s
        };
        let mut msg = String::from("polyhedron is not closed.");
        if !open.is_empty() {
            msg.push_str(&format!(
                " {} open edge{} (used by one face only), between points {}.",
                open.len(),
                if open.len() == 1 { "" } else { "s" },
                list(&open)
            ));
        }
        if !doubled.is_empty() {
            msg.push_str(&format!(
                " {} edge{} used twice in the same direction (faces wound inconsistently, \
                 or more than two faces on one edge), between points {}.",
                doubled.len(),
                if doubled.len() == 1 { "" } else { "s" },
                list(&doubled)
            ));
        }
        return Err(ShapeError::open_edges(msg));
    }
    // Compact the vertices that are in use.
    let mut remap: Vec<u32> = vec![u32::MAX; points.len()];
    let mut verts: Vec<V3> = Vec::new();
    for t in &mut tris {
        for i in t.iter_mut() {
            if remap[*i as usize] == u32::MAX {
                remap[*i as usize] = verts.len() as u32;
                let p = points[*i as usize];
                verts.push([p[0] + 0.0, p[1] + 0.0, p[2] + 0.0]);
            }
            *i = remap[*i as usize];
        }
    }
    // Orientation from the signed volume.
    let o = verts[0];
    let mut vol6 = 0.0;
    for t in &tris {
        let (a, b, c) = (sub(verts[t[0] as usize], o), sub(verts[t[1] as usize], o), sub(verts[t[2] as usize], o));
        vol6 += dot(a, cross(b, c));
    }
    if vol6 == 0.0 || !vol6.is_finite() {
        return Err(ShapeError::geometry("polyhedron encloses no volume"));
    }
    if vol6 < 0.0 {
        for t in &mut tris {
            t.swap(1, 2);
        }
    }
    Ok(Mesh { verts, src: vec![src; tris.len()], tris })
}

/// `half(frame)`: everything below the XY plane of a frame (its -Z side).
///
/// A half-space is not a solid and has no mesh of its own, so this is a
/// separate type: it cannot be passed where a `Mesh` is expected, exported
/// or unioned by accident. It is only legal as a cutting operand: the tool
/// of a `difference` or a member of an `intersection`. For that, ask for a
/// box that is large enough for the solid being cut with [`cutting_box`].
///
/// [`cutting_box`]: HalfSpace::cutting_box
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HalfSpace {
    pub frame: Frame,
    pub src: SourceId,
}

pub fn half(frame: Frame, src: SourceId) -> Result<HalfSpace> {
    for v in frame.origin.iter().chain(frame.axes.iter().flatten()) {
        finite("half frame value", *v)?;
    }
    let z = frame.axes[2];
    if (norm(z) - 1.0).abs() > 1e-9 {
        return Err(ShapeError::param("half: the frame's Z direction is not a unit vector"));
    }
    Ok(HalfSpace { frame, src })
}

impl HalfSpace {
    /// Always true: marks this value as legal only for cutting and
    /// intersecting.
    pub const CUT_ONLY: bool = true;

    /// A point on the plane and the unit normal pointing out of the
    /// half-space (the frame's +Z).
    pub fn plane(&self) -> (V3, V3) {
        (self.frame.origin, self.frame.axes[2])
    }

    /// Signed height of a point above the plane; the half-space is where
    /// this is <= 0.
    pub fn height(&self, p: V3) -> f64 {
        dot(sub(p, self.frame.origin), self.frame.axes[2])
    }

    pub fn contains(&self, p: V3) -> bool {
        self.height(p) <= 0.0
    }

    /// A closed box standing in for the half-space when cutting a solid
    /// with the given bounding box `[min, max]`. Its top face lies in the
    /// plane; the other faces are well outside the bounds. The box edge is a
    /// power of two, so its corners are exact in frame coordinates.
    pub fn cutting_box(&self, bounds: [V3; 2]) -> Result<Mesh> {
        let mut reach: f64 = 0.0;
        for i in 0..8 {
            let c = [bounds[i & 1][0], bounds[i >> 1 & 1][1], bounds[i >> 2 & 1][2]];
            for v in c {
                finite("half: bounds value", v)?;
            }
            reach = reach.max(norm(sub(c, self.frame.origin)));
        }
        let want = 2.0 * reach + 1.0;
        if !want.is_finite() {
            return Err(ShapeError::param("half: bounds are too large"));
        }
        let l = 2f64.powi(want.log2().ceil() as i32);
        let mut m = cube(&CubeParams::new([2.0 * l, 2.0 * l, l]), &Tess::default(), self.src)?;
        for v in &mut m.verts {
            *v = [v[0] - l, v[1] - l, v[2] - l];
        }
        transform_in_place(&mut m, &self.frame.to_affine())?;
        Ok(m)
    }
}
