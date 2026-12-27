//! Constrained triangulation of one triangle (or any convex start shape).
//!
//! The triangulation starts as a single triangle and is refined by inserting
//! points and constraint segments. All decisions come from one exact
//! orientation predicate supplied by the caller, in a 2D frame where the start
//! triangle is counter-clockwise. Vertices are opaque ids; two ids are the
//! same point if and only if they are equal (the caller deduplicates points
//! exactly before triangulating).
//!
//! Invariants kept after every operation: triangles are counter-clockwise
//! with strictly positive area, they tile the start triangle, neighbour links
//! are mutual, and a constraint flag is the same on both sides of an edge.
//! There is no Delaunay criterion: connectivity depends only on exact
//! orientation tests, never on a tolerance.

use std::collections::HashMap;

pub const NONE: u32 = u32::MAX;

#[derive(Clone, Debug)]
struct T {
    v: [u32; 3],
    /// `n[k]` is the triangle across edge `v[k] -> v[k+1]`.
    n: [u32; 3],
    /// `c[k]`: the constraint segment edge `v[k] -> v[k+1]` lies on (the
    /// caller's segment number), or `NONE`.
    c: [u32; 3],
}

#[derive(Clone, Debug, PartialEq)]
pub struct SubTri {
    pub v: [u32; 3],
    /// `c[k]`: the number of a constraint segment that edge `v[k] -> v[k+1]`
    /// lies on, or `NONE`.
    pub c: [u32; 3],
}

#[derive(Clone, Debug, PartialEq)]
pub enum CdtError {
    /// The point is outside the start triangle.
    Outside(u32),
    /// A constraint crosses another constraint where no vertex exists.
    /// `edge_seg` is the segment number the crossed edge lies on.
    Crossing { seg: [u32; 2], edge: [u32; 2], edge_seg: u32 },
    /// An invariant was violated; a bug or inconsistent predicates.
    Internal(&'static str),
}

pub struct Cdt {
    tris: Vec<T>,
    vtri: HashMap<u32, u32, crate::hash::FastBuild>,
    last: u32,
    steps: u32,
}

/// The orientation predicate: positive when `a b c` turn the same way as the
/// start triangle. It must be exact, and consistent between calls.
pub type Orient<'a> = &'a dyn Fn(u32, u32, u32) -> i32;

impl Cdt {
    pub fn new(corners: [u32; 3]) -> Cdt {
        let mut vtri = HashMap::default();
        for &v in &corners {
            vtri.insert(v, 0);
        }
        Cdt {
            tris: vec![T { v: corners, n: [NONE; 3], c: [NONE; 3] }],
            vtri,
            last: 0,
            steps: 0,
        }
    }

    pub fn has_vertex(&self, p: u32) -> bool {
        self.vtri.contains_key(&p)
    }

    /// Finds a triangle whose closed area contains `p`, and the orientation of
    /// `p` against its three edges (all non-negative).
    fn locate(&mut self, p: u32, orient: Orient) -> Result<(u32, [i32; 3]), CdtError> {
        let mut t = self.last;
        let limit = 4 * self.tris.len() + 16;
        'walk: for _ in 0..limit {
            let tri = &self.tris[t as usize];
            let mut signs = [0; 3];
            self.steps = self.steps.wrapping_add(1);
            let rot = (self.steps % 3) as usize;
            for i in 0..3 {
                let k = (i + rot) % 3;
                let s = orient(tri.v[k], tri.v[(k + 1) % 3], p);
                if s < 0 {
                    if tri.n[k] == NONE {
                        return Err(CdtError::Outside(p));
                    }
                    t = tri.n[k];
                    continue 'walk;
                }
                signs[k] = s;
            }
            return Ok((t, signs));
        }
        // The walk can cycle in a non-Delaunay triangulation; scan instead.
        for (ti, tri) in self.tris.iter().enumerate() {
            let mut signs = [0; 3];
            let mut inside = true;
            for k in 0..3 {
                signs[k] = orient(tri.v[k], tri.v[(k + 1) % 3], p);
                if signs[k] < 0 {
                    inside = false;
                    break;
                }
            }
            if inside {
                return Ok((ti as u32, signs));
            }
        }
        Err(CdtError::Outside(p))
    }

    /// Index `j` in triangle `t` such that `v[j] == a` and `v[j+1] == b`.
    fn edge_index(&self, t: u32, a: u32, b: u32) -> Result<usize, CdtError> {
        let v = &self.tris[t as usize].v;
        for j in 0..3 {
            if v[j] == a && v[(j + 1) % 3] == b {
                return Ok(j);
            }
        }
        Err(CdtError::Internal("neighbour link is not mutual"))
    }

    /// Replaces triangles `old` by `new`, which must tile the same region.
    /// `cons` lists the new interior or split edges that are constraints;
    /// `gone` is an old interior edge that the new triangles split.
    fn replace(
        &mut self,
        old: &[u32],
        new: &[[u32; 3]],
        cons: &[(u32, u32, u32)],
        gone: Option<(u32, u32)>,
    ) -> Result<(), CdtError> {
        // Boundary of the old region: directed edge -> (outside neighbour, flag).
        let mut boundary: Vec<(u32, u32, u32, u32)> = Vec::with_capacity(old.len() + 2);
        let mut kept: Vec<(u32, u32, u32)> = Vec::new();
        let mut kept_found = 0usize;
        for &t in old {
            let tri = &self.tris[t as usize];
            for k in 0..3 {
                let nb = tri.n[k];
                if nb != NONE && old.contains(&nb) {
                    // An edge inside the region. A constraint there can only
                    // be one the region wraps around (it hangs into the
                    // region from its boundary); it must survive.
                    let e = (tri.v[k], tri.v[(k + 1) % 3]);
                    if tri.c[k] != NONE && e.0 < e.1 && gone != Some(e) && gone != Some((e.1, e.0)) {
                        kept.push((tri.v[k], tri.v[(k + 1) % 3], tri.c[k]));
                    }
                    continue;
                }
                boundary.push((tri.v[k], tri.v[(k + 1) % 3], nb, tri.c[k]));
            }
        }
        // Slots for the new triangles.
        let mut slots = Vec::with_capacity(new.len());
        for i in 0..new.len() {
            if i < old.len() {
                slots.push(old[i]);
            } else {
                slots.push(self.tris.len() as u32);
                self.tris.push(T { v: [NONE; 3], n: [NONE; 3], c: [NONE; 3] });
            }
        }
        if new.len() < old.len() {
            return Err(CdtError::Internal("replacement has fewer triangles"));
        }
        for (i, v) in new.iter().enumerate() {
            self.tris[slots[i] as usize] = T { v: *v, n: [NONE; 3], c: [NONE; 3] };
            for &p in v {
                self.vtri.insert(p, slots[i]);
            }
        }
        let big = new.len() > 12;
        let mut twin: HashMap<(u32, u32), (u32, u8), crate::hash::FastBuild> = HashMap::default();
        if big {
            for (i, v) in new.iter().enumerate() {
                for k in 0..3 {
                    twin.insert((v[k], v[(k + 1) % 3]), (slots[i], k as u8));
                }
            }
        }
        for (i, v) in new.iter().enumerate() {
            let me = slots[i];
            for k in 0..3 {
                let (a, b) = (v[k], v[(k + 1) % 3]);
                if let Some(&(_, _, nb, flag)) = boundary.iter().find(|e| e.0 == a && e.1 == b) {
                    self.tris[me as usize].n[k] = nb;
                    self.tris[me as usize].c[k] = flag;
                    if nb != NONE {
                        let j = self.edge_index(nb, b, a)?;
                        self.tris[nb as usize].n[j] = me;
                    }
                    continue;
                }
                let other = if big {
                    twin.get(&(b, a)).copied()
                } else {
                    let mut found = None;
                    'search: for (i2, v2) in new.iter().enumerate() {
                        for k2 in 0..3 {
                            if v2[k2] == b && v2[(k2 + 1) % 3] == a {
                                found = Some((slots[i2], k2 as u8));
                                break 'search;
                            }
                        }
                    }
                    found
                };
                let mut flag = cons
                    .iter()
                    .find(|&&(x, y, _)| (x == a && y == b) || (x == b && y == a))
                    .map_or(NONE, |c| c.2);
                if flag == NONE && !kept.is_empty() {
                    if let Some(c) = kept.iter().find(|&&(x, y, _)| (x == a && y == b) || (x == b && y == a)) {
                        flag = c.2;
                        kept_found += 1;
                    }
                }
                self.tris[me as usize].c[k] = flag;
                if let Some((o, _)) = other {
                    self.tris[me as usize].n[k] = o;
                }
            }
        }
        self.last = slots[0];
        if kept_found < 2 * kept.len() {
            return Err(CdtError::Internal("a constraint edge was lost"));
        }
        Ok(())
    }

    /// Adds `p` as a vertex. It must lie in the closed start triangle.
    pub fn insert_point(&mut self, p: u32, orient: Orient) -> Result<(), CdtError> {
        if self.vtri.contains_key(&p) {
            return Ok(());
        }
        let (t, signs) = self.locate(p, orient)?;
        self.split(t, signs, p)
    }

    /// Adds `p` only if it lies on the outer boundary or on a constraint
    /// edge; a point anywhere else would not affect conformity.
    pub fn insert_boundary_point(&mut self, p: u32, orient: Orient) -> Result<(), CdtError> {
        if self.vtri.contains_key(&p) {
            return Ok(());
        }
        let (t, signs) = self.locate(p, orient)?;
        let zeros = signs.iter().filter(|&&s| s == 0).count();
        if zeros == 0 {
            return Ok(());
        }
        if zeros == 1 {
            let k = signs.iter().position(|&s| s == 0).unwrap();
            let tri = &self.tris[t as usize];
            if tri.n[k] != NONE && tri.c[k] == NONE {
                return Ok(());
            }
        }
        self.split(t, signs, p)
    }

    fn split(&mut self, t: u32, signs: [i32; 3], p: u32) -> Result<(), CdtError> {
        let v = self.tris[t as usize].v;
        let zeros = signs.iter().filter(|&&s| s == 0).count();
        match zeros {
            0 => self.replace(&[t], &[[v[0], v[1], p], [v[1], v[2], p], [v[2], v[0], p]], &[], None),
            1 => {
                let k = signs.iter().position(|&s| s == 0).unwrap();
                let (a, b, c) = (v[k], v[(k + 1) % 3], v[(k + 2) % 3]);
                let flag = self.tris[t as usize].c[k];
                let nb = self.tris[t as usize].n[k];
                let cons = [(a, p, flag), (p, b, flag)];
                let cons: &[(u32, u32, u32)] = if flag != NONE { &cons } else { &[] };
                if nb == NONE {
                    self.replace(&[t], &[[a, p, c], [p, b, c]], cons, None)
                } else {
                    let j = self.edge_index(nb, b, a)?;
                    let d = self.tris[nb as usize].v[(j + 2) % 3];
                    self.replace(&[t, nb], &[[a, p, c], [p, b, c], [b, p, d], [p, a, d]], cons, Some((a, b)))
                }
            }
            _ => Err(CdtError::Internal("distinct vertices at the same position")),
        }
    }

    fn mark(&mut self, t: u32, k: usize, seg: u32) -> Result<(), CdtError> {
        let (a, b, nb) = {
            let tri = &mut self.tris[t as usize];
            tri.c[k] = seg;
            (tri.v[k], tri.v[(k + 1) % 3], tri.n[k])
        };
        if nb != NONE {
            let j = self.edge_index(nb, b, a)?;
            self.tris[nb as usize].c[j] = seg;
        }
        Ok(())
    }

    /// Triangles around vertex `p`, each with the index of `p` in it.
    fn star(&self, p: u32) -> Result<Vec<(u32, usize)>, CdtError> {
        let t0 = *self.vtri.get(&p).ok_or(CdtError::Internal("segment endpoint is not a vertex"))?;
        let idx = |t: u32| -> Result<usize, CdtError> {
            self.tris[t as usize]
                .v
                .iter()
                .position(|&x| x == p)
                .ok_or(CdtError::Internal("vertex map is stale"))
        };
        let mut out = Vec::with_capacity(8);
        let mut t = t0;
        let mut closed = false;
        loop {
            let i = idx(t)?;
            out.push((t, i));
            let nb = self.tris[t as usize].n[(i + 2) % 3]; // counter-clockwise
            if nb == NONE {
                break;
            }
            if nb == t0 {
                closed = true;
                break;
            }
            t = nb;
            if out.len() > self.tris.len() + 1 {
                return Err(CdtError::Internal("vertex star does not close"));
            }
        }
        if !closed {
            let mut t = t0;
            loop {
                let i = idx(t)?;
                let nb = self.tris[t as usize].n[i]; // clockwise
                if nb == NONE {
                    break;
                }
                let j = idx(nb)?;
                out.push((nb, j));
                t = nb;
                if out.len() > self.tris.len() + 1 {
                    return Err(CdtError::Internal("vertex star does not close"));
                }
            }
        }
        Ok(out)
    }

    /// Makes segment `a b` appear as a chain of constraint edges. Both ends
    /// must already be vertices. Vertices lying on the segment split it.
    /// `seg` is the caller's number for the segment (not `NONE`).
    pub fn insert_segment(&mut self, a: u32, b: u32, seg: u32, orient: Orient) -> Result<(), CdtError> {
        let mut cur = a;
        let mut guard = 0usize;
        while cur != b {
            cur = self.advance(cur, b, seg, orient)?;
            guard += 1;
            if guard > 4 * self.tris.len() + 16 {
                return Err(CdtError::Internal("segment insertion does not terminate"));
            }
        }
        Ok(())
    }

    /// Like `insert_segment`, and reports the vertices strictly inside the
    /// segment, in order from `a`.
    pub fn segment_vertices(&mut self, a: u32, b: u32, seg: u32, orient: Orient, out: &mut Vec<u32>) -> Result<(), CdtError> {
        let mut cur = a;
        let mut guard = 0usize;
        while cur != b {
            cur = self.advance(cur, b, seg, orient)?;
            if cur != b {
                out.push(cur);
            }
            guard += 1;
            if guard > 4 * self.tris.len() + 16 {
                return Err(CdtError::Internal("segment insertion does not terminate"));
            }
        }
        Ok(())
    }

    /// Inserts the first piece of segment `cur b`; returns where it ended.
    fn advance(&mut self, cur: u32, b: u32, seg: u32, orient: Orient) -> Result<u32, CdtError> {
        let star = self.star(cur)?;
        for &(t, i) in &star {
            let v = self.tris[t as usize].v;
            if v[(i + 1) % 3] == b {
                self.mark(t, i, seg)?;
                return Ok(b);
            }
            if v[(i + 2) % 3] == b {
                self.mark(t, (i + 2) % 3, seg)?;
                return Ok(b);
            }
        }
        for &(t, i) in &star {
            let v = self.tris[t as usize].v;
            let (x, y) = (v[(i + 1) % 3], v[(i + 2) % 3]);
            let ox = orient(cur, x, b);
            if ox < 0 {
                continue;
            }
            let oy = orient(cur, y, b);
            if oy > 0 {
                continue;
            }
            if ox == 0 {
                self.mark(t, i, seg)?;
                return Ok(x);
            }
            if oy == 0 {
                self.mark(t, (i + 2) % 3, seg)?;
                return Ok(y);
            }
            return self.cross(cur, b, t, i, seg, orient);
        }
        Err(CdtError::Internal("segment leaves the triangulation"))
    }

    /// The segment from `cur` toward `b` leaves triangle `t` through the edge
    /// opposite `cur` (at index `i`). Removes the crossed triangles and
    /// retriangulates both sides.
    fn cross(&mut self, cur: u32, b: u32, t: u32, i: usize, seg: u32, orient: Orient) -> Result<u32, CdtError> {
        let v = self.tris[t as usize].v;
        let (mut x, mut y) = (v[(i + 1) % 3], v[(i + 2) % 3]); // right, left
        let mut right = vec![x];
        let mut left = vec![y];
        let mut old = vec![t];
        let mut t = t;
        let mut edge = (i + 1) % 3;
        let end;
        loop {
            let tri = &self.tris[t as usize];
            if tri.c[edge] != NONE {
                return Err(CdtError::Crossing { seg: [cur, b], edge: [x, y], edge_seg: tri.c[edge] });
            }
            let nb = tri.n[edge];
            if nb == NONE {
                return Err(CdtError::Internal("segment leaves the triangulation"));
            }
            let j = self.edge_index(nb, y, x)?;
            let z = self.tris[nb as usize].v[(j + 2) % 3];
            old.push(nb);
            if z == b {
                end = b;
                break;
            }
            let o = orient(cur, b, z);
            if o == 0 {
                end = z;
                break;
            }
            if o > 0 {
                left.push(z);
                y = z;
                edge = (j + 1) % 3;
            } else {
                right.push(z);
                x = z;
                edge = (j + 2) % 3;
            }
            t = nb;
            if old.len() > self.tris.len() {
                return Err(CdtError::Internal("crossing walk does not terminate"));
            }
        }
        let mut new = Vec::with_capacity(old.len());
        let mut poly = Vec::with_capacity(left.len() + 2);
        poly.push(cur);
        poly.push(end);
        poly.extend(left.iter().rev());
        ear_clip(&mut poly, &mut new, orient)?;
        poly.clear();
        poly.push(end);
        poly.push(cur);
        poly.extend(right.iter());
        ear_clip(&mut poly, &mut new, orient)?;
        self.replace(&old, &new, &[(cur, end, seg)], None)?;
        Ok(end)
    }

    /// The finished triangles.
    pub fn finish(self) -> Vec<SubTri> {
        self.tris.into_iter().map(|t| SubTri { v: t.v, c: t.c }).collect()
    }

    pub fn len(&self) -> usize {
        self.tris.len()
    }
}

/// Ear clipping with an exact orientation predicate. `poly` is consumed.
///
/// Triangulates a simple counter-clockwise polygon. Every triangle has
/// strictly positive area and contains no other polygon vertex.
pub fn ear_clip(poly: &mut Vec<u32>, out: &mut Vec<[u32; 3]>, orient: Orient) -> Result<(), CdtError> {
    if poly.len() < 3 {
        return Err(CdtError::Internal("polygon with fewer than three vertices"));
    }
    let mut start = 0usize;
    while poly.len() > 3 {
        let n = poly.len();
        let mut found = None;
        for s in 0..n {
            let i = (start + s) % n;
            let (p, c, q) = (poly[(i + n - 1) % n], poly[i], poly[(i + 1) % n]);
            if orient(p, c, q) <= 0 {
                continue;
            }
            let mut clear = true;
            for &w in poly.iter() {
                if w == p || w == c || w == q {
                    continue;
                }
                if orient(p, c, w) >= 0 && orient(c, q, w) >= 0 && orient(q, p, w) >= 0 {
                    clear = false;
                    break;
                }
            }
            if clear {
                found = Some(i);
                break;
            }
        }
        let Some(i) = found else {
            return Err(CdtError::Internal("polygon has no ear"));
        };
        let n = poly.len();
        out.push([poly[(i + n - 1) % n], poly[i], poly[(i + 1) % n]]);
        poly.remove(i);
        start = if i == 0 { 0 } else { i - 1 };
    }
    if orient(poly[0], poly[1], poly[2]) <= 0 {
        return Err(CdtError::Internal("polygon is not counter-clockwise"));
    }
    out.push([poly[0], poly[1], poly[2]]);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::predicates::orient2d;

    fn check(tris: &[SubTri], pts: &[[f64; 2]], area2: f64) {
        let mut sum = 0.0;
        let mut edges: HashMap<(u32, u32), u32> = HashMap::new();
        for t in tris {
            let [a, b, c] = t.v.map(|i| pts[i as usize]);
            assert_eq!(orient2d(&a, &b, &c), 1);
            sum += (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
            for k in 0..3 {
                assert!(edges.insert((t.v[k], t.v[(k + 1) % 3]), t.c[k]).is_none());
            }
        }
        for (&(a, b), &c) in &edges {
            if let Some(&c2) = edges.get(&(b, a)) {
                assert_eq!(c, c2);
            }
        }
        assert!((sum - area2).abs() < 1e-9, "{sum} vs {area2}");
    }

    #[test]
    fn points_and_segments() {
        let pts: Vec<[f64; 2]> = vec![
            [0.0, 0.0],
            [10.0, 0.0],
            [0.0, 10.0],
            [2.0, 2.0],
            [5.0, 2.0],
            [2.0, 5.0],
            [5.0, 0.0],  // on an edge
            [5.0, 5.0],  // on the hypotenuse
            [3.5, 2.0],  // on segment 3-4
            [1.0, 1.0],
            [4.0, 4.0],
        ];
        let orient = |a: u32, b: u32, c: u32| orient2d(&pts[a as usize], &pts[b as usize], &pts[c as usize]);
        let mut cdt = Cdt::new([0, 1, 2]);
        for p in 3..11 {
            cdt.insert_point(p, &orient).unwrap();
        }
        cdt.insert_point(5, &orient).unwrap(); // twice is fine
        cdt.insert_segment(3, 4, 0, &orient).unwrap(); // passes through 8
        cdt.insert_segment(4, 5, 0, &orient).unwrap();
        cdt.insert_segment(5, 3, 0, &orient).unwrap();
        cdt.insert_segment(6, 7, 0, &orient).unwrap();
        cdt.insert_segment(0, 7, 0, &orient).unwrap_err(); // crosses 4-5 and others
        cdt.insert_segment(9, 3, 0, &orient).unwrap();
        cdt.insert_segment(0, 1, 0, &orient).unwrap(); // along the boundary, through 6
        let tris = cdt.finish();
        check(&tris, &pts, 100.0);
        let has = |a: u32, b: u32| {
            tris.iter().any(|t| (0..3).any(|k| t.c[k] != NONE && t.v[k] == a && t.v[(k + 1) % 3] == b))
        };
        assert!((has(3, 8) || has(8, 3)) && (has(8, 4) || has(4, 8)));
        assert!(has(0, 6) && has(6, 1));
        // 6-7 passes through vertex 4 and is split there.
        assert!((has(6, 4) || has(4, 6)) && (has(4, 7) || has(7, 4)));
    }

    #[test]
    fn many_random_segments() {
        // Non-crossing segments: spokes of nested squares.
        let mut pts: Vec<[f64; 2]> = vec![[-100.0, -100.0], [100.0, -100.0], [0.0, 150.0]];
        let mut segs = Vec::new();
        for ring in 1..12 {
            let r = ring as f64 * 3.0;
            let base = pts.len() as u32;
            let n = 4 * ring;
            for k in 0..n {
                let a = k as f64 / n as f64 * std::f64::consts::TAU;
                pts.push([r * a.cos(), r * a.sin() + 1.0]);
                segs.push((base + k as u32, base + ((k + 1) % n) as u32));
            }
        }
        let orient = |a: u32, b: u32, c: u32| orient2d(&pts[a as usize], &pts[b as usize], &pts[c as usize]);
        let mut cdt = Cdt::new([0, 1, 2]);
        // Insert in a scrambled order.
        let n = pts.len() as u32;
        let mut k = 7u32;
        for _ in 3..n {
            k = (k * 37 + 11) % (n - 3);
            cdt.insert_point(3 + k, &orient).unwrap();
        }
        for p in 3..n {
            cdt.insert_point(p, &orient).unwrap();
        }
        for &(a, b) in segs.iter().rev() {
            cdt.insert_segment(a, b, 0, &orient).unwrap();
        }
        let tris = cdt.finish();
        check(&tris, &pts, 200.0 * 250.0);
        for &(a, b) in &segs {
            assert!(tris.iter().any(|t| (0..3).any(|k| t.c[k] != NONE
                && ((t.v[k] == a && t.v[(k + 1) % 3] == b) || (t.v[k] == b && t.v[(k + 1) % 3] == a)))));
        }
    }
}
