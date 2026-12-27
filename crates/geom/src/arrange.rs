//! The arrangement of a triangle soup: where triangles meet, as exact points
//! and constraint segments, and the conforming subdivision of every triangle
//! that is touched.
//!
//! The soup holds two groups of triangles: those triangles of each operand
//! that can meet a triangle of the other. Triangles are
//! intersected across groups only: an operand's own triangles are never
//! split against each other.
//!
//! Invariants this module establishes for the later stages:
//! - Every point has one id: input vertices with equal coordinates share an
//!   id, and constructed points are merged by exact comparison.
//! - For every pair of triangles that was examined and meets, the exact
//!   intersection (a point, a segment, or for coplanar pairs the clipped
//!   edges of each) is recorded in *both* triangles with the same point ids.
//!   So the subdivisions share vertices and edges along the whole
//!   intersection, and the triangles on either side of an input edge are
//!   split at the same points.
//! - Sub-triangles keep the orientation of their parent triangle.
//! - If an operand intersects itself (tiny overlaps left by rounding in an
//!   earlier operation), two of its triangles can cut a triangle of the other
//!   operand along segments that cross or overlap. Every vertex that ends up
//!   inside a shared segment in one triangle is then added to every other
//!   triangle the segment is shared with, so the subdivisions still share
//!   every vertex.

use crate::big::Big;
use crate::cdt::{Cdt, CdtError};
use crate::hash::FastMap;
use crate::mesh::{Mesh, SourceId};
use crate::predicates::{
    cmp_coord, cmp_lex, dominant_axis, drop_axis, orient2d, orient2d_pt, orient3d, same_point, Pt, P3,
};
use std::cmp::Ordering;

pub(crate) const NONE: u32 = u32::MAX;

/// Points and segments to insert into one input triangle.
#[derive(Default)]
pub(crate) struct Work {
    pub tri: u32,
    pub pts: Vec<u32>,
    /// Distinct constraint segments.
    pub segs: Vec<[u32; 2]>,
    /// Every recorded segment with the triangle of the other group it is
    /// shared with (several triangles can produce the same segment), and
    /// whether that triangle lies in another plane than this one.
    pub shared: Vec<([u32; 2], u32, bool)>,
    /// Per distinct segment: some triangle of another plane produced it.
    pub seg_hard: Vec<bool>,
}

/// A triangle of the subdivided soup.
#[derive(Clone, Debug)]
pub(crate) struct Face {
    pub v: [u32; 3],
    /// `c[k]`: edge `v[k] -> v[k+1]` lies in a triangle of the other group
    /// that is in another plane than this face. Only across such an edge
    /// can the other group's winding numbers beside the face change: an
    /// edge of a triangle in the face's own plane has that plane's surface
    /// on both sides and nothing above or below.
    pub c: [bool; 3],
    /// The input triangle this is a piece of.
    pub tri: u32,
}

pub(crate) struct Soup {
    pub pts: Vec<Pt>,
    /// Coordinates of the explicit points (ids below `xyz.len()`).
    pub xyz: Vec<P3>,
    /// All triangles, in shared point ids: group 0, then group 1.
    pub tris: Vec<[u32; 3]>,
    /// Per triangle: its corners as vertex indices of the combined input
    /// (first mesh's vertices, then the second's).
    pub orig: Vec<[u32; 3]>,
    pub src: Vec<SourceId>,
    /// Number of triangles in group 0.
    pub split: usize,
    pub work_of: Vec<u32>,
    pub works: Vec<Work>,
    cache: FastMap<(u8, u32, u32, u32, u32), u32>,
    /// Constructed points by grid cell, for exact lookup of new points.
    cells: FastMap<[i64; 3], Vec<u32>>,
    cell_inv: f64,
}

/// The plane an edge is cut by.
#[derive(Clone, Copy)]
enum Plane {
    /// The plane of another triangle.
    Tri { tri: u32, c: [P3; 3] },
    /// The plane through an edge of another triangle, parallel to `axis`.
    Edge { u: u32, v: u32, pu: P3, pv: P3, axis: u8 },
}

enum Isect {
    None,
    Point { id: u32 },
    Seg(u32, u32),
}

#[derive(Debug)]
pub(crate) enum ArrError {
    Cdt { tri: u32, err: CdtError },
}

impl Soup {
    /// A soup of the chosen triangles of two meshes (`pick[g]` lists
    /// triangle indices of `groups[g]`). Vertices with equal coordinates get
    /// one id; `orig` remembers where every corner came from.
    pub fn new(groups: [&Mesh; 2], pick: [&[u32]; 2]) -> Soup {
        let total = pick[0].len() + pick[1].len();
        let mut xyz: Vec<P3> = Vec::with_capacity(total);
        let mut ids: FastMap<[u64; 3], u32> = FastMap::default();
        ids.reserve(total);
        let mut tris = Vec::with_capacity(total);
        let mut orig = Vec::with_capacity(total);
        let mut src = Vec::with_capacity(total);
        let mut split = 0;
        let mut offset = 0u32;
        for (g, m) in groups.iter().enumerate() {
            for &t in pick[g] {
                let tri = m.tris[t as usize];
                tris.push(tri.map(|i| {
                    let v = m.verts[i as usize];
                    let v = [v[0] + 0.0, v[1] + 0.0, v[2] + 0.0];
                    let key = [v[0].to_bits(), v[1].to_bits(), v[2].to_bits()];
                    *ids.entry(key).or_insert_with(|| {
                        xyz.push(v);
                        (xyz.len() - 1) as u32
                    })
                }));
                orig.push(tri.map(|i| offset + i));
                src.push(m.src[t as usize]);
            }
            if g == 0 {
                split = tris.len();
                offset = m.verts.len() as u32;
            }
        }
        let pts = xyz.iter().map(|&p| Pt::explicit(p)).collect();
        Soup {
            pts,
            xyz,
            work_of: vec![NONE; tris.len()],
            tris,
            orig,
            src,
            split,
            works: Vec::new(),
            cache: FastMap::default(),
            cells: FastMap::default(),
            cell_inv: 0.0,
        }
    }

    #[inline]
    pub fn corners(&self, t: u32) -> [P3; 3] {
        self.tris[t as usize].map(|i| self.xyz[i as usize])
    }

    #[inline]
    pub fn group_of(&self, t: u32) -> usize {
        ((t as usize) >= self.split) as usize
    }

    fn work(&mut self, t: u32) -> &mut Work {
        if self.work_of[t as usize] == NONE {
            self.work_of[t as usize] = self.works.len() as u32;
            self.works.push(Work { tri: t, ..Default::default() });
        }
        let w = self.work_of[t as usize];
        &mut self.works[w as usize]
    }

    fn add_point(&mut self, t: u32, id: u32) {
        if !self.tris[t as usize].contains(&id) {
            self.work(t).pts.push(id);
        }
    }

    /// Intersects the given pairs: (a triangle of group 0, one of group 1).
    pub fn intersect_pairs(&mut self, pairs: &[(u32, u32)]) {
        for &(ia, ib) in pairs {
            self.tri_tri(ia, ib);
        }
    }

    fn tri_tri(&mut self, ia: u32, ib: u32) {
        let va = self.tris[ia as usize];
        let vb = self.tris[ib as usize];
        let ca = va.map(|i| self.xyz[i as usize]);
        let cb = vb.map(|i| self.xyz[i as usize]);
        let mut sa = [0i32; 3];
        for i in 0..3 {
            sa[i] = if vb.contains(&va[i]) { 0 } else { orient3d(&cb[0], &cb[1], &cb[2], &ca[i]) };
        }
        if (sa[0] > 0 && sa[1] > 0 && sa[2] > 0) || (sa[0] < 0 && sa[1] < 0 && sa[2] < 0) {
            return;
        }
        let mut sb = [0i32; 3];
        for i in 0..3 {
            sb[i] = if va.contains(&vb[i]) { 0 } else { orient3d(&ca[0], &ca[1], &ca[2], &cb[i]) };
        }
        if (sb[0] > 0 && sb[1] > 0 && sb[2] > 0) || (sb[0] < 0 && sb[1] < 0 && sb[2] < 0) {
            return;
        }
        if sa == [0, 0, 0] {
            self.coplanar(ia, ib, &va, &ca, &vb, &cb);
            return;
        }
        let p = self.line_points(&va, &ca, &sa, Plane::Tri { tri: ib, c: cb });
        let q = self.line_points(&vb, &cb, &sb, Plane::Tri { tri: ia, c: ca });
        // Order along the common line by its largest direction component.
        let na = cross(&sub(&ca[1], &ca[0]), &sub(&ca[2], &ca[0]));
        let nb = cross(&sub(&cb[1], &cb[0]), &sub(&cb[2], &cb[0]));
        let d = cross(&na, &nb);
        let axis = max_axis(&d);
        match self.isect(p, q, axis) {
            Isect::None => {}
            Isect::Point { id } => {
                // A vertex of both, wherever it lies in each. It may be
                // inside an edge of one triangle (a corner of the other
                // touching that edge from the side); the triangle across
                // that edge gets the vertex from its own meeting with the
                // other triangle, so this one needs it too.
                self.add_point(ia, id);
                self.add_point(ib, id);
            }
            Isect::Seg(lo, hi) => self.add_seg(ia, ib, lo, hi, true),
        }
    }

    fn add_seg(&mut self, ia: u32, ib: u32, lo: u32, hi: u32, hard: bool) {
        self.work(ia).shared.push(([lo, hi], ib, hard));
        self.work(ib).shared.push(([lo, hi], ia, hard));
    }

    /// Two triangles in one plane: clip the edges of each against the other.
    fn coplanar(&mut self, ia: u32, ib: u32, va: &[u32; 3], ca: &[P3; 3], vb: &[u32; 3], cb: &[P3; 3]) {
        let (axis, _) = dominant_axis(&ca[0], &ca[1], &ca[2]);
        let tris = [(ia, va, ca), (ib, vb, cb)];
        for round in 0..2 {
            let (cut_tri, cv, cc) = tris[round];
            let (edge_tri, ev, ec) = tris[1 - round];
            for k in 0..3 {
                let (mut u, mut v) = (ev[k], ev[(k + 1) % 3]);
                let (mut pu, mut pv) = (ec[k], ec[(k + 1) % 3]);
                if u > v {
                    std::mem::swap(&mut u, &mut v);
                    std::mem::swap(&mut pu, &mut pv);
                }
                let (du, dv) = (drop_axis(&pu, axis), drop_axis(&pv, axis));
                let mut s = [0i32; 3];
                for i in 0..3 {
                    s[i] = if cv[i] == u || cv[i] == v {
                        0
                    } else {
                        orient2d(&du, &dv, &drop_axis(&cc[i], axis))
                    };
                }
                if (s[0] > 0 && s[1] > 0 && s[2] > 0) || (s[0] < 0 && s[1] < 0 && s[2] < 0) {
                    continue;
                }
                if s == [0, 0, 0] {
                    continue; // cannot happen for a non-degenerate triangle
                }
                let p = self.line_points(cv, cc, &s, Plane::Edge { u, v, pu, pv, axis: axis as u8 });
                let d = sub(&pv, &pu);
                let (i1, i2) = ((axis + 1) % 3, (axis + 2) % 3);
                let m = if d[i1].abs() >= d[i2].abs() { i1 } else { i2 };
                match self.isect(p, ([u, v], 2), m) {
                    Isect::None => {}
                    Isect::Point { id, .. } => {
                        self.add_point(cut_tri, id);
                        self.add_point(edge_tri, id);
                    }
                    Isect::Seg(lo, hi) => self.add_seg(cut_tri, edge_tri, lo, hi, false),
                }
            }
        }
    }

    /// Where the boundary of a triangle meets a plane, given the side of each
    /// corner: one or two points (corner ids or new edge points).
    fn line_points(&mut self, v: &[u32; 3], c: &[P3; 3], s: &[i32; 3], plane: Plane) -> ([u32; 2], usize) {
        let mut out = [NONE; 2];
        let mut n = 0;
        for i in 0..3 {
            if s[i] == 0 && n < 2 {
                out[n] = v[i];
                n += 1;
            }
        }
        for i in 0..3 {
            let j = (i + 1) % 3;
            if s[i] * s[j] < 0 {
                let id = self.edge_point(v[i], v[j], &c[i], &c[j], plane);
                if n < 2 {
                    out[n] = id;
                    n += 1;
                }
            }
        }
        (out, n)
    }

    /// The point where edge `u v` crosses `plane`.
    fn edge_point(&mut self, u: u32, v: u32, pu: &P3, pv: &P3, plane: Plane) -> u32 {
        let (u, v, pu, pv) = if u < v { (u, v, pu, pv) } else { (v, u, pv, pu) };
        let key = match plane {
            Plane::Tri { tri, .. } => (0u8, u, v, tri, NONE),
            Plane::Edge { u: eu, v: ev, axis, .. } => (1 + axis, u, v, eu, ev),
        };
        if let Some(&id) = self.cache.get(&key) {
            return id;
        }
        let pt = match plane {
            Plane::Tri { c, .. } => Pt::lpi(pu, pv, &c[0], &c[1], &c[2]),
            Plane::Edge { pu: a, pv: b, axis, .. } => {
                let k = axis as usize;
                let mut q = a;
                q[k] = if a[k].abs() < 1.0 { a[k] + 1.0 } else { a[k] * 2.0 };
                Pt::lpi(pu, pv, &a, &b, &q)
            }
        };
        let id = self.pts.len() as u32;
        self.pts.push(pt);
        self.cache.insert(key, id);
        id
    }

    fn cmp_line(&self, a: u32, b: u32, axis: usize) -> Ordering {
        if a == b {
            return Ordering::Equal;
        }
        let (p, q) = (&self.pts[a as usize], &self.pts[b as usize]);
        match cmp_coord(p, q, axis) {
            Ordering::Equal => cmp_lex(p, q),
            o => o,
        }
    }

    /// Intersection of two collinear intervals given by their end points.
    fn isect(&self, p: ([u32; 2], usize), q: ([u32; 2], usize), axis: usize) -> Isect {
        if p.1 == 0 || q.1 == 0 {
            return Isect::None;
        }
        let sort = |x: ([u32; 2], usize)| -> (u32, u32) {
            if x.1 == 1 {
                (x.0[0], x.0[0])
            } else if self.cmp_line(x.0[0], x.0[1], axis) == Ordering::Greater {
                (x.0[1], x.0[0])
            } else {
                (x.0[0], x.0[1])
            }
        };
        let (p0, p1) = sort(p);
        let (q0, q1) = sort(q);
        let prefer = |a: u32, b: u32, o: Ordering, want: Ordering| -> u32 {
            // Of two candidates pick the one on the `want` side; on a tie the
            // lower id (input vertices come first).
            if o == Ordering::Equal {
                a.min(b)
            } else if o == want {
                a
            } else {
                b
            }
        };
        let lo = prefer(p0, q0, self.cmp_line(p0, q0, axis), Ordering::Greater);
        let hi = prefer(p1, q1, self.cmp_line(p1, q1, axis), Ordering::Less);
        match self.cmp_line(lo, hi, axis) {
            Ordering::Greater => Isect::None,
            Ordering::Less => Isect::Seg(lo, hi),
            Ordering::Equal => Isect::Point { id: lo.min(hi) },
        }
    }

    fn cell_range(&mut self, id: u32) -> [(i64, i64); 3] {
        let inv = self.cell_inv;
        let f = |x: f64| -> i64 { (x * inv).floor() as i64 };
        let range = |p: &Pt| [0, 1, 2].map(|k| (f(p.iv[k].lo), f(p.iv[k].hi)));
        let mut r = range(&self.pts[id as usize]);
        if (0..3).any(|k| r[k].1 - r[k].0 > 1) {
            self.pts[id as usize].tighten();
            r = range(&self.pts[id as usize]);
        }
        // A tightened box is a few ulps wide: at most two cells per axis.
        for k in 0..3 {
            r[k].1 = r[k].1.min(r[k].0 + 3);
        }
        r
    }

    /// Gives equal points one id and rewrites the work lists. Call once,
    /// after all intersections are recorded.
    pub fn dedup(&mut self) {
        self.cache = FastMap::default();
        let n_explicit = self.xyz.len();
        let mut used = vec![false; self.pts.len()];
        for w in &self.works {
            for &t in &self.tris[w.tri as usize] {
                used[t as usize] = true;
            }
            for &p in w.pts.iter().chain(w.shared.iter().flat_map(|s| s.0.iter())) {
                used[p as usize] = true;
            }
        }
        let mut scale = 0.0f64;
        for (i, p) in self.xyz.iter().enumerate() {
            if used[i] {
                scale = scale.max(p[0].abs()).max(p[1].abs()).max(p[2].abs());
            }
        }
        let cell = (scale * (0.5f64).powi(24)).max(f64::MIN_POSITIVE * 1e30);
        self.cell_inv = 1.0 / cell;
        let mut canon: Vec<u32> = (0..self.pts.len() as u32).collect();
        let mut entries: Vec<([i64; 3], u32)> = Vec::new();
        for id in 0..self.pts.len() as u32 {
            if !used[id as usize] {
                continue;
            }
            let r = self.cell_range(id);
            for x in r[0].0..=r[0].1 {
                for y in r[1].0..=r[1].1 {
                    for z in r[2].0..=r[2].1 {
                        entries.push(([x, y, z], id));
                    }
                }
            }
        }
        entries.sort_unstable();
        let mut i = 0;
        while i < entries.len() {
            let mut j = i + 1;
            while j < entries.len() && entries[j].0 == entries[i].0 {
                j += 1;
            }
            for a in i..j {
                for b in a + 1..j {
                    let (x, y) = (entries[a].1, entries[b].1);
                    if (x as usize) < n_explicit && (y as usize) < n_explicit {
                        continue;
                    }
                    let (rx, ry) = (find(&mut canon, x), find(&mut canon, y));
                    if rx == ry {
                        continue;
                    }
                    if same_point(&self.pts[x as usize], &self.pts[y as usize]) {
                        let (lo, hi) = if rx < ry { (rx, ry) } else { (ry, rx) };
                        canon[hi as usize] = lo;
                    }
                }
            }
            i = j;
        }
        for id in 0..canon.len() as u32 {
            find(&mut canon, id);
        }
        // Keep the surviving points by cell, for points constructed later.
        self.cells = FastMap::default();
        for (cellkey, id) in entries {
            if canon[id as usize] == id {
                self.cells.entry(cellkey).or_default().push(id);
            }
        }
        for w in &mut self.works {
            for p in &mut w.pts {
                *p = canon[*p as usize];
            }
            w.pts.sort_unstable();
            w.pts.dedup();
            for sg in &mut w.shared {
                let (a, b) = (canon[sg.0[0] as usize], canon[sg.0[1] as usize]);
                sg.0 = if a < b { [a, b] } else { [b, a] };
            }
            w.shared.retain(|sg| sg.0[0] != sg.0[1]);
            // Distinct segments, in discovery order (it is spatially coherent).
            w.segs.clear();
            w.seg_hard.clear();
            let mut seen: FastMap<[u32; 2], u32> = FastMap::default();
            for s in &w.shared {
                let k = *seen.entry(s.0).or_insert_with(|| {
                    w.segs.push(s.0);
                    w.seg_hard.push(false);
                    (w.segs.len() - 1) as u32
                });
                w.seg_hard[k as usize] |= s.2;
            }
        }
    }

    /// The id of `pt`: an existing equal point, or a new one.
    fn intern(&mut self, pt: Pt) -> u32 {
        let id = self.pts.len() as u32;
        self.pts.push(pt);
        let r = self.cell_range(id);
        let mut found = None;
        'search: for x in r[0].0..=r[0].1 {
            for y in r[1].0..=r[1].1 {
                for z in r[2].0..=r[2].1 {
                    if let Some(list) = self.cells.get(&[x, y, z]) {
                        for &other in list {
                            if same_point(&self.pts[id as usize], &self.pts[other as usize]) {
                                found = Some(other);
                                break 'search;
                            }
                        }
                    }
                }
            }
        }
        if let Some(other) = found {
            self.pts.pop();
            return other;
        }
        for x in r[0].0..=r[0].1 {
            for y in r[1].0..=r[1].1 {
                for z in r[2].0..=r[2].1 {
                    self.cells.entry([x, y, z]).or_default().push(id);
                }
            }
        }
        id
    }

    /// The point where segments `p q` and `r s`, which cross properly in a
    /// common plane, meet. `axis` is a projection axis of that plane.
    fn cross_point(&mut self, p: u32, q: u32, r: u32, s: u32, axis: usize) -> u32 {
        let (i, j) = ((axis + 1) % 3, (axis + 2) % 3);
        let pt = {
            let (hp, hq, hr, hs) = (
                self.pts[p as usize].hom(),
                self.pts[q as usize].hom(),
                self.pts[r as usize].hom(),
                self.pts[s as usize].hom(),
            );
            // Differences scaled by the product of the two weights.
            let diff = |a: &crate::predicates::Hom, b: &crate::predicates::Hom| -> [Big; 3] {
                [0, 1, 2].map(|k| a.x[k].mul(&b.w).sub(&b.x[k].mul(&a.w)))
            };
            let qp = diff(hq, hp);
            let sr = diff(hs, hr);
            let rp = diff(hr, hp);
            let cross2 = |a: &[Big; 3], b: &[Big; 3]| a[i].mul(&b[j]).sub(&a[j].mul(&b[i]));
            let n = cross2(&rp, &sr).mul(&hq.w);
            let d = cross2(&qp, &sr).mul(&hr.w);
            let wq_d = hq.w.mul(&d);
            let x = [0, 1, 2].map(|k| hp.x[k].mul(&wq_d).add(&n.mul(&qp[k])));
            Pt::from_hom(x, hp.w.mul(&wq_d))
        };
        self.intern(pt)
    }

    /// Subdivides every touched triangle and returns the faces of the whole
    /// soup: untouched triangles first, in order, then pieces.
    pub fn faces(&mut self) -> Result<Vec<Face>, ArrError> {
        let mut out = Vec::with_capacity(self.tris.len() + 8 * self.works.len());
        for (t, v) in self.tris.iter().enumerate() {
            if self.work_of[t] == NONE {
                out.push(Face { v: *v, c: [false; 3], tri: t as u32 });
            }
        }
        let mut works = std::mem::take(&mut self.works);
        let mut pieces: Vec<Vec<Face>> = Vec::with_capacity(works.len());
        // Vertices that came to lie inside a shared segment, with the
        // triangles that must receive them too. Empty for valid solids.
        let mut late: Vec<(u32, u32)> = Vec::new();
        for w in &works {
            pieces.push(self.subdivide(w, &mut late)?);
        }
        let mut rounds = 0;
        while !late.is_empty() {
            rounds += 1;
            if rounds > 1000 {
                return Err(ArrError::Cdt { tri: late[0].0, err: CdtError::Internal("crossing points keep appearing") });
            }
            late.sort_unstable();
            late.dedup();
            let mut redo: Vec<u32> = Vec::new();
            for &(tri, p) in &late {
                let wi = self.work_of[tri as usize];
                let w = &mut works[wi as usize];
                if !w.pts.contains(&p) && !self.tris[tri as usize].contains(&p) {
                    w.pts.push(p);
                    if redo.last() != Some(&wi) {
                        redo.push(wi);
                    }
                }
            }
            late.clear();
            for wi in redo {
                pieces[wi as usize] = self.subdivide(&works[wi as usize], &mut late)?;
            }
        }
        for p in pieces {
            out.extend(p);
        }
        self.works = works;
        Ok(out)
    }

    /// Triangulates one touched triangle. Vertices that end up strictly
    /// inside a constraint segment are reported in `late`, paired with every
    /// triangle of the other group whose shared segment contains them.
    fn subdivide(&mut self, w: &Work, late: &mut Vec<(u32, u32)>) -> Result<Vec<Face>, ArrError> {
        let v = self.tris[w.tri as usize];
        if w.segs.is_empty() && w.pts.is_empty() {
            return Ok(vec![Face { v, c: [false; 3], tri: w.tri }]);
        }
        let c = v.map(|i| self.xyz[i as usize]);
        let (axis, sign) = dominant_axis(&c[0], &c[1], &c[2]);
        let wrap = |err: CdtError| ArrError::Cdt { tri: w.tri, err };
        let mut cdt = Cdt::new(v);
        for (si, sg) in w.segs.iter().enumerate() {
            let mut guard = 0;
            loop {
                let res = {
                    let pts = &self.pts;
                    let orient = move |a: u32, b: u32, c: u32| -> i32 {
                        sign * orient2d_pt(&pts[a as usize], &pts[b as usize], &pts[c as usize], axis)
                    };
                    cdt.insert_point(sg[0], &orient)
                        .and_then(|_| cdt.insert_point(sg[1], &orient))
                        .and_then(|_| cdt.insert_segment(sg[0], sg[1], si as u32, &orient))
                };
                match res {
                    Ok(()) => break,
                    Err(CdtError::Crossing { edge_seg, .. }) if guard < 100_000 => {
                        // Two constraints cross: this triangle and two of the
                        // other group's meet in a point. Add it and try
                        // again. The point is defined from the two whole
                        // segments, so its exact form does not depend on
                        // earlier crossings.
                        guard += 1;
                        let other = w.segs[edge_seg as usize];
                        let x = self.cross_point(sg[0], sg[1], other[0], other[1], axis);
                        let pts = &self.pts;
                        let orient = move |a: u32, b: u32, c: u32| -> i32 {
                            sign * orient2d_pt(&pts[a as usize], &pts[b as usize], &pts[c as usize], axis)
                        };
                        cdt.insert_point(x, &orient).map_err(wrap)?;
                    }
                    Err(e) => return Err(wrap(e)),
                }
            }
        }
        let pts = &self.pts;
        let orient = move |a: u32, b: u32, c: u32| -> i32 {
            sign * orient2d_pt(&pts[a as usize], &pts[b as usize], &pts[c as usize], axis)
        };
        for &p in &w.pts {
            cdt.insert_boundary_point(p, &orient).map_err(wrap)?;
        }
        // Conformity: a vertex strictly inside a constraint segment must also
        // exist in the other triangles the segment is shared with. That only
        // happens when segments cross or overlap, which valid solids do not
        // produce.
        let mut inner: Vec<(u32, u32)> = Vec::new(); // (segment, vertex)
        let mut mids: Vec<u32> = Vec::new();
        // The edges that segments of triangles of other planes run along.
        let mut hard: Vec<(u32, u32)> = Vec::new();
        for (si, sg) in w.segs.iter().enumerate() {
            mids.clear();
            cdt.segment_vertices(sg[0], sg[1], si as u32, &orient, &mut mids).map_err(wrap)?;
            inner.extend(mids.iter().map(|&x| (si as u32, x)));
            if w.seg_hard[si] {
                let mut prev = sg[0];
                for &x in mids.iter().chain(std::iter::once(&sg[1])) {
                    hard.push((prev.min(x), prev.max(x)));
                    prev = x;
                }
            }
        }
        hard.sort_unstable();
        if !inner.is_empty() {
            let mut index: FastMap<[u32; 2], u32> = FastMap::default();
            for (si, sg) in w.segs.iter().enumerate() {
                index.insert(*sg, si as u32);
            }
            for s in &w.shared {
                let si = index[&s.0];
                let from = inner.partition_point(|e| e.0 < si);
                for e in inner[from..].iter().take_while(|e| e.0 == si) {
                    late.push((s.1, e.1));
                }
            }
        }
        let tris = cdt.finish();
        Ok(tris
            .into_iter()
            .map(|t| {
                let mut c = [false; 3];
                for k in 0..3 {
                    let (a, b) = (t.v[k], t.v[(k + 1) % 3]);
                    c[k] = t.c[k] != crate::cdt::NONE && hard.binary_search(&(a.min(b), a.max(b))).is_ok();
                }
                Face { v: t.v, c, tri: w.tri }
            })
            .collect())
    }
}

fn find(canon: &mut [u32], mut x: u32) -> u32 {
    let mut r = x;
    while canon[r as usize] != r {
        r = canon[r as usize];
    }
    while canon[x as usize] != r {
        let next = canon[x as usize];
        canon[x as usize] = r;
        x = next;
    }
    r
}

#[inline]
pub(crate) fn sub(a: &P3, b: &P3) -> P3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

#[inline]
pub(crate) fn cross(u: &P3, v: &P3) -> P3 {
    [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]]
}

#[inline]
fn max_axis(d: &P3) -> usize {
    let a = [d[0].abs(), d[1].abs(), d[2].abs()];
    if a[0] >= a[1] && a[0] >= a[2] {
        0
    } else if a[1] >= a[2] {
        1
    } else {
        2
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one(t: [P3; 3]) -> Mesh {
        Mesh { verts: t.to_vec(), tris: vec![[0, 1, 2]], src: vec![0] }
    }

    /// A corner of one triangle touches the middle of an edge of another,
    /// and that whole edge lies in the first triangle's plane. The corner
    /// must become a vertex of the second triangle: its neighbour across
    /// the edge (in the first one's plane) is split there, and a missing
    /// vertex on this side would leave the two not sharing the edge. (This
    /// was skipped once, and a union of a solid with a copy of itself moved
    /// by one unit in the last place came out open.)
    #[test]
    fn corner_touching_an_edge_from_its_plane_splits_the_edge() {
        let wall = one([[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]]);
        let floor = one([[0.5, 0.0, 0.0], [0.7, 0.5, 0.0], [0.3, 0.5, 0.0]]);
        for swap in [false, true] {
            let (a, b) = if swap { (&floor, &wall) } else { (&wall, &floor) };
            let mut soup = Soup::new([a, b], [&[0], &[0]]);
            soup.intersect_pairs(&[(0, 1)]);
            soup.dedup();
            let faces = soup.faces().unwrap();
            let wall_tri = if swap { 1 } else { 0 };
            let pieces: Vec<&Face> = faces.iter().filter(|f| f.tri == wall_tri).collect();
            assert_eq!(pieces.len(), 2, "the wall is split at the touching corner");
            assert_eq!(faces.len(), 3, "the floor stays whole");
            let touch = soup.xyz.iter().position(|p| *p == [0.5, 0.0, 0.0]).unwrap() as u32;
            assert!(pieces.iter().all(|f| f.v.contains(&touch)));
        }
    }
}
