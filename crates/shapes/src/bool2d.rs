//! Exact 2D booleans on `Shape2D`.
//!
//! All input edges are put into one planar arrangement:
//!
//! 1. Every pair of edges that crosses, touches or overlaps is found with
//!    the exact `orient2d` and split. A crossing creates a new vertex whose
//!    coordinates are rounded to `f64`; the pieces are then re-checked, and
//!    this repeats until no two edges meet anywhere but at shared vertices.
//!    From then on every decision is an exact predicate on the final
//!    coordinates, so rounding can move a vertex by an ulp but can never
//!    make the topology inconsistent.
//! 2. Edges that coincide are merged and their winding contributions added.
//!    This is the one rule for touching and coincident edges: two squares
//!    sharing an edge union into one outline, a hole flush with an edge
//!    opens it, and cutting a shape with itself leaves nothing.
//! 3. Winding numbers of both operands are propagated to every face, the
//!    edges where the result changes from inside to outside are kept, and
//!    they are chained into loops with the filled side on the left.
//!
//! Where the result touches itself at a vertex, loops are chained so that
//! every filled corner is walked on its own: holes that touch the outer
//! boundary (or each other) become part of one loop that visits the vertex
//! twice, and two filled areas meeting at a point become two loops.

use crate::error::{Result, ShapeError};
use crate::predicates::{orient2d, orient2d_sign, orient2d_value, P2};
use crate::shape2d::Shape2D;
use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};

/// Small multiplicative hasher for integer keys (the default SipHash is the
/// bottleneck otherwise).
#[derive(Default)]
pub(crate) struct Fx(u64);

impl Hasher for Fx {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        for b in bytes {
            self.write_u64(*b as u64);
        }
    }
    fn write_u64(&mut self, v: u64) {
        self.0 = (self.0.rotate_left(5) ^ v).wrapping_mul(0x51_7c_c1_b7_27_22_0a_95);
    }
    fn write_u32(&mut self, v: u32) {
        self.write_u64(v as u64);
    }
    fn write_usize(&mut self, v: usize) {
        self.write_u64(v as u64);
    }
}

pub(crate) type FxMap<K, V> = HashMap<K, V, BuildHasherDefault<Fx>>;

/// Which winding numbers count as filled.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FillRule {
    /// Filled where the winding number is not zero.
    NonZero,
    /// Filled where the winding number is odd.
    EvenOdd,
    /// Filled where the winding number is positive.
    Positive,
}

#[derive(Clone, Copy)]
enum Rule {
    Union,
    Difference,
    Intersection,
    Xor,
    Fill(FillRule),
}

impl Rule {
    #[inline]
    fn inside(self, wa: i32, wb: i32) -> bool {
        match self {
            Rule::Union => wa != 0 || wb != 0,
            Rule::Difference => wa != 0 && wb == 0,
            Rule::Intersection => wa != 0 && wb != 0,
            Rule::Xor => (wa != 0) != (wb != 0),
            Rule::Fill(FillRule::NonZero) => wa != 0,
            Rule::Fill(FillRule::EvenOdd) => wa & 1 != 0,
            Rule::Fill(FillRule::Positive) => wa > 0,
        }
    }
}

#[derive(Clone, Copy)]
struct Sg {
    u: u32,
    v: u32,
    /// Winding left minus right for the direction u -> v, per operand.
    da: i32,
    db: i32,
    fresh: bool,
}

struct Arrangement {
    /// Grid that new crossing points are rounded to: a power of two a few
    /// ulps of the largest input coordinate. Without it, crossings close to
    /// the origin (where floats are far finer than anywhere else in the
    /// drawing) could keep producing ever closer new crossings.
    grid: f64,
    pts: Vec<P2>,
    ids: FxMap<[u64; 2], u32>,
    segs: Vec<Sg>,
    /// Second-attempt mode: every vertex is moved onto the grid, which
    /// makes this plain iterated snap rounding.
    weld: bool,
}

impl Arrangement {
    fn vertex(&mut self, p: P2) -> u32 {
        let mut p = [p[0] + 0.0, p[1] + 0.0];
        if self.weld && self.grid > 0.0 {
            p = [(p[0] / self.grid).round() * self.grid + 0.0, (p[1] / self.grid).round() * self.grid + 0.0];
        }
        let key = [p[0].to_bits(), p[1].to_bits()];
        if let Some(&id) = self.ids.get(&key) {
            return id;
        }
        let next = self.pts.len() as u32;
        self.ids.insert(key, next);
        self.pts.push(p);
        next
    }
}

fn add_piece(map: &mut FxMap<(u32, u32), (i32, i32, bool)>, u: u32, v: u32, da: i32, db: i32, fresh: bool) {
    if u == v {
        return;
    }
    let (key, s) = if u < v { ((u, v), 1) } else { ((v, u), -1) };
    let e = map.entry(key).or_insert((0, 0, false));
    e.0 += s * da;
    e.1 += s * db;
    e.2 |= fresh;
}

fn map_to_segs(map: FxMap<(u32, u32), (i32, i32, bool)>) -> Vec<Sg> {
    let mut segs: Vec<Sg> = map
        .into_iter()
        .filter(|(_, d)| d.0 != 0 || d.1 != 0)
        .map(|((u, v), (da, db, fresh))| Sg { u, v, da, db, fresh })
        .collect();
    // Hash order is not part of the result: sort for determinism.
    segs.sort_unstable_by_key(|s| (s.u, s.v));
    segs
}

#[inline]
fn strictly_between(a: P2, b: P2, p: P2) -> bool {
    // p is known to be collinear with a-b; is it inside the open segment?
    if a[0] != b[0] {
        (p[0] > a[0].min(b[0])) && (p[0] < a[0].max(b[0]))
    } else {
        (p[1] > a[1].min(b[1])) && (p[1] < a[1].max(b[1]))
    }
}

/// One round: finds every pair of segments that meet away from a shared
/// vertex and returns the split points as (segment, vertex).
fn find_splits(arr: &mut Arrangement, first_round: bool) -> Vec<(u32, u32)> {
    let n = arr.segs.len();
    let mut order: Vec<u32> = (0..n as u32).collect();
    let boxes: Vec<[f64; 4]> = arr
        .segs
        .iter()
        .map(|s| {
            let (a, b) = (arr.pts[s.u as usize], arr.pts[s.v as usize]);
            [a[0].min(b[0]), a[1].min(b[1]), a[0].max(b[0]), a[1].max(b[1])]
        })
        .collect();
    order.sort_unstable_by(|&i, &j| boxes[i as usize][0].total_cmp(&boxes[j as usize][0]).then(i.cmp(&j)));
    let mut splits: Vec<(u32, u32)> = Vec::new();
    let g = arr.grid;
    let m = if arr.weld { 0.0 } else { 4.0 };
    let pull = if arr.weld { 0.0 } else { g };
    let gn = pull;
    for oi in 0..n {
        let i = order[oi] as usize;
        let bi = boxes[i];
        let si = arr.segs[i];
        for &j in &order[oi + 1..] {
            let j = j as usize;
            let bj = boxes[j];
            if bj[0] > bi[2] + g {
                break;
            }
            if bj[1] > bi[3] + g || bj[3] < bi[1] - g {
                continue;
            }
            let sj = arr.segs[j];
            if !first_round && !si.fresh && !sj.fresh {
                continue;
            }
            let (a, b) = (arr.pts[si.u as usize], arr.pts[si.v as usize]);
            let (c, d) = (arr.pts[sj.u as usize], arr.pts[sj.v as usize]);
            let shared_c = sj.u == si.u || sj.u == si.v;
            let shared_d = sj.v == si.u || sj.v == si.v;
            let o1 = if shared_c { 0 } else { orient2d_sign(a, b, c) };
            let o2 = if shared_d { 0 } else { orient2d_sign(a, b, d) };
            if shared_c || shared_d {
                // One common vertex: they can only overlap along a line.
                let (far_j, o) = if shared_c { (sj.v, o2) } else { (sj.u, o1) };
                let common = if shared_c { sj.u } else { sj.v };
                let far_i = if si.u == common { si.v } else { si.u };
                let (pc, pi, pj) = (arr.pts[common as usize], arr.pts[far_i as usize], arr.pts[far_j as usize]);
                if o != 0 {
                    // Not on one line, but a far end may run so close along
                    // the other segment that it has to go through it.
                    if near_inside(pc, pi, pj, gn, m) {
                        splits.push((i as u32, far_j));
                    } else if near_inside(pc, pj, pi, gn, m) {
                        splits.push((j as u32, far_i));
                    }
                    continue;
                }
                if strictly_between(pc, pi, pj) {
                    splits.push((i as u32, far_j));
                } else if strictly_between(pc, pj, pi) {
                    splits.push((j as u32, far_i));
                }
                continue;
            }
            let o3 = if o1 * o2 > 0 { 0 } else { orient2d_sign(c, d, a) };
            let o4 = if o1 * o2 > 0 { 0 } else { orient2d_sign(c, d, b) };
            if o1 * o2 > 0 || o3 * o4 > 0 {
                // No common point; but ends within the grid of the other
                // segment are pulled onto it.
                if near_inside(a, b, c, gn, m) {
                    splits.push((i as u32, sj.u));
                }
                if near_inside(a, b, d, gn, m) {
                    splits.push((i as u32, sj.v));
                }
                if near_inside(c, d, a, gn, m) {
                    splits.push((j as u32, si.u));
                }
                if near_inside(c, d, b, gn, m) {
                    splits.push((j as u32, si.v));
                }
                continue;
            }
            if o1 * o2 < 0 && o3 * o4 < 0 {
                // Proper crossing: one new vertex.
                // a and b are on opposite sides of c-d; the crossing divides
                // a-b in the ratio of their (accurately computed) distances.
                let (rx, ry) = (b[0] - a[0], b[1] - a[1]);
                let oa = orient2d_value(c, d, a);
                let ob = orient2d_value(c, d, b);
                let t = oa / (oa - ob);
                let mut x = if t <= 0.5 {
                    [a[0] + t * rx, a[1] + t * ry]
                } else {
                    [b[0] - (1.0 - t) * rx, b[1] - (1.0 - t) * ry]
                };
                if !(x[0].is_finite() && x[1].is_finite()) {
                    x = [(a[0] + b[0]) * 0.5, (a[1] + b[1]) * 0.5];
                }
                // Keep the point inside both boxes whatever the rounding.
                x[0] = x[0].clamp(bi[0].max(bj[0]), bi[2].min(bj[2]));
                x[1] = x[1].clamp(bi[1].max(bj[1]), bi[3].min(bj[3]));
                if arr.grid > 0.0 {
                    x[0] = (x[0] / arr.grid).round() * arr.grid;
                    x[1] = (x[1] / arr.grid).round() * arr.grid;
                }
                // A crossing right next to an end point goes through that
                // end point instead of making a new vertex beside it.
                let mut id = u32::MAX;
                for (end, q) in [(si.u, a), (si.v, b), (sj.u, c), (sj.v, d)] {
                    if (q[0] - x[0]).abs() <= pull && (q[1] - x[1]).abs() <= pull {
                        id = end;
                        break;
                    }
                }
                if id == u32::MAX {
                    id = arr.vertex(x);
                }
                if id != si.u && id != si.v {
                    splits.push((i as u32, id));
                }
                if id != sj.u && id != sj.v {
                    splits.push((j as u32, id));
                }
                continue;
            }
            // Touching or collinear: an end point lies inside the other segment.
            if o1 == 0 && in_open(a, b, c) {
                splits.push((i as u32, sj.u));
            }
            if o2 == 0 && in_open(a, b, d) {
                splits.push((i as u32, sj.v));
            }
            if o3 == 0 && in_open(c, d, a) {
                splits.push((j as u32, si.u));
            }
            if o4 == 0 && in_open(c, d, b) {
                splits.push((j as u32, si.v));
            }
        }
    }
    splits
}

/// Snap rounding, for the second attempt. All vertices are on the grid.
/// Every crossing of two segments becomes a grid vertex too, and then every
/// segment is rerouted through each vertex whose grid square it passes
/// through. Segments rerouted this way meet only at vertices (they may come
/// to lie on top of each other, which merges them), so nothing cascades.
fn snap_round(arr: &mut Arrangement) {
    // makes the crossing vertices; the splits themselves are redone below
    let _ = find_splits(arr, true);
    let g = arr.grid;
    let h = g * 0.5;
    let nv = arr.pts.len();
    let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
    for p in &arr.pts {
        for k in 0..2 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k]);
        }
    }
    let (w, ht) = ((hi[0] - lo[0]).max(g), (hi[1] - lo[1]).max(g));
    let cell = ((w * ht / nv.max(1) as f64).sqrt()).max(w.max(ht) / 2048.0).max(g);
    let nx = ((w / cell).floor() as usize + 1).min(4096);
    let ny = ((ht / cell).floor() as usize + 1).min(4096);
    let cx = |x: f64| (((x - lo[0]) / cell).floor().max(0.0) as usize).min(nx - 1);
    let cy = |y: f64| (((y - lo[1]) / cell).floor().max(0.0) as usize).min(ny - 1);
    let mut start = vec![0u32; nx * ny + 1];
    for p in &arr.pts {
        start[cy(p[1]) * nx + cx(p[0]) + 1] += 1;
    }
    for i in 0..nx * ny {
        start[i + 1] += start[i];
    }
    let mut fill = start.clone();
    let mut items = vec![0u32; nv];
    for (i, p) in arr.pts.iter().enumerate() {
        let c = cy(p[1]) * nx + cx(p[0]);
        items[fill[c] as usize] = i as u32;
        fill[c] += 1;
    }
    let mut map: FxMap<(u32, u32), (i32, i32, bool)> =
        FxMap::with_capacity_and_hasher(arr.segs.len() * 2, Default::default());
    let mut cuts: Vec<(f64, u32)> = Vec::new();
    for s in &arr.segs {
        let (a, b) = (arr.pts[s.u as usize], arr.pts[s.v as usize]);
        let bb = [a[0].min(b[0]) - h, a[1].min(b[1]) - h, a[0].max(b[0]) + h, a[1].max(b[1]) + h];
        let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
        cuts.clear();
        for yy in cy(bb[1])..=cy(bb[3]) {
            for xx in cx(bb[0])..=cx(bb[2]) {
                let c = yy * nx + xx;
                for &id in &items[start[c] as usize..start[c + 1] as usize] {
                    if id == s.u || id == s.v {
                        continue;
                    }
                    let p = arr.pts[id as usize];
                    if p[0] < bb[0] || p[0] > bb[2] || p[1] < bb[1] || p[1] > bb[3] {
                        continue;
                    }
                    // does the segment pass through the square around p?
                    let (mut pos, mut neg) = (false, false);
                    for corner in [[p[0] - h, p[1] - h], [p[0] + h, p[1] - h], [p[0] + h, p[1] + h], [p[0] - h, p[1] + h]] {
                        let o = orient2d_sign(a, b, corner);
                        pos |= o >= 0;
                        neg |= o <= 0;
                    }
                    if pos && neg {
                        cuts.push(((p[0] - a[0]) * dx + (p[1] - a[1]) * dy, id));
                    }
                }
            }
        }
        cuts.sort_unstable_by(|x, y| x.0.total_cmp(&y.0).then(x.1.cmp(&y.1)));
        let mut prev = s.u;
        for &(_, id) in cuts.iter() {
            add_piece(&mut map, prev, id, s.da, s.db, true);
            prev = id;
        }
        add_piece(&mut map, prev, s.v, s.da, s.db, true);
    }
    arr.segs = map_to_segs(map);
}

/// Is `p` within `g` of the inside of segment `a`-`b` (and not at an end)?
/// This only steers which splits are made, so it may be approximate: the
/// loop in `run` ends on exact tests alone.
#[inline]
fn near_inside(a: P2, b: P2, p: P2, g: f64, m: f64) -> bool {
    if g == 0.0 {
        return false;
    }
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let (px, py) = (p[0] - a[0], p[1] - a[1]);
    let len2 = dx * dx + dy * dy;
    let t = px * dx + py * dy;
    // Clear of both ends by more than the grid: a vertex next to an end
    // point is left alone (pulling it in would only swap the two).
    // (On the grid of the second attempt vertices cannot be that close.)
    let margin = m * g * len2.sqrt();
    if !(t > margin && t < len2 - margin) {
        return false;
    }
    let c = px * dy - py * dx;
    c * c <= g * g * len2
}

#[inline]
fn in_open(a: P2, b: P2, p: P2) -> bool {
    p[0] >= a[0].min(b[0])
        && p[0] <= a[0].max(b[0])
        && p[1] >= a[1].min(b[1])
        && p[1] <= a[1].max(b[1])
        && !(p[0] == a[0] && p[1] == a[1])
        && !(p[0] == b[0] && p[1] == b[1])
}

/// Counter-clockwise order of directions around `o`, starting at +X.
#[inline]
fn upper(o: P2, p: P2) -> bool {
    p[1] > o[1] || (p[1] == o[1] && p[0] > o[0])
}

fn angle_cmp(o: P2, p: P2, q: P2) -> std::cmp::Ordering {
    use std::cmp::Ordering::*;
    match (upper(o, p), upper(o, q)) {
        (true, false) => Less,
        (false, true) => Greater,
        _ => {
            let s = orient2d(o, p, q);
            if s > 0.0 {
                Less
            } else if s < 0.0 {
                Greater
            } else {
                Equal
            }
        }
    }
}

fn find(parent: &mut [u32], mut x: u32) -> u32 {
    while parent[x as usize] != x {
        parent[x as usize] = parent[parent[x as usize] as usize];
        x = parent[x as usize];
    }
    x
}

/// Runs the arrangement on contours of two operands and extracts the loops
/// where `rule` changes.
fn run(a: &[&[Vec<P2>]], b: &[&[Vec<P2>]], rule: Rule) -> Result<Shape2D> {
    // Nearly every input settles in one to three rounds with its vertices
    // untouched. Outlines that run within a few ulps of each other over a
    // long stretch can keep producing crossings; those are redone with
    // vertices closer than the grid (4 ulps of the largest coordinate)
    // treated as one vertex.
    match run_mode(a, b, rule, false) {
        Ok(Some(s)) => Ok(s),
        Ok(None) => match run_mode(a, b, rule, true)? {
            Some(s) => Ok(s),
            None => Err(ShapeError::geometry(
                "2D boolean did not settle: the outlines keep producing new crossings",
            )),
        },
        Err(e) => Err(e),
    }
}

fn run_mode(a: &[&[Vec<P2>]], b: &[&[Vec<P2>]], rule: Rule, weld: bool) -> Result<Option<Shape2D>> {
    let total: usize = a.iter().chain(b.iter()).map(|s| s.iter().map(|c| c.len()).sum::<usize>()).sum();
    let mut big: f64 = 0.0;
    for p in a.iter().chain(b.iter()).flat_map(|s| s.iter()).flatten() {
        big = big.max(p[0].abs()).max(p[1].abs());
    }
    let grid = if big > 0.0 && big.is_finite() {
        // 4 ulps of the largest coordinate
        let g = 2f64.powi(big.log2().floor() as i32 - 50);
        if g.is_normal() { g } else { 0.0 }
    } else {
        0.0
    };
    let mut arr = Arrangement {
        weld,
        grid,
        pts: Vec::with_capacity(total + total / 8),
        ids: FxMap::with_capacity_and_hasher(total + total / 8, Default::default()),
        segs: Vec::new(),
    };
    {
        let mut map: FxMap<(u32, u32), (i32, i32, bool)> = FxMap::with_capacity_and_hasher(total, Default::default());
        for (group, shapes) in [a, b].into_iter().enumerate() {
            for contours in shapes {
                for c in contours.iter() {
                    let n = c.len();
                    if n < 2 {
                        continue;
                    }
                    let mut prev = arr.vertex(c[n - 1]);
                    for &p in c {
                        if !(p[0].is_finite() && p[1].is_finite()) {
                            return Err(ShapeError::geometry("a 2D point is not a finite number"));
                        }
                        let id = arr.vertex(p);
                        let (da, db) = if group == 0 { (1, 0) } else { (0, 1) };
                        add_piece(&mut map, prev, id, da, db, false);
                        prev = id;
                    }
                }
            }
        }
        arr.segs = map_to_segs(map);
    }

    if weld && arr.grid > 0.0 {
        snap_round(&mut arr);
    }

    // ---- split until no two segments meet away from shared vertices ----
    let mut round = 0;
    loop {
        let mut splits = find_splits(&mut arr, round == 0);
        if splits.is_empty() {
            break;
        }
        round += 1;
        if round > if weld { 60 } else { 8 } {
            return Ok(None);
        }
        splits.sort_unstable();
        splits.dedup();
        let mut map: FxMap<(u32, u32), (i32, i32, bool)> =
            FxMap::with_capacity_and_hasher(arr.segs.len() + splits.len(), Default::default());
        let mut k = 0;
        let mut cuts: Vec<(f64, u32)> = Vec::new();
        for (si, s) in arr.segs.iter().enumerate() {
            if k >= splits.len() || splits[k].0 as usize != si {
                add_piece(&mut map, s.u, s.v, s.da, s.db, false);
                continue;
            }
            let (pa, pb) = (arr.pts[s.u as usize], arr.pts[s.v as usize]);
            let (dx, dy) = (pb[0] - pa[0], pb[1] - pa[1]);
            cuts.clear();
            while k < splits.len() && splits[k].0 as usize == si {
                let p = arr.pts[splits[k].1 as usize];
                cuts.push(((p[0] - pa[0]) * dx + (p[1] - pa[1]) * dy, splits[k].1));
                k += 1;
            }
            cuts.sort_unstable_by(|x, y| x.0.total_cmp(&y.0).then(x.1.cmp(&y.1)));
            let mut prev = s.u;
            for &(_, id) in cuts.iter() {
                add_piece(&mut map, prev, id, s.da, s.db, true);
                prev = id;
            }
            add_piece(&mut map, prev, s.v, s.da, s.db, true);
        }
        arr.segs = map_to_segs(map);
    }

    let segs = &arr.segs;
    let pts = &arr.pts;
    let nv = pts.len();
    if segs.is_empty() {
        return Ok(Some(Shape2D::default()));
    }

    // ---- half-edges around every vertex, in counter-clockwise order ----
    // half-edge 2e runs u -> v, 2e + 1 runs v -> u
    let mut start = vec![0u32; nv + 1];
    for s in segs {
        start[s.u as usize + 1] += 1;
        start[s.v as usize + 1] += 1;
    }
    for i in 0..nv {
        start[i + 1] += start[i];
    }
    let mut fan = vec![0u32; 2 * segs.len()];
    {
        let mut fill = start.clone();
        for (e, s) in segs.iter().enumerate() {
            fan[fill[s.u as usize] as usize] = 2 * e as u32;
            fill[s.u as usize] += 1;
            fan[fill[s.v as usize] as usize] = 2 * e as u32 + 1;
            fill[s.v as usize] += 1;
        }
    }
    let head = |h: u32| -> u32 {
        let s = &segs[(h >> 1) as usize];
        if h & 1 == 0 {
            s.v
        } else {
            s.u
        }
    };
    let delta = |h: u32| -> (i32, i32) {
        let s = &segs[(h >> 1) as usize];
        if h & 1 == 0 {
            (s.da, s.db)
        } else {
            (-s.da, -s.db)
        }
    };
    // position of every half-edge within the fan of its tail vertex
    let mut slot = vec![0u32; 2 * segs.len()];
    for v in 0..nv {
        let (s, e) = (start[v] as usize, start[v + 1] as usize);
        if e - s > 2 {
            let o = pts[v];
            fan[s..e].sort_unstable_by(|&x, &y| angle_cmp(o, pts[head(x) as usize], pts[head(y) as usize]).then(x.cmp(&y)));
        } else if e - s == 2 {
            let o = pts[v];
            if angle_cmp(o, pts[head(fan[s]) as usize], pts[head(fan[s + 1]) as usize]) == std::cmp::Ordering::Greater {
                fan.swap(s, s + 1);
            }
        }
        for (k, &h) in fan[s..e].iter().enumerate() {
            slot[h as usize] = (s + k) as u32;
        }
    }

    // ---- connected components and their reference winding ----
    let mut parent: Vec<u32> = (0..nv as u32).collect();
    for s in segs {
        let (x, y) = (find(&mut parent, s.u), find(&mut parent, s.v));
        if x != y {
            parent[x.max(y) as usize] = x.min(y);
        }
    }
    // Per component: lowest-leftmost vertex and bounding box.
    let mut comp_of = vec![u32::MAX; nv];
    let mut comps: Vec<(u32, [f64; 4])> = Vec::new(); // (min vertex, bbox)
    for v in 0..nv {
        if start[v] == start[v + 1] {
            continue;
        }
        let r = find(&mut parent, v as u32) as usize;
        if comp_of[r] == u32::MAX {
            comp_of[r] = comps.len() as u32;
            comps.push((v as u32, [f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY]));
        }
        let c = comp_of[r];
        comp_of[v] = c;
        let p = pts[v];
        let entry = &mut comps[c as usize];
        let m = pts[entry.0 as usize];
        if p[0] < m[0] || (p[0] == m[0] && p[1] < m[1]) {
            entry.0 = v as u32;
        }
        entry.1 = [entry.1[0].min(p[0]), entry.1[1].min(p[1]), entry.1[2].max(p[0]), entry.1[3].max(p[1])];
    }
    // Edges grouped by component, for the ray casts.
    let nc = comps.len();
    let mut cstart = vec![0u32; nc + 1];
    for s in segs {
        cstart[comp_of[s.u as usize] as usize + 1] += 1;
    }
    for i in 0..nc {
        cstart[i + 1] += cstart[i];
    }
    let mut cedges = vec![0u32; segs.len()];
    if nc > 1 {
        let mut fill = cstart.clone();
        for (e, s) in segs.iter().enumerate() {
            let c = comp_of[s.u as usize] as usize;
            cedges[fill[c] as usize] = e as u32;
            fill[c] += 1;
        }
    }

    // left winding of every half-edge
    let mut wl: Vec<(i32, i32)> = vec![(i32::MIN, 0); 2 * segs.len()];
    let mut stack: Vec<u32> = Vec::new();
    for ci in 0..nc {
        let (v0, _) = comps[ci];
        let p0 = pts[v0 as usize];
        // Winding just west of v0, from every other component around it.
        let mut w0 = (0i32, 0i32);
        for (cj, (_, bb)) in comps.iter().enumerate() {
            if cj == ci || p0[0] < bb[0] || p0[0] > bb[2] || p0[1] < bb[1] || p0[1] > bb[3] {
                continue;
            }
            for &e in &cedges[cstart[cj] as usize..cstart[cj + 1] as usize] {
                let s = &segs[e as usize];
                let (pa, pb) = (pts[s.u as usize], pts[s.v as usize]);
                if (pa[1] > p0[1]) == (pb[1] > p0[1]) {
                    continue;
                }
                let o = orient2d(pa, pb, p0);
                if pb[1] > pa[1] {
                    // upward edge, crossed left to right when it is west of p0
                    if o < 0.0 {
                        w0.0 -= s.da;
                        w0.1 -= s.db;
                    }
                } else if o > 0.0 {
                    w0.0 += s.da;
                    w0.1 += s.db;
                }
            }
        }
        // The west sector is on the left of the last half-edge that points
        // into the upper half (or of the last one at all).
        let (s, e) = (start[v0 as usize] as usize, start[v0 as usize + 1] as usize);
        let mut pick = e - 1;
        for k in (s..e).rev() {
            if upper(p0, pts[head(fan[k]) as usize]) {
                pick = k;
                break;
            }
        }
        wl[fan[pick] as usize] = w0;
        stack.clear();
        stack.push(fan[pick]);
        while let Some(h) = stack.pop() {
            // spread around the tail vertex of h
            let tail = head(h ^ 1) as usize;
            let (s, e) = (start[tail] as usize, start[tail + 1] as usize);
            let k0 = slot[h as usize] as usize;
            let mut w = wl[h as usize];
            let mut k = k0;
            loop {
                k = if k + 1 == e { s } else { k + 1 };
                if k == k0 {
                    break;
                }
                let g = fan[k];
                let d = delta(g);
                w = (w.0 + d.0, w.1 + d.1);
                if wl[g as usize].0 == i32::MIN {
                    wl[g as usize] = w;
                    // and across to the other end of g
                    let t = g ^ 1;
                    if wl[t as usize].0 == i32::MIN {
                        wl[t as usize] = (w.0 - d.0, w.1 - d.1);
                        stack.push(t);
                    }
                }
            }
            let t = h ^ 1;
            if wl[t as usize].0 == i32::MIN {
                let d = delta(h);
                wl[t as usize] = (wl[h as usize].0 - d.0, wl[h as usize].1 - d.1);
                stack.push(t);
            }
        }
    }

    // ---- keep the half-edges with the result on their left only ----
    let mut keep = vec![false; 2 * segs.len()];
    let mut kept = 0usize;
    for e in 0..segs.len() {
        let h = 2 * e;
        let l = wl[h];
        let r = wl[h + 1];
        debug_assert!(l.0 != i32::MIN && r.0 != i32::MIN);
        let (il, ir) = (rule.inside(l.0, l.1), rule.inside(r.0, r.1));
        if il && !ir {
            keep[h] = true;
            kept += 1;
        } else if ir && !il {
            keep[h + 1] = true;
            kept += 1;
        }
    }
    if kept == 0 {
        return Ok(Some(Shape2D::default()));
    }
    let mut out_deg = vec![0u8; nv];
    for (h, k) in keep.iter().enumerate() {
        if *k {
            let tail = head(h as u32 ^ 1) as usize;
            out_deg[tail] = out_deg[tail].saturating_add(1);
        }
    }

    // ---- chain into loops ----
    let mut used = vec![false; 2 * segs.len()];
    let mut contours: Vec<Vec<P2>> = Vec::new();
    let mut ring: Vec<u32> = Vec::new();
    for h0 in 0..2 * segs.len() as u32 {
        if !keep[h0 as usize] || used[h0 as usize] {
            continue;
        }
        ring.clear();
        let mut h = h0;
        loop {
            used[h as usize] = true;
            let v = head(h);
            ring.push(v);
            // Next: the first kept half-edge clockwise from the way back.
            let (s, e) = (start[v as usize] as usize, start[v as usize + 1] as usize);
            let back = slot[(h ^ 1) as usize] as usize;
            let mut k = back;
            let mut next = u32::MAX;
            loop {
                k = if k == s { e - 1 } else { k - 1 };
                if k == back {
                    break;
                }
                if keep[fan[k] as usize] {
                    next = fan[k];
                    break;
                }
            }
            if next == u32::MAX || (used[next as usize] && next != h0) {
                return Err(ShapeError::geometry("2D boolean: result outline does not close (internal error)"));
            }
            if next == h0 {
                break;
            }
            h = next;
        }
        // Drop vertices that lie exactly on the line between their
        // neighbours, unless another part of the result also uses them.
        let m = ring.len();
        let mut pts_out: Vec<P2> = Vec::with_capacity(m);
        let mut ids_out: Vec<u32> = Vec::with_capacity(m);
        for &v in ring.iter() {
            while pts_out.len() >= 2 {
                let l = ids_out[ids_out.len() - 1];
                if out_deg[l as usize] == 1
                    && orient2d(pts_out[pts_out.len() - 2], pts_out[pts_out.len() - 1], pts[v as usize]) == 0.0
                {
                    pts_out.pop();
                    ids_out.pop();
                } else {
                    break;
                }
            }
            pts_out.push(pts[v as usize]);
            ids_out.push(v);
        }
        // wrap-around
        loop {
            let n = pts_out.len();
            if n < 3 {
                break;
            }
            if out_deg[ids_out[n - 1] as usize] == 1 && orient2d(pts_out[n - 2], pts_out[n - 1], pts_out[0]) == 0.0 {
                pts_out.pop();
                ids_out.pop();
                continue;
            }
            if out_deg[ids_out[0] as usize] == 1 && orient2d(pts_out[n - 1], pts_out[0], pts_out[1]) == 0.0 {
                pts_out.remove(0);
                ids_out.remove(0);
                continue;
            }
            break;
        }
        if pts_out.len() >= 3 {
            contours.push(pts_out);
        }
    }
    Ok(Some(Shape2D::from_valid(contours)))
}

/// Union of two shapes.
pub fn union(a: &Shape2D, b: &Shape2D) -> Result<Shape2D> {
    if a.is_empty() {
        return Ok(b.clone());
    }
    if b.is_empty() {
        return Ok(a.clone());
    }
    if let (Some(x), Some(y)) = (a.bounds(), b.bounds()) {
        if x[0][0] > y[1][0] || y[0][0] > x[1][0] || x[0][1] > y[1][1] || y[0][1] > x[1][1] {
            // apart: nothing to work out
            let mut c = a.contours().to_vec();
            c.extend_from_slice(b.contours());
            return Ok(Shape2D::from_valid(c));
        }
    }
    run(&[a.contours()], &[b.contours()], Rule::Union)
}

/// `a` minus `b`.
pub fn difference(a: &Shape2D, b: &Shape2D) -> Result<Shape2D> {
    if a.is_empty() || b.is_empty() {
        return Ok(a.clone());
    }
    run(&[a.contours()], &[b.contours()], Rule::Difference)
}

/// The area common to both shapes.
pub fn intersection(a: &Shape2D, b: &Shape2D) -> Result<Shape2D> {
    if a.is_empty() || b.is_empty() {
        return Ok(Shape2D::default());
    }
    run(&[a.contours()], &[b.contours()], Rule::Intersection)
}

/// The area in exactly one of the shapes.
pub fn xor(a: &Shape2D, b: &Shape2D) -> Result<Shape2D> {
    run(&[a.contours()], &[b.contours()], Rule::Xor)
}

/// Union of any number of shapes in one pass.
pub fn union_all(shapes: &[&Shape2D]) -> Result<Shape2D> {
    match shapes.len() {
        0 => Ok(Shape2D::default()),
        1 => Ok(shapes[0].clone()),
        _ => {
            // Shapes whose bounding boxes touch nothing else pass through
            // untouched; only clusters of overlapping boxes are arranged.
            let n = shapes.len();
            let boxes: Vec<Option<[P2; 2]>> = shapes.iter().map(|s| s.bounds()).collect();
            let mut order: Vec<usize> = (0..n).filter(|&i| boxes[i].is_some()).collect();
            order.sort_by(|&i, &j| boxes[i].unwrap()[0][0].total_cmp(&boxes[j].unwrap()[0][0]).then(i.cmp(&j)));
            let mut parent: Vec<u32> = (0..n as u32).collect();
            for (oi, &i) in order.iter().enumerate() {
                let bi = boxes[i].unwrap();
                for &j in &order[oi + 1..] {
                    let bj = boxes[j].unwrap();
                    if bj[0][0] > bi[1][0] {
                        break;
                    }
                    if bj[0][1] <= bi[1][1] && bj[1][1] >= bi[0][1] {
                        let (x, y) = (find(&mut parent, i as u32), find(&mut parent, j as u32));
                        if x != y {
                            parent[x.max(y) as usize] = x.min(y);
                        }
                    }
                }
            }
            let mut groups: Vec<Vec<usize>> = vec![Vec::new(); n];
            for &i in &order {
                groups[find(&mut parent, i as u32) as usize].push(i);
            }
            let mut out: Vec<Vec<P2>> = Vec::new();
            for g in groups.iter().filter(|g| !g.is_empty()) {
                if g.len() == 1 {
                    out.extend_from_slice(shapes[g[0]].contours());
                } else {
                    let all: Vec<&[Vec<P2>]> = g.iter().map(|&i| shapes[i].contours()).collect();
                    out.extend(run(&all, &[], Rule::Fill(FillRule::NonZero))?.into_contours());
                }
            }
            Ok(Shape2D::from_valid(out))
        }
    }
}

/// Turns arbitrary closed loops into a valid shape: loops may cross
/// themselves and each other, overlap, touch and run in any direction.
/// `rule` decides what is filled.
pub fn resolve(contours: &[Vec<P2>], rule: FillRule) -> Result<Shape2D> {
    run(&[contours], &[], Rule::Fill(rule))
}
