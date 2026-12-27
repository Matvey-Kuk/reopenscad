//! From exact faces to `f64` triangles.
//!
//! Input: the output faces of the region where the operands can meet (the
//! pieces of the triangles that come near the other operand), over exact
//! points. Together with the triangles kept from outside that region (which
//! this module never sees) they form a closed oriented surface. A face
//! corner that is an input vertex carries that vertex's index in the
//! combined input (`orig`); a directed edge without an opposite one is
//! accepted only if it is an input edge whose other side is a kept outside
//! triangle (`shared_edge(from, to)`), and is reported back in
//! `Region::open` so the caller can check the seam edge by edge. `shared`
//! tells which input vertices the kept outside triangles use.
//!
//! Steps, none of which changes how faces connect except where rounding
//! itself forces it:
//! 1. Round every constructed point to the nearest `f64`.
//! 2. Points that round to the same coordinates become one vertex; triangles
//!    that collapse disappear. A triangle whose corners became collinear is
//!    removed by splitting the neighbour across its long edge. Both steps keep
//!    the surface closed (every directed edge keeps its match).
//! 3. Faces are joined into fans around each vertex and every fan becomes
//!    one output vertex, so the result is 2-manifold by index even where
//!    the surface touches itself (`split_nonmanifold`). Input vertices keep
//!    their index where possible, which is what joins the region to the
//!    triangles outside it.
//!
//! Rounding may leave tiny overlaps between faces that were exactly apart by
//! less than a unit in the last place; it cannot open the surface. The
//! boolean accepts such operands: see `boolean`.

use crate::hash::FastMap;
use crate::mesh::SourceId;
use crate::predicates::{collinear, drop_axis, orient2d, Pt, P3};

pub(crate) struct OutFace {
    pub v: [u32; 3],
    /// Per corner: the input vertex it is, or `NONE`.
    pub orig: [u32; 3],
    pub src: SourceId,
    /// The input triangle (any numbering) this is a piece of.
    pub tri: u32,
    /// How the face is wound in its exact plane: the axis to project along
    /// and the sign of its area in that projection (0: not known).
    pub facing: (u8, i8),
}

pub(crate) const NONE: u32 = u32::MAX;

/// What travels with a triangle through the clean-up.
#[derive(Clone, Copy)]
struct Meta {
    src: SourceId,
    orig: [u32; 3],
    facing: (u8, i8),
}

/// Whether rounding turned a triangle over or pressed it flat: its area,
/// seen along the axis of its exact plane, no longer has the sign it had.
/// (A sliver between three nearly collinear points does that when a point
/// lands on the other side of the line.)
fn turned(verts: &[P3], t: &[u32; 3], facing: (u8, i8)) -> bool {
    if facing.1 == 0 {
        return false;
    }
    let axis = facing.0 as usize;
    let p = t.map(|v| drop_axis(&verts[v as usize], axis));
    orient2d(&p[0], &p[1], &p[2]) * facing.1 as i32 <= 0
}

/// The finished region. Vertex ids below `n_input` are input vertices; the
/// others index `new_verts` (after subtracting `n_input`).
pub(crate) struct Region {
    pub new_verts: Vec<P3>,
    pub tris: Vec<[u32; 3]>,
    pub src: Vec<SourceId>,
    /// Input vertices to be replaced by another: (from, to).
    pub alias: Vec<(u32, u32)>,
    /// Directed edges left without a partner: each must be the reverse of
    /// an edge of a triangle kept from outside the region.
    pub open: Vec<(u32, u32)>,
}

#[derive(Debug)]
pub(crate) enum FinishError {
    /// A directed edge has no opposite partner.
    Open { from: P3, to: P3 },
    /// Triangles outside the region have to be split, so they must be made
    /// part of it: one per listed input edge (two input vertices).
    Outside(Vec<(u32, u32)>),
    Cleanup(&'static str),
}

/// `all_moved`: every vertex may have moved since the faces were known to
/// have area (else only constructed points and what they merged with).
pub(crate) fn finish(
    pts: &[Pt],
    faces: &[OutFace],
    bounds: &(P3, P3),
    n_input: u32,
    all_moved: bool,
    shared: &dyn Fn(u32) -> bool,
    shared_edge: &dyn Fn(u32, u32) -> bool,
) -> Result<Region, FinishError> {
    // 1. Round and merge equal coordinates.
    let mut verts: Vec<P3> = Vec::new();
    let mut constructed: Vec<bool> = Vec::new();
    let mut by_id: FastMap<u32, u32> = FastMap::default();
    let mut by_pos: FastMap<[u64; 3], u32> = FastMap::default();
    let mut merged = false;
    let mut tris: Vec<[u32; 3]> = Vec::with_capacity(faces.len());
    let mut src: Vec<Meta> = Vec::with_capacity(faces.len());
    for f in faces {
        let mut t = [0u32; 3];
        for k in 0..3 {
            let id = f.v[k];
            t[k] = match by_id.get(&id) {
                Some(&i) => i,
                None => {
                    let pt = &pts[id as usize];
                    let mut p = pt.round();
                    if !pt.is_explicit() {
                        // The exact point lies on both operands, so within
                        // `bounds`; its rounded position must too.
                        for k in 0..3 {
                            p[k] = p[k].max(bounds.0[k]).min(bounds.1[k]) + 0.0;
                        }
                    }
                    let key = [p[0].to_bits(), p[1].to_bits(), p[2].to_bits()];
                    let i = match by_pos.get(&key) {
                        Some(&i) => {
                            merged = true;
                            constructed[i as usize] = true;
                            i
                        }
                        None => {
                            verts.push(p);
                            constructed.push(!pt.is_explicit());
                            by_pos.insert(key, (verts.len() - 1) as u32);
                            (verts.len() - 1) as u32
                        }
                    };
                    by_id.insert(id, i);
                    i
                }
            };
        }
        tris.push(t);
        src.push(Meta { src: f.src, orig: f.orig, facing: f.facing });
    }
    drop(by_id);
    drop(by_pos);
    if merged {
        // A new point that rounded onto a corner of its own input triangle
        // is that corner from now on, in every piece of the triangle.
        let mut corner: FastMap<(u32, u32), u32> = FastMap::default();
        for (i, f) in faces.iter().enumerate() {
            for k in 0..3 {
                if f.orig[k] != NONE {
                    corner.entry((f.tri, tris[i][k])).or_insert(f.orig[k]);
                }
            }
        }
        for (i, f) in faces.iter().enumerate() {
            for k in 0..3 {
                if f.orig[k] == NONE {
                    if let Some(&l) = corner.get(&(f.tri, tris[i][k])) {
                        src[i].orig[k] = l;
                    }
                }
            }
        }
    }

    // 2. Collapsed and collinear triangles.
    let mut changed = false;
    if merged {
        let mut k = 0;
        for i in 0..tris.len() {
            let t = tris[i];
            if t[0] == t[1] || t[1] == t[2] || t[0] == t[2] {
                changed = true;
                continue;
            }
            tris[k] = t;
            src[k] = src[i];
            k += 1;
        }
        tris.truncate(k);
        src.truncate(k);
    }
    let mut flat: Vec<u32> = Vec::new();
    for (i, t) in tris.iter().enumerate() {
        if (all_moved || t.iter().any(|&v| constructed[v as usize]))
            && (collinear(&verts[t[0] as usize], &verts[t[1] as usize], &verts[t[2] as usize])
                || turned(&verts, t, src[i].facing))
        {
            flat.push(i as u32);
        }
    }
    if !flat.is_empty() {
        changed = true;
        remove_flat(&verts, &mut tris, &mut src, flat, shared_edge)?;
    }
    if changed {
        cancel_opposite(&mut tris, &mut src);
    }

    // 3. Make the result 2-manifold by index.
    split_nonmanifold(&verts, tris, src, n_input, shared, shared_edge)
}

/// Removes zero-area triangles `(p, m, q)` with `m` between `p` and `q` by
/// splitting the triangle on the other side of edge `p q` at `m`.
fn remove_flat(
    verts: &[P3],
    tris: &mut Vec<[u32; 3]>,
    src: &mut Vec<Meta>,
    mut queue: Vec<u32>,
    shared_edge: &dyn Fn(u32, u32) -> bool,
) -> Result<(), FinishError> {
    let mut alive = vec![true; tris.len()];
    let mut by_edge: FastMap<(u32, u32), Vec<u32>> = FastMap::default();
    for (i, t) in tris.iter().enumerate() {
        for k in 0..3 {
            by_edge.entry((t[k], t[(k + 1) % 3])).or_default().push(i as u32);
        }
    }
    let limit = 20 * tris.len() + 1000;
    let mut steps = 0;
    let mut outside: Vec<(u32, u32)> = Vec::new();
    while let Some(f) = queue.pop() {
        if !alive[f as usize] {
            continue;
        }
        steps += 1;
        if steps > limit {
            return Err(FinishError::Cleanup("removing zero-area triangles does not terminate"));
        }
        let t = tris[f as usize];
        let c = t.map(|v| verts[v as usize]);
        // Middle corner along the axis of largest extent.
        let mut axis = 0;
        let mut best = -1.0;
        for k in 0..3 {
            let lo = c[0][k].min(c[1][k]).min(c[2][k]);
            let hi = c[0][k].max(c[1][k]).max(c[2][k]);
            if hi - lo > best {
                best = hi - lo;
                axis = k;
            }
        }
        let mid = (0..3).find(|&i| {
            let (x, a, b) = (c[i][axis], c[(i + 1) % 3][axis], c[(i + 2) % 3][axis]);
            (a < x && x < b) || (b < x && x < a)
        });
        let Some(mid) = mid else {
            if collinear(&c[0], &c[1], &c[2]) {
                return Err(FinishError::Cleanup("zero-area triangle without a middle corner"));
            }
            continue; // turned over, but not a sliver along one edge: left as it is
        };
        let (m, q, p) = (t[mid], t[(mid + 1) % 3], t[(mid + 2) % 3]);
        // The face (p, m, q) has edge q -> p; its partner has p -> q.
        let g = by_edge.get(&(p, q)).and_then(|l| {
            l.iter().copied().find(|&g| {
                alive[g as usize] && {
                    let u = tris[g as usize];
                    (0..3).any(|k| u[k] == p && u[(k + 1) % 3] == q)
                }
            })
        });
        // A triangle with area that was only turned over is taken out if
        // that is one clean step, and left alone otherwise.
        let flat = collinear(&c[0], &c[1], &c[2]);
        let Some(g) = g else {
            if !flat {
                continue;
            }
            // The partner may be a triangle outside the region.
            let o = src[f as usize].orig;
            let (lq, lp) = (o[(mid + 1) % 3], o[(mid + 2) % 3]);
            if lp != NONE && lq != NONE && shared_edge(lq, lp) {
                outside.push((lp, lq));
                continue;
            }
            return Err(FinishError::Open { from: verts[p as usize], to: verts[q as usize] });
        };
        let u = tris[g as usize];
        let k = (0..3).find(|&k| u[k] == p && u[(k + 1) % 3] == q).unwrap();
        let d = u[(k + 2) % 3];
        if !flat {
            let bad = |nt: [u32; 3]| {
                d == m
                    || collinear(&verts[nt[0] as usize], &verts[nt[1] as usize], &verts[nt[2] as usize])
                    || turned(verts, &nt, src[g as usize].facing)
            };
            if bad([p, m, d]) || bad([m, q, d]) {
                continue;
            }
        }
        alive[f as usize] = false;
        alive[g as usize] = false;
        if d == m {
            continue;
        }
        let og = src[g as usize].orig;
        let (op, oq, od) = (og[k], og[(k + 1) % 3], og[(k + 2) % 3]);
        // The middle corner keeps what the removed triangle knew about it.
        let om = src[f as usize].orig[mid];
        for (nt, no) in [([p, m, d], [op, om, od]), ([m, q, d], [om, oq, od])] {
            let i = tris.len() as u32;
            tris.push(nt);
            src.push(Meta { src: src[g as usize].src, orig: no, facing: src[g as usize].facing });
            alive.push(true);
            for k in 0..3 {
                by_edge.entry((nt[k], nt[(k + 1) % 3])).or_default().push(i);
            }
            if collinear(&verts[nt[0] as usize], &verts[nt[1] as usize], &verts[nt[2] as usize]) {
                queue.push(i);
            }
        }
    }
    if !outside.is_empty() {
        return Err(FinishError::Outside(outside));
    }
    let mut k = 0;
    for i in 0..tris.len() {
        if alive[i] {
            tris[k] = tris[i];
            src[k] = src[i];
            k += 1;
        }
    }
    tris.truncate(k);
    src.truncate(k);
    Ok(())
}

/// Removes pairs of triangles with the same corners and opposite winding.
fn cancel_opposite(tris: &mut Vec<[u32; 3]>, src: &mut Vec<Meta>) {
    let mut keys: Vec<([u32; 3], bool, u32)> = tris
        .iter()
        .enumerate()
        .map(|(i, t)| {
            let mut s = *t;
            s.sort_unstable();
            // Even permutation of the sorted corners?
            let even = (t[0] == s[0] && t[1] == s[1]) || (t[1] == s[0] && t[2] == s[1]) || (t[2] == s[0] && t[0] == s[1]);
            (s, even, i as u32)
        })
        .collect();
    keys.sort_unstable();
    let mut dead = vec![false; tris.len()];
    let mut i = 0;
    let mut any = false;
    while i < keys.len() {
        let mut j = i;
        while j < keys.len() && keys[j].0 == keys[i].0 {
            j += 1;
        }
        // Within a group, odd ones sort first. Cancel odd against even.
        let odd: Vec<u32> = keys[i..j].iter().filter(|k| !k.1).map(|k| k.2).collect();
        let even: Vec<u32> = keys[i..j].iter().filter(|k| k.1).map(|k| k.2).collect();
        for (a, b) in odd.iter().zip(even.iter()) {
            dead[*a as usize] = true;
            dead[*b as usize] = true;
            any = true;
        }
        i = j;
    }
    if any {
        let mut k = 0;
        for i in 0..tris.len() {
            if !dead[i] {
                tris[k] = tris[i];
                src[k] = src[i];
                k += 1;
            }
        }
        tris.truncate(k);
        src.truncate(k);
    }
}

/// Gives every fan of faces around a vertex its own output vertex.
///
/// Every directed edge is matched with one opposite directed edge (its twin),
/// or left open if its partner is a triangle outside the region. A fan is a
/// set of corners linked through twins. Where two matched pairs on the same
/// geometric edge would connect the same two fans, their partners are
/// exchanged, which separates the fans; that repeats until every output edge
/// has exactly two faces.
fn split_nonmanifold(
    verts: &[P3],
    tris: Vec<[u32; 3]>,
    meta: Vec<Meta>,
    n_input: u32,
    shared: &dyn Fn(u32) -> bool,
    shared_edge: &dyn Fn(u32, u32) -> bool,
) -> Result<Region, FinishError> {
    let nh = tris.len() * 3;
    // Half-edge `3 * face + k` runs from corner `k` to corner `k + 1`.
    let label = |h: u32| meta[(h / 3) as usize].orig[(h % 3) as usize];
    let next = |h: u32| (h / 3) * 3 + (h % 3 + 1) % 3;
    // The input edge a half-edge is, if it is one that outside triangles
    // may share: (from, to).
    let outer = |h: u32| -> Option<(u32, u32)> {
        let (a, b) = (label(h), label(next(h)));
        (a != NONE && b != NONE && shared_edge(a, b)).then_some((a, b))
    };
    // (undirected edge, backward?, half-edge)
    let mut edges: Vec<(u64, bool, u32)> = Vec::with_capacity(nh);
    for (f, t) in tris.iter().enumerate() {
        for k in 0..3 {
            let (a, b) = (t[k], t[(k + 1) % 3]);
            let (lo, hi, back) = if a < b { (a, b, false) } else { (b, a, true) };
            edges.push((((lo as u64) << 32) | hi as u64, back, (f * 3 + k) as u32));
        }
    }
    edges.sort_unstable();
    let mut twin: Vec<u32> = vec![NONE; nh];
    // Ranges of `edges` for geometric edges with more than one pair.
    let mut complex: Vec<(usize, usize, usize)> = Vec::new();
    let mut i = 0;
    while i < edges.len() {
        let mut j = i;
        while j < edges.len() && edges[j].0 == edges[i].0 {
            j += 1;
        }
        // Forward half-edges sort first.
        let fwd = edges[i..j].iter().filter(|e| !e.1).count();
        let simple = j - i == 2
            && fwd == 1
            && match (outer(edges[i].2), outer(edges[i + 1].2)) {
                (None, None) => true,
                (Some(x), Some(y)) => x == (y.1, y.0),
                _ => false,
            };
        if simple {
            let (x, y) = (edges[i].2, edges[i + 1].2);
            twin[x as usize] = y;
            twin[y as usize] = x;
            i = j;
            continue;
        }
        // Two halves of one input edge belong together. An input edge that
        // outside triangles may share is matched with nothing else; the
        // others are then matched in order.
        let both = |h: u32| -> Option<(u32, u32)> {
            let (a, b) = (label(h), label(next(h)));
            (a != NONE && b != NONE).then_some((a, b))
        };
        let mut pairs = 0;
        let mut rest_f: Vec<u32> = Vec::new();
        let mut rest_b: Vec<u32> = Vec::new();
        for e in &edges[i + fwd..j] {
            rest_b.push(e.2);
        }
        for e in &edges[i..i + fwd] {
            let x = e.2;
            let reverse = both(x).and_then(|lx| rest_b.iter().position(|&y| both(y) == Some((lx.1, lx.0))));
            if let Some(pos) = reverse {
                let y = rest_b.remove(pos);
                twin[x as usize] = y;
                twin[y as usize] = x;
                pairs += 1;
            } else {
                rest_f.push(x);
            }
        }
        // Next, halves that agree on the input vertex at either end, which
        // keeps the faces around an input vertex together.
        if !rest_f.is_empty() && !rest_b.is_empty() && rest_f.len() + rest_b.len() > 2 {
            for want in [2, 1] {
                let mut k = 0;
                while k < rest_f.len() {
                    let x = rest_f[k];
                    let (xs, xe) = (label(x), label(next(x)));
                    let found = rest_b.iter().position(|&y| {
                        let (ys, ye) = (label(y), label(next(y)));
                        let same = (xs != NONE && xs == ye) as u32 + (xe != NONE && xe == ys) as u32;
                        let clash = (xs != NONE && ye != NONE && xs != ye) || (xe != NONE && ys != NONE && xe != ys);
                        !clash && same >= want
                    });
                    if let Some(pos) = found {
                        let y = rest_b.remove(pos);
                        rest_f.remove(k);
                        twin[x as usize] = y;
                        twin[y as usize] = x;
                        pairs += 1;
                    } else {
                        k += 1;
                    }
                }
            }
        }
        // What is left: edges that outside triangles cannot share must find
        // a partner here, among their own kind first.
        let (mut inner_f, mut outer_f): (Vec<u32>, Vec<u32>) = rest_f.into_iter().partition(|&x| outer(x).is_none());
        let (mut inner_b, mut outer_b): (Vec<u32>, Vec<u32>) = rest_b.into_iter().partition(|&y| outer(y).is_none());
        while inner_f.len() > inner_b.len() && !outer_b.is_empty() {
            inner_b.push(outer_b.remove(0));
        }
        while inner_b.len() > inner_f.len() && !outer_f.is_empty() {
            inner_f.push(outer_f.remove(0));
        }
        if inner_f.len() != inner_b.len() {
            let (lo, hi) = ((edges[i].0 >> 32) as usize, (edges[i].0 & 0xffff_ffff) as usize);
            return Err(FinishError::Open { from: verts[lo], to: verts[hi] });
        }
        for (&x, &y) in inner_f.iter().zip(&inner_b) {
            twin[x as usize] = y;
            twin[y as usize] = x;
            pairs += 1;
        }
        if pairs > 1 {
            complex.push((i, i + fwd, j));
        }
        i = j;
    }
    // Fans: corner `h` (the start of half-edge `h`) is joined, around its
    // vertex, to the corner at the start of the twin of the half-edge
    // arriving at it.
    let fans = |twin: &[u32]| -> (Vec<u32>, u32) {
        let mut parent: Vec<u32> = (0..nh as u32).collect();
        for c in 0..nh as u32 {
            let arriving = (c / 3) * 3 + (c % 3 + 2) % 3;
            let t = twin[arriving as usize];
            if t != NONE {
                let (a, b) = (uf_find(&mut parent, c), uf_find(&mut parent, t));
                if a != b {
                    parent[a.max(b) as usize] = a.min(b);
                }
            }
        }
        let mut fan = vec![NONE; nh];
        let mut n = 0u32;
        for c in 0..nh as u32 {
            let r = uf_find(&mut parent, c);
            if fan[r as usize] == NONE {
                fan[r as usize] = n;
                n += 1;
            }
            fan[c as usize] = fan[r as usize];
        }
        (fan, n)
    };
    let (mut fan, mut n_fans) = fans(&twin);
    if !complex.is_empty() {
        let limit = nh + 16;
        let mut rounds = 0;
        let mut seen: FastMap<(u64, u64), ()> = FastMap::default();
        loop {
            // One sweep over all such edges with the current fans. A swap
            // changes the fans at both ends of its edge, so those are left
            // alone until the fans have been rebuilt.
            let mut swapped = false;
            let mut dirty = vec![false; n_fans as usize];
            // Fans that hold the same vertex shared with the outside are
            // one fan there.
            let mut key: Vec<u32> = (0..n_fans).map(|f| n_input + f).collect();
            for h in 0..nh as u32 {
                let l = label(h);
                if l != NONE && shared(l) {
                    let f = fan[h as usize] as usize;
                    key[f] = key[f].min(l);
                }
            }
            for &(i, mid, _) in &complex {
                // The fans a forward half-edge connects: at its start and end.
                let ends = |fan: &[u32], x: u32| (fan[x as usize], fan[next(x) as usize]);
                'pairs: for a in i..mid {
                    let xa = edges[a].2;
                    if twin[xa as usize] == NONE {
                        continue;
                    }
                    for b in a + 1..mid {
                        let xb = edges[b].2;
                        if twin[xb as usize] == NONE {
                            continue;
                        }
                        let e = ends(&fan, xa);
                        let e2 = ends(&fan, xb);
                        if (key[e.0 as usize], key[e.1 as usize]) == (key[e2.0 as usize], key[e2.1 as usize]) {
                            swapped = true;
                            if [e.0, e.1, e2.0, e2.1].iter().any(|&f| dirty[f as usize]) {
                                break 'pairs;
                            }
                            for f in [e.0, e.1, e2.0, e2.1] {
                                dirty[f as usize] = true;
                            }
                            let (ya, yb) = (twin[xa as usize], twin[xb as usize]);
                            twin[xa as usize] = yb;
                            twin[yb as usize] = xa;
                            twin[xb as usize] = ya;
                            twin[ya as usize] = xb;
                            break 'pairs;
                        }
                    }
                }
            }
            if !swapped {
                break;
            }
            rounds += 1;
            if rounds > limit {
                return Err(FinishError::Cleanup("could not separate faces that share an edge"));
            }
            // A matching seen before comes round again and again (each
            // round follows from the matching alone), up to the limit:
            // that is said at once, not after all those rounds. (Two
            // 64-bit sums of scrambled values over the matched pairs
            // stand for the matching.)
            let mut state = (0u64, 0u64);
            for &(i, mid, _) in &complex {
                for e in &edges[i..mid] {
                    let mut x = ((e.2 as u64) << 32 | twin[e.2 as usize] as u64).wrapping_add(0x9e37_79b9_7f4a_7c15);
                    x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
                    x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
                    state.0 = state.0.wrapping_add(x ^ (x >> 31));
                    state.1 = state.1.wrapping_add((x ^ (x >> 29)).wrapping_mul(0xff51_afd7_ed55_8ccd) | 1);
                }
            }
            if seen.insert(state, ()).is_some() {
                return Err(FinishError::Cleanup("could not separate faces that share an edge"));
            }
            (fan, n_fans) = fans(&twin);
        }
    }
    // One output vertex per fan. A fan that contains an input vertex shared
    // with the outside must be that vertex. Any other fan takes the lowest
    // input vertex among its corners that no fan has taken yet, or becomes
    // a new vertex.
    let mut id: Vec<u32> = vec![NONE; n_fans as usize];
    for h in 0..nh as u32 {
        let l = label(h);
        if l != NONE && shared(l) {
            let f = fan[h as usize] as usize;
            id[f] = id[f].min(l);
        }
    }
    // Should a fan hold several such vertices (they are at the same place),
    // the outside triangles' use of the others is redirected.
    let mut alias: Vec<(u32, u32)> = Vec::new();
    for h in 0..nh as u32 {
        let l = label(h);
        if l != NONE && shared(l) && id[fan[h as usize] as usize] != l {
            alias.push((l, id[fan[h as usize] as usize]));
        }
    }
    alias.sort_unstable();
    alias.dedup();
    let mut taken: FastMap<u32, ()> = FastMap::default();
    for &v in id.iter().filter(|&&v| v != NONE) {
        taken.insert(v, ());
    }
    let mut lowest: Vec<u32> = vec![NONE; n_fans as usize];
    for h in 0..nh as u32 {
        let l = label(h);
        if l != NONE {
            let f = fan[h as usize] as usize;
            lowest[f] = lowest[f].min(l);
        }
    }
    let mut new_verts: Vec<P3> = Vec::new();
    let mut out_tris: Vec<[u32; 3]> = Vec::with_capacity(tris.len());
    for (f, t) in tris.iter().enumerate() {
        let mut nt = [0u32; 3];
        for k in 0..3 {
            let r = fan[f * 3 + k] as usize;
            if id[r] == NONE {
                let l = lowest[r];
                if l != NONE && taken.insert(l, ()).is_none() {
                    id[r] = l;
                } else {
                    id[r] = n_input + new_verts.len() as u32;
                    new_verts.push(verts[t[k] as usize]);
                }
            }
            nt[k] = id[r];
        }
        out_tris.push(nt);
    }
    // Every edge of the region now has exactly two faces, or one where the
    // other is outside.
    let mut check: Vec<(u64, bool, u32)> = Vec::with_capacity(nh);
    for (f, t) in out_tris.iter().enumerate() {
        for k in 0..3 {
            let (a, b) = (t[k], t[(k + 1) % 3]);
            let (lo, hi, back) = if a < b { (a, b, false) } else { (b, a, true) };
            check.push((((lo as u64) << 32) | hi as u64, back, (f * 3 + k) as u32));
        }
    }
    check.sort_unstable();
    let mut i = 0;
    while i < check.len() {
        let mut j = i;
        while j < check.len() && check[j].0 == check[i].0 {
            j += 1;
        }
        let ok = match j - i {
            2 => !check[i].1 && check[i + 1].1,
            1 => twin[check[i].2 as usize] == NONE,
            _ => false,
        };
        if !ok {
            let h = check[i].2;
            let (a, b) = (tris[(h / 3) as usize][(h % 3) as usize], tris[(next(h) / 3) as usize][(next(h) % 3) as usize]);
            return Err(FinishError::Open { from: verts[a as usize], to: verts[b as usize] });
        }
        i = j;
    }
    let mut open: Vec<(u32, u32)> = Vec::new();
    for (f, t) in out_tris.iter().enumerate() {
        for k in 0..3 {
            if twin[f * 3 + k] == NONE {
                open.push((t[k], t[(k + 1) % 3]));
            }
        }
    }
    Ok(Region { new_verts, tris: out_tris, src: meta.iter().map(|m| m.src).collect(), alias, open })
}

fn uf_find(p: &mut [u32], mut x: u32) -> u32 {
    while p[x as usize] != x {
        p[x as usize] = p[p[x as usize] as usize];
        x = p[x as usize];
    }
    x
}
