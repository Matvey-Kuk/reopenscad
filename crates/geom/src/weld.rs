//! Makes what nearly coincides between two operands coincide exactly.
//!
//! Two solids that a design puts face to face seldom have the same
//! numbers there: one was turned by 72 degrees and the other by twice 36,
//! one height was written `2.4` and the other `70.4 - 68`. Their faces
//! are then a few units in the last place apart, and an exact kernel
//! would faithfully build the skin, or the gap, between them. So before
//! two operands are combined, their vertices that lie within the
//! [tolerance](WELD) of each other's vertices, edges and faces are
//! welded:
//!
//! - vertices of the two within the tolerance of each other are put at
//!   one place: all that are so linked, directly or through others (a
//!   vertex of one solid can link two of the other), go to the place
//!   among theirs that sorts first;
//! - a vertex of one within the tolerance of an edge of the other, or
//!   exactly on it: the edge gets a vertex at exactly that place;
//! - two edges passing within the tolerance of each other: both get a
//!   vertex at one place between them (edges that only divide a flat face
//!   into triangles take no part: the face is divided anew anyway);
//! - a vertex of one within the tolerance of the inside of a triangle of
//!   the other, or exactly in it: the triangle gets a vertex at exactly
//!   that place;
//! - an edge of one that then joins two vertices of a flat face of the
//!   other becomes an edge of that face too;
//! - the triangles of every flat face that took part are then brought
//!   into their standard arrangement (see `tidy`), in both solids alike.
//!
//! Faces that coincided within the tolerance then have the same vertices
//! and, where they cover each other, the same triangles, and the kernel's
//! rule for coincident faces applies to them as it does to faces that
//! were equal to begin with. Where a corner or an edge of one solid rests
//! on a face of the other, the face has that corner or edge too, so that
//! the result can touch itself there in vertices and edges it has, and
//! nowhere else.
//!
//! The rule is one rule: nearer than the [tolerance](tolerance) means
//! the same place, whatever the orientation of the faces and whether or
//! not the coordinates are near zero. The tolerance goes by the extent
//! of the two solids, not by their distance from the origin.
//!
//! This is the one tolerance in the kernel that moves anything: no vertex
//! moves by more than it, and nothing farther apart than it is ever made
//! one. Welding is all done before the arrangement, on the operands; the
//! arrangement itself stays exact. A weld that would leave an operand
//! invalid or passing through itself is not made (see `boolean`).
//!
//! The caller must give the kernel the chance: two solids whose boxes
//! are a hair apart do not overlap, and still belong together. Whoever
//! sorts solids by their boxes before combining them asks
//! [`bounds_near`], not whether the boxes overlap.

use crate::bvh::{tri_box, Aabb, Bvh};
use crate::hash::FastMap;
use crate::mesh::Mesh;
use crate::predicates::{dominant_axis, drop_axis, orient2d, orient3d, P3};

/// The welding tolerance, as a fraction of the extent of the two operands
/// (see [`tolerance`]): a billionth. For a part 100 mm across that is a
/// tenth of a nanometre, far below anything a design means, and a few
/// hundred thousand times the rounding of its coordinates.
pub const WELD: f64 = 1e-9;

/// The tolerance for two solids whose boxes are these, as a length: a
/// billionth ([`WELD`]) of the diagonal of the box around both, and at
/// least 8 units in the last place of their largest coordinate (below
/// that, coordinates cannot tell two places apart anyway). It goes by the
/// extent of the solids, not by where they are: a part built a kilometre
/// from the origin keeps the features it would have at the origin, as far
/// as its coordinates can still hold them.
pub fn tolerance(a: &Aabb, b: &Aabb) -> f64 {
    let mut largest = 0.0f64;
    for k in 0..3 {
        largest = largest.max(a.0[k].abs()).max(a.1[k].abs()).max(b.0[k].abs()).max(b.1[k].abs());
    }
    let mut diag = 0.0f64;
    if largest > 0.0 {
        let mut s = 0.0;
        for k in 0..3 {
            let (lo, hi) = (a.0[k].min(b.0[k]), a.1[k].max(b.1[k]));
            // (Halved: the difference of two of the largest numbers must
            // not overflow.)
            let w = (hi / 2.0 - lo / 2.0) / largest;
            s += w * w;
        }
        diag = 2.0 * s.sqrt() * largest;
    }
    (WELD * diag).max(8.0 * f64::EPSILON * largest)
}

/// Whether two solids with these boxes can come within the
/// [tolerance](tolerance) of each other, and so must be combined by the
/// kernel and not merely put side by side: solids a hair apart are meant
/// to touch.
pub fn bounds_near(a: &Aabb, b: &Aabb) -> bool {
    let pad = 2.0 * tolerance(a, b);
    (0..3).all(|k| a.0[k] - pad <= b.1[k] && b.0[k] - pad <= a.1[k])
}

pub(crate) struct Welded {
    pub a: Mesh,
    pub b: Mesh,
    /// Per triangle of the welded operands, whether welding made or
    /// changed it.
    pub touched: [Vec<bool>; 2],
}

fn sub(a: &P3, b: &P3) -> P3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn cross(u: &P3, v: &P3) -> P3 {
    [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]]
}
fn dot(u: &P3, v: &P3) -> f64 {
    u[0] * v[0] + u[1] * v[1] + u[2] * v[2]
}
fn norm(u: &P3) -> f64 {
    dot(u, u).sqrt()
}

/// Lengths are measured in units of the largest coordinate.
struct Scale {
    unit: f64,
    tol: f64,
}

impl Scale {
    fn rel(&self, a: &P3, b: &P3) -> P3 {
        let d = sub(a, b);
        [d[0] * self.unit, d[1] * self.unit, d[2] * self.unit]
    }
    fn dist(&self, a: &P3, b: &P3) -> f64 {
        norm(&self.rel(a, b))
    }
    /// The place along `x y` (0 at `x`, 1 at `y`) nearest to `p`, kept
    /// within the segment, and how far `p` is from it.
    fn on_segment(&self, p: &P3, x: &P3, y: &P3) -> (f64, f64) {
        let (e, d) = (self.rel(y, x), self.rel(p, x));
        let ee = dot(&e, &e);
        if !(ee > 0.0) {
            return (0.0, norm(&d));
        }
        let t = (dot(&d, &e) / ee).clamp(0.0, 1.0);
        (t, norm(&[d[0] - t * e[0], d[1] - t * e[1], d[2] - t * e[2]]))
    }
    /// How far `p` is from the plane of the triangle; `None` for a
    /// triangle too thin to have one.
    fn off_plane(&self, p: &P3, t: &[P3; 3]) -> Option<f64> {
        let (u, v) = (self.rel(&t[1], &t[0]), self.rel(&t[2], &t[0]));
        let n = cross(&u, &v);
        let len = norm(&n);
        let longest = norm(&u).max(norm(&v)).max(norm(&self.rel(&t[2], &t[1])));
        if !(len > 4.0 * self.tol * longest) {
            return None;
        }
        Some(dot(&n, &self.rel(p, &t[0])) / len)
    }
    /// The nearest places of two segments to each other (along each, 0
    /// to 1) and their distance.
    fn between(&self, p1: &P3, q1: &P3, p2: &P3, q2: &P3) -> (f64, f64, f64) {
        let (d1, d2, r) = (self.rel(q1, p1), self.rel(q2, p2), self.rel(p1, p2));
        let (a, e, f) = (dot(&d1, &d1), dot(&d2, &d2), dot(&d2, &r));
        let (s, t);
        if !(a > 0.0) || !(e > 0.0) {
            return (0.0, 0.0, f64::INFINITY);
        }
        let c = dot(&d1, &r);
        let b = dot(&d1, &d2);
        let den = a * e - b * b;
        let mut s0 = if den > 0.0 { ((b * f - c * e) / den).clamp(0.0, 1.0) } else { 0.0 };
        let mut t0 = (b * s0 + f) / e;
        if t0 < 0.0 {
            t0 = 0.0;
            s0 = (-c / a).clamp(0.0, 1.0);
        } else if t0 > 1.0 {
            t0 = 1.0;
            s0 = ((b - c) / a).clamp(0.0, 1.0);
        }
        s = s0;
        t = t0;
        let gap = [r[0] + s * d1[0] - t * d2[0], r[1] + s * d1[1] - t * d2[1], r[2] + s * d1[2] - t * d2[2]];
        (s, t, norm(&gap))
    }
}

fn bits(p: &P3) -> [u64; 3] {
    // Zero has one spelling.
    p.map(|c| (c + 0.0).to_bits())
}

/// What is to be added to one mesh.
#[derive(Default)]
struct Events {
    /// Per edge (lower vertex first): places along it from the lower
    /// vertex, and the point to put there.
    edge: FastMap<(u32, u32), Vec<(f64, P3)>>,
    /// Per triangle: points to put inside it.
    face: FastMap<u32, Vec<P3>>,
}

impl Events {
    fn on_edge(&mut self, x: u32, y: u32, t: f64, p: P3) {
        let (key, t) = if x < y { ((x, y), t) } else { ((y, x), 1.0 - t) };
        self.edge.entry(key).or_default().push((t, p));
    }
    fn is_empty(&self) -> bool {
        self.edge.is_empty() && self.face.is_empty()
    }
}

/// The operands with what nearly coincides made to coincide, or `None`
/// when nothing does (or welding is not possible). `size` is the largest
/// coordinate of the two.
///
/// What touches exactly (a vertex of one exactly on an edge or in a face
/// of the other, two edges that cross in a point) needs no welding for
/// the arrangement's sake. It is given common vertices and edges all the
/// same: solids that only touch there, and are not cut by each other,
/// then share those instead of lying against each other unconnected.
pub(crate) fn weld(a: &Mesh, b: &Mesh, size: f64, frac: f64) -> Option<Welded> {
    if !(size > 0.0) || !size.is_finite() {
        return None;
    }
    let sc = Scale { unit: 1.0 / size, tol: frac };
    let pad = 2.0 * frac * size;
    // Pairs of triangles, one of each, that come near each other.
    let (bb_lo, bb_hi) = b.bounds()?;
    let boxes_b: Vec<Aabb> = (0..b.tris.len()).map(|t| tri_box(&b.tri(t))).collect();
    let bvh = Bvh::build(&boxes_b);
    // With each pair, whether a corner of one comes near the other's plane
    // (else only their edges can come near each other).
    let mut pairs: Vec<(u32, u32, bool)> = Vec::new();
    let code = crate::bvh::beyond(&a.verts, &bb_lo, &bb_hi, pad);
    let near_b: Vec<u32> = (0..a.tris.len() as u32)
        .filter(|&ta| {
            let t = &a.tris[ta as usize];
            code[t[0] as usize] & code[t[1] as usize] & code[t[2] as usize] == 0
        })
        .collect();
    // Triangles that both meshes have, corner for corner (where there are
    // many: surfaces that coincide already). Two of them, one of each
    // mesh, are as near each other as two triangles of one mesh are, and
    // that is not the weld's affair.
    let key = |c: &[P3; 3]| -> [[u64; 3]; 3] {
        let mut k = c.map(|p| bits(&p));
        k.sort_unstable();
        k
    };
    let mut twin = [Vec::new(), Vec::new()];
    if near_b.len() >= 256 {
        let mut have: FastMap<[[u64; 3]; 3], u32> = FastMap::default();
        for &ta in &near_b {
            have.insert(key(&a.tri(ta as usize)), ta);
        }
        twin = [vec![false; a.tris.len()], vec![false; b.tris.len()]];
        for tb in 0..b.tris.len() {
            if let Some(&ta) = have.get(&key(&b.tri(tb))) {
                twin[0][ta as usize] = true;
                twin[1][tb] = true;
            }
        }
    }
    for ta in near_b {
        let ta = ta as usize;
        let ca = a.tri(ta);
        let (lo, hi) = tri_box(&ca);
        let q = ([lo[0] - pad, lo[1] - pad, lo[2] - pad], [hi[0] + pad, hi[1] + pad, hi[2] + pad]);
        let twin_a = !twin[0].is_empty() && twin[0][ta];
        // (What is all farther from this triangle's plane than
        // `may_weld` asks for, on one side, is not looked at one by
        // one.)
        let slab = crate::bvh::Slab::of(&ca, sc.unit, 2.0 * sc.tol);
        bvh.query_near(&q, slab.as_ref(), |tb| {
            if (twin_a && twin[1][tb as usize]) || !crate::bvh::boxes_overlap(&q, &boxes_b[tb as usize]) {
                return;
            }
            let cb = b.tri(tb as usize);
            if let (Some(x), Some(y)) = (may_weld(&sc, &ca, &cb), may_weld(&sc, &cb, &ca)) {
                pairs.push((ta as u32, tb, x || y));
            }
        });
    }
    if pairs.is_empty() {
        return None;
    }
    let mut m = [a.clone(), b.clone()];
    let mut moved = [vec![false; a.verts.len()], vec![false; b.verts.len()]];
    let mut changed = false;

    // 1. Vertex to vertex. Vertices of the two meshes within the tolerance
    // of each other are at one place: all that are so linked (a vertex of
    // one mesh can link two of the other) go to the place among theirs
    // that sorts first. A group in which two vertices of one mesh are
    // corners of one triangle is left alone (the triangle would vanish).
    {
        // Links, and the groups they make. Vertices of `b` are numbered
        // after those of `a`.
        let na = a.verts.len() as u32;
        let mut root: FastMap<u32, u32> = FastMap::default();
        fn find(root: &mut FastMap<u32, u32>, mut v: u32) -> u32 {
            loop {
                let r = *root.entry(v).or_insert(v);
                if r == v {
                    return v;
                }
                v = r;
            }
        }
        let mut linked = false;
        for &(ta, tb, near) in &pairs {
            if !near {
                continue;
            }
            for &va in &a.tris[ta as usize] {
                for &vb in &b.tris[tb as usize] {
                    let (pa, pb) = (&a.verts[va as usize], &b.verts[vb as usize]);
                    let exact = bits(pa) == bits(pb);
                    if exact || sc.dist(pa, pb) <= sc.tol {
                        let (x, y) = (find(&mut root, va), find(&mut root, na + vb));
                        if x != y {
                            // (The smaller number stays: any order of
                            // the pairs gives the same groups.)
                            root.insert(x.max(y), x.min(y));
                        }
                        linked |= !exact;
                    }
                }
            }
        }
        if linked {
            let mut members: Vec<u32> = root.keys().copied().collect();
            members.sort_unstable();
            // Per vertex its group, and per group the place it goes to.
            let mut group = [vec![u32::MAX; a.verts.len()], vec![u32::MAX; b.verts.len()]];
            let mut place: FastMap<u32, P3> = FastMap::default();
            for &v in &members {
                let g = find(&mut root, v);
                let (side, i) = if v < na { (0, v as usize) } else { (1, (v - na) as usize) };
                group[side][i] = g;
                let p = m[side].verts[i];
                let e = place.entry(g).or_insert(p);
                if p.partial_cmp(e) == Some(std::cmp::Ordering::Less) {
                    *e = p;
                }
            }
            let mut bad: FastMap<u32, ()> = FastMap::default();
            for side in 0..2 {
                for t in &m[side].tris {
                    let g = t.map(|v| group[side][v as usize]);
                    for k in 0..3 {
                        if g[k] != u32::MAX && g[k] == g[(k + 1) % 3] {
                            bad.insert(g[k], ());
                        }
                    }
                }
            }
            for &v in &members {
                let (side, i) = if v < na { (0, v as usize) } else { (1, (v - na) as usize) };
                let g = group[side][i];
                if bad.contains_key(&g) {
                    continue;
                }
                let p = place[&g];
                if bits(&p) != bits(&m[side].verts[i]) {
                    m[side].verts[i] = p;
                    moved[side][i] = true;
                    changed = true;
                }
            }
        }
    }

    // 2. Vertices near edges and faces of the other mesh, and edges near
    // edges.
    let mut ev = [Events::default(), Events::default()];
    #[allow(clippy::type_complexity)]
    let mut nearest: [FastMap<[u64; 3], (f64, (u32, u32), f64, P3)>; 2] = [FastMap::default(), FastMap::default()];
    let mut flat = [vec![false; a.verts.len()], vec![false; b.verts.len()]];
    let mut crossed: FastMap<((u32, u32), (u32, u32)), ()> = FastMap::default();
    // The edges inside flat faces (see `soft_edges`): they take no part in
    // the welding of edge to edge.
    let soft = [soft_edges(&sc, &m[0], pairs.iter().map(|p| p.0)), soft_edges(&sc, &m[1], pairs.iter().map(|p| p.1))];
    for &(ta, tb, near) in &pairs {
        let t = [ta, tb];
        let ids = [m[0].tris[ta as usize], m[1].tris[tb as usize]];
        let c = [ids[0].map(|v| m[0].verts[v as usize]), ids[1].map(|v| m[1].verts[v as usize])];
        // The same triangle in both: they coincide already.
        if c[0].iter().all(|p| c[1].iter().any(|q| bits(p) == bits(q))) {
            continue;
        }
        for side in 0..2 {
            if !near {
                break;
            }
            let other = 1 - side;
            let mut on = 0;
            // Whether anything here is near without being exactly so
            // (what is exactly in a plane or on a line is the
            // arrangement's affair, and needs nothing).
            let mut inexact = false;
            for (corner, p) in c[side].iter().enumerate() {
                // At a vertex of the other triangle: nothing to do.
                if c[other].iter().any(|q| bits(p) == bits(q)) {
                    on += 1;
                    continue;
                }
                if c[other].iter().any(|q| sc.dist(p, q) <= sc.tol) {
                    on += 1;
                    inexact = true;
                    continue;
                }
                let Some(h) = sc.off_plane(p, &c[other]) else { continue };
                if h.abs() > sc.tol {
                    continue;
                }
                on += 1;
                let in_plane = orient3d(&c[other][0], &c[other][1], &c[other][2], p) == 0;
                inexact |= !in_plane;
                let mut at_edge = false;
                let mut outside = false;
                for k in 0..3 {
                    let (x, y) = (&c[other][k], &c[other][(k + 1) % 3]);
                    let (s, d) = sc.on_segment(p, x, y);
                    if d <= sc.tol {
                        at_edge = true;
                        if sc.dist(p, x) > sc.tol && sc.dist(p, y) > sc.tol {
                            inexact = true;
                            // (Marked: an edge of this mesh between two
                            // such vertices becomes an edge of the other
                            // mesh too, below.)
                            flat[side][ids[side][corner] as usize] = true;
                            // On the nearest edge only, should it be near
                            // several.
                            let (i, j) = (ids[other][k], ids[other][(k + 1) % 3]);
                            let (key, s) = if i < j { ((i, j), s) } else { ((j, i), 1.0 - s) };
                            let e = nearest[other].entry(bits(p)).or_insert((d, key, s, *p));
                            if (d, key) < (e.0, e.1) {
                                *e = (d, key, s, *p);
                            }
                        }
                    }
                }
                if at_edge {
                    continue;
                }
                // Inside, seen along the triangle's plane?
                let n = cross(&sc.rel(&c[other][1], &c[other][0]), &sc.rel(&c[other][2], &c[other][0]));
                for k in 0..3 {
                    let (x, y) = (&c[other][k], &c[other][(k + 1) % 3]);
                    if dot(&cross(&sc.rel(y, x), &sc.rel(p, x)), &n) <= 0.0 {
                        outside = true;
                    }
                }
                if !outside {
                    ev[other].face.entry(t[other]).or_default().push(*p);
                    flat[side][ids[side][corner] as usize] = true;
                }
            }
            // A triangle lying in the other's plane: its face takes part
            // in the standard arrangement.
            if on == 3 && inexact && overlap(&c[side], &c[other]) {
                for &v in &ids[side] {
                    flat[side][v as usize] = true;
                }
                for &v in &ids[other] {
                    flat[other][v as usize] = true;
                }
            }
        }
        // Edge to edge. Only edges that come within the tolerance of the
        // other triangle's plane can be that near one of its edges.
        let height = |side: usize| -> [f64; 3] {
            let o = &c[1 - side];
            let n = cross(&sc.rel(&o[1], &o[0]), &sc.rel(&o[2], &o[0]));
            let len = norm(&n);
            if !(len > 0.0) {
                return [0.0; 3];
            }
            [0, 1, 2].map(|k| dot(&n, &sc.rel(&c[side][k], &o[0])) / len)
        };
        let (ha, hb) = (height(0), height(1));
        let far = |h: &[f64; 3], i: usize| (h[i] > sc.tol && h[(i + 1) % 3] > sc.tol) || (h[i] < -sc.tol && h[(i + 1) % 3] < -sc.tol);
        for i in 0..3 {
            if far(&ha, i) {
                continue;
            }
            let (x1, y1) = (ids[0][i], ids[0][(i + 1) % 3]);
            if soft[0].contains_key(&(x1.min(y1), x1.max(y1))) {
                continue;
            }
            let (p1, q1) = (&c[0][i], &c[0][(i + 1) % 3]);
            for j in 0..3 {
                if far(&hb, j) {
                    continue;
                }
                let (x2, y2) = (ids[1][j], ids[1][(j + 1) % 3]);
                if soft[1].contains_key(&(x2.min(y2), x2.max(y2))) {
                    continue;
                }
                let (p2, q2) = (&c[1][j], &c[1][(j + 1) % 3]);
                // Apart along an axis?
                if (0..3).any(|k| p1[k].min(q1[k]) - pad > p2[k].max(q2[k]) || p2[k].min(q2[k]) - pad > p1[k].max(q1[k])) {
                    continue;
                }
                // An edge that goes clean through the other's plane can
                // be near the other's edge only where it goes through.
                let (h0, h1) = (ha[i], ha[(i + 1) % 3]);
                if h0 * h1 < 0.0 && h0.abs() > sc.tol && h1.abs() > sc.tol {
                    let w = h0 / (h0 - h1);
                    let x = [0, 1, 2].map(|k| p1[k] + w * (q1[k] - p1[k]));
                    if sc.on_segment(&x, p2, q2).1 > 4.0 * sc.tol {
                        continue;
                    }
                }
                let (s, u, d) = sc.between(p1, q1, p2, q2);
                if !(d <= sc.tol) {
                    continue;
                }
                // An end of one at the other: that is the vertex's affair.
                if [p1, q1].iter().any(|p| sc.on_segment(p, p2, q2).1 <= sc.tol) || [p2, q2].iter().any(|p| sc.on_segment(p, p1, q1).1 <= sc.tol) {
                    continue;
                }
                let key = ((x1.min(y1), x1.max(y1)), (x2.min(y2), x2.max(y2)));
                if crossed.insert(key, ()).is_some() {
                    continue;
                }
                // One point between them, the same whichever way round
                // the edges are given.
                let (lo1, hi1, s) = if x1 < y1 { (p1, q1, s) } else { (q1, p1, 1.0 - s) };
                let (lo2, hi2, u) = if x2 < y2 { (p2, q2, u) } else { (q2, p2, 1.0 - u) };
                let mut p = [0.0; 3];
                for k in 0..3 {
                    let c1 = lo1[k] + s * (hi1[k] - lo1[k]);
                    let c2 = lo2[k] + u * (hi2[k] - lo2[k]);
                    p[k] = 0.5 * c1 + 0.5 * c2;
                }
                if [lo1, hi1, lo2, hi2].iter().any(|q| sc.dist(&p, q) <= sc.tol) {
                    continue;
                }
                ev[0].on_edge(x1.min(y1), x1.max(y1), s, p);
                ev[1].on_edge(x2.min(y2), x2.max(y2), u, p);
            }
        }
    }
    for side in 0..2 {
        let mut list: Vec<_> = nearest[side].values().copied().collect();
        list.sort_by(|p, q| (p.1, p.2, p.3).partial_cmp(&(q.1, q.2, q.3)).unwrap_or(std::cmp::Ordering::Equal));
        for (_, key, s, p) in list {
            ev[side].face.retain(|_, points| {
                points.retain(|q| bits(q) != bits(&p));
                !points.is_empty()
            });
            ev[side].on_edge(key.0, key.1, s, p);
        }
    }
    let mut touched = [vec![false; a.tris.len()], vec![false; b.tris.len()]];
    for side in 0..2 {
        for (i, t) in m[side].tris.iter().enumerate() {
            if t.iter().any(|&v| moved[side][v as usize]) {
                touched[side][i] = true;
            }
        }
        if !ev[side].is_empty() {
            let (tris, src, mark, near) = split(&sc, &mut m[side], &ev[side], &touched[side], &flat[side])?;
            m[side].tris = tris;
            m[side].src = src;
            touched[side] = mark;
            flat[side] = near;
            changed = true;
        }
        flat[side].resize(m[side].verts.len(), false);
    }

    // 3. The same edges, and the same triangles, on the flat faces that
    // lie in each other.
    if flat[0].iter().any(|&f| f) && flat[1].iter().any(|&f| f) {
        // A vertex that takes part in one mesh takes part in the other,
        // wherever that has a vertex at the same place (it may have
        // several: where it touches itself): else a face of one would be
        // arranged anew and the same face of the other left as it was.
        for side in 0..2 {
            let other = 1 - side;
            let mut places: FastMap<[u64; 3], ()> = FastMap::default();
            for (v, p) in m[side].verts.iter().enumerate() {
                if flat[side][v] {
                    places.insert(bits(p), ());
                }
            }
            // (Only vertices of triangles near the first mesh can be at
            // such a place.)
            let near = [a, b][other];
            for &(ta, tb, _) in &pairs {
                for &v in &near.tris[[ta, tb][other] as usize] {
                    if !flat[other][v as usize] && places.contains_key(&bits(&m[other].verts[v as usize])) {
                        flat[other][v as usize] = true;
                    }
                }
            }
        }
        // The edges of each that bound its flat faces, as edges of the
        // other where both ends are vertices of the other.
        let mut wanted: [Vec<(u32, u32)>; 2] = [Vec::new(), Vec::new()];
        for side in 0..2 {
            let other = 1 - side;
            // (The other may have several vertices at one place, where
            // it touches itself: the edge is wanted between each two of
            // them; it can be made only where both are in one face.)
            let mut at: FastMap<[u64; 3], Vec<u32>> = FastMap::default();
            for (v, p) in m[other].verts.iter().enumerate() {
                if flat[other][v] {
                    at.entry(bits(p)).or_default().push(v as u32);
                }
            }
            for (x, y) in crate::tidy::fixed_edges(&m[side], &flat[side], size, frac) {
                if let (Some(xs), Some(ys)) = (at.get(&bits(&m[side].verts[x as usize])), at.get(&bits(&m[side].verts[y as usize]))) {
                    for &ox in xs {
                        for &oy in ys {
                            wanted[other].push((ox.min(oy), ox.max(oy)));
                        }
                    }
                }
            }
            wanted[other].sort_unstable();
            wanted[other].dedup();
        }
        for side in 0..2 {
            let n = crate::tidy::canon(&mut m[side], &flat[side], size, frac, &wanted[side], &mut touched[side]);
            changed |= n > 0;
        }
    }
    if !changed {
        return None;
    }
    let [ma, mb] = m;
    Some(Welded { a: ma, b: mb, touched })
}

/// The edges of the given triangles of a mesh that lie inside a flat
/// face: the two triangles at the edge are in one plane within the
/// tolerance, side by side. Such an edge is no feature of the solid, only
/// of how its face happens to be divided, and the face is divided anew
/// when it is welded.
fn soft_edges(sc: &Scale, m: &Mesh, tris: impl Iterator<Item = u32>) -> FastMap<(u32, u32), ()> {
    let mut mine = vec![false; m.tris.len()];
    let mut at = vec![false; m.verts.len()];
    for t in tris {
        mine[t as usize] = true;
        for &v in &m.tris[t as usize] {
            at[v as usize] = true;
        }
    }
    // Per edge of those triangles: the corners opposite it, in the
    // triangle that has it forwards and in the one that has it backwards.
    let mut opposite: FastMap<(u32, u32), [u32; 2]> = FastMap::default();
    for (i, t) in m.tris.iter().enumerate() {
        if mine[i] {
            for k in 0..3 {
                let (x, y) = (t[k], t[(k + 1) % 3]);
                opposite.entry((x.min(y), x.max(y))).or_insert([u32::MAX; 2]);
            }
        }
    }
    for t in &m.tris {
        if !t.iter().any(|&v| at[v as usize]) {
            continue;
        }
        for k in 0..3 {
            let (x, y, z) = (t[k], t[(k + 1) % 3], t[(k + 2) % 3]);
            if let Some(o) = opposite.get_mut(&(x.min(y), x.max(y))) {
                let slot = (x > y) as usize;
                // (An edge with more than two triangles is never soft.)
                o[slot] = if o[slot] == u32::MAX { z } else { u32::MAX - 1 };
            }
        }
    }
    let mut out = FastMap::default();
    for (&(x, y), &[z, w]) in &opposite {
        if z >= u32::MAX - 1 || w >= u32::MAX - 1 {
            continue;
        }
        let (px, py, pz, pw) = (&m.verts[x as usize], &m.verts[y as usize], &m.verts[z as usize], &m.verts[w as usize]);
        let (t1, t2) = ([*px, *py, *pz], [*py, *px, *pw]);
        let flat = matches!(sc.off_plane(pw, &t1), Some(h) if h.abs() <= sc.tol) && matches!(sc.off_plane(pz, &t2), Some(h) if h.abs() <= sc.tol);
        if !flat {
            continue;
        }
        // Side by side, not folded onto each other.
        let (n1, n2) = (cross(&sc.rel(py, px), &sc.rel(pz, px)), cross(&sc.rel(px, py), &sc.rel(pw, py)));
        if dot(&n1, &n2) > 0.0 {
            out.insert((x, y), ());
        }
    }
    out
}

/// Whether anything of triangle `p` can be within the tolerance of
/// triangle `q`: `None` when all of `p` is clearly on one side of `q`'s
/// plane; else whether a corner of `p` is near that plane.
fn may_weld(sc: &Scale, p: &[P3; 3], q: &[P3; 3]) -> Option<bool> {
    let (u, v) = (sc.rel(&q[1], &q[0]), sc.rel(&q[2], &q[0]));
    let n = cross(&u, &v);
    let len = norm(&n);
    if !(len > 0.0) {
        return Some(true);
    }
    let h = [0, 1, 2].map(|k| dot(&n, &sc.rel(&p[k], &q[0])));
    let far = 2.0 * sc.tol * len;
    if h.iter().all(|&x| x > far) || h.iter().all(|&x| x < -far) {
        return None;
    }
    Some(h.iter().any(|&x| x.abs() <= far))
}

/// Whether two triangles in (nearly) one plane cover some area in common,
/// seen along that plane: not when a side of one has all of the other on
/// or beyond it.
fn overlap(p: &[P3; 3], q: &[P3; 3]) -> bool {
    let (axis, sign) = dominant_axis(&q[0], &q[1], &q[2]);
    if sign == 0 {
        return true;
    }
    let f = |x: &P3| drop_axis(x, axis);
    let (p2, q2) = ([f(&p[0]), f(&p[1]), f(&p[2])], [f(&q[0]), f(&q[1]), f(&q[2])]);
    for (t, o) in [(&p2, &q2), (&q2, &p2)] {
        let turn = orient2d(&t[0], &t[1], &t[2]);
        if turn == 0 {
            return true;
        }
        if (0..3).any(|k| o.iter().all(|x| orient2d(&t[k], &t[(k + 1) % 3], x) != turn)) {
            return false;
        }
    }
    true
}

/// Puts the points of `ev` into the mesh: new vertices, and the triangles
/// they fall on or in divided. Returns the new triangles with their
/// sources, which of them are new or were marked before, and the flat
/// marks carried over to the new vertices.
#[allow(clippy::type_complexity)]
fn split(
    sc: &Scale,
    m: &mut Mesh,
    ev: &Events,
    was_touched: &[bool],
    flat: &[bool],
) -> Option<(Vec<[u32; 3]>, Vec<crate::mesh::SourceId>, Vec<bool>, Vec<bool>)> {
    let mut at: FastMap<[u64; 3], u32> = FastMap::default();
    let mut flat = flat.to_vec();
    fn vertex(at: &mut FastMap<[u64; 3], u32>, flat: &mut Vec<bool>, m: &mut Mesh, p: &P3) -> u32 {
        *at.entry(bits(p)).or_insert_with(|| {
            m.verts.push(*p);
            flat.push(true);
            (m.verts.len() - 1) as u32
        })
    }
    // The points along each edge, in order from its lower vertex, one per
    // place.
    let mut keys: Vec<(u32, u32)> = ev.edge.keys().copied().collect();
    keys.sort_unstable();
    let mut along: FastMap<(u32, u32), Vec<u32>> = FastMap::default();
    for key in keys {
        let mut list = ev.edge[&key].clone();
        list.sort_by(|p, q| p.partial_cmp(q).unwrap_or(std::cmp::Ordering::Equal));
        let (x, y) = (m.verts[key.0 as usize], m.verts[key.1 as usize]);
        let mut kept: Vec<P3> = Vec::new();
        for (_, p) in list {
            if sc.dist(&p, &x) <= sc.tol || sc.dist(&p, &y) <= sc.tol || kept.iter().any(|q| sc.dist(&p, q) <= sc.tol) {
                continue;
            }
            kept.push(p);
        }
        // In order along the edge as they now are.
        let mut order: Vec<(f64, P3)> = kept.iter().map(|p| (dot(&sc.rel(p, &x), &sc.rel(&y, &x)), *p)).collect();
        order.sort_by(|p, q| p.partial_cmp(q).unwrap_or(std::cmp::Ordering::Equal));
        let ids: Vec<u32> = order.iter().map(|(_, p)| vertex(&mut at, &mut flat, m, p)).collect();
        if !ids.is_empty() {
            flat[key.0 as usize] = true;
            flat[key.1 as usize] = true;
            along.insert(key, ids);
        }
    }
    let mut tris = Vec::with_capacity(m.tris.len() + 8);
    let mut src = Vec::with_capacity(m.tris.len() + 8);
    let mut mark = Vec::with_capacity(m.tris.len() + 8);
    let old_tris = m.tris.clone();
    // A triangle that cannot be divided cleanly at the vertices along its
    // sides (two of them next to one corner, say) is left whole, and so
    // then are its sides, for its neighbours too.
    loop {
        let mut bad: Vec<(u32, u32)> = Vec::new();
        for t in &old_tris {
            let keys = [0, 1, 2].map(|k| (t[k].min(t[(k + 1) % 3]), t[k].max(t[(k + 1) % 3])));
            if keys.iter().all(|k| !along.contains_key(k)) {
                continue;
            }
            let mut poly: Vec<(u32, u8)> = Vec::new();
            for k in 0..3 {
                poly.push((t[k], (1 << k) | (1 << ((k + 2) % 3))));
                if let Some(list) = along.get(&keys[k]) {
                    if t[k] < t[(k + 1) % 3] {
                        poly.extend(list.iter().map(|&v| (v, 1 << k)));
                    } else {
                        poly.extend(list.iter().rev().map(|&v| (v, 1 << k)));
                    }
                }
            }
            let c = t.map(|v| m.verts[v as usize]);
            let (axis, sign) = dominant_axis(&c[0], &c[1], &c[2]);
            let verts = &m.verts;
            let flatten = |v: u32| -> [f64; 2] {
                let q = drop_axis(&verts[v as usize], axis);
                if sign < 0 {
                    [q[1], q[0]]
                } else {
                    q
                }
            };
            if sign == 0 || ears(&poly, &flatten).is_none() {
                bad.extend(keys.iter().filter(|k| along.contains_key(k)));
            }
        }
        if bad.is_empty() {
            break;
        }
        for k in bad {
            along.remove(&k);
        }
    }
    for (i, t) in old_tris.iter().enumerate() {
        let on: [Option<&Vec<u32>>; 3] = [0, 1, 2].map(|k| {
            let (x, y) = (t[k], t[(k + 1) % 3]);
            along.get(&(x.min(y), x.max(y)))
        });
        let inside = ev.face.get(&(i as u32));
        if on.iter().all(|o| o.is_none()) && inside.is_none() {
            tris.push(*t);
            src.push(m.src[i]);
            mark.push(was_touched[i]);
            continue;
        }
        // The outline with the new vertices in it.
        // With each vertex, the sides of the triangle it is on (bits).
        let mut poly: Vec<(u32, u8)> = Vec::new();
        for k in 0..3 {
            poly.push((t[k], (1 << k) | (1 << ((k + 2) % 3))));
            if let Some(list) = on[k] {
                if t[k] < t[(k + 1) % 3] {
                    poly.extend(list.iter().map(|&v| (v, 1 << k)));
                } else {
                    poly.extend(list.iter().rev().map(|&v| (v, 1 << k)));
                }
            }
        }
        let c = t.map(|v| m.verts[v as usize]);
        let (axis, sign) = dominant_axis(&c[0], &c[1], &c[2]);
        if sign == 0 {
            return None;
        }
        let verts = &m.verts;
        let flatten = |v: u32| -> [f64; 2] {
            let q = drop_axis(&verts[v as usize], axis);
            if sign < 0 {
                [q[1], q[0]]
            } else {
                q
            }
        };
        let Some(mut kids) = ears(&poly, &flatten) else {
            return None;
        };
        if let Some(points) = inside {
            let mut seen: Vec<P3> = Vec::new();
            for p in points {
                if seen.iter().any(|q| sc.dist(p, q) <= sc.tol) {
                    continue;
                }
                seen.push(*p);
                let q = {
                    let q = drop_axis(p, axis);
                    if sign < 0 {
                        [q[1], q[0]]
                    } else {
                        q
                    }
                };
                let verts = &m.verts;
                let flatten = |v: u32| -> [f64; 2] {
                    let q = drop_axis(&verts[v as usize], axis);
                    if sign < 0 {
                        [q[1], q[0]]
                    } else {
                        q
                    }
                };
                let side = |kid: &[u32; 3], e: usize| orient2d(&flatten(kid[e % 3]), &flatten(kid[(e + 1) % 3]), &q);
                if let Some(k) = kids.iter().position(|kid| (0..3).all(|e| side(kid, e) > 0)) {
                    let kid = kids.swap_remove(k);
                    let w = vertex(&mut at, &mut flat, m, p);
                    for e in 0..3 {
                        kids.push([kid[e], kid[(e + 1) % 3], w]);
                    }
                    for &v in &kid {
                        flat[v as usize] = true;
                    }
                    continue;
                }
                // Not inside any of the pieces: on the line between two
                // of them (in line with a point put in before it and a
                // corner). Both are divided there.
                let found = kids.iter().enumerate().find_map(|(k, kid)| (0..3).find(|&e| side(kid, e) == 0 && side(kid, e + 1) > 0 && side(kid, e + 2) > 0).map(|e| (k, e)));
                let Some((k, e)) = found else { continue };
                let (x, y, z) = (kids[k][e], kids[k][(e + 1) % 3], kids[k][(e + 2) % 3]);
                let across = kids.iter().enumerate().find_map(|(k2, kid)| (0..3).find(|&e| kid[e] == y && kid[(e + 1) % 3] == x).map(|e| (k2, kid[(e + 2) % 3])));
                // (A side of the triangle itself: the point is then no
                // inner point, and the side's own handling missed it.)
                let Some((k2, far)) = across else { continue };
                let w = vertex(&mut at, &mut flat, m, p);
                kids[k] = [x, w, z];
                kids[k2] = [y, w, far];
                kids.push([w, y, z]);
                kids.push([w, x, far]);
                for v in [x, y, z, far] {
                    flat[v as usize] = true;
                }
            }
        }
        for kid in kids {
            tris.push(kid);
            src.push(m.src[i]);
            mark.push(true);
        }
    }
    Some((tris, src, mark, flat))
}

/// Triangles filling a polygon that is a triangle with further vertices
/// along its sides (each within the tolerance of its side; with every
/// vertex come the sides it is on): ears are cut off, the best-shaped one
/// first, never one whose three corners are on one side.
fn ears(poly: &[(u32, u8)], flatten: &dyn Fn(u32) -> [f64; 2]) -> Option<Vec<[u32; 3]>> {
    let mut ring: Vec<(u32, u8)> = poly.to_vec();
    let mut out = Vec::with_capacity(ring.len());
    while ring.len() > 3 {
        let n = ring.len();
        let mut best: Option<(f64, usize)> = None;
        for i in 0..n {
            let (u, v, w) = (ring[(i + n - 1) % n], ring[i], ring[(i + 1) % n]);
            // Not three on one side; and not the corner opposite a side
            // that has vertices along it (they would be left on a line).
            if u.1 & v.1 & w.1 != 0 || u.1 & w.1 & !v.1 != 0 {
                continue;
            }
            let (pu, pv, pw) = (flatten(u.0), flatten(v.0), flatten(w.0));
            if orient2d(&pu, &pv, &pw) <= 0 {
                continue;
            }
            // Shape: twice the area over the square of the longest side.
            let area = (pv[0] - pu[0]) * (pw[1] - pu[1]) - (pv[1] - pu[1]) * (pw[0] - pu[0]);
            let side = |p: [f64; 2], q: [f64; 2]| (p[0] - q[0]) * (p[0] - q[0]) + (p[1] - q[1]) * (p[1] - q[1]);
            let longest = side(pu, pv).max(side(pv, pw)).max(side(pw, pu));
            let shape = area / longest;
            if best.map_or(true, |(s, _)| shape > s) {
                best = Some((shape, i));
            }
        }
        let (_, i) = best?;
        let n = ring.len();
        out.push([ring[(i + n - 1) % n].0, ring[i].0, ring[(i + 1) % n].0]);
        // The corners of the ear are now joined by an edge that is on no
        // side.
        ring.remove(i);
    }
    if ring[0].1 & ring[1].1 & ring[2].1 != 0 {
        return None;
    }
    let (pu, pv, pw) = (flatten(ring[0].0), flatten(ring[1].0), flatten(ring[2].0));
    if orient2d(&pu, &pv, &pw) <= 0 {
        return None;
    }
    out.push([ring[0].0, ring[1].0, ring[2].0]);
    Some(out)
}
