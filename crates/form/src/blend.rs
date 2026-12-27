//! The rounding between solids, as if a ball had rolled along every inner corner between two of
//! them: all the room near two solids that no ball of radius r reaches without cutting one.
//!
//! The result is a solid of its own that lies a hair inside the solids wherever it is not
//! filling a corner, so a union with them keeps their faces exactly as they were.

use crate::{add, dot, len, mul, sub, V3};
use reopenscad_analysis::{Location, MeshIndex};
use reopenscad_geom::Mesh;
use std::collections::HashMap;

/// Cells along the edge of a block.
const B: i32 = 8;

struct Field {
    solids: Vec<MeshIndex>,
    r: f64,
    /// How far the filling stays under the faces it does not leave.
    under: f64,
    h: f64,
    origin: V3,
    /// Flat sides that two or more of the solids share, with everything behind them: n·x <= d.
    /// The ball does not roll round the end of the solids there: they count as going on
    /// through such a side, as its mirror image, so the rounding arrives at it squarely.
    walls: Vec<(V3, f64)>,
    /// The body each solid is part of: the halves of one body are one solid here.
    of: Vec<usize>,
}

impl Field {
    /// The point behind all walls that `p` is a mirror image of, and the walls it was mirrored in.
    fn folded(&self, mut p: V3) -> (V3, [u8; 8], usize) {
        let mut path = [0u8; 8];
        let mut n = 0;
        'again: while n < 8 {
            for (k, (w, d)) in self.walls.iter().enumerate() {
                let over = dot(*w, p) - d;
                if over > 0.0 {
                    p = sub(p, mul(*w, 2.0 * over));
                    path[n] = k as u8;
                    n += 1;
                    continue 'again;
                }
            }
            break;
        }
        (p, path, n)
    }

    /// Distance to a solid, negative inside, and the direction straight away from it.
    /// `None` when it is further than `reach`.
    fn distance(&self, i: usize, p: V3, reach: f64) -> Option<(f64, V3)> {
        if self.walls.is_empty() {
            return self.plain(i, p, reach);
        }
        let (q, path, n) = self.folded(p);
        let (d, mut out) = self.plain(i, q, reach)?;
        for k in path[..n].iter().rev() {
            let w = self.walls[*k as usize].0;
            out = sub(out, mul(w, 2.0 * dot(w, out)));
        }
        Some((d, out))
    }

    fn plain(&self, i: usize, p: V3, reach: f64) -> Option<(f64, V3)> {
        let s = &self.solids[i];
        let Some(q) = s.nearest_within(p, reach) else {
            return (s.locate(p) == Location::Inside).then_some((-reach, [0.0; 3]));
        };
        let away = sub(p, q.point);
        let normal = s.normal(q.tri);
        // over the middle of a face its normal tells the side
        let [a, b, c] = s.tri(q.tri);
        let l = len(away);
        let edge = [(a, b), (b, c), (c, a)].iter().any(|(a, b)| {
            let e = sub(*b, *a);
            let w = sub(q.point, *a);
            len(sub(w, mul(e, dot(w, e) / dot(e, e)))) < 1e-7
        });
        // a sliver has no normal to trust: over its middle the way to it would not be along that
        let inside = if l < 1e-9 { false } else if !edge && dot(away, normal).abs() > 0.99 * l { dot(away, normal) < 0.0 } else { s.locate(p) == Location::Inside };
        let out = if l < 1e-9 { normal } else { mul(away, if inside { -1.0 } else { 1.0 } / l) };
        Some((if inside { -l } else { l }, out))
    }

    /// The least and second least distance to a solid, both cut at `reach`.
    fn two(&self, p: V3, reach: f64) -> (f64, f64) {
        let mut best = (reach, reach);
        let mut body = usize::MAX;
        for i in 0..self.solids.len() {
            let Some((d, _)) = self.distance(i, p, reach) else { continue };
            if self.of[i] == body {
                // another part of the nearest body
                best.0 = best.0.min(d);
            } else if d < best.0 {
                best = (d, best.0);
                body = self.of[i];
            } else if d < best.1 {
                best.1 = d;
            }
        }
        best
    }

    /// Depth in the solids with their filling, negative inside. `centres` is the surface at r from the solids: where the
    /// middles of the balls are that touch them. Exact only near `level`: that is what is drawn.
    fn at(&self, p: V3, centres: &MeshIndex, level: f64) -> f64 {
        let least = self.two(p, 2.0 * self.r).0;
        if least >= self.r {
            return self.r;
        }
        let to_ball = match centres.nearest_within(p, 1.6 * self.r) {
            None => 1.6 * self.r,
            Some(q) if q.distance < 0.5 * self.r || (self.r - q.distance - level).abs() > 3.0 * self.h || least < level - self.h => q.distance,
            Some(q) => self.refined(p, sub(q.point, p)),
        };
        (self.r - to_ball).min(least)
    }

    /// The distance to the nearest ball middle, from one that is off by a part of a cell: each
    /// solid is taken as the plane at the point of it nearest to the middle, and again.
    fn refined(&self, p: V3, start: V3) -> f64 {
        let mut v = start;
        for _ in 0..12 {
            let mut planes: Vec<(f64, V3)> = (0..self.solids.len())
                .filter_map(|i| self.distance(i, add(p, v), 1.5 * self.r))
                .map(|(d, n)| (self.r - d + dot(n, v), n))
                .collect();
            planes.sort_by(|a, b| b.0.total_cmp(&a.0));
            planes.truncate(6);
            let Some(next) = clear(&planes) else { break };
            let step = len(sub(next, v));
            v = next;
            if len(sub(v, start)) > 1.5 * self.h {
                break;
            }
            if step < 1e-4 * self.r {
                return len(v);
            }
        }
        // it slips off to another place, or does not settle: the cell's own answer will do
        len(start)
    }

    fn point(&self, q: [i32; 3]) -> V3 {
        [0, 1, 2].map(|k| self.origin[k] + self.h * q[k] as f64)
    }
}

/// The shortest v with n·v >= u for every (u, n); `None` when there is none.
fn clear(c: &[(f64, V3)]) -> Option<V3> {
    let ok = |v: V3| c.iter().all(|(u, n)| dot(*n, v) >= u - 1e-9 * (1.0 + u.abs()));
    let mut best: Option<V3> = None;
    let mut take = |v: V3| {
        if best.map_or(true, |b| dot(v, v) < dot(b, b)) && ok(v) {
            best = Some(v);
        }
    };
    take([0.0; 3]);
    for (i, (u, n)) in c.iter().enumerate() {
        take(mul(*n, *u));
        for (j, (w, m)) in c.iter().enumerate().skip(i + 1) {
            let g = dot(*n, *m);
            let det = 1.0 - g * g;
            if det > 1e-9 {
                take(add(mul(*n, (u - g * w) / det), mul(*m, (w - g * u) / det)));
            }
            for (x, k) in c.iter().skip(j + 1) {
                let q = crate::cross(*m, *k);
                let det = dot(*n, q);
                if det.abs() > 1e-6 {
                    let v = add(add(mul(q, *u), mul(crate::cross(*k, *n), *w)), mul(crate::cross(*n, *m), *x));
                    take(mul(v, 1.0 / det));
                }
            }
        }
    }
    best
}

/// The filling between `solids` for a ball of radius `r`; empty when no two come near.
/// `fe` is the largest error of the rounded faces.
pub fn fillet(solids: &[&Mesh], r: f64, fe: f64, threads: usize, src: u32) -> Result<Mesh, String> {
    let solids: Vec<&Mesh> = solids.iter().copied().filter(|m| !m.is_empty()).collect();
    let size = solids.iter().flat_map(|m| m.verts.iter().flatten()).fold(1.0f64, |s, x| s.max(x.abs()));
    let tol = 1e-9 * size;
    let all: Vec<Vec<(V3, f64, f64, V3)>> = solids.iter().map(|m| sides(m, tol)).collect();
    let of = bodies(&all, tol);
    let walls = walls(&solids, &all, &of, tol, r);
    if !walls.is_empty() {
        // cut off at the shared sides; should that ever fail, the ball rolls round the ends as it used to
        if let Some(m) = filling(&solids, &of, &walls, r, fe, threads, src).ok().and_then(|m| cut_at(m, &walls)) {
            return Ok(m);
        }
    }
    filling(&solids, &of, &[], r, fe, threads, src)
}

/// The flat sides of a solid: direction out of it, place along that, area and middle.
fn sides(m: &Mesh, tol: f64) -> Vec<(V3, f64, f64, V3)> {
    let mut sides: HashMap<[i64; 4], (V3, f64, f64, V3)> = HashMap::new();
    for t in &m.tris {
        let [a, b, c] = t.map(|k| m.verts[k as usize]);
        let n = crate::cross(sub(b, a), sub(c, a));
        let Some(u) = crate::unit(n) else { continue };
        // on a coordinate plane the numbers are exact
        let u = match (0..3).find(|k| u[*k].abs() > 1.0 - 1e-12) {
            Some(k) => std::array::from_fn(|j| if j == k { u[k].signum() } else { 0.0 }),
            None => u,
        };
        let d = dot(u, a);
        let key = [(u[0] * 1e7).round() as i64, (u[1] * 1e7).round() as i64, (u[2] * 1e7).round() as i64, (d / (1e3 * tol)).round() as i64];
        let e = sides.entry(key).or_insert((u, d, 0.0, [0.0; 3]));
        let area = len(n) / 2.0;
        e.2 += area;
        e.3 = add(e.3, mul(add(add(a, b), c), area / 3.0));
    }
    let mut out: Vec<(V3, f64, f64, V3)> = sides.into_values().map(|(u, d, area, mid)| (u, d, area, mul(mid, 1.0 / area.max(1e-300)))).collect();
    out.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap().then(a.1.total_cmp(&b.1)));
    out
}

/// Which solids are one body cut in two: they lie on each other with the whole of a flat side
/// of each, like the two halves of a plate that have different rims. There is nothing to round
/// between such, and next to each other they are one member. A number for each solid.
fn bodies(all: &[Vec<(V3, f64, f64, V3)>], tol: f64) -> Vec<usize> {
    let mut of: Vec<usize> = (0..all.len()).collect();
    for i in 0..all.len() {
        for j in 0..i {
            let seam = all[i].iter().any(|a| {
                a.2 > 1e6 * tol * tol
                    && all[j].iter().any(|b| len(add(a.0, b.0)) < 1e-6 && (a.1 + b.1).abs() <= 1e3 * tol && (a.2 - b.2).abs() <= 1e-6 * a.2 && len(sub(a.3, b.3)) <= 1e-6 * a.2.sqrt())
            });
            if seam {
                let (from, to) = (of[i], of[j]);
                of.iter_mut().filter(|x| **x == from).for_each(|x| *x = to);
            }
        }
    }
    of
}

/// The flat sides that two or more of the bodies share and none reaches beyond: each as its
/// direction out of the solids and its place along that.
fn walls(solids: &[&Mesh], all: &[Vec<(V3, f64, f64, V3)>], of: &[usize], tol: f64, r: f64) -> Vec<(V3, f64)> {
    // every flat side that is a face of some size, with the bodies that have it
    let mut found: Vec<(V3, f64, Vec<usize>)> = Vec::new();
    for (i, sides) in all.iter().enumerate() {
        for (u, d, area, _) in sides {
            if *area < 0.25 * r * r {
                continue;
            }
            match found.iter_mut().find(|f| len(sub(f.0, *u)) < 1e-6 && (f.1 - d).abs() <= 1e3 * tol) {
                Some(f) => f.2.push(of[i]),
                None => found.push((*u, *d, vec![of[i]])),
            }
        }
    }
    found
        .into_iter()
        .filter(|(u, d, by)| by.iter().any(|b| *b != by[0]) && solids.iter().all(|m| m.verts.iter().all(|v| dot(*u, *v) <= d + 1e3 * tol)))
        .map(|(u, d, _)| (u, d))
        .take(8)
        .collect()
}

/// What of `m` lies behind every wall, with its cut faces exactly on them. `None` when the cut fails.
fn cut_at(mut m: Mesh, walls: &[(V3, f64)]) -> Option<Mesh> {
    for (w, d) in walls {
        let Some((lo, hi)) = m.bounds() else { return Some(m) };
        if (0..8).all(|c| dot(*w, [[lo[0], hi[0]][c & 1], [lo[1], hi[1]][c >> 1 & 1], [lo[2], hi[2]][c >> 2]]) <= *d) {
            continue;
        }
        // a block behind the wall, much larger than the mesh
        let big = 4.0 * len(sub(hi, lo)) + 1.0;
        let mid = mul(add(lo, hi), 0.5);
        let on = sub(mid, mul(*w, dot(*w, mid) - d));
        let x = crate::square_to(*w);
        let y = crate::cross(*w, x);
        let axis = (0..3).find(|k| w[*k].abs() == 1.0);
        let corner = |c: usize| {
            let (sx, sy) = ([-big, big][c & 1], [-big, big][c >> 1 & 1]);
            let mut p = add(add(on, mul(x, sx)), mul(y, sy));
            if c >> 2 == 0 {
                p = sub(p, mul(*w, big));
            } else if let Some(k) = axis {
                p[k] = d * w[k];
            }
            p
        };
        let quads = [[0, 2, 3, 1], [4, 5, 7, 6], [0, 1, 5, 4], [2, 6, 7, 3], [0, 4, 6, 2], [1, 3, 7, 5]];
        let tris: Vec<[u32; 3]> = quads.iter().flat_map(|q| [[q[0], q[1], q[2]], [q[0], q[2], q[3]]]).collect();
        let block = Mesh { verts: (0..8).map(corner).collect(), src: vec![m.src.first().copied().unwrap_or(0); tris.len()], tris };
        // (x, y, w) is right-handed when w = x × y; `square_to` and the cross product make it so
        let block = if block.volume() < 0.0 { Mesh { tris: block.tris.iter().map(|t| [t[0], t[2], t[1]]).collect(), ..block } } else { block };
        m = reopenscad_geom::boolean(&m, &block, reopenscad_geom::Op::Intersection).ok()?;
        let src = m.src.first().copied().unwrap_or(0);
        m.src.iter_mut().for_each(|s| *s = src);
        // what the cut left a hair off the wall lies on it
        for v in &mut m.verts {
            let off = dot(*w, *v) - d;
            if off.abs() < 1e-9 * (1.0 + d.abs()) {
                match axis {
                    Some(k) => v[k] = d * w[k],
                    None => *v = sub(*v, mul(*w, off)),
                }
            }
        }
    }
    Some(m)
}

fn filling(solids: &[&Mesh], of: &[usize], walls: &[(V3, f64)], r: f64, fe: f64, threads: usize, src: u32) -> Result<Mesh, String> {
    let none = Mesh { verts: Vec::new(), tris: Vec::new(), src: Vec::new() };
    let solids: Vec<MeshIndex> = solids.iter().map(|m| MeshIndex::new(m)).collect();
    if of.iter().all(|b| *b == of[0]) {
        return Ok(none);
    }
    let h = (8.0 * r * fe).sqrt().clamp(r / 12.0, r / 4.0);
    let mut lo = [f64::INFINITY; 3];
    let mut hi = [f64::NEG_INFINITY; 3];
    for s in &solids {
        let (a, b) = s.bounds().unwrap();
        for k in 0..3 {
            lo[k] = lo[k].min(a[k]);
            hi[k] = hi[k].max(b[k]);
        }
    }
    // an odd shift: faces on round numbers then never run along the grid
    let origin = [0, 1, 2].map(|k| lo[k] - 2.0 * r - h * [0.3719, 0.4283, 0.3301][k]);
    let f = Field { solids, r, under: 1.5 * fe.min(r / 20.0), h, origin, walls: walls.to_vec(), of: of.to_vec() };

    let n = [0, 1, 2].map(|k| ((hi[k] + 2.0 * r - origin[k]) / (h * B as f64)).ceil() as i32 + 1);
    // where the middles of touching balls are, as far as the filling needs them
    let near = blocks(&f, n, threads, |a, b, rho| b < 3.7 * r + rho && (a - r).abs() < rho)?;
    let level = sampled(&f, &near, threads, |p| f.two(p, 2.0 * r).0 - r);
    let centres = MeshIndex::new(&surface(&f, &near, &level, src));
    // Two bars that part leave a web between them that thins out to a feather edge. What a
    // small ball does not fit in is left out, and the edge is then as round as that ball.
    let t = (r / 4.0).max(1.5 * h);
    let near = blocks(&f, n, threads, |a, b, rho| b < 2.6 * r + rho && a < r + rho && a > -2.1 * t - rho)?;
    let level = sampled(&f, &near, threads, |p| f.at(p, &centres, -t) + t);
    let core = MeshIndex::new(&surface(&f, &near, &level, src));
    let level = sampled(&f, &near, threads, |p| {
        let (least, second) = f.two(p, 3.0 * r);
        let depth = match core.nearest_within(p, 3.0 * t) {
            _ if least < -t => least,
            None => 2.0 * t,
            Some(q) if dot(sub(p, q.point), core.normal(q.tri)) < 0.0 && f.at(p, &centres, -t) < -t => -t - q.distance,
            Some(q) => q.distance - t,
        };
        // deep inside a solid there is nothing to fill, and no block looks there
        // the mirror images behind a wall go on for ever: a little way is all the cut there needs
        let beyond = f.walls.iter().map(|(w, d)| dot(*w, p) - d).fold(f64::NEG_INFINITY, f64::max);
        let level = (depth + f.under).max(second - 2.0 * r).max(-least - 2.0 * t).max(beyond - 3.0 * h);
        // (inside the solids it makes no difference, and most of the points are there)
        if level >= 0.0 || f.walls.is_empty() || least < -2.0 * h {
            return level;
        }
        // A rim that is cut at an angle or rounded makes a groove with its image in a wall, and
        // a ball lies in that as between two solids. It is one solid: only a ball that also
        // touches another fills, so the rounding of a joint runs out on the rim and ends there.
        match centres.nearest_within(p, 1.6 * r) {
            Some(q) => level.max(f.two(q.point, 2.0 * r).1 - r - 1.5 * h),
            None => level,
        }
    });
    let mut m = surface(&f, &near, &level, src);
    let free = shared(&m.verts, threads, |p| (f.two(*p, h).0 / (0.3 * h)).clamp(0.0, 1.0));
    smooth(&mut m, &free, 12);
    Ok(m)
}

/// Evens out what the grid left on the open faces, without shrinking them: a step towards the
/// neighbours, then a slightly longer one back (Taubin). `free` is how far each point may go.
fn smooth(m: &mut Mesh, free: &[f64], rounds: usize) {
    let mut count = vec![0.0f64; m.verts.len()];
    m.tris.iter().flatten().for_each(|i| count[*i as usize] += 2.0);
    for step in (0..2 * rounds).map(|k| if k % 2 == 0 { 0.5 } else { -0.53 }) {
        let mut sum = vec![[0.0; 3]; m.verts.len()];
        for t in &m.tris {
            for k in 0..3 {
                let i = t[k] as usize;
                for j in [t[(k + 1) % 3], t[(k + 2) % 3]] {
                    sum[i] = add(sum[i], m.verts[j as usize]);
                }
            }
        }
        for (i, p) in m.verts.iter_mut().enumerate().filter(|(i, _)| free[*i] > 0.0) {
            let to = sub(mul(sum[i], 1.0 / count[i]), *p);
            *p = add(*p, mul(to, step * free[i]));
        }
    }
}

/// The blocks that may hold a piece of a surface, found by halving. `may` gets the least and the
/// second least distance to a solid in the middle of a block, and how far its corners are.
fn blocks(f: &Field, n: [i32; 3], threads: usize, may: impl Fn(f64, f64, f64) -> bool + Sync) -> Result<Vec<[i32; 3]>, String> {
    let mut size = (*n.iter().max().unwrap() as u32).next_power_of_two() as i32;
    let mut blocks: Vec<[i32; 3]> = vec![[0; 3]];
    loop {
        let half = f.h * (B * size) as f64 / 2.0;
        let rho = half * 3f64.sqrt() * 1.0001;
        let keep = shared(&blocks, threads, |b: &[i32; 3]| {
            // past the solids there is nothing, but for their images in the walls, on and on
            if (0..3).any(|k| b[k] >= n[k]) {
                return false;
            }
            let c = [0, 1, 2].map(|k| f.origin[k] + f.h * (B * b[k]) as f64 + half);
            let (a, b) = f.two(c, 4.0 * f.r + 2.0 * rho);
            may(a, b, rho)
        });
        let kept = blocks.iter().zip(keep).filter(|(_, k)| *k).map(|(b, _)| *b);
        if size == 1 {
            return Ok(kept.collect());
        }
        size /= 2;
        blocks = kept.flat_map(|b| (0..8).map(move |d| [b[0] + size * (d & 1), b[1] + size * (d >> 1 & 1), b[2] + size * (d >> 2)])).collect();
        if blocks.len() > 400_000 {
            return Err(format!("the rounding of radius {} is too fine for solids of this size; use a larger r or a coarser $fe", f.r));
        }
    }
}

/// The field at the nodes of every block.
fn sampled(f: &Field, blocks: &[[i32; 3]], threads: usize, at: impl Fn(V3) -> f64 + Sync) -> Vec<Vec<f32>> {
    let side = (B + 1) as usize;
    shared(blocks, threads, |b| {
        let mut v = Vec::with_capacity(side * side * side);
        for k in 0..=B {
            for j in 0..=B {
                for i in 0..=B {
                    let x = at(f.point([b[0] * B + i, b[1] * B + j, b[2] * B + k])) as f32;
                    v.push(if x.abs() < 1e-4 * f.h as f32 { 1e-4 * f.h as f32 } else { x });
                }
            }
        }
        v
    })
}

/// The mesh without the closed voids that the rounding `src` left and that hold no ball of
/// radius `r`: crumbs between two faces that almost touch. `None` when there are none.
pub fn without_voids(m: &Mesh, r: f64, src: u32) -> Option<Mesh> {
    let mut parent: Vec<u32> = (0..m.verts.len() as u32).collect();
    fn find(p: &mut [u32], mut x: u32) -> u32 {
        while p[x as usize] != x {
            p[x as usize] = p[p[x as usize] as usize];
            x = p[x as usize];
        }
        x
    }
    for t in &m.tris {
        for k in 1..3 {
            let (a, b) = (find(&mut parent, t[0]), find(&mut parent, t[k]));
            parent[a as usize] = b;
        }
    }
    let mut size: HashMap<u32, (f64, bool)> = HashMap::new();
    for (t, s) in m.tris.iter().zip(&m.src) {
        let e = size.entry(find(&mut parent, t[0])).or_insert((0.0, false));
        let [a, b, c] = t.map(|i| m.verts[i as usize]);
        e.0 += dot(a, crate::cross(b, c)) / 6.0;
        e.1 |= *s == src;
    }
    let ball = 4.0 / 3.0 * std::f64::consts::PI * r.powi(3);
    size.retain(|_, (v, ours)| *ours && *v <= 0.0 && *v > -ball);
    if size.is_empty() {
        return None;
    }
    let mut out = Mesh { verts: Vec::new(), tris: Vec::new(), src: Vec::new() };
    let mut new: Vec<u32> = vec![u32::MAX; m.verts.len()];
    for (t, s) in m.tris.iter().zip(&m.src) {
        if size.contains_key(&find(&mut parent, t[0])) {
            continue;
        }
        out.tris.push(t.map(|i| {
            if new[i as usize] == u32::MAX {
                new[i as usize] = out.verts.len() as u32;
                out.verts.push(m.verts[i as usize]);
            }
            new[i as usize]
        }));
        out.src.push(*s);
    }
    Some(out)
}

fn shared<T: Sync, R: Send>(items: &[T], threads: usize, f: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let next = std::sync::atomic::AtomicUsize::new(0);
    let done = std::sync::Mutex::new(Vec::with_capacity(items.len()));
    std::thread::scope(|s| {
        for _ in 0..threads.clamp(1, items.len().max(1)) {
            s.spawn(|| loop {
                let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                let Some(x) = items.get(i) else { break };
                let r = f(x);
                done.lock().unwrap().push((i, r));
            });
        }
    });
    let mut all = done.into_inner().unwrap();
    all.sort_by_key(|x| x.0);
    all.into_iter().map(|x| x.1).collect()
}

/// The closed surface where the field is 0, by marching tetrahedra.
fn surface(f: &Field, blocks: &[[i32; 3]], values: &[Vec<f32>], src: u32) -> Mesh {
    const PATHS: [[usize; 3]; 6] = [[0, 1, 2], [0, 2, 1], [1, 0, 2], [1, 2, 0], [2, 0, 1], [2, 1, 0]];
    let side = (B + 1) as usize;
    let mut verts: Vec<V3> = Vec::new();
    let mut tris: Vec<[u32; 3]> = Vec::new();
    let mut on_edge: HashMap<([i32; 3], [i32; 3]), u32> = HashMap::new();
    for (b, v) in blocks.iter().zip(values) {
        if v.iter().all(|x| *x > 0.0) || v.iter().all(|x| *x < 0.0) {
            continue;
        }
        for c in 0..(B * B * B) {
            let q = [c % B, c / B % B, c / (B * B)];
            let node = |d: usize| {
                let p = [q[0] + (d & 1) as i32, q[1] + (d >> 1 & 1) as i32, q[2] + (d >> 2) as i32];
                (v[p[0] as usize + side * (p[1] as usize + side * p[2] as usize)] as f64, [b[0] * B + p[0], b[1] * B + p[1], b[2] * B + p[2]])
            };
            let all: [(f64, [i32; 3]); 8] = std::array::from_fn(node);
            if all.iter().all(|x| x.0 > 0.0) || all.iter().all(|x| x.0 < 0.0) {
                continue;
            }
            for path in PATHS {
                let t = [all[0], all[1 << path[0]], all[1 << path[0] | 1 << path[1]], all[7]];
                let (inner, outer): (Vec<_>, Vec<_>) = t.iter().partition(|x| x.0 < 0.0);
                if inner.is_empty() || outer.is_empty() {
                    continue;
                }
                let mut vert = |a: &(f64, [i32; 3]), b: &(f64, [i32; 3])| -> u32 {
                    let (a, b) = if a.1 < b.1 { (a, b) } else { (b, a) };
                    *on_edge.entry((a.1, b.1)).or_insert_with(|| {
                        let w = (a.0 / (a.0 - b.0)).clamp(0.01, 0.99);
                        let (p, q) = (f.point(a.1), f.point(b.1));
                        verts.push(add(p, mul(sub(q, p), w)));
                        verts.len() as u32 - 1
                    })
                };
                let faces: Vec<[u32; 3]> = match (inner.len(), outer.len()) {
                    (1, 3) => vec![[vert(&inner[0], &outer[0]), vert(&inner[0], &outer[1]), vert(&inner[0], &outer[2])]],
                    (3, 1) => vec![[vert(&outer[0], &inner[0]), vert(&outer[0], &inner[1]), vert(&outer[0], &inner[2])]],
                    _ => {
                        let k = [vert(&inner[0], &outer[0]), vert(&inner[0], &outer[1]), vert(&inner[1], &outer[1]), vert(&inner[1], &outer[0])];
                        vec![[k[0], k[1], k[2]], [k[0], k[2], k[3]]]
                    }
                };
                let mean = |set: &[(f64, [i32; 3])]| mul(set.iter().fold([0.0; 3], |m, x| add(m, f.point(x.1))), 1.0 / set.len() as f64);
                let out = sub(mean(&outer), mean(&inner));
                for t in faces {
                    let [a, b, c] = t.map(|i| verts[i as usize]);
                    let up = dot(crate::cross(sub(b, a), sub(c, a)), out) >= 0.0;
                    tris.push(if up { t } else { [t[0], t[2], t[1]] });
                }
            }
        }
    }
    Mesh { src: vec![src; tris.len()], verts, tris }
}


#[cfg(test)]
mod tests {
    use super::*;
    use reopenscad_geom::{boolean, Op};

    fn block(lo: V3, hi: V3) -> Mesh {
        let v = |i: usize| [[lo[0], hi[0]][i & 1], [lo[1], hi[1]][i >> 1 & 1], [lo[2], hi[2]][i >> 2]];
        let quads = [[0, 2, 3, 1], [4, 5, 7, 6], [0, 1, 5, 4], [2, 6, 7, 3], [0, 4, 6, 2], [1, 3, 7, 5]];
        let tris: Vec<[u32; 3]> = quads.iter().flat_map(|q| [[q[0], q[1], q[2]], [q[0], q[2], q[3]]]).collect();
        Mesh { verts: (0..8).map(v).collect(), src: vec![0; tris.len()], tris }
    }

    #[test]
    fn the_corner_of_two_plates_gets_its_radius() {
        // the plates share their two ends and stand square on them: the rounding runs through
        // to both, flat on them, and does not sink away as it would if the ball rolled round the ends
        for w in [20.0, 40.0] {
            let (a, b) = (block([0.0; 3], [40.0, w, 4.0]), block([0.0; 3], [4.0, w, 30.0]));
            let f = fillet(&[&a, &b], 4.0, 0.02, 2, 0).unwrap();
            f.validate().unwrap();
            assert!(f.verts.iter().all(|v| v[1] >= 0.0 && v[1] <= w && v[0] >= 0.0 && v[2] >= 0.0), "past a shared side");
            assert!(f.verts.iter().any(|v| v[1] == 0.0) && f.verts.iter().any(|v| v[1] == w), "not on the shared sides");
            let both = boolean(&a, &b, Op::Union).unwrap();
            for v in &boolean(&f, &both, Op::Difference).unwrap().verts {
                assert!(v[0] < 8.2 && v[2] < 8.2, "{v:?}");
            }
            let added = boolean(&both, &f, Op::Union).unwrap().volume() - both.volume();
            // a square corner less a quarter of a disc, all the way
            let want = (1.0 - std::f64::consts::FRAC_PI_4) * 16.0 * w;
            assert!(added > 0.93 * want && added < 1.01 * want, "{added} {want}");
        }
    }

    #[test]
    fn where_a_solid_ends_alone_the_ball_rolls_round_its_end() {
        // the upright plate is narrower: no side is shared, and the rounding goes on round its ends
        let (a, b) = (block([0.0, -5.0, 0.0], [40.0, 25.0, 4.0]), block([0.0, 0.0, 0.0], [4.0, 20.0, 30.0]));
        let f = fillet(&[&a, &b], 4.0, 0.02, 2, 0).unwrap();
        f.validate().unwrap();
        let both = boolean(&a, &b, Op::Union).unwrap();
        let added = boolean(&both, &f, Op::Union).unwrap().volume() - both.volume();
        let want = (1.0 - std::f64::consts::FRAC_PI_4) * 16.0 * 20.0;
        // along both faces of the upright, and round its two ends
        assert!(added > 1.2 * want && added < 2.0 * want, "{added} {want}");
        assert!(f.verts.iter().any(|v| v[1] < -1.0) && f.verts.iter().any(|v| v[1] > 21.0));
    }

    #[test]
    fn the_rounding_ends_on_a_rim_that_is_cut_and_does_not_fill_it() {
        // a plate whose rim on the shared side is cut 1 at 45 degrees, and an upright one that
        // stands square on that side: found by an agent as a slab with a peg, which hung over the bed
        use reopenscad_shapes::{linear_extrude, square, LinearExtrudeParams, SquareParams, Tess};
        let flat = square(&SquareParams::new([40.0, 4.0]), &Tess::default()).unwrap();
        let cut = linear_extrude(&flat, &LinearExtrudeParams::new(20.0).chamfer(1.0, 0.0), &Tess::default(), 0).unwrap();
        // drawn in x, z and standing along y, from the shared side y = 0
        let a = Mesh { verts: cut.verts.iter().map(|v| [v[0], v[2], v[1]]).collect(), tris: cut.tris.iter().map(|t| [t[0], t[2], t[1]]).collect(), ..cut };
        a.validate().unwrap();
        let b = block([0.0; 3], [4.0, 20.0, 30.0]);
        let f = fillet(&[&a, &b], 4.0, 0.02, 2, 0).unwrap();
        f.validate().unwrap();
        // it arrives at the shared side and is flat there
        assert!(f.verts.iter().all(|v| v[1] >= 0.0) && f.verts.iter().any(|v| v[1] == 0.0));
        let both = boolean(&a, &b, Op::Union).unwrap();
        let added = boolean(&f, &both, Op::Difference).unwrap();
        // and away from the upright the cut rim is as it was drawn
        assert!(added.verts.iter().all(|v| v[0] < 14.0), "the rim is filled out to {:?}", added.verts.iter().map(|v| v[0]).fold(0.0, f64::max));
        let want = (1.0 - std::f64::consts::FRAC_PI_4) * 16.0 * 20.0;
        assert!(added.volume() > 0.9 * want && added.volume() < 1.1 * want, "{} {want}", added.volume());
    }

    #[test]
    fn two_halves_of_one_plate_are_one_body() {
        // a plate drawn as two halves that lie on each other, as for two different rims
        let (lower, upper) = (block([0.0; 3], [40.0, 20.0, 4.0]), block([0.0, 0.0, 4.0], [40.0, 20.0, 8.0]));
        assert!(fillet(&[&lower, &upper], 3.0, 0.02, 2, 0).unwrap().is_empty());
        let tol = 1e-9 * 40.0;
        let all: Vec<_> = [&lower, &upper, &block([10.0, 0.0, 8.0], [14.0, 20.0, 30.0])].iter().map(|m| sides(m, tol)).collect();
        let of = bodies(&all, tol);
        // the bar that stands on them is another body: it covers only a part of their top
        assert!(of[0] == of[1] && of[2] != of[0], "{of:?}");
    }

    #[test]
    fn a_small_ball_between_thick_solids_leaves_a_closed_filling() {
        // the place 2 r away from the second is deep inside the first
        let (a, b) = (block([0.0; 3], [40.0, 30.0, 24.0]), block([12.0, 0.0, 18.0], [28.0, 30.0, 38.0]));
        let m = fillet(&[&a, &b], 1.0, 0.02, 2, 7).unwrap();
        assert!(!m.is_empty());
        m.validate().unwrap();
    }

    #[test]
    fn solids_far_apart_and_in_line_stay_as_they_are() {
        let a = block([0.0; 3], [10.0, 10.0, 10.0]);
        assert!(fillet(&[&a, &block([40.0, 0.0, 0.0], [50.0, 10.0, 10.0])], 3.0, 0.02, 1, 0).unwrap().is_empty());
        let b = block([6.0, 0.0, 0.0], [20.0, 10.0, 10.0]);
        let f = fillet(&[&a, &b], 3.0, 0.02, 1, 0).unwrap();
        let both = boolean(&a, &b, Op::Union).unwrap();
        let more = boolean(&both, &f, Op::Union).unwrap().volume() - both.volume();
        assert!(more.abs() < 0.5, "{more}");
    }
}
