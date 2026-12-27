//! Assembling a closed mesh from rings of points.
//!
//! Vertices are identified by position, so rings may repeat a point (a
//! sharp corner that fans out into a rounded one) and two skins that end
//! in the same rim join without bookkeeping. Triangles that collapse are
//! left out.

use crate::bool2d::FxMap;
use crate::error::{Result, ShapeError};
use crate::predicates::P2;
use crate::shape2d::Shape2D;
use crate::transform::V3;
use crate::triangulate::triangulate;
use reopenscad_geom::mesh::SourceId;
use reopenscad_geom::Mesh;

#[derive(Default)]
pub(crate) struct Skin {
    verts: Vec<V3>,
    ids: FxMap<[u64; 3], u32>,
    tris: Vec<[u32; 3]>,
}

impl Skin {
    pub fn vertex(&mut self, p: V3) -> u32 {
        let key = [(p[0] + 0.0).to_bits(), (p[1] + 0.0).to_bits(), (p[2] + 0.0).to_bits()];
        let next = self.verts.len() as u32;
        let id = *self.ids.entry(key).or_insert(next);
        if id == next {
            self.verts.push([p[0] + 0.0, p[1] + 0.0, p[2] + 0.0]);
        }
        id
    }

    pub fn tri(&mut self, a: V3, b: V3, c: V3, flip: bool) {
        let (a, b, c) = (self.vertex(a), self.vertex(b), self.vertex(c));
        if a == b || b == c || a == c {
            return;
        }
        self.tris.push(if flip { [a, c, b] } else { [a, b, c] });
    }

    /// The strip between two matched rings (closed loops of equal length).
    /// With `flip = false` the outside is to the right of the ring's
    /// direction seen from `to` looking back at `from`: a counter-clockwise
    /// ring moving up gives an outward wall.
    pub fn strip(&mut self, from: &[V3], to: &[V3], flip: bool) {
        let n = from.len();
        for i in 0..n {
            let j = (i + 1) % n;
            let (a, b, c, d) = (from[i], from[j], to[j], to[i]);
            // split along the shorter diagonal
            let d2 = |p: V3, q: V3| (p[0] - q[0]).powi(2) + (p[1] - q[1]).powi(2) + (p[2] - q[2]).powi(2);
            if d2(a, c) <= d2(b, d) {
                self.tri(a, b, c, flip);
                self.tri(a, c, d, flip);
            } else {
                self.tri(a, b, d, flip);
                self.tri(b, c, d, flip);
            }
        }
    }

    /// A flat (or nearly flat) face over rings: `flat` are the rings in the
    /// plane of the face (outer rings counter-clockwise, holes clockwise),
    /// `rings` the same points in space. `flip = false` faces the way a
    /// counter-clockwise ring turns (right-hand rule).
    pub fn cap(&mut self, flat: &[Vec<P2>], rings: &[Vec<V3>], flip: bool, what: &str) -> Result<()> {
        // repeated points are one point
        let mut flat2: Vec<Vec<P2>> = Vec::with_capacity(flat.len());
        let mut pts: Vec<V3> = Vec::new();
        for (f, r) in flat.iter().zip(rings) {
            let mut c: Vec<P2> = Vec::with_capacity(f.len());
            let start = pts.len();
            for (p, q) in f.iter().zip(r) {
                let p = [p[0] + 0.0, p[1] + 0.0];
                if c.last() != Some(&p) {
                    c.push(p);
                    pts.push(*q);
                }
            }
            while c.len() > 1 && c[0] == c[c.len() - 1] {
                c.pop();
                pts.pop();
            }
            if c.len() < 3 {
                pts.truncate(start);
                return Err(ShapeError::geometry(format!("{what} has an outline with fewer than 3 different points")));
            }
            flat2.push(c);
        }
        // Points along a straight edge would give the triangulator slivers
        // to make: triangulate without them, then cut them back in.
        let mut keep: Vec<Vec<P2>> = Vec::with_capacity(flat2.len());
        let mut keep_id: Vec<u32> = Vec::new();
        // for a kept point: the left-out points that follow it
        let mut after: Vec<Vec<u32>> = Vec::new();
        let mut base = 0u32;
        for c in &flat2 {
            let n = c.len();
            let straight = |i: usize| -> bool {
                let (a, p, b) = (c[(i + n - 1) % n], c[i], c[(i + 1) % n]);
                let (u, v) = ([p[0] - a[0], p[1] - a[1]], [b[0] - p[0], b[1] - p[1]]);
                let cross = u[0] * v[1] - u[1] * v[0];
                cross.abs() <= 1e-9 * u[0].hypot(u[1]) * v[0].hypot(v[1]) && u[0] * v[0] + u[1] * v[1] > 0.0
            };
            let kept: Vec<usize> = (0..n).filter(|i| !straight(*i)).collect();
            if kept.len() < 3 {
                return Err(ShapeError::geometry(format!("{what} has an outline without area")));
            }
            let mut k2 = Vec::with_capacity(kept.len());
            for (j, &i) in kept.iter().enumerate() {
                k2.push(c[i]);
                keep_id.push(base + i as u32);
                let next = kept[(j + 1) % kept.len()];
                let gap = (next + n - i - 1) % n;
                after.push((1..=gap).map(|g| base + ((i + g) % n) as u32).collect());
            }
            keep.push(k2);
            base += n as u32;
        }
        let shape = Shape2D::new(keep.clone()).map_err(|e| ShapeError::geometry(format!("{what} is not a valid outline: {}", e.message)))?;
        // `new` keeps contours that are already oriented as they are
        if shape.contours() != keep.as_slice() {
            return Err(ShapeError::geometry(format!("{what} is not a valid outline: an outline lies outside its outer one or inside out")));
        }
        // start of each kept contour, to know which point follows which
        let mut starts: Vec<(u32, u32)> = Vec::new();
        let mut s0 = 0u32;
        for c in &keep {
            starts.push((s0, c.len() as u32));
            s0 += c.len() as u32;
        }
        let follows = |a: u32, b: u32| -> bool {
            starts.iter().any(|(s, n)| a >= *s && a < s + n && b == s + (a - s + 1) % n)
        };
        // a triangle of kept points with the left-out points on each side (in order along the side)
        fn cut(skin: &mut Skin, pts: &[V3], t: [u32; 3], on: [&[u32]; 3], flip: bool) {
            match (0..3).find(|k| !on[*k].is_empty()) {
                None => skin.tri(pts[t[0] as usize], pts[t[1] as usize], pts[t[2] as usize], flip),
                Some(k) => {
                    // split the side k (from t[k] to t[k + 1]) at its middle point
                    let (a, b, c) = (t[k], t[(k + 1) % 3], t[(k + 2) % 3]);
                    let (ab, bc, ca) = (on[k], on[(k + 1) % 3], on[(k + 2) % 3]);
                    let mid = ab.len() / 2;
                    let m = ab[mid];
                    cut(skin, pts, [a, m, c], [&ab[..mid], &[], ca], flip);
                    cut(skin, pts, [m, b, c], [&ab[mid + 1..], bc, &[]], flip);
                }
            }
        }
        for t in triangulate(&shape)? {
            let ids = [keep_id[t[0] as usize], keep_id[t[1] as usize], keep_id[t[2] as usize]];
            let mut on: [&[u32]; 3] = [&[], &[], &[]];
            for k in 0..3 {
                if follows(t[k], t[(k + 1) % 3]) {
                    on[k] = &after[t[k] as usize];
                }
            }
            cut(self, &pts, ids, on, flip);
        }
        Ok(())
    }

    /// The finished mesh, turned outward, or an error when the rings did
    /// not close up into a solid.
    pub fn finish(self, src: SourceId, what: &str) -> Result<Mesh> {
        let n = self.tris.len();
        let mut mesh = Mesh { verts: self.verts, tris: self.tris, src: vec![src; n] };
        if n == 0 {
            return Err(ShapeError::geometry(format!("{what}: nothing to build")));
        }
        if mesh.volume() < 0.0 {
            for t in mesh.tris.iter_mut() {
                t.swap(1, 2);
            }
        }
        mesh.validate().map_err(|e| ShapeError::geometry(format!("{what} does not close into a solid ({e}); parts of it touch or collapse")))?;
        Ok(mesh)
    }
}
