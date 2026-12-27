//! The solid representation shared by every crate.
//!
//! A solid is an indexed triangle mesh. Neighbouring triangles share vertex
//! indices, so they cannot drift apart. Triangles wind counter-clockwise seen
//! from outside. Units are millimetres, Z up.
//!
//! Invariants checked by [`Mesh::validate`] (a "valid closed mesh"):
//! - `src.len() == tris.len()`, every index is in range, every coordinate of a
//!   referenced vertex is finite;
//! - no triangle is degenerate: its three corners are distinct and not
//!   collinear (decided exactly, not with a tolerance);
//! - every directed edge `u -> v` occurs exactly once and its twin `v -> u`
//!   occurs exactly once (closed, 2-manifold by index, consistently oriented);
//! - the signed volume is not clearly negative (the mesh is not inside-out).
//!
//! Two vertices may have identical coordinates. That is how solids that touch
//! themselves along an edge or at a point stay 2-manifold by index.

use std::fmt;

/// Identifies the source statement a triangle came from. 0 means unknown.
/// The language front-end owns the table that maps ids to file and line.
pub type SourceId = u32;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Mesh {
    pub verts: Vec<[f64; 3]>,
    pub tris: Vec<[u32; 3]>,
    /// One entry per triangle, same order as `tris`.
    pub src: Vec<SourceId>,
}

/// One edge that breaks the closed-surface rule.
#[derive(Clone, Debug, PartialEq)]
pub struct BadEdge {
    pub from: [f64; 3],
    pub to: [f64; 3],
    /// A triangle that uses the edge.
    pub tri: usize,
    pub src: SourceId,
    /// How many triangles use the edge in the direction `from -> to`.
    pub forward: u32,
    /// How many triangles use it in the direction `to -> from`.
    pub backward: u32,
}

/// Why a mesh is not a valid closed solid.
#[derive(Clone, Debug, PartialEq)]
pub enum MeshError {
    /// `src` and `tris` differ in length.
    SrcLength { tris: usize, src: usize },
    /// A triangle refers to a vertex that does not exist.
    IndexOutOfRange { tri: usize, index: u32, verts: usize },
    /// A referenced vertex has a coordinate that is not a number the kernel
    /// works with: NaN, infinite, or outside [`supported`].
    NonFinite { tri: usize, vert: usize, at: [f64; 3] },
    /// Triangles with zero area. `first` holds the first few, `total` counts all.
    Degenerate { first: Vec<(usize, SourceId, [[f64; 3]; 3])>, total: usize },
    /// Edges that are open (used by one triangle only), used by more than two
    /// triangles, or used twice in the same direction (inconsistent
    /// orientation). `edges` holds the first few, `total` counts all.
    OpenEdges { edges: Vec<BadEdge>, total: usize },
    /// Closed and consistent, but wound inside-out.
    InsideOut { volume: f64 },
}

impl fmt::Display for MeshError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fn p(v: &[f64; 3]) -> String {
            format!("[{}, {}, {}]", v[0], v[1], v[2])
        }
        match self {
            MeshError::SrcLength { tris, src } => {
                write!(f, "mesh has {tris} triangles but {src} source ids")
            }
            MeshError::IndexOutOfRange { tri, index, verts } => write!(
                f,
                "triangle {tri} refers to vertex {index}, but the mesh has {verts} vertices"
            ),
            MeshError::NonFinite { tri, vert, at } => {
                write!(
                    f,
                    "vertex {vert} of triangle {tri} has a coordinate that is not a finite number of supported size \
                     (zero, or between {:e} and {:e} in size): {}",
                    f64::MIN_POSITIVE,
                    MAX_COORD,
                    p(at)
                )
            }
            MeshError::Degenerate { first, total } => {
                write!(f, "{total} triangle(s) have zero area:")?;
                for (tri, src, c) in first {
                    write!(
                        f,
                        "\n  triangle {tri} (source {src}): {} {} {}",
                        p(&c[0]),
                        p(&c[1]),
                        p(&c[2])
                    )?;
                }
                if *total > first.len() {
                    write!(f, "\n  ... and {} more", total - first.len())?;
                }
                Ok(())
            }
            MeshError::OpenEdges { edges, total } => {
                write!(f, "mesh is not closed: {total} bad edge(s):")?;
                for e in edges {
                    let what = if e.forward + e.backward == 1 {
                        "open edge".to_string()
                    } else if e.forward == e.backward {
                        format!("edge shared by {} triangles", e.forward + e.backward)
                    } else {
                        format!(
                            "edge used {} time(s) one way and {} the other (inconsistent orientation or extra faces)",
                            e.forward, e.backward
                        )
                    };
                    write!(
                        f,
                        "\n  {what} from {} to {} (triangle {}, source {})",
                        p(&e.from),
                        p(&e.to),
                        e.tri,
                        e.src
                    )?;
                }
                if *total > edges.len() {
                    write!(f, "\n  ... and {} more", total - edges.len())?;
                }
                Ok(())
            }
            MeshError::InsideOut { volume } => {
                write!(f, "mesh is inside-out: its volume is {volume}")
            }
        }
    }
}

impl std::error::Error for MeshError {}

/// How many offending items an error lists in full.
const ERROR_LIST_CAP: usize = 8;

impl Mesh {
    /// An empty solid. It is valid.
    pub fn new() -> Mesh {
        Mesh::default()
    }

    pub fn is_empty(&self) -> bool {
        self.tris.is_empty()
    }

    /// Corner coordinates of triangle `t`.
    #[inline]
    pub fn tri(&self, t: usize) -> [[f64; 3]; 3] {
        let [a, b, c] = self.tris[t];
        [self.verts[a as usize], self.verts[b as usize], self.verts[c as usize]]
    }

    /// Checks that the mesh is a closed, consistently oriented solid with no
    /// degenerate triangles. See the module documentation for the exact rules.
    /// An empty mesh is valid.
    pub fn validate(&self) -> Result<(), MeshError> {
        if self.src.len() != self.tris.len() {
            return Err(MeshError::SrcLength { tris: self.tris.len(), src: self.src.len() });
        }
        let nv = self.verts.len();
        for (ti, t) in self.tris.iter().enumerate() {
            for &i in t {
                if i as usize >= nv {
                    return Err(MeshError::IndexOutOfRange { tri: ti, index: i, verts: nv });
                }
            }
            for &i in t {
                let v = self.verts[i as usize];
                if !(supported(v[0]) && supported(v[1]) && supported(v[2])) {
                    return Err(MeshError::NonFinite { tri: ti, vert: i as usize, at: v });
                }
            }
        }

        // Degenerate triangles.
        let mut first = Vec::new();
        let mut total = 0usize;
        for (ti, t) in self.tris.iter().enumerate() {
            let c = self.tri(ti);
            let degenerate = t[0] == t[1]
                || t[1] == t[2]
                || t[0] == t[2]
                || crate::predicates::collinear(&c[0], &c[1], &c[2]);
            if degenerate {
                total += 1;
                if first.len() < ERROR_LIST_CAP {
                    first.push((ti, self.src[ti], c));
                }
            }
        }
        if total > 0 {
            return Err(MeshError::Degenerate { first, total });
        }

        // Every directed edge exactly once, with exactly one twin.
        // Key: (min, max) packed; payload: direction and triangle.
        let mut edges: Vec<(u64, u32)> = Vec::with_capacity(self.tris.len() * 3);
        for (ti, t) in self.tris.iter().enumerate() {
            for k in 0..3 {
                let u = t[k];
                let v = t[(k + 1) % 3];
                let (lo, hi, fwd) = if u < v { (u, v, 0u32) } else { (v, u, 1u32) };
                edges.push((((lo as u64) << 32) | hi as u64, ((ti as u32) << 1) | fwd));
            }
        }
        edges.sort_unstable();
        let mut bad = Vec::new();
        let mut bad_total = 0usize;
        let mut i = 0;
        while i < edges.len() {
            let key = edges[i].0;
            let mut j = i;
            let mut fwd = 0u32;
            let mut back = 0u32;
            while j < edges.len() && edges[j].0 == key {
                if edges[j].1 & 1 == 0 {
                    fwd += 1;
                } else {
                    back += 1;
                }
                j += 1;
            }
            if fwd != 1 || back != 1 {
                bad_total += 1;
                if bad.len() < ERROR_LIST_CAP {
                    let lo = (key >> 32) as usize;
                    let hi = (key & 0xffff_ffff) as usize;
                    let tri = (edges[i].1 >> 1) as usize;
                    bad.push(BadEdge {
                        from: self.verts[lo],
                        to: self.verts[hi],
                        tri,
                        src: self.src[tri],
                        forward: fwd,
                        backward: back,
                    });
                }
            }
            i = j;
        }
        if bad_total > 0 {
            return Err(MeshError::OpenEdges { edges: bad, total: bad_total });
        }

        // Inside-out: the volume is clearly negative, well beyond what
        // floating-point summation could produce for a thin but valid solid.
        if !self.tris.is_empty() {
            let vol = self.volume();
            if vol < 0.0 {
                let (lo, hi) = self.bounds().unwrap();
                let d = [hi[0] - lo[0], hi[1] - lo[1], hi[2] - lo[2]];
                let diag = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
                let mag = lo.iter().chain(hi.iter()).fold(0.0f64, |m, x| m.max(x.abs()));
                // Vertices are trusted to about 1e-12 of the model's size,
                // and the sum itself carries a few ulps of diag³ per term.
                let noise = 1e-12 * self.area() * (diag + mag)
                    + 16.0 * f64::EPSILON * self.tris.len() as f64 * diag * diag * (diag + mag);
                if -vol > noise {
                    return Err(MeshError::InsideOut { volume: vol });
                }
            }
        }
        Ok(())
    }

    /// What [`Mesh::validate`] checks, for the triangles marked in
    /// `marked` only (one mark per triangle) and their edges: for a mesh
    /// made from valid ones by changing those triangles, with the others
    /// as they were. The cost is that of the marked triangles and one
    /// plain pass over the others. Whether the mesh is inside-out is not
    /// looked at.
    pub fn validate_where(&self, marked: &[bool]) -> Result<(), MeshError> {
        if self.src.len() != self.tris.len() || marked.len() != self.tris.len() {
            return self.validate();
        }
        let nv = self.verts.len();
        let mut at = vec![false; nv];
        for (t, _) in self.tris.iter().zip(marked).filter(|x| *x.1) {
            for &i in t {
                if i as usize >= nv {
                    return self.validate();
                }
                at[i as usize] = true;
            }
        }
        // The edges of every triangle at a vertex of a marked one: all
        // the triangles on an edge of a marked triangle are among them.
        let mut edges: Vec<(u64, u32)> = Vec::new();
        for (ti, t) in self.tris.iter().enumerate() {
            if t.iter().any(|&i| i as usize >= nv) {
                return self.validate();
            }
            if !t.iter().any(|&i| at[i as usize]) {
                continue;
            }
            if marked[ti] {
                let c = self.tri(ti);
                let sound = c.iter().all(|v| supported(v[0]) && supported(v[1]) && supported(v[2]))
                    && t[0] != t[1]
                    && t[1] != t[2]
                    && t[0] != t[2]
                    && !crate::predicates::collinear(&c[0], &c[1], &c[2]);
                if !sound {
                    return self.validate();
                }
            }
            for k in 0..3 {
                let (u, v) = (t[k], t[(k + 1) % 3]);
                if at[u as usize] && at[v as usize] {
                    let (lo, hi, fwd) = if u < v { (u, v, 0u32) } else { (v, u, 1u32) };
                    edges.push((((lo as u64) << 32) | hi as u64, fwd));
                }
            }
        }
        edges.sort_unstable();
        let mut i = 0;
        while i < edges.len() {
            // Once forwards, once backwards.
            if i + 1 >= edges.len() || edges[i + 1].0 != edges[i].0 || edges[i].1 != 0 || edges[i + 1].1 != 1 || (i + 2 < edges.len() && edges[i + 2].0 == edges[i].0) {
                // (The full validation names the edges.)
                return self.validate();
            }
            i += 2;
        }
        Ok(())
    }

    /// Signed enclosed volume in mm³. Positive for a mesh wound
    /// counter-clockwise seen from outside. Meaningful only for closed meshes.
    pub fn volume(&self) -> f64 {
        self.volume_in_units(1.0)
    }

    /// The volume with every length multiplied by `unit` first (so that
    /// the sums neither underflow nor overflow for very small or very
    /// large meshes when `unit` is one over the mesh's size).
    pub fn volume_in_units(&self, unit: f64) -> f64 {
        let Some((lo, hi)) = self.bounds() else { return 0.0 };
        // Measure from the centre of the bounding box to limit cancellation.
        let o = [0.5 * (lo[0] + hi[0]), 0.5 * (lo[1] + hi[1]), 0.5 * (lo[2] + hi[2])];
        self.volume_about(&o, unit)
    }

    /// The volume as [`Mesh::volume_in_units`] gives it, measured from
    /// the point `o` (near the mesh, to limit cancellation).
    pub fn volume_about(&self, o: &[f64; 3], unit: f64) -> f64 {
        let o = *o;
        let mut sum = Neumaier::default();
        for ti in 0..self.tris.len() {
            let [a, b, c] = self.tri(ti);
            let rel = |p: [f64; 3]| {
                let d = sub(p, o);
                [d[0] * unit, d[1] * unit, d[2] * unit]
            };
            let (a, b, c) = (rel(a), rel(b), rel(c));
            sum.add(
                a[0] * (b[1] * c[2] - b[2] * c[1]) + a[1] * (b[2] * c[0] - b[0] * c[2])
                    + a[2] * (b[0] * c[1] - b[1] * c[0]),
            );
        }
        sum.total() / 6.0
    }

    /// Surface area in mm².
    pub fn area(&self) -> f64 {
        let mut sum = Neumaier::default();
        for ti in 0..self.tris.len() {
            let [a, b, c] = self.tri(ti);
            let u = sub(b, a);
            let v = sub(c, a);
            let n = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
            sum.add(0.5 * (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt());
        }
        sum.total()
    }

    /// Axis-aligned bounding box `(min, max)` of the vertices that triangles
    /// use. `None` for an empty mesh.
    pub fn bounds(&self) -> Option<([f64; 3], [f64; 3])> {
        if self.tris.is_empty() {
            return None;
        }
        let mut lo = [f64::INFINITY; 3];
        let mut hi = [f64::NEG_INFINITY; 3];
        for t in &self.tris {
            for &i in t {
                let v = self.verts[i as usize];
                for k in 0..3 {
                    if v[k] < lo[k] {
                        lo[k] = v[k];
                    }
                    if v[k] > hi[k] {
                        hi[k] = v[k];
                    }
                }
            }
        }
        Some((lo, hi))
    }

    /// Distinct source ids used by the triangles, ascending.
    pub fn source_ids(&self) -> Vec<SourceId> {
        let mut ids = self.src.clone();
        ids.sort_unstable();
        ids.dedup();
        ids
    }
}

/// The largest size of coordinate the kernel accepts.
pub const MAX_COORD: f64 = 1e90;

/// Whether the kernel works with this coordinate: zero, or a normal
/// number of size at most [`MAX_COORD`]. Within this range every predicate
/// is exact and the volume check cannot overflow; results stay within it
/// (a new coordinate smaller than the smallest normal number is rounded to
/// zero).
#[inline]
pub fn supported(x: f64) -> bool {
    x == 0.0 || (x.is_normal() && x.abs() <= MAX_COORD)
}

#[inline]
fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

/// Compensated summation, so volumes and areas of large meshes stay accurate.
#[derive(Default)]
struct Neumaier {
    sum: f64,
    comp: f64,
}

impl Neumaier {
    #[inline]
    fn add(&mut self, x: f64) {
        let t = self.sum + x;
        if self.sum.abs() >= x.abs() {
            self.comp += (self.sum - t) + x;
        } else {
            self.comp += (x - t) + self.sum;
        }
        self.sum = t;
    }
    fn total(&self) -> f64 {
        self.sum + self.comp
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cube() -> Mesh {
        let verts = vec![
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [1.0, 1.0, 0.0],
            [0.0, 1.0, 0.0],
            [0.0, 0.0, 1.0],
            [1.0, 0.0, 1.0],
            [1.0, 1.0, 1.0],
            [0.0, 1.0, 1.0],
        ];
        let tris = vec![
            [0, 2, 1],
            [0, 3, 2],
            [4, 5, 6],
            [4, 6, 7],
            [0, 1, 5],
            [0, 5, 4],
            [1, 2, 6],
            [1, 6, 5],
            [2, 3, 7],
            [2, 7, 6],
            [3, 0, 4],
            [3, 4, 7],
        ];
        let src = vec![7; tris.len()];
        Mesh { verts, tris, src }
    }

    #[test]
    fn cube_is_valid() {
        let m = cube();
        m.validate().unwrap();
        assert_eq!(m.volume(), 1.0);
        assert_eq!(m.area(), 6.0);
        assert_eq!(m.bounds(), Some(([0.0; 3], [1.0; 3])));
        Mesh::new().validate().unwrap();
        assert_eq!(Mesh::new().volume(), 0.0);
    }

    #[test]
    fn open_edge_is_named() {
        let mut m = cube();
        m.tris.pop();
        m.src.pop();
        match m.validate() {
            Err(MeshError::OpenEdges { edges, total }) => {
                assert_eq!(total, 3);
                assert!(edges.iter().all(|e| e.forward + e.backward == 1));
                let text = MeshError::OpenEdges { edges, total }.to_string();
                assert!(text.contains("open edge from ["), "{text}");
            }
            other => panic!("expected open edges, got {other:?}"),
        }
    }

    #[test]
    fn flipped_triangle_is_inconsistent() {
        let mut m = cube();
        m.tris[0] = [0, 1, 2];
        assert!(matches!(m.validate(), Err(MeshError::OpenEdges { .. })));
    }

    #[test]
    fn inside_out_is_rejected() {
        let mut m = cube();
        for t in &mut m.tris {
            t.swap(1, 2);
        }
        assert!(matches!(m.validate(), Err(MeshError::InsideOut { .. })));
    }

    #[test]
    fn degenerate_and_bad_input() {
        let mut m = cube();
        m.verts[6] = [1.0, 0.0, 2.0]; // collinear with vertices 1 and 5
        assert!(matches!(m.validate(), Err(MeshError::Degenerate { .. })));
        let mut m = cube();
        m.tris[3] = [4, 6, 99];
        assert!(matches!(m.validate(), Err(MeshError::IndexOutOfRange { .. })));
        let mut m = cube();
        m.verts[2][1] = f64::NAN;
        assert!(matches!(m.validate(), Err(MeshError::NonFinite { .. })));
        let mut m = cube();
        m.src.pop();
        assert!(matches!(m.validate(), Err(MeshError::SrcLength { .. })));
    }
}
