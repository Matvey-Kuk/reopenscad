//! Triangulation of a `Shape2D` (polygons with holes).
//!
//! Each outer contour is handled with its own holes. Holes are joined to the
//! outer boundary by bridges to the nearest visible vertex, then the
//! resulting single loop is ear-clipped. Every decision uses the exact
//! `orient2d`, so collinear points, bridges and repeated positions cannot
//! flip a test. A grid over the reflex vertices keeps the ear test local.
//!
//! The output uses exactly the input vertices (indices into the flattened
//! point list, contour after contour), adds none, and contains no
//! zero-area triangle.

use crate::error::{Result, ShapeError};
use crate::predicates::{on_segment, orient2d, orient2d_sign, P2};
use crate::shape2d::{nesting, Shape2D};

const NONE: u32 = u32::MAX;

struct Loop {
    pos: Vec<P2>,
    orig: Vec<u32>,
    prev: Vec<u32>,
    next: Vec<u32>,
}

impl Loop {
    fn add_ring(&mut self, pts: &[P2], base: u32) -> u32 {
        let first = self.pos.len() as u32;
        let n = pts.len() as u32;
        for (i, p) in pts.iter().enumerate() {
            let i = i as u32;
            self.pos.push(*p);
            self.orig.push(base + i);
            self.prev.push(first + (i + n - 1) % n);
            self.next.push(first + (i + 1) % n);
        }
        first
    }
    fn dup(&mut self, node: u32) -> u32 {
        let id = self.pos.len() as u32;
        self.pos.push(self.pos[node as usize]);
        self.orig.push(self.orig[node as usize]);
        self.prev.push(NONE);
        self.next.push(NONE);
        id
    }
    #[inline]
    fn p(&self, i: u32) -> P2 {
        self.pos[i as usize]
    }
}

#[inline]
fn same(a: P2, b: P2) -> bool {
    a[0] == b[0] && a[1] == b[1]
}

/// True when `x` lies strictly inside the interior angle at `v` of a loop
/// whose filled side is on the left (`p` before `v`, `n` after).
fn in_cone(p: P2, v: P2, n: P2, x: P2) -> bool {
    let a = orient2d(p, v, x);
    let b = orient2d(v, n, x);
    if orient2d(p, v, n) >= 0.0 {
        a > 0.0 && b > 0.0
    } else {
        a > 0.0 || b > 0.0
    }
}

struct Seg {
    a: P2,
    b: P2,
}

/// Is the open segment `m`-`v` free of every edge and vertex?
fn segment_free(m: P2, v: P2, edges: &[Seg]) -> bool {
    let minx = m[0].min(v[0]);
    let maxx = m[0].max(v[0]);
    let miny = m[1].min(v[1]);
    let maxy = m[1].max(v[1]);
    for e in edges {
        let (a, b) = (e.a, e.b);
        if (a[0] < minx && b[0] < minx)
            || (a[0] > maxx && b[0] > maxx)
            || (a[1] < miny && b[1] < miny)
            || (a[1] > maxy && b[1] > maxy)
        {
            continue;
        }
        let a_end = same(a, m) || same(a, v);
        let b_end = same(b, m) || same(b, v);
        // A vertex on the bridge blocks it.
        if !a_end && on_segment(m, v, a) {
            return false;
        }
        if !b_end && on_segment(m, v, b) {
            return false;
        }
        if a_end || b_end {
            continue;
        }
        let o1 = orient2d_sign(m, v, a);
        let o2 = orient2d_sign(m, v, b);
        if o1 * o2 >= 0 {
            continue;
        }
        let o3 = orient2d_sign(a, b, m);
        let o4 = orient2d_sign(a, b, v);
        if o3 * o4 <= 0 {
            // Proper crossing, or an end of the bridge lies on this edge.
            return false;
        }
    }
    true
}

/// Uniform grid over the positions of the reflex nodes of a loop.
struct Grid {
    minx: f64,
    miny: f64,
    inv: f64,
    nx: usize,
    ny: usize,
    start: Vec<u32>,
    items: Vec<u32>,
}

impl Grid {
    fn build(lp: &Loop, nodes: &[u32]) -> Grid {
        let mut b = [f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY];
        for &i in nodes {
            let p = lp.p(i);
            b[0] = b[0].min(p[0]);
            b[1] = b[1].min(p[1]);
            b[2] = b[2].max(p[0]);
            b[3] = b[3].max(p[1]);
        }
        if nodes.is_empty() {
            return Grid { minx: 0.0, miny: 0.0, inv: 0.0, nx: 1, ny: 1, start: vec![0, 0], items: Vec::new() };
        }
        let w = b[2] - b[0];
        let h = b[3] - b[1];
        let cells = (nodes.len() / 2).max(1) as f64;
        let size = ((w * h) / cells).sqrt().max(w.max(h) / 2048.0);
        let (inv, nx, ny) = if size > 0.0 && size.is_finite() {
            let nx = ((w / size) as usize + 1).min(4096);
            let ny = ((h / size) as usize + 1).min(4096);
            (1.0 / size, nx, ny)
        } else {
            (0.0, 1, 1)
        };
        let mut g = Grid { minx: b[0], miny: b[1], inv, nx, ny, start: vec![0; nx * ny + 1], items: vec![0; nodes.len()] };
        for &i in nodes {
            let c = g.cell_of(lp.p(i));
            g.start[c + 1] += 1;
        }
        for c in 0..nx * ny {
            g.start[c + 1] += g.start[c];
        }
        let mut fill = g.start.clone();
        for &i in nodes {
            let c = g.cell_of(lp.p(i));
            g.items[fill[c] as usize] = i;
            fill[c] += 1;
        }
        g
    }
    #[inline]
    fn cx(&self, x: f64) -> usize {
        let v = (x - self.minx) * self.inv;
        if v > 0.0 {
            (v as usize).min(self.nx - 1)
        } else {
            0
        }
    }
    #[inline]
    fn cy(&self, y: f64) -> usize {
        let v = (y - self.miny) * self.inv;
        if v > 0.0 {
            (v as usize).min(self.ny - 1)
        } else {
            0
        }
    }
    fn cell_of(&self, p: P2) -> usize {
        self.cy(p[1]) * self.nx + self.cx(p[0])
    }
}

fn err_internal(what: &str) -> ShapeError {
    ShapeError::geometry(format!(
        "could not triangulate the outline ({what}); check it for touching or crossing edges"
    ))
}

/// Triangulates one outer contour with its holes. `rings[0]` is the outer
/// contour (CCW), the rest are holes (CW). `bases[i]` is the flattened index
/// of the first point of ring `i`.
fn triangulate_group(rings: &[&[P2]], bases: &[u32], out: &mut Vec<[u32; 3]>) -> Result<()> {
    let total: usize = rings.iter().map(|r| r.len()).sum();
    let holes = rings.len() - 1;
    let expect = total + 2 * holes - 2;
    let out_start = out.len();

    // Fast paths.
    if holes == 0 && rings[0].len() == 3 {
        out.push([bases[0], bases[0] + 1, bases[0] + 2]);
        return Ok(());
    }

    let cap = total + 2 * holes;
    let mut lp = Loop {
        pos: Vec::with_capacity(cap),
        orig: Vec::with_capacity(cap),
        prev: Vec::with_capacity(cap),
        next: Vec::with_capacity(cap),
    };
    let outer_first = lp.add_ring(rings[0], bases[0]);

    if holes > 0 {
        let mut edges: Vec<Seg> = Vec::with_capacity(total + holes);
        for r in rings {
            let n = r.len();
            for i in 0..n {
                edges.push(Seg { a: r[i], b: r[(i + 1) % n] });
            }
        }
        // Rightmost vertex of every hole; holes are merged right to left so
        // that everything right of the current hole is already one loop.
        let mut order: Vec<(usize, usize)> = (1..rings.len())
            .map(|h| {
                let r = rings[h];
                let n = r.len();
                let mut k = 0;
                for i in 1..n {
                    if r[i][0] > r[k][0] || (r[i][0] == r[k][0] && r[i][1] < r[k][1]) {
                        k = i;
                    }
                }
                // A hole that touches itself there passes through the point
                // more than once: take the pass whose filled corner faces +X.
                let east = [r[k][0] + r[k][0].abs().max(1.0), r[k][1]];
                for i in 0..n {
                    if same(r[i], r[k]) && in_cone(r[(i + n - 1) % n], r[i], r[(i + 1) % n], east) {
                        k = i;
                        break;
                    }
                }
                (h, k)
            })
            .collect();
        order.sort_by(|a, b| {
            let pa = rings[a.0][a.1];
            let pb = rings[b.0][b.1];
            pb[0].total_cmp(&pa[0]).then(pa[1].total_cmp(&pb[1])).then(a.0.cmp(&b.0))
        });

        // Nodes of the merged loop, as bridge candidates.
        let mut merged: Vec<u32> = (0..rings[0].len() as u32).map(|i| outer_first + i).collect();
        let mut cand: Vec<(f64, u32)> = Vec::new();
        for (h, k) in order {
            let first = lp.add_ring(rings[h], bases[h]);
            let m = first + k as u32;
            let mp = lp.p(m);
            let (m_prev, m_next) = (lp.p(lp.prev[m as usize]), lp.p(lp.next[m as usize]));

            cand.clear();
            for &v in &merged {
                let q = lp.p(v);
                let (dx, dy) = (q[0] - mp[0], q[1] - mp[1]);
                cand.push((dx * dx + dy * dy, v));
            }
            let visible = |lp: &Loop, v: u32| -> bool {
                let q = lp.p(v);
                if same(q, mp) {
                    return false;
                }
                in_cone(lp.p(lp.prev[v as usize]), q, lp.p(lp.next[v as usize]), mp)
                    && in_cone(m_prev, mp, m_next, q)
                    && segment_free(mp, q, &edges)
            };
            let cmp = |a: &(f64, u32), b: &(f64, u32)| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1));
            let mut found = NONE;
            let k_first = cand.len().min(12);
            if k_first < cand.len() {
                cand.select_nth_unstable_by(k_first - 1, cmp);
            }
            cand[..k_first].sort_by(cmp);
            for &(_, v) in &cand[..k_first] {
                if visible(&lp, v) {
                    found = v;
                    break;
                }
            }
            if found == NONE && k_first < cand.len() {
                cand[k_first..].sort_by(cmp);
                for &(_, v) in &cand[k_first..] {
                    if visible(&lp, v) {
                        found = v;
                        break;
                    }
                }
            }
            if found == NONE {
                return Err(err_internal("a hole cannot be connected to its outer boundary"));
            }
            let v = found;
            // Splice: v -> m ... (hole) ... m_last -> m2 -> v2 -> old next of v
            let vn = lp.next[v as usize];
            let m_last = lp.prev[m as usize];
            let m2 = lp.dup(m);
            let v2 = lp.dup(v);
            lp.next[v as usize] = m;
            lp.prev[m as usize] = v;
            lp.next[m_last as usize] = m2;
            lp.prev[m2 as usize] = m_last;
            lp.next[m2 as usize] = v2;
            lp.prev[v2 as usize] = m2;
            lp.next[v2 as usize] = vn;
            lp.prev[vn as usize] = v2;
            edges.push(Seg { a: lp.p(v), b: mp });
            for i in 0..rings[h].len() as u32 {
                merged.push(first + i);
            }
            merged.push(m2);
            merged.push(v2);
        }
    }

    // ---- ear clipping ----
    let n_nodes = lp.pos.len();
    let mut remaining = n_nodes;
    let mut removed = vec![false; n_nodes];
    let mut reflex = vec![false; n_nodes];
    let mut reflex_nodes: Vec<u32> = Vec::new();
    {
        let mut i = outer_first;
        loop {
            let (p, n) = (lp.prev[i as usize], lp.next[i as usize]);
            if orient2d(lp.p(p), lp.p(i), lp.p(n)) <= 0.0 {
                reflex[i as usize] = true;
                reflex_nodes.push(i);
            }
            i = n;
            if i == outer_first {
                break;
            }
        }
    }
    let grid = Grid::build(&lp, &reflex_nodes);

    let is_ear = |lp: &Loop, removed: &[bool], reflex: &[bool], t: u32| -> bool {
        if reflex[t as usize] {
            return false;
        }
        let (pi, ni) = (lp.prev[t as usize], lp.next[t as usize]);
        let (a, b, c) = (lp.p(pi), lp.p(t), lp.p(ni));
        if grid.items.is_empty() {
            return true;
        }
        let x0 = grid.cx(a[0].min(b[0]).min(c[0]));
        let x1 = grid.cx(a[0].max(b[0]).max(c[0]));
        let y0 = grid.cy(a[1].min(b[1]).min(c[1]));
        let y1 = grid.cy(a[1].max(b[1]).max(c[1]));
        let minx = a[0].min(b[0]).min(c[0]);
        let maxx = a[0].max(b[0]).max(c[0]);
        let miny = a[1].min(b[1]).min(c[1]);
        let maxy = a[1].max(b[1]).max(c[1]);
        for cy in y0..=y1 {
            for cx in x0..=x1 {
                let cell = cy * grid.nx + cx;
                let (s, e) = (grid.start[cell] as usize, grid.start[cell + 1] as usize);
                for &x in &grid.items[s..e] {
                    if removed[x as usize] || !reflex[x as usize] || x == pi || x == t || x == ni {
                        continue;
                    }
                    let q = lp.p(x);
                    if q[0] < minx || q[0] > maxx || q[1] < miny || q[1] > maxy {
                        continue;
                    }
                    if same(q, a) || same(q, b) || same(q, c) {
                        continue;
                    }
                    if orient2d(a, b, q) >= 0.0 && orient2d(b, c, q) >= 0.0 && orient2d(c, a, q) >= 0.0 {
                        return false;
                    }
                }
            }
        }
        true
    };

    let mut ear = outer_first;
    let mut stop = ear;
    let mut idle = 0usize; // nodes visited since the last clip
    while remaining > 3 {
        if is_ear(&lp, &removed, &reflex, ear) {
            let (p, n) = (lp.prev[ear as usize], lp.next[ear as usize]);
            out.push([lp.orig[p as usize], lp.orig[ear as usize], lp.orig[n as usize]]);
            removed[ear as usize] = true;
            lp.next[p as usize] = n;
            lp.prev[n as usize] = p;
            remaining -= 1;
            for x in [p, n] {
                if reflex[x as usize] {
                    let (xp, xn) = (lp.prev[x as usize], lp.next[x as usize]);
                    if orient2d(lp.p(xp), lp.p(x), lp.p(xn)) > 0.0 {
                        reflex[x as usize] = false;
                    }
                }
            }
            // Skip the next vertex: avoids long fans of sliver triangles.
            ear = lp.next[n as usize];
            stop = ear;
            idle = 0;
            continue;
        }
        ear = lp.next[ear as usize];
        idle += 1;
        if ear == stop || idle > remaining {
            // No ear in a full lap. The only legal leftover is a zero-width
            // spike (out and back along the same edge); remove one.
            let mut fixed = false;
            let mut t = ear;
            for _ in 0..remaining {
                let (p, n) = (lp.prev[t as usize], lp.next[t as usize]);
                if same(lp.p(p), lp.p(n)) {
                    // drop t and n
                    let nn = lp.next[n as usize];
                    removed[t as usize] = true;
                    removed[n as usize] = true;
                    lp.next[p as usize] = nn;
                    lp.prev[nn as usize] = p;
                    remaining -= 2;
                    if remaining >= 3 {
                        for x in [p, nn] {
                            let (xp, xn) = (lp.prev[x as usize], lp.next[x as usize]);
                            // Only ever clear the flag: the grid holds the
                            // nodes that were reflex at the start.
                            if reflex[x as usize] && orient2d(lp.p(xp), lp.p(x), lp.p(xn)) > 0.0 {
                                reflex[x as usize] = false;
                            }
                        }
                    }
                    ear = p;
                    stop = p;
                    idle = 0;
                    fixed = true;
                    break;
                }
                t = n;
            }
            if !fixed {
                return Err(err_internal("no ear found"));
            }
            if remaining < 3 {
                break;
            }
        }
    }
    if remaining == 3 {
        let (p, n) = (lp.prev[ear as usize], lp.next[ear as usize]);
        let o = orient2d(lp.p(p), lp.p(ear), lp.p(n));
        if o > 0.0 {
            out.push([lp.orig[p as usize], lp.orig[ear as usize], lp.orig[n as usize]]);
        } else if o < 0.0 {
            return Err(err_internal("leftover triangle is inverted"));
        }
    }
    if out.len() - out_start != expect {
        return Err(err_internal("triangle count does not match the outline"));
    }
    Ok(())
}

/// Triangulates the filled area of a shape.
///
/// Returned indices address the flattened point list of the shape: the
/// points of contour 0, then contour 1, and so on. Triangles are
/// counter-clockwise.
pub fn triangulate(shape: &Shape2D) -> Result<Vec<[u32; 3]>> {
    let contours = shape.contours();
    let mut bases = Vec::with_capacity(contours.len());
    let mut total = 0u32;
    for c in contours {
        bases.push(total);
        total += c.len() as u32;
    }
    let mut out: Vec<[u32; 3]> = Vec::with_capacity(total as usize + 2 * contours.len());
    if contours.len() == 1 {
        triangulate_group(&[&contours[0]], &bases, &mut out)?;
        return Ok(out);
    }
    let (depth, parent) = nesting(contours);
    let mut children: Vec<Vec<usize>> = vec![Vec::new(); contours.len()];
    for (i, p) in parent.iter().enumerate() {
        if depth[i] % 2 == 1 {
            match p {
                Some(p) => children[*p].push(i),
                None => return Err(err_internal("a hole has no outer boundary")),
            }
        }
    }
    for i in 0..contours.len() {
        if depth[i] % 2 == 1 {
            continue;
        }
        let mut rings: Vec<&[P2]> = Vec::with_capacity(1 + children[i].len());
        let mut b = Vec::with_capacity(1 + children[i].len());
        rings.push(&contours[i]);
        b.push(bases[i]);
        for &h in &children[i] {
            rings.push(&contours[h]);
            b.push(bases[h]);
        }
        triangulate_group(&rings, &b, &mut out)?;
    }
    Ok(out)
}
