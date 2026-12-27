//! Takes out of a result the vertices it does not need.
//!
//! A boolean leaves vertices that carry no shape: where a cut crossed the
//! diagonal of a flat face, where an edge was split for a neighbour that
//! was then dropped, where two halves cut along one plane are joined again.
//! After rounding such a vertex lies a hair off the straight edge or flat
//! face it belongs to, the triangles around it are slivers (some turned
//! over), and a later operation that cuts along the same line meets a
//! zig-zag instead of a line. Left in, they multiply from one operation to
//! the next.
//!
//! A vertex goes when the surface stays the same without it, to within
//! [`tolerance`]:
//!
//! - all triangles around it lie in one plane; or
//! - it lies on a straight line between two of its neighbours, and the
//!   triangles on either side of that line lie in one plane each (a
//!   vertex in the middle of a straight edge); or
//! - a neighbouring vertex is at the same place within the tolerance (the
//!   two are then made one, and triangles that then lie on each other
//!   back to back, with nothing between them, go; of a corner of the
//!   shape and a vertex that is none, the corner is the one that stays,
//!   so a corner is where the operands put it and not a hair off); or
//! - it lies within the tolerance of an edge between two of its
//!   neighbours (a zero-angle wedge): the two triangles on that edge are
//!   split at it, and what then lies back to back goes (`seal`); or
//! - its three triangles lie flat on each other (a fin): the one
//!   triangle between its neighbours takes their place, or, if that
//!   triangle is there already the other way round, the whole skin goes.
//!
//! A vertex at a place where the mesh has another vertex is where the
//! surface touches itself (two sheets meeting in a point or along a
//! line, each with its own vertices). It stays in a flat face and on a
//! straight edge, needed for the shape or not: the other sheet rests on
//! it.
//!
//! Sources make no difference to this: a flat face is one face whatever
//! parts of the design it came from, so that a bar built from a hundred
//! pieces is a plain bar. Every triangle still has a source: a triangle
//! that fills a hole takes that of the largest triangle it replaces, and
//! two triangles swapped across an edge both take that of the larger.
//!
//! The hole is then filled with triangles between the remaining
//! neighbours. Two more steps follow (`flip_all`). Where a vertex in the
//! middle of a straight edge has to stay, because other faces meet there,
//! the triangle across the edge is split at it, so that no triangle spans
//! the edge with the vertex a hair off its middle. And the triangles of
//! each flat face are swapped, edge by edge, into their Delaunay
//! triangulation: the best-shaped triangles the vertices allow, and the
//! same ones for the same vertices whatever operation made them.
//! Swapping can lay the two sides of an empty pocket flat on each other
//! (the cut face of two halves joined again, where one half had a vertex
//! the other had lost); the vertices are then looked at once more, and
//! the pocket goes.
//!
//! "In one plane" and "straight" are judged with the tolerance, which is
//! the kernel's one tolerance, that of welding ([`crate::WELD`], a
//! billionth of the extent of the solid; for the result of an operation,
//! of its two operands together: [`crate::tolerance`]). An operation
//! tries finer ones as well when
//! the result tidied with this one fails its checks (see `boolean`). It
//! decides only whether a vertex is worth keeping, never what is inside
//! and what is outside. Everything that could break the mesh is checked
//! exactly: the hole is a simple polygon seen along its plane, every new
//! triangle faces the way the old ones did, and no new edge repeats an
//! existing one. A vertex that fails any of this stays.
//!
//! Only vertices of rebuilt triangles are looked at, so an operation never
//! changes its operands away from where they met.

use crate::mesh::{Mesh, SourceId};
use crate::predicates::{drop_axis, incircle, orient2d, P3};
use crate::hash::FastMap;
use std::collections::VecDeque;

const NONE: u32 = u32::MAX;

/// Vertices with more triangles around them than this are left alone.
const MAX_RING: usize = 64;

/// How far a vertex may be from the straight edge or flat face it is taken
/// out of: a billionth ([`crate::WELD`]) of its extent (see
/// [`crate::tolerance`]).
pub fn tolerance(m: &Mesh) -> f64 {
    m.bounds().map_or(0.0, |b| crate::weld::tolerance(&b, &b))
}

/// The tolerance as a fraction of the largest coordinate: that of welding.
const TOL: f64 = crate::weld::WELD;

/// The largest coordinate of the mesh, in size.
pub(crate) fn largest(m: &Mesh) -> f64 {
    let mut size = 0.0f64;
    for p in &m.verts {
        size = size.max(p[0].abs()).max(p[1].abs()).max(p[2].abs());
    }
    size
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

struct Tidy<'a> {
    verts: &'a mut [P3],
    tris: Vec<[u32; 3]>,
    src: Vec<SourceId>,
    alive: Vec<bool>,
    /// The triangles marked at the start and those made or changed since.
    changed: Vec<bool>,
    /// Per vertex, its place in `inc`, for the vertices that can be
    /// involved.
    slot: Vec<u32>,
    /// The living triangles at a vertex.
    inc: Vec<Vec<u32>>,
    /// The tolerance in units of the largest coordinate, and one over
    /// that coordinate: the comparisons are made on lengths in those
    /// units, so that their products neither underflow nor overflow
    /// whatever the size of the mesh.
    tol: f64,
    unit: f64,
    /// Edges that are not to be swapped away.
    locked: FastMap<(u32, u32), ()>,
}

/// What replaces the triangles around a vertex.
struct Plan {
    ring: Vec<u32>,
    new: Vec<([u32; 3], SourceId)>,
    /// A triangle away from the vertex that goes as well.
    dead: Option<u32>,
}

/// A copy of `mesh` without the vertices it does not need, and with the
/// triangles of each flat face brought into their standard arrangement
/// (see the module text). [`crate::boolean`] does this to what it rebuilds;
/// this does it to a whole mesh, for one that came from elsewhere.
pub fn tidy_all(mesh: &Mesh) -> Mesh {
    let mut m = mesh.clone();
    let size = largest(&m);
    let frac = if size > 0.0 { tolerance(&m) / size } else { TOL };
    tidy(&mut m, 0, &[], size, frac, &mut Vec::new());
    m
}

/// A [`Tidy`] over the triangles at the vertices marked in `cand`.
fn workspace<'a>(m: &'a mut Mesh, cand: &[bool], size: f64, tol: f64) -> Tidy<'a> {
    let nv = m.verts.len();
    let mut slot = vec![NONE; nv];
    let mut n_slots = 0u32;
    for t in &m.tris {
        if t.iter().any(|&v| cand[v as usize]) {
            for &v in t {
                if slot[v as usize] == NONE {
                    slot[v as usize] = n_slots;
                    n_slots += 1;
                }
            }
        }
    }
    let mut inc: Vec<Vec<u32>> = vec![Vec::new(); n_slots as usize];
    for (i, t) in m.tris.iter().enumerate() {
        for &v in t {
            let s = slot[v as usize];
            if s != NONE {
                inc[s as usize].push(i as u32);
            }
        }
    }
    Tidy {
        verts: &mut m.verts,
        alive: vec![true; m.tris.len()],
        changed: vec![false; m.tris.len()],
        tris: std::mem::take(&mut m.tris),
        src: std::mem::take(&mut m.src),
        slot,
        inc,
        tol,
        unit: 1.0 / size,
        locked: FastMap::default(),
    }
}

/// The edges between two vertices marked in `cand` that bound a flat face
/// (flat to within `tol` times `size`): their two triangles do not lie in
/// one plane (or it is not an edge of exactly two triangles).
pub(crate) fn fixed_edges(mesh: &Mesh, cand: &[bool], size: f64, tol: f64) -> Vec<(u32, u32)> {
    let mut m = mesh.clone();
    let work = workspace(&mut m, cand, size, tol);
    let mut out = Vec::new();
    for t in &work.tris {
        for k in 0..3 {
            let (x, y) = (t[k], t[(k + 1) % 3]);
            if x < y && cand[x as usize] && cand[y as usize] && work.fixed(x, y) {
                out.push((x, y));
            }
        }
    }
    out.sort_unstable();
    out
}

/// Brings the triangles of the flat faces at the vertices marked in `cand`
/// into their standard arrangement, flat being judged to within `tol`
/// times `size`, with the edges in `keep` made edges where they join two
/// vertices of one flat face, and kept. Marks the triangles changed in
/// `touched`; returns their number.
pub(crate) fn canon(m: &mut Mesh, cand: &[bool], size: f64, tol: f64, keep: &[(u32, u32)], touched: &mut [bool]) -> usize {
    let mut work = workspace(m, cand, size, tol);
    let mut n = 0;
    let mut again = Vec::new();
    for &(x, y) in keep {
        n += work.force(x, y);
        if !work.has_edge(x, y) {
            again.push((x, y));
        }
    }
    // An edge that could not be made may have had slivers in its way (a
    // vertex put on an edge next to another leaves one along the edge):
    // once more with the faces in their standard arrangement.
    if !again.is_empty() {
        n += work.flip_all(cand);
        for (x, y) in again {
            n += work.force(x, y);
        }
    }
    n += work.flip_all(cand);
    let Tidy { tris, src, changed, .. } = work;
    for (i, &c) in changed.iter().enumerate() {
        touched[i] |= c;
    }
    m.tris = tris;
    m.src = src;
    n
}

/// Takes the needless vertices out of `m`, looking only at the vertices of
/// the triangles from `first` on (see the module). `size` is the largest
/// coordinate the tolerance is taken from: for the result of an operation
/// that of its operands, whose faces are flat to within their own rounding
/// and no better. Returns how many changes were made, and in `touched`,
/// for every triangle of the mesh as it is afterwards, whether it is one
/// of those marked in `marked` (one mark per triangle; empty for those
/// from `first` on) or one that was made or changed here.
pub(crate) fn tidy(m: &mut Mesh, first: usize, marked: &[bool], size: f64, tol: f64, touched: &mut Vec<bool>) -> usize {
    let marked: Vec<bool> = if marked.len() == m.tris.len() { marked.to_vec() } else { (0..m.tris.len()).map(|t| t >= first).collect() };
    touched.clear();
    touched.extend_from_slice(&marked);
    if first >= m.tris.len() {
        return 0;
    }
    let nv = m.verts.len();
    let mut cand = vec![false; nv];
    for t in &m.tris[first..] {
        for &v in t {
            cand[v as usize] = true;
        }
    }
    let mut slot = vec![NONE; nv];
    let mut n_slots = 0u32;
    for t in &m.tris {
        if t.iter().any(|&v| cand[v as usize]) {
            for &v in t {
                if slot[v as usize] == NONE {
                    slot[v as usize] = n_slots;
                    n_slots += 1;
                }
            }
        }
    }
    let mut inc: Vec<Vec<u32>> = vec![Vec::new(); n_slots as usize];
    for (i, t) in m.tris.iter().enumerate() {
        for &v in t {
            let s = slot[v as usize];
            if s != NONE {
                inc[s as usize].push(i as u32);
            }
        }
    }
    if !(size > 0.0) || !size.is_finite() {
        return 0;
    }
    let mut work = Tidy {
        verts: &mut m.verts,
        alive: vec![true; m.tris.len()],
        changed: marked,
        tris: std::mem::take(&mut m.tris),
        src: std::mem::take(&mut m.src),
        slot,
        inc,
        tol,
        unit: 1.0 / size,
        locked: FastMap::default(),
    };
    let mut queue: VecDeque<u32> = (0..nv as u32).filter(|&v| cand[v as usize]).collect();
    // Vertices at a place where there is another one: there the surface
    // touches itself (two sheets meeting in a point or along an edge,
    // each with vertices of its own). Such a vertex stays where it is in
    // a flat face or on a straight edge, needed for the shape or not:
    // without it the other sheet would touch a triangle of this one
    // somewhere in its middle. (It still goes as part of a fin: two
    // sheets lying on each other.)
    let mut pinned = vec![false; nv];
    {
        let mut at: FastMap<[u64; 3], u32> = FastMap::default();
        for &v in &queue {
            let p = work.verts[v as usize];
            match at.entry([p[0].to_bits(), p[1].to_bits(), p[2].to_bits()]) {
                std::collections::hash_map::Entry::Occupied(e) => {
                    pinned[*e.get() as usize] = true;
                    pinned[v as usize] = true;
                }
                std::collections::hash_map::Entry::Vacant(e) => {
                    e.insert(v);
                }
            }
        }
    }
    let mut queued = cand.clone();
    // The vertices whose triangles are looked at for swapping: the
    // candidates and the neighbours of every vertex that went (the
    // triangles that fill its place are new, whoever their corners are).
    let mut near = cand.clone();
    let (mut removed, mut flipped) = (0, 0);
    for round in 0..4 {
        while let Some(v) = queue.pop_front() {
            queued[v as usize] = false;
            let ring = match work.seal(v).or_else(|| work.collapse(v)) {
                Some(ring) => ring,
                None => {
                    let Some(plan) = work.plan(v, pinned[v as usize]) else { continue };
                    work.apply(v, &plan);
                    plan.ring
                }
            };
            removed += 1;
            for &r in &ring {
                near[r as usize] = true;
                if cand[r as usize] && !queued[r as usize] {
                    queued[r as usize] = true;
                    queue.push_back(r);
                }
            }
        }
        flipped += work.flip_all(&near);
        // The swaps can lay two triangles flat on each other, back to
        // back (an empty pocket whose two sides now have the same
        // triangles): look once more for vertices to make one.
        let mut merged = false;
        for v in 0..nv as u32 {
            if !cand[v as usize] {
                continue;
            }
            if let Some(ring) = work.collapse(v) {
                merged = true;
                removed += 1;
                for &r in &ring {
                    near[r as usize] = true;
                    if cand[r as usize] && !queued[r as usize] {
                        queued[r as usize] = true;
                        queue.push_back(r);
                    }
                }
            }
        }
        if !merged {
            break;
        }
        if round == 3 {
            flipped += work.flip_all(&near);
        }
    }
    let Tidy { tris, src, alive, changed, .. } = work;
    if removed == 0 && flipped == 0 {
        m.tris = tris;
        m.src = src;
        return 0;
    }
    // Drop the dead triangles and the vertices no longer in use.
    let mut id = vec![NONE; nv];
    let mut verts: Vec<P3> = Vec::with_capacity(nv);
    let mut out_tris = Vec::with_capacity(tris.len());
    touched.clear();
    let mut out_src = Vec::with_capacity(tris.len());
    for (i, t) in tris.iter().enumerate() {
        if !alive[i] {
            continue;
        }
        out_tris.push(t.map(|v| {
            if id[v as usize] == NONE {
                id[v as usize] = verts.len() as u32;
                verts.push(m.verts[v as usize]);
            }
            id[v as usize]
        }));
        out_src.push(src[i]);
        touched.push(changed[i]);
    }
    m.verts = verts;
    m.tris = out_tris;
    m.src = out_src;
    removed + flipped
}

impl Tidy<'_> {
    /// `a - b` in units of the largest coordinate.
    fn rel(&self, a: &P3, b: &P3) -> P3 {
        let d = sub(a, b);
        [d[0] * self.unit, d[1] * self.unit, d[2] * self.unit]
    }

    fn at(&self, v: u32) -> &[u32] {
        &self.inc[self.slot[v as usize] as usize]
    }

    /// The triangles around `v` in order: the ring of neighbours `r`, with
    /// triangle `i` being `(v, r[i], r[i + 1])`, and each triangle's
    /// source. `None` unless they form one closed fan.
    fn ring(&self, v: u32) -> Option<(Vec<u32>, Vec<SourceId>)> {
        let star = self.at(v);
        let k = star.len();
        if !(3..=MAX_RING).contains(&k) {
            return None;
        }
        // (from, to, source) of the edge opposite `v` in each triangle.
        let mut opp: Vec<(u32, u32, SourceId)> = Vec::with_capacity(k);
        for &t in star {
            let c = self.tris[t as usize];
            let i = c.iter().position(|&x| x == v)?;
            opp.push((c[(i + 1) % 3], c[(i + 2) % 3], self.src[t as usize]));
        }
        let mut ring = Vec::with_capacity(k);
        let mut src = Vec::with_capacity(k);
        let mut used = vec![false; k];
        let mut cur = opp[0].0;
        for _ in 0..k {
            let i = (0..k).find(|&i| !used[i] && opp[i].0 == cur)?;
            used[i] = true;
            ring.push(cur);
            src.push(opp[i].2);
            cur = opp[i].1;
        }
        if cur != ring[0] {
            return None;
        }
        for i in 0..k {
            if ring[i] == v || ring[..i].contains(&ring[i]) {
                return None;
            }
        }
        Some((ring, src))
    }

    /// A quick look before the real work: whether the triangles at `v`
    /// face more than two clearly different ways (a corner of the shape,
    /// which stays). Slivers, whose facing means nothing, are passed over.
    fn corner(&self, v: u32) -> bool {
        let pv = self.verts[v as usize];
        let mut seen: [P3; 2] = [[0.0; 3]; 2];
        let mut n_seen = 0;
        for &t in self.at(v) {
            let c = self.tris[t as usize];
            let i = c.iter().position(|&x| x == v).unwrap_or(0);
            let (a, b) = (self.rel(&self.verts[c[(i + 1) % 3] as usize], &pv), self.rel(&self.verts[c[(i + 2) % 3] as usize], &pv));
            let n = cross(&a, &b);
            let (nn, scale) = (dot(&n, &n), dot(&a, &a) * dot(&b, &b));
            if !(nn > 1e-12 * scale) {
                continue;
            }
            // Clearly another direction: the sine of the angle is over 1e-3.
            let differs = |m: &P3| {
                let x = cross(&n, m);
                dot(&x, &x) > 1e-6 * nn * dot(m, m) || dot(&n, m) < 0.0
            };
            if seen[..n_seen].iter().all(differs) {
                if n_seen == 2 {
                    return true;
                }
                seen[n_seen] = n;
                n_seen += 1;
            }
        }
        false
    }

    /// Closes a skin that lies flat on the surface at `v`: `v` is within
    /// the tolerance of the inside of an edge between two of its
    /// neighbours, `x` and `y`, an edge of two triangles that do not have
    /// `v`. Those two are divided at `v`; the halves that are then the
    /// reverse of a triangle at `v` (the same three corners, the other way
    /// round: two sheets back to back with nothing between them) go, with
    /// that triangle. Done only if every edge at `v` is then again an edge
    /// of two triangles. Returns the vertices whose triangles changed.
    fn seal(&mut self, v: u32) -> Option<Vec<u32>> {
        let star: Vec<u32> = self.at(v).to_vec();
        if star.is_empty() || star.len() > MAX_RING {
            return None;
        }
        let pv = self.verts[v as usize];
        let mut around: Vec<u32> = Vec::new();
        for &t in &star {
            for &c in &self.tris[t as usize] {
                if c != v && !around.contains(&c) {
                    around.push(c);
                }
            }
        }
        for &x in &around {
            if self.slot[x as usize] == NONE {
                continue;
            }
            for &y in &around {
                if y <= x {
                    continue;
                }
                // The triangles on the edge x y; none may have v.
                let on: Vec<u32> = self.at(x).iter().copied().filter(|&t| self.tris[t as usize].contains(&y)).collect();
                if on.len() != 2 || on.iter().any(|&t| self.tris[t as usize].contains(&v)) {
                    continue;
                }
                // v within the tolerance of the inside of the edge?
                let (e, d) = (self.rel(&self.verts[y as usize], &self.verts[x as usize]), self.rel(&pv, &self.verts[x as usize]));
                let ee = dot(&e, &e);
                if !(ee > 0.0) {
                    continue;
                }
                let w = dot(&d, &e) / ee;
                if !(w > 0.0 && w < 1.0) {
                    continue;
                }
                let off = norm(&[d[0] - w * e[0], d[1] - w * e[1], d[2] - w * e[2]]);
                if off > self.tol || norm(&d) <= self.tol || norm(&self.rel(&pv, &self.verts[y as usize])) <= self.tol {
                    continue;
                }
                // The triangles there afterwards: those at v, and the
                // halves of the two on the edge.
                let mut after: Vec<(Option<u32>, [u32; 3], SourceId)> = star.iter().map(|&t| (Some(t), self.tris[t as usize], self.src[t as usize])).collect();
                for &t in &on {
                    let c = self.tris[t as usize];
                    let Some(i) = (0..3).find(|&i| c[i] != x && c[i] != y) else { continue };
                    let (third, from, to) = (c[i], c[(i + 1) % 3], c[(i + 2) % 3]);
                    after.push((None, [third, from, v], self.src[t as usize]));
                    after.push((None, [third, v, to], self.src[t as usize]));
                }
                if after.len() != star.len() + 4 {
                    continue;
                }
                // Reverses go, pair by pair.
                let same = |p: &[u32; 3], q: &[u32; 3]| p.iter().all(|c| q.contains(c));
                let reverse = |p: &[u32; 3], q: &[u32; 3]| {
                    let i = q.iter().position(|&c| c == p[0]).unwrap_or(0);
                    q[(i + 2) % 3] == p[1] && q[(i + 1) % 3] == p[2]
                };
                let mut gone: Vec<u32> = Vec::new();
                let mut i = 0;
                let mut bad = false;
                while i < after.len() {
                    match (i + 1..after.len()).find(|&j| same(&after[i].1, &after[j].1)) {
                        Some(j) if reverse(&after[i].1, &after[j].1) => {
                            gone.extend(after[j].0);
                            gone.extend(after[i].0);
                            after.remove(j);
                            after.remove(i);
                        }
                        Some(_) => {
                            bad = true;
                            break;
                        }
                        None => i += 1,
                    }
                }
                if bad || gone.is_empty() {
                    continue;
                }
                // Every directed edge at v once at most, and with its
                // reverse.
                let mut edges: Vec<(u32, u32)> = Vec::new();
                for a in &after {
                    for k in 0..3 {
                        let (f, t) = (a.1[k], a.1[(k + 1) % 3]);
                        if f == v || t == v {
                            edges.push((f, t));
                        }
                    }
                }
                edges.sort_unstable();
                if edges.windows(2).any(|w| w[0] == w[1]) || edges.iter().any(|&(f, t)| edges.binary_search(&(t, f)).is_err()) {
                    continue;
                }
                // Go.
                let mut involved: Vec<u32> = around.clone();
                for &t in &on {
                    for &c in &self.tris[t as usize] {
                        if !involved.contains(&c) {
                            involved.push(c);
                        }
                    }
                }
                for &t in star.iter().chain(on.iter()) {
                    self.alive[t as usize] = false;
                }
                for &c in involved.iter().chain(std::iter::once(&v)) {
                    if self.slot[c as usize] != NONE {
                        let alive = &self.alive;
                        self.inc[self.slot[c as usize] as usize].retain(|&t| alive[t as usize]);
                    }
                }
                for (old, c, src) in after {
                    let id = match old {
                        Some(t) => {
                            self.alive[t as usize] = true;
                            t
                        }
                        None => {
                            self.tris.push(c);
                            self.src.push(src);
                            self.alive.push(true);
                            self.changed.push(true);
                            (self.tris.len() - 1) as u32
                        }
                    };
                    for &k in &c {
                        if self.slot[k as usize] != NONE {
                            self.inc[self.slot[k as usize] as usize].push(id);
                        }
                    }
                }
                return Some(involved);
            }
        }
        None
    }

    /// Merges `v` into a neighbouring vertex that is within the tolerance
    /// of it: two vertices at what is one place but for rounding (two
    /// edges that cross each other within a hair, say), with needles of
    /// triangles between them. The two triangles on the edge between them
    /// go; the others at `v` get the neighbour for a corner instead, and
    /// must keep facing the way they did. Returns the neighbours of `v`.
    fn collapse(&mut self, v: u32) -> Option<Vec<u32>> {
        // (Nothing is done at a vertex of more triangles than that: said
        // here, before they are all gone through.)
        if self.at(v).len() > MAX_RING {
            return None;
        }
        let pv = self.verts[v as usize];
        let star: Vec<u32> = self.at(v).to_vec();
        let mut near: Vec<(f64, u32)> = Vec::new();
        let mut around: Vec<u32> = Vec::new();
        for &t in &star {
            for &c in &self.tris[t as usize] {
                if c != v && !around.contains(&c) {
                    around.push(c);
                    let d = norm(&self.rel(&self.verts[c as usize], &pv));
                    if d <= self.tol {
                        near.push((d, c));
                    }
                }
            }
        }
        // And the corners across the far side of a triangle at v: with one
        // of those at the place of v, the two triangles on that side lie
        // flat on each other (a pocket with nothing in it).
        for &t in &star {
            let c = self.tris[t as usize];
            let i = c.iter().position(|&x| x == v)?;
            let (x, y) = (c[(i + 1) % 3], c[(i + 2) % 3]);
            if self.slot[x as usize] == NONE {
                continue;
            }
            for &u in self.at(x) {
                let cu = self.tris[u as usize];
                if u == t || !cu.contains(&y) || cu.contains(&v) {
                    continue;
                }
                let Some(&w) = cu.iter().find(|&&w| w != x && w != y) else { continue };
                if !around.contains(&w) && !near.iter().any(|n| n.1 == w) && norm(&self.rel(&self.verts[w as usize], &pv)) <= self.tol {
                    near.push((f64::INFINITY, w));
                }
            }
        }
        if near.is_empty() || star.len() > MAX_RING {
            return None;
        }
        near.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        // A corner of the shape does not go for a neighbour that is none
        // (a vertex within a hair of it along one of its edges): the
        // neighbour goes for the corner when its turn comes, and the
        // corner stays where the design put it.
        let corner = self.corner(v);
        'next: for &(d, r) in &near {
            if self.slot[r as usize] == NONE {
                continue;
            }
            let adjacent = d.is_finite();
            if corner && adjacent && !self.corner(r) {
                continue;
            }
            // What the triangles at v and at r become: those on the edge
            // v r go, the others at v get r for a corner. A triangle that
            // gets r must keep facing the way it did.
            let mut after: Vec<(u32, [u32; 3])> = Vec::new();
            for &t in &star {
                let c = self.tris[t as usize];
                if c.contains(&r) {
                    continue;
                }
                let old = c.map(|x| self.verts[x as usize]);
                let moved = c.map(|x| if x == v { r } else { x });
                let new = moved.map(|x| self.verts[x as usize]);
                let (axis, sign) = crate::predicates::dominant_axis(&old[0], &old[1], &old[2]);
                let f = |p: &P3| drop_axis(p, axis);
                if sign == 0 || orient2d(&f(&new[0]), &f(&new[1]), &f(&new[2])) != sign {
                    continue 'next;
                }
                after.push((t, moved));
            }
            if adjacent && after.len() + 2 > star.len() {
                continue; // the edge v r must have had its two triangles
            }
            for &t in self.at(r) {
                let c = self.tris[t as usize];
                if !c.contains(&v) {
                    after.push((t, c));
                }
            }
            // Two triangles that are now each other's reverse (a pocket
            // between v and r, closed by the merge) go as well.
            let same = |p: &[u32; 3], q: &[u32; 3]| p.iter().all(|x| q.contains(x));
            let reverse = |p: &[u32; 3], q: &[u32; 3]| {
                let i = q.iter().position(|&x| x == p[0]).unwrap_or(0);
                q[(i + 2) % 3] == p[1] && q[(i + 1) % 3] == p[2]
            };
            let mut gone: Vec<u32> = Vec::new();
            let mut i = 0;
            while i < after.len() {
                match (i + 1..after.len()).find(|&j| same(&after[i].1, &after[j].1)) {
                    Some(j) if reverse(&after[i].1, &after[j].1) => {
                        gone.push(after[j].0);
                        gone.push(after[i].0);
                        after.remove(j);
                        after.remove(i);
                    }
                    Some(_) => continue 'next, // the same triangle twice
                    None => i += 1,
                }
            }
            if !adjacent && gone.is_empty() {
                continue;
            }
            // Around r the surface must still be a closed fan, or two: two
            // sheets that touch in this one place. The second then keeps
            // `v` for its corner, at the place of `r`. Around every other
            // vertex involved it must be one closed fan as before.
            let lists: Vec<[u32; 3]> = after.iter().map(|a| a.1).collect();
            let Some(fans) = closed_fans(&lists, r) else { continue };
            if fans.len() > 2 {
                continue;
            }
            if fans.len() == 2 {
                for &i in &fans[1] {
                    for c in after[i].1.iter_mut() {
                        if *c == r {
                            *c = v;
                        }
                    }
                }
            }
            let fan = |centre: u32| -> bool {
                if self.slot[centre as usize] == NONE {
                    return false;
                }
                let mut list: Vec<[u32; 3]> = Vec::new();
                for &t in self.at(centre) {
                    if let Some(k) = after.iter().position(|a| a.0 == t) {
                        list.push(after[k].1);
                    } else if !self.tris[t as usize].contains(&v) && !self.tris[t as usize].contains(&r) {
                        list.push(self.tris[t as usize]);
                    }
                }
                list.is_empty() || closed_fans(&list, centre).is_some_and(|f| f.len() == 1)
            };
            let mut touched: Vec<u32> = around.clone();
            for &t in self.at(r) {
                for &c in &self.tris[t as usize] {
                    if !touched.contains(&c) {
                        touched.push(c);
                    }
                }
            }
            if !touched.iter().all(|&c| c == r || c == v || fan(c)) {
                continue;
            }
            // Go.
            let at_r: Vec<u32> = self.at(r).to_vec();
            for &t in star.iter().chain(at_r.iter()) {
                self.alive[t as usize] = false;
            }
            let (sv, sr) = (self.slot[v as usize] as usize, self.slot[r as usize] as usize);
            self.inc[sv].clear();
            self.inc[sr].clear();
            for &(t, c) in &after {
                self.changed[t as usize] |= self.tris[t as usize] != c;
                self.tris[t as usize] = c;
                self.alive[t as usize] = true;
                let s = if c.contains(&v) { sv } else { sr };
                self.inc[s].push(t);
            }
            self.verts[v as usize] = self.verts[r as usize];
            for &x in &touched {
                if x != v && x != r && self.slot[x as usize] != NONE {
                    let alive = &self.alive;
                    self.inc[self.slot[x as usize] as usize].retain(|&t| alive[t as usize]);
                }
            }
            return Some(around);
        }
        None
    }

    /// How to take out `v`, if it can go. `pinned`: it may go only as
    /// part of a fin (see `tidy`).
    fn plan(&self, v: u32, pinned: bool) -> Option<Plan> {
        if self.corner(v) {
            return None;
        }
        let (ring, src) = self.ring(v)?;
        let k = ring.len();
        let pv = self.verts[v as usize];
        let d: Vec<P3> = ring.iter().map(|&r| self.rel(&self.verts[r as usize], &pv)).collect();
        // The source of the largest of the triangles `from .. to` around
        // the vertex: what fills their place is taken to come from there.
        let largest = |from: usize, to: usize| -> SourceId {
            let mut best = (-1.0, src[from % k]);
            for t in from..to {
                let area = norm(&cross(&d[t % k], &d[(t + 1) % k]));
                if area > best.0 {
                    best = (area, src[t % k]);
                }
            }
            best.1
        };
        // One flat face all around.
        if let Some(new) = self.fill(&ring, &d, 0, k, false).filter(|_| !pinned) {
            let s = largest(0, k);
            let new: Vec<_> = new.into_iter().map(|t| (t, s)).collect();
            if self.fits(v, &ring, &new) {
                return Some(Plan { ring, new, dead: None });
            }
        }
        // A straight edge from ring[i] through `v` to ring[j].
        for i in 0..k {
            if pinned {
                break;
            }
            for j in i + 1..k {
                let (da, db) = (&d[i], &d[j]);
                let len = norm(&sub(db, da));
                if !(dot(da, db) < 0.0) || !(norm(&cross(da, db)) <= self.tol * len) {
                    continue;
                }
                let one = |from: usize, to: usize| -> Option<Vec<([u32; 3], SourceId)>> {
                    // Triangles from .. to (indices run on past k).
                    let s = largest(from, to);
                    if to - from == 1 {
                        return Some(Vec::new()); // a sliver along the edge: it just goes
                    }
                    Some(self.fill(&ring, &d, from, to, true)?.into_iter().map(|t| (t, s)).collect())
                };
                let Some(mut new) = one(i, j) else { continue };
                let Some(more) = one(j, i + k) else { continue };
                new.extend(more);
                if self.fits(v, &ring, &new) {
                    return Some(Plan { ring, new, dead: None });
                }
            }
        }
        // A fin: three triangles around the vertex, flat on each other
        // within the tolerance (the first case found them not to lie side
        // by side). Without the vertex what is left is the one triangle
        // between its three neighbours; and if that triangle is there
        // already the other way round, the fin was a skin on it with
        // nothing inside, and all of it goes.
        if k == 3 {
            let n = cross(&sub(&d[1], &d[0]), &sub(&d[2], &d[0]));
            let len = norm(&n);
            let longest = norm(&sub(&d[1], &d[0])).max(norm(&sub(&d[2], &d[0]))).max(norm(&sub(&d[2], &d[1])));
            if len > 4.0 * self.tol * longest && (dot(&n, &d[0]) / len).abs() <= self.tol {
                let t = [ring[0], ring[1], ring[2]];
                let twin = self.at(t[0]).iter().copied().find(|&u| {
                    let c = self.tris[u as usize];
                    !c.contains(&v) && t.iter().all(|x| c.contains(x))
                });
                match twin {
                    None if pinned => {}
                    None => {
                        let new = vec![(t, largest(0, 3))];
                        if self.fits(v, &ring, &new) {
                            return Some(Plan { ring, new, dead: None });
                        }
                    }
                    Some(u) => {
                        let c = self.tris[u as usize];
                        let i = c.iter().position(|&x| x == t[0]).unwrap_or(0);
                        // The other way round, and its corners in the
                        // working set.
                        if c[(i + 1) % 3] == t[2] && c[(i + 2) % 3] == t[1] && t.iter().all(|&x| self.slot[x as usize] != NONE) {
                            return Some(Plan { ring, new: Vec::new(), dead: Some(u) });
                        }
                    }
                }
            }
        }
        None
    }

    /// Triangles for the polygon `ring[from ..= to]` (indices past the end
    /// wrap; `from .. to` are the triangles it replaces). With `arc` the
    /// polygon is closed by the edge from the last vertex back to the first,
    /// through where the vertex was; without, it is the whole ring.
    /// `None` unless all of it lies in one plane within the tolerance and
    /// can be triangulated cleanly as seen along that plane.
    fn fill(&self, ring: &[u32], d: &[P3], from: usize, to: usize, arc: bool) -> Option<Vec<[u32; 3]>> {
        let k = ring.len();
        let mut n = [0.0f64; 3];
        for t in from..to {
            let c = cross(&d[t % k], &d[(t + 1) % k]);
            n = [n[0] + c[0], n[1] + c[1], n[2] + c[2]];
        }
        let len = norm(&n);
        if !(len > 0.0) || !len.is_finite() {
            return None;
        }
        let n = [n[0] / len, n[1] / len, n[2] / len];
        let last = if arc { to } else { to - 1 };
        if !(from..=last).all(|t| dot(&n, &d[t % k]).abs() <= self.tol) {
            return None;
        }
        // Seen along the plane's main axis.
        let axis = (0..3).fold(0, |m, a| if n[a].abs() > n[m].abs() { a } else { m });
        let flip = n[axis] < 0.0;
        let flat = |p: &P3| -> [f64; 2] {
            let q = drop_axis(p, axis);
            if flip {
                [q[1], q[0]]
            } else {
                q
            }
        };
        // The vertex must not be on the wrong side of an old triangle's
        // outer edge by more than the tolerance (a fan folded over itself).
        for t in from..to {
            let (a, b) = (flat(&d[t % k]), flat(&d[(t + 1) % k]));
            let area = a[0] * b[1] - a[1] * b[0];
            let edge = ((b[0] - a[0]).powi(2) + (b[1] - a[1]).powi(2)).sqrt();
            if !(area >= -self.tol * edge) {
                return None;
            }
        }
        let ids: Vec<u32> = (from..=last).map(|t| ring[t % k]).collect();
        let pts: Vec<[f64; 2]> = ids.iter().map(|&r| flat(&self.verts[r as usize])).collect();
        let tris = triangulate(&pts)?;
        Some(tris.into_iter().map(|t| t.map(|i| ids[i])).collect())
    }

    /// Whether the new triangles can go in: no edge of theirs that is not
    /// an edge of the ring exists already, and none of them doubles an
    /// existing triangle.
    fn fits(&self, v: u32, ring: &[u32], new: &[([u32; 3], SourceId)]) -> bool {
        let k = ring.len();
        let on_ring = |x: u32, y: u32| -> bool {
            let i = ring.iter().position(|&r| r == x).unwrap();
            ring[(i + 1) % k] == y || ring[(i + k - 1) % k] == y
        };
        let outside = |t: u32| !self.tris[t as usize].contains(&v);
        for (t, _) in new {
            for e in 0..3 {
                let (x, y) = (t[e], t[(e + 1) % 3]);
                if !on_ring(x, y) && self.at(x).iter().any(|&u| outside(u) && self.tris[u as usize].contains(&y)) {
                    return false;
                }
            }
            if self.at(t[0]).iter().any(|&u| outside(u) && t.iter().all(|c| self.tris[u as usize].contains(c))) {
                return false;
            }
        }
        true
    }

    fn apply(&mut self, v: u32, plan: &Plan) {
        let star = std::mem::take(&mut self.inc[self.slot[v as usize] as usize]);
        for &t in &star {
            self.alive[t as usize] = false;
        }
        if let Some(u) = plan.dead {
            self.alive[u as usize] = false;
        }
        for &r in &plan.ring {
            let alive = &self.alive;
            self.inc[self.slot[r as usize] as usize].retain(|&t| alive[t as usize]);
        }
        for &(t, s) in &plan.new {
            let id = self.tris.len() as u32;
            self.tris.push(t);
            self.src.push(s);
            self.alive.push(true);
            self.changed.push(true);
            for &c in &t {
                self.inc[self.slot[c as usize] as usize].push(id);
            }
        }
    }
}

impl Tidy<'_> {
    /// Brings the triangles of each flat face (one plane within the
    /// tolerance, one source) into the one arrangement that depends on
    /// nothing but where its vertices are: the Delaunay triangulation as
    /// seen along the plane, with four points on a circle joined through
    /// the one that sorts first. Edges are swapped for the other diagonal
    /// of their two triangles until that holds, starting from the edges at
    /// the vertices in `cand`.
    ///
    /// So two faces with the same outline and vertices, made at different
    /// times, come out triangle for triangle the same, and cancel exactly
    /// when the solids they belong to are joined. It also gives the
    /// best-shaped triangles the vertices allow, and turns back a sliver
    /// that rounding turned over.
    fn flip_all(&mut self, cand: &[bool]) -> usize {
        let mut stack: Vec<(u32, u32)> = Vec::new();
        for (v, &c) in cand.iter().enumerate() {
            if !c || self.slot[v] == NONE {
                continue;
            }
            for &i in &self.inc[self.slot[v] as usize] {
                let t = self.tris[i as usize];
                for e in 0..3 {
                    let (x, y) = (t[e], t[(e + 1) % 3]);
                    if x < y {
                        stack.push((x, y));
                    }
                }
            }
        }
        stack.sort_unstable();
        stack.dedup();
        stack.reverse();
        let mut budget = 50 * stack.len() + 10_000;
        let mut flipped = 0;
        while let Some((x, y)) = stack.pop() {
            if budget == 0 {
                break;
            }
            budget -= 1;
            if let Some(next) = self.flip(x, y) {
                flipped += 1;
                stack.extend(next);
            }
        }
        flipped
    }

    /// Swaps the edge `x y` for the other diagonal of its two triangles if
    /// that is the better one. Returns the edges around to look at again.
    fn flip(&mut self, x: u32, y: u32) -> Option<[(u32, u32); 4]> {
        if self.slot[x as usize] == NONE || self.slot[y as usize] == NONE {
            return None;
        }
        // The triangle with the edge as x -> y, and the one with y -> x.
        let (t1, t2) = self.sides(x, y)?;
        let third = |t: u32| *self.tris[t as usize].iter().find(|&&v| v != x && v != y).unwrap();
        let (z, w) = (third(t1), third(t2));
        if z == w || self.slot[z as usize] == NONE || self.slot[w as usize] == NONE {
            return None;
        }
        let [px, py, pz, pw] = [x, y, z, w].map(|v| self.verts[v as usize]);
        // A sliver: the third corner of one triangle lies on this edge,
        // within the tolerance (a vertex in the middle of a straight edge
        // that the triangle across the edge does not use). Then the other
        // triangle is split at that vertex instead, whatever its plane and
        // source, and the sliver is gone.
        let on_edge = |p: &P3| -> bool {
            let (e, d) = (self.rel(&py, &px), self.rel(p, &px));
            let along = dot(&d, &e);
            along > 0.0 && along < dot(&e, &e) && norm(&cross(&d, &e)) <= self.tol * norm(&e)
        };
        let sliver = if on_edge(&pz) {
            Some(t2)
        } else if on_edge(&pw) {
            Some(t1)
        } else {
            None
        };
        if let Some(keep) = sliver {
            // Seen along the plane of the triangle that stays.
            let c = self.tris[keep as usize].map(|v| self.verts[v as usize]);
            let (axis, sign) = crate::predicates::dominant_axis(&c[0], &c[1], &c[2]);
            let flat = |p: &P3| -> [f64; 2] {
                let q = drop_axis(p, axis);
                if sign < 0 {
                    [q[1], q[0]]
                } else {
                    q
                }
            };
            let (fx, fy, fz, fw) = (flat(&px), flat(&py), flat(&pz), flat(&pw));
            if sign == 0 || orient2d(&fx, &fw, &fz) <= 0 || orient2d(&fw, &fy, &fz) <= 0 {
                return None;
            }
            if self.at(z).iter().any(|&t| self.tris[t as usize].contains(&w)) {
                return None;
            }
            let src = self.src[keep as usize];
            self.src[t1 as usize] = src;
            self.src[t2 as usize] = src;
            return Some(self.swap(x, y, z, w, t1, t2));
        }
        if self.locked.contains_key(&(x.min(y), x.max(y))) {
            return None;
        }
        let n = self.flat_quad(&px, &py, &pz, &pw)?;
        // Seen along a coordinate axis: the first along which the normal
        // is not much shorter than along the others. (Not simply the
        // longest: a face at 45 degrees has two the same, rounding would
        // pick now one, now the other, and the circle test below, made on
        // different views of one face, could go round in circles. The odd
        // factor keeps such ties away from the slopes that designs have.)
        let longest = n[0].abs().max(n[1].abs()).max(n[2].abs());
        let axis = (0..3).find(|&a| n[a].abs() >= 0.6180339887 * longest).unwrap_or(0);
        let turn = n[axis] < 0.0;
        let flat = |p: &P3| -> [f64; 2] {
            let q = drop_axis(p, axis);
            if turn {
                [q[1], q[0]]
            } else {
                q
            }
        };
        let (fx, fy, fz, fw) = (flat(&px), flat(&py), flat(&pz), flat(&pw));
        // The new triangles (x, w, z) and (w, y, z) must face the right way.
        if orient2d(&fx, &fw, &fz) <= 0 || orient2d(&fw, &fy, &fz) <= 0 {
            return None;
        }
        let sound = orient2d(&fx, &fy, &fz) > 0 && orient2d(&fy, &fx, &fw) > 0;
        if sound {
            match incircle(&fx, &fy, &fz, &fw) {
                1 => {}
                0 => {
                    // Four on a circle: the diagonal through the point
                    // that sorts first.
                    let first = |p: &P3, q: &P3| if p.partial_cmp(q) == Some(std::cmp::Ordering::Less) { *p } else { *q };
                    if first(&pz, &pw).partial_cmp(&first(&px, &py)) != Some(std::cmp::Ordering::Less) {
                        return None;
                    }
                }
                _ => return None,
            }
        }
        if self.at(z).iter().any(|&t| self.tris[t as usize].contains(&w)) {
            return None;
        }
        self.one_source(&px, &py, &pz, &pw, t1, t2);
        Some(self.swap(x, y, z, w, t1, t2))
    }

    /// Before triangles `t1 = (x, y, z)` and `t2 = (y, x, w)` of one flat
    /// face are swapped for the other two: if their sources differ, both
    /// take that of the larger.
    fn one_source(&mut self, px: &P3, py: &P3, pz: &P3, pw: &P3, t1: u32, t2: u32) {
        if self.src[t1 as usize] == self.src[t2 as usize] {
            return;
        }
        let e = self.rel(py, px);
        let (a1, a2) = (norm(&cross(&e, &self.rel(pz, px))), norm(&cross(&e, &self.rel(pw, px))));
        let s = if a1 >= a2 { self.src[t1 as usize] } else { self.src[t2 as usize] };
        self.src[t1 as usize] = s;
        self.src[t2 as usize] = s;
    }

    /// Whether some plane passes within the tolerance of the corners of
    /// the two triangles `x y z` and `y x w`; then the plane's normal,
    /// facing as the triangles do.
    fn flat_quad(&self, px: &P3, py: &P3, pz: &P3, pw: &P3) -> Option<P3> {
        // The two diagonals pass each other within the tolerance.
        let n = cross(&self.rel(pw, pz), &self.rel(py, px));
        let len = norm(&n);
        if !(len > 0.0) || !len.is_finite() {
            return None;
        }
        // Six times the volume between the four, against the largest of
        // the areas that measure how far apart two opposite edges, or a
        // corner and the triangle of the other three, are.
        let (exy, exz, exw) = (self.rel(py, px), self.rel(pz, px), self.rel(pw, px));
        let (eyz, eyw) = (self.rel(pz, py), self.rel(pw, py));
        let widest = [
            len,
            norm(&cross(&exz, &eyw)),
            norm(&cross(&exw, &eyz)),
            norm(&cross(&exy, &exz)),
            norm(&cross(&exy, &exw)),
            norm(&cross(&exz, &exw)),
            norm(&cross(&eyz, &eyw)),
        ]
        .into_iter()
        .fold(0.0, f64::max);
        if !(dot(&n, &exz).abs() <= self.tol * widest) {
            return None;
        }
        Some(n)
    }

    /// The two triangles at the edge `x y` (the one with `x -> y` first)
    /// and their third corners.
    fn wings(&self, x: u32, y: u32) -> Option<(u32, u32, u32, u32)> {
        if self.slot[x as usize] == NONE || self.slot[y as usize] == NONE {
            return None;
        }
        let (t1, t2) = self.sides(x, y)?;
        let third = |t: u32| *self.tris[t as usize].iter().find(|&&v| v != x && v != y).unwrap();
        let (z, w) = (third(t1), third(t2));
        if z == w || self.slot[z as usize] == NONE || self.slot[w as usize] == NONE {
            return None;
        }
        Some((t1, t2, z, w))
    }

    /// Whether the edge bounds a flat face: its two triangles do not lie
    /// in one plane (or it is not an edge of exactly two triangles).
    fn fixed(&self, x: u32, y: u32) -> bool {
        let Some((t1, t2, z, w)) = self.wings(x, y) else { return true };
        let _ = (t1, t2);
        let [px, py, pz, pw] = [x, y, z, w].map(|v| self.verts[v as usize]);
        self.flat_quad(&px, &py, &pz, &pw).is_none()
    }

    fn has_edge(&self, x: u32, y: u32) -> bool {
        if self.slot[x as usize] == NONE {
            return false;
        }
        // (Among the triangles at the one with fewer, if both are known.)
        if self.slot[y as usize] != NONE && self.at(y).len() < self.at(x).len() {
            return self.at(y).iter().any(|&t| self.tris[t as usize].contains(&x));
        }
        self.at(x).iter().any(|&t| self.tris[t as usize].contains(&y))
    }

    /// The triangle with the edge as `x -> y` and the one with `y -> x`,
    /// if there is exactly one of each. (Both vertices have slots. Looked
    /// for among the triangles at the vertex with fewer of them: a
    /// corner of a large flat face can have thousands.)
    fn sides(&self, x: u32, y: u32) -> Option<(u32, u32)> {
        let (mut t1, mut t2) = (NONE, NONE);
        let swapped = self.at(y).len() < self.at(x).len();
        let (p, q) = if swapped { (y, x) } else { (x, y) };
        for &t in self.at(p) {
            let c = self.tris[t as usize];
            let i = c.iter().position(|&v| v == p)?;
            // The triangle has the edge as p -> q, or as q -> p.
            let (fwd, back) = if swapped { (&mut t2, &mut t1) } else { (&mut t1, &mut t2) };
            if c[(i + 1) % 3] == q {
                if *fwd != NONE {
                    return None;
                }
                *fwd = t;
            } else if c[(i + 2) % 3] == q {
                if *back != NONE {
                    return None;
                }
                *back = t;
            }
        }
        if t1 == NONE || t2 == NONE {
            return None;
        }
        Some((t1, t2))
    }

    /// Makes `x y` an edge, if both are vertices of one flat face and
    /// nothing fixed lies between them, by swapping the edges that cross
    /// the straight line from one to the other; and keeps it from being
    /// swapped away. Returns the number of swaps.
    fn force(&mut self, x: u32, y: u32) -> usize {
        if x == y || self.slot[x as usize] == NONE || self.slot[y as usize] == NONE {
            return 0;
        }
        if self.has_edge(x, y) {
            self.locked.insert((x.min(y), x.max(y)), ());
            return 0;
        }
        let (px, py) = (self.verts[x as usize], self.verts[y as usize]);
        // The triangle at `x` through which the line leaves, seen along
        // its own plane.
        let mut start = None;
        for &t in self.at(x) {
            let c = self.tris[t as usize];
            let i = c.iter().position(|&v| v == x).unwrap();
            let (p, q) = (c[(i + 1) % 3], c[(i + 2) % 3]);
            let (pp, pq) = (self.verts[p as usize], self.verts[q as usize]);
            let n = cross(&self.rel(&pp, &px), &self.rel(&pq, &px));
            let longest = n[0].abs().max(n[1].abs()).max(n[2].abs());
            if !(longest > 0.0) {
                continue;
            }
            let axis = (0..3).find(|&a| n[a].abs() >= 0.6180339887 * longest).unwrap_or(0);
            let turn = n[axis] < 0.0;
            let flat = move |p: &P3| -> [f64; 2] {
                let q = drop_axis(p, axis);
                if turn {
                    [q[1], q[0]]
                } else {
                    q
                }
            };
            let (fx, fy, fp, fq) = (flat(&px), flat(&py), flat(&pp), flat(&pq));
            if orient2d(&fx, &fp, &fy) > 0 && orient2d(&fx, &fy, &fq) > 0 && self.flat_quad(&pp, &pq, &px, &py).is_some() {
                start = Some((p, q, axis, turn));
                break;
            }
        }
        let Some((mut p, mut q, axis, turn)) = start else { return 0 };
        let flat = move |p: &P3| -> [f64; 2] {
            let q = drop_axis(p, axis);
            if turn {
                [q[1], q[0]]
            } else {
                q
            }
        };
        let (fx, fy) = (flat(&px), flat(&py));
        // The edges the line crosses, from `x` on: `p` to its right, `q`
        // to its left.
        let mut crossing: VecDeque<(u32, u32)> = VecDeque::new();
        let mut steps = 0;
        loop {
            steps += 1;
            if steps > 10_000 || self.fixed(p, q) {
                return 0;
            }
            crossing.push_back((p, q));
            // The corner across: of the triangle with `q -> p`.
            let Some((_, _, _, o)) = self.wings(p, q) else { return 0 };
            if o == y {
                break;
            }
            match orient2d(&fx, &fy, &flat(&self.verts[o as usize])) {
                1 => q = o,
                -1 => p = o,
                // A vertex on the line: the edge would pass through it.
                _ => { return 0 }
            }
        }
        let mut swaps = 0;
        let mut budget = 8 * crossing.len() * crossing.len() + 64;
        while let Some((p, q)) = crossing.pop_front() {
            if budget == 0 {
                return swaps;
            }
            budget -= 1;
            let Some((t1, t2, z, w)) = self.wings(p, q) else { return swaps };
            if self.fixed(p, q) {
                return swaps;
            }
            let [fp, fq, fz, fw] = [p, q, z, w].map(|v| flat(&self.verts[v as usize]));
            if orient2d(&fp, &fw, &fz) <= 0 || orient2d(&fw, &fq, &fz) <= 0 || self.has_edge(z, w) {
                // Not yet: others first.
                crossing.push_back((p, q));
                continue;
            }
            let [pp, pq, pz, pw] = [p, q, z, w].map(|v| self.verts[v as usize]);
            self.one_source(&pp, &pq, &pz, &pw, t1, t2);
            self.swap(p, q, z, w, t1, t2);
            swaps += 1;
            let (sz, sw) = (orient2d(&fx, &fy, &fz), orient2d(&fx, &fy, &fw));
            if sz * sw < 0 && z != x && z != y && w != x && w != y {
                crossing.push_back((z, w));
            }
        }
        if self.has_edge(x, y) {
            self.locked.insert((x.min(y), x.max(y)), ());
        }
        swaps
    }

    /// Replaces triangles `t1 = (x, y, z)` and `t2 = (y, x, w)` by
    /// `(x, w, z)` and `(w, y, z)`; returns the four edges around.
    fn swap(&mut self, x: u32, y: u32, z: u32, w: u32, t1: u32, t2: u32) -> [(u32, u32); 4] {
        self.tris[t1 as usize] = [x, w, z];
        self.tris[t2 as usize] = [w, y, z];
        self.changed[t1 as usize] = true;
        self.changed[t2 as usize] = true;
        let slot = |v: u32| self.slot[v as usize] as usize;
        let (sx, sy, sz, sw) = (slot(x), slot(y), slot(z), slot(w));
        self.inc[sx].retain(|&t| t != t2);
        self.inc[sy].retain(|&t| t != t1);
        self.inc[sz].push(t2);
        self.inc[sw].push(t1);
        let edge = |a: u32, b: u32| (a.min(b), a.max(b));
        [edge(x, w), edge(w, y), edge(y, z), edge(z, x)]
    }
}

/// The closed fans that the triangles, all with `centre` for a corner, form
/// around it (as lists of their indices), or `None` when they do not form
/// closed fans.
fn closed_fans(tris: &[[u32; 3]], centre: u32) -> Option<Vec<Vec<usize>>> {
    let k = tris.len();
    let mut opp: Vec<(u32, u32)> = Vec::with_capacity(k);
    for c in tris {
        let i = c.iter().position(|&x| x == centre)?;
        let (from, to) = (c[(i + 1) % 3], c[(i + 2) % 3]);
        if from == centre || to == centre || from == to {
            return None;
        }
        opp.push((from, to));
    }
    let mut used = vec![false; k];
    let mut fans: Vec<Vec<usize>> = Vec::new();
    let mut seen: Vec<u32> = Vec::with_capacity(k);
    for start in 0..k {
        if used[start] {
            continue;
        }
        let mut fan: Vec<usize> = Vec::new();
        let mut i = start;
        loop {
            used[i] = true;
            if seen.contains(&opp[i].0) {
                return None;
            }
            seen.push(opp[i].0);
            fan.push(i);
            let next = opp[i].1;
            if next == opp[start].0 {
                break;
            }
            i = (0..k).find(|&j| !used[j] && opp[j].0 == next)?;
        }
        if fan.len() < 3 {
            return None;
        }
        fans.push(fan);
    }
    Some(fans)
}

/// Whether two segments have a point in common.
fn segments_meet(p: &[[f64; 2]; 2], q: &[[f64; 2]; 2]) -> bool {
    let o1 = orient2d(&q[0], &q[1], &p[0]);
    let o2 = orient2d(&q[0], &q[1], &p[1]);
    let o3 = orient2d(&p[0], &p[1], &q[0]);
    let o4 = orient2d(&p[0], &p[1], &q[1]);
    if o1 == 0 && o2 == 0 && o3 == 0 && o4 == 0 {
        // On one line: compare the stretches they cover.
        let c = if (p[0][0] - p[1][0]).abs() >= (p[0][1] - p[1][1]).abs() { 0 } else { 1 };
        let (pl, ph) = (p[0][c].min(p[1][c]), p[0][c].max(p[1][c]));
        let (ql, qh) = (q[0][c].min(q[1][c]), q[0][c].max(q[1][c]));
        return pl <= qh && ql <= ph;
    }
    o1 * o2 <= 0 && o3 * o4 <= 0
}

/// Triangles (as indices) filling the polygon `p`, given counter-clockwise.
/// `None` unless it is a simple polygon and every triangle comes out with
/// area, counter-clockwise, and with no other vertex on it. Of the corners
/// that can be cut off, the one giving the best-shaped triangle goes first.
fn triangulate(p: &[[f64; 2]]) -> Option<Vec<[usize; 3]>> {
    let m = p.len();
    if m < 3 {
        return None;
    }
    // Simple: no two edges meet, but neighbours in their common end.
    for i in 0..m {
        let (a, b, c) = (&p[i], &p[(i + 1) % m], &p[(i + 2) % m]);
        if a == b {
            return None;
        }
        // Neighbours must not fold back along each other.
        if orient2d(a, b, c) == 0 {
            let x = if (a[0] - b[0]).abs() >= (a[1] - b[1]).abs() { 0 } else { 1 };
            if (a[x] < b[x]) == (c[x] < b[x]) {
                return None;
            }
        }
        for j in i + 2..m {
            if i == 0 && j == m - 1 {
                continue;
            }
            if segments_meet(&[p[i], p[(i + 1) % m]], &[p[j], p[(j + 1) % m]]) {
                return None;
            }
        }
    }
    let mut left: Vec<usize> = (0..m).collect();
    let mut out = Vec::with_capacity(m - 2);
    while left.len() > 3 {
        let l = left.len();
        let mut best: Option<(f64, usize)> = None;
        for i in 0..l {
            let (ia, ib, ic) = (left[(i + l - 1) % l], left[i], left[(i + 1) % l]);
            let (a, b, c) = (&p[ia], &p[ib], &p[ic]);
            if orient2d(a, b, c) <= 0 {
                continue;
            }
            let blocked = left.iter().any(|&w| {
                w != ia
                    && w != ib
                    && w != ic
                    && orient2d(a, b, &p[w]) >= 0
                    && orient2d(b, c, &p[w]) >= 0
                    && orient2d(c, a, &p[w]) >= 0
            });
            if blocked {
                continue;
            }
            let q = shape(a, b, c);
            // (Three corners in one line but for their rounding make no
            // triangle, whichever way rounding says they turn.)
            if !(q > THIN) {
                continue;
            }
            if best.is_none_or(|(bq, _)| q > bq) {
                best = Some((q, i));
            }
        }
        let (_, i) = best?;
        out.push([left[(i + l - 1) % l], left[i], left[(i + 1) % l]]);
        left.remove(i);
    }
    if orient2d(&p[left[0]], &p[left[1]], &p[left[2]]) <= 0 || !(shape(&p[left[0]], &p[left[1]], &p[left[2]]) > THIN) {
        return None;
    }
    out.push([left[0], left[1], left[2]]);
    Some(out)
}

/// The least `shape` of a triangle put into a face that is filled anew: one
/// lower than a thousand-millionth of its length is a line.
const THIN: f64 = 1e-9;

/// How well shaped a triangle is: its area over the square of its longest
/// edge (larger is better).
fn shape(a: &[f64; 2], b: &[f64; 2], c: &[f64; 2]) -> f64 {
    let area = (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
    let l = |u: &[f64; 2], v: &[f64; 2]| (u[0] - v[0]).powi(2) + (u[1] - v[1]).powi(2);
    area / l(a, b).max(l(b, c)).max(l(c, a))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fills_a_polygon_with_a_point_on_its_side() {
        // A square with an extra vertex in the middle of its lower side.
        let p = [[0.0, 0.0], [1.0, 0.0], [2.0, 0.0], [2.0, 2.0], [0.0, 2.0]];
        let t = triangulate(&p).unwrap();
        assert_eq!(t.len(), 3);
        for tri in &t {
            assert!(orient2d(&p[tri[0]], &p[tri[1]], &p[tri[2]]) > 0);
        }
        // Not simple: a bow tie.
        assert!(triangulate(&[[0.0, 0.0], [2.0, 2.0], [2.0, 0.0], [0.0, 2.0]]).is_none());
        // Clockwise.
        assert!(triangulate(&[[0.0, 0.0], [0.0, 2.0], [2.0, 2.0], [2.0, 0.0]]).is_none());
    }

    /// A cube whose top face has a vertex in its middle, and one of whose
    /// upright edges has a vertex half way: both go, twelve triangles stay.
    #[test]
    fn takes_out_vertices_in_a_face_and_on_an_edge() {
        let mut m = crate::testkit::cuboid([0.0; 3], [2.0; 3], 7);
        let before = m.volume();
        // Split every triangle of the top face at the face's middle.
        let mid = m.verts.len() as u32;
        m.verts.push([1.0, 1.0, 2.0]);
        let top = |t: &[u32; 3]| t.iter().all(|&v| m.verts[v as usize][2] == 2.0);
        let (mut tris, mut src) = (Vec::new(), Vec::new());
        let mut rim: Vec<(u32, u32)> = Vec::new();
        for (t, &s) in m.tris.iter().zip(&m.src) {
            if top(t) {
                for e in 0..3 {
                    rim.push((t[e], t[(e + 1) % 3]));
                }
            } else {
                tris.push(*t);
                src.push(s);
            }
        }
        for &(x, y) in &rim {
            if !rim.contains(&(y, x)) {
                tris.push([x, y, mid]);
                src.push(7);
            }
        }
        m.tris = tris;
        m.src = src;
        // Split the edge from (0,0,0) to (0,0,2) half way.
        let at = |p: P3| m.verts.iter().position(|q| *q == p).unwrap() as u32;
        let (lo, hi) = (at([0.0, 0.0, 0.0]), at([0.0, 0.0, 2.0]));
        let half = m.verts.len() as u32;
        m.verts.push([0.0, 0.0, 1.0]);
        let (mut tris, mut src) = (Vec::new(), Vec::new());
        for (t, &s) in m.tris.iter().zip(&m.src) {
            match (0..3).find(|&e| (t[e] == lo && t[(e + 1) % 3] == hi) || (t[e] == hi && t[(e + 1) % 3] == lo)) {
                Some(e) => {
                    let (x, y, z) = (t[e], t[(e + 1) % 3], t[(e + 2) % 3]);
                    tris.push([x, half, z]);
                    tris.push([half, y, z]);
                    src.extend([s, s]);
                }
                None => {
                    tris.push(*t);
                    src.push(s);
                }
            }
        }
        m.tris = tris;
        m.src = src;
        m.validate().unwrap();
        assert_eq!(m.tris.len(), 16);
        let size = largest(&m);
        assert!(tidy(&mut m, 0, &[], size, TOL, &mut Vec::new()) >= 2);
        m.validate().unwrap();
        assert_eq!((m.tris.len(), m.verts.len()), (12, 8));
        assert_eq!(m.volume(), before);
        // With two sources meeting at the middle of the top, it goes too:
        // sources do not divide a flat face.
        let mut n = crate::testkit::cuboid([0.0; 3], [2.0; 3], 7);
        n.src[0] = 8;
        let size = largest(&n);
        tidy(&mut n, 0, &[], size, TOL, &mut Vec::new());
        n.validate().unwrap();
        assert_eq!((n.tris.len(), n.verts.len()), (12, 8));
    }
}


