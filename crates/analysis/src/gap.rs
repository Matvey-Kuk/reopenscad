//! `gap` and `overlap`.

use crate::index::{box_dist2, boxes_overlap, tri_box, Aabb, Location, MeshIndex};
use crate::tritri::{touch_point, tri_tri_closest, tri_tri_intersect};
use crate::v::*;
use crate::Unknown;
use reopenscad_geom::{boolean, Mesh, Op};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

/// How two solids stand to each other.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Relation {
    /// Disjoint: the distance is positive.
    Apart,
    /// The surfaces meet (they touch or cross).
    Contact,
    /// `a` (or one of its pieces) lies wholly inside `b` without touching it.
    AInsideB,
    /// `b` (or one of its pieces) lies wholly inside `a` without touching it.
    BInsideA,
}

/// Result of [`gap`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Gap {
    /// Smallest distance between the two solids in mm; 0 when they touch or overlap.
    pub distance: f64,
    pub relation: Relation,
    /// Closest point on `a` and on `b` (the same point when they touch).
    pub point_a: V3,
    pub point_b: V3,
    /// The triangles the closest points lie on, and their source ids. `None` for containment
    /// without contact.
    pub tri_a: Option<u32>,
    pub tri_b: Option<u32>,
    pub src_a: u32,
    pub src_b: u32,
}

impl Gap {
    /// Where to point the user: midway between the closest points.
    pub fn at(&self) -> V3 {
        mid(self.point_a, self.point_b)
    }
}

#[derive(Clone, Copy)]
struct Best {
    d2: f64,
    ta: u32,
    tb: u32,
    pa: V3,
    pb: V3,
}

impl Best {
    fn beats(&self, o: &Best) -> bool {
        self.d2 < o.d2 || (self.d2 == o.d2 && (self.ta, self.tb) < (o.ta, o.tb))
    }
}

/// State shared by the workers of one search.
struct Shared {
    /// Bits of the smallest squared distance found so far (non-negative floats order like
    /// their bits).
    bound: AtomicU64,
    /// Lowest task that found two triangles in contact.
    contact: AtomicUsize,
}

/// Distance from a triangle to the plane of another when it lies wholly on one side of it: a
/// cheap lower bound on their distance (0 when it straddles the plane).
#[inline]
fn off_plane(t: &[V3; 3], n: &V3, p: &V3) -> f64 {
    let (x, y, z) = (dot(sub(t[0], *p), *n), dot(sub(t[1], *p), *n), dot(sub(t[2], *p), *n));
    let (lo, hi) = (x.min(y).min(z), x.max(y).max(z));
    if lo > 0.0 {
        lo
    } else if hi < 0.0 {
        -hi
    } else {
        0.0
    }
}

/// Searches the subtree of `a` under `root_a` against all of `b`. Returns the closest pair in
/// it, or the first pair of triangles in contact (in an order that does not depend on the bound).
fn search(a: &MeshIndex, b: &MeshIndex, root_a: u32, task: usize, shared: &Shared) -> (Best, Option<(u32, u32)>) {
    let mut best = Best { d2: f64::INFINITY, ta: 0, tb: 0, pa: [0.0; 3], pb: [0.0; 3] };
    let (an, bn) = (&a.tree.nodes, &b.tree.nodes);
    let mut stack: Vec<(u32, u32, f64)> = Vec::with_capacity(128);
    let r = &an[root_a as usize];
    stack.push((root_a, 0, box_dist2(&r.lo, &r.hi, &bn[0].lo, &bn[0].hi)));
    let mut boxes_b: Vec<(u32, [V3; 3], Aabb, V3)> = Vec::with_capacity(8);
    while let Some((ia, ib, lb)) = stack.pop() {
        if shared.contact.load(Ordering::Relaxed) < task {
            break;
        }
        // Equal bounds are still visited, so ties resolve the same way in any order.
        let bound = f64::from_bits(shared.bound.load(Ordering::Relaxed)) * (1.0 + 1e-12);
        if lb > bound {
            continue;
        }
        let (na, nb) = (&an[ia as usize], &bn[ib as usize]);
        if na.is_leaf() && nb.is_leaf() {
            boxes_b.clear();
            for &tb in &b.tree.order[nb.start as usize..(nb.start + nb.count) as usize] {
                let t = b.tri(tb);
                boxes_b.push((tb, t, tri_box(&t), unit(tri_normal(&t))));
            }
            for &ta in &a.tree.order[na.start as usize..(na.start + na.count) as usize] {
                let t = a.tri(ta);
                let (alo, ahi) = tri_box(&t);
                let na = unit(tri_normal(&t));
                for (tb, u, (blo, bhi), nb) in &boxes_b {
                    let bd = box_dist2(&alo, &ahi, blo, bhi);
                    if bd > bound {
                        continue;
                    }
                    if bd == 0.0 && boxes_overlap(&alo, &ahi, blo, bhi) {
                        if tri_tri_intersect(&t, u) {
                            shared.contact.fetch_min(task, Ordering::Relaxed);
                            return (best, Some((ta, *tb)));
                        }
                    } else {
                        let lb = off_plane(u, &na, &t[0]).max(off_plane(&t, nb, &u[0])) * (1.0 - 1e-12);
                        if lb * lb > bound {
                            continue;
                        }
                    }
                    let (d2, pa, pb) = tri_tri_closest(&t, u);
                    let c = Best { d2, ta, tb: *tb, pa, pb };
                    if c.beats(&best) {
                        best = c;
                        shared.bound.fetch_min(d2.to_bits(), Ordering::Relaxed);
                    }
                }
            }
            continue;
        }
        // Split the larger box (or the only one that can be split).
        let size = |lo: &V3, hi: &V3| {
            let d = sub(*hi, *lo);
            dot(d, d)
        };
        let split_a = !na.is_leaf() && (nb.is_leaf() || size(&na.lo, &na.hi) >= size(&nb.lo, &nb.hi));
        let (p, q) = if split_a { ((ia + 1, ib), (na.right, ib)) } else { ((ia, ib + 1), (ia, nb.right)) };
        let d = |x: (u32, u32)| box_dist2(&an[x.0 as usize].lo, &an[x.0 as usize].hi, &bn[x.1 as usize].lo, &bn[x.1 as usize].hi);
        let (dp, dq) = (d(p), d(q));
        // Nearer pair on top of the stack.
        if dp <= dq {
            stack.push((q.0, q.1, dq));
            stack.push((p.0, p.1, dp));
        } else {
            stack.push((p.0, p.1, dp));
            stack.push((q.0, q.1, dq));
        }
    }
    (best, None)
}

/// Smallest distance between two solids, exact on their triangles.
///
/// Method: the two trees are descended together, nearest boxes first, skipping pairs of boxes
/// farther apart than the best distance so far. Every surviving triangle pair is measured
/// (vertex-face and edge-edge closest points); pairs whose boxes overlap are first tested for
/// intersection with exact predicates, and a hit ends the search with distance 0. One vertex
/// of every connected piece is also located in the other solid with the exact point-in-solid
/// test, so a part wholly inside another reports 0 too.
///
/// Accuracy: the distance is the true minimum over the faceted surfaces up to floating-point
/// rounding of the closest-point formulas (relative error about 1e-12). Whether the solids
/// touch is decided exactly. Large inputs are searched on several threads; the result,
/// including which triangles are reported, does not depend on their timing.
pub fn gap(a: &MeshIndex, b: &MeshIndex) -> Result<Gap, Unknown> {
    if a.is_empty() {
        return Err(Unknown::Empty("first solid"));
    }
    if b.is_empty() {
        return Err(Unknown::Empty("second solid"));
    }
    let threads = if a.len() + b.len() < 20_000 { 1 } else { std::thread::available_parallelism().map_or(1, |x| x.get()) };
    // Tasks: subtrees of `a`, in a fixed order.
    let mut tasks: Vec<u32> = vec![0];
    while threads > 1 && tasks.len() < 8 * threads {
        let mut next = Vec::with_capacity(2 * tasks.len());
        let mut split = false;
        for &t in &tasks {
            let n = &a.tree.nodes[t as usize];
            if n.is_leaf() {
                next.push(t);
            } else {
                next.push(t + 1);
                next.push(n.right);
                split = true;
            }
        }
        tasks = next;
        if !split {
            break;
        }
    }
    // A vertex strictly inside the other solid already means distance 0; the search then only
    // has to tell overlap from containment, which needs no distances.
    let inside = match piece_inside(a, b) {
        Some(p) => Some((p, Relation::AInsideB)),
        None => piece_inside(b, a).map(|p| (p, Relation::BInsideA)),
    };
    let start = if inside.is_some() { 0.0f64 } else { f64::INFINITY };
    let shared = Shared { bound: AtomicU64::new(start.to_bits()), contact: AtomicUsize::new(usize::MAX) };
    let mut results: Vec<(usize, Best, Option<(u32, u32)>)> = Vec::with_capacity(tasks.len());
    if threads == 1 {
        for (k, &t) in tasks.iter().enumerate() {
            let (best, hit) = search(a, b, t, k, &shared);
            results.push((k, best, hit));
        }
    } else {
        let next = AtomicUsize::new(0);
        std::thread::scope(|s| {
            let hs: Vec<_> = (0..threads.min(tasks.len()))
                .map(|_| {
                    let (next, shared, tasks) = (&next, &shared, &tasks);
                    s.spawn(move || {
                        let mut out = Vec::new();
                        loop {
                            let k = next.fetch_add(1, Ordering::Relaxed);
                            if k >= tasks.len() || shared.contact.load(Ordering::Relaxed) < k {
                                break;
                            }
                            let (best, hit) = search(a, b, tasks[k], k, shared);
                            out.push((k, best, hit));
                        }
                        out
                    })
                })
                .collect();
            for h in hs {
                results.extend(h.join().expect("gap worker panicked"));
            }
        });
    }
    // The contact of the lowest task wins; every lower task ran to its end without one.
    results.sort_by_key(|r| r.0);
    if let Some((_, _, Some((ta, tb)))) = results.iter().find(|r| r.2.is_some()) {
        let p = touch_point(&a.tri(*ta), &b.tri(*tb));
        return Ok(Gap {
            distance: 0.0,
            relation: Relation::Contact,
            point_a: p,
            point_b: p,
            tri_a: Some(*ta),
            tri_b: Some(*tb),
            src_a: a.source(*ta),
            src_b: b.source(*tb),
        });
    }
    // No triangles meet. A piece of one solid lying wholly inside the other is still distance 0.
    if let Some((p, relation)) = inside {
        return Ok(Gap { distance: 0.0, relation, point_a: p, point_b: p, tri_a: None, tri_b: None, src_a: 0, src_b: 0 });
    }
    let mut best = Best { d2: f64::INFINITY, ta: 0, tb: 0, pa: [0.0; 3], pb: [0.0; 3] };
    for (_, c, _) in &results {
        if c.beats(&best) {
            best = *c;
        }
    }
    if !best.d2.is_finite() {
        return Err(Unknown::NotConverged("no triangle pair could be measured".into()));
    }
    Ok(Gap {
        distance: best.d2.sqrt(),
        relation: Relation::Apart,
        point_a: best.pa,
        point_b: best.pb,
        tri_a: Some(best.ta),
        tri_b: Some(best.tb),
        src_a: a.source(best.ta),
        src_b: b.source(best.tb),
    })
}

/// [`gap`] after moving `a` by `pose`.
pub fn gap_moved(a: &MeshIndex, b: &MeshIndex, pose: &Rigid) -> Result<Gap, Unknown> {
    gap(&a.transformed(pose), b)
}

/// A vertex of some connected piece of `inner` that is strictly inside `outer`, if any.
pub(crate) fn piece_inside(inner: &MeshIndex, outer: &MeshIndex) -> Option<V3> {
    let (lo, hi) = outer.bounds()?;
    for &v in &inner.reps {
        let p = inner.verts[v as usize];
        if (0..3).any(|k| p[k] < lo[k] || p[k] > hi[k]) {
            continue;
        }
        if outer.locate(p) == Location::Inside {
            return Some(p);
        }
    }
    None
}

/// Result of [`overlap`].
#[derive(Clone, Debug, PartialEq)]
pub struct Overlap {
    /// Shared volume in mm3; 0 when the solids only touch or are apart.
    pub volume: f64,
    /// Bounds and centroid of the shared region; `None` when there is none.
    pub bounds: Option<Aabb>,
    pub centroid: Option<V3>,
    /// A point inside the shared region, so inside both solids: its centroid when that lies
    /// inside it, else a point under its largest face, halfway through the region. `centroid` can lie outside both (a thread's overlap is a spiral around the axis).
    pub at: Option<V3>,
    /// The shared region itself (empty when there is none), for display.
    pub region: Mesh,
}

/// Shared volume of two solids: the volume of their exact boolean intersection.
pub fn overlap(a: &Mesh, b: &Mesh) -> Result<Overlap, Unknown> {
    if a.is_empty() {
        return Err(Unknown::Empty("first solid"));
    }
    if b.is_empty() {
        return Err(Unknown::Empty("second solid"));
    }
    let none = Overlap { volume: 0.0, bounds: None, centroid: None, at: None, region: Mesh::new() };
    if let (Some((alo, ahi)), Some((blo, bhi))) = (a.bounds(), b.bounds()) {
        if !boxes_overlap(&alo, &ahi, &blo, &bhi) {
            return Ok(none);
        }
    }
    let region = boolean(a, b, Op::Intersection).map_err(|e| Unknown::Boolean(e.to_string()))?;
    if region.is_empty() {
        return Ok(none);
    }
    let volume = region.volume().max(0.0);
    let bounds = region.bounds();
    let centroid = crate::surface::centroid(&region).ok();
    let at = point_inside(&region);
    Ok(Overlap { volume, bounds, centroid, at, region })
}

/// A point strictly inside a closed mesh: its centroid if that is inside, else a point under
/// one of its largest faces.
fn point_inside(region: &Mesh) -> Option<V3> {
    let index = MeshIndex::new(region);
    let inside = |p: V3| index.locate(p) == Location::Inside;
    let tris: Vec<[V3; 3]> = (0..index.len() as u32).map(|t| index.tri(t)).collect();
    if let Ok(c) = crate::surface::centroid(region) {
        if inside(c) {
            return Some(c);
        }
    }
    // under the largest faces: halfway to where the inward ray leaves the region
    let mut order: Vec<usize> = (0..tris.len()).collect();
    let area = |t: &[V3; 3]| norm(cross(sub(t[1], t[0]), sub(t[2], t[0])));
    order.sort_by(|&a, &b| area(&tris[b]).total_cmp(&area(&tris[a])).then(a.cmp(&b)));
    for &k in order.iter().take(64) {
        let t = &tris[k];
        let n = unit(cross(sub(t[1], t[0]), sub(t[2], t[0])));
        if n == [0.0; 3] {
            continue;
        }
        let p = scale(add(add(t[0], t[1]), t[2]), 1.0 / 3.0);
        let dir = scale(n, -1.0);
        let reach = index.ray(p, dir, f64::INFINITY).iter().map(|h| h.t).find(|&d| d > 0.0);
        if let Some(d) = reach {
            let q = add(p, scale(dir, 0.5 * d));
            if inside(q) {
                return Some(q);
            }
        }
    }
    None
}
