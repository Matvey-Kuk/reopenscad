//! Spatial index over a triangle mesh: built once, shared by every measurement.
//!
//! A [`Tree`] is a bounding-volume hierarchy over axis-aligned boxes (median split, deterministic).
//! A [`MeshIndex`] owns a mesh's vertices and triangles plus a tree over the triangles and answers
//! nearest-point, ray, box, containment and section queries.

use crate::v::*;
use reopenscad_geom::predicates::orient3d;
use reopenscad_geom::Mesh;

pub type Aabb = (V3, V3);

#[derive(Clone, Debug)]
#[repr(C)]
pub(crate) struct Node {
    pub lo: V3,
    pub hi: V3,
    /// Leaf: first item in `order`. Inner: unused (the left child is the next node).
    pub start: u32,
    /// Leaf: item count (> 0). Inner: 0.
    pub count: u32,
    /// Inner: index of the right child.
    pub right: u32,
    /// Keeps the layout free of padding, so nodes can be written to disk as they are.
    pub pad: u32,
}

const _: () = assert!(std::mem::size_of::<Node>() == 64);

impl Node {
    #[inline]
    pub fn is_leaf(&self) -> bool {
        self.count > 0
    }
}

/// Bounding-volume hierarchy over boxes. Nodes are stored in preorder.
#[derive(Clone, Debug, Default)]
pub struct Tree {
    pub(crate) nodes: Vec<Node>,
    pub(crate) order: Vec<u32>,
}

const LEAF: usize = 4;

#[inline]
pub(crate) fn boxes_overlap(alo: &V3, ahi: &V3, blo: &V3, bhi: &V3) -> bool {
    alo[0] <= bhi[0] && blo[0] <= ahi[0] && alo[1] <= bhi[1] && blo[1] <= ahi[1] && alo[2] <= bhi[2] && blo[2] <= ahi[2]
}

#[inline]
pub(crate) fn box_dist2(alo: &V3, ahi: &V3, blo: &V3, bhi: &V3) -> f64 {
    let mut d2 = 0.0;
    for k in 0..3 {
        let g = (blo[k] - ahi[k]).max(alo[k] - bhi[k]);
        if g > 0.0 {
            d2 += g * g;
        }
    }
    d2
}

#[inline]
fn point_box_dist2(p: &V3, lo: &V3, hi: &V3) -> f64 {
    let mut d2 = 0.0;
    for k in 0..3 {
        let g = (lo[k] - p[k]).max(p[k] - hi[k]);
        if g > 0.0 {
            d2 += g * g;
        }
    }
    d2
}

#[inline]
pub(crate) fn tri_box(t: &[V3; 3]) -> Aabb {
    let mut lo = t[0];
    let mut hi = t[0];
    for p in &t[1..] {
        for k in 0..3 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k]);
        }
    }
    (lo, hi)
}

/// Conservative ray/box test for `o + t d`, `0 <= t <= tmax`: never false when the ray touches
/// the box.
#[inline]
pub(crate) fn ray_box(o: &V3, d: &V3, tmax: f64, lo: &V3, hi: &V3) -> bool {
    let mut tn = 0.0f64;
    let mut tf = tmax;
    for k in 0..3 {
        if d[k] == 0.0 {
            if o[k] < lo[k] || o[k] > hi[k] {
                return false;
            }
            continue;
        }
        let inv = 1.0 / d[k];
        let (a, b) = ((lo[k] - o[k]) * inv, (hi[k] - o[k]) * inv);
        let (near, far) = if a <= b { (a, b) } else { (b, a) };
        tn = tn.max(near);
        tf = tf.min(far);
    }
    let pad = 1e-9 * (1.0 + tn.abs() + tf.abs());
    tn - pad <= tf + pad
}

impl Tree {
    /// Builds a tree over `boxes`; item `i` is `boxes[i]`.
    pub fn build(boxes: &[Aabb]) -> Tree {
        let mut order: Vec<u32> = (0..boxes.len() as u32).collect();
        let cent: Vec<V3> = boxes.iter().map(|b| mid(b.0, b.1)).collect();
        let mut nodes = Vec::with_capacity(boxes.len() / 2 + 1);
        if !boxes.is_empty() {
            build_rec(boxes, &cent, &mut order, 0, boxes.len(), &mut nodes);
        }
        Tree { nodes, order }
    }

    /// Recomputes every node box for moved items, keeping the tree's shape.
    pub fn refit(&mut self, boxes: &[Aabb]) {
        for i in (0..self.nodes.len()).rev() {
            let (lo, hi);
            if self.nodes[i].is_leaf() {
                let n = &self.nodes[i];
                let mut l = [f64::INFINITY; 3];
                let mut h = [f64::NEG_INFINITY; 3];
                for &it in &self.order[n.start as usize..(n.start + n.count) as usize] {
                    let b = &boxes[it as usize];
                    for k in 0..3 {
                        l[k] = l[k].min(b.0[k]);
                        h[k] = h[k].max(b.1[k]);
                    }
                }
                lo = l;
                hi = h;
            } else {
                let (a, b) = (&self.nodes[i + 1], &self.nodes[self.nodes[i].right as usize]);
                lo = [a.lo[0].min(b.lo[0]), a.lo[1].min(b.lo[1]), a.lo[2].min(b.lo[2])];
                hi = [a.hi[0].max(b.hi[0]), a.hi[1].max(b.hi[1]), a.hi[2].max(b.hi[2])];
            }
            self.nodes[i].lo = lo;
            self.nodes[i].hi = hi;
        }
    }

    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    /// Number of items the tree was built over.
    pub fn len(&self) -> usize {
        self.order.len()
    }

    /// Writes the tree in its in-memory layout (little-endian machines only write and read
    /// the same bytes; the reader checks a marker). Meant for caches, not for exchange.
    pub fn write_to(&self, w: &mut impl std::io::Write) -> std::io::Result<()> {
        w.write_all(&0x0102_0304u32.to_ne_bytes())?;
        w.write_all(&(self.nodes.len() as u64).to_le_bytes())?;
        w.write_all(&(self.order.len() as u64).to_le_bytes())?;
        // SAFETY: Node is repr(C), 64 bytes, without padding, made only of f64 and u32.
        let nodes = unsafe { std::slice::from_raw_parts(self.nodes.as_ptr() as *const u8, self.nodes.len() * 64) };
        w.write_all(nodes)?;
        // SAFETY: u32 has no padding and any byte pattern is a valid u8.
        let order = unsafe { std::slice::from_raw_parts(self.order.as_ptr() as *const u8, self.order.len() * 4) };
        w.write_all(order)
    }

    /// Writes the tree in 20 bytes a node: boxes as 16-bit steps of the root box, rounded
    /// outward (never more than 1/65535 of the root's extent too large), so every query gives
    /// the same answer as with the exact tree.
    pub fn write_compact(&self, w: &mut impl std::io::Write) -> std::io::Result<()> {
        w.write_all(&(self.nodes.len() as u64).to_le_bytes())?;
        w.write_all(&(self.order.len() as u64).to_le_bytes())?;
        let (lo, hi) = self.root_box().unwrap_or(([0.0; 3], [0.0; 3]));
        for k in 0..3 {
            w.write_all(&lo[k].to_le_bytes())?;
            w.write_all(&hi[k].to_le_bytes())?;
        }
        let mut buf: Vec<u8> = Vec::with_capacity(self.nodes.len() * 20 + self.order.len() * 4);
        for n in &self.nodes {
            for k in 0..3 {
                let step = (hi[k] - lo[k]) / 65535.0;
                let (a, b) = if step > 0.0 { (((n.lo[k] - lo[k]) / step).floor() - 1.0, ((n.hi[k] - lo[k]) / step).ceil() + 1.0) } else { (0.0, 65535.0) };
                buf.extend_from_slice(&(a.clamp(0.0, 65535.0) as u16).to_le_bytes());
                buf.extend_from_slice(&(b.clamp(0.0, 65535.0) as u16).to_le_bytes());
            }
            let (x, y) = if n.count > 0 { (n.start, n.count) } else { (n.right, 0) };
            buf.extend_from_slice(&x.to_le_bytes());
            buf.extend_from_slice(&y.to_le_bytes());
        }
        for i in &self.order {
            buf.extend_from_slice(&i.to_le_bytes());
        }
        w.write_all(&buf)
    }

    /// Reads a tree written by [`Tree::write_compact`], checking every index.
    pub fn read_compact(bytes: &[u8]) -> std::io::Result<Tree> {
        let bad = |m: &str| std::io::Error::new(std::io::ErrorKind::InvalidData, m.to_string());
        if bytes.len() < 64 {
            return Err(bad("truncated tree"));
        }
        let u = |o: usize| u64::from_le_bytes(bytes[o..o + 8].try_into().unwrap()) as usize;
        let f = |o: usize| f64::from_le_bytes(bytes[o..o + 8].try_into().unwrap());
        let (nn, no) = (u(0), u(8));
        if nn > (1 << 33) || no > (u32::MAX as usize) || nn > 2 * no.max(1) || (nn == 0) != (no == 0) || bytes.len() != 64 + nn * 20 + no * 4 {
            return Err(bad("implausible tree size"));
        }
        let (lo, hi) = ([f(16), f(32), f(48)], [f(24), f(40), f(56)]);
        if !lo.iter().chain(&hi).all(|x| x.is_finite()) {
            return Err(bad("tree bounds are not numbers"));
        }
        let step = [(hi[0] - lo[0]) / 65535.0, (hi[1] - lo[1]) / 65535.0, (hi[2] - lo[2]) / 65535.0];
        let mut nodes: Vec<Node> = Vec::with_capacity(nn);
        for (i, c) in bytes[64..64 + nn * 20].chunks_exact(20).enumerate() {
            let q = |o: usize| u16::from_le_bytes([c[o], c[o + 1]]) as f64;
            let w = |o: usize| u32::from_le_bytes(c[o..o + 4].try_into().unwrap());
            let (x, y) = (w(12), w(16));
            let ok = if y > 0 { x as usize + y as usize <= no } else { i + 1 < nn && (x as usize) < nn && x as usize > i };
            if !ok {
                return Err(bad("tree node out of range"));
            }
            nodes.push(Node {
                lo: [lo[0] + q(0) * step[0], lo[1] + q(4) * step[1], lo[2] + q(8) * step[2]],
                hi: [lo[0] + q(2) * step[0], lo[1] + q(6) * step[1], lo[2] + q(10) * step[2]],
                start: if y > 0 { x } else { 0 },
                count: y,
                right: if y > 0 { 0 } else { x },
                pad: 0,
            });
        }
        let order: Vec<u32> = bytes[64 + nn * 20..].chunks_exact(4).map(|c| u32::from_le_bytes(c.try_into().unwrap())).collect();
        if order.iter().any(|&i| i as usize >= no) {
            return Err(bad("tree item out of range"));
        }
        Ok(Tree { nodes, order })
    }

    /// Reads a tree written by [`Tree::write_to`] and checks that every index in it is in
    /// range, so a damaged file gives an error and never an out-of-bounds access.
    pub fn read_from(r: &mut impl std::io::Read) -> std::io::Result<Tree> {
        let bad = |m: &str| std::io::Error::new(std::io::ErrorKind::InvalidData, m.to_string());
        let mut b4 = [0u8; 4];
        let mut b8 = [0u8; 8];
        r.read_exact(&mut b4)?;
        if u32::from_ne_bytes(b4) != 0x0102_0304 {
            return Err(bad("tree written on a machine with another byte order"));
        }
        r.read_exact(&mut b8)?;
        let nn = u64::from_le_bytes(b8) as usize;
        r.read_exact(&mut b8)?;
        let no = u64::from_le_bytes(b8) as usize;
        if nn > (1 << 33) || no > (u32::MAX as usize) || nn > 2 * no.max(1) {
            return Err(bad("implausible tree size"));
        }
        let mut nodes: Vec<Node> = Vec::with_capacity(nn);
        let mut order: Vec<u32> = Vec::with_capacity(no);
        // SAFETY: the buffers have capacity for nn nodes / no items; every byte pattern is a
        // valid Node (plain f64 and u32) and a valid u32; lengths are set only after the
        // bytes were fully read.
        unsafe {
            r.read_exact(std::slice::from_raw_parts_mut(nodes.as_mut_ptr() as *mut u8, nn * 64))?;
            nodes.set_len(nn);
            r.read_exact(std::slice::from_raw_parts_mut(order.as_mut_ptr() as *mut u8, no * 4))?;
            order.set_len(no);
        }
        for (i, n) in nodes.iter().enumerate() {
            let ok = if n.count > 0 {
                n.start as usize + n.count as usize <= no
            } else {
                i + 1 < nn && (n.right as usize) < nn && n.right as usize > i
            };
            if !ok {
                return Err(bad("tree node out of range"));
            }
        }
        if order.iter().any(|&i| i as usize >= no) || (nn == 0) != (no == 0) {
            return Err(bad("tree item out of range"));
        }
        Ok(Tree { nodes, order })
    }

    pub fn root_box(&self) -> Option<Aabb> {
        self.nodes.first().map(|n| (n.lo, n.hi))
    }

    /// Calls `f` for every item in a leaf whose box overlaps `q` (touching counts): a superset
    /// of the items that overlap `q` themselves.
    pub fn in_box(&self, q: &Aabb, mut f: impl FnMut(u32)) {
        self.walk(|lo, hi| boxes_overlap(lo, hi, &q.0, &q.1), &mut f);
    }

    /// Calls `f` for every item whose box the ray `o + t d`, `0 <= t <= tmax`, may touch.
    pub fn along_ray(&self, o: &V3, d: &V3, tmax: f64, mut f: impl FnMut(u32)) {
        self.walk(|lo, hi| ray_box(o, d, tmax, lo, hi), &mut f);
    }

    /// Calls `f` for every item of every node whose box passes `keep`.
    pub fn walk(&self, keep: impl Fn(&V3, &V3) -> bool, f: &mut impl FnMut(u32)) {
        if self.nodes.is_empty() {
            return;
        }
        let mut stack: Vec<u32> = Vec::with_capacity(64);
        stack.push(0);
        while let Some(i) = stack.pop() {
            let n = &self.nodes[i as usize];
            if !keep(&n.lo, &n.hi) {
                continue;
            }
            if n.is_leaf() {
                for &it in &self.order[n.start as usize..(n.start + n.count) as usize] {
                    f(it);
                }
            } else {
                stack.push(n.right);
                stack.push(i + 1);
            }
        }
    }

    /// Best-first search: `f(item, bound2)` returns the item's squared distance, and items whose
    /// box is farther than the best so far are skipped. Returns the best `(item, dist2)`; ties go
    /// to the lowest item.
    pub fn nearest(&self, p: &V3, max_dist2: f64, mut f: impl FnMut(u32) -> f64) -> Option<(u32, f64)> {
        if self.nodes.is_empty() {
            return None;
        }
        let mut best: Option<(u32, f64)> = None;
        let mut bound = max_dist2;
        let mut stack: Vec<(u32, f64)> = Vec::with_capacity(64);
        stack.push((0, point_box_dist2(p, &self.nodes[0].lo, &self.nodes[0].hi)));
        while let Some((i, d2)) = stack.pop() {
            if d2 > bound {
                continue;
            }
            let n = &self.nodes[i as usize];
            if n.is_leaf() {
                for &it in &self.order[n.start as usize..(n.start + n.count) as usize] {
                    let d = f(it);
                    let better = match best {
                        None => d <= bound,
                        Some((bi, bd)) => d < bd || (d == bd && it < bi),
                    };
                    if better {
                        best = Some((it, d));
                        bound = d;
                    }
                }
            } else {
                let (l, r) = (i + 1, n.right);
                let dl = point_box_dist2(p, &self.nodes[l as usize].lo, &self.nodes[l as usize].hi);
                let dr = point_box_dist2(p, &self.nodes[r as usize].lo, &self.nodes[r as usize].hi);
                if dl <= dr {
                    stack.push((r, dr));
                    stack.push((l, dl));
                } else {
                    stack.push((l, dl));
                    stack.push((r, dr));
                }
            }
        }
        best
    }
}

fn build_rec(boxes: &[Aabb], cent: &[V3], order: &mut [u32], start: usize, end: usize, nodes: &mut Vec<Node>) -> u32 {
    let mut lo = [f64::INFINITY; 3];
    let mut hi = [f64::NEG_INFINITY; 3];
    let mut clo = [f64::INFINITY; 3];
    let mut chi = [f64::NEG_INFINITY; 3];
    for &i in &order[start..end] {
        let b = &boxes[i as usize];
        let c = &cent[i as usize];
        for k in 0..3 {
            lo[k] = lo[k].min(b.0[k]);
            hi[k] = hi[k].max(b.1[k]);
            clo[k] = clo[k].min(c[k]);
            chi[k] = chi[k].max(c[k]);
        }
    }
    let me = nodes.len() as u32;
    nodes.push(Node { lo, hi, start: start as u32, count: (end - start) as u32, right: 0, pad: 0 });
    if end - start <= LEAF {
        return me;
    }
    let ext = [chi[0] - clo[0], chi[1] - clo[1], chi[2] - clo[2]];
    let axis = if ext[0] >= ext[1] && ext[0] >= ext[2] {
        0
    } else if ext[1] >= ext[2] {
        1
    } else {
        2
    };
    let m = (start + end) / 2;
    order[start..end].select_nth_unstable_by(m - start, |&a, &b| {
        cent[a as usize][axis].total_cmp(&cent[b as usize][axis]).then(a.cmp(&b))
    });
    build_rec(boxes, cent, order, start, m, nodes);
    let right = build_rec(boxes, cent, order, m, end, nodes);
    let n = &mut nodes[me as usize];
    n.count = 0;
    n.right = right;
    me
}

/// The closest surface point to a query point.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Nearest {
    pub point: V3,
    pub distance: f64,
    pub tri: u32,
}

/// One crossing of a ray with the surface.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RayHit {
    /// Distance along the (unit) direction, mm.
    pub t: f64,
    pub point: V3,
    pub tri: u32,
    /// Unit outward normal of the triangle hit.
    pub normal: V3,
    /// True when the ray enters the solid here (it meets the outside of the face).
    pub entering: bool,
}

/// Where a point is relative to a closed mesh. Decided with exact predicates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Location {
    Inside,
    Outside,
    /// Exactly on the surface.
    Boundary,
}

/// Closed outlines where a plane cuts the mesh.
#[derive(Clone, Debug, PartialEq)]
pub struct Section {
    /// Each loop is closed (the last point joins the first) and runs counter-clockwise around
    /// material when seen from the tip of the plane normal.
    pub loops: Vec<Vec<V3>>,
    /// Enclosed area in mm2 (holes subtracted).
    pub area: f64,
    /// Chains that did not close (0 for a valid closed mesh).
    pub open_chains: usize,
}

/// A mesh with its search tree.
#[derive(Clone, Debug)]
pub struct MeshIndex {
    pub(crate) verts: Vec<V3>,
    pub(crate) tris: Vec<[u32; 3]>,
    pub(crate) src: Vec<u32>,
    pub(crate) tree: Tree,
    /// One vertex of every connected component.
    pub(crate) reps: Vec<u32>,
}

impl MeshIndex {
    pub fn new(mesh: &Mesh) -> MeshIndex {
        let verts = mesh.verts.clone();
        let tris = mesh.tris.clone();
        let mut src = mesh.src.clone();
        src.resize(tris.len(), 0);
        let boxes: Vec<Aabb> = tris.iter().map(|t| tri_box(&[verts[t[0] as usize], verts[t[1] as usize], verts[t[2] as usize]])).collect();
        let tree = Tree::build(&boxes);
        let reps = component_reps(verts.len(), &tris);
        MeshIndex { verts, tris, src, tree, reps }
    }

    /// Assembles an index from a mesh and a tree already built for it (see [`Tree::read_from`]).
    /// The tree must have been built over exactly these triangles.
    pub fn from_parts(verts: Vec<V3>, tris: Vec<[u32; 3]>, src: Vec<u32>, tree: Tree) -> Result<MeshIndex, String> {
        if tree.len() != tris.len() {
            return Err(format!("the tree covers {} triangles, the mesh has {}", tree.len(), tris.len()));
        }
        if tris.iter().any(|t| t.iter().any(|&v| v as usize >= verts.len())) {
            return Err("a triangle refers to a vertex that does not exist".into());
        }
        let mut src = src;
        src.resize(tris.len(), 0);
        let reps = component_reps(verts.len(), &tris);
        Ok(MeshIndex { verts, tris, src, tree, reps })
    }

    /// Builds the index from owned parts without copying them.
    pub fn from_owned(verts: Vec<V3>, tris: Vec<[u32; 3]>, src: Vec<u32>) -> MeshIndex {
        let boxes: Vec<Aabb> = tris.iter().map(|t| tri_box(&[verts[t[0] as usize], verts[t[1] as usize], verts[t[2] as usize]])).collect();
        let tree = Tree::build(&boxes);
        let mut src = src;
        src.resize(tris.len(), 0);
        let reps = component_reps(verts.len(), &tris);
        MeshIndex { verts, tris, src, tree, reps }
    }

    /// The same mesh after a rigid motion. The tree keeps its shape and is refitted, which is
    /// much cheaper than a rebuild.
    pub fn transformed(&self, r: &Rigid) -> MeshIndex {
        let verts: Vec<V3> = self.verts.iter().map(|&p| r.apply(p)).collect();
        let boxes: Vec<Aabb> =
            self.tris.iter().map(|t| tri_box(&[verts[t[0] as usize], verts[t[1] as usize], verts[t[2] as usize]])).collect();
        let mut tree = self.tree.clone();
        tree.refit(&boxes);
        MeshIndex { verts, tris: self.tris.clone(), src: self.src.clone(), tree, reps: self.reps.clone() }
    }

    pub fn to_mesh(&self) -> Mesh {
        Mesh { verts: self.verts.clone(), tris: self.tris.clone(), src: self.src.clone() }
    }

    pub fn len(&self) -> usize {
        self.tris.len()
    }

    pub fn is_empty(&self) -> bool {
        self.tris.is_empty()
    }

    pub fn verts(&self) -> &[V3] {
        &self.verts
    }

    pub fn tris(&self) -> &[[u32; 3]] {
        &self.tris
    }

    pub fn tree(&self) -> &Tree {
        &self.tree
    }

    #[inline]
    pub fn tri(&self, i: u32) -> [V3; 3] {
        let t = self.tris[i as usize];
        [self.verts[t[0] as usize], self.verts[t[1] as usize], self.verts[t[2] as usize]]
    }

    /// Source id of a triangle (0 = unknown).
    #[inline]
    pub fn source(&self, i: u32) -> u32 {
        self.src[i as usize]
    }

    /// Unit outward normal of a triangle.
    #[inline]
    pub fn normal(&self, i: u32) -> V3 {
        unit(tri_normal(&self.tri(i)))
    }

    pub fn bounds(&self) -> Option<Aabb> {
        self.tree.root_box()
    }

    /// Calls `f` for every triangle whose box overlaps `q`.
    pub fn in_box(&self, q: &Aabb, mut f: impl FnMut(u32)) {
        self.tree.in_box(q, |i| {
            let (lo, hi) = tri_box(&self.tri(i));
            if boxes_overlap(&lo, &hi, &q.0, &q.1) {
                f(i);
            }
        });
    }

    /// The closest surface point to `p`. `None` only for an empty mesh.
    pub fn nearest(&self, p: V3) -> Option<Nearest> {
        self.nearest_within(p, f64::INFINITY)
    }

    /// The closest surface point no farther than `max_distance`.
    pub fn nearest_within(&self, p: V3, max_distance: f64) -> Option<Nearest> {
        let (tri, d2) = self.tree.nearest(&p, max_distance * max_distance, |i| {
            let q = crate::tritri::closest_on_tri(&p, &self.tri(i));
            dot(sub(q, p), sub(q, p))
        })?;
        let point = crate::tritri::closest_on_tri(&p, &self.tri(tri));
        Some(Nearest { point, distance: d2.sqrt(), tri })
    }

    /// Every crossing of the ray from `origin` along `dir` within `max_distance`, nearest first.
    /// `dir` need not be unit; `t` is in mm. A ray through a shared edge reports both faces.
    pub fn ray(&self, origin: V3, dir: V3, max_distance: f64) -> Vec<RayHit> {
        let d = unit(dir);
        let mut hits = Vec::new();
        if d == [0.0; 3] {
            return hits;
        }
        self.tree.along_ray(&origin, &d, max_distance, |i| {
            let t = self.tri(i);
            if let Some(tt) = ray_tri(&origin, &d, &t) {
                if tt >= 0.0 && tt <= max_distance {
                    let n = unit(tri_normal(&t));
                    hits.push(RayHit { t: tt, point: add(origin, scale(d, tt)), tri: i, normal: n, entering: dot(n, d) < 0.0 });
                }
            }
        });
        hits.sort_by(|a, b| a.t.total_cmp(&b.t).then(a.tri.cmp(&b.tri)));
        hits
    }

    /// The first crossing farther than `min_t` along unit `dir` among the triangles `take` accepts.
    pub(crate) fn ray_first_where(&self, origin: &V3, dir: &V3, min_t: f64, take: impl Fn(u32) -> bool) -> Option<(f64, u32)> {
        // Depth-first, near child first, pruning by the best hit so far.
        if self.tree.nodes.is_empty() {
            return None;
        }
        let nodes = &self.tree.nodes;
        let mut best: Option<(f64, u32)> = None;
        let mut tmax = f64::INFINITY;
        let mut stack: Vec<u32> = Vec::with_capacity(64);
        stack.push(0);
        while let Some(i) = stack.pop() {
            let n = &nodes[i as usize];
            if !ray_box(origin, dir, tmax, &n.lo, &n.hi) {
                continue;
            }
            if n.is_leaf() {
                for &it in &self.tree.order[n.start as usize..(n.start + n.count) as usize] {
                    if !take(it) {
                        continue;
                    }
                    if let Some(t) = ray_tri(origin, dir, &self.tri(it)) {
                        if t > min_t && (t < tmax || (t == tmax && best.map_or(true, |b| it < b.1))) {
                            tmax = t;
                            best = Some((t, it));
                        }
                    }
                }
            } else {
                let (l, r) = (i + 1, n.right);
                // Visit the child whose centre is nearer along the ray first.
                let cl = dot(sub(mid(nodes[l as usize].lo, nodes[l as usize].hi), *origin), *dir);
                let cr = dot(sub(mid(nodes[r as usize].lo, nodes[r as usize].hi), *origin), *dir);
                if cl <= cr {
                    stack.push(r);
                    stack.push(l);
                } else {
                    stack.push(l);
                    stack.push(r);
                }
            }
        }
        best
    }

    /// Exact point-in-solid test. A segment from `p` to a far point is counted against every
    /// triangle it may cross with exact orientation predicates; a segment that meets an edge or
    /// a vertex is discarded and another direction tried, so the answer never depends on a
    /// tolerance.
    pub fn locate(&self, p: V3) -> Location {
        let Some((lo, hi)) = self.bounds() else { return Location::Outside };
        let mut outside = false;
        for k in 0..3 {
            outside |= p[k] < lo[k] || p[k] > hi[k];
        }
        if outside {
            return Location::Outside;
        }
        let reach = (0..3).fold(0.0f64, |m, k| m.max(hi[k] - lo[k]));
        let far = 4.0 * reach + 1.0;
        let mut seed = 0x9E37_79B9_7F4A_7C15u64;
        let mut cand: Vec<u32> = Vec::new();
        'dir: for _ in 0..256 {
            let mut d = [0.0; 3];
            for x in &mut d {
                seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                *x = ((seed >> 11) as f64 / (1u64 << 53) as f64) * 2.0 - 1.0;
            }
            let d = unit(d);
            if d == [0.0; 3] {
                continue;
            }
            let dv = scale(d, far);
            let q = add(p, dv);
            cand.clear();
            self.tree.along_ray(&p, &dv, 1.0, |i| cand.push(i));
            let mut wind = 0i32;
            for &ti in &cand {
                let [a, b, c] = self.tri(ti);
                let sp = orient3d(&a, &b, &c, &p);
                let sq = orient3d(&a, &b, &c, &q);
                if sp == 0 {
                    if sq == 0 {
                        continue 'dir;
                    }
                    let e = [orient3d(&a, &b, &q, &p), orient3d(&b, &c, &q, &p), orient3d(&c, &a, &q, &p)];
                    if e.iter().all(|&x| x >= 0) || e.iter().all(|&x| x <= 0) {
                        return Location::Boundary;
                    }
                    continue;
                }
                if sq == 0 {
                    continue 'dir;
                }
                if sp == sq {
                    continue;
                }
                let e = [orient3d(&p, &q, &a, &b), orient3d(&p, &q, &b, &c), orient3d(&p, &q, &c, &a)];
                let pos = e.iter().any(|&x| x > 0);
                let neg = e.iter().any(|&x| x < 0);
                if pos && neg {
                    continue;
                }
                if e.contains(&0) {
                    continue 'dir;
                }
                wind += if sp < 0 { 1 } else { -1 };
            }
            return if wind != 0 { Location::Inside } else { Location::Outside };
        }
        // 256 generic directions all met an edge exactly: only a point on the surface does that.
        Location::Boundary
    }

    /// The outlines where the plane through `origin` with normal `normal` cuts the mesh.
    /// A vertex exactly on the plane counts as above it, so outlines always close.
    pub fn section(&self, origin: V3, normal: V3) -> Section {
        let n = unit(normal);
        let mut out = Section { loops: Vec::new(), area: 0.0, open_chains: 0 };
        if n == [0.0; 3] || self.is_empty() {
            return out;
        }
        let h = |p: V3| dot(sub(p, origin), n);
        let above = |p: V3| h(p) >= 0.0;
        let mut hit: Vec<u32> = Vec::new();
        self.tree.walk(
            |lo, hi| {
                // Box against plane: the projected half-extent reaches the plane.
                let c = mid(*lo, *hi);
                let e = scale(sub(*hi, *lo), 0.5);
                let r = e[0] * n[0].abs() + e[1] * n[1].abs() + e[2] * n[2].abs();
                h(c).abs() <= r * (1.0 + 1e-12) + 1e-12
            },
            &mut |i| hit.push(i),
        );
        hit.sort_unstable();
        // Each crossing triangle gives one directed segment between two mesh edges.
        let key = |a: u32, b: u32| if a < b { (a, b) } else { (b, a) };
        let mut segs: Vec<((u32, u32), (u32, u32))> = Vec::new();
        for &ti in &hit {
            let t = self.tris[ti as usize];
            let s = [above(self.verts[t[0] as usize]), above(self.verts[t[1] as usize]), above(self.verts[t[2] as usize])];
            if s[0] == s[1] && s[1] == s[2] {
                continue;
            }
            // Rotate so that vertex 0 is alone on its side.
            let k = if s[1] == s[2] {
                0
            } else if s[0] == s[2] {
                1
            } else {
                2
            };
            let (a, b, c) = (t[k], t[(k + 1) % 3], t[(k + 2) % 3]);
            // Lone vertex above: material lies to the left going from edge ab to edge ca
            // reversed; keep loops counter-clockwise seen from the normal.
            if s[k] {
                segs.push((key(a, b), key(c, a)));
            } else {
                segs.push((key(c, a), key(a, b)));
            }
        }
        if segs.is_empty() {
            return out;
        }
        let point = |e: (u32, u32)| -> V3 {
            let (p, q) = (self.verts[e.0 as usize], self.verts[e.1 as usize]);
            let (hp, hq) = (h(p), h(q));
            let d = hp - hq;
            let t = if d != 0.0 { (hp / d).clamp(0.0, 1.0) } else { 0.5 };
            add(p, scale(sub(q, p), t))
        };
        segs.sort_unstable();
        let mut used = vec![false; segs.len()];
        // Plane basis for the area.
        let ax = if n[0].abs() <= n[1].abs() && n[0].abs() <= n[2].abs() {
            [1.0, 0.0, 0.0]
        } else if n[1].abs() <= n[2].abs() {
            [0.0, 1.0, 0.0]
        } else {
            [0.0, 0.0, 1.0]
        };
        let u = unit(cross(n, ax));
        let w = cross(n, u);
        for s0 in 0..segs.len() {
            if used[s0] {
                continue;
            }
            let start = segs[s0].0;
            let mut lp = vec![point(start)];
            let mut cur = s0;
            let mut closed = false;
            loop {
                used[cur] = true;
                let next = segs[cur].1;
                if next == start {
                    closed = true;
                    break;
                }
                lp.push(point(next));
                // The unused segment that starts where this one ends.
                let lo = segs.partition_point(|s| s.0 < next);
                let mut found = None;
                let mut j = lo;
                while j < segs.len() && segs[j].0 == next {
                    if !used[j] {
                        found = Some(j);
                        break;
                    }
                    j += 1;
                }
                match found {
                    Some(j) => cur = j,
                    None => break,
                }
            }
            if closed {
                let mut a2 = 0.0;
                for i in 0..lp.len() {
                    let (p, q) = (sub(lp[i], origin), sub(lp[(i + 1) % lp.len()], origin));
                    a2 += dot(p, u) * dot(q, w) - dot(q, u) * dot(p, w);
                }
                out.area += 0.5 * a2;
                out.loops.push(lp);
            } else {
                out.open_chains += 1;
            }
        }
        out
    }
}

/// Möller–Trumbore, with a hair of slack on the edges so a ray cannot slip between two
/// triangles that share an edge. `d` is unit.
#[inline]
pub(crate) fn ray_tri(o: &V3, d: &V3, t: &[V3; 3]) -> Option<f64> {
    const SLACK: f64 = 1e-12;
    let e1 = sub(t[1], t[0]);
    let e2 = sub(t[2], t[0]);
    let p = cross(*d, e2);
    let det = dot(e1, p);
    if det == 0.0 || !det.is_finite() {
        return None;
    }
    let inv = 1.0 / det;
    let s = sub(*o, t[0]);
    let u = dot(s, p) * inv;
    if !(-SLACK..=1.0 + SLACK).contains(&u) {
        return None;
    }
    let q = cross(s, e1);
    let v = dot(*d, q) * inv;
    if v < -SLACK || u + v > 1.0 + SLACK {
        return None;
    }
    let tt = dot(e2, q) * inv;
    if tt.is_finite() {
        Some(tt)
    } else {
        None
    }
}

/// One vertex index per connected component (connected through shared vertex indices).
fn component_reps(nverts: usize, tris: &[[u32; 3]]) -> Vec<u32> {
    let mut parent: Vec<u32> = (0..nverts as u32).collect();
    fn find(p: &mut [u32], mut x: u32) -> u32 {
        while p[x as usize] != x {
            p[x as usize] = p[p[x as usize] as usize];
            x = p[x as usize];
        }
        x
    }
    let mut used = vec![false; nverts];
    for t in tris {
        for &v in &t[1..] {
            let a = find(&mut parent, t[0]);
            let b = find(&mut parent, v);
            if a != b {
                // Lower index becomes the root: deterministic representatives.
                let (lo, hi) = if a < b { (a, b) } else { (b, a) };
                parent[hi as usize] = lo;
            }
        }
        for &v in t {
            used[v as usize] = true;
        }
    }
    let mut reps = Vec::new();
    for v in 0..nverts as u32 {
        if used[v as usize] && find(&mut parent, v) == v {
            reps.push(v);
        }
    }
    reps
}
