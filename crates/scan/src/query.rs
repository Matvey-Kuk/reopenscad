//! Raw queries on a scan or on any indexed mesh: sections, surface points, rays, height grids.
//! Every query takes an optional [`Region`] (the language's `in=` box).

use crate::linalg::*;
use reopenscad_analysis::{MeshIndex, RayHit};

/// An axis-aligned box that limits a query. A 2D box is unbounded in z.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Region {
    pub lo: V3,
    pub hi: V3,
}

impl Region {
    pub fn new(a: V3, b: V3) -> Region {
        Region { lo: [a[0].min(b[0]), a[1].min(b[1]), a[2].min(b[2])], hi: [a[0].max(b[0]), a[1].max(b[1]), a[2].max(b[2])] }
    }

    /// `[[x0, y0], [x1, y1]]`: any z.
    pub fn xy(a: V2, b: V2) -> Region {
        Region { lo: [a[0].min(b[0]), a[1].min(b[1]), f64::NEG_INFINITY], hi: [a[0].max(b[0]), a[1].max(b[1]), f64::INFINITY] }
    }

    #[inline]
    pub fn contains(&self, p: V3) -> bool {
        (0..3).all(|k| p[k] >= self.lo[k] && p[k] <= self.hi[k])
    }

    #[inline]
    fn overlaps(&self, lo: &V3, hi: &V3) -> bool {
        (0..3).all(|k| lo[k] <= self.hi[k] && self.lo[k] <= hi[k])
    }

    /// The part of segment `pq` inside the box, as parameters `(t0, t1)` along it.
    fn clip(&self, p: V3, q: V3) -> Option<(f64, f64)> {
        let (mut t0, mut t1) = (0.0f64, 1.0f64);
        for k in 0..3 {
            let d = q[k] - p[k];
            if d == 0.0 {
                if p[k] < self.lo[k] || p[k] > self.hi[k] {
                    return None;
                }
                continue;
            }
            let (a, b) = ((self.lo[k] - p[k]) / d, (self.hi[k] - p[k]) / d);
            let (a, b) = if a <= b { (a, b) } else { (b, a) };
            t0 = t0.max(a);
            t1 = t1.min(b);
            if t0 > t1 {
                return None;
            }
        }
        Some((t0, t1))
    }
}

/// One outline of a section.
#[derive(Clone, Debug, PartialEq)]
pub struct Outline {
    /// For a closed outline the last point joins the first (it is not repeated).
    pub points: Vec<V3>,
    pub closed: bool,
    pub length: f64,
}

/// Where a plane cuts a mesh.
#[derive(Clone, Debug, PartialEq)]
pub struct SectionCut {
    pub origin: V3,
    pub normal: V3,
    /// In-plane axes used for 2D coordinates. For a plane of constant z they are world x and
    /// y, so 2D coordinates are the model's own.
    pub u: V3,
    pub v: V3,
    /// Longest first. Closed outlines run counter-clockwise around material seen from the
    /// normal's tip; open ones end at holes in the mesh or at the region's faces.
    pub outlines: Vec<Outline>,
}

impl SectionCut {
    pub fn to_2d(&self, p: V3) -> V2 {
        let e = sub(p, self.origin);
        if self.u == [1.0, 0.0, 0.0] && self.v == [0.0, 1.0, 0.0] {
            return [p[0], p[1]];
        }
        [dot(e, self.u), dot(e, self.v)]
    }

    /// Every outline vertex in plane coordinates.
    pub fn points_2d(&self) -> Vec<V2> {
        self.outlines.iter().flat_map(|o| o.points.iter().map(|&p| self.to_2d(p))).collect()
    }

    /// Outline points resampled every `spacing` along the outlines, in plane coordinates:
    /// even weight per length, which is what fits want.
    pub fn sample_2d(&self, spacing: f64) -> Vec<V2> {
        let mut out = Vec::new();
        for o in &self.outlines {
            let n = o.points.len();
            let segs = if o.closed { n } else { n.saturating_sub(1) };
            let mut carry = 0.5 * spacing;
            for i in 0..segs {
                let (a, b) = (o.points[i], o.points[(i + 1) % n]);
                let l = norm(sub(b, a));
                while carry <= l && l > 0.0 {
                    out.push(self.to_2d(add(a, scale(sub(b, a), carry / l))));
                    carry += spacing;
                }
                carry -= l;
            }
        }
        out
    }

    /// Like [`SectionCut::sample_2d`], with the surface's outward direction at each point (unit,
    /// in plane coordinates): it points from the material into the air.
    pub fn sample_2d_with_normals(&self, spacing: f64) -> (Vec<V2>, Vec<V2>) {
        let (mut pts, mut nrm) = (Vec::new(), Vec::new());
        for o in &self.outlines {
            let n = o.points.len();
            let segs = if o.closed { n } else { n.saturating_sub(1) };
            let mut carry = 0.5 * spacing;
            for i in 0..segs {
                let (a, b) = (o.points[i], o.points[(i + 1) % n]);
                let l = norm(sub(b, a));
                if l > 0.0 {
                    let (a2, b2) = (self.to_2d(a), self.to_2d(b));
                    let d = [(b2[0] - a2[0]) / l, (b2[1] - a2[1]) / l];
                    while carry <= l {
                        pts.push([a2[0] + d[0] * carry, a2[1] + d[1] * carry]);
                        nrm.push([d[1], -d[0]]);
                        carry += spacing;
                    }
                }
                carry -= l;
            }
        }
        (pts, nrm)
    }

    /// Sampled outline points whose surface faces away from the section's centre (`outer`), or
    /// towards it: the outside or the inside wall of a hollow body.
    pub fn sample_2d_facing(&self, spacing: f64, outer: bool) -> Vec<V2> {
        let (pts, nrm) = self.sample_2d_with_normals(spacing);
        if pts.is_empty() {
            return pts;
        }
        let (mut lo, mut hi) = ([f64::INFINITY; 2], [f64::NEG_INFINITY; 2]);
        for p in &pts {
            for k in 0..2 {
                lo[k] = lo[k].min(p[k]);
                hi[k] = hi[k].max(p[k]);
            }
        }
        let c = [0.5 * (lo[0] + hi[0]), 0.5 * (lo[1] + hi[1])];
        pts.iter().zip(&nrm).filter(|(p, n)| ((p[0] - c[0]) * n[0] + (p[1] - c[1]) * n[1] > 0.0) == outer).map(|(p, _)| *p).collect()
    }

    pub fn closed_count(&self) -> usize {
        self.outlines.iter().filter(|o| o.closed).count()
    }

    pub fn total_length(&self) -> f64 {
        self.outlines.iter().map(|o| o.length).sum()
    }
}

/// Section at height `z`: 2D coordinates are world x and y.
pub fn section_z(index: &MeshIndex, z: f64, within: Option<&Region>) -> SectionCut {
    section(index, [0.0, 0.0, z], [0.0, 0.0, 1.0], within)
}

/// Outlines where the plane through `origin` with normal `normal` cuts the mesh.
///
/// Exact on the triangles: every outline vertex lies on a mesh edge. A vertex exactly on the
/// plane counts as above it, so outlines never split there. Holes in the mesh give open
/// outlines; nothing is bridged. With a region, outlines are cut at its faces.
pub fn section(index: &MeshIndex, origin: V3, normal: V3, within: Option<&Region>) -> SectionCut {
    let n = unit(normal);
    let (u, v) = if n == [0.0, 0.0, 1.0] { ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0]) } else { basis(n) };
    let mut cut = SectionCut { origin, normal: n, u, v, outlines: Vec::new() };
    if n == [0.0; 3] || index.is_empty() {
        return cut;
    }
    let verts = index.verts();
    let h = |p: V3| dot(sub(p, origin), n);
    let mut hit: Vec<u32> = Vec::new();
    index.tree().walk(
        |lo, hi| {
            if let Some(r) = within {
                if !r.overlaps(lo, hi) {
                    return false;
                }
            }
            let c = scale(add(*lo, *hi), 0.5);
            let e = scale(sub(*hi, *lo), 0.5);
            let r = e[0] * n[0].abs() + e[1] * n[1].abs() + e[2] * n[2].abs();
            h(c).abs() <= r * (1.0 + 1e-12) + 1e-12
        },
        &mut |i| hit.push(i),
    );
    hit.sort_unstable();
    type Key = (u32, u32);
    let key = |a: u32, b: u32| if a < b { (a, b) } else { (b, a) };
    let mut segs: Vec<(Key, Key)> = Vec::new();
    for &ti in &hit {
        let t = index.tris()[ti as usize];
        let s = [h(verts[t[0] as usize]) >= 0.0, h(verts[t[1] as usize]) >= 0.0, h(verts[t[2] as usize]) >= 0.0];
        if s[0] == s[1] && s[1] == s[2] {
            continue;
        }
        let k = if s[1] == s[2] {
            0
        } else if s[0] == s[2] {
            1
        } else {
            2
        };
        let (a, b, c) = (t[k], t[(k + 1) % 3], t[(k + 2) % 3]);
        segs.push(if s[k] { (key(a, b), key(c, a)) } else { (key(c, a), key(a, b)) });
    }
    if segs.is_empty() {
        return cut;
    }
    let point = |e: Key| -> V3 {
        let (p, q) = (verts[e.0 as usize], verts[e.1 as usize]);
        let (hp, hq) = (h(p), h(q));
        let d = hp - hq;
        let t = if d != 0.0 { (hp / d).clamp(0.0, 1.0) } else { 0.5 };
        add(p, scale(sub(q, p), t))
    };
    segs.sort_unstable();
    let mut ends: Vec<Key> = segs.iter().map(|s| s.1).collect();
    ends.sort_unstable();
    let mut used = vec![false; segs.len()];
    let follow = |s0: usize, used: &mut Vec<bool>| -> (Vec<V3>, bool) {
        let start = segs[s0].0;
        let mut pts = vec![point(start)];
        let mut cur = s0;
        loop {
            used[cur] = true;
            let next = segs[cur].1;
            if next == start {
                return (pts, true);
            }
            pts.push(point(next));
            let from = segs.partition_point(|s| s.0 < next);
            let mut found = None;
            let mut j = from;
            while j < segs.len() && segs[j].0 == next {
                if !used[j] {
                    found = Some(j);
                    break;
                }
                j += 1;
            }
            match found {
                Some(j) => cur = j,
                None => return (pts, false),
            }
        }
    };
    let mut chains: Vec<(Vec<V3>, bool)> = Vec::new();
    // Open chains first, from the segments nothing leads into; what remains is closed loops.
    for s0 in 0..segs.len() {
        if !used[s0] && ends.binary_search(&segs[s0].0).is_err() {
            chains.push(follow(s0, &mut used));
        }
    }
    for s0 in 0..segs.len() {
        if !used[s0] {
            chains.push(follow(s0, &mut used));
        }
    }
    for (pts, closed) in chains {
        match within {
            None => push_outline(&mut cut.outlines, pts, closed),
            Some(r) => {
                let n = pts.len();
                let count = if closed { n } else { n - 1 };
                let mut pieces: Vec<Vec<V3>> = Vec::new();
                let mut cur: Vec<V3> = Vec::new();
                let mut whole = true;
                for i in 0..count {
                    let (p, q) = (pts[i], pts[(i + 1) % n]);
                    match r.clip(p, q) {
                        None => {
                            whole = false;
                            if cur.len() > 1 {
                                pieces.push(std::mem::take(&mut cur));
                            }
                            cur.clear();
                        }
                        Some((t0, t1)) => {
                            if t0 > 0.0 {
                                whole = false;
                                if cur.len() > 1 {
                                    pieces.push(std::mem::take(&mut cur));
                                }
                                cur.clear();
                            }
                            if cur.is_empty() {
                                cur.push(add(p, scale(sub(q, p), t0)));
                            }
                            cur.push(add(p, scale(sub(q, p), t1)));
                            if t1 < 1.0 {
                                whole = false;
                                pieces.push(std::mem::take(&mut cur));
                            }
                        }
                    }
                }
                if closed && whole {
                    cur.pop(); // the last point repeats the first
                    push_outline(&mut cut.outlines, cur, true);
                    continue;
                }
                if cur.len() > 1 {
                    // A closed loop cut elsewhere: its last piece runs on into its first.
                    if closed && !pieces.is_empty() && pieces[0][0] == *cur.last().unwrap() {
                        cur.extend_from_slice(&pieces[0][1..]);
                        pieces[0] = cur;
                    } else {
                        pieces.push(cur);
                    }
                }
                for p in pieces {
                    push_outline(&mut cut.outlines, p, false);
                }
            }
        }
    }
    cut.outlines.sort_by(|a, b| b.length.total_cmp(&a.length));
    cut
}

fn push_outline(out: &mut Vec<Outline>, points: Vec<V3>, closed: bool) {
    if points.len() < 2 {
        return;
    }
    let n = points.len();
    let count = if closed { n } else { n - 1 };
    let length = (0..count).map(|i| norm(sub(points[(i + 1) % n], points[i]))).sum();
    out.push(Outline { points, closed, length });
}

/// Surface samples with normals, stored as `f32` (a scan's own precision).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PointSet {
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    /// Surface area the samples were drawn from, mm2 (triangles touching the region).
    pub area: f64,
}

impl PointSet {
    pub fn len(&self) -> usize {
        self.positions.len()
    }
    pub fn is_empty(&self) -> bool {
        self.positions.is_empty()
    }
    pub fn positions_f64(&self) -> Vec<V3> {
        self.positions.iter().map(|p| [p[0] as f64, p[1] as f64, p[2] as f64]).collect()
    }
    pub fn normals_f64(&self) -> Vec<V3> {
        self.normals.iter().map(|p| [p[0] as f64, p[1] as f64, p[2] as f64]).collect()
    }
}

/// About `n` points spread evenly over the surface (by area, not by triangle), each with the
/// unit normal of its triangle. With a region, only points inside it are returned, so there
/// may be fewer than `n`. The same call always returns the same points.
pub fn points(index: &MeshIndex, within: Option<&Region>, n: usize) -> PointSet {
    let mut out = PointSet::default();
    if index.is_empty() || n == 0 {
        return out;
    }
    let mut ids: Vec<u32> = Vec::new();
    match within {
        None => ids.extend(0..index.len() as u32),
        Some(r) => {
            index.in_box(&(r.lo, r.hi), |i| ids.push(i));
            ids.sort_unstable();
        }
    }
    let mut cum: Vec<f64> = Vec::with_capacity(ids.len());
    let mut total = 0.0;
    for &i in &ids {
        let t = index.tri(i);
        total += 0.5 * norm(cross(sub(t[1], t[0]), sub(t[2], t[0])));
        cum.push(total);
    }
    out.area = total;
    if !(total > 0.0) {
        return out;
    }
    out.positions.reserve(n);
    out.normals.reserve(n);
    let mut j = 0usize;
    for k in 0..n {
        let target = (k as f64 + 0.5) * total / n as f64;
        while j + 1 < cum.len() && cum[j] < target {
            j += 1;
        }
        let t = index.tri(ids[j]);
        // A low-discrepancy pair folded into the triangle.
        let (mut a, mut b) = ((0.5 + k as f64 * 0.754_877_666_246_693).fract(), (0.5 + k as f64 * 0.569_840_290_998_053_2).fract());
        if a + b > 1.0 {
            a = 1.0 - a;
            b = 1.0 - b;
        }
        let p = add(t[0], add(scale(sub(t[1], t[0]), a), scale(sub(t[2], t[0]), b)));
        if within.map_or(true, |r| r.contains(p)) {
            let nr = unit(cross(sub(t[1], t[0]), sub(t[2], t[0])));
            out.positions.push([p[0] as f32, p[1] as f32, p[2] as f32]);
            out.normals.push([nr[0] as f32, nr[1] as f32, nr[2] as f32]);
        }
    }
    out
}

/// Every crossing of the ray with the surface, nearest first, each with the unit normal of the
/// face hit and whether the ray enters the material there. A ray through an edge or a corner
/// reports one crossing there, not one per face. With a region, only hits inside it.
pub fn ray(index: &MeshIndex, from: V3, dir: V3, within: Option<&Region>) -> Vec<RayHit> {
    let mut hits = index.ray(from, dir, f64::INFINITY);
    // A ray through an edge or a corner meets every face around it: keep one crossing.
    hits.dedup_by(|b, a| b.entering == a.entering && (b.t - a.t).abs() <= 1e-9 * (1.0 + a.t.abs()));
    if let Some(r) = within {
        hits.retain(|h| r.contains(h.point));
    }
    hits
}

/// Top-down heights on a square grid.
#[derive(Clone, Debug, PartialEq)]
pub struct Heights {
    /// Centre of cell (0, 0), and the cell size.
    pub x0: f64,
    pub y0: f64,
    pub step: f64,
    pub nx: usize,
    pub ny: usize,
    /// Row by row (`z[j * nx + i]`): the highest surface under the cell's centre, or NaN where
    /// there is none. Missing cells are never filled in.
    pub z: Vec<f32>,
    pub missing: usize,
}

impl Heights {
    pub fn get(&self, i: usize, j: usize) -> Option<f64> {
        let z = self.z[j * self.nx + i];
        (!z.is_nan()).then_some(z as f64)
    }
    pub fn centre(&self, i: usize, j: usize) -> V2 {
        [self.x0 + self.step * i as f64, self.y0 + self.step * j as f64]
    }
    /// Share of cells that have a height.
    pub fn coverage(&self) -> f64 {
        1.0 - self.missing as f64 / (self.nx * self.ny).max(1) as f64
    }
}

/// The highest surface point under each grid cell centre, looking down z. `step` defaults to
/// 1/256 of the larger side. Exact on the triangles at the cell centres; cells over a hole or
/// beside the mesh are marked missing.
pub fn heights(index: &MeshIndex, step: Option<f64>, within: Option<&Region>) -> Result<Heights, String> {
    let (blo, bhi) = index.bounds().ok_or("the mesh is empty")?;
    let (mut lo, mut hi) = (blo, bhi);
    if let Some(r) = within {
        for k in 0..3 {
            lo[k] = lo[k].max(r.lo[k]);
            hi[k] = hi[k].min(r.hi[k]);
        }
    }
    if !(hi[0] > lo[0] && hi[1] > lo[1]) || hi[2] < lo[2] {
        return Err("the region does not meet the mesh".into());
    }
    let step = match step {
        Some(s) if s > 0.0 && s.is_finite() => s,
        Some(_) => return Err("step must be positive".into()),
        None => (hi[0] - lo[0]).max(hi[1] - lo[1]) / 256.0,
    };
    let nx = (((hi[0] - lo[0]) / step).ceil() as usize).max(1);
    let ny = (((hi[1] - lo[1]) / step).ceil() as usize).max(1);
    if nx.saturating_mul(ny) > 64_000_000 {
        return Err(format!("a step of {step} gives {nx} x {ny} cells; use a larger step or a smaller box"));
    }
    let (x0, y0) = (lo[0] + 0.5 * step, lo[1] + 0.5 * step);
    let mut z = vec![f32::NAN; nx * ny];
    let mut raster = |t: [V3; 3]| {
        let (a, b, c) = (t[0], t[1], t[2]);
        let det = (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
        if det == 0.0 {
            return;
        }
        let minx = a[0].min(b[0]).min(c[0]);
        let maxx = a[0].max(b[0]).max(c[0]);
        let miny = a[1].min(b[1]).min(c[1]);
        let maxy = a[1].max(b[1]).max(c[1]);
        let i0 = (((minx - x0) / step).ceil().max(0.0)) as usize;
        let j0 = (((miny - y0) / step).ceil().max(0.0)) as usize;
        let i1 = ((maxx - x0) / step).floor();
        let j1 = ((maxy - y0) / step).floor();
        if i1 < 0.0 || j1 < 0.0 {
            return;
        }
        let (i1, j1) = ((i1 as usize).min(nx - 1), (j1 as usize).min(ny - 1));
        for j in j0..=j1 {
            let y = y0 + step * j as f64;
            for i in i0..=i1 {
                let x = x0 + step * i as f64;
                let w1 = ((x - a[0]) * (c[1] - a[1]) - (y - a[1]) * (c[0] - a[0])) / det;
                let w2 = ((b[0] - a[0]) * (y - a[1]) - (b[1] - a[1]) * (x - a[0])) / det;
                if w1 < 0.0 || w2 < 0.0 || w1 + w2 > 1.0 {
                    continue;
                }
                let zz = a[2] + w1 * (b[2] - a[2]) + w2 * (c[2] - a[2]);
                if zz < lo[2] || zz > hi[2] {
                    continue;
                }
                let cell = &mut z[j * nx + i];
                if cell.is_nan() || zz as f32 > *cell {
                    *cell = zz as f32;
                }
            }
        }
    };
    match within {
        None => {
            for i in 0..index.len() as u32 {
                raster(index.tri(i));
            }
        }
        Some(_) => index.in_box(&(lo, hi), |i| raster(index.tri(i))),
    }
    let missing = z.iter().filter(|v| v.is_nan()).count();
    Ok(Heights { x0, y0, step, nx, ny, z, missing })
}
