//! Deciding which side of the other solid each piece of surface is on.
//!
//! The faces of a subdivided mesh are grouped into patches: maximal sets of
//! faces connected across edges that do not lie on the other mesh's surface
//! (edges of the other mesh's triangles within a face's own plane do not
//! count: see `Face::c`).
//! The other mesh's winding number is constant over a patch, so one exact ray
//! cast per patch classifies all of it.
//!
//! A ray is cast from the exact centroid of a face. All hit tests are exact.
//! If the ray touches an edge or a vertex of the other mesh, or runs inside
//! the plane of a triangle, the cast is abandoned and repeated in another
//! direction from a fixed list, so the result never depends on a tie-break.

use crate::arrange::{Face, Soup};
use crate::bvh::{tri_box, Aabb, Bvh};
use crate::hash::FastMap;
use crate::mesh::Mesh;
use crate::predicates::{
    centroid, dir_vs_normal, dominant_axis, normal_signs, orient2d_pt, orient3d_plane, ray_edge_sign, Pt, P3,
};

/// What a ray from a point sees.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Cast {
    /// Winding number just after the origin, in the ray's direction.
    pub ahead: i32,
    /// Winding number just before the origin. Differs from `ahead` only if
    /// the origin lies on the surface.
    pub behind: i32,
}

pub(crate) enum CastResult {
    Hit(Cast),
    /// The origin is on an edge or a vertex of the mesh.
    Boundary,
    /// The ray grazes an edge, a vertex or a plane; try another direction.
    Degenerate,
}

pub(crate) const DIRS: [P3; 8] = [
    [0.265_412_871, 0.893_127_903, 0.363_190_415],
    [-0.713_920_117, 0.318_442_601, 0.623_681_233],
    [0.517_709_313, -0.441_822_709, 0.732_611_907],
    [0.139_871_233, 0.412_907_119, -0.899_971_561],
    [-0.611_233_871, -0.731_909_417, 0.301_233_119],
    [0.823_119_407, 0.211_871_903, -0.526_433_711],
    [-0.331_871_209, 0.907_433_113, -0.258_119_607],
    [0.431_233_907, -0.158_611_871, 0.888_170_233],
];

/// More directions once the fixed list is used up.
pub(crate) fn extra_dir(k: usize) -> P3 {
    let mut s = 0x243f_6a88_85a3_08d3u64 ^ (k as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    let mut next = || {
        s ^= s << 13;
        s ^= s >> 7;
        s ^= s << 17;
        (s >> 11) as f64 / (1u64 << 53) as f64 * 2.0 - 1.0
    };
    loop {
        let d = [next(), next(), next()];
        if d.iter().all(|c| c.abs() > 0.05) {
            return d;
        }
    }
}

/// Casts a ray against a set of triangles.
pub(crate) fn cast_ray(tris: &[[P3; 3]], bvh: &Bvh, o: &Pt, dir: &P3) -> CastResult {
    let mut ahead = 0i32;
    let mut on_surface = 0i32;
    let mut result = None;
    bvh.ray(&o.iv, dir, |ti| {
        if result.is_some() {
            return;
        }
        let t = tris[ti as usize];
        let s = orient3d_plane(&t, o);
        let dn = dir_vs_normal(&t, dir);
        if s == 0 {
            // The origin is in this triangle's plane.
            let (axis, sg) = dominant_axis(&t[0], &t[1], &t[2]);
            let e = [Pt::explicit(t[0]), Pt::explicit(t[1]), Pt::explicit(t[2])];
            let mut zero = false;
            let mut outside = false;
            for k in 0..3 {
                let s = sg * orient2d_pt(&e[k], &e[(k + 1) % 3], o, axis);
                if s < 0 {
                    outside = true;
                    break;
                }
                zero |= s == 0;
            }
            if outside {
                if dn == 0 {
                    // The ray runs inside this plane and may graze the triangle.
                    result = Some(CastResult::Degenerate);
                }
            } else if zero {
                result = Some(CastResult::Boundary);
            } else if dn == 0 {
                result = Some(CastResult::Degenerate);
            } else {
                on_surface += dn;
            }
            return;
        }
        if dn == 0 || (s > 0) == (dn > 0) {
            return; // parallel, or heading away from the plane
        }
        let e = [
            ray_edge_sign(o, dir, &t[0], &t[1]),
            ray_edge_sign(o, dir, &t[1], &t[2]),
            ray_edge_sign(o, dir, &t[2], &t[0]),
        ];
        let pos = e.iter().any(|&x| x > 0);
        let neg = e.iter().any(|&x| x < 0);
        if pos && neg {
            return;
        }
        if e.contains(&0) {
            result = Some(CastResult::Degenerate);
            return;
        }
        ahead += dn;
    });
    if let Some(r) = result {
        return r;
    }
    CastResult::Hit(Cast { ahead, behind: ahead + on_surface })
}

/// Groups faces into patches: sets of faces of one operand connected across
/// edges that carry no constraint. `split` is the first triangle index of
/// the second operand. Returns the patch of each face and the count.
pub(crate) fn patches(faces: &[Face], split: usize) -> (Vec<u32>, usize) {
    // Key: operand, then the edge's two point ids.
    let mut edges: Vec<((bool, u64), u32)> = Vec::with_capacity(faces.len() * 3);
    for (fi, f) in faces.iter().enumerate() {
        let second = f.tri as usize >= split;
        for k in 0..3 {
            let (a, b) = (f.v[k], f.v[(k + 1) % 3]);
            let key = if a < b { ((a as u64) << 32) | b as u64 } else { ((b as u64) << 32) | a as u64 };
            edges.push(((second, key), ((fi as u32) << 1) | f.c[k] as u32));
        }
    }
    edges.sort_unstable();
    let mut parent: Vec<u32> = (0..faces.len() as u32).collect();
    fn find(parent: &mut [u32], mut x: u32) -> u32 {
        while parent[x as usize] != x {
            parent[x as usize] = parent[parent[x as usize] as usize];
            x = parent[x as usize];
        }
        x
    }
    let mut i = 0;
    while i < edges.len() {
        let mut j = i + 1;
        let mut blocked = edges[i].1 & 1 != 0;
        while j < edges.len() && edges[j].0 == edges[i].0 {
            blocked |= edges[j].1 & 1 != 0;
            j += 1;
        }
        if !blocked {
            let r = find(&mut parent, edges[i].1 >> 1);
            for e in &edges[i + 1..j] {
                let q = find(&mut parent, e.1 >> 1);
                if q != r {
                    parent[q as usize] = r;
                }
            }
        }
        i = j;
    }
    let mut id = vec![u32::MAX; faces.len()];
    let mut out = vec![0u32; faces.len()];
    let mut n = 0u32;
    for f in 0..faces.len() as u32 {
        let r = find(&mut parent, f);
        if id[r as usize] == u32::MAX {
            id[r as usize] = n;
            n += 1;
        }
        out[f as usize] = id[r as usize];
    }
    (out, n as usize)
}

/// What surrounds a patch: the winding number of the *other* operand just
/// off the patch on either side. The two differ only where the patch lies in
/// the other operand's surface; the patch is then flat, and the sides are
/// named after its plane, not after the faces (which may be folded over):
/// `pos` is the side the plane's normal points to when the normal is taken
/// with its first non-zero component positive.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PatchClass {
    pub pos: i32,
    pub neg: i32,
}

/// Sets of input vertices over which the other operand's winding number is
/// known to be one constant: the vertices of the triangles that stay clear
/// of the other operand, joined wherever such triangles share a vertex.
/// (A triangle that does not meet the other surface has one winding number
/// all over, so triangles sharing a vertex share the number.)
pub(crate) struct Groups {
    parent: Vec<u32>,
    /// Per root: the winding number, or `UNKNOWN`.
    w: Vec<i32>,
}

const UNKNOWN: i32 = i32::MIN;

impl Groups {
    pub fn new(n: usize) -> Groups {
        Groups { parent: (0..n as u32).collect(), w: vec![UNKNOWN; n] }
    }

    fn find(&mut self, mut x: u32) -> u32 {
        while self.parent[x as usize] != x {
            self.parent[x as usize] = self.parent[self.parent[x as usize] as usize];
            x = self.parent[x as usize];
        }
        x
    }

    /// Returns `false` if the two sets are known to have different numbers.
    pub fn union(&mut self, a: u32, b: u32) -> bool {
        let (a, b) = (self.find(a), self.find(b));
        if a == b {
            return true;
        }
        let (lo, hi) = (a.min(b), a.max(b));
        let (wl, wh) = (self.w[lo as usize], self.w[hi as usize]);
        if wl != UNKNOWN && wh != UNKNOWN && wl != wh {
            return false;
        }
        self.parent[hi as usize] = lo;
        if wl == UNKNOWN {
            self.w[lo as usize] = wh;
        }
        true
    }

    pub fn known(&mut self, v: u32) -> Option<i32> {
        let r = self.find(v);
        (self.w[r as usize] != UNKNOWN).then_some(self.w[r as usize])
    }

    /// Returns `false` if a different number was known.
    pub fn learn(&mut self, v: u32, w: i32) -> bool {
        let r = self.find(v) as usize;
        if self.w[r] == UNKNOWN {
            self.w[r] = w;
        }
        self.w[r] == w
    }
}

/// From this many patches on, whole triangles that both operands have are
/// classified by looking them up (fewer are not worth the table).
const TWINS_FROM: usize = 64;

/// Classifies every patch against the other operand. A patch is never cast
/// against its own operand: across one of its own faces an operand's winding
/// number changes by exactly one, whatever its value. `link[p]` is an input
/// vertex at a corner of patch `p` that belongs to a set of `groups`, or
/// `NONE`: the patch then has that set's number, on both sides. Returns
/// `None` if some patch could not be classified.
pub(crate) fn classify(
    soup: &Soup,
    faces: &[Face],
    patch: &[u32],
    link: &[u32],
    groups: &mut Groups,
    rays: &mut Rays,
) -> Option<Vec<PatchClass>> {
    let pts = &soup.pts;
    let n_patches = link.len();
    // Representative face per patch: an untouched input triangle if there is
    // one (exact, cheap), else the piece with the largest approximate area.
    let mut rep: Vec<(u32, f64)> = vec![(u32::MAX, -1.0); n_patches];
    for (fi, f) in faces.iter().enumerate() {
        let r = &mut rep[patch[fi] as usize];
        if r.1 == f64::INFINITY {
            continue;
        }
        let score = if f.v == soup.tris[f.tri as usize] {
            f64::INFINITY
        } else {
            let [a, b, c] = f.v.map(|v| pts[v as usize].approx());
            let n = crate::arrange::cross(&crate::arrange::sub(&b, &a), &crate::arrange::sub(&c, &a));
            n[0] * n[0] + n[1] * n[1] + n[2] * n[2]
        };
        if score > r.1 {
            *r = (fi as u32, score);
        }
    }
    let mut out = Vec::with_capacity(n_patches);
    // Per operand, its triangles by their corners (made when first needed).
    #[allow(clippy::type_complexity)]
    let mut twins: Option<[FastMap<[u32; 3], (u32, bool)>; 2]> = None;
    for (p, &(fi, _)) in rep.iter().enumerate() {
        let l = link[p];
        if l != crate::arrange::NONE {
            if let Some(w) = groups.known(l) {
                out.push(PatchClass { pos: w, neg: w });
                continue;
            }
        }
        let f = &faces[fi as usize];
        let other = 1 - soup.group_of(f.tri);
        // A whole triangle that the other operand has too, once: no ray
        // is needed. The other operand being a solid, its winding number
        // is 0 in front of its own triangle and 1 behind it.
        let mut c = None;
        if n_patches >= TWINS_FROM && f.v == soup.tris[f.tri as usize] {
            let twins = twins.get_or_insert_with(|| {
                let mut map: [FastMap<[u32; 3], (u32, bool)>; 2] = [FastMap::default(), FastMap::default()];
                for (t, v) in soup.tris.iter().enumerate() {
                    let mut k = *v;
                    k.sort_unstable();
                    let e = map[usize::from(t >= soup.split)].entry(k).or_insert((t as u32, false));
                    // (More than one: a doubled face, left to the rays.)
                    e.1 = e.0 != t as u32;
                }
                map
            });
            let mut k = f.v;
            k.sort_unstable();
            if let Some(&(t, false)) = twins[other].get(&k) {
                let w = soup.tris[t as usize];
                let i = w.iter().position(|&x| x == f.v[0]).unwrap();
                let same = w[(i + 1) % 3] == f.v[1];
                let plane = soup.corners(f.tri);
                let sign = normal_signs(&plane[0], &plane[1], &plane[2]).into_iter().find(|&x| x != 0).unwrap_or(1);
                c = Some(if same == (sign > 0) { PatchClass { pos: 0, neg: 1 } } else { PatchClass { pos: 1, neg: 0 } });
            }
        }
        let c = match c {
            Some(c) => c,
            None => {
                let o = centroid(&pts[f.v[0] as usize], &pts[f.v[1] as usize], &pts[f.v[2] as usize]);
                rays.winding(other, &o, &soup.corners(f.tri), false)?
            }
        };
        if l != crate::arrange::NONE && (c.pos != c.neg || !groups.learn(l, c.pos)) {
            return None;
        }
        out.push(c);
    }
    Some(out)
}

/// Some triangles of one operand, with a tree over them.
struct RaySet {
    tris: Vec<[P3; 3]>,
    bvh: Bvh,
}

/// Ray targets, built when first needed.
///
/// Most rays start on a piece of surface inside the box `prism` around the
/// triangles that come near the other operand, and run along a coordinate
/// axis if they can. Only the other operand's triangles in the prism swept
/// by that box along the axis can be hit, so the cost of classifying does
/// not depend on the rest of a large operand. A ray from elsewhere, and
/// the first few rays (a tree is not worth building for them), pick their
/// targets by one plain pass over the other operand.
pub(crate) struct Rays<'a> {
    meshes: [&'a Mesh; 2],
    /// The box both operands reach into: outside it every winding number of
    /// the other operand is zero.
    region: Aabb,
    prism: Aabb,
    /// Axes to try, the one with the smallest prism first.
    axes: [usize; 3],
    /// Per operand: one set per axis, then all triangles (for the rays in
    /// general directions that are the last resort).
    sets: [[Option<RaySet>; 4]; 2],
    /// Rays asked of each set so far.
    asked: [[u32; 4]; 2],
    /// Rays cast, for the trace.
    pub cast: usize,
}

impl<'a> Rays<'a> {
    pub fn new(meshes: [&'a Mesh; 2], region: Aabb, prism: Aabb) -> Rays<'a> {
        let ext = [0, 1, 2].map(|k| prism.1[k] - prism.0[k]);
        let area = |k: usize| ext[(k + 1) % 3] * ext[(k + 2) % 3];
        let mut axes = [0, 1, 2];
        axes.sort_by(|&i, &j| area(i).partial_cmp(&area(j)).unwrap_or(std::cmp::Ordering::Equal).then(i.cmp(&j)));
        Rays { meshes, region, prism, axes, sets: [[None, None, None, None], [None, None, None, None]], asked: [[0; 4]; 2], cast: 0 }
    }

    /// The triangles of operand `g` that a ray along `axis` from within
    /// `from` can hit (all of them if `axis` is 3).
    fn collect(&self, g: usize, axis: usize, from: &Aabb) -> RaySet {
        let m = self.meshes[g];
        let (lo, hi) = from;
        let mut tris: Vec<[P3; 3]> = Vec::new();
        let mut boxes: Vec<Aabb> = Vec::new();
        // (Along the axis itself only what is not wholly behind `from`
        // counts as out of the way: being beyond it does not.)
        let code = if axis == 3 { Vec::new() } else { crate::bvh::beyond(&m.verts, lo, hi, 0.0) };
        let mask = if axis == 3 { 0 } else { !(1u8 << axis) };
        for t in &m.tris {
            let keep = axis == 3 || code[t[0] as usize] & code[t[1] as usize] & code[t[2] as usize] & mask == 0;
            if keep {
                let c = t.map(|i| m.verts[i as usize]);
                tris.push(c);
                boxes.push(tri_box(&c));
            }
        }
        let bvh = Bvh::build(&boxes);
        RaySet { tris, bvh }
    }

    fn set(&mut self, g: usize, slot: usize) -> &RaySet {
        if self.sets[g][slot].is_none() {
            let axis = if slot == 3 { 3 } else { self.axes[slot] };
            self.sets[g][slot] = Some(self.collect(g, axis, &self.prism));
        }
        self.sets[g][slot].as_ref().unwrap()
    }

    /// The winding numbers of operand `other` on either side of the plane
    /// of triangle `plane` (of the opposite operand) at its point `o`.
    /// `lone`: the point need not be inside `prism`.
    pub fn winding(&mut self, other: usize, o: &Pt, plane: &[P3; 3], lone: bool) -> Option<PatchClass> {
        let (lo, hi) = self.region;
        if (0..3).any(|k| o.iv[k].hi < lo[k] || o.iv[k].lo > hi[k]) {
            return Some(PatchClass { pos: 0, neg: 0 });
        }
        let inside = (0..3).all(|k| o.iv[k].lo >= self.prism.0[k] && o.iv[k].hi <= self.prism.1[k]);
        debug_assert!(lone || inside);
        let here: Aabb = ([0, 1, 2].map(|k| o.iv[k].lo), [0, 1, 2].map(|k| o.iv[k].hi));
        for k in 0..3 + 64 {
            let (dir, slot) = if k < 3 {
                let mut d = [0.0; 3];
                d[self.axes[k]] = 1.0;
                (d, k)
            } else if k - 3 < DIRS.len() {
                (DIRS[k - 3], 3)
            } else {
                (extra_dir(k - 3), 3)
            };
            let dn = dir_vs_normal(plane, &dir);
            if dn == 0 {
                continue;
            }
            self.cast += 1;
            // A tree over the prism pays off only after some rays.
            let build = self.sets[other][slot].is_some() || self.asked[other][slot] >= 48;
            self.asked[other][slot] += 1;
            let result = if slot < 3 && (!inside || !build) {
                let set = self.collect(other, self.axes[slot], &here);
                cast_ray(&set.tris, &set.bvh, o, &dir)
            } else {
                let set = self.set(other, slot);
                cast_ray(&set.tris, &set.bvh, o, &dir)
            };
            match result {
                CastResult::Hit(c) => {
                    if c.ahead == c.behind {
                        return Some(PatchClass { pos: c.ahead, neg: c.ahead });
                    }
                    let sign = normal_signs(&plane[0], &plane[1], &plane[2]).into_iter().find(|&x| x != 0).unwrap_or(1);
                    let (pos, neg) = if dn * sign > 0 { (c.ahead, c.behind) } else { (c.behind, c.ahead) };
                    return Some(PatchClass { pos, neg });
                }
                CastResult::Boundary => return None,
                CastResult::Degenerate => continue,
            }
        }
        None
    }
}
